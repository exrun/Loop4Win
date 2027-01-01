//! Pure onboarding logic (`M5-8`, `docs/09` U-13): the four steps, the trigger
//! key choices (with the AltGr recommendation of `docs/09` U-01), the answers
//! and the `settings.json` they produce.
//!
//! Everything here is free of egui and Win32 so the wizard's data can be unit
//! tested; the window in the parent module only renders it.

use std::collections::BTreeSet;
use std::path::Path;

use crate::i18n::tf;
use loop_core::config::{Settings, save_settings};
use loop_core::keycode::KeyCode;

/// Window title of the wizard (`docs/09` U-13, verbatim).
pub const ONBOARDING_TITLE: &str = "Welcome to Loop";

/// One-line description of step 1 (`docs/09` U-13, verbatim).
pub const WELCOME_TEXT: &str = "Hold the trigger key and move the mouse to arrange windows.";

/// UIPI note on step 1 (`docs/09` U-09/U-13, verbatim).
pub const UIPI_TEXT: &str =
    "Loop cannot control windows running as administrator unless Loop is started as administrator.";

/// Hint on the Done page (`docs/09` U-13 step 4).
pub const DONE_HINT: &str = "Hold the trigger key and drag to choose a window action. Right-click the tray icon for settings.";

/// Why `F24` is recommended on an AltGr layout (`docs/09` U-01).
pub const ALTGR_HINT: &str = "Your keyboard layout types special characters with AltGr on Right Alt. F24 is recommended so Loop never intercepts those characters (most keyboards reach it with Fn or not at all; the trigger also works with the mouse).";

/// The four wizard pages (`docs/09` U-13).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Step 1: what Loop does, the UIPI note, `Get Started` / `Skip`.
    Welcome,
    /// Step 2: trigger key — `Right Alt` / `F24` / `Record…`.
    TriggerKey,
    /// Step 3: middle click, autostart, default keybinds.
    Options,
    /// Step 4: write the configuration, register `loop://`, start the daemon.
    Done,
}

impl Step {
    /// Every step in wizard order.
    pub const ALL: [Step; 4] = [Step::Welcome, Step::TriggerKey, Step::Options, Step::Done];
    /// Number of steps (`docs/09` U-13: 4 steps).
    pub const COUNT: usize = Self::ALL.len();

    /// Zero-based position of the step.
    pub fn index(self) -> usize {
        match self {
            Self::Welcome => 0,
            Self::TriggerKey => 1,
            Self::Options => 2,
            Self::Done => 3,
        }
    }

    /// The step at `index`, clamped to the last step.
    pub fn from_index(index: usize) -> Self {
        Self::ALL[index.min(Self::COUNT - 1)]
    }

    /// The next step (`Done` stays `Done`).
    pub fn next(self) -> Self {
        Self::from_index(self.index() + 1)
    }

    /// The previous step (`Welcome` stays `Welcome`).
    pub fn previous(self) -> Self {
        Self::from_index(self.index().saturating_sub(1))
    }

    /// Short heading shown at the top of the page.
    pub fn heading(self) -> &'static str {
        match self {
            Self::Welcome => "Welcome to Loop",
            Self::TriggerKey => "Choose your trigger key",
            Self::Options => "Set up Loop",
            Self::Done => "You're all set",
        }
    }
}

/// The three trigger key choices of step 2 (`docs/09` U-01/U-13).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TriggerChoice {
    /// Right Alt — the default trigger (`triggerKey = ["RAlt"]`).
    RightAlt,
    /// F24 — safe on every layout; the recommendation on AltGr layouts.
    F24,
    /// A key recorded by the user (`Record…`).
    Recorded,
}

impl TriggerChoice {
    /// The choices in display order.
    pub const ALL: [TriggerChoice; 3] = [
        TriggerChoice::RightAlt,
        TriggerChoice::F24,
        TriggerChoice::Recorded,
    ];

    /// Button label; the recommended choice is marked (`docs/09` U-13 step 2).
    pub fn label(self, altgr_layout: bool) -> &'static str {
        match (self, altgr_layout) {
            (Self::RightAlt, true) => "Right Alt",
            (Self::RightAlt, false) => "Right Alt (Recommended)",
            (Self::F24, true) => "F24 (Recommended)",
            (Self::F24, false) => "F24",
            (Self::Recorded, _) => "Record…",
        }
    }

    /// The trigger key of a preset choice; `None` for `Recorded` (the recorded
    /// key is kept in [`OnboardingAnswers::trigger_key`]).
    pub fn key_code(self) -> Option<KeyCode> {
        match self {
            Self::RightAlt => Some(KeyCode::RightAlt),
            Self::F24 => Some(KeyCode::F24),
            Self::Recorded => None,
        }
    }
}

/// The trigger the wizard recommends for this keyboard layout (`docs/09`
/// U-01): `F24` on AltGr layouts (Right Alt types special characters there),
/// `RightAlt` otherwise.
pub fn recommended_trigger(altgr_layout: bool) -> TriggerChoice {
    if altgr_layout {
        TriggerChoice::F24
    } else {
        TriggerChoice::RightAlt
    }
}

/// The AltGr explanation to show on step 2; `None` on layouts without AltGr.
pub fn altgr_hint(altgr_layout: bool) -> Option<&'static str> {
    altgr_layout.then_some(ALTGR_HINT)
}

/// What the user picked in the wizard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnboardingAnswers {
    /// Keys that hold Loop open (`triggerKey`).
    pub trigger_key: BTreeSet<KeyCode>,
    /// `middleClickTriggersLoop` (`docs/09` U-04, default off).
    pub middle_click: bool,
    /// `launchAtLogin` (the Done step also writes the Run key).
    pub launch_at_login: bool,
    /// `true` keeps Loop's default keybinds; `false` writes an empty list
    /// (`docs/09` §3).
    pub default_keybinds: bool,
}

impl Default for OnboardingAnswers {
    fn default() -> Self {
        Self::defaults()
    }
}

impl OnboardingAnswers {
    /// The answers the wizard starts with: the recommended trigger, middle
    /// click off, autostart off, default keybinds on (`docs/09` U-13 step 3).
    pub fn initial(altgr_layout: bool) -> Self {
        let trigger = recommended_trigger(altgr_layout)
            .key_code()
            .unwrap_or(KeyCode::RightAlt);
        Self {
            trigger_key: BTreeSet::from([trigger]),
            middle_click: false,
            launch_at_login: false,
            default_keybinds: true,
        }
    }

    /// `Skip`: the plain default configuration with `RAlt` (`docs/09` U-13
    /// "Skip 后使用默认配置（RAlt）并启动 daemon").
    pub fn defaults() -> Self {
        Self {
            trigger_key: BTreeSet::from([KeyCode::RightAlt]),
            middle_click: false,
            launch_at_login: false,
            default_keybinds: true,
        }
    }

    /// Applies a preset choice; `Recorded` keeps the key the recorder set.
    pub fn choose_trigger(&mut self, choice: TriggerChoice) {
        if let Some(key) = choice.key_code() {
            self.trigger_key = BTreeSet::from([key]);
        }
    }

    /// Uses the keys recorded on step 2 as the trigger (`Record…`).
    pub fn set_recorded_trigger(&mut self, keys: impl IntoIterator<Item = KeyCode>) {
        self.trigger_key = keys.into_iter().collect();
    }

    /// Display text of the trigger (`RAlt`, `F24`, `RA…`).
    pub fn trigger_label(&self) -> String {
        if self.trigger_key.is_empty() {
            return "None".to_owned();
        }
        self.trigger_key
            .iter()
            .map(|key| key.name())
            .collect::<Vec<_>>()
            .join("+")
    }
}

/// Turns the answers into the settings the wizard writes (`docs/09` §3,
/// U-13): the trigger, the middle-click and autostart flags, and the default
/// keybinds or an empty list.
pub fn build_settings(answers: &OnboardingAnswers) -> Settings {
    let mut settings = Settings {
        trigger_key: answers.trigger_key.clone(),
        middle_click_triggers_loop: answers.middle_click,
        launch_at_login: answers.launch_at_login,
        ..Settings::default()
    };
    if !answers.default_keybinds {
        settings.keybinds.clear();
    }
    settings
}

/// Writes the answers to `settings_path` (`settings.json`, atomic replace
/// through `loop_core::config::save_settings`) and returns what was written.
pub fn write_config(settings_path: &Path, answers: &OnboardingAnswers) -> anyhow::Result<Settings> {
    let settings = build_settings(answers);
    if let Err(error) = save_settings(settings_path, &settings) {
        let hint = match &error {
            loop_core::config::ConfigError::Io(io)
                if io.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                " (access denied: make sure Loop runs from a normal folder at Medium integrity, e.g. run `icacls \"<folder>\" /setintegritylevel \"(OI)(CI)M\" /T`, and that the Loop data folder is writable)"
            }
            _ => "",
        };
        return Err(anyhow::anyhow!(
            "cannot write {}: {error}{hint}",
            settings_path.display()
        ));
    }
    Ok(settings)
}

/// What the Done step did, so the page can show warnings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FinishReport {
    /// Non-fatal problems (`loop://` registration, Run key, daemon start).
    pub warnings: Vec<String>,
    /// Whether a new daemon process was started.
    pub spawned_daemon: bool,
}

/// The Done step of the wizard (`docs/09` U-13): write `settings.json`,
/// register `loop://`, write or remove the autostart Run key, start the daemon
/// when it is not running and ask a running daemon to reload so the chosen
/// trigger key works immediately.
pub fn finish_onboarding(
    settings_path: &Path,
    answers: &OnboardingAnswers,
    exe: &Path,
) -> anyhow::Result<FinishReport> {
    let mut report = FinishReport::default();
    write_config(settings_path, answers)?;
    if let Err(error) = loop_win::register_loop_url_scheme(exe) {
        report.warnings.push(tf(
            "Could not register the loop:// URL scheme: {error}",
            &[("error", &format!("{error:#}"))],
        ));
    }
    if let Err(error) = loop_win::set_autostart(answers.launch_at_login, exe) {
        report.warnings.push(tf(
            "Could not update the login autostart entry: {error}",
            &[("error", &format!("{error:#}"))],
        ));
    }
    if daemon_running() {
        // The config watcher would pick the new file up within 500 ms; ask the
        // daemon to reload now so the recorded trigger key reacts at once.
        if let Err(error) = loop_win::send_request("loop://internal/reload") {
            report.warnings.push(tf(
                "The running daemon did not reload yet: {error}",
                &[("error", &format!("{error:#}"))],
            ));
        }
    } else {
        match spawn_daemon(exe) {
            Ok(()) => report.spawned_daemon = true,
            Err(error) => report.warnings.push(tf(
                "Could not start the daemon: {error}",
                &[("error", &format!("{error:#}"))],
            )),
        }
    }
    Ok(report)
}

/// Whether the daemon already runs: it holds the single-instance mutex
/// (`loop_win::single_instance`), so acquiring it fails while it is alive.
pub fn daemon_running() -> bool {
    match loop_win::single_instance::acquire() {
        Some(guard) => {
            drop(guard);
            false
        }
        None => true,
    }
}

/// Starts `exe --daemon --start-hidden` (`docs/09` U-13 step 4; the same
/// command line the autostart Run entry uses).
pub fn spawn_daemon(exe: &Path) -> anyhow::Result<()> {
    std::process::Command::new(exe)
        .args(["--daemon", "--start-hidden"])
        .spawn()
        .map(|_| ())
        .map_err(|error| anyhow::anyhow!("cannot start {} --daemon: {error}", exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "loop-onboarding-wizard-{name}-{}-{nanos}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    // ----- step data ------------------------------------------------------

    #[test]
    fn wizard_has_four_steps_in_the_documented_order() {
        assert_eq!(Step::COUNT, 4);
        assert_eq!(
            Step::ALL,
            [Step::Welcome, Step::TriggerKey, Step::Options, Step::Done]
        );
        assert_eq!(Step::Welcome.index(), 0);
        assert_eq!(Step::TriggerKey.index(), 1);
        assert_eq!(Step::Options.index(), 2);
        assert_eq!(Step::Done.index(), 3);
        assert_eq!(ONBOARDING_TITLE, "Welcome to Loop");
    }

    #[test]
    fn steps_navigate_forwards_and_backwards_and_clamp() {
        assert_eq!(Step::Welcome.next(), Step::TriggerKey);
        assert_eq!(Step::TriggerKey.next(), Step::Options);
        assert_eq!(Step::Options.next(), Step::Done);
        assert_eq!(Step::Done.next(), Step::Done);
        assert_eq!(Step::Done.previous(), Step::Options);
        assert_eq!(Step::Options.previous(), Step::TriggerKey);
        assert_eq!(Step::TriggerKey.previous(), Step::Welcome);
        assert_eq!(Step::Welcome.previous(), Step::Welcome);
        for step in Step::ALL {
            assert_eq!(Step::from_index(step.index()), step);
            assert!(!step.heading().is_empty());
        }
    }

    // ----- trigger choices (U-01) -----------------------------------------

    #[test]
    fn right_alt_is_recommended_without_altgr_and_f24_with_altgr() {
        assert_eq!(recommended_trigger(false), TriggerChoice::RightAlt);
        assert_eq!(recommended_trigger(true), TriggerChoice::F24);
        assert_eq!(
            TriggerChoice::RightAlt.label(false),
            "Right Alt (Recommended)"
        );
        assert_eq!(TriggerChoice::RightAlt.label(true), "Right Alt");
        assert_eq!(TriggerChoice::F24.label(true), "F24 (Recommended)");
        assert_eq!(TriggerChoice::F24.label(false), "F24");
        assert_eq!(TriggerChoice::Recorded.label(false), "Record…");
        assert_eq!(TriggerChoice::Recorded.label(true), "Record…");
        assert_eq!(altgr_hint(false), None);
        assert!(altgr_hint(true).is_some_and(|hint| hint.contains("AltGr")));
    }

    #[test]
    fn initial_answers_follow_the_layout() {
        let plain = OnboardingAnswers::initial(false);
        assert_eq!(plain.trigger_key, BTreeSet::from([KeyCode::RightAlt]));
        assert!(!plain.middle_click);
        assert!(!plain.launch_at_login);
        assert!(plain.default_keybinds);
        assert_eq!(plain.trigger_label(), "RightAlt");

        let altgr = OnboardingAnswers::initial(true);
        assert_eq!(altgr.trigger_key, BTreeSet::from([KeyCode::F24]));
        assert_eq!(altgr.trigger_label(), "F24");

        // Skip always keeps the RAlt default, even on an AltGr layout.
        let skipped = OnboardingAnswers::defaults();
        assert_eq!(skipped.trigger_key, BTreeSet::from([KeyCode::RightAlt]));
        assert_eq!(skipped, OnboardingAnswers::default());
    }

    #[test]
    fn choosing_and_recording_a_trigger_updates_the_answers() {
        let mut answers = OnboardingAnswers::initial(false);
        answers.choose_trigger(TriggerChoice::F24);
        assert_eq!(answers.trigger_label(), "F24");
        // `Recorded` keeps whatever the recorder set.
        answers.set_recorded_trigger([KeyCode::F13]);
        answers.choose_trigger(TriggerChoice::Recorded);
        assert_eq!(answers.trigger_label(), "F13");
        answers.choose_trigger(TriggerChoice::RightAlt);
        assert_eq!(answers.trigger_label(), "RightAlt");
    }

    // ----- config writing -------------------------------------------------

    #[test]
    fn build_settings_applies_every_option() {
        let answers = OnboardingAnswers {
            trigger_key: BTreeSet::from([KeyCode::F24]),
            middle_click: true,
            launch_at_login: true,
            default_keybinds: true,
        };
        let settings = build_settings(&answers);
        assert_eq!(settings.trigger_key, BTreeSet::from([KeyCode::F24]));
        assert!(settings.middle_click_triggers_loop);
        assert!(settings.launch_at_login);
        // The 10 default keybinds stay (`docs/09` §3).
        assert_eq!(settings.keybinds.len(), 10);
        // Everything else is the default configuration.
        assert_eq!(
            Settings {
                trigger_key: Settings::default().trigger_key,
                middle_click_triggers_loop: false,
                launch_at_login: false,
                ..settings.clone()
            },
            Settings::default()
        );
    }

    #[test]
    fn declining_the_default_keybinds_writes_an_empty_list() {
        let answers = OnboardingAnswers {
            trigger_key: BTreeSet::from([KeyCode::RightAlt]),
            middle_click: false,
            launch_at_login: false,
            default_keybinds: false,
        };
        let settings = build_settings(&answers);
        assert!(settings.keybinds.is_empty());
        assert_eq!(settings.trigger_key, BTreeSet::from([KeyCode::RightAlt]));
        // Unlike the default, the wizard never writes F24 unless chosen.
        assert_ne!(settings.trigger_key, BTreeSet::from([KeyCode::F24]));
    }

    #[test]
    fn write_config_writes_a_reloadable_settings_file() {
        let dir = temp_dir("write");
        let path = dir.join("settings.json");
        assert!(!path.exists());

        let answers = OnboardingAnswers {
            trigger_key: BTreeSet::from([KeyCode::F24]),
            middle_click: true,
            launch_at_login: false,
            default_keybinds: false,
        };
        let written = write_config(&path, &answers).expect("settings written");
        assert!(path.exists());
        assert_eq!(written.trigger_key, BTreeSet::from([KeyCode::F24]));

        // The file on disk is the written configuration, version 1.
        let reloaded = loop_core::config::load_settings(&path);
        assert_eq!(reloaded.version, 1);
        assert_eq!(reloaded.trigger_key, BTreeSet::from([KeyCode::F24]));
        assert!(reloaded.middle_click_triggers_loop);
        assert!(!reloaded.launch_at_login);
        assert!(reloaded.keybinds.is_empty());

        // Running the wizard again overwrites the file with the new answers.
        let mut second = OnboardingAnswers::defaults();
        second.launch_at_login = true;
        let rewritten = write_config(&path, &second).expect("settings rewritten");
        assert_eq!(rewritten.trigger_key, BTreeSet::from([KeyCode::RightAlt]));
        let reloaded = loop_core::config::load_settings(&path);
        assert_eq!(reloaded.trigger_key, BTreeSet::from([KeyCode::RightAlt]));
        assert!(reloaded.launch_at_login);
        assert_eq!(reloaded.keybinds.len(), 10);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_config_creates_missing_parent_directories() {
        let dir = temp_dir("parents");
        let path = dir.join("nested").join("Loop").join("settings.json");
        let answers = OnboardingAnswers::defaults();
        assert!(write_config(&path, &answers).is_ok());
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
