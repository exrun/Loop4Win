//! Multi-channel probing and routing for GitHub update checks and downloads.
//!
//! Both the release feed request and the asset download are probed over every
//! configured channel (direct, WinHTTP system proxy, explicit system/env/local
//! proxies and GitHub accelerator/mirror URLs) in parallel. The fastest
//! verified channel wins; downloads are always checked against the manifest's
//! `sha256:` digest and fall back to the next-fastest channel when a route's
//! full response fails verification or the transfer fails.

#![allow(dead_code)]

use std::time::Instant;

use crate::updater::{
    CurrentVersion, FEED_URL_ENV, HttpResponse, ProxyMode, UpdateChannel, UpdateCheck, UpdateError,
    UpdateManifest, UpdatePolicy, check_for_update, http_get_routed, parse_feed, request_headers,
    skip_update_check, split_url, verify_download,
};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Connect/send/receive timeout for one release-feed probe.
pub const FEED_PROBE_TIMEOUT_MS: u32 = 3_000;
/// Total resource timeout for one release-feed probe.
pub const FEED_PROBE_RESOURCE_TIMEOUT_MS: u32 = 5_000;
/// Connect/send/receive timeout for one download-range probe.
pub const DOWNLOAD_PROBE_TIMEOUT_MS: u32 = 4_000;
/// Total resource timeout for one download-range probe.
pub const DOWNLOAD_PROBE_RESOURCE_TIMEOUT_MS: u32 = 6_000;
/// Connect/send/receive timeout for a full asset download.
pub const DOWNLOAD_TIMEOUT_MS: u32 = 30_000;
/// Total resource timeout for a full asset download.
pub const DOWNLOAD_RESOURCE_TIMEOUT_MS: u32 = 3_600_000;
/// Number of bytes requested by the ZIP range probe.
pub const RANGE_PROBE_BYTES: usize = 256 * 1024;
/// Upper bound on the number of routes kept by [`build_routes`].
pub const MAX_ROUTES: usize = 24;

const UPDATE_PROXIES_ENV: &str = "LOOP_UPDATE_PROXIES";
const UPDATE_ACCELERATORS_ENV: &str = "LOOP_UPDATE_ACCELERATORS";

const ENV_PROXY_KEYS: [&str; 6] = [
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "HTTP_PROXY",
    "http_proxy",
];

const LOCAL_PROXY_CANDIDATES: [&str; 5] = [
    "127.0.0.1:7890",
    "127.0.0.1:7897",
    "127.0.0.1:10809",
    "127.0.0.1:1087",
    "127.0.0.1:8118",
];

const DEFAULT_ACCELERATORS: [&str; 5] = [
    "https://gh-proxy.com/{url}",
    "https://ghfast.top/{url}",
    "https://ghproxy.net/{url}",
    "https://ghproxy.cc/{url}",
    "https://gh.llkk.cc/{url}",
];

// ---------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------

/// Which family a route belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouteKind {
    /// Direct connection to the original URL.
    #[default]
    Direct,
    /// WinHTTP automatic proxy resolution or a static system proxy.
    SystemProxy,
    /// An explicit proxy from the environment or the local-proxy candidate list.
    Proxy,
    /// A GitHub accelerator/mirror URL.
    Accelerator,
}

/// One concrete channel: how to connect and which URL to request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateRoute {
    /// Short, credential-free label (`direct`, `proxy:host:port`, ...).
    pub label: String,
    /// Route family.
    pub kind: RouteKind,
    /// Proxy mode used by the transport.
    pub proxy: ProxyMode,
    /// URL requested on this route.
    pub url: String,
}

/// Result of one route probe.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteAttempt {
    /// Route label.
    pub label: String,
    /// Route family.
    pub kind: RouteKind,
    /// Whether the response was valid for the probe.
    pub ok: bool,
    /// Wall-clock milliseconds spent in the transport call.
    pub elapsed_ms: u64,
    /// Response body size in bytes.
    pub bytes: usize,
    /// Measured throughput (`bytes * 1000 / elapsed_ms.max(1)`).
    pub speed_bps: u64,
    /// Failure description when `ok` is false.
    pub error: Option<String>,
}

/// All probe attempts plus the selected route label.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteProbeReport {
    /// Attempts sorted fastest successful first; failures come last.
    pub attempts: Vec<RouteAttempt>,
    /// Label of the fastest successful route, if any.
    pub selected: Option<String>,
}

/// Proxy and accelerator candidates used to build routes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteConfig {
    /// Static WinINET system proxy (normalized when routes are built).
    pub system_proxy: Option<String>,
    /// Normalized proxy candidates from the environment.
    pub env_proxies: Vec<String>,
    /// Common local HTTP/mixed proxy candidates.
    pub local_proxies: Vec<String>,
    /// Mirror URL templates or prefixes (applied to GitHub hosts only).
    pub accelerators: Vec<String>,
}

impl RouteConfig {
    /// Collects the system proxy, environment proxies, local proxy candidates
    /// and accelerator templates from the current process environment.
    pub fn from_system() -> Self {
        let system_proxy = loop_win::registry::system_proxy_server()
            .as_deref()
            .and_then(normalize_proxy);

        let mut env_proxies: Vec<String> = Vec::new();
        for key in ENV_PROXY_KEYS {
            let Ok(value) = std::env::var(key) else {
                continue;
            };
            let Some(proxy) = normalize_proxy(&value) else {
                continue;
            };
            if env_proxies.contains(&proxy) {
                continue;
            }
            env_proxies.push(proxy);
        }
        if let Ok(value) = std::env::var(UPDATE_PROXIES_ENV) {
            for entry in value.split([',', ';', '\n']) {
                let entry = entry.trim();
                if entry.is_empty() {
                    continue;
                }
                let Some(proxy) = normalize_proxy(entry) else {
                    continue;
                };
                if env_proxies.contains(&proxy) {
                    continue;
                }
                env_proxies.push(proxy);
            }
        }

        let mut local_proxies: Vec<String> = Vec::new();
        for candidate in LOCAL_PROXY_CANDIDATES {
            let Some(proxy) = normalize_proxy(candidate) else {
                continue;
            };
            if system_proxy.as_deref() == Some(proxy.as_str()) {
                continue;
            }
            if env_proxies.contains(&proxy) || local_proxies.contains(&proxy) {
                continue;
            }
            local_proxies.push(proxy);
        }

        let accelerators = match std::env::var(UPDATE_ACCELERATORS_ENV) {
            Ok(value) => accelerators_from_env_value(Some(&value)),
            Err(_) => accelerators_from_env_value(None),
        };

        Self {
            system_proxy,
            env_proxies,
            local_proxies,
            accelerators,
        }
    }

    /// No proxies and no accelerators: only the direct and system-auto routes
    /// are produced (used by tests and as a safe fallback).
    pub fn direct_only() -> Self {
        Self::default()
    }
}

/// GitHub proxy prefix templates with a `{url}` placeholder.
pub fn default_accelerators() -> Vec<String> {
    DEFAULT_ACCELERATORS
        .iter()
        .map(|template| template.to_string())
        .collect()
}

fn accelerators_from_env_value(value: Option<&str>) -> Vec<String> {
    let Some(value) = value else {
        return default_accelerators();
    };
    let trimmed = value.trim();
    if trimmed.is_empty() || matches!(trimmed.to_ascii_lowercase().as_str(), "none" | "off" | "0") {
        return Vec::new();
    }
    let mut accelerators: Vec<String> = Vec::new();
    for entry in trimmed.split([',', ';', '\n']) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if accelerators
            .iter()
            .any(|existing| existing.as_str() == entry)
        {
            continue;
        }
        accelerators.push(entry.to_string());
    }
    accelerators
}

// ---------------------------------------------------------------------------
// Proxy parsing and route building
// ---------------------------------------------------------------------------

fn normalize_proxy(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(['"', '\'']).trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if trimmed.contains('=') && !trimmed.contains("://") {
        select_proxy_assignment(trimmed)?
    } else {
        trimmed
    };

    let (scheme, rest) = match candidate.split_once("://") {
        Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
        None => (None, candidate),
    };
    if let Some(scheme) = scheme.as_deref()
        && !matches!(scheme, "http" | "https")
    {
        // SOCKS-only and unsupported proxy schemes are ignored.
        return None;
    }

    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if authority.is_empty() {
        return None;
    }

    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let end = stripped.find(']')?;
        let host = &stripped[..end];
        let remainder = &stripped[end + 1..];
        let port = if remainder.is_empty() {
            default_proxy_port(scheme.as_deref())?
        } else {
            parse_proxy_port(remainder.strip_prefix(':')?)?
        };
        (format!("[{host}]"), port)
    } else if let Some((host, port_text)) = authority.rsplit_once(':') {
        if host.contains(':') {
            return None;
        }
        (host.to_string(), parse_proxy_port(port_text)?)
    } else {
        (
            authority.to_string(),
            default_proxy_port(scheme.as_deref())?,
        )
    };

    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() || host.chars().any(invalid_proxy_host_char) {
        return None;
    }
    Some(format!("{host}:{port}"))
}

fn select_proxy_assignment(raw: &str) -> Option<&str> {
    let mut https = None;
    let mut http = None;
    for entry in raw.split([';', '\n']) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((key, value)) = entry.split_once('=') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        let key = key.trim();
        if key.eq_ignore_ascii_case("https") {
            https = Some(value);
        } else if key.eq_ignore_ascii_case("http") {
            http = Some(value);
        }
    }
    https.or(http)
}

fn default_proxy_port(scheme: Option<&str>) -> Option<u16> {
    match scheme {
        Some("https") => Some(443),
        Some("http") => Some(80),
        _ => None,
    }
}

fn parse_proxy_port(text: &str) -> Option<u16> {
    let port = text.trim().parse::<u16>().ok()?;
    (port > 0).then_some(port)
}

fn invalid_proxy_host_char(character: char) -> bool {
    character.is_whitespace()
        || character.is_control()
        || matches!(character, '@' | '/' | '\\' | '?' | '#' | '"' | '\'')
}

fn is_github_host(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    matches!(
        host.as_str(),
        "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "codeload.github.com"
            | "raw.githubusercontent.com"
    )
}

fn non_empty_trimmed(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn build_accelerator_url(template: &str, original_url: &str) -> Option<(String, String)> {
    let template = template.trim();
    if template.is_empty() {
        return None;
    }
    let built = if template.contains("{url}") {
        template.replace("{url}", original_url)
    } else if template.ends_with('/') {
        format!("{template}{original_url}")
    } else {
        format!("{template}/{original_url}")
    };
    let parts = split_url(&built).ok()?;
    let host = parts.host.trim().to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some((built, host))
}

fn push_unique_route(
    routes: &mut Vec<UpdateRoute>,
    seen: &mut Vec<(ProxyMode, String)>,
    route: UpdateRoute,
) {
    if routes.len() >= MAX_ROUTES {
        return;
    }
    if split_url(&route.url).is_err() {
        return;
    }
    if seen
        .iter()
        .any(|(proxy, url)| proxy == &route.proxy && url == &route.url)
    {
        return;
    }
    seen.push((route.proxy.clone(), route.url.clone()));
    routes.push(route);
}

/// Builds the ordered route list for `original_url`.
///
/// Order is: direct, system-auto, static system proxy, env/local proxies, then
/// accelerator mirrors (GitHub hosts only). Duplicate proxy/URL combinations
/// are removed and the result is capped at [`MAX_ROUTES`].
pub fn build_routes(original_url: &str, config: &RouteConfig) -> Vec<UpdateRoute> {
    let original_url = original_url.trim();
    let Ok(parts) = split_url(original_url) else {
        return Vec::new();
    };
    let mut routes: Vec<UpdateRoute> = Vec::new();
    let mut seen: Vec<(ProxyMode, String)> = Vec::new();

    push_unique_route(
        &mut routes,
        &mut seen,
        UpdateRoute {
            label: "direct".to_string(),
            kind: RouteKind::Direct,
            proxy: ProxyMode::Direct,
            url: original_url.to_string(),
        },
    );
    push_unique_route(
        &mut routes,
        &mut seen,
        UpdateRoute {
            label: "system-auto".to_string(),
            kind: RouteKind::SystemProxy,
            proxy: ProxyMode::SystemAuto,
            url: original_url.to_string(),
        },
    );

    let system_proxy = config.system_proxy.as_deref().and_then(normalize_proxy);
    let mut seen_proxies: Vec<String> = Vec::new();
    if let Some(proxy) = &system_proxy {
        seen_proxies.push(proxy.clone());
        push_unique_route(
            &mut routes,
            &mut seen,
            UpdateRoute {
                label: format!("system-proxy:{proxy}"),
                kind: RouteKind::SystemProxy,
                proxy: ProxyMode::Explicit(proxy.clone()),
                url: original_url.to_string(),
            },
        );
    }

    for candidate in config.env_proxies.iter().chain(config.local_proxies.iter()) {
        let Some(proxy) = normalize_proxy(candidate) else {
            continue;
        };
        if seen_proxies.contains(&proxy) {
            continue;
        }
        seen_proxies.push(proxy.clone());
        push_unique_route(
            &mut routes,
            &mut seen,
            UpdateRoute {
                label: format!("proxy:{proxy}"),
                kind: RouteKind::Proxy,
                proxy: ProxyMode::Explicit(proxy.clone()),
                url: original_url.to_string(),
            },
        );
    }

    if is_github_host(&parts.host) {
        for template in &config.accelerators {
            let Some((url, host)) = build_accelerator_url(template, original_url) else {
                continue;
            };
            push_unique_route(
                &mut routes,
                &mut seen,
                UpdateRoute {
                    label: format!("accelerator:{host}"),
                    kind: RouteKind::Accelerator,
                    proxy: ProxyMode::Direct,
                    url,
                },
            );
        }
    }

    routes
}

// ---------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------

/// Transport used by the route probes and the routed downloader.
pub trait UpdateTransport: Send + Sync {
    /// Performs a `GET` request through `route`'s proxy mode.
    fn get(
        &self,
        route: &UpdateRoute,
        headers: &[(&str, &str)],
        timeout_ms: u32,
        resource_timeout_ms: u32,
    ) -> Result<HttpResponse, UpdateError>;
}

/// WinHTTP-backed transport used by the application.
#[derive(Clone, Copy, Debug, Default)]
pub struct WinHttpTransport;

impl UpdateTransport for WinHttpTransport {
    fn get(
        &self,
        route: &UpdateRoute,
        headers: &[(&str, &str)],
        timeout_ms: u32,
        resource_timeout_ms: u32,
    ) -> Result<HttpResponse, UpdateError> {
        http_get_routed(
            &route.url,
            headers,
            &route.proxy,
            timeout_ms,
            resource_timeout_ms,
        )
    }
}

// ---------------------------------------------------------------------------
// Probing helpers
// ---------------------------------------------------------------------------

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn compute_speed_bps(bytes: usize, elapsed_ms: u64) -> u64 {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    bytes.saturating_mul(1_000) / elapsed_ms.max(1)
}

fn make_attempt(
    route: &UpdateRoute,
    elapsed_ms: u64,
    bytes: usize,
    error: Option<String>,
) -> RouteAttempt {
    RouteAttempt {
        label: route.label.clone(),
        kind: route.kind,
        ok: error.is_none(),
        elapsed_ms,
        bytes,
        speed_bps: compute_speed_bps(bytes, elapsed_ms),
        error,
    }
}

fn sort_probe_successes<T>(successes: &mut [(usize, RouteAttempt, T)]) {
    successes.sort_by(|left, right| {
        right
            .1
            .speed_bps
            .cmp(&left.1.speed_bps)
            .then_with(|| left.1.elapsed_ms.cmp(&right.1.elapsed_ms))
            .then_with(|| left.0.cmp(&right.0))
    });
}

fn summarize_failures(attempts: &[RouteAttempt]) -> String {
    attempts
        .iter()
        .map(|attempt| {
            let label = attempt.label.as_str();
            let error = attempt.error.as_deref().unwrap_or("failed");
            format!("{label}: {error}")
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn probe_feed_route(
    transport: &dyn UpdateTransport,
    route: &UpdateRoute,
    channel: UpdateChannel,
    timeout_ms: u32,
    resource_timeout_ms: u32,
) -> (RouteAttempt, Option<String>) {
    let headers = request_headers();
    let started = Instant::now();
    let result = transport.get(route, &headers, timeout_ms, resource_timeout_ms);
    let elapsed = elapsed_ms(started);
    match result {
        Ok(response) => {
            let bytes = response.body.len();
            let status = response.status;
            if status != 200 {
                return (
                    make_attempt(route, elapsed, bytes, Some(format!("HTTP status {status}"))),
                    None,
                );
            }
            let Ok(text) = String::from_utf8(response.body) else {
                return (
                    make_attempt(
                        route,
                        elapsed,
                        bytes,
                        Some("feed is not valid UTF-8".to_string()),
                    ),
                    None,
                );
            };
            match parse_feed(&text, channel) {
                Ok(_) => (make_attempt(route, elapsed, bytes, None), Some(text)),
                Err(error) => (
                    make_attempt(
                        route,
                        elapsed,
                        bytes,
                        Some(format!("invalid feed: {error}")),
                    ),
                    None,
                ),
            }
        }
        Err(error) => (
            make_attempt(route, elapsed, 0, Some(error.to_string())),
            None,
        ),
    }
}

/// Probes every feed route in parallel and returns the fastest route whose
/// response is a valid feed for `channel`.
pub fn probe_feed(
    transport: &dyn UpdateTransport,
    routes: &[UpdateRoute],
    channel: UpdateChannel,
    timeout_ms: u32,
    resource_timeout_ms: u32,
) -> Result<(UpdateRoute, String, RouteProbeReport), UpdateError> {
    if routes.is_empty() {
        return Err(UpdateError::Http(
            "no update check routes available".to_string(),
        ));
    }

    let outcomes = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(routes.len());
        for (index, route) in routes.iter().enumerate() {
            handles.push((
                index,
                route,
                scope.spawn(move || {
                    probe_feed_route(transport, route, channel, timeout_ms, resource_timeout_ms)
                }),
            ));
        }
        let mut outcomes = Vec::with_capacity(handles.len());
        for (index, route, handle) in handles {
            let (attempt, text) = match handle.join() {
                Ok(outcome) => outcome,
                Err(_) => (
                    make_attempt(route, 0, 0, Some("probe thread panicked".to_string())),
                    None,
                ),
            };
            outcomes.push((index, attempt, text));
        }
        outcomes
    });

    let mut successes: Vec<(usize, RouteAttempt, String)> = Vec::new();
    let mut failures: Vec<RouteAttempt> = Vec::new();
    for (index, attempt, text) in outcomes {
        if let Some(text) = text {
            successes.push((index, attempt, text));
        } else {
            failures.push(attempt);
        }
    }
    sort_probe_successes(&mut successes);
    let selected_index = successes.first().map(|(index, _, _)| *index);

    let mut attempts = Vec::with_capacity(successes.len() + failures.len());
    for (_, attempt, _) in &successes {
        attempts.push(attempt.clone());
    }
    attempts.extend(failures);
    for attempt in &attempts {
        tracing::debug!(
            route = %attempt.label,
            kind = ?attempt.kind,
            ok = attempt.ok,
            elapsed_ms = attempt.elapsed_ms,
            bytes = attempt.bytes,
            speed_bps = attempt.speed_bps,
            error = ?attempt.error,
            "update feed route attempt"
        );
    }

    let Some(selected_index) = selected_index else {
        let route_count = routes.len();
        let summary = summarize_failures(&attempts);
        tracing::warn!(
            routes = route_count,
            %summary,
            "all update check probe routes failed"
        );
        return Err(UpdateError::Http(format!(
            "all {route_count} update check routes failed: {summary}"
        )));
    };
    let Some((_, selected_attempt, feed_text)) = successes.into_iter().next() else {
        return Err(UpdateError::Http(
            "update feed probe produced no selected route".to_string(),
        ));
    };
    let Some(route) = routes.get(selected_index) else {
        return Err(UpdateError::Http(
            "update feed probe selected an unknown route".to_string(),
        ));
    };
    tracing::info!(
        route = %selected_attempt.label,
        speed_bps = selected_attempt.speed_bps,
        elapsed_ms = selected_attempt.elapsed_ms,
        bytes = selected_attempt.bytes,
        "update feed route selected"
    );
    let report = RouteProbeReport {
        attempts,
        selected: Some(selected_attempt.label),
    };
    Ok((route.clone(), feed_text, report))
}

fn probe_download_route(
    transport: &dyn UpdateTransport,
    route: &UpdateRoute,
    range_header: &str,
    timeout_ms: u32,
    resource_timeout_ms: u32,
) -> RouteAttempt {
    let base = request_headers();
    let mut headers: Vec<(&str, &str)> = Vec::with_capacity(base.len() + 1);
    for header in &base {
        headers.push(*header);
    }
    headers.push(("Range", range_header));

    let started = Instant::now();
    let result = transport.get(route, &headers, timeout_ms, resource_timeout_ms);
    let elapsed = elapsed_ms(started);
    match result {
        Ok(response) => {
            let bytes = response.body.len();
            let status = response.status;
            if status != 200 && status != 206 {
                return make_attempt(route, elapsed, bytes, Some(format!("HTTP status {status}")));
            }
            if bytes < 4 || !response.body.starts_with(b"PK") {
                return make_attempt(
                    route,
                    elapsed,
                    bytes,
                    Some("response is not a ZIP archive".to_string()),
                );
            }
            make_attempt(route, elapsed, bytes, None)
        }
        Err(error) => make_attempt(route, elapsed, 0, Some(error.to_string())),
    }
}

/// Probes every download route with a ranged ZIP-magic request and ranks the
/// successful routes fastest first. Never fails: an empty `ranked` list tells
/// the caller to fall back to full-download attempts in candidate order.
pub fn probe_download(
    transport: &dyn UpdateTransport,
    routes: &[UpdateRoute],
    timeout_ms: u32,
    resource_timeout_ms: u32,
) -> DownloadRoadmap {
    if routes.is_empty() {
        return DownloadRoadmap {
            ranked: Vec::new(),
            report: RouteProbeReport::default(),
        };
    }

    let range_end = RANGE_PROBE_BYTES.saturating_sub(1);
    let range_header = format!("bytes=0-{range_end}");
    let outcomes = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(routes.len());
        for (index, route) in routes.iter().enumerate() {
            let range = range_header.as_str();
            handles.push((
                index,
                route,
                scope.spawn(move || {
                    probe_download_route(transport, route, range, timeout_ms, resource_timeout_ms)
                }),
            ));
        }
        let mut outcomes = Vec::with_capacity(handles.len());
        for (index, route, handle) in handles {
            let attempt = match handle.join() {
                Ok(attempt) => attempt,
                Err(_) => make_attempt(route, 0, 0, Some("probe thread panicked".to_string())),
            };
            outcomes.push((index, attempt));
        }
        outcomes
    });

    let mut successes: Vec<(usize, RouteAttempt, ())> = Vec::new();
    let mut failures: Vec<RouteAttempt> = Vec::new();
    for (index, attempt) in outcomes {
        if attempt.ok {
            successes.push((index, attempt, ()));
        } else {
            failures.push(attempt);
        }
    }
    sort_probe_successes(&mut successes);

    let ranked: Vec<UpdateRoute> = successes
        .iter()
        .filter_map(|(index, _, _)| routes.get(*index).cloned())
        .collect();
    let selected = successes
        .first()
        .map(|(_, attempt, _)| attempt.label.clone());
    let mut attempts = Vec::with_capacity(successes.len() + failures.len());
    for (_, attempt, _) in &successes {
        attempts.push(attempt.clone());
    }
    attempts.extend(failures);
    for attempt in &attempts {
        tracing::debug!(
            route = %attempt.label,
            kind = ?attempt.kind,
            ok = attempt.ok,
            elapsed_ms = attempt.elapsed_ms,
            bytes = attempt.bytes,
            speed_bps = attempt.speed_bps,
            error = ?attempt.error,
            "update download probe route attempt"
        );
    }
    if let Some((_, attempt, _)) = successes.first() {
        tracing::info!(
            route = %attempt.label,
            speed_bps = attempt.speed_bps,
            elapsed_ms = attempt.elapsed_ms,
            bytes = attempt.bytes,
            "update download probe route selected"
        );
    } else {
        tracing::debug!(
            routes = routes.len(),
            "update download probe found no working route"
        );
    }

    DownloadRoadmap {
        ranked,
        report: RouteProbeReport { attempts, selected },
    }
}

// ---------------------------------------------------------------------------
// Routed update source
// ---------------------------------------------------------------------------

/// Ranked download routes and the probe report that produced them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadRoadmap {
    /// Successful probe routes, fastest first.
    pub ranked: Vec<UpdateRoute>,
    /// Probe attempts and selected label.
    pub report: RouteProbeReport,
}

/// Update checker/downloader that probes and selects the fastest route.
pub struct RoutedUpdateSource {
    transport: Box<dyn UpdateTransport>,
    config: RouteConfig,
    feed_url_override: Option<String>,
}

impl RoutedUpdateSource {
    /// Uses the WinHTTP transport and the system-derived route configuration.
    pub fn from_system() -> Self {
        Self::with_transport(Box::new(WinHttpTransport), RouteConfig::from_system())
    }

    /// Uses an explicit transport and route configuration.
    pub fn with_transport(transport: Box<dyn UpdateTransport>, config: RouteConfig) -> Self {
        Self {
            transport,
            config,
            feed_url_override: None,
        }
    }

    /// Overrides the feed URL for this source.
    pub fn with_feed_url(mut self, feed_url: impl Into<String>) -> Self {
        self.feed_url_override = Some(feed_url.into());
        self
    }

    fn resolve_feed_url(&self, policy: &UpdatePolicy) -> String {
        if let Some(url) = self
            .feed_url_override
            .as_deref()
            .and_then(non_empty_trimmed)
        {
            return url.to_string();
        }
        let env_value = std::env::var(FEED_URL_ENV).ok();
        if let Some(url) = env_value.as_deref().and_then(non_empty_trimmed) {
            return url.to_string();
        }
        policy.channel().feed_url().to_string()
    }

    /// Checks for an update by probing all feed routes and parsing the fastest
    /// valid response.
    pub fn check(
        &self,
        policy: &UpdatePolicy,
        current: &CurrentVersion,
    ) -> Result<UpdateCheck, UpdateError> {
        if !policy.updates_enabled || skip_update_check() {
            return Ok(UpdateCheck::Disabled);
        }
        let feed_url = self.resolve_feed_url(policy);
        let routes = build_routes(&feed_url, &self.config);
        let (_route, feed_text, _report) = probe_feed(
            self.transport.as_ref(),
            &routes,
            policy.channel(),
            FEED_PROBE_TIMEOUT_MS,
            FEED_PROBE_RESOURCE_TIMEOUT_MS,
        )?;
        check_for_update(&feed_text, current, policy)
    }

    /// Downloads the manifest archive, trying the fastest probed route first
    /// and falling back to every remaining candidate. Each response is
    /// verified against the manifest's size and SHA-256 before being returned.
    pub fn download(&self, manifest: &UpdateManifest) -> Result<Vec<u8>, UpdateError> {
        let routes = build_routes(&manifest.download_url, &self.config);
        let roadmap = probe_download(
            self.transport.as_ref(),
            &routes,
            DOWNLOAD_PROBE_TIMEOUT_MS,
            DOWNLOAD_PROBE_RESOURCE_TIMEOUT_MS,
        );

        let mut ordered: Vec<&UpdateRoute> = Vec::with_capacity(routes.len());
        for route in &roadmap.ranked {
            ordered.push(route);
        }
        for route in &routes {
            if !roadmap.ranked.contains(route) {
                ordered.push(route);
            }
        }
        if ordered.is_empty() {
            return Err(UpdateError::Http(
                "no update download routes available".to_string(),
            ));
        }

        let headers = request_headers();
        let route_count = ordered.len();
        let mut failures: Vec<String> = Vec::new();
        for route in ordered {
            let label = route.label.as_str();
            match self.transport.get(
                route,
                &headers,
                DOWNLOAD_TIMEOUT_MS,
                DOWNLOAD_RESOURCE_TIMEOUT_MS,
            ) {
                Ok(response) => {
                    if !(200..300).contains(&response.status) {
                        let status = response.status;
                        let message = format!("HTTP status {status}");
                        tracing::warn!(
                            route = %route.label,
                            status,
                            "update download route failed"
                        );
                        failures.push(format!("{label}: {message}"));
                        continue;
                    }
                    match verify_download(&response.body, manifest) {
                        Ok(()) => {
                            let bytes = response.body.len();
                            tracing::info!(
                                route = %route.label,
                                bytes,
                                "update download route selected"
                            );
                            return Ok(response.body);
                        }
                        Err(error) => {
                            tracing::warn!(
                                route = %route.label,
                                error = %error,
                                "update download route failed verification"
                            );
                            failures.push(format!("{label}: {error}"));
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        route = %route.label,
                        error = %error,
                        "update download route failed"
                    );
                    failures.push(format!("{label}: {error}"));
                }
            }
        }

        let summary = failures.join("; ");
        tracing::warn!(
            routes = route_count,
            %summary,
            "all update download routes failed"
        );
        Err(UpdateError::Http(format!(
            "all {route_count} update download routes failed: {summary}"
        )))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use crate::updater::{Checksums, ReleaseNotes, sha256_hex};

    #[derive(Clone)]
    struct Reply {
        delay_ms: u64,
        result: Result<HttpResponse, String>,
    }

    #[derive(Clone, Debug)]
    struct CallRecord {
        label: String,
        range: Option<String>,
        timeout_ms: u32,
        resource_timeout_ms: u32,
    }

    #[derive(Default)]
    struct FakeState {
        replies: Mutex<HashMap<(String, bool), Reply>>,
        calls: Mutex<Vec<CallRecord>>,
    }

    #[derive(Clone)]
    struct FakeTransport {
        state: Arc<FakeState>,
    }

    impl FakeTransport {
        fn new() -> Self {
            Self {
                state: Arc::new(FakeState::default()),
            }
        }

        fn on(
            &self,
            label: &str,
            range: bool,
            delay_ms: u64,
            result: Result<HttpResponse, String>,
        ) {
            self.state
                .replies
                .lock()
                .expect("replies lock")
                .insert((label.to_string(), range), Reply { delay_ms, result });
        }

        fn calls(&self) -> Vec<CallRecord> {
            self.state.calls.lock().expect("calls lock").clone()
        }

        fn labels_with_range(&self, has_range: bool) -> Vec<String> {
            self.calls()
                .into_iter()
                .filter(|call| call.range.is_some() == has_range)
                .map(|call| call.label)
                .collect()
        }
    }

    impl UpdateTransport for FakeTransport {
        fn get(
            &self,
            route: &UpdateRoute,
            headers: &[(&str, &str)],
            timeout_ms: u32,
            resource_timeout_ms: u32,
        ) -> Result<HttpResponse, UpdateError> {
            let range = headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("Range"))
                .map(|(_, value)| value.to_string());
            let is_range = range.is_some();
            self.state
                .calls
                .lock()
                .expect("calls lock")
                .push(CallRecord {
                    label: route.label.clone(),
                    range,
                    timeout_ms,
                    resource_timeout_ms,
                });
            let reply = self
                .state
                .replies
                .lock()
                .expect("replies lock")
                .get(&(route.label.clone(), is_range))
                .cloned();
            let Some(reply) = reply else {
                let label = route.label.as_str();
                return Err(UpdateError::Http(format!(
                    "unexpected route {label} (range={is_range})"
                )));
            };
            if reply.delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(reply.delay_ms));
            }
            reply.result.map_err(UpdateError::Http)
        }
    }

    fn response(status: u16, body: impl Into<Vec<u8>>) -> HttpResponse {
        HttpResponse {
            status,
            body: body.into(),
        }
    }

    fn feed_json(version: &str, zip_url: &str, digest: &str, size: u64) -> String {
        serde_json::json!({
            "id": 1,
            "tag_name": version,
            "name": format!("Release {version}"),
            "body": "notes",
            "prerelease": false,
            "draft": false,
            "created_at": "2027-01-01T00:00:00Z",
            "updated_at": "2027-01-01T00:00:00Z",
            "published_at": "2027-01-01T00:00:00Z",
            "assets": [
                {
                    "name": "app.zip",
                    "browser_download_url": zip_url,
                    "size": size,
                    "digest": digest
                }
            ]
        })
        .to_string()
    }

    fn payload(len: usize, seed: u8) -> Vec<u8> {
        let mut data = vec![seed; len];
        data[..4].copy_from_slice(b"PK\x03\x04");
        data
    }

    fn zip_probe() -> Vec<u8> {
        b"PK\x03\x04probe".to_vec()
    }

    fn digest_for(payload: &[u8]) -> String {
        let hash = sha256_hex(payload);
        format!("sha256:{hash}")
    }

    fn manifest_for(download_url: &str, payload: &[u8]) -> UpdateManifest {
        UpdateManifest {
            version: "v0.3.0".to_string(),
            build_number: 0,
            download_url: download_url.to_string(),
            release_notes: ReleaseNotes::default(),
            checksums: Checksums {
                zip: sha256_hex(payload),
            },
            channel: UpdateChannel::Stable,
            published_at: None,
            size: u64::try_from(payload.len()).expect("payload size"),
        }
    }

    fn policy(updates_enabled: bool) -> UpdatePolicy {
        UpdatePolicy {
            updates_enabled,
            automatically_update: false,
            include_development_versions: false,
        }
    }

    fn current() -> CurrentVersion {
        CurrentVersion::new("0.2.0", 0)
    }

    #[test]
    fn normalize_proxy_handles_schemes_credentials_and_socks() {
        assert_eq!(
            normalize_proxy("http://127.0.0.1:7890/"),
            Some("127.0.0.1:7890".to_string())
        );
        assert_eq!(
            normalize_proxy("HTTP://user:pw@Proxy.Example:8443/path"),
            Some("proxy.example:8443".to_string())
        );
        assert_eq!(
            normalize_proxy("http=127.0.0.1:7890;https=127.0.0.1:7891"),
            Some("127.0.0.1:7891".to_string())
        );
        assert_eq!(
            normalize_proxy("http://[::1]:7890"),
            Some("[::1]:7890".to_string())
        );
        assert_eq!(normalize_proxy("socks5://127.0.0.1:1080"), None);
        assert_eq!(normalize_proxy("host:0"), None);
        assert_eq!(normalize_proxy("not a proxy"), None);
    }

    #[test]
    fn accelerator_env_defaults_overrides_and_disables() {
        assert_eq!(accelerators_from_env_value(None), default_accelerators());
        assert!(accelerators_from_env_value(Some("none")).is_empty());
        assert!(accelerators_from_env_value(Some(" OFF ")).is_empty());
        assert!(accelerators_from_env_value(Some("0")).is_empty());
        assert!(accelerators_from_env_value(Some("  ")).is_empty());
        let parsed = accelerators_from_env_value(Some(
            " https://a.example/{url}, https://b.example/{url};https://a.example/{url}\n",
        ));
        assert_eq!(
            parsed,
            vec![
                "https://a.example/{url}".to_string(),
                "https://b.example/{url}".to_string(),
            ]
        );
        let defaults = default_accelerators();
        assert!(defaults.iter().any(|template| template.contains("{url}")));
        assert!(
            defaults
                .iter()
                .any(|template| template.contains("gh-proxy.com"))
        );
    }

    #[test]
    fn build_routes_orders_and_labels_all_channels() {
        let original = "https://github.com/exrun/app/releases/download/v1.0.0/app.zip";
        let config = RouteConfig {
            system_proxy: Some("http://127.0.0.1:7890".to_string()),
            env_proxies: vec![
                "http://user:pw@127.0.0.1:7891/".to_string(),
                "socks5://127.0.0.1:1080".to_string(),
                "127.0.0.1:7892".to_string(),
                "127.0.0.1:7891".to_string(),
            ],
            local_proxies: vec![
                "127.0.0.1:7890".to_string(),
                "127.0.0.1:7891".to_string(),
                "127.0.0.1:7893".to_string(),
            ],
            accelerators: vec![
                "https://mirror.example/{url}".to_string(),
                "https://prefix.example/".to_string(),
                "https://mirror.example/{url}".to_string(),
            ],
        };
        let routes = build_routes(original, &config);
        let labels: Vec<&str> = routes.iter().map(|route| route.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "direct",
                "system-auto",
                "system-proxy:127.0.0.1:7890",
                "proxy:127.0.0.1:7891",
                "proxy:127.0.0.1:7892",
                "proxy:127.0.0.1:7893",
                "accelerator:mirror.example",
                "accelerator:prefix.example",
            ]
        );
        assert_eq!(routes[0].kind, RouteKind::Direct);
        assert_eq!(routes[0].proxy, ProxyMode::Direct);
        assert_eq!(routes[0].url, original);
        assert_eq!(routes[1].kind, RouteKind::SystemProxy);
        assert_eq!(routes[1].proxy, ProxyMode::SystemAuto);
        assert_eq!(routes[1].url, original);
        assert_eq!(routes[2].kind, RouteKind::SystemProxy);
        assert_eq!(
            routes[2].proxy,
            ProxyMode::Explicit("127.0.0.1:7890".to_string())
        );
        assert_eq!(routes[3].kind, RouteKind::Proxy);
        assert_eq!(
            routes[3].proxy,
            ProxyMode::Explicit("127.0.0.1:7891".to_string())
        );
        assert_eq!(routes[3].url, original);
        assert_eq!(routes[6].kind, RouteKind::Accelerator);
        assert_eq!(routes[6].proxy, ProxyMode::Direct);
        assert_eq!(routes[6].url, format!("https://mirror.example/{original}"));
        assert_eq!(routes[7].url, format!("https://prefix.example/{original}"));
        assert!(
            routes
                .iter()
                .all(|route| !route.label.contains("pw") && !route.label.contains('@'))
        );
    }

    #[test]
    fn build_routes_applies_accelerators_only_to_github_hosts() {
        let config = RouteConfig {
            accelerators: default_accelerators(),
            ..RouteConfig::default()
        };
        let default_templates = default_accelerators();
        let non_github = build_routes("https://example.com/app.zip", &config);
        assert_eq!(
            non_github
                .iter()
                .map(|route| route.label.as_str())
                .collect::<Vec<_>>(),
            vec!["direct", "system-auto"]
        );
        let localhost = build_routes("http://127.0.0.1:8080/feed.json", &config);
        assert_eq!(localhost.len(), 2);
        let api = build_routes(
            "https://api.github.com/repos/exrun/app/releases/latest",
            &config,
        );
        assert_eq!(api.len(), 2 + default_templates.len());
        assert!(
            api.iter()
                .skip(2)
                .all(|route| route.kind == RouteKind::Accelerator)
        );
        assert!(api.iter().any(|route| {
            route.label == "accelerator:gh-proxy.com"
                && route.url
                    == "https://gh-proxy.com/https://api.github.com/repos/exrun/app/releases/latest"
        }));
        assert!(build_routes("ftp://github.com/app.zip", &config).is_empty());
    }

    #[test]
    fn build_routes_caps_at_max_routes_and_preserves_priority() {
        let accelerators: Vec<String> = (0..30)
            .map(|index| format!("https://mirror{index}.example/{{url}}"))
            .collect();
        let config = RouteConfig {
            accelerators,
            ..RouteConfig::default()
        };
        let routes = build_routes(
            "https://github.com/exrun/app/releases/download/v1/app.zip",
            &config,
        );
        assert_eq!(routes.len(), MAX_ROUTES);
        assert_eq!(routes[0].label, "direct");
        assert_eq!(routes[1].label, "system-auto");
        assert!(
            routes
                .iter()
                .any(|route| route.label == "accelerator:mirror0.example")
        );
        assert!(
            !routes
                .iter()
                .any(|route| route.label == "accelerator:mirror22.example")
        );
        let mut labels: Vec<&str> = routes.iter().map(|route| route.label.as_str()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), MAX_ROUTES);
    }

    #[test]
    fn probe_feed_selects_fastest_working_route() {
        let original = "https://github.com/exrun/app/releases/latest";
        let routes = build_routes(original, &RouteConfig::direct_only());
        assert_eq!(routes.len(), 2);
        let feed = feed_json(
            "v0.3.0",
            "https://github.com/exrun/app/releases/download/v0.3.0/app.zip",
            &digest_for(b"probe"),
            2048,
        );
        let fake = FakeTransport::new();
        fake.on("direct", false, 120, Ok(response(200, feed.clone())));
        fake.on("system-auto", false, 10, Ok(response(200, feed.clone())));
        let (route, text, report) = probe_feed(
            &fake,
            &routes,
            UpdateChannel::Stable,
            FEED_PROBE_TIMEOUT_MS,
            FEED_PROBE_RESOURCE_TIMEOUT_MS,
        )
        .expect("probe feed");
        assert_eq!(route.label, "system-auto");
        assert_eq!(text, feed);
        assert_eq!(report.selected.as_deref(), Some("system-auto"));
        assert_eq!(report.attempts.len(), 2);
        assert!(report.attempts[0].ok);
        assert_eq!(report.attempts[0].label, "system-auto");
        assert!(report.attempts[1].ok);
        assert_eq!(report.attempts[1].label, "direct");
        assert!(report.attempts[0].speed_bps > report.attempts[1].speed_bps);
        let calls = fake.calls();
        assert_eq!(calls.len(), 2);
        for call in &calls {
            assert_eq!(call.timeout_ms, FEED_PROBE_TIMEOUT_MS);
            assert_eq!(call.resource_timeout_ms, FEED_PROBE_RESOURCE_TIMEOUT_MS);
            assert!(call.range.is_none());
        }
    }

    #[test]
    fn probe_feed_ignores_invalid_responses_with_failures_last() {
        let original = "https://example.com/feed.json";
        let working = "proxy:127.0.0.1:7891";
        let routes = [
            UpdateRoute {
                label: "direct".to_string(),
                kind: RouteKind::Direct,
                proxy: ProxyMode::Direct,
                url: original.to_string(),
            },
            UpdateRoute {
                label: "system-auto".to_string(),
                kind: RouteKind::SystemProxy,
                proxy: ProxyMode::SystemAuto,
                url: original.to_string(),
            },
            UpdateRoute {
                label: "proxy:127.0.0.1:7890".to_string(),
                kind: RouteKind::Proxy,
                proxy: ProxyMode::Explicit("127.0.0.1:7890".to_string()),
                url: original.to_string(),
            },
            UpdateRoute {
                label: working.to_string(),
                kind: RouteKind::Proxy,
                proxy: ProxyMode::Explicit("127.0.0.1:7891".to_string()),
                url: original.to_string(),
            },
        ];
        let feed = feed_json(
            "v0.3.0",
            "https://example.com/app.zip",
            &digest_for(b"probe"),
            2048,
        );
        let fake = FakeTransport::new();
        fake.on("direct", false, 1, Ok(response(500, feed.clone())));
        fake.on(
            "system-auto",
            false,
            1,
            Ok(response(200, "not json".to_string())),
        );
        fake.on(
            "proxy:127.0.0.1:7890",
            false,
            1,
            Ok(response(200, vec![0xff_u8, 0xfe, 0xfd])),
        );
        fake.on(working, false, 20, Ok(response(200, feed.clone())));

        let (route, text, report) = probe_feed(
            &fake,
            &routes,
            UpdateChannel::Stable,
            FEED_PROBE_TIMEOUT_MS,
            FEED_PROBE_RESOURCE_TIMEOUT_MS,
        )
        .expect("probe feed");
        assert_eq!(route.label, working);
        assert_eq!(text, feed);
        assert_eq!(report.selected.as_deref(), Some(working));
        let labels: Vec<&str> = report
            .attempts
            .iter()
            .map(|attempt| attempt.label.as_str())
            .collect();
        assert_eq!(
            labels,
            vec![working, "direct", "system-auto", "proxy:127.0.0.1:7890"]
        );
        assert!(report.attempts[0].ok);
        assert!(
            report.attempts[1..]
                .iter()
                .all(|attempt| !attempt.ok && attempt.error.is_some())
        );
        assert!(
            report.attempts[1]
                .error
                .as_deref()
                .unwrap_or("")
                .contains("500")
        );
        assert!(
            report.attempts[2]
                .error
                .as_deref()
                .unwrap_or("")
                .contains("invalid feed")
        );
        assert!(
            report.attempts[3]
                .error
                .as_deref()
                .unwrap_or("")
                .contains("UTF-8")
        );
    }

    #[test]
    fn probe_feed_errors_when_no_route_works_or_routes_empty() {
        let fake = FakeTransport::new();
        let empty = probe_feed(
            &fake,
            &[],
            UpdateChannel::Stable,
            FEED_PROBE_TIMEOUT_MS,
            FEED_PROBE_RESOURCE_TIMEOUT_MS,
        )
        .expect_err("empty routes");
        match empty {
            UpdateError::Http(message) => {
                assert!(message.contains("no update check routes"));
            }
            other => panic!("unexpected error: {other:?}"),
        }

        let routes = build_routes(
            "https://github.com/exrun/app/releases/latest",
            &RouteConfig::direct_only(),
        );
        fake.on("direct", false, 1, Err("timeout".to_string()));
        fake.on("system-auto", false, 1, Ok(response(404, String::new())));
        let failed = probe_feed(
            &fake,
            &routes,
            UpdateChannel::Stable,
            FEED_PROBE_TIMEOUT_MS,
            FEED_PROBE_RESOURCE_TIMEOUT_MS,
        )
        .expect_err("all routes failed");
        match failed {
            UpdateError::Http(message) => {
                assert!(message.contains("all 2 update check routes failed"));
                assert!(message.contains("direct"));
                assert!(message.contains("system-auto"));
                assert!(message.contains("timeout"));
                assert!(message.contains("404"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn probe_download_ranks_fastest_zip_probe_and_rejects_bad_responses() {
        let original = "https://example.com/app.zip";
        let routes = [
            UpdateRoute {
                label: "direct".to_string(),
                kind: RouteKind::Direct,
                proxy: ProxyMode::Direct,
                url: original.to_string(),
            },
            UpdateRoute {
                label: "system-auto".to_string(),
                kind: RouteKind::SystemProxy,
                proxy: ProxyMode::SystemAuto,
                url: original.to_string(),
            },
            UpdateRoute {
                label: "proxy:127.0.0.1:7890".to_string(),
                kind: RouteKind::Proxy,
                proxy: ProxyMode::Explicit("127.0.0.1:7890".to_string()),
                url: original.to_string(),
            },
            UpdateRoute {
                label: "proxy:127.0.0.1:7891".to_string(),
                kind: RouteKind::Proxy,
                proxy: ProxyMode::Explicit("127.0.0.1:7891".to_string()),
                url: original.to_string(),
            },
        ];
        let fake = FakeTransport::new();
        fake.on(
            "direct",
            true,
            1,
            Ok(response(200, "<html>not a zip</html>".to_string())),
        );
        fake.on("system-auto", true, 100, Ok(response(200, zip_probe())));
        fake.on(
            "proxy:127.0.0.1:7890",
            true,
            10,
            Ok(response(206, zip_probe())),
        );
        fake.on(
            "proxy:127.0.0.1:7891",
            true,
            1,
            Ok(response(500, zip_probe())),
        );
        let roadmap = probe_download(
            &fake,
            &routes,
            DOWNLOAD_PROBE_TIMEOUT_MS,
            DOWNLOAD_PROBE_RESOURCE_TIMEOUT_MS,
        );
        assert_eq!(
            roadmap
                .ranked
                .iter()
                .map(|route| route.label.as_str())
                .collect::<Vec<_>>(),
            vec!["proxy:127.0.0.1:7890", "system-auto"]
        );
        assert_eq!(
            roadmap.report.selected.as_deref(),
            Some("proxy:127.0.0.1:7890")
        );
        assert_eq!(roadmap.report.attempts.len(), 4);
        assert!(roadmap.report.attempts[0].ok);
        assert_eq!(roadmap.report.attempts[0].label, "proxy:127.0.0.1:7890");
        assert!(roadmap.report.attempts[1].ok);
        assert_eq!(roadmap.report.attempts[1].label, "system-auto");
        assert!(!roadmap.report.attempts[2].ok);
        assert_eq!(roadmap.report.attempts[2].label, "direct");
        assert!(
            roadmap.report.attempts[2]
                .error
                .as_deref()
                .unwrap_or("")
                .contains("ZIP")
        );
        assert!(!roadmap.report.attempts[3].ok);
        assert_eq!(roadmap.report.attempts[3].label, "proxy:127.0.0.1:7891");
        assert!(
            roadmap.report.attempts[3]
                .error
                .as_deref()
                .unwrap_or("")
                .contains("500")
        );
        let calls = fake.calls();
        assert_eq!(calls.len(), 4);
        for call in &calls {
            assert_eq!(call.timeout_ms, DOWNLOAD_PROBE_TIMEOUT_MS);
            assert_eq!(call.resource_timeout_ms, DOWNLOAD_PROBE_RESOURCE_TIMEOUT_MS);
            assert_eq!(call.range.as_deref(), Some("bytes=0-262143"));
        }
    }

    #[test]
    fn probe_download_returns_empty_ranked_when_no_success_or_no_routes() {
        let fake = FakeTransport::new();
        let empty = probe_download(
            &fake,
            &[],
            DOWNLOAD_PROBE_TIMEOUT_MS,
            DOWNLOAD_PROBE_RESOURCE_TIMEOUT_MS,
        );
        assert!(empty.ranked.is_empty());
        assert!(empty.report.attempts.is_empty());
        assert_eq!(empty.report.selected, None);

        let routes = build_routes("https://example.com/app.zip", &RouteConfig::direct_only());
        fake.on(
            "direct",
            true,
            1,
            Ok(response(200, "<html>not a zip</html>".to_string())),
        );
        fake.on("system-auto", true, 1, Ok(response(500, zip_probe())));
        let roadmap = probe_download(
            &fake,
            &routes,
            DOWNLOAD_PROBE_TIMEOUT_MS,
            DOWNLOAD_PROBE_RESOURCE_TIMEOUT_MS,
        );
        assert!(roadmap.ranked.is_empty());
        assert_eq!(roadmap.report.selected, None);
        assert_eq!(roadmap.report.attempts.len(), 2);
        assert!(roadmap.report.attempts.iter().all(|attempt| !attempt.ok));
    }

    #[test]
    fn routed_check_disabled_makes_no_requests() {
        let fake = FakeTransport::new();
        let source =
            RoutedUpdateSource::with_transport(Box::new(fake.clone()), RouteConfig::direct_only())
                .with_feed_url("https://github.com/exrun/app/releases/latest");
        let result = source.check(&policy(false), &current()).expect("check");
        assert_eq!(result, UpdateCheck::Disabled);
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn routed_check_probes_and_returns_manifest_from_fastest_route() {
        let download_url = "https://github.com/exrun/app/releases/download/v0.3.0/app.zip";
        let body = payload(2048, 7);
        let digest = digest_for(&body);
        let old_feed = feed_json("v0.2.0", download_url, &digest, 2048);
        let new_feed = feed_json("v0.3.0", download_url, &digest, 2048);
        let fake = FakeTransport::new();
        fake.on("direct", false, 100, Ok(response(200, old_feed)));
        fake.on("system-auto", false, 10, Ok(response(200, new_feed)));
        let source =
            RoutedUpdateSource::with_transport(Box::new(fake.clone()), RouteConfig::direct_only())
                .with_feed_url("https://api.github.com/repos/exrun/app/releases/latest");

        let check = source.check(&policy(true), &current()).expect("check");
        let manifest = match check {
            UpdateCheck::Available(manifest) => manifest,
            other => panic!("expected available update, got {other:?}"),
        };
        assert_eq!(manifest.version, "v0.3.0");
        assert_eq!(manifest.download_url, download_url);
        assert_eq!(manifest.checksums.zip, sha256_hex(&body));
        assert_eq!(manifest.size, 2048);
        let calls = fake.calls();
        assert_eq!(calls.len(), 2);
        for call in &calls {
            assert_eq!(call.timeout_ms, FEED_PROBE_TIMEOUT_MS);
            assert_eq!(call.resource_timeout_ms, FEED_PROBE_RESOURCE_TIMEOUT_MS);
            assert!(call.range.is_none());
        }
        let labels: Vec<&str> = calls.iter().map(|call| call.label.as_str()).collect();
        assert!(labels.contains(&"direct"));
        assert!(labels.contains(&"system-auto"));
    }

    fn proxy_config() -> RouteConfig {
        RouteConfig {
            system_proxy: None,
            env_proxies: Vec::new(),
            local_proxies: vec!["127.0.0.1:7890".to_string()],
            accelerators: Vec::new(),
        }
    }

    #[test]
    fn routed_download_falls_back_to_second_ranked_route_after_checksum_mismatch() {
        let download_url = "https://example.com/releases/app.zip";
        let good = payload(2048, 11);
        let tampered = payload(2048, 99);
        let manifest = manifest_for(download_url, &good);
        let fake = FakeTransport::new();
        fake.on("direct", true, 100, Ok(response(206, zip_probe())));
        fake.on("system-auto", true, 10, Ok(response(206, zip_probe())));
        fake.on(
            "proxy:127.0.0.1:7890",
            true,
            40,
            Ok(response(206, zip_probe())),
        );
        fake.on("system-auto", false, 0, Ok(response(200, tampered)));
        fake.on(
            "proxy:127.0.0.1:7890",
            false,
            0,
            Ok(response(200, good.clone())),
        );
        let source = RoutedUpdateSource::with_transport(Box::new(fake.clone()), proxy_config());

        let downloaded = source.download(&manifest).expect("download");
        assert_eq!(downloaded, good);
        assert_eq!(
            fake.labels_with_range(false),
            vec![
                "system-auto".to_string(),
                "proxy:127.0.0.1:7890".to_string(),
            ]
        );
        assert_eq!(fake.labels_with_range(true).len(), 3);
        let full_calls: Vec<CallRecord> = fake
            .calls()
            .into_iter()
            .filter(|call| call.range.is_none())
            .collect();
        assert_eq!(full_calls.len(), 2);
        assert_eq!(full_calls[0].timeout_ms, DOWNLOAD_TIMEOUT_MS);
        assert_eq!(
            full_calls[0].resource_timeout_ms,
            DOWNLOAD_RESOURCE_TIMEOUT_MS
        );
    }

    #[test]
    fn routed_download_falls_back_to_second_ranked_route_after_http_failure() {
        let download_url = "https://example.com/releases/app.zip";
        let good = payload(2048, 23);
        let manifest = manifest_for(download_url, &good);
        let fake = FakeTransport::new();
        fake.on("direct", true, 100, Ok(response(206, zip_probe())));
        fake.on("system-auto", true, 10, Ok(response(206, zip_probe())));
        fake.on(
            "proxy:127.0.0.1:7890",
            true,
            40,
            Ok(response(206, zip_probe())),
        );
        fake.on("system-auto", false, 0, Ok(response(503, good.clone())));
        fake.on(
            "proxy:127.0.0.1:7890",
            false,
            0,
            Ok(response(200, good.clone())),
        );
        let source = RoutedUpdateSource::with_transport(Box::new(fake.clone()), proxy_config());

        let downloaded = source.download(&manifest).expect("download");
        assert_eq!(downloaded, good);
        assert_eq!(
            fake.labels_with_range(false),
            vec![
                "system-auto".to_string(),
                "proxy:127.0.0.1:7890".to_string(),
            ]
        );
    }

    #[test]
    fn routed_download_uses_all_routes_when_probe_finds_no_success() {
        let download_url = "https://example.com/releases/app.zip";
        let good = payload(2048, 31);
        let manifest = manifest_for(download_url, &good);
        let fake = FakeTransport::new();
        fake.on(
            "direct",
            true,
            1,
            Ok(response(405, "range not supported".to_string())),
        );
        fake.on("system-auto", true, 1, Ok(response(500, zip_probe())));
        fake.on("direct", false, 0, Ok(response(200, good.clone())));
        let source =
            RoutedUpdateSource::with_transport(Box::new(fake.clone()), RouteConfig::direct_only());

        let downloaded = source.download(&manifest).expect("download");
        assert_eq!(downloaded, good);
        assert_eq!(fake.labels_with_range(false), vec!["direct".to_string()]);
        assert_eq!(fake.labels_with_range(true).len(), 2);
    }

    #[test]
    fn routed_download_errors_when_all_routes_fail() {
        let download_url = "https://example.com/releases/app.zip";
        let good = payload(2048, 47);
        let tampered = payload(2048, 53);
        let manifest = manifest_for(download_url, &good);
        let fake = FakeTransport::new();
        fake.on("direct", true, 60, Ok(response(206, zip_probe())));
        fake.on("system-auto", true, 10, Ok(response(206, zip_probe())));
        fake.on("system-auto", false, 0, Ok(response(200, tampered)));
        fake.on("direct", false, 0, Ok(response(500, good)));
        let source =
            RoutedUpdateSource::with_transport(Box::new(fake.clone()), RouteConfig::direct_only());

        let error = source.download(&manifest).expect_err("all fail");
        match error {
            UpdateError::Http(message) => {
                assert!(message.contains("all 2 update download routes failed"));
                assert!(message.contains("system-auto"));
                assert!(message.contains("direct"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
        assert_eq!(
            fake.labels_with_range(false),
            vec!["system-auto".to_string(), "direct".to_string()]
        );
    }

    fn print_live_attempts(report: &RouteProbeReport) {
        for attempt in &report.attempts {
            println!(
                "  route={} kind={:?} ok={} elapsed={}ms bytes={} speed={}B/s error={:?}",
                attempt.label,
                attempt.kind,
                attempt.ok,
                attempt.elapsed_ms,
                attempt.bytes,
                attempt.speed_bps,
                attempt.error
            );
        }
    }

    #[test]
    #[ignore = "live network: probes real GitHub release feed channels"]
    fn live_probe_github_feed() {
        let config = RouteConfig::from_system();
        let policy = UpdatePolicy {
            updates_enabled: true,
            automatically_update: false,
            include_development_versions: false,
        };
        let feed_url = policy.channel().feed_url();
        let routes = build_routes(feed_url, &config);
        println!(
            "live feed routes: {}",
            routes
                .iter()
                .map(|route| route.label.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        let (route, _body, report) = probe_feed(
            &WinHttpTransport,
            &routes,
            policy.channel(),
            FEED_PROBE_TIMEOUT_MS,
            FEED_PROBE_RESOURCE_TIMEOUT_MS,
        )
        .expect("at least one live feed route works");
        println!("selected live feed route: {}", route.label);
        print_live_attempts(&report);
    }

    #[test]
    #[ignore = "live network: probes and downloads the released v0.2.0 ZIP"]
    fn live_download_release_zip() {
        let download_url =
            "https://github.com/exrun/Loop4Win/releases/download/v0.2.0/Loop4Win-0.2.0.zip";
        let manifest = UpdateManifest {
            version: "v0.2.0".to_string(),
            build_number: 0,
            download_url: download_url.to_string(),
            release_notes: ReleaseNotes::default(),
            checksums: Checksums {
                zip: "1fa2a6730214b3c8cb811567bef613ed4c9a7a61ddcba4fb66492ca9c89ef5b5".to_string(),
            },
            channel: UpdateChannel::Stable,
            published_at: None,
            size: 5_042_661,
        };
        let config = RouteConfig::from_system();
        let routes = build_routes(download_url, &config);
        let roadmap = probe_download(
            &WinHttpTransport,
            &routes,
            DOWNLOAD_PROBE_TIMEOUT_MS,
            DOWNLOAD_PROBE_RESOURCE_TIMEOUT_MS,
        );
        println!(
            "live download ranked routes: {:?}",
            roadmap
                .ranked
                .iter()
                .map(|route| route.label.as_str())
                .collect::<Vec<_>>()
        );
        print_live_attempts(&roadmap.report);
        let source = RoutedUpdateSource::from_system();
        let body = source
            .download(&manifest)
            .expect("at least one live download route works");
        assert_eq!(body.len() as u64, manifest.size);
        verify_download(&body, &manifest).expect("downloaded ZIP matches digest");
        println!("live download verified: {} bytes", body.len());
    }
}
