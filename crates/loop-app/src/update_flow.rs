//! Interactive startup update flow (`M6-3`): check → prompt → install.
//!
//! The daemon schedules one check [`UPDATE_CHECK_DELAY`] after startup (manual
//! start and autostart alike). This module turns the result of
//! [`crate::updater::Updater`] into the user-facing behaviour (`docs/06` §12.4):
//!
//! * no new version, a release without a verifiable `.zip` asset, or update
//!   checks disabled → nothing happens (logged at debug level);
//! * an error while checking → logged only, never a dialog;
//! * a newer version with `automaticallyUpdate` on → downloaded, verified and
//!   installed without asking;
//! * a newer version otherwise → a Yes/Cancel prompt recommending the latest
//!   version. **Yes** downloads, verifies and installs automatically;
//!   **Cancel** skips the update for this run only — no "skip" flag is
//!   persisted, so the user is asked again on the next startup (closing the
//!   dialog counts as Cancel);
//! * an error while installing → an "Update failed" dialog and a
//!   [`UpdateFlowEvent::Failed`] event.
//!
//! The prompt text is resolved purely from the `language` argument through
//! [`crate::i18n::resolve_with`] / [`crate::i18n::t_in`] /
//! [`crate::i18n::tf_in`]; the process-wide UI language is never touched.
#![allow(dead_code)]

use std::path::PathBuf;
use std::time::Duration;

use crate::i18n::{Lang, resolve_with, t_in, tf_in};
use crate::update_network::RoutedUpdateSource;
use crate::updater::{
    CurrentVersion, HttpClient, HttpResponse, InstallLayout, UpdateCheck, UpdateError,
    UpdateManifest, UpdatePolicy, Updater,
};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// How long after startup the first update check is scheduled (manual start
/// and autostart share this delay).
pub const UPDATE_CHECK_DELAY: Duration = Duration::from_secs(10);

/// i18n key of the update prompt's title.
const PROMPT_TITLE_KEY: &str = "Loop4Win Update";
/// i18n key of the update prompt's body; `{latest}` and `{current}` are
/// substituted with the offered and the running version.
const PROMPT_MESSAGE_KEY: &str = "A new version is available: {latest} (current: {current}). We recommend updating to the latest version. Choose Yes to update automatically, or Cancel to skip; you will be asked again next time Loop4Win starts.";
/// i18n key of the prompt's confirm button ("install automatically").
const PROMPT_YES_KEY: &str = "Yes";
/// i18n key of the prompt's cancel button ("skip until the next start").
const PROMPT_CANCEL_KEY: &str = "Cancel";
/// i18n key of the install-failure dialog's title.
const ERROR_TITLE_KEY: &str = "Update failed";
/// i18n key of the install-failure dialog's body; `{error}` is substituted
/// with the underlying error text.
const ERROR_MESSAGE_KEY: &str = "Could not install the update: {error}";

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// The outcome of one startup update run ([`run_startup_update`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateFlowEvent {
    /// `updatesEnabled` is off (or `LOOP_SKIP_UPDATE_CHECK` is set).
    Disabled,
    /// The running version is already the newest on the channel.
    UpToDate {
        /// The newest version reported by the feed.
        latest: String,
    },
    /// A newer release exists but has no `sha256:`-verifiable `.zip` asset.
    NoAsset {
        /// The release version that was skipped.
        version: String,
    },
    /// The user cancelled the prompt. Nothing was downloaded or persisted; the
    /// prompt reappears on the next startup.
    Declined {
        /// The version the user declined.
        version: String,
    },
    /// The update was downloaded, verified and installed.
    Installed {
        /// The installed version.
        version: String,
        /// The directory the executables were installed into.
        install_dir: PathBuf,
    },
    /// The check or the install failed. `message` is the underlying error
    /// text; a check failure shows no dialog, an install failure does.
    Failed {
        /// The error text.
        message: String,
    },
}

// ---------------------------------------------------------------------------
// Prompt
// ---------------------------------------------------------------------------

/// The localized text of the "new version available" dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePrompt {
    /// Dialog title.
    pub title: String,
    /// Dialog body explaining Yes/Cancel behavior.
    pub message: String,
    /// Label of the button that installs the update.
    pub yes_label: String,
    /// Label of the button that skips the update until the next start.
    pub cancel_label: String,
}

/// The UI surface the startup flow asks (`rfd` in production, a fake in
/// tests).
pub trait UpdatePrompter: Send {
    /// Shows the update prompt; `true` only when the user chose the Yes
    /// button (closing the dialog or Cancel is `false`).
    fn confirm(&self, prompt: &UpdatePrompt) -> bool;

    /// Shows a modal error dialog.
    fn show_error(&self, title: &str, message: &str);
}

/// Resolves a `settings.json` `language` code (`"system"`, `"zh-Hans"`, …)
/// without touching the global UI language. `LOOP_LANGUAGE` overrides it,
/// matching [`crate::i18n::init`].
fn resolve_language(language: &str) -> Lang {
    let env_code = std::env::var("LOOP_LANGUAGE").ok();
    resolve_language_with(language, env_code.as_deref())
}

/// Pure resolution step of [`resolve_language`] (testable without env).
fn resolve_language_with(language: &str, env_code: Option<&str>) -> Lang {
    let requested = env_code
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(language);
    resolve_with(requested, loop_win::registry::ui_language_tag)
}

/// Builds the update prompt for `lang`.
fn prompt_in(lang: Lang, current: &str, manifest: &UpdateManifest) -> UpdatePrompt {
    UpdatePrompt {
        title: t_in(lang, PROMPT_TITLE_KEY),
        message: tf_in(
            lang,
            PROMPT_MESSAGE_KEY,
            &[("latest", manifest.version.as_str()), ("current", current)],
        ),
        yes_label: t_in(lang, PROMPT_YES_KEY),
        cancel_label: t_in(lang, PROMPT_CANCEL_KEY),
    }
}

/// Builds the localized "new version available" prompt for `language`.
///
/// The message names both versions, recommends updating to the latest one and
/// explains what Yes (install automatically) and Cancel (skip, ask again on
/// the next start) do.
pub fn prompt_for_update(current: &str, manifest: &UpdateManifest, language: &str) -> UpdatePrompt {
    prompt_in(resolve_language(language), current, manifest)
}

// ---------------------------------------------------------------------------
// Flow
// ---------------------------------------------------------------------------

/// The source of the update check and of the update archive the startup flow
/// drives.
///
/// Production uses [`RoutedUpdateSource`] (the fastest of the direct, system,
/// proxy and accelerator channels, with download fallback);
/// [`run_startup_update_with`] wraps the single-channel [`Updater`] the tests
/// inject so its behaviour stays unchanged.
trait UpdateSource {
    /// Evaluates the feed for `policy` against `current`.
    fn check(
        &self,
        policy: &UpdatePolicy,
        current: &CurrentVersion,
    ) -> Result<UpdateCheck, UpdateError>;

    /// Downloads the `.zip` archive described by `manifest`.
    fn download(&self, manifest: &UpdateManifest) -> Result<Vec<u8>, UpdateError>;
}

/// Adapts the single-channel [`Updater`] to the [`UpdateSource`] seam.
struct UpdaterSource<C: HttpClient> {
    updater: Updater<C>,
}

impl<C: HttpClient> UpdateSource for UpdaterSource<C> {
    fn check(
        &self,
        _policy: &UpdatePolicy,
        _current: &CurrentVersion,
    ) -> Result<UpdateCheck, UpdateError> {
        self.updater.check()
    }

    fn download(&self, manifest: &UpdateManifest) -> Result<Vec<u8>, UpdateError> {
        self.updater.download(manifest)
    }
}

impl UpdateSource for RoutedUpdateSource {
    fn check(
        &self,
        policy: &UpdatePolicy,
        current: &CurrentVersion,
    ) -> Result<UpdateCheck, UpdateError> {
        RoutedUpdateSource::check(self, policy, current)
    }

    fn download(&self, manifest: &UpdateManifest) -> Result<Vec<u8>, UpdateError> {
        RoutedUpdateSource::download(self, manifest)
    }
}

/// The transport of the verify/stage/apply pipeline.
///
/// The archive has already been fetched through the [`UpdateSource`], so the
/// pipeline never makes a request of its own.
struct NoopClient;

impl HttpClient for NoopClient {
    fn get(&self, url: &str, _headers: &[(&str, &str)]) -> Result<HttpResponse, UpdateError> {
        Err(UpdateError::Http(format!(
            "no network transport for the install pipeline ({url})"
        )))
    }
}

/// Downloads `manifest` from `source`, then verifies, stages and applies the
/// archive through the local-only [`Updater`] pipeline.
fn install_available<S: UpdateSource>(
    source: &S,
    manifest: &UpdateManifest,
    policy: UpdatePolicy,
    current: &CurrentVersion,
    layout: &InstallLayout,
) -> Result<(), UpdateError> {
    let archive = source.download(manifest)?;
    // Only verify/stage/apply are used here; `NoopClient` never answers.
    let pipeline = Updater::new(NoopClient, policy, current.clone(), layout.clone());
    pipeline.verify(&archive, manifest)?;
    let staged = pipeline.stage(&archive, manifest)?;
    pipeline.apply(&staged)?;
    Ok(())
}

/// Handles an available update: prompt (unless `automaticallyUpdate`), then
/// install and report.
#[allow(clippy::too_many_arguments)]
fn run_available<S: UpdateSource, P: UpdatePrompter>(
    source: &S,
    prompter: &P,
    policy: UpdatePolicy,
    language: &str,
    current: &CurrentVersion,
    layout: &InstallLayout,
    manifest: UpdateManifest,
) -> UpdateFlowEvent {
    let lang = resolve_language(language);
    if policy.automatically_update {
        tracing::debug!(
            "automaticallyUpdate is on; installing {} without prompting",
            manifest.version
        );
    } else {
        let prompt = prompt_in(lang, &current.version, &manifest);
        if !prompter.confirm(&prompt) {
            // No persisted skip: the user is asked again on the next start.
            tracing::debug!(
                "update to {} declined; will ask again on the next start",
                manifest.version
            );
            return UpdateFlowEvent::Declined {
                version: manifest.version,
            };
        }
    }
    match install_available(source, &manifest, policy, current, layout) {
        Ok(()) => {
            let install_dir = layout.install_dir.clone();
            tracing::info!(
                "installed Loop4Win {} into {}",
                manifest.version,
                install_dir.display()
            );
            UpdateFlowEvent::Installed {
                version: manifest.version,
                install_dir,
            }
        }
        Err(error) => {
            let message = error.to_string();
            tracing::warn!("installing Loop4Win {} failed: {message}", manifest.version);
            let title = t_in(lang, ERROR_TITLE_KEY);
            let text = tf_in(lang, ERROR_MESSAGE_KEY, &[("error", message.as_str())]);
            prompter.show_error(&title, &text);
            UpdateFlowEvent::Failed { message }
        }
    }
}

/// Runs the startup update flow against any [`UpdateSource`].
///
/// Check errors are logged only (no dialog) and so are `Disabled` /
/// `UpToDate` / `NoAsset`; an install failure shows the localized error
/// dialog.
fn run_startup_update_with_source<S: UpdateSource, P: UpdatePrompter>(
    source: &S,
    prompter: &P,
    policy: UpdatePolicy,
    language: &str,
    current: CurrentVersion,
    layout: InstallLayout,
) -> UpdateFlowEvent {
    match source.check(&policy, &current) {
        Ok(UpdateCheck::Disabled) => {
            tracing::debug!("update checks are disabled; skipping the startup check");
            UpdateFlowEvent::Disabled
        }
        Ok(UpdateCheck::UpToDate { latest, .. }) => {
            tracing::debug!("Loop4Win is up to date (latest: {latest}); nothing to do");
            UpdateFlowEvent::UpToDate { latest }
        }
        Ok(UpdateCheck::NoAsset { version }) => {
            tracing::warn!("release {version} has no verifiable .zip asset; skipping it");
            UpdateFlowEvent::NoAsset { version }
        }
        Ok(UpdateCheck::Available(manifest)) => run_available(
            source, prompter, policy, language, &current, &layout, *manifest,
        ),
        Err(error) => {
            // Errors while checking are logged only; no dialog.
            let message = error.to_string();
            tracing::warn!("update check failed: {message}");
            UpdateFlowEvent::Failed { message }
        }
    }
}

/// Runs the startup update flow with injected client and prompter.
///
/// This is the testable body of [`run_startup_update`]: it uses the feed URL
/// [`Updater::new`] picks (the channel's GitHub feed, overridable with
/// `LOOP_UPDATE_FEED_URL`) and never shows a dialog for check errors or for
/// `Disabled` / `UpToDate` / `NoAsset`.
pub fn run_startup_update_with<C: HttpClient, P: UpdatePrompter>(
    client: C,
    prompter: P,
    policy: UpdatePolicy,
    language: &str,
    current: CurrentVersion,
    layout: InstallLayout,
) -> UpdateFlowEvent {
    let source = UpdaterSource {
        updater: Updater::new(client, policy, current.clone(), layout.clone()),
    };
    run_startup_update_with_source(&source, &prompter, policy, language, current, layout)
}

/// Runs the startup update flow with the routed multi-channel update source
/// (fastest of direct / system / proxy / accelerator, with download fallback)
/// and native message boxes.
///
/// Called on a background thread [`UPDATE_CHECK_DELAY`] after startup; the
/// returned event reports what happened, the dialogs have already been shown.
pub fn run_startup_update(
    policy: UpdatePolicy,
    language: &str,
    current: CurrentVersion,
    layout: InstallLayout,
) -> UpdateFlowEvent {
    let source = RoutedUpdateSource::from_system();
    run_startup_update_with_source(&source, &DialogPrompter, policy, language, current, layout)
}

// ---------------------------------------------------------------------------
// Production prompter
// ---------------------------------------------------------------------------

/// The production [`UpdatePrompter`]: native `rfd` message boxes.
#[derive(Clone, Copy, Debug, Default)]
pub struct DialogPrompter;

impl UpdatePrompter for DialogPrompter {
    fn confirm(&self, prompt: &UpdatePrompt) -> bool {
        let result = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Info)
            .set_title(prompt.title.as_str())
            .set_description(prompt.message.as_str())
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                prompt.yes_label.clone(),
                prompt.cancel_label.clone(),
            ))
            .show();
        // The explicit Yes button carries the localized Yes label; Cancel,
        // closing the dialog, and any non-confirm result count as skipped.
        match result {
            rfd::MessageDialogResult::Custom(text) if text == prompt.yes_label => true,
            rfd::MessageDialogResult::Ok | rfd::MessageDialogResult::Yes => true,
            _ => false,
        }
    }

    fn show_error(&self, title: &str, message: &str) {
        let _ = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(title)
            .set_description(message)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
    use std::sync::{Arc, Mutex};

    use crate::i18n::current as current_language;
    use crate::updater::{
        Checksums, HttpResponse, LOOP_APP_EXE, LOOP_CLI_EXE, ReleaseNotes, UpdateChannel,
        sha256_hex,
    };

    static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

    /// A unique directory under `<workspace>/target/test-tmp` (`LOOP_TEST_TMP`
    /// overrides the base) that is removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let counter = NEXT_TEMP.fetch_add(1, AtomicOrdering::Relaxed);
            let pid = std::process::id();
            let base = std::env::var_os("LOOP_TEST_TMP")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp")
                });
            let path = base.join(format!("loop-update-flow-{tag}-{pid}-{counter}"));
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

    /// A fake transport: serves `feed` for every URL except the download
    /// URL, and records every requested URL.
    #[derive(Clone)]
    struct FakeClient {
        feed: HttpResponse,
        asset_url: String,
        asset: Option<HttpResponse>,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl FakeClient {
        fn feeds(feed: HttpResponse) -> Self {
            Self {
                feed,
                asset_url: String::new(),
                asset: None,
                calls: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn with_asset(feed: HttpResponse, asset_url: &str, asset: HttpResponse) -> Self {
            Self {
                feed,
                asset_url: asset_url.to_string(),
                asset: Some(asset),
                calls: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("calls lock").clone()
        }
    }

    impl HttpClient for FakeClient {
        fn get(&self, url: &str, _headers: &[(&str, &str)]) -> Result<HttpResponse, UpdateError> {
            self.calls.lock().expect("calls lock").push(url.to_string());
            if !self.asset_url.is_empty() && url == self.asset_url {
                return self
                    .asset
                    .clone()
                    .ok_or_else(|| UpdateError::Http(format!("no asset for {url}")));
            }
            Ok(self.feed.clone())
        }
    }

    /// A fake prompter with a canned answer that records what it was asked.
    #[derive(Clone)]
    struct FakePrompter {
        answer: bool,
        prompts: Arc<Mutex<Vec<UpdatePrompt>>>,
        errors: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl FakePrompter {
        fn answering(answer: bool) -> Self {
            Self {
                answer,
                prompts: Arc::new(Mutex::new(Vec::new())),
                errors: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn prompts(&self) -> Vec<UpdatePrompt> {
            self.prompts.lock().expect("prompts lock").clone()
        }

        fn errors(&self) -> Vec<(String, String)> {
            self.errors.lock().expect("errors lock").clone()
        }
    }

    impl UpdatePrompter for FakePrompter {
        fn confirm(&self, prompt: &UpdatePrompt) -> bool {
            self.prompts
                .lock()
                .expect("prompts lock")
                .push(prompt.clone());
            self.answer
        }

        fn show_error(&self, title: &str, message: &str) {
            self.errors
                .lock()
                .expect("errors lock")
                .push((title.to_string(), message.to_string()));
        }
    }

    fn policy(automatically_update: bool) -> UpdatePolicy {
        UpdatePolicy {
            updates_enabled: true,
            automatically_update,
            include_development_versions: false,
        }
    }

    /// An install directory holding the "old" executables plus an updates
    /// root under `temp`.
    fn fixture_layout(temp: &TempDir) -> InstallLayout {
        let updates_root = temp.path().join("updates");
        let install_dir = temp.path().join("install");
        fs::create_dir_all(&install_dir).expect("install dir");
        fs::write(install_dir.join(LOOP_APP_EXE), b"old app").expect("old app");
        fs::write(install_dir.join(LOOP_CLI_EXE), b"old cli").expect("old cli");
        InstallLayout::new(updates_root, install_dir)
    }

    /// A stable-feed response offering `version` with a verifiable `.zip`.
    fn feed_with_asset(version: &str, download_url: &str, size: u64, digest: &str) -> HttpResponse {
        let json = serde_json::json!({
            "id": 1,
            "tag_name": version,
            "name": version,
            "body": "## Changes\n- fixes",
            "prerelease": false,
            "draft": false,
            "published_at": "2028-01-01T00:00:00Z",
            "updated_at": "2028-01-01T00:00:00Z",
            "created_at": "2028-01-01T00:00:00Z",
            "assets": [
                {
                    "name": "Loop4Win.zip",
                    "browser_download_url": download_url,
                    "size": size,
                    "digest": digest,
                }
            ],
        });
        HttpResponse {
            status: 200,
            body: json.to_string().into_bytes(),
        }
    }

    /// A stable-feed response whose `.zip` asset has no `digest`.
    fn feed_without_digest(version: &str) -> HttpResponse {
        let json = serde_json::json!({
            "id": 1,
            "tag_name": version,
            "name": version,
            "prerelease": false,
            "draft": false,
            "assets": [
                {
                    "name": "Loop4Win.zip",
                    "browser_download_url": "https://example.invalid/Loop4Win.zip",
                    "size": 4096,
                }
            ],
        });
        HttpResponse {
            status: 200,
            body: json.to_string().into_bytes(),
        }
    }

    fn manifest_for(version: &str) -> UpdateManifest {
        UpdateManifest {
            version: version.to_string(),
            build_number: 0,
            download_url: "https://example.invalid/Loop4Win.zip".to_string(),
            release_notes: ReleaseNotes::default(),
            checksums: Checksums {
                zip: "0".repeat(64),
            },
            channel: UpdateChannel::Stable,
            published_at: None,
            size: 0,
        }
    }

    /// Builds a single-entry ZIP archive using the stored method.
    fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut checker = flate2::Crc::new();
        checker.update(data);
        let crc = checker.sum();
        let name_bytes = name.as_bytes();
        let size = u32::try_from(data.len()).expect("entry fits in u32");
        let name_len = u16::try_from(name_bytes.len()).expect("name fits in u16");

        let mut archive = Vec::new();
        // Local file header.
        archive.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        archive.extend_from_slice(&20u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes()); // stored
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&crc.to_le_bytes());
        archive.extend_from_slice(&size.to_le_bytes());
        archive.extend_from_slice(&size.to_le_bytes());
        archive.extend_from_slice(&name_len.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(name_bytes);
        archive.extend_from_slice(data);

        // Central directory entry (the local header sits at offset 0).
        let central_offset = u32::try_from(archive.len()).expect("archive fits in u32");
        let mut central = Vec::new();
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // stored
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(name_bytes);
        let central_size = u32::try_from(central.len()).expect("central dir fits in u32");
        archive.extend_from_slice(&central);

        // End of central directory record.
        archive.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&1u16.to_le_bytes());
        archive.extend_from_slice(&1u16.to_le_bytes());
        archive.extend_from_slice(&central_size.to_le_bytes());
        archive.extend_from_slice(&central_offset.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive
    }

    /// A `.zip` asset containing a new `Loop4Win.exe` (large enough to pass
    /// the minimum download size check).
    fn new_asset_zip() -> Vec<u8> {
        stored_zip(LOOP_APP_EXE, &[b'N'; 2048])
    }

    /// A verified feed + asset pair for `v0.2.0`.
    fn available_client() -> FakeClient {
        let asset = new_asset_zip();
        let asset_url = "https://example.invalid/download/Loop4Win-0.2.0.zip";
        let digest = format!("sha256:{}", sha256_hex(&asset));
        let size = asset.len() as u64;
        let feed = feed_with_asset("v0.2.0", asset_url, size, &digest);
        FakeClient::with_asset(
            feed,
            asset_url,
            HttpResponse {
                status: 200,
                body: asset,
            },
        )
    }

    // -- Prompt -------------------------------------------------------------

    #[test]
    fn startup_check_is_delayed_by_ten_seconds() {
        assert_eq!(UPDATE_CHECK_DELAY, Duration::from_secs(10));
    }

    #[test]
    fn prompt_recommends_latest_and_explains_yes_and_cancel() {
        let manifest = manifest_for("v0.2.0");
        let english = prompt_for_update("0.1.0", &manifest, "en");
        assert_eq!(english.title, "Loop4Win Update");
        assert_eq!(english.yes_label, "Yes");
        assert_eq!(english.cancel_label, "Cancel");
        assert!(english.message.contains("v0.2.0"), "{}", english.message);
        assert!(english.message.contains("0.1.0"), "{}", english.message);
        assert!(
            english
                .message
                .contains("recommend updating to the latest version"),
            "{}",
            english.message
        );
        assert!(english.message.contains("Yes"), "{}", english.message);
        assert!(english.message.contains("Cancel"), "{}", english.message);
        assert!(
            english
                .message
                .contains("will be asked again next time Loop4Win starts"),
            "{}",
            english.message
        );
        assert!(!english.message.contains("{latest}"), "{}", english.message);
        assert!(
            !english.message.contains("{current}"),
            "{}",
            english.message
        );
    }

    #[test]
    fn prompt_resolves_the_language_without_touching_the_global_state() {
        let manifest = manifest_for("v0.2.0");
        let before = current_language();
        let chinese = prompt_for_update("0.1.0", &manifest, "zh-Hans");
        assert_eq!(
            current_language(),
            before,
            "the global language must not change"
        );
        assert_eq!(chinese.title, t_in(Lang::ZhHans, "Loop4Win Update"));
        assert_eq!(chinese.yes_label, t_in(Lang::ZhHans, "Yes"));
        assert_eq!(chinese.cancel_label, t_in(Lang::ZhHans, "Cancel"));
        assert_eq!(
            chinese.message,
            tf_in(
                Lang::ZhHans,
                PROMPT_MESSAGE_KEY,
                &[("latest", "v0.2.0"), ("current", "0.1.0")]
            )
        );
        assert!(!chinese.title.is_empty());
        assert!(!chinese.message.is_empty());
        assert!(!chinese.yes_label.is_empty());
        assert!(!chinese.cancel_label.is_empty());
        assert!(chinese.message.contains("v0.2.0"), "{}", chinese.message);
        assert!(chinese.message.contains("0.1.0"), "{}", chinese.message);
        // A concrete code never queries the OS; an unknown one reads as English.
        assert_eq!(
            prompt_for_update("0.1.0", &manifest, "klingon"),
            prompt_for_update("0.1.0", &manifest, "en")
        );
    }

    // -- Flow ---------------------------------------------------------------

    #[test]
    fn up_to_date_shows_no_prompt_and_installs_nothing() {
        let temp = TempDir::new("uptodate");
        let layout = fixture_layout(&temp);
        let feed = feed_with_asset(
            "v0.1.0",
            "https://example.invalid/Loop4Win.zip",
            0,
            "sha256:00",
        );
        let client = FakeClient::feeds(feed);
        let prompter = FakePrompter::answering(true);
        let event = run_startup_update_with(
            client.clone(),
            prompter.clone(),
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        assert_eq!(
            event,
            UpdateFlowEvent::UpToDate {
                latest: "v0.1.0".to_string()
            }
        );
        assert_eq!(client.calls().len(), 1, "only the feed is requested");
        assert!(prompter.prompts().is_empty());
        assert!(prompter.errors().is_empty());
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read exe"),
            b"old app".to_vec()
        );
    }

    #[test]
    fn a_release_without_a_verifiable_asset_is_skipped_without_a_dialog() {
        let temp = TempDir::new("noasset");
        let layout = fixture_layout(&temp);
        let client = FakeClient::feeds(feed_without_digest("v0.2.0"));
        let prompter = FakePrompter::answering(true);
        let event = run_startup_update_with(
            client.clone(),
            prompter.clone(),
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout,
        );
        assert_eq!(
            event,
            UpdateFlowEvent::NoAsset {
                version: "v0.2.0".to_string()
            }
        );
        assert_eq!(client.calls().len(), 1);
        assert!(prompter.prompts().is_empty());
        assert!(prompter.errors().is_empty());
    }

    #[test]
    fn available_and_cancel_declines_without_downloading() {
        let temp = TempDir::new("cancel");
        let layout = fixture_layout(&temp);
        let client = available_client();
        let prompter = FakePrompter::answering(false);
        let event = run_startup_update_with(
            client.clone(),
            prompter.clone(),
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        assert_eq!(
            event,
            UpdateFlowEvent::Declined {
                version: "v0.2.0".to_string()
            }
        );
        assert_eq!(client.calls().len(), 1, "Cancel must not download");
        let prompts = prompter.prompts();
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].title, "Loop4Win Update");
        assert_eq!(prompts[0].yes_label, "Yes");
        assert_eq!(prompts[0].cancel_label, "Cancel");
        assert!(
            prompts[0].message.contains("v0.2.0"),
            "{}",
            prompts[0].message
        );
        assert!(
            prompts[0].message.contains("0.1.0"),
            "{}",
            prompts[0].message
        );
        assert!(prompter.errors().is_empty());
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read exe"),
            b"old app".to_vec()
        );
    }

    #[test]
    fn available_and_yes_installs_and_replaces_files() {
        let temp = TempDir::new("install");
        let layout = fixture_layout(&temp);
        let client = available_client();
        let new_exe = vec![b'N'; 2048];
        let prompter = FakePrompter::answering(true);
        let event = run_startup_update_with(
            client.clone(),
            prompter.clone(),
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        assert_eq!(
            event,
            UpdateFlowEvent::Installed {
                version: "v0.2.0".to_string(),
                install_dir: layout.install_dir.clone(),
            }
        );
        assert_eq!(client.calls().len(), 2, "feed plus the asset download");
        assert_eq!(prompter.prompts().len(), 1);
        assert!(prompter.errors().is_empty());
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read new exe"),
            new_exe
        );
        // The archive was extracted during staging (version dir exists).
        assert!(layout.version_dir("v0.2.0").exists());
    }

    #[test]
    fn automatically_update_skips_the_prompt() {
        let temp = TempDir::new("auto");
        let layout = fixture_layout(&temp);
        let client = available_client();
        // The answer would decline, but with automaticallyUpdate the prompter
        // is never consulted.
        let prompter = FakePrompter::answering(false);
        let event = run_startup_update_with(
            client.clone(),
            prompter.clone(),
            policy(true),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        assert_eq!(
            event,
            UpdateFlowEvent::Installed {
                version: "v0.2.0".to_string(),
                install_dir: layout.install_dir.clone(),
            }
        );
        assert!(prompter.prompts().is_empty(), "no prompt in automatic mode");
        assert!(prompter.errors().is_empty());
        assert_eq!(client.calls().len(), 2);
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read new exe"),
            vec![b'N'; 2048]
        );
    }

    #[test]
    fn disabled_updates_never_call_the_network() {
        let temp = TempDir::new("disabled");
        let layout = fixture_layout(&temp);
        let client = FakeClient::feeds(feed_without_digest("v0.2.0"));
        let prompter = FakePrompter::answering(true);
        let disabled_policy = UpdatePolicy {
            updates_enabled: false,
            automatically_update: true,
            include_development_versions: true,
        };
        let event = run_startup_update_with(
            client.clone(),
            prompter.clone(),
            disabled_policy,
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        assert_eq!(event, UpdateFlowEvent::Disabled);
        assert!(client.calls().is_empty(), "no HTTP request when disabled");
        assert!(prompter.prompts().is_empty());
        assert!(prompter.errors().is_empty());
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read exe"),
            b"old app".to_vec()
        );
    }

    #[test]
    fn a_check_error_is_logged_only_and_returns_failed() {
        let temp = TempDir::new("checkerr");
        let layout = fixture_layout(&temp);
        let client = FakeClient::feeds(HttpResponse {
            status: 500,
            body: Vec::new(),
        });
        let prompter = FakePrompter::answering(true);
        let event = run_startup_update_with(
            client.clone(),
            prompter.clone(),
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout,
        );
        let UpdateFlowEvent::Failed { message } = &event else {
            panic!("expected Failed, got {event:?}");
        };
        assert!(message.contains("500"), "{message}");
        assert_eq!(client.calls().len(), 1);
        assert!(prompter.prompts().is_empty());
        assert!(
            prompter.errors().is_empty(),
            "check errors must not show a dialog"
        );
    }

    #[test]
    fn an_install_error_shows_the_localized_error_dialog() {
        let temp = TempDir::new("installerr");
        let layout = fixture_layout(&temp);
        let asset_url = "https://example.invalid/download/Loop4Win-0.2.0.zip";
        let digest = format!("sha256:{}", "0".repeat(64));
        let feed = feed_with_asset("v0.2.0", asset_url, 0, &digest);
        let client = FakeClient::with_asset(
            feed,
            asset_url,
            HttpResponse {
                status: 404,
                body: Vec::new(),
            },
        );
        let prompter = FakePrompter::answering(true);
        let event = run_startup_update_with(
            client.clone(),
            prompter.clone(),
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        let UpdateFlowEvent::Failed { message } = &event else {
            panic!("expected Failed, got {event:?}");
        };
        assert!(message.contains("404"), "{message}");
        assert_eq!(client.calls().len(), 2, "feed plus the failed download");
        assert_eq!(prompter.prompts().len(), 1, "the user confirmed first");
        let errors = prompter.errors();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, "Update failed");
        assert_eq!(
            errors[0].1,
            format!("Could not install the update: {message}")
        );
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read exe"),
            b"old app".to_vec()
        );
    }

    #[test]
    fn every_supported_language_has_a_complete_prompt() {
        let manifest = manifest_for("v0.2.0");
        for lang in Lang::TRANSLATIONS {
            let prompt = prompt_for_update("0.1.0", &manifest, lang.code());
            assert!(!prompt.title.trim().is_empty(), "{lang:?} title");
            assert!(!prompt.message.trim().is_empty(), "{lang:?} message");
            assert!(!prompt.yes_label.trim().is_empty(), "{lang:?} Yes");
            assert!(!prompt.cancel_label.trim().is_empty(), "{lang:?} Cancel");
            assert!(
                prompt.message.contains("v0.2.0"),
                "{lang:?}: {}",
                prompt.message
            );
            assert!(
                prompt.message.contains("0.1.0"),
                "{lang:?}: {}",
                prompt.message
            );
            assert!(
                !prompt.message.contains("{latest}"),
                "{lang:?}: {}",
                prompt.message
            );
            assert!(
                !prompt.message.contains("{current}"),
                "{lang:?}: {}",
                prompt.message
            );
        }
    }

    #[test]
    fn loop_language_env_overrides_the_settings_language() {
        assert_eq!(resolve_language_with("zh-Hans", Some("ja")), Lang::Ja);
        assert_eq!(resolve_language_with("zh-Hans", Some("  ")), Lang::ZhHans);
        assert_eq!(resolve_language_with("zh-Hans", None), Lang::ZhHans);
        assert_eq!(resolve_language_with("klingon", None), Lang::En);
    }

    // -- Update source seam ------------------------------------------------

    /// A fake [`UpdateSource`] serving a canned check result and archive.
    struct FakeSource {
        result: Result<UpdateCheck, String>,
        archive: Option<Vec<u8>>,
        downloads: Arc<Mutex<Vec<String>>>,
    }

    impl FakeSource {
        fn available(manifest: UpdateManifest, archive: Vec<u8>) -> Self {
            Self {
                result: Ok(UpdateCheck::Available(Box::new(manifest))),
                archive: Some(archive),
                downloads: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn failing(message: &str) -> Self {
            Self {
                result: Err(message.to_string()),
                archive: None,
                downloads: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn downloads(&self) -> Vec<String> {
            self.downloads.lock().expect("downloads lock").clone()
        }
    }

    impl UpdateSource for FakeSource {
        fn check(
            &self,
            _policy: &UpdatePolicy,
            _current: &CurrentVersion,
        ) -> Result<UpdateCheck, UpdateError> {
            self.result.clone().map_err(UpdateError::Http)
        }

        fn download(&self, manifest: &UpdateManifest) -> Result<Vec<u8>, UpdateError> {
            self.downloads
                .lock()
                .expect("downloads lock")
                .push(manifest.version.clone());
            self.archive
                .clone()
                .ok_or_else(|| UpdateError::Http("no archive".to_string()))
        }
    }

    /// A manifest whose digest and size match `archive`.
    fn verified_manifest(version: &str, archive: &[u8]) -> UpdateManifest {
        let mut manifest = manifest_for(version);
        manifest.checksums.zip = sha256_hex(archive);
        manifest.size = archive.len() as u64;
        manifest
    }

    #[test]
    fn the_source_flow_declines_without_downloading() {
        let temp = TempDir::new("source-cancel");
        let layout = fixture_layout(&temp);
        let archive = new_asset_zip();
        let manifest = verified_manifest("v0.2.0", &archive);
        let source = FakeSource::available(manifest, archive);
        let prompter = FakePrompter::answering(false);
        let event = run_startup_update_with_source(
            &source,
            &prompter,
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        assert_eq!(
            event,
            UpdateFlowEvent::Declined {
                version: "v0.2.0".to_string()
            }
        );
        assert_eq!(prompter.prompts().len(), 1, "the user was asked once");
        assert!(source.downloads().is_empty(), "declining must not download");
        assert!(prompter.errors().is_empty());
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read exe"),
            b"old app".to_vec()
        );
    }

    #[test]
    fn the_source_flow_installs_a_verified_archive() {
        let temp = TempDir::new("source-install");
        let layout = fixture_layout(&temp);
        let archive = new_asset_zip();
        let manifest = verified_manifest("v0.2.0", &archive);
        let source = FakeSource::available(manifest, archive);
        let prompter = FakePrompter::answering(true);
        let event = run_startup_update_with_source(
            &source,
            &prompter,
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        assert_eq!(
            event,
            UpdateFlowEvent::Installed {
                version: "v0.2.0".to_string(),
                install_dir: layout.install_dir.clone(),
            }
        );
        assert_eq!(source.downloads(), vec!["v0.2.0".to_string()]);
        assert!(prompter.errors().is_empty());
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read new exe"),
            vec![b'N'; 2048]
        );
    }

    #[test]
    fn the_source_flow_shows_an_error_dialog_when_verification_fails() {
        let temp = TempDir::new("source-badzip");
        let layout = fixture_layout(&temp);
        let archive = new_asset_zip();
        // The manifest promises a digest the served archive does not have.
        let mut manifest = verified_manifest("v0.2.0", &archive);
        manifest.checksums.zip = "0".repeat(64);
        let source = FakeSource::available(manifest, archive);
        let prompter = FakePrompter::answering(true);
        let event = run_startup_update_with_source(
            &source,
            &prompter,
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout.clone(),
        );
        let UpdateFlowEvent::Failed { message } = &event else {
            panic!("expected Failed, got {event:?}");
        };
        assert!(message.contains("integrity check"), "{message}");
        let errors = prompter.errors();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, "Update failed");
        assert_eq!(
            errors[0].1,
            format!("Could not install the update: {message}")
        );
        assert_eq!(
            fs::read(layout.install_dir.join(LOOP_APP_EXE)).expect("read exe"),
            b"old app".to_vec()
        );
    }

    #[test]
    fn the_source_flow_logs_check_errors_without_a_dialog() {
        let temp = TempDir::new("source-checkerr");
        let layout = fixture_layout(&temp);
        let source = FakeSource::failing("routed check failed");
        let prompter = FakePrompter::answering(true);
        let event = run_startup_update_with_source(
            &source,
            &prompter,
            policy(false),
            "en",
            CurrentVersion::new("0.1.0", 0),
            layout,
        );
        let UpdateFlowEvent::Failed { message } = &event else {
            panic!("expected Failed, got {event:?}");
        };
        assert!(message.contains("routed check failed"), "{message}");
        assert!(source.downloads().is_empty());
        assert!(prompter.prompts().is_empty());
        assert!(
            prompter.errors().is_empty(),
            "check errors must not show a dialog"
        );
    }
}
