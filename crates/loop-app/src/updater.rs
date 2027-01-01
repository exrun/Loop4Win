//! Non-elevated GitHub Releases updater (`docs/07` M6-3, `docs/06` §12).
//!
//! The module mirrors the upstream updater design (`Updater.swift`,
//! `UpdateChecker.swift`, `ChecksumVerifier.swift`, `UpdateInstaller.swift`) as
//! adapted in `docs/01-source-analysis.md`: no privileged helper — the update
//! zip is downloaded, verified (`sha256:`), extracted and staged under
//! `%APPDATA%\Loop4Win\updates\<version>\`, then the installed executables
//! (in `%LOCALAPPDATA%\Programs\Loop4Win`) are replaced by renaming the old ones
//! aside (`*.old`) and moving the new
//! ones in. A running `Loop4Win.exe` cannot be deleted on Windows, but it can be
//! renamed, so the swap works without elevation; stale `*.old` files are removed
//! by [`cleanup_stale_backups`] on the next start.
//!
//! Layout of this file:
//! - settings policy (`updatesEnabled` / `automaticallyUpdate` /
//!   `includeDevelopmentVersions` from [`loop_core::config::Settings`]),
//! - GitHub feed parsing ([`parse_feed`], [`manifest_from_release`],
//!   [`check_for_update`]),
//! - checksum verification ([`sha256_hex`], [`verify_sha256`]; pure Rust
//!   SHA-256, no extra crate),
//! - a minimal ZIP reader/writer-free extractor ([`read_zip`],
//!   [`extract_zip`]; stored + deflate via `flate2`, no `zip` crate),
//! - the update pipeline ([`Updater`]: check → download → verify → stage →
//!   replace),
//! - the HTTP transport: [`HttpClient`] trait plus [`WinHttpClient`], a thin
//!   WinHTTP FFI adapter (no `reqwest`; no WinHTTP feature needed on
//!   `loop-win`).
//!
//! The settings keys already exist in `loop_core::config::Settings`
//! (`updates_enabled`, `automatically_update`, `include_development_versions`).
#![allow(dead_code)]
// slice::as_chunks (the clippy suggestion) needs Rust 1.88; the workspace MSRV is 1.85.
#![allow(clippy::chunks_exact_to_as_chunks)]

use std::cmp::Ordering;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Stable feed: a single release object (`docs/06` §12.1). Points at the
/// Windows port's own GitHub releases (`exrun/Loop4Win`); override at
/// runtime with `LOOP_UPDATE_FEED_URL` for forks or private mirrors.
pub const STABLE_FEED_URL: &str = "https://api.github.com/repos/exrun/Loop4Win/releases/latest";
/// Development feed: the release list, first `prerelease == true` wins.
pub const DEVELOPMENT_FEED_URL: &str = "https://api.github.com/repos/exrun/Loop4Win/releases";
/// Overrides the feed URL (tests, private mirrors).
pub const FEED_URL_ENV: &str = "LOOP_UPDATE_FEED_URL";
/// `1`/`true`/`yes` disables every update check (`docs/06` §11).
pub const SKIP_UPDATE_CHECK_ENV: &str = "LOOP_SKIP_UPDATE_CHECK";
/// The `Accept` header GitHub's JSON API expects.
pub const GITHUB_ACCEPT: &str = "application/vnd.github+json";
/// The GitHub API version header value.
pub const GITHUB_API_VERSION: &str = "2022-11-28";
/// `User-Agent` sent with every request (GitHub rejects requests without one).
pub const USER_AGENT: &str = "Loop4Win-Updater";
/// Downloaded archives smaller than this are rejected (`docs/06` §12.6: > 1024
/// bytes).
pub const MIN_DOWNLOAD_BYTES: usize = 1024;
/// Upper bound for a single HTTP response body.
pub const MAX_HTTP_BODY_BYTES: usize = 512 * 1024 * 1024;
/// Upper bound for the total uncompressed size of an update zip.
pub const MAX_EXTRACTED_BYTES: u64 = 512 * 1024 * 1024;
/// Upper bound for the number of entries in an update zip.
pub const MAX_ARCHIVE_ENTRIES: usize = 4096;
/// The app executable inside an update zip.
pub const LOOP_APP_EXE: &str = "Loop4Win.exe";
/// The CLI executable inside an update zip.
pub const LOOP_CLI_EXE: &str = "loop.exe";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Everything that can go wrong while checking, downloading or installing an
/// update.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    /// A file operation failed.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// The feed is not valid JSON.
    #[error("invalid GitHub response: {0}")]
    Json(#[from] serde_json::Error),
    /// The feed decoded but contained no usable release for the channel.
    #[error("no release found for the selected update channel")]
    NoRelease,
    /// The transport failed before a response arrived.
    #[error("HTTP request failed: {0}")]
    Http(String),
    /// The server answered with a non-2xx status.
    #[error("HTTP status {status} for {url}")]
    HttpStatus {
        /// The status code.
        status: u16,
        /// The requested URL.
        url: String,
    },
    /// The response body is not UTF-8 text.
    #[error("invalid feed encoding: {0}")]
    Utf8(#[from] std::str::Utf8Error),
    /// The archive's SHA-256 does not match the manifest.
    #[error("file integrity check failed: expected SHA-256 {expected}, got {actual}")]
    ChecksumMismatch {
        /// The checksum from the feed.
        expected: String,
        /// The checksum of the downloaded bytes.
        actual: String,
    },
    /// The download is implausibly small (`docs/06` §12.6).
    #[error("the downloaded update is incomplete ({size} bytes)")]
    IncompleteDownload {
        /// The size of the downloaded bytes.
        size: usize,
    },
    /// The download size differs from the asset size.
    #[error("download size mismatch: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        /// Size announced by the feed.
        expected: u64,
        /// Size actually received.
        actual: u64,
    },
    /// The archive is malformed or uses unsupported features.
    #[error("invalid update archive: {0}")]
    Zip(String),
    /// The extracted archive does not contain a required file.
    #[error("the update archive does not contain {0}")]
    MissingFile(String),
}

// ---------------------------------------------------------------------------
// Settings policy
// ---------------------------------------------------------------------------

/// The update-related settings (`updatesEnabled`, `automaticallyUpdate`,
/// `includeDevelopmentVersions`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdatePolicy {
    /// Whether updates are checked at all.
    pub updates_enabled: bool,
    /// Whether updates are installed without asking.
    pub automatically_update: bool,
    /// Whether pre-release (development) builds are offered.
    pub include_development_versions: bool,
}

impl UpdatePolicy {
    /// The feed channel selected by `includeDevelopmentVersions`
    /// (`docs/06` §12.1).
    pub fn channel(&self) -> UpdateChannel {
        if self.include_development_versions {
            UpdateChannel::Development
        } else {
            UpdateChannel::Stable
        }
    }
}

impl From<&loop_core::config::Settings> for UpdatePolicy {
    fn from(settings: &loop_core::config::Settings) -> Self {
        Self {
            updates_enabled: settings.updates_enabled,
            automatically_update: settings.automatically_update,
            include_development_versions: settings.include_development_versions,
        }
    }
}

/// `LOOP_SKIP_UPDATE_CHECK`: `1` / `true` / `yes` (any case) skips the check.
pub fn skip_update_check_env(value: Option<&str>) -> bool {
    matches!(
        value.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("1" | "true" | "yes")
    )
}

/// Whether `LOOP_SKIP_UPDATE_CHECK` is set in the environment.
pub fn skip_update_check() -> bool {
    skip_update_check_env(std::env::var(SKIP_UPDATE_CHECK_ENV).ok().as_deref())
}

// ---------------------------------------------------------------------------
// Release model (docs/06 §12.2)
// ---------------------------------------------------------------------------

/// The update channel (`UpdaterModels.swift:12-36`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UpdateChannel {
    /// Stable releases.
    Stable,
    /// Pre-release (development) builds.
    Development,
}

impl UpdateChannel {
    /// Human readable name.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Development => "Development",
        }
    }

    /// The feed endpoint of this channel.
    pub fn feed_url(self) -> &'static str {
        match self {
            Self::Stable => STABLE_FEED_URL,
            Self::Development => DEVELOPMENT_FEED_URL,
        }
    }
}

/// A GitHub release asset (`UpdaterModels.swift:150-180`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct GithubAsset {
    /// File name, e.g. `Loop4Win-0.1.0.zip`.
    #[serde(default)]
    pub name: String,
    /// Download URL.
    #[serde(default)]
    pub browser_download_url: String,
    /// Size in bytes.
    #[serde(default)]
    pub size: u64,
    /// `sha256:<hex>` digest; releases without one are skipped (`docs/06` §12.2).
    #[serde(default)]
    pub digest: Option<String>,
}

/// A GitHub release object (`UpdaterModels.swift:150-180`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct GithubRelease {
    /// Release id.
    #[serde(default)]
    pub id: u64,
    /// `tag_name`, e.g. `v0.2.0`.
    #[serde(default)]
    pub tag_name: String,
    /// Display name; development builds embed `🧪 <version> (<build>)`.
    #[serde(default)]
    pub name: Option<String>,
    /// Release notes body.
    #[serde(default)]
    pub body: Option<String>,
    /// Attached assets.
    #[serde(default)]
    pub assets: Vec<GithubAsset>,
    /// Whether this is a pre-release (development channel).
    #[serde(default)]
    pub prerelease: bool,
    /// Whether this is a draft (ignored).
    #[serde(default)]
    pub draft: bool,
    /// Creation time (ISO 8601).
    #[serde(default)]
    pub created_at: Option<String>,
    /// Update time (ISO 8601).
    #[serde(default)]
    pub updated_at: Option<String>,
    /// Publish time (ISO 8601).
    #[serde(default)]
    pub published_at: Option<String>,
}

/// Release notes shown in the update prompt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReleaseNotes {
    /// Title (`name`, falling back to `tag_name`).
    pub title: String,
    /// Markdown body.
    pub body: String,
}

/// The checksum a download is verified against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checksums {
    /// Lower-case SHA-256 hex of the `.zip` asset (without the `sha256:` prefix).
    pub zip: String,
}

/// Everything the updater needs to download, verify and install a release
/// (`UpdateManifest` in `UpdaterModels.swift:40-65`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateManifest {
    /// Version extracted from the tag / development banner.
    pub version: String,
    /// Build number (0 for stable releases, parsed for development builds).
    pub build_number: u64,
    /// Download URL of the `.zip` asset.
    pub download_url: String,
    /// Notes shown in the update prompt.
    pub release_notes: ReleaseNotes,
    /// Checksum of the `.zip` asset.
    pub checksums: Checksums,
    /// Channel the release came from.
    pub channel: UpdateChannel,
    /// Publish timestamp (`published_at`, falling back to `created_at`).
    pub published_at: Option<String>,
    /// Announced asset size in bytes (0 when the feed omits it).
    pub size: u64,
}

/// The current build, used for the version comparison (`docs/06` §12.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentVersion {
    /// Version string, e.g. `0.1.0`.
    pub version: String,
    /// Build number, 0 for releases.
    pub build: u64,
}

impl CurrentVersion {
    /// A version with an explicit build number.
    pub fn new(version: impl Into<String>, build: u64) -> Self {
        Self {
            version: version.into(),
            build,
        }
    }

    /// This build's version (`CARGO_PKG_VERSION`) and optional build number
    /// (`LOOP_BUILD_NUMBER` at compile time, 0 for stable builds without one).
    pub fn current() -> Self {
        let build = option_env!("LOOP_BUILD_NUMBER")
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(0);
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            build,
        }
    }
}

/// The outcome of an update check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    /// `updatesEnabled` is off or `LOOP_SKIP_UPDATE_CHECK` is set.
    Disabled,
    /// The current version is already the newest.
    UpToDate {
        /// The running version.
        current: String,
        /// The newest version on the channel.
        latest: String,
    },
    /// A newer release exists but has no `sha256:`-verifiable `.zip` asset
    /// (`docs/06` §12.2 — skipped, not an error).
    NoAsset {
        /// The release version that was skipped.
        version: String,
    },
    /// A newer, verifiable release is available.
    Available(Box<UpdateManifest>),
}

impl UpdateCheck {
    /// The manifest when an update is available.
    pub fn manifest(&self) -> Option<&UpdateManifest> {
        match self {
            Self::Available(manifest) => Some(manifest),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Feed parsing
// ---------------------------------------------------------------------------

/// Parses a GitHub feed response for `channel` (`docs/06` §12.1, §12.2).
///
/// * `Stable` accepts a single release object (`/releases/latest`) or a list
///   (the first non-prerelease entry wins) and rejects prereleases.
/// * `Development` accepts a list (`/releases`) and returns the first
///   `prerelease == true` entry (or a single prerelease object).
pub fn parse_feed(feed_json: &str, channel: UpdateChannel) -> Result<GithubRelease, UpdateError> {
    let value: serde_json::Value = serde_json::from_str(feed_json)?;
    match channel {
        UpdateChannel::Stable => match value {
            serde_json::Value::Object(map) => {
                let release: GithubRelease =
                    serde_json::from_value(serde_json::Value::Object(map))?;
                if release.prerelease || release.draft {
                    return Err(UpdateError::NoRelease);
                }
                Ok(release)
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    let release: GithubRelease = serde_json::from_value(item)?;
                    if !release.prerelease && !release.draft {
                        return Ok(release);
                    }
                }
                Err(UpdateError::NoRelease)
            }
            _ => Err(UpdateError::NoRelease),
        },
        UpdateChannel::Development => {
            let releases: Vec<GithubRelease> = match value {
                serde_json::Value::Array(items) => items
                    .into_iter()
                    .map(serde_json::from_value)
                    .collect::<Result<Vec<_>, _>>()?,
                serde_json::Value::Object(map) => {
                    vec![serde_json::from_value(serde_json::Value::Object(map))?]
                }
                _ => Vec::new(),
            };
            releases
                .into_iter()
                .find(|release| release.prerelease && !release.draft)
                .ok_or(UpdateError::NoRelease)
        }
    }
}

/// Extracts `(version, build)` from a release (`UpdateChecker.swift:124-141`).
///
/// Development builds carry `🧪 <version> (<build>)` in the release name and
/// fall back to `("0.0.0", 0)` when the banner does not parse; stable releases
/// use the tag with build 0.
pub fn release_version(release: &GithubRelease) -> (String, u64) {
    if release.prerelease {
        release
            .name
            .as_deref()
            .and_then(parse_development_banner)
            .unwrap_or_else(|| ("0.0.0".to_string(), 0))
    } else {
        (release.tag_name.trim().to_string(), 0)
    }
}

/// Parses `🧪 <major>.<minor>.<patch> (<build>)` from a release name.
pub fn parse_development_banner(name: &str) -> Option<(String, u64)> {
    let after = name.split_once('🧪')?.1.trim_start();
    let version_end = after
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(after.len());
    let version = &after[..version_end];
    if version.is_empty() || !version.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let rest = after[version_end..].trim_start();
    let rest = rest.strip_prefix('(')?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let build: u64 = digits.parse().ok()?;
    Some((version.to_string(), build))
}

/// Builds the install manifest from a release, or `None` when the release has
/// no `.zip` asset with a `sha256:` digest (`docs/06` §12.2).
pub fn manifest_from_release(
    release: &GithubRelease,
    channel: UpdateChannel,
) -> Option<UpdateManifest> {
    let (version, build_number) = release_version(release);
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name.to_ascii_lowercase().ends_with(".zip"))?;
    let digest = asset.digest.as_deref()?.trim();
    let prefix = digest.get(..7)?;
    if !prefix.eq_ignore_ascii_case("sha256:") {
        return None;
    }
    let checksum = digest.get(7..)?.trim().to_ascii_lowercase();
    if checksum.is_empty() {
        return None;
    }
    Some(UpdateManifest {
        version,
        build_number,
        download_url: asset.browser_download_url.clone(),
        release_notes: ReleaseNotes {
            title: release
                .name
                .clone()
                .unwrap_or_else(|| release.tag_name.clone()),
            body: release.body.clone().unwrap_or_default(),
        },
        checksums: Checksums { zip: checksum },
        channel,
        published_at: release
            .published_at
            .clone()
            .or_else(|| release.created_at.clone()),
        size: asset.size,
    })
}

// ---------------------------------------------------------------------------
// Version comparison (docs/06 §12.3)
// ---------------------------------------------------------------------------

/// Splits a version into its numeric components (`v1.2.3-beta` → 1, 2, 3, 0).
fn numeric_parts(version: &str) -> Vec<u64> {
    version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+', '_', ' '])
        .map(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        })
        .collect()
}

/// Compares two version strings numerically (`compare(options: .numeric)`).
pub fn compare_versions(left: &str, right: &str) -> Ordering {
    let left_parts = numeric_parts(left);
    let right_parts = numeric_parts(right);
    let len = left_parts.len().max(right_parts.len());
    (0..len)
        .map(|index| {
            let left_part = left_parts.get(index).copied().unwrap_or(0);
            let right_part = right_parts.get(index).copied().unwrap_or(0);
            left_part.cmp(&right_part)
        })
        .find(|ordering| ordering.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// Whether `candidate` is newer than `current` (`docs/06` §12.3): numeric
/// version first, then the build number.
///
/// A build without a build number (0) never accepts a same-version rebuild:
/// the Windows build has no bundle build metadata by default, so treating
/// `build > 0` as newer against current build 0 would make a development
/// channel re-offer and reinstall the same release on every start.
pub fn is_newer(candidate: &str, candidate_build: u64, current: &str, current_build: u64) -> bool {
    match compare_versions(candidate, current) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => current_build > 0 && candidate_build > current_build,
    }
}

/// Evaluates a feed response against the running version and the user's update
/// settings (`docs/06` §12.3, §12.4).
pub fn check_for_update(
    feed_json: &str,
    current: &CurrentVersion,
    policy: &UpdatePolicy,
) -> Result<UpdateCheck, UpdateError> {
    if !policy.updates_enabled || skip_update_check() {
        return Ok(UpdateCheck::Disabled);
    }
    let channel = policy.channel();
    let release = parse_feed(feed_json, channel)?;
    let Some(manifest) = manifest_from_release(&release, channel) else {
        let (version, _) = release_version(&release);
        return Ok(UpdateCheck::NoAsset { version });
    };
    if is_newer(
        &manifest.version,
        manifest.build_number,
        &current.version,
        current.build,
    ) {
        Ok(UpdateCheck::Available(Box::new(manifest)))
    } else {
        Ok(UpdateCheck::UpToDate {
            current: current.version.clone(),
            latest: manifest.version,
        })
    }
}

// ---------------------------------------------------------------------------
// SHA-256 (pure Rust, FIPS 180-4)
// ---------------------------------------------------------------------------

/// SHA-256 round constants (first 32 bits of the cube roots of the first 64
/// primes).
const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// Streaming SHA-256 hasher (`ChecksumVerifier.swift:16-66`).
#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffered: usize,
    length_bits: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// A fresh hasher.
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09_e667,
                0xbb67_ae85,
                0x3c6e_f372,
                0xa54f_f53a,
                0x510e_527f,
                0x9b05_688c,
                0x1f83_d9ab,
                0x5be0_cd19,
            ],
            buffer: [0u8; 64],
            buffered: 0,
            length_bits: 0,
        }
    }

    /// Feeds more bytes into the hash.
    pub fn update(&mut self, data: &[u8]) {
        self.length_bits = self
            .length_bits
            .wrapping_add((data.len() as u64).wrapping_mul(8));
        self.feed(data);
    }

    /// Finishes the hash and returns the 32 digest bytes.
    pub fn finalize(mut self) -> [u8; 32] {
        let bit_length = self.length_bits;
        let zero_count = if self.buffered < 56 {
            55 - self.buffered
        } else {
            119 - self.buffered
        };
        let mut padding = Vec::with_capacity(zero_count + 9);
        padding.push(0x80);
        padding.resize(1 + zero_count, 0);
        padding.extend_from_slice(&bit_length.to_be_bytes());
        self.feed(&padding);
        let mut digest = [0u8; 32];
        for (chunk, word) in digest.chunks_exact_mut(4).zip(self.state) {
            chunk.copy_from_slice(&word.to_be_bytes());
        }
        digest
    }

    /// Finishes the hash and returns the lower-case hex digest.
    pub fn finalize_hex(self) -> String {
        to_hex(&self.finalize())
    }

    /// Buffers and compresses `data` without touching the length counter.
    fn feed(&mut self, mut data: &[u8]) {
        if self.buffered > 0 {
            let take = (64 - self.buffered).min(data.len());
            self.buffer[self.buffered..self.buffered + take].copy_from_slice(&data[..take]);
            self.buffered += take;
            data = &data[take..];
            if self.buffered == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buffered = 0;
            }
        }
        while data.len() >= 64 {
            let (block, rest) = data.split_at(64);
            let mut array = [0u8; 64];
            array.copy_from_slice(block);
            self.compress(&array);
            data = rest;
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buffered = data.len();
        }
    }

    /// Compresses one 64-byte block into `state`.
    fn compress(&mut self, block: &[u8; 64]) {
        let mut schedule = [0u32; 64];
        for (index, chunk) in block.chunks_exact(4).enumerate() {
            schedule[index] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for index in 16..64 {
            let s0 = schedule[index - 15].rotate_right(7)
                ^ schedule[index - 15].rotate_right(18)
                ^ (schedule[index - 15] >> 3);
            let s1 = schedule[index - 2].rotate_right(17)
                ^ schedule[index - 2].rotate_right(19)
                ^ (schedule[index - 2] >> 10);
            schedule[index] = schedule[index - 16]
                .wrapping_add(s0)
                .wrapping_add(schedule[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[index])
                .wrapping_add(schedule[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        let state = &mut self.state;
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
}

/// Lower-case hex encoding.
fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: [char; 16] = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
    ];
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)]);
        out.push(DIGITS[usize::from(byte & 0x0f)]);
    }
    out
}

/// One-shot SHA-256.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize()
}

/// One-shot lower-case hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    to_hex(&sha256(bytes))
}

/// Streaming SHA-256 of a file, read in 1 MiB chunks.
pub fn sha256_file(path: &Path) -> Result<String, UpdateError> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize_hex())
}

/// Verifies `bytes` against `expected`; a `sha256:` prefix and upper-case hex
/// are accepted. Returns [`UpdateError::ChecksumMismatch`] on mismatch.
pub fn verify_sha256(bytes: &[u8], expected: &str) -> Result<(), UpdateError> {
    let expected = expected.trim();
    let expected = match expected.get(..7) {
        Some(prefix) if prefix.eq_ignore_ascii_case("sha256:") => expected.get(7..).unwrap_or(""),
        _ => expected,
    };
    let expected = expected.trim().to_ascii_lowercase();
    let actual = sha256_hex(bytes);
    if expected == actual {
        Ok(())
    } else {
        Err(UpdateError::ChecksumMismatch { expected, actual })
    }
}

// ---------------------------------------------------------------------------
// Minimal ZIP reader (stored + deflate)
// ---------------------------------------------------------------------------

/// End-of-central-directory signature.
const EOCD_SIGNATURE: u32 = 0x0605_4b50;
/// Central-directory file header signature.
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
/// Local file header signature.
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;
/// Compression method 0: stored.
const METHOD_STORED: u16 = 0;
/// Compression method 8: deflate.
const METHOD_DEFLATE: u16 = 8;

/// One entry of an update archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    /// The raw entry name (forward or backslash separated).
    pub name: String,
    /// The uncompressed bytes.
    pub data: Vec<u8>,
}

fn zip_error(message: impl Into<String>) -> UpdateError {
    UpdateError::Zip(message.into())
}

fn bytes_at(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], UpdateError> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| zip_error("entry offsets overflow"))?;
    bytes
        .get(offset..end)
        .ok_or_else(|| zip_error("truncated archive"))
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, UpdateError> {
    let slice = bytes_at(bytes, offset, 2)?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, UpdateError> {
    let slice = bytes_at(bytes, offset, 4)?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn find_eocd(bytes: &[u8]) -> Result<usize, UpdateError> {
    if bytes.len() < 22 {
        return Err(zip_error("truncated archive"));
    }
    let last = bytes.len() - 22;
    let first = last.saturating_sub(0xFFFF);
    for offset in (first..=last).rev() {
        if u32_at(bytes, offset)? == EOCD_SIGNATURE {
            return Ok(offset);
        }
    }
    Err(zip_error("end of central directory not found"))
}

fn inflate(raw: &[u8], expected_size: usize) -> Result<Vec<u8>, UpdateError> {
    let decoder = flate2::read::DeflateDecoder::new(raw);
    let limit = (expected_size as u64).saturating_add(1);
    let mut data = Vec::with_capacity(expected_size.min(1 << 20));
    decoder
        .take(limit)
        .read_to_end(&mut data)
        .map_err(|error| zip_error(format!("deflate stream failed: {error}")))?;
    Ok(data)
}

/// Reads every entry of a ZIP archive. Only the stored and deflate methods are
/// supported (what `package.ps1` produces), encrypted and ZIP64 archives are
/// rejected.
pub fn read_zip(bytes: &[u8]) -> Result<Vec<ZipEntry>, UpdateError> {
    let eocd = find_eocd(bytes)?;
    let raw_count = u16_at(bytes, eocd + 10)?;
    let raw_cd_offset = u32_at(bytes, eocd + 16)?;
    if raw_count == u16::MAX || raw_cd_offset == u32::MAX {
        return Err(zip_error("ZIP64 archives are not supported"));
    }
    let count = usize::from(raw_count);
    if count > MAX_ARCHIVE_ENTRIES {
        return Err(zip_error("too many archive entries"));
    }
    let mut entries = Vec::with_capacity(count);
    let mut cursor = raw_cd_offset as usize;
    let mut total: u64 = 0;
    for _ in 0..count {
        if cursor.checked_add(46).is_none_or(|end| end > bytes.len()) {
            return Err(zip_error("truncated central directory"));
        }
        if u32_at(bytes, cursor)? != CENTRAL_SIGNATURE {
            return Err(zip_error("bad central directory entry"));
        }
        let flags = u16_at(bytes, cursor + 8)?;
        let method = u16_at(bytes, cursor + 10)?;
        let crc = u32_at(bytes, cursor + 16)?;
        let raw_compressed = u32_at(bytes, cursor + 20)?;
        let raw_uncompressed = u32_at(bytes, cursor + 24)?;
        let name_len = usize::from(u16_at(bytes, cursor + 28)?);
        let extra_len = usize::from(u16_at(bytes, cursor + 30)?);
        let comment_len = usize::from(u16_at(bytes, cursor + 32)?);
        let raw_local = u32_at(bytes, cursor + 42)?;
        let name = String::from_utf8_lossy(bytes_at(bytes, cursor + 46, name_len)?).into_owned();
        cursor = cursor
            .checked_add(46 + name_len + extra_len + comment_len)
            .ok_or_else(|| zip_error("central directory overflows"))?;
        if flags & 0x0001 != 0 {
            return Err(zip_error(format!("entry `{name}` is encrypted")));
        }
        if raw_compressed == u32::MAX || raw_uncompressed == u32::MAX || raw_local == u32::MAX {
            return Err(zip_error("ZIP64 entries are not supported"));
        }
        let local = raw_local as usize;
        if local.checked_add(30).is_none_or(|end| end > bytes.len()) {
            return Err(zip_error(format!(
                "entry `{name}` has a truncated local header"
            )));
        }
        if u32_at(bytes, local)? != LOCAL_SIGNATURE {
            return Err(zip_error(format!("entry `{name}` has a bad local header")));
        }
        let local_name_len = usize::from(u16_at(bytes, local + 26)?);
        let local_extra_len = usize::from(u16_at(bytes, local + 28)?);
        let data_start = local
            .checked_add(30 + local_name_len + local_extra_len)
            .ok_or_else(|| zip_error("local header overflows"))?;
        let compressed_size = raw_compressed as usize;
        let uncompressed_size = raw_uncompressed as usize;
        let raw = bytes_at(bytes, data_start, compressed_size)?;
        let data = match method {
            METHOD_STORED => raw.to_vec(),
            METHOD_DEFLATE => inflate(raw, uncompressed_size)?,
            other => {
                return Err(zip_error(format!(
                    "entry `{name}` uses unsupported compression method {other}"
                )));
            }
        };
        if data.len() != uncompressed_size {
            return Err(zip_error(format!("entry `{name}` has the wrong size")));
        }
        if crc != 0 {
            let mut checker = flate2::Crc::new();
            checker.update(&data);
            if checker.sum() != crc {
                return Err(zip_error(format!("entry `{name}` failed its CRC-32 check")));
            }
        }
        total = total.saturating_add(data.len() as u64);
        if total > MAX_EXTRACTED_BYTES {
            return Err(zip_error("archive is too large"));
        }
        entries.push(ZipEntry { name, data });
    }
    Ok(entries)
}

/// Validates an archive entry name and turns it into a relative path.
///
/// Returns `Ok(None)` for directory entries. Absolute paths, drive letters and
/// `..` components are rejected so an archive cannot write outside the
/// extraction directory.
pub fn sanitize_entry_path(name: &str) -> Result<Option<PathBuf>, UpdateError> {
    let normalized = name.replace('\\', "/");
    if normalized.is_empty() {
        return Err(zip_error("empty entry name"));
    }
    let is_directory = normalized.ends_with('/');
    let trimmed = normalized.trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.starts_with('/') || trimmed.contains(':') {
        return Err(zip_error(format!("entry `{name}` has an absolute path")));
    }
    let mut path = PathBuf::new();
    for part in trimmed.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(zip_error(format!(
                    "entry `{name}` escapes the extraction directory"
                )));
            }
            other => path.push(other),
        }
    }
    if is_directory || path.as_os_str().is_empty() {
        Ok(None)
    } else {
        Ok(Some(path))
    }
}

/// Extracts a ZIP archive into `dest`, returning the written file paths.
pub fn extract_zip(bytes: &[u8], dest: &Path) -> Result<Vec<PathBuf>, UpdateError> {
    let entries = read_zip(bytes)?;
    fs::create_dir_all(dest)?;
    let mut written = Vec::new();
    for entry in entries {
        let Some(relative) = sanitize_entry_path(&entry.name)? else {
            continue;
        };
        let target = dest.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, &entry.data)?;
        written.push(target);
    }
    Ok(written)
}

// ---------------------------------------------------------------------------
// HTTP transport
// ---------------------------------------------------------------------------

/// How the HTTP transport routes requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ProxyMode {
    /// Direct connection, bypassing all proxies.
    Direct,
    /// WinHTTP automatic proxy (WinHTTP/PAC/WPAD/system-aware).
    #[default]
    SystemAuto,
    /// Explicit HTTP/HTTPS proxy in WinHTTP form (`host:port`).
    Explicit(String),
}

/// A minimal HTTP response (status + body).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response body.
    pub body: Vec<u8>,
}

/// The transport the updater uses. Tests substitute a fake; the app uses
/// [`WinHttpClient`].
pub trait HttpClient {
    /// Performs a `GET` request and returns the status and body.
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, UpdateError>;
}

/// Headers sent with every GitHub request.
pub fn request_headers() -> [(&'static str, &'static str); 3] {
    [
        ("Accept", GITHUB_ACCEPT),
        ("User-Agent", USER_AGENT),
        ("X-GitHub-Api-Version", GITHUB_API_VERSION),
    ]
}

/// The pieces of an `http://` / `https://` URL the transport needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlParts {
    /// Whether the connection is TLS (`https`).
    pub secure: bool,
    /// Host name (no port).
    pub host: String,
    /// TCP port (443 / 80 when omitted).
    pub port: u16,
    /// Request target, starting with `/`.
    pub path: String,
}

/// Splits an absolute `http(s)` URL into host, port and request target.
pub fn split_url(url: &str) -> Result<UrlParts, UpdateError> {
    let (secure, rest, default_port) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest, 443u16)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest, 80u16)
    } else {
        return Err(UpdateError::Http(format!(
            "unsupported URL scheme in `{url}`"
        )));
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], rest[index..].to_string()),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (
            host.to_string(),
            port.parse::<u16>()
                .map_err(|_| UpdateError::Http(format!("invalid port in `{url}`")))?,
        ),
        None => (authority.to_string(), default_port),
    };
    if host.is_empty() || host.contains(['/', '\\', '@']) {
        return Err(UpdateError::Http(format!("invalid host in `{url}`")));
    }
    Ok(UrlParts {
        secure,
        host,
        port,
        path,
    })
}

/// Whether a proxy string is a per-scheme entry list
/// (`http=host:port;https=host:port`) rather than a single endpoint.
///
/// An entry counts when its key is a plain ASCII scheme token, which keeps a
/// URL carrying a query string (`https://host:port/?a=b`) out of the
/// entry-list branch.
fn is_proxy_entry_list(value: &str) -> bool {
    value.split(';').any(|entry| {
        entry.split_once('=').is_some_and(|(key, _)| {
            let key = key.trim();
            !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric())
        })
    })
}

/// Normalizes a single proxy endpoint to `host:port`.
///
/// Trims surrounding whitespace, strips a leading `http://` / `https://`
/// scheme and any trailing path, rejects `socks*` schemes, userinfo (`@`),
/// whitespace outside the trim, an empty host and a missing or out-of-range
/// port (`1..=65535`). IPv6 hosts keep their bracket form (`[::1]:7890`).
fn normalize_proxy_endpoint(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("socks") {
        return None;
    }
    let rest = if lower.starts_with("https://") {
        &trimmed["https://".len()..]
    } else if lower.starts_with("http://") {
        &trimmed["http://".len()..]
    } else {
        trimmed
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port_text) = authority.rsplit_once(':')?;
    if host.is_empty() {
        return None;
    }
    let host_valid = match host.strip_prefix('[') {
        Some(inner) => inner
            .strip_suffix(']')
            .is_some_and(|inner| !inner.is_empty() && !inner.contains(['[', ']'])),
        None => !host.contains(['[', ']', ':']),
    };
    if !host_valid {
        return None;
    }
    let port: u16 = port_text.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some(format!("{host}:{port}"))
}

/// Normalizes a proxy specification to the WinHTTP `host:port` form.
///
/// Accepts a bare `host:port`, a URL form (`http://host:port/`,
/// `https://host:port/path`) and the WinINET `ProxyServer` entry list
/// (`http=host:port;https=host:port`, case-insensitive keys, `https`
/// preferred, `socks*` entries ignored). Returns `None` when nothing usable
/// remains.
pub fn normalize_proxy(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_proxy_entry_list(trimmed) {
        let mut https = None;
        let mut http = None;
        for entry in trimmed.split(';') {
            let Some((key, val)) = entry.split_once('=') else {
                continue;
            };
            let normalized = normalize_proxy_endpoint(val);
            match key.trim().to_ascii_lowercase().as_str() {
                "https" => https = https.or(normalized),
                "http" => http = http.or(normalized),
                _ => {}
            }
        }
        return https.or(http);
    }
    normalize_proxy_endpoint(trimmed)
}

#[cfg(windows)]
mod winhttp {
    //! WinHTTP FFI adapter (`docs/07` M6-3): the updater uses the system HTTP
    //! stack directly so no TLS/HTTP crate has to be added.

    use super::{
        HttpClient, HttpResponse, MAX_HTTP_BODY_BYTES, ProxyMode, UpdateError, normalize_proxy,
        split_url,
    };
    use std::ffi::c_void;
    use std::ptr;

    type Handle = *mut c_void;

    /// `WINHTTP_ACCESS_TYPE_NO_PROXY`.
    const WINHTTP_ACCESS_TYPE_NO_PROXY: u32 = 1;
    /// `WINHTTP_ACCESS_TYPE_NAMED_PROXY`.
    const WINHTTP_ACCESS_TYPE_NAMED_PROXY: u32 = 3;
    /// `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY` (Windows 8.1+).
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    /// `WINHTTP_FLAG_SECURE`.
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    /// `WINHTTP_QUERY_STATUS_CODE`.
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    /// `WINHTTP_QUERY_FLAG_NUMBER`.
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    /// `WINHTTP_OPTION_REDIRECT_POLICY`.
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    /// `WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS`.
    const WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS: u32 = 1;
    /// Request timeout (`docs/06` §12.5: 30 s).
    const REQUEST_TIMEOUT_MS: i32 = 30_000;
    /// Resource timeout (`docs/06` §12.5: 1 h).
    const RESOURCE_TIMEOUT_MS: i32 = 3_600_000;

    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(
            agent: *const u16,
            access_type: u32,
            proxy: *const u16,
            proxy_bypass: *const u16,
            flags: u32,
        ) -> Handle;
        fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
        fn WinHttpOpenRequest(
            connect: Handle,
            verb: *const u16,
            object: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept_types: *const *const u16,
            flags: u32,
        ) -> Handle;
        fn WinHttpSetOption(handle: Handle, option: u32, buffer: *mut c_void, length: u32) -> i32;
        fn WinHttpSetTimeouts(
            handle: Handle,
            resolve: i32,
            connect: i32,
            send: i32,
            receive: i32,
        ) -> i32;
        fn WinHttpSendRequest(
            request: Handle,
            headers: *const u16,
            headers_length: u32,
            optional: *mut c_void,
            optional_length: u32,
            total_length: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: Handle, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: Handle,
            info_level: u32,
            name: *const u16,
            buffer: *mut c_void,
            buffer_length: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            request: Handle,
            buffer: *mut c_void,
            to_read: u32,
            read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(handle: Handle) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLastError() -> u32;
    }

    /// Owns a WinHTTP handle and closes it on drop.
    struct HandleGuard(Handle);

    impl HandleGuard {
        fn new(handle: Handle, call: &str) -> Result<Self, UpdateError> {
            if handle.is_null() {
                Err(last_error(call))
            } else {
                Ok(Self(handle))
            }
        }
    }

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the handle is valid and owned by this guard.
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn last_error(call: &str) -> UpdateError {
        // SAFETY: GetLastError has no preconditions.
        let code = unsafe { GetLastError() };
        UpdateError::Http(format!("{call} failed (WinHTTP error {code})"))
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// [`HttpClient`] backed by WinHTTP (`winhttp.dll`), the system HTTP stack:
    /// no TLS crate, no `reqwest`.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct WinHttpClient;

    impl WinHttpClient {
        /// A new WinHTTP client.
        pub fn new() -> Self {
            Self
        }
    }

    /// Sends a `GET` request over WinHTTP with an explicit proxy mode and
    /// timeouts.
    ///
    /// `timeout_ms` applies to resolve/connect/send/receive and
    /// `resource_timeout_ms` to the whole request; `0` selects the defaults
    /// (30 s / 1 h). An `Explicit` proxy is normalized with
    /// [`normalize_proxy`] first; an unusable value is an
    /// [`UpdateError::Http`] error.
    pub fn get_with_options(
        url: &str,
        headers: &[(&str, &str)],
        proxy: &ProxyMode,
        timeout_ms: u32,
        resource_timeout_ms: u32,
    ) -> Result<HttpResponse, UpdateError> {
        let parts = split_url(url)?;
        let agent = wide("Loop4Win-Updater/0.1");
        let proxy_wide = match proxy {
            ProxyMode::Explicit(value) => {
                let normalized = normalize_proxy(value)
                    .ok_or_else(|| UpdateError::Http(format!("invalid proxy `{value}`")))?;
                Some(wide(&normalized))
            }
            ProxyMode::Direct | ProxyMode::SystemAuto => None,
        };
        let (access_type, proxy_ptr): (u32, *const u16) = match proxy {
            ProxyMode::Direct => (WINHTTP_ACCESS_TYPE_NO_PROXY, ptr::null()),
            ProxyMode::SystemAuto => (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, ptr::null()),
            ProxyMode::Explicit(_) => (
                WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                // `proxy_wide` lives until the end of this function, past the
                // `WinHttpOpen` call.
                proxy_wide
                    .as_deref()
                    .map_or(ptr::null(), |buf| buf.as_ptr()),
            ),
        };
        // SAFETY: `agent` and the optional `proxy_wide` buffer are
        // NUL-terminated UTF-16 strings that outlive the call.
        let session =
            unsafe { WinHttpOpen(agent.as_ptr(), access_type, proxy_ptr, ptr::null(), 0) };
        let session = HandleGuard::new(session, "WinHttpOpen")?;
        let request_timeout = timeout_or_default(timeout_ms, REQUEST_TIMEOUT_MS);
        let resource_timeout = timeout_or_default(resource_timeout_ms, RESOURCE_TIMEOUT_MS);
        // SAFETY: `session` is an open WinHTTP session. Set the timeouts
        // before WinHttpConnect/WinHttpOpenRequest so DNS/connect/send/receive
        // all obey them (a post-request timeout call can leave the earlier
        // connect/DNS phases using the 21 s default).
        unsafe {
            let _ = WinHttpSetTimeouts(
                session.0,
                request_timeout,
                request_timeout,
                request_timeout,
                resource_timeout,
            );
        }
        let host = wide(&parts.host);
        // SAFETY: `session` is an open session, `host` is NUL-terminated.
        let connect = unsafe { WinHttpConnect(session.0, host.as_ptr(), parts.port, 0) };
        let connect = HandleGuard::new(connect, "WinHttpConnect")?;
        let verb = wide("GET");
        let object = wide(&parts.path);
        let flags = if parts.secure { WINHTTP_FLAG_SECURE } else { 0 };
        // SAFETY: `connect` is an open connection; the verb and object
        // strings are NUL-terminated and outlive the call.
        let request = unsafe {
            WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                object.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                flags,
            )
        };
        let request = HandleGuard::new(request, "WinHttpOpenRequest")?;
        let header_text: String = headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .collect();
        let header_wide = wide(&header_text);
        let mut status: u32 = 0;
        let mut status_length: u32 = 4;
        let mut body = Vec::new();
        let mut buffer = vec![0u8; 64 * 1024];
        // SAFETY: every pointer passed below refers to a live local or a
        // NUL-terminated UTF-16 buffer that outlives the call, and every
        // handle is owned by a guard that stays alive until the end.
        unsafe {
            // GitHub asset downloads redirect to objects.githubusercontent.com.
            let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
            let _ = WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_REDIRECT_POLICY,
                ptr::from_ref(&policy).cast_mut().cast(),
                u32::try_from(size_of::<u32>()).unwrap_or(4),
            );
            if WinHttpSendRequest(
                request.0,
                header_wide.as_ptr(),
                u32::MAX,
                ptr::null_mut(),
                0,
                0,
                0,
            ) == 0
            {
                return Err(last_error("WinHttpSendRequest"));
            }
            if WinHttpReceiveResponse(request.0, ptr::null_mut()) == 0 {
                return Err(last_error("WinHttpReceiveResponse"));
            }
            if WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                ptr::null(),
                ptr::from_mut(&mut status).cast(),
                &mut status_length,
                ptr::null_mut(),
            ) == 0
            {
                return Err(last_error("WinHttpQueryHeaders"));
            }
            loop {
                let mut read: u32 = 0;
                if WinHttpReadData(
                    request.0,
                    buffer.as_mut_ptr().cast(),
                    u32::try_from(buffer.len()).unwrap_or(u32::MAX),
                    &mut read,
                ) == 0
                {
                    return Err(last_error("WinHttpReadData"));
                }
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&buffer[..read as usize]);
                if body.len() > MAX_HTTP_BODY_BYTES {
                    return Err(UpdateError::Http("the response is too large".to_string()));
                }
            }
        }
        Ok(HttpResponse {
            status: u16::try_from(status).unwrap_or(u16::MAX),
            body,
        })
    }

    /// `value` clamped to a positive `i32`; `0` selects `default`.
    fn timeout_or_default(value: u32, default: i32) -> i32 {
        if value == 0 {
            default
        } else {
            i32::try_from(value).unwrap_or(i32::MAX).max(1)
        }
    }

    impl HttpClient for WinHttpClient {
        fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, UpdateError> {
            get_with_options(url, headers, &ProxyMode::SystemAuto, 30_000, 3_600_000)
        }
    }
}

#[cfg(windows)]
pub use winhttp::WinHttpClient;
/// Routed `GET` request: [`ProxyMode`] selects direct, WinHTTP automatic or
/// explicit proxy; `timeout_ms` / `resource_timeout_ms` of `0` select the
/// defaults (30 s / 1 h).
#[cfg(windows)]
pub use winhttp::get_with_options as http_get_routed;

/// Routed `GET` request (non-Windows stub: there is no WinHTTP transport).
#[cfg(not(windows))]
pub fn http_get_routed(
    _url: &str,
    _headers: &[(&str, &str)],
    _proxy: &ProxyMode,
    _timeout_ms: u32,
    _resource_timeout_ms: u32,
) -> Result<HttpResponse, UpdateError> {
    Err(UpdateError::Http(
        "the WinHTTP transport is only available on Windows".to_string(),
    ))
}

// ---------------------------------------------------------------------------
// Install layout and pipeline (docs/06 §12.6, docs/01 P2 non-elevated update)
// ---------------------------------------------------------------------------

/// Where updates are staged and where the running app lives.
///
/// * `updates_root` is `%APPDATA%\Loop4Win\updates` (docs/09 U-20).
/// * `install_dir` is the directory holding `Loop4Win.exe` / `loop.exe`
///   (`%APPDATA%\Loop4Win\app` for an `install.ps1` install).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallLayout {
    /// Staging root (`%APPDATA%\Loop4Win\updates`).
    pub updates_root: PathBuf,
    /// Directory of the installed executables.
    pub install_dir: PathBuf,
}

impl InstallLayout {
    /// An explicit layout (tests, `-InstallDir` installs).
    pub fn new(updates_root: impl Into<PathBuf>, install_dir: impl Into<PathBuf>) -> Self {
        Self {
            updates_root: updates_root.into(),
            install_dir: install_dir.into(),
        }
    }

    /// The default layout: `%APPDATA%\Loop4Win\updates` plus the directory of
    /// the running executable (`%APPDATA%\Loop4Win\app` for installed copies).
    pub fn default_layout() -> Self {
        let updates_root = crate::paths::updates_root();
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            updates_root,
            install_dir,
        }
    }

    /// The staging directory of `version` (`<updates_root>\<version>`).
    pub fn version_dir(&self, version: &str) -> PathBuf {
        self.updates_root.join(sanitize_version(version))
    }
}

/// Makes a version string safe to use as a directory name.
fn sanitize_version(version: &str) -> String {
    let cleaned: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "update".to_string()
    } else {
        cleaned
    }
}

/// An extracted update, ready to be moved into the install directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedUpdate {
    /// The version that was staged.
    pub version: String,
    /// The extraction directory (`<updates_root>\<version>\extract`).
    pub staging_dir: PathBuf,
    /// The new `Loop4Win.exe`.
    pub new_app_exe: PathBuf,
    /// The new `loop.exe`, when the archive ships one.
    pub new_cli_exe: Option<PathBuf>,
}

/// What [`Updater::apply`] replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallReport {
    /// The installed version.
    pub version: String,
    /// The directory the executables were installed into.
    pub install_dir: PathBuf,
    /// The files that were replaced.
    pub replaced: Vec<PathBuf>,
    /// The previous files, renamed aside (`*.old`). They may still be in use by
    /// the running process and are removed by [`cleanup_stale_backups`] on the
    /// next start.
    pub backups: Vec<PathBuf>,
}

/// The result of a full [`Updater::run`] pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateRun {
    /// Update checks are disabled.
    Disabled,
    /// The running version is already the newest.
    UpToDate {
        /// The newest version on the channel.
        latest: String,
    },
    /// The newest release has no `sha256:`-verifiable `.zip` asset.
    NoAsset {
        /// The release version that was skipped.
        version: String,
    },
    /// A new version was downloaded, verified and installed.
    Installed(Box<InstallReport>),
}

/// The update pipeline: check → download → verify → stage → replace.
pub struct Updater<C: HttpClient> {
    client: C,
    policy: UpdatePolicy,
    current: CurrentVersion,
    layout: InstallLayout,
    feed_url: String,
}

impl<C: HttpClient> Updater<C> {
    /// A pipeline using the channel's GitHub feed (overridable with
    /// `LOOP_UPDATE_FEED_URL`).
    pub fn new(
        client: C,
        policy: UpdatePolicy,
        current: CurrentVersion,
        layout: InstallLayout,
    ) -> Self {
        let feed_url = std::env::var(FEED_URL_ENV)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| policy.channel().feed_url().to_string());
        Self::with_feed_url(client, policy, current, layout, feed_url)
    }

    /// A pipeline using an explicit feed URL (tests, mirrors).
    pub fn with_feed_url(
        client: C,
        policy: UpdatePolicy,
        current: CurrentVersion,
        layout: InstallLayout,
        feed_url: impl Into<String>,
    ) -> Self {
        Self {
            client,
            policy,
            current,
            layout,
            feed_url: feed_url.into(),
        }
    }

    /// The feed URL this pipeline queries.
    pub fn feed_url(&self) -> &str {
        &self.feed_url
    }

    /// The layout this pipeline installs into.
    pub fn layout(&self) -> &InstallLayout {
        &self.layout
    }

    /// Fetches the feed and evaluates it (`docs/06` §12.4).
    pub fn check(&self) -> Result<UpdateCheck, UpdateError> {
        if !self.policy.updates_enabled || skip_update_check() {
            return Ok(UpdateCheck::Disabled);
        }
        let headers = request_headers();
        let response = self.client.get(&self.feed_url, &headers)?;
        ensure_success(&response, &self.feed_url)?;
        let feed = std::str::from_utf8(&response.body)?;
        check_for_update(feed, &self.current, &self.policy)
    }

    /// Downloads the `.zip` asset of `manifest`.
    pub fn download(&self, manifest: &UpdateManifest) -> Result<Vec<u8>, UpdateError> {
        let response = self
            .client
            .get(&manifest.download_url, &request_headers())?;
        ensure_success(&response, &manifest.download_url)?;
        Ok(response.body)
    }

    /// Checks the download size and the `sha256:` digest (`docs/06` §12.6
    /// step 1).
    pub fn verify(&self, archive: &[u8], manifest: &UpdateManifest) -> Result<(), UpdateError> {
        verify_download(archive, manifest)
    }

    /// Extracts `archive` into `<updates_root>\<version>\extract` and locates
    /// the executables (`docs/06` §12.6 step 2).
    pub fn stage(
        &self,
        archive: &[u8],
        manifest: &UpdateManifest,
    ) -> Result<StagedUpdate, UpdateError> {
        let version_dir = self.layout.version_dir(&manifest.version);
        if version_dir.exists() {
            fs::remove_dir_all(&version_dir)?;
        }
        let extract_dir = version_dir.join("extract");
        fs::create_dir_all(&extract_dir)?;
        extract_zip(archive, &extract_dir)?;
        let new_app_exe = find_file(&extract_dir, LOOP_APP_EXE)
            .ok_or_else(|| UpdateError::MissingFile(LOOP_APP_EXE.to_string()))?;
        let new_cli_exe = find_file(&extract_dir, LOOP_CLI_EXE);
        Ok(StagedUpdate {
            version: manifest.version.clone(),
            staging_dir: extract_dir,
            new_app_exe,
            new_cli_exe,
        })
    }

    /// Replaces the installed executables with the staged ones.
    ///
    /// Non-elevated strategy: the new file is copied next to the target as
    /// `<name>.new`, the current file is renamed to `<name>.old` (Windows
    /// allows renaming a running executable) and the new file is moved into
    /// place. If the move fails, the backup is renamed back. The `.old` files
    /// are removed by [`cleanup_stale_backups`] on the next start because a
    /// still running image cannot be deleted.
    pub fn apply(&self, staged: &StagedUpdate) -> Result<InstallReport, UpdateError> {
        fs::create_dir_all(&self.layout.install_dir)?;
        let mut replacements: Vec<(&Path, &str)> =
            vec![(staged.new_app_exe.as_path(), LOOP_APP_EXE)];
        if let Some(new_cli_exe) = staged.new_cli_exe.as_deref() {
            replacements.push((new_cli_exe, LOOP_CLI_EXE));
        }
        let mut replaced = Vec::new();
        let mut backups = Vec::new();
        for (source, file_name) in replacements {
            let target = self.layout.install_dir.join(file_name);
            let backup = replace_file(source, &target)?;
            replaced.push(target);
            if let Some(backup) = backup {
                backups.push(backup);
            }
        }
        Ok(InstallReport {
            version: staged.version.clone(),
            install_dir: self.layout.install_dir.clone(),
            replaced,
            backups,
        })
    }

    /// Runs the whole pipeline.
    pub fn run(&self) -> Result<UpdateRun, UpdateError> {
        match self.check()? {
            UpdateCheck::Disabled => Ok(UpdateRun::Disabled),
            UpdateCheck::UpToDate { latest, .. } => Ok(UpdateRun::UpToDate { latest }),
            UpdateCheck::NoAsset { version } => Ok(UpdateRun::NoAsset { version }),
            UpdateCheck::Available(manifest) => {
                let archive = self.download(&manifest)?;
                self.verify(&archive, &manifest)?;
                let staged = self.stage(&archive, &manifest)?;
                let report = self.apply(&staged)?;
                Ok(UpdateRun::Installed(Box::new(report)))
            }
        }
    }
}

/// Checks the download size and the `sha256:` digest (`docs/06` §12.6 step 1).
///
/// Rejects archives smaller than [`MIN_DOWNLOAD_BYTES`], an archive whose
/// length differs from `manifest.size` (when the feed announced one) and a
/// digest mismatch against `manifest.checksums.zip`.
pub fn verify_download(archive: &[u8], manifest: &UpdateManifest) -> Result<(), UpdateError> {
    if archive.len() < MIN_DOWNLOAD_BYTES {
        return Err(UpdateError::IncompleteDownload {
            size: archive.len(),
        });
    }
    if manifest.size > 0 && archive.len() as u64 != manifest.size {
        return Err(UpdateError::SizeMismatch {
            expected: manifest.size,
            actual: archive.len() as u64,
        });
    }
    verify_sha256(archive, &manifest.checksums.zip)
}

fn ensure_success(response: &HttpResponse, url: &str) -> Result<(), UpdateError> {
    if (200..300).contains(&response.status) {
        Ok(())
    } else {
        Err(UpdateError::HttpStatus {
            status: response.status,
            url: url.to_string(),
        })
    }
}

/// Recursively finds a file by name (case-insensitive) under `root`.
pub fn find_file(root: &Path, name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    let mut directories = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = entry.file_type().ok()?;
        if file_type.is_dir() {
            directories.push(path);
        } else if entry
            .file_name()
            .to_str()
            .is_some_and(|file_name| file_name.eq_ignore_ascii_case(name))
        {
            return Some(path);
        }
    }
    directories
        .into_iter()
        .find_map(|directory| find_file(&directory, name))
}

/// Appends `suffix` to the file name of `path` (`Loop4Win.exe` → `Loop4Win.exe.old`).
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Copies `source` over `target`, renaming the existing `target` aside first.
/// Returns the backup path when a previous file existed.
fn replace_file(source: &Path, target: &Path) -> Result<Option<PathBuf>, UpdateError> {
    let parent = target
        .parent()
        .ok_or_else(|| UpdateError::Io(std::io::Error::other("target has no parent directory")))?;
    fs::create_dir_all(parent)?;
    let staged_path = with_suffix(target, ".new");
    fs::copy(source, &staged_path)?;
    let backup = if target.exists() {
        let backup = with_suffix(target, ".old");
        if backup.exists() {
            let _ = fs::remove_file(&backup);
        }
        if let Err(error) = fs::rename(target, &backup) {
            let _ = fs::remove_file(&staged_path);
            return Err(UpdateError::Io(error));
        }
        Some(backup)
    } else {
        None
    };
    if let Err(error) = fs::rename(&staged_path, target) {
        let _ = fs::remove_file(&staged_path);
        if let Some(backup) = &backup {
            let _ = fs::rename(backup, target);
        }
        return Err(UpdateError::Io(error));
    }
    Ok(backup)
}

/// Cleans `*.old` / `*.new` leftovers from earlier updates in `install_dir`.
///
/// A backup of the running executable cannot be deleted while the process is
/// alive; this is retried on the next start. If an interrupted update left the
/// target executable missing, a complete `.new` file is promoted first (or the
/// `.old` backup restored), so a crash between the two renames never leaves the
/// installation broken. Returns how many leftover entries were removed or
/// restored.
pub fn cleanup_stale_backups(install_dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(install_dir) else {
        return 0;
    };
    let entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    let mut handled = 0;
    // Promote complete `.new` files first; an interrupted apply leaves
    // `<name>.new` next to `<name>.old` when the target was already renamed away.
    for path in &entries {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(target_name) = name.strip_suffix(".new") else {
            continue;
        };
        let target = install_dir.join(target_name);
        if target.exists() {
            if fs::remove_file(path).is_ok() {
                handled += 1;
            }
        } else if fs::rename(path, &target).is_ok() {
            handled += 1;
        }
    }
    // Remove backups whose target now exists; otherwise restore the backup.
    for path in &entries {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let target_name = name
            .strip_suffix(".old")
            .or_else(|| name.split_once(".old-").map(|(prefix, _)| prefix));
        let Some(target_name) = target_name else {
            continue;
        };
        let target = install_dir.join(target_name);
        if target.exists() {
            if fs::remove_file(path).is_ok() {
                handled += 1;
            }
        } else if fs::rename(path, &target).is_ok() {
            handled += 1;
        }
    }
    handled
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};

    static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

    /// A unique directory under `<workspace>/target/test-tmp` (`LOOP_TEST_TMP`
    /// overrides the base) that is removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let counter = NEXT_TEMP.fetch_add(1, AtomicOrdering::Relaxed);
            let base = std::env::var_os("LOOP_TEST_TMP")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp")
                });
            let path = base.join(format!(
                "loop-updater-{tag}-{}-{counter}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Builds a ZIP archive from `(name, data, deflate)` entries.
    fn build_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut archive = Vec::new();
        let mut central = Vec::new();
        for (name, data, deflate) in entries {
            let mut checker = flate2::Crc::new();
            checker.update(data);
            let crc = checker.sum();
            let (method, payload) = if *deflate {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(data).expect("deflate");
                (METHOD_DEFLATE, encoder.finish().expect("finish deflate"))
            } else {
                (METHOD_STORED, data.to_vec())
            };
            let local_offset = archive.len() as u32;
            let name_bytes = name.as_bytes();
            let compressed_size = payload.len() as u32;
            let uncompressed_size = data.len() as u32;
            let name_length = name_bytes.len() as u16;

            archive.extend_from_slice(&LOCAL_SIGNATURE.to_le_bytes());
            archive.extend_from_slice(&20u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&method.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&crc.to_le_bytes());
            archive.extend_from_slice(&compressed_size.to_le_bytes());
            archive.extend_from_slice(&uncompressed_size.to_le_bytes());
            archive.extend_from_slice(&name_length.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(name_bytes);
            archive.extend_from_slice(&payload);

            central.extend_from_slice(&CENTRAL_SIGNATURE.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&compressed_size.to_le_bytes());
            central.extend_from_slice(&uncompressed_size.to_le_bytes());
            central.extend_from_slice(&name_length.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let central_offset = archive.len() as u32;
        let central_size = central.len() as u32;
        archive.extend_from_slice(&central);
        let count = entries.len() as u16;
        archive.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&count.to_le_bytes());
        archive.extend_from_slice(&count.to_le_bytes());
        archive.extend_from_slice(&central_size.to_le_bytes());
        archive.extend_from_slice(&central_offset.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive
    }

    /// Serves canned responses and records the requested URLs.
    #[derive(Default)]
    struct FakeClient {
        routes: Mutex<HashMap<String, HttpResponse>>,
        calls: Mutex<Vec<String>>,
    }

    impl FakeClient {
        fn new(routes: &[(&str, HttpResponse)]) -> Self {
            let mut map = HashMap::new();
            for (url, response) in routes {
                map.insert((*url).to_string(), response.clone());
            }
            Self {
                routes: Mutex::new(map),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("calls lock").clone()
        }
    }

    impl HttpClient for FakeClient {
        fn get(&self, url: &str, _headers: &[(&str, &str)]) -> Result<HttpResponse, UpdateError> {
            self.calls.lock().expect("calls lock").push(url.to_string());
            self.routes
                .lock()
                .expect("routes lock")
                .get(url)
                .cloned()
                .ok_or_else(|| UpdateError::Http(format!("unexpected URL {url}")))
        }
    }

    fn release_json(
        tag: &str,
        name: &str,
        prerelease: bool,
        zip_url: &str,
        digest: &str,
        size: u64,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": 1,
            "tag_name": tag,
            "name": name,
            "body": "## Changes\n- something",
            "prerelease": prerelease,
            "draft": false,
            "created_at": "2027-01-01T00:00:00Z",
            "updated_at": "2027-01-01T00:00:00Z",
            "published_at": "2027-01-01T00:00:00Z",
            "assets": [
                {
                    "name": "notes.txt",
                    "browser_download_url": "https://example.invalid/notes.txt",
                    "size": 5
                },
                {
                    "name": "Loop4Win.zip",
                    "browser_download_url": zip_url,
                    "size": size,
                    "digest": digest
                }
            ]
        })
    }

    fn policy(include_development_versions: bool) -> UpdatePolicy {
        UpdatePolicy {
            updates_enabled: true,
            automatically_update: false,
            include_development_versions,
        }
    }

    fn install_fixture(temp: &TempDir) -> (PathBuf, PathBuf) {
        let updates_root = temp.path().join("updates");
        let install_dir = temp.path().join("install");
        fs::create_dir_all(&install_dir).expect("install dir");
        fs::write(install_dir.join(LOOP_APP_EXE), b"old app").expect("old app");
        fs::write(install_dir.join(LOOP_CLI_EXE), b"old cli").expect("old cli");
        (updates_root, install_dir)
    }

    // -- SHA-256 ------------------------------------------------------------

    #[test]
    fn sha256_matches_the_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"The quick brown fox jumps over the lazy dog"),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // 1,000,000 × 'a', one-shot and streamed in odd-sized chunks.
        let megabyte = vec![b'a'; 1_000_000];
        let expected = "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0";
        assert_eq!(sha256_hex(&megabyte), expected);
        let mut hasher = Sha256::new();
        for chunk in megabyte.chunks(7_777) {
            hasher.update(chunk);
        }
        assert_eq!(hasher.finalize_hex(), expected);
    }

    #[test]
    fn verify_sha256_accepts_a_prefix_and_any_case() {
        let digest = sha256_hex(b"loop");
        assert!(verify_sha256(b"loop", &digest).is_ok());
        assert!(verify_sha256(b"loop", &format!("sha256:{digest}")).is_ok());
        assert!(verify_sha256(b"loop", &format!("SHA256:{}", digest.to_ascii_uppercase())).is_ok());
        let error = verify_sha256(b"other", &digest).expect_err("mismatch");
        assert!(matches!(error, UpdateError::ChecksumMismatch { .. }));
    }

    #[test]
    fn sha256_file_streams_the_file_contents() {
        let temp = TempDir::new("sha-file");
        let path = temp.path().join("payload.bin");
        let data: Vec<u8> = (0..(3 * 1024 * 1024 + 17))
            .map(|index| (index % 251) as u8)
            .collect();
        fs::write(&path, &data).expect("write payload");
        assert_eq!(sha256_file(&path).expect("hash file"), sha256_hex(&data));
    }

    // -- Feed parsing -------------------------------------------------------

    #[test]
    fn feed_parsing_selects_the_channel_release() {
        let archive = build_zip(&[("Loop4Win.exe", &[b'A'; 2048], true)]);
        let digest = format!("sha256:{}", sha256_hex(&archive));
        let size = archive.len() as u64;
        let stable = release_json(
            "v1.1.0",
            "v1.1.0",
            false,
            "https://example.invalid/stable.zip",
            &digest,
            size,
        );
        let dev = release_json(
            "dev",
            "🧪 1.2.0 (42)",
            true,
            "https://example.invalid/dev.zip",
            &digest,
            size,
        );
        let feed = serde_json::Value::Array(vec![stable.clone(), dev]).to_string();

        let parsed = parse_feed(&stable.to_string(), UpdateChannel::Stable).expect("stable");
        assert_eq!(parsed.tag_name, "v1.1.0");
        assert!(!parsed.prerelease);

        let parsed = parse_feed(&feed, UpdateChannel::Stable).expect("stable from list");
        assert_eq!(parsed.tag_name, "v1.1.0");

        let parsed = parse_feed(&feed, UpdateChannel::Development).expect("development");
        assert!(parsed.prerelease);
        let manifest =
            manifest_from_release(&parsed, UpdateChannel::Development).expect("manifest");
        assert_eq!(manifest.version, "1.2.0");
        assert_eq!(manifest.build_number, 42);
        assert_eq!(manifest.channel, UpdateChannel::Development);
        assert_eq!(manifest.download_url, "https://example.invalid/dev.zip");
        assert_eq!(manifest.checksums.zip, sha256_hex(&archive));
        assert_eq!(manifest.release_notes.title, "🧪 1.2.0 (42)");
        assert_eq!(
            manifest.published_at.as_deref(),
            Some("2027-01-01T00:00:00Z")
        );

        assert_eq!(
            parse_development_banner("🧪 2.0.1 (7)"),
            Some(("2.0.1".to_string(), 7))
        );
        assert_eq!(parse_development_banner("no banner"), None);
        let mut unbannered = parsed.clone();
        unbannered.name = None;
        assert_eq!(release_version(&unbannered), ("0.0.0".to_string(), 0));
    }

    #[test]
    fn releases_without_a_sha256_zip_are_skipped() {
        let current = CurrentVersion::new("0.1.0", 0);
        let bad_digest = release_json(
            "v1.1.0",
            "v1.1.0",
            false,
            "https://example.invalid/x.zip",
            "md5:abc",
            10,
        );
        assert_eq!(
            check_for_update(&bad_digest.to_string(), &current, &policy(false)).expect("check"),
            UpdateCheck::NoAsset {
                version: "v1.1.0".to_string()
            }
        );

        let mut no_zip = release_json(
            "v1.1.0",
            "v1.1.0",
            false,
            "https://example.invalid/x.zip",
            "sha256:00",
            10,
        );
        no_zip["assets"] = serde_json::json!([{
            "name": "readme.txt",
            "browser_download_url": "https://example.invalid/readme.txt",
            "size": 1
        }]);
        assert_eq!(
            check_for_update(&no_zip.to_string(), &current, &policy(false)).expect("check"),
            UpdateCheck::NoAsset {
                version: "v1.1.0".to_string()
            }
        );

        let prerelease = release_json(
            "v1.2.0",
            "🧪 1.2.0 (1)",
            true,
            "https://example.invalid/x.zip",
            "sha256:00",
            10,
        );
        assert!(matches!(
            parse_feed(&prerelease.to_string(), UpdateChannel::Stable),
            Err(UpdateError::NoRelease)
        ));
        let only_stable =
            serde_json::json!([{"tag_name": "v1.0.0", "prerelease": false}]).to_string();
        assert!(matches!(
            parse_feed(&only_stable, UpdateChannel::Development),
            Err(UpdateError::NoRelease)
        ));
    }

    #[test]
    fn version_comparison_is_numeric_and_build_aware() {
        assert!(is_newer("1.10.0", 0, "1.9.0", 0));
        assert!(is_newer("v1.2.0", 0, "1.1.9", 0));
        assert!(!is_newer("0.9.9", 0, "1.0.0", 0));
        assert!(!is_newer("1.0.0", 0, "1.0.0", 5));
        assert!(is_newer("1.0.0", 6, "1.0.0", 5));
        assert!(!is_newer("1.0.0", 5, "1.0.0", 5));
        // Without compile-time build metadata (current build 0), a same-version
        // development build must not be re-offered forever.
        assert!(!is_newer("1.0.0", 1, "1.0.0", 0));
        assert!(is_newer("1.0.0", 2, "1.0.0", 1));
        assert_eq!(compare_versions("1.2.3", "1.2.3"), Ordering::Equal);
        assert_eq!(compare_versions("1.2", "1.2.0"), Ordering::Equal);
        assert_eq!(compare_versions("1.3", "1.2.9"), Ordering::Greater);
        assert_eq!(compare_versions("1.2.9", "1.3"), Ordering::Less);
    }

    #[test]
    fn check_for_update_honours_the_settings_switches() {
        let archive = build_zip(&[("Loop4Win.exe", &[b'A'; 2048], true)]);
        let digest = format!("sha256:{}", sha256_hex(&archive));
        let feed = release_json(
            "v1.1.0",
            "v1.1.0",
            false,
            "https://example.invalid/x.zip",
            &digest,
            archive.len() as u64,
        )
        .to_string();
        let current = CurrentVersion::new("0.1.0", 0);

        let disabled = UpdatePolicy {
            updates_enabled: false,
            ..policy(false)
        };
        assert_eq!(
            check_for_update(&feed, &current, &disabled).expect("disabled"),
            UpdateCheck::Disabled
        );

        let available = check_for_update(&feed, &current, &policy(false)).expect("available");
        let manifest = available.manifest().expect("manifest");
        assert_eq!(manifest.version, "v1.1.0");
        assert_eq!(manifest.size, archive.len() as u64);
        assert_eq!(manifest.checksums.zip, sha256_hex(&archive));

        let up_to_date = check_for_update(&feed, &CurrentVersion::new("1.1.0", 0), &policy(false))
            .expect("up to date");
        assert!(matches!(up_to_date, UpdateCheck::UpToDate { .. }));
    }

    #[test]
    fn settings_map_to_the_update_policy() {
        let mut settings = loop_core::config::Settings::default();
        assert_eq!(
            UpdatePolicy::from(&settings),
            UpdatePolicy {
                updates_enabled: true,
                automatically_update: false,
                include_development_versions: false,
            }
        );
        assert_eq!(
            UpdatePolicy::from(&settings).channel(),
            UpdateChannel::Stable
        );
        settings.updates_enabled = false;
        settings.automatically_update = true;
        settings.include_development_versions = true;
        let mapped = UpdatePolicy::from(&settings);
        assert!(!mapped.updates_enabled);
        assert!(mapped.automatically_update);
        assert_eq!(mapped.channel(), UpdateChannel::Development);
        assert_eq!(mapped.channel().feed_url(), DEVELOPMENT_FEED_URL);
    }

    #[test]
    fn skip_environment_values_are_recognised() {
        assert!(skip_update_check_env(Some("1")));
        assert!(skip_update_check_env(Some("TRUE")));
        assert!(skip_update_check_env(Some(" yes ")));
        assert!(!skip_update_check_env(Some("0")));
        assert!(!skip_update_check_env(Some("")));
        assert!(!skip_update_check_env(None));
    }

    // -- ZIP ----------------------------------------------------------------

    #[test]
    fn zip_entries_are_extracted_for_stored_and_deflated_methods() {
        let temp = TempDir::new("zip");
        let payload: Vec<u8> = (0..5000).map(|index| (index % 7) as u8).collect();
        let archive = build_zip(&[
            ("Loop4Win/", &[], false),
            ("Loop4Win/Loop4Win.exe", b"app-bytes", false),
            ("Loop4Win/assets/icon.ico", &payload, true),
            ("Loop4Win\\loop.exe", b"cli-bytes", true),
        ]);
        let entries = read_zip(&archive).expect("read zip");
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[2].data, payload);

        let out = temp.path().join("out");
        let written = extract_zip(&archive, &out).expect("extract");
        assert_eq!(written.len(), 3);
        assert_eq!(
            fs::read(out.join("Loop4Win").join("Loop4Win.exe")).expect("app"),
            b"app-bytes"
        );
        assert_eq!(
            fs::read(out.join("Loop4Win").join("assets").join("icon.ico")).expect("icon"),
            payload
        );
        assert_eq!(
            fs::read(out.join("Loop4Win").join("loop.exe")).expect("cli"),
            b"cli-bytes"
        );
    }

    #[test]
    fn zip_extraction_rejects_path_traversal() {
        let temp = TempDir::new("zip-evil");
        let archive = build_zip(&[("../evil.txt", b"nope", false)]);
        let error = extract_zip(&archive, &temp.path().join("out")).expect_err("traversal");
        assert!(matches!(error, UpdateError::Zip(_)));
        assert!(!temp.path().join("evil.txt").exists());
        assert!(sanitize_entry_path("/absolute.txt").is_err());
        assert!(sanitize_entry_path("C:/windows/system32/evil.dll").is_err());
        assert!(sanitize_entry_path("a/../../b").is_err());
        assert!(sanitize_entry_path("dir/").expect("directory").is_none());
        assert_eq!(
            sanitize_entry_path("dir/file.txt").expect("file"),
            Some(PathBuf::from("dir").join("file.txt"))
        );
    }

    #[test]
    fn urls_are_split_into_host_port_and_path() {
        let parts = split_url(STABLE_FEED_URL).expect("url");
        assert!(parts.secure);
        assert_eq!(parts.host, "api.github.com");
        assert_eq!(parts.port, 443);
        assert_eq!(parts.path, "/repos/exrun/Loop4Win/releases/latest");

        let parts = split_url("http://127.0.0.1:8080/feed").expect("url");
        assert!(!parts.secure);
        assert_eq!(parts.host, "127.0.0.1");
        assert_eq!(parts.port, 8080);
        assert_eq!(parts.path, "/feed");

        assert_eq!(split_url("https://example.invalid").expect("url").path, "/");
        assert!(split_url("ftp://example.invalid/x").is_err());
        assert!(split_url("https://example.invalid:notaport/x").is_err());
    }

    // -- Pipeline -----------------------------------------------------------

    #[test]
    fn simulated_feed_completes_check_download_verify_and_replace() {
        let temp = TempDir::new("pipeline");
        let (updates_root, install_dir) = install_fixture(&temp);
        let new_app = vec![b'A'; 4096];
        let new_cli = b"new cli".to_vec();
        let icon = vec![0u8; 64];
        let archive = build_zip(&[
            ("Loop4Win/Loop4Win.exe", &new_app, false),
            ("Loop4Win/loop.exe", &new_cli, true),
            ("Loop4Win/assets/icon.ico", &icon, false),
        ]);
        assert!(archive.len() >= MIN_DOWNLOAD_BYTES);
        let zip_url = "https://example.invalid/releases/Loop4Win-1.1.0.zip";
        let digest = format!("sha256:{}", sha256_hex(&archive));
        let feed = release_json(
            "1.1.0",
            "1.1.0",
            false,
            zip_url,
            &digest,
            archive.len() as u64,
        )
        .to_string();
        let client = FakeClient::new(&[
            (
                STABLE_FEED_URL,
                HttpResponse {
                    status: 200,
                    body: feed.into_bytes(),
                },
            ),
            (
                zip_url,
                HttpResponse {
                    status: 200,
                    body: archive,
                },
            ),
        ]);
        let layout = InstallLayout::new(&updates_root, &install_dir);
        let updater = Updater::with_feed_url(
            client,
            policy(false),
            CurrentVersion::new("0.1.0", 0),
            layout,
            STABLE_FEED_URL,
        );

        let report = match updater.run().expect("update run") {
            UpdateRun::Installed(report) => report,
            other => panic!("expected an installed update, got {other:?}"),
        };
        assert_eq!(report.version, "1.1.0");
        assert_eq!(report.install_dir, install_dir);
        assert_eq!(
            report.replaced,
            vec![
                install_dir.join(LOOP_APP_EXE),
                install_dir.join(LOOP_CLI_EXE)
            ]
        );
        assert_eq!(report.backups.len(), 2);
        assert_eq!(
            fs::read(install_dir.join(LOOP_APP_EXE)).expect("new app"),
            new_app
        );
        assert_eq!(
            fs::read(install_dir.join(LOOP_CLI_EXE)).expect("new cli"),
            new_cli
        );
        // The previous executables are renamed aside (`*.old`): a running image
        // cannot be deleted, so the next start cleans them up.
        let backup = install_dir.join("Loop4Win.exe.old");
        assert_eq!(fs::read(&backup).expect("backup"), b"old app");
        assert_eq!(cleanup_stale_backups(&install_dir), 2);
        assert!(!backup.exists());
        // The extraction stays under %APPDATA%\Loop4Win\updates\<version>\extract.
        let staged_exe = updates_root
            .join("1.1.0")
            .join("extract")
            .join("Loop4Win")
            .join(LOOP_APP_EXE);
        assert_eq!(fs::read(staged_exe).expect("staged app"), new_app);
        // Feed and archive were each requested exactly once.
        assert_eq!(
            updater.client.calls(),
            vec![STABLE_FEED_URL.to_string(), zip_url.to_string()]
        );
    }

    #[test]
    fn a_tampered_download_is_rejected_without_replacing_the_installed_files() {
        let temp = TempDir::new("tampered");
        let (updates_root, install_dir) = install_fixture(&temp);
        let archive = build_zip(&[("Loop4Win/Loop4Win.exe", &vec![b'B'; 4096], false)]);
        let zip_url = "https://example.invalid/releases/Loop4Win-1.1.0.zip";
        // The feed advertises the digest of different content.
        let wrong_digest = format!("sha256:{}", sha256_hex(b"not the archive"));
        let feed = release_json("1.1.0", "1.1.0", false, zip_url, &wrong_digest, 0).to_string();
        let client = FakeClient::new(&[
            (
                STABLE_FEED_URL,
                HttpResponse {
                    status: 200,
                    body: feed.into_bytes(),
                },
            ),
            (
                zip_url,
                HttpResponse {
                    status: 200,
                    body: archive,
                },
            ),
        ]);
        let layout = InstallLayout::new(&updates_root, &install_dir);
        let updater = Updater::with_feed_url(
            client,
            policy(false),
            CurrentVersion::new("0.1.0", 0),
            layout,
            STABLE_FEED_URL,
        );
        let error = updater.run().expect_err("checksum mismatch");
        assert!(matches!(error, UpdateError::ChecksumMismatch { .. }));
        assert_eq!(
            fs::read(install_dir.join(LOOP_APP_EXE)).expect("old app"),
            b"old app"
        );
        assert_eq!(
            fs::read(install_dir.join(LOOP_CLI_EXE)).expect("old cli"),
            b"old cli"
        );
        assert!(!install_dir.join("Loop4Win.exe.old").exists());
    }

    #[test]
    fn development_update_is_installed_from_the_prerelease_feed() {
        let temp = TempDir::new("dev");
        let (updates_root, install_dir) = install_fixture(&temp);
        let new_app = vec![b'D'; 4096];
        let archive = build_zip(&[("Loop4Win.exe", &new_app, false)]);
        let zip_url = "https://example.invalid/releases/dev.zip";
        let digest = format!("sha256:{}", sha256_hex(&archive));
        let stable = release_json(
            "1.1.0",
            "1.1.0",
            false,
            "https://example.invalid/releases/stable.zip",
            &digest,
            archive.len() as u64,
        );
        let dev = release_json(
            "dev-build",
            "🧪 1.2.0 (42)",
            true,
            zip_url,
            &digest,
            archive.len() as u64,
        );
        let feed = serde_json::Value::Array(vec![stable, dev]).to_string();
        let client = FakeClient::new(&[
            (
                DEVELOPMENT_FEED_URL,
                HttpResponse {
                    status: 200,
                    body: feed.into_bytes(),
                },
            ),
            (
                zip_url,
                HttpResponse {
                    status: 200,
                    body: archive,
                },
            ),
        ]);
        let layout = InstallLayout::new(&updates_root, &install_dir);
        let updater = Updater::with_feed_url(
            client,
            policy(true),
            CurrentVersion::new("1.1.0", 0),
            layout,
            DEVELOPMENT_FEED_URL,
        );
        let report = match updater.run().expect("dev update") {
            UpdateRun::Installed(report) => report,
            other => panic!("expected an installed update, got {other:?}"),
        };
        assert_eq!(report.version, "1.2.0");
        // The archive only ships Loop4Win.exe, so loop.exe is left untouched.
        assert_eq!(report.replaced, vec![install_dir.join(LOOP_APP_EXE)]);
        assert_eq!(
            fs::read(install_dir.join(LOOP_APP_EXE)).expect("new app"),
            new_app
        );
        assert_eq!(
            fs::read(install_dir.join(LOOP_CLI_EXE)).expect("old cli"),
            b"old cli"
        );
        assert!(updates_root.join("1.2.0").join("extract").is_dir());
        // The build 42 is newer than build 0, so the update stays available.
        let manifest = updater
            .check()
            .expect("check")
            .manifest()
            .cloned()
            .expect("manifest");
        assert_eq!(manifest.version, "1.2.0");
        assert_eq!(manifest.build_number, 42);
    }

    #[test]
    fn up_to_date_and_disabled_runs_touch_nothing() {
        let temp = TempDir::new("uptodate");
        let (updates_root, install_dir) = install_fixture(&temp);
        let archive = build_zip(&[("Loop4Win/Loop4Win.exe", &vec![b'U'; 2048], true)]);
        let digest = format!("sha256:{}", sha256_hex(&archive));
        let feed = release_json(
            "1.1.0",
            "1.1.0",
            false,
            "https://example.invalid/x.zip",
            &digest,
            archive.len() as u64,
        )
        .to_string();
        let layout = InstallLayout::new(&updates_root, &install_dir);

        let current = FakeClient::new(&[(
            STABLE_FEED_URL,
            HttpResponse {
                status: 200,
                body: feed.into_bytes(),
            },
        )]);
        let updater = Updater::with_feed_url(
            current,
            policy(false),
            CurrentVersion::new("1.1.0", 0),
            layout.clone(),
            STABLE_FEED_URL,
        );
        assert_eq!(
            updater.run().expect("up to date run"),
            UpdateRun::UpToDate {
                latest: "1.1.0".to_string()
            }
        );
        assert_eq!(
            fs::read(install_dir.join(LOOP_APP_EXE)).expect("old app"),
            b"old app"
        );

        // Disabled: no HTTP call at all.
        let disabled_client = FakeClient::default();
        let updater = Updater::with_feed_url(
            disabled_client,
            UpdatePolicy {
                updates_enabled: false,
                ..policy(false)
            },
            CurrentVersion::new("0.1.0", 0),
            layout,
            STABLE_FEED_URL,
        );
        assert_eq!(updater.run().expect("disabled run"), UpdateRun::Disabled);
        assert!(updater.client.calls().is_empty());
    }

    #[test]
    fn non_success_status_and_missing_files_are_reported() {
        let temp = TempDir::new("errors");
        let (updates_root, install_dir) = install_fixture(&temp);
        let layout = InstallLayout::new(&updates_root, &install_dir);

        let not_found = FakeClient::new(&[(
            STABLE_FEED_URL,
            HttpResponse {
                status: 404,
                body: b"{\"message\":\"Not Found\"}".to_vec(),
            },
        )]);
        let updater = Updater::with_feed_url(
            not_found,
            policy(false),
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
            STABLE_FEED_URL,
        );
        let error = updater.check().expect_err("404");
        assert!(matches!(error, UpdateError::HttpStatus { status: 404, .. }));

        // An archive without Loop4Win.exe is rejected at the staging step.
        let archive = build_zip(&[("Loop4Win/readme.txt", &vec![b'R'; 2048], false)]);
        let zip_url = "https://example.invalid/releases/empty.zip";
        let digest = format!("sha256:{}", sha256_hex(&archive));
        let feed = release_json(
            "1.1.0",
            "1.1.0",
            false,
            zip_url,
            &digest,
            archive.len() as u64,
        )
        .to_string();
        let client = FakeClient::new(&[
            (
                STABLE_FEED_URL,
                HttpResponse {
                    status: 200,
                    body: feed.into_bytes(),
                },
            ),
            (
                zip_url,
                HttpResponse {
                    status: 200,
                    body: archive,
                },
            ),
        ]);
        let updater = Updater::with_feed_url(
            client,
            policy(false),
            CurrentVersion::new("0.1.0", 0),
            layout,
            STABLE_FEED_URL,
        );
        let error = updater.run().expect_err("missing exe");
        assert!(matches!(error, UpdateError::MissingFile(name) if name == LOOP_APP_EXE));
    }

    #[test]
    fn cleanup_recovers_an_interrupted_replacement() {
        let temp = TempDir::new("recover");
        let dir = temp.path().join("install");
        fs::create_dir_all(&dir).expect("install dir");
        // Interrupted between renaming the target to `.old` and moving `.new`
        // into place: the new app is complete, the CLI only has its backup.
        fs::write(dir.join("Loop4Win.exe.old"), b"old app").expect("old app");
        fs::write(dir.join("Loop4Win.exe.new"), b"new app").expect("new app");
        fs::write(dir.join("loop.exe.old"), b"old cli").expect("old cli");
        assert_eq!(cleanup_stale_backups(&dir), 3);
        assert_eq!(
            fs::read(dir.join("Loop4Win.exe")).expect("promoted app"),
            b"new app"
        );
        assert_eq!(
            fs::read(dir.join("loop.exe")).expect("restored cli"),
            b"old cli"
        );
        assert!(!dir.join("Loop4Win.exe.old").exists());
        assert!(!dir.join("Loop4Win.exe.new").exists());
        assert!(!dir.join("loop.exe.old").exists());
    }

    // -- Proxy routing / verification ---------------------------------------

    #[test]
    fn proxy_normalization_accepts_raw_scheme_and_ipv6_forms() {
        assert_eq!(ProxyMode::default(), ProxyMode::SystemAuto);
        assert_eq!(
            normalize_proxy("127.0.0.1:7897").as_deref(),
            Some("127.0.0.1:7897")
        );
        // Surrounding whitespace and a trailing slash are trimmed.
        assert_eq!(
            normalize_proxy("  127.0.0.1:7897/  ").as_deref(),
            Some("127.0.0.1:7897")
        );
        // Scheme-prefixed URLs lose their scheme and path; a query string
        // containing `=` must not switch to the entry-list parser.
        assert_eq!(
            normalize_proxy("http://127.0.0.1:8080/").as_deref(),
            Some("127.0.0.1:8080")
        );
        assert_eq!(
            normalize_proxy("https://proxy.local:8443/path?x=1").as_deref(),
            Some("proxy.local:8443")
        );
        // IPv6 hosts keep their bracket form.
        assert_eq!(normalize_proxy("[::1]:7890").as_deref(), Some("[::1]:7890"));
        assert_eq!(
            normalize_proxy("http://[::1]:7890/").as_deref(),
            Some("[::1]:7890")
        );
    }

    #[test]
    fn proxy_normalization_prefers_https_entries_and_ignores_socks() {
        assert_eq!(
            normalize_proxy("http=127.0.0.1:7890;https=127.0.0.1:7897").as_deref(),
            Some("127.0.0.1:7897")
        );
        assert_eq!(
            normalize_proxy("https=127.0.0.1:7897;http=127.0.0.1:7890").as_deref(),
            Some("127.0.0.1:7897")
        );
        assert_eq!(
            normalize_proxy("socks=127.0.0.1:1080;http=127.0.0.1:7890").as_deref(),
            Some("127.0.0.1:7890")
        );
        assert_eq!(
            normalize_proxy("http=127.0.0.1:7890;socks=127.0.0.1:1080").as_deref(),
            Some("127.0.0.1:7890")
        );
        // Keys are case-insensitive.
        assert_eq!(
            normalize_proxy("HTTP=127.0.0.1:7890").as_deref(),
            Some("127.0.0.1:7890")
        );
        // Socks-only lists and empty entries yield nothing usable.
        assert_eq!(normalize_proxy("socks=127.0.0.1:1080"), None);
        assert_eq!(normalize_proxy("http="), None);
    }

    #[test]
    fn proxy_normalization_rejects_unusable_values() {
        assert_eq!(normalize_proxy(""), None);
        assert_eq!(normalize_proxy("   "), None);
        assert_eq!(normalize_proxy("http://"), None);
        assert_eq!(normalize_proxy("socks5://127.0.0.1:1080"), None);
        assert_eq!(normalize_proxy("socks://127.0.0.1:1080"), None);
        assert_eq!(normalize_proxy("127.0.0.1"), None);
        assert_eq!(normalize_proxy("http://127.0.0.1"), None);
        assert_eq!(normalize_proxy("127.0.0.1:0"), None);
        assert_eq!(normalize_proxy("127.0.0.1:99999"), None);
        assert_eq!(normalize_proxy("user:pass@127.0.0.1:8080"), None);
        assert_eq!(normalize_proxy("127.0.0.1 :8080"), None);
    }

    #[cfg(windows)]
    #[test]
    fn routed_transport_rejects_an_unusable_proxy() {
        // Fails during normalization, before any WinHTTP session is opened.
        let error = http_get_routed(
            "https://example.invalid/",
            &[],
            &ProxyMode::Explicit("socks5://127.0.0.1:1080".to_string()),
            5_000,
            10_000,
        )
        .expect_err("unusable proxy");
        assert!(matches!(error, UpdateError::Http(_)));
    }

    fn manifest_fixture(size: u64, digest: String) -> UpdateManifest {
        UpdateManifest {
            version: "1.0.0".to_string(),
            build_number: 0,
            download_url: "https://example.invalid/a.zip".to_string(),
            release_notes: ReleaseNotes::default(),
            checksums: Checksums { zip: digest },
            channel: UpdateChannel::Stable,
            published_at: None,
            size,
        }
    }

    #[test]
    fn verify_download_checks_size_and_digest() {
        let archive = vec![b'V'; 2048];
        let digest = format!("sha256:{}", sha256_hex(&archive));

        let manifest = manifest_fixture(archive.len() as u64, digest.clone());
        assert!(verify_download(&archive, &manifest).is_ok());

        // Implausibly small download.
        let small = vec![b'V'; 10];
        let error = verify_download(&small, &manifest).expect_err("incomplete");
        assert!(matches!(
            error,
            UpdateError::IncompleteDownload { size: 10 }
        ));

        // Announced size differs from the received bytes.
        let wrong_size = manifest_fixture(4096, digest.clone());
        let error = verify_download(&archive, &wrong_size).expect_err("size mismatch");
        assert!(
            matches!(error, UpdateError::SizeMismatch { expected: 4096, actual } if actual == 2048)
        );

        // Size 0 disables the size check; the digest still has to match.
        let wrong_digest = manifest_fixture(0, format!("sha256:{}", sha256_hex(b"other")));
        let error = verify_download(&archive, &wrong_digest).expect_err("checksum mismatch");
        assert!(matches!(error, UpdateError::ChecksumMismatch { .. }));
    }
}
