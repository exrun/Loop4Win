//! Daemon UX notifications and config hot-reload policy (batch B4: M4-4, M4-6,
//! M4-9).
//!
//! Spec: `docs/09-windows-ux-adaptation.md` U-09 (UIPI balloon, at most once
//! per daemon process lifetime), U-12 §5 / `docs/07` M4-4 (`enableGestures` is
//! P2: log once), `docs/07` M4-6 / `docs/02` §9 (`settings.json` hot reload:
//! bad JSON keeps the last valid settings, parse failures retry after 200 ms,
//! a removed file resets to the defaults).
//!
//! Everything here is pure policy + logging: no Win32 calls other than the
//! injected/injected-by-default balloon sink, no sleeping, no globals. The
//! coordinator (lane L1) owns the instances:
//!
//! ```text
//! config load / reload : let mut ux = UxNotifier::new();   // DaemonState field
//!                        ux.note_gestures(&settings);       // enableGestures -> P2 log once
//! action failure       : if ux.report_action_error(hwnd, exe, &error) { /* balloon shown */ }
//! hot reload           : match reload.plan(&settings_path) {
//!                            ReloadPlan::Apply { settings, .. } => { ... }
//!                            ReloadPlan::Retry => schedule(now + 200ms, ConfigReloaded),
//!                            ReloadPlan::KeepPrevious => { /* plan_reload logged */ }
//!                        }
//! ```
//!
//! # Why not `load_settings` on reload
//!
//! `loop_core::config::load_settings` is the *startup* policy: on bad JSON it
//! backs the file up as `<path>.bad-<ts>` and returns [`Settings::default`].
//! Applied to a running daemon that would silently reset every setting (and
//! rename the user's file) while the editor is half-way through writing it.
//! [`plan_reload`] therefore parses the text itself, never touches a file that
//! fails to parse, and tells the coordinator to retry after
//! [`RELOAD_RETRY_MS`] before finally keeping the previous valid settings.

use std::path::Path;

use loop_core::config::{CURRENT_VERSION, KNOWN_KEYS, Settings};

// ---------------------------------------------------------------------------
// UIPI / gestures notifications (M4-9, M4-4)
// ---------------------------------------------------------------------------

/// Title of the UIPI tray balloon (`docs/09` U-09).
pub const UIPI_BALLOON_TITLE: &str = "Loop cannot control this window";

/// Body of the UIPI tray balloon (`docs/09` U-09, verbatim).
pub const UIPI_BALLOON_MESSAGE: &str =
    "Loop cannot control windows running as administrator unless Loop is started as administrator.";

/// Where a balloon goes: `(title, message) -> result`. The default sink is
/// `loop_win::tray::show_balloon`; tests inject a recorder.
type BalloonSink = Box<dyn Fn(&str, &str) -> anyhow::Result<()> + Send>;

/// Daemon-lifetime UX notification state (`docs/09` U-09).
///
/// * `uipi_notified` — the UIPI tray balloon has been shown (at most once per
///   daemon lifetime, no matter how many elevated windows refuse an action).
/// * `gestures_notice_logged` — the "gestures are P2" warning has been logged.
pub struct UxNotifier {
    uipi_notified: bool,
    gestures_notice_logged: bool,
    balloon: BalloonSink,
}

impl std::fmt::Debug for UxNotifier {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UxNotifier")
            .field("uipi_notified", &self.uipi_notified)
            .field("gestures_notice_logged", &self.gestures_notice_logged)
            .finish()
    }
}

impl Default for UxNotifier {
    fn default() -> Self {
        Self::new()
    }
}

impl UxNotifier {
    /// A notifier whose balloons go to the tray icon
    /// (`loop_win::tray::show_balloon`).
    pub fn new() -> Self {
        Self::with_balloon(loop_win::tray::show_balloon)
    }

    /// A notifier with a custom balloon sink (tests, diagnostics).
    pub fn with_balloon(
        balloon: impl Fn(&str, &str) -> anyhow::Result<()> + Send + 'static,
    ) -> Self {
        Self {
            uipi_notified: false,
            gestures_notice_logged: false,
            balloon: Box::new(balloon),
        }
    }

    /// Whether the UIPI balloon was already shown (or attempted).
    pub fn uipi_notified(&self) -> bool {
        self.uipi_notified
    }

    /// Whether the "gestures are P2" warning was already logged.
    pub fn gestures_notice_logged(&self) -> bool {
        self.gestures_notice_logged
    }

    /// Shows the UIPI tray balloon at most once per daemon lifetime
    /// (`docs/09` U-09). Returns `true` when this call consumed the
    /// notification (the balloon was attempted); `false` on every later call.
    ///
    /// A missing tray icon is not an error: the failure is logged and the
    /// quota is still consumed so repeated refusals never retry the balloon.
    pub fn notify_uipi_once(&mut self) -> bool {
        if self.uipi_notified {
            return false;
        }
        self.uipi_notified = true;
        match (self.balloon)(UIPI_BALLOON_TITLE, UIPI_BALLOON_MESSAGE) {
            Ok(()) => tracing::info!("UIPI tray balloon shown"),
            Err(error) => {
                tracing::warn!("UIPI tray balloon unavailable: {error:#}");
            }
        }
        true
    }

    /// Records a UIPI / elevation refusal (`docs/09` U-09): always logs a
    /// `tracing::warn!` naming the window handle and executable, and shows the
    /// tray balloon once per daemon lifetime. Returns `true` when this call
    /// showed the balloon.
    pub fn report_uipi_refusal(&mut self, hwnd: Option<u64>, exe: Option<&str>) -> bool {
        let hwnd = hwnd.map_or_else(|| "<none>".to_owned(), |hwnd| format!("{hwnd:#x}"));
        let exe = exe.unwrap_or("<unknown>");
        tracing::warn!(
            %hwnd,
            %exe,
            "access denied (UIPI): {UIPI_BALLOON_MESSAGE}"
        );
        self.notify_uipi_once()
    }

    /// Convenience for the applier and the automation runner: reports `error`
    /// as a UIPI refusal when it is one (`actions::is_access_denied`), and only
    /// logs at debug otherwise. Returns `true` when a balloon was shown.
    pub fn report_action_error(
        &mut self,
        hwnd: Option<u64>,
        exe: Option<&str>,
        error: &anyhow::Error,
    ) -> bool {
        if crate::daemon::actions::is_access_denied(error) {
            self.report_uipi_refusal(hwnd, exe)
        } else {
            tracing::debug!(?hwnd, ?exe, "action failed (not a UIPI refusal): {error:#}");
            false
        }
    }

    /// `enableGestures` is P2 (`docs/09` U-12 §5, `docs/07` M4-4): when the
    /// setting is on, log once that touchpad gestures are not implemented yet.
    /// Returns `true` when this call logged the notice.
    pub fn note_gestures(&mut self, settings: &Settings) -> bool {
        if !settings.enable_gestures || self.gestures_notice_logged {
            return false;
        }
        self.gestures_notice_logged = true;
        tracing::info!(
            gestures = settings.gestures.len(),
            "touchpad gestures enabled (a Precision Touchpad is required)"
        );
        true
    }
}

// ---------------------------------------------------------------------------
// settings.json hot reload (M4-6)
// ---------------------------------------------------------------------------

/// How long the coordinator waits before retrying a `settings.json` that
/// failed to read or parse (`docs/02` §9: "解析失败重试 200ms 后再决定回退").
pub const RELOAD_RETRY_MS: u64 = 200;

/// What the coordinator should do after one hot-reload attempt.
#[derive(Clone, Debug, PartialEq)]
pub enum ReloadPlan {
    /// Use these settings. `reset_to_defaults` is `true` when `settings.json`
    /// had been removed (the "Reset to defaults" path, `docs/09` U-12) and
    /// `settings` are the defaults.
    Apply {
        /// The freshly parsed (or default) settings. Boxed so the enum stays
        /// small next to the unit variants (`Settings` is ~330 bytes).
        settings: Box<Settings>,
        /// The file was missing: the settings are the defaults.
        reset_to_defaults: bool,
    },
    /// The file could not be read or parsed yet (an editor is mid-write):
    /// retry after [`RELOAD_RETRY_MS`].
    Retry,
    /// The retry failed too: keep the previous valid settings. The reason was
    /// already logged by [`plan_reload`].
    KeepPrevious,
}

/// Parses `settings.json` text for hot reload without touching the file.
///
/// Same document rules as `loop_core::config::try_load_settings` — a JSON
/// object, `version` missing/null/`<= CURRENT_VERSION`, missing keys filled
/// from [`Settings::default`] — but with no backup, rewrite or default
/// fallback: every problem is returned as an error message.
pub fn parse_settings_text(text: &str) -> Result<Settings, String> {
    let mut value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    let Some(object) = value.as_object_mut() else {
        return Err("the settings file must contain a JSON object".to_owned());
    };
    // `version` missing or null is read as v1 (`docs/09` U-16); the key is
    // dropped so serde fills in the current version from the defaults.
    if let Some(version) = object.remove("version")
        && !version.is_null()
    {
        let parsed = version
            .as_u64()
            .ok_or_else(|| format!("'version' must be a non-negative integer, found {version}"))?;
        if parsed > u64::from(CURRENT_VERSION) {
            return Err(format!(
                "unsupported settings version {parsed}; this build understands up to version \
                 {CURRENT_VERSION}"
            ));
        }
    }
    for key in object.keys() {
        if !KNOWN_KEYS.contains(&key.as_str()) {
            tracing::warn!("dropping unknown settings key '{key}' on hot reload");
        }
    }
    let mut settings: Settings =
        serde_json::from_value(value).map_err(|error| format!("invalid settings JSON: {error}"))?;
    settings.version = CURRENT_VERSION;
    Ok(settings)
}

/// Decides what to do with `path` on hot-reload attempt `attempt` (`0` = the
/// first try, `1` = the retry [`RELOAD_RETRY_MS`] later).
///
/// * The file is missing → the "Reset to defaults" path (`docs/09` U-12: the
///   settings window deletes `settings.json`): the defaults are applied and
///   `reset_to_defaults` is set. Nothing is written here — the daemon writes
///   the default document on the next start (`load_or_init`, `docs/03` §9.3).
/// * The file cannot be read or does not parse → `Retry` on the first attempt,
///   `KeepPrevious` on the retry. The file is never backed up, renamed or
///   overwritten, so a half-written `settings.json` cannot reset the running
///   daemon or destroy the user's edits.
pub fn plan_reload(path: &Path, attempt: u32) -> ReloadPlan {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            tracing::info!(
                path = %path.display(),
                "settings.json is gone; resetting to the default settings"
            );
            return ReloadPlan::Apply {
                settings: Box::new(Settings::default()),
                reset_to_defaults: true,
            };
        }
        Err(error) => return retry_or_keep(path, &format!("cannot be read: {error}"), attempt),
    };
    match parse_settings_text(&text) {
        Ok(settings) => ReloadPlan::Apply {
            settings: Box::new(settings),
            reset_to_defaults: false,
        },
        Err(error) => retry_or_keep(path, &error, attempt),
    }
}

fn retry_or_keep(path: &Path, reason: &str, attempt: u32) -> ReloadPlan {
    if attempt == 0 {
        tracing::warn!(
            path = %path.display(),
            %reason,
            "settings.json is not usable yet; retrying in {RELOAD_RETRY_MS} ms"
        );
        ReloadPlan::Retry
    } else {
        tracing::warn!(
            path = %path.display(),
            %reason,
            "settings.json is still not usable; keeping the previous settings"
        );
        ReloadPlan::KeepPrevious
    }
}

/// Retry bookkeeping for [`plan_reload`]: keeps the attempt counter across the
/// coordinator's scheduled retry (`DaemonState` field, one per daemon).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ReloadTracker {
    attempt: u32,
}

impl ReloadTracker {
    /// A tracker at the first attempt.
    pub fn new() -> Self {
        Self::default()
    }

    /// The attempt number the next [`Self::plan`] call uses (`0` first, `1` on
    /// the retry).
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// Plans one reload and advances the bookkeeping: [`ReloadPlan::Retry`]
    /// makes the next call the final retry; `Apply` and `KeepPrevious` start a
    /// fresh sequence.
    pub fn plan(&mut self, path: &Path) -> ReloadPlan {
        let plan = plan_reload(path, self.attempt);
        self.attempt = match plan {
            ReloadPlan::Retry => self.attempt.saturating_add(1),
            ReloadPlan::Apply { .. } | ReloadPlan::KeepPrevious => 0,
        };
        plan
    }

    /// Drops any pending retry (shutdown, explicit reload request).
    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    type RecordedBalloons = Arc<Mutex<Vec<(String, String)>>>;
    type RecordingSink = Box<dyn Fn(&str, &str) -> anyhow::Result<()> + Send>;

    /// A balloon recorder: returns every `(title, message)` pair it received.
    fn recorder() -> (RecordedBalloons, RecordingSink) {
        let seen: RecordedBalloons = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        (
            seen,
            Box::new(move |title: &str, message: &str| {
                sink.lock()
                    .unwrap()
                    .push((title.to_owned(), message.to_owned()));
                Ok(())
            }),
        )
    }

    fn temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let leaf = format!(
            "loop-app-ux-notify-{name}-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        // Prefer the workspace `target/test-tmp` (like the loop-core config
        // tests); fall back to the OS temp directory when that is read-only.
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(&leaf);
        if std::fs::create_dir_all(&workspace).is_ok() {
            return workspace;
        }
        let fallback = std::env::temp_dir().join(leaf);
        std::fs::create_dir_all(&fallback).unwrap();
        fallback
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    // ----- UIPI balloon (M4-9) -------------------------------------------

    #[test]
    fn uipi_balloon_text_matches_the_document() {
        assert_eq!(
            UIPI_BALLOON_MESSAGE,
            "Loop cannot control windows running as administrator unless Loop is started as \
             administrator."
        );
        assert!(!UIPI_BALLOON_TITLE.is_empty());
    }

    #[test]
    fn notify_uipi_once_shows_the_balloon_exactly_once() {
        let (seen, sink) = recorder();
        let mut notifier = UxNotifier::with_balloon(sink);
        assert!(!notifier.uipi_notified());

        assert!(notifier.notify_uipi_once());
        assert!(notifier.uipi_notified());
        // Every later refusal is swallowed by the state field.
        for _ in 0..5 {
            assert!(!notifier.notify_uipi_once());
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, UIPI_BALLOON_TITLE);
        assert_eq!(seen[0].1, UIPI_BALLOON_MESSAGE);
    }

    #[test]
    fn report_uipi_refusal_balloons_once_across_windows() {
        let (seen, sink) = recorder();
        let mut notifier = UxNotifier::with_balloon(sink);
        assert!(notifier.report_uipi_refusal(Some(0x1234), Some("notepad.exe")));
        assert!(!notifier.report_uipi_refusal(Some(0x5678), Some("cmd.exe")));
        assert!(!notifier.report_uipi_refusal(None, None));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn balloon_failure_still_consumes_the_once_quota() {
        let mut notifier =
            UxNotifier::with_balloon(|_, _| Err(anyhow::anyhow!("no active tray icon")));
        assert!(notifier.notify_uipi_once());
        assert!(notifier.uipi_notified());
        assert!(!notifier.notify_uipi_once());
    }

    #[test]
    fn report_action_error_only_balloons_for_uipi_refusals() {
        let (seen, sink) = recorder();
        let mut notifier = UxNotifier::with_balloon(sink);

        let other = anyhow::anyhow!("the window is gone");
        assert!(!notifier.report_action_error(Some(0x10), Some("app.exe"), &other));
        assert!(!notifier.uipi_notified());
        assert!(seen.lock().unwrap().is_empty());

        // `ERROR_ACCESS_DENIED` from an elevated window (`actions::is_access_denied`).
        let denied = anyhow::anyhow!("SetWindowPos failed: Access is denied. (0x80070005)");
        assert!(notifier.report_action_error(Some(0x10), Some("notepad.exe"), &denied));
        assert!(notifier.uipi_notified());
        let wrapped = anyhow::anyhow!("failed").context("Access is denied.");
        assert!(!notifier.report_action_error(Some(0x10), Some("notepad.exe"), &wrapped));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    // ----- gestures notice (M4-4) ----------------------------------------

    #[test]
    fn note_gestures_logs_once_only_when_enabled() {
        let mut notifier = UxNotifier::with_balloon(|_, _| Ok(()));
        let off = Settings::default();
        assert!(!off.enable_gestures);
        assert!(!notifier.note_gestures(&off));
        assert!(!notifier.gestures_notice_logged());

        let on = Settings {
            enable_gestures: true,
            ..Settings::default()
        };
        assert!(notifier.note_gestures(&on));
        assert!(notifier.gestures_notice_logged());
        assert!(!notifier.note_gestures(&on));
        // Turning it off and on again does not repeat the notice.
        assert!(!notifier.note_gestures(&off));
        assert!(!notifier.note_gestures(&on));
    }

    // ----- hot reload (M4-6) ---------------------------------------------

    #[test]
    fn parse_settings_text_accepts_a_complete_or_partial_document() {
        let defaults = Settings::default();
        let json = serde_json::to_string(&defaults).unwrap();
        assert_eq!(parse_settings_text(&json).unwrap(), defaults);

        // Missing keys are filled from the defaults (docs/03 §9.3).
        let partial = parse_settings_text(r#"{"sizeIncrement": 40}"#).unwrap();
        assert_eq!(partial.size_increment, 40.0);
        assert_eq!(partial.trigger_delay, defaults.trigger_delay);
        assert_eq!(partial.keybinds.len(), defaults.keybinds.len());
        assert_eq!(partial.version, CURRENT_VERSION);

        // A null version is read as v1 (docs/09 U-16).
        assert_eq!(
            parse_settings_text(r#"{"version": null}"#).unwrap().version,
            CURRENT_VERSION
        );
        assert_eq!(
            parse_settings_text(r#"{"version": 0}"#).unwrap().version,
            CURRENT_VERSION
        );
        // Unknown keys are dropped, not rejected.
        assert!(parse_settings_text(r#"{"notAKey": 1}"#).is_ok());
    }

    #[test]
    fn parse_settings_text_rejects_bad_documents() {
        assert!(parse_settings_text("{ not json").is_err());
        assert!(parse_settings_text("[1, 2, 3]").is_err());
        assert!(parse_settings_text(r#"{"version": 2}"#).is_err());
        assert!(parse_settings_text(r#"{"version": "one"}"#).is_err());
        assert!(parse_settings_text(r#"{"triggerDelay": "soon"}"#).is_err());
        let unsupported = parse_settings_text(r#"{"version": 7}"#).unwrap_err();
        assert!(
            unsupported.contains("unsupported settings version 7"),
            "{unsupported}"
        );
    }

    #[test]
    fn plan_reload_applies_a_valid_file() {
        let dir = temp_dir("apply");
        let path = dir.join("settings.json");
        let edited = Settings {
            size_increment: 40.0,
            ..Settings::default()
        };
        std::fs::write(&path, serde_json::to_string_pretty(&edited).unwrap()).unwrap();

        match plan_reload(&path, 0) {
            ReloadPlan::Apply {
                settings,
                reset_to_defaults,
            } => {
                assert_eq!(settings.size_increment, 40.0);
                assert!(!reset_to_defaults);
            }
            other => panic!("unexpected plan {other:?}"),
        }
    }

    #[test]
    fn plan_reload_keeps_the_previous_settings_for_bad_json() {
        let dir = temp_dir("bad-json");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{ \"triggerDelay\": 0.2,").unwrap();

        // First attempt: retry in 200 ms.
        assert_eq!(plan_reload(&path, 0), ReloadPlan::Retry);
        // Retry: still invalid -> keep the previous settings.
        assert_eq!(plan_reload(&path, 1), ReloadPlan::KeepPrevious);
        assert_eq!(plan_reload(&path, 2), ReloadPlan::KeepPrevious);
        // Nothing was renamed, backed up or overwritten.
        assert_eq!(file_names(&dir), vec!["settings.json".to_string()]);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{ \"triggerDelay\": 0.2,"
        );
    }

    #[test]
    fn plan_reload_resets_to_defaults_when_the_file_is_removed() {
        let dir = temp_dir("reset");
        let path = dir.join("settings.json");
        // The settings window's "Reset to defaults" deletes the file.
        match plan_reload(&path, 0) {
            ReloadPlan::Apply {
                settings,
                reset_to_defaults,
            } => {
                assert!(reset_to_defaults);
                assert_eq!(*settings, Settings::default());
            }
            other => panic!("unexpected plan {other:?}"),
        }
        // `plan_reload` is pure: it does not write the file; the daemon writes
        // the default document on the next start (`load_or_init`).
        assert!(file_names(&dir).is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn reload_tracker_retries_once_then_starts_over() {
        let dir = temp_dir("tracker");
        let path = dir.join("settings.json");
        std::fs::write(&path, "not json").unwrap();

        let mut tracker = ReloadTracker::new();
        assert_eq!(tracker.attempt(), 0);
        assert_eq!(tracker.plan(&path), ReloadPlan::Retry);
        assert_eq!(tracker.attempt(), 1);
        assert_eq!(tracker.plan(&path), ReloadPlan::KeepPrevious);
        assert_eq!(tracker.attempt(), 0);

        // The file is fixed on the next poll: the tracker applies it.
        std::fs::write(&path, r#"{"sizeIncrement": 40}"#).unwrap();
        match tracker.plan(&path) {
            ReloadPlan::Apply { settings, .. } => assert_eq!(settings.size_increment, 40.0),
            other => panic!("unexpected plan {other:?}"),
        }
        assert_eq!(tracker.attempt(), 0);
    }
}
