//! Settings validation and conflict warnings (`M5-10`, `docs/09` U-01/U-02/U-10).
//!
//! [`validate_settings`] is what the settings window (and anything else that
//! writes `settings.json`) asks before saving:
//!
//! * an **empty trigger** is the one [`Severity::Error`]: saving is refused
//!   ([`can_save`] is `false`, the editor shows the red message);
//! * a **keybind conflict** (`loop_core::bindings::conflicting_ids` /
//!   `conflict_key`, `docs/03` §4.3) is flagged on each conflicting row with
//!   the `docs/06` binding note [`NOTE_KEYBIND_CONFLICT`] ("Conflicts with
//!   another keybind"); like the source app (where conflicting keybinds stay
//!   in the list as `isActive: false` + `note`) it does not block saving, so
//!   it is a [`Severity::Warning`] and the row is rendered red from its note;
//! * a plain letter/digit trigger, a `Win` trigger, `F12`, an AltGr layout
//!   whose trigger is `RightAlt`, a Windows reserved shortcut (`LWin+R`,
//!   `Ctrl+Shift+Esc`, …) and a keybind reusing the single-side trigger
//!   modifier are [`Severity::Warning`]s: they are shown, but the settings can
//!   still be saved (`docs/09` U-10: "出现警告但可保存").
//!
//! The rules are pure; only [`validate_settings`] reads the keyboard layout
//! (`loop_win::keyboard_is_altgr_layout`). Tests use
//! [`validate_settings_with`] so they do not depend on the machine's layout.

use crate::i18n::{t, tf};
use std::collections::BTreeSet;

use loop_core::bindings::Keybind;
use loop_core::config::Settings;
use loop_core::keycode::{KeyCode, fold_sides};

/// Note attached to a conflicting keybind (`docs/06` §15 binding `note`,
/// verbatim: "Conflicts with another keybind").
pub const NOTE_KEYBIND_CONFLICT: &str = "Conflicts with another keybind";

/// Note of the empty-trigger error.
pub const NOTE_SET_A_TRIGGER: &str = "Set at least one trigger key before saving";

/// Settings field of trigger issues.
pub const FIELD_TRIGGER_KEY: &str = "triggerKey";

/// Settings field of keybind issues.
pub const FIELD_KEYBINDS: &str = "keybinds";

/// How serious a [`ValidationIssue`] is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Red: the settings cannot be saved as they are.
    Error,
    /// Amber: the user is warned, saving stays possible.
    Warning,
}

impl Severity {
    /// Whether this issue blocks saving.
    pub fn blocks_save(self) -> bool {
        matches!(self, Self::Error)
    }
}

/// One validation finding (`docs/09` U-10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationIssue {
    /// `Error` (red, blocks saving) or `Warning` (saving allowed).
    pub severity: Severity,
    /// Settings field or binding family the issue belongs to
    /// ([`FIELD_TRIGGER_KEY`], [`FIELD_KEYBINDS`]).
    pub field: String,
    /// The binding the issue is about: a keybind's `configID` (or its `id`
    /// when it has none); `None` for settings-level issues.
    pub key: Option<String>,
    /// Short explanation shown next to the control or row.
    pub message: String,
    /// Extra note for red rows (`docs/06` binding `note` semantics).
    pub note: Option<String>,
}

impl ValidationIssue {
    /// A blocking, red issue.
    pub fn error(
        field: impl Into<String>,
        key: Option<String>,
        message: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Error,
            field: field.into(),
            key,
            message: message.into(),
            note: Some(note.into()),
        }
    }

    /// A non-blocking warning.
    pub fn warning(
        field: impl Into<String>,
        key: Option<String>,
        message: impl Into<String>,
        note: Option<String>,
    ) -> Self {
        Self {
            severity: Severity::Warning,
            field: field.into(),
            key,
            message: message.into(),
            note,
        }
    }

    /// Whether this issue is an error (red row).
    pub fn is_error(&self) -> bool {
        self.severity.blocks_save()
    }
}

/// Validates `settings` against the machine's keyboard layout (`docs/09`
/// U-01/U-02/U-10).
pub fn validate_settings(settings: &Settings) -> Vec<ValidationIssue> {
    validate_settings_with(settings, loop_win::keyboard_is_altgr_layout())
}

/// [`validate_settings`] with the AltGr layout decision injected (tests,
/// diagnostics).
pub fn validate_settings_with(settings: &Settings, altgr_layout: bool) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    issues.extend(trigger_issues(settings, altgr_layout));
    issues.extend(keybind_conflict_issues(settings));
    issues.extend(reserved_shortcut_issues(settings));
    issues.extend(single_side_modifier_issues(settings));
    issues
}

/// Whether `issues` allow saving: `false` while any [`Severity::Error`] is
/// present (`docs/09` U-10: an empty trigger is rejected; keybind conflicts,
/// reserved shortcuts and layout hints are warnings the source app keeps as
/// inactive bindings, so they never block saving).
pub fn can_save(issues: &[ValidationIssue]) -> bool {
    !has_errors(issues)
}

/// Whether any issue is an error.
pub fn has_errors(issues: &[ValidationIssue]) -> bool {
    issues.iter().any(ValidationIssue::is_error)
}

/// The issues attached to one keybind (`configID` or `id`), e.g. to mark a
/// row red in the keybind list.
pub fn issues_for_keybind<'a>(
    issues: &'a [ValidationIssue],
    keybind: &Keybind,
) -> Vec<&'a ValidationIssue> {
    let label = keybind_label(keybind);
    issues
        .iter()
        .filter(|issue| issue.key.as_deref() == Some(label.as_str()))
        .collect()
}

/// The display key of a keybind: its `configID`, else its `id`.
pub fn keybind_label(keybind: &Keybind) -> String {
    keybind
        .config_id
        .clone()
        .unwrap_or_else(|| keybind.id.to_string())
}

// ---------------------------------------------------------------------------
// Trigger checks (U-01 / U-10)
// ---------------------------------------------------------------------------

/// Every issue of the trigger key: the empty error and the non-blocking
/// warnings (plain typing key, `Win`, `F12`, AltGr).
pub fn trigger_issues(settings: &Settings, altgr_layout: bool) -> Vec<ValidationIssue> {
    if settings.trigger_key.is_empty() {
        return vec![empty_trigger_issue()];
    }
    let mut issues = plain_trigger_issues(&settings.trigger_key);
    issues.extend(altgr_trigger_issue(settings, altgr_layout));
    issues
}

/// The empty trigger is the one hard error of the trigger field (`docs/09`
/// U-10: "保存含空的 trigger → 拒绝并给出原因").
pub fn empty_trigger_issue() -> ValidationIssue {
    ValidationIssue::error(
        FIELD_TRIGGER_KEY,
        None,
        t("The trigger key cannot be empty."),
        t(NOTE_SET_A_TRIGGER),
    )
}

/// Warnings for trigger keys that interfere with normal use: plain typing keys
/// (`docs/09` U-10), `Win` (`U-01`) and `F12` (screenshot / recording tools,
/// `U-01`).
pub fn plain_trigger_issues(trigger_keys: &BTreeSet<KeyCode>) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    for key in trigger_keys {
        if is_plain_typing_key(*key) {
            issues.push(ValidationIssue::warning(
                FIELD_TRIGGER_KEY,
                None,
                tf(
                    "The trigger key {key} is a regular typing key and will intercept normal typing.",
                    &[("key", &key.name())],
                ),
                Some(t("Use RAlt, F24 or another key you never type.")),
            ));
        }
        if matches!(key, KeyCode::LeftWin | KeyCode::RightWin) {
            issues.push(ValidationIssue::warning(
                FIELD_TRIGGER_KEY,
                None,
                tf(
                    "The trigger key {key} is a Windows key and interferes with Windows shortcuts.",
                    &[("key", &key.name())],
                ),
                Some(t("Win+* shortcuts are handled by Windows itself.")),
            ));
        }
        if *key == KeyCode::F12 {
            issues.push(ValidationIssue::warning(
                FIELD_TRIGGER_KEY,
                None,
                t("F12 is commonly used by screenshot and recording tools."),
                Some(t(
                    "Choose another key if F12 already does something on this PC.",
                )),
            ));
        }
    }
    issues
}

/// AltGr hint of `docs/09` U-01: on a layout that types special characters
/// with Right Alt, a trigger containing `RAlt` intercepts them.
pub fn altgr_trigger_issue(settings: &Settings, altgr_layout: bool) -> Option<ValidationIssue> {
    if !altgr_layout || !settings.trigger_key.contains(&KeyCode::RightAlt) {
        return None;
    }
    Some(ValidationIssue::warning(
        FIELD_TRIGGER_KEY,
        None,
        t(
            "Your keyboard layout uses AltGr on Right Alt; a Right Alt trigger also intercepts AltGr characters.",
        ),
        Some(t("Choose F24 (or record another safe key) instead.")),
    ))
}

/// Whether `key` is a regular typing key: a letter, a digit or a punctuation
/// key that types characters when pressed alone (`docs/09` U-10: a plain
/// letter/digit trigger warns "会拦截正常输入").
pub fn is_plain_typing_key(key: KeyCode) -> bool {
    use KeyCode as K;
    matches!(
        key,
        K::A | K::B
            | K::C
            | K::D
            | K::E
            | K::F
            | K::G
            | K::H
            | K::I
            | K::J
            | K::K
            | K::L
            | K::M
            | K::N
            | K::O
            | K::P
            | K::Q
            | K::R
            | K::S
            | K::T
            | K::U
            | K::V
            | K::W
            | K::X
            | K::Y
            | K::Z
            | K::Digit0
            | K::Digit1
            | K::Digit2
            | K::Digit3
            | K::Digit4
            | K::Digit5
            | K::Digit6
            | K::Digit7
            | K::Digit8
            | K::Digit9
            | K::Space
            | K::Tab
            | K::Return
            | K::Backspace
            | K::Minus
            | K::Equal
            | K::LeftBracket
            | K::RightBracket
            | K::Backslash
            | K::Semicolon
            | K::Quote
            | K::Grave
            | K::Comma
            | K::Period
            | K::Slash
    )
}

// ---------------------------------------------------------------------------
// Keybind conflicts (docs/03 §4.3, docs/09 U-10)
// ---------------------------------------------------------------------------

/// Every keybind that shares its keys with another one, flagged with the
/// `Conflicts with another keybind` note (`docs/03` §4.3
/// `conflictKey`/`conflictingIDs`, `docs/06` binding `note`/`isActive`).
///
/// The issue is a [`Severity::Warning`] (saving stays possible: the source app
/// keeps conflicting keybinds in the list as inactive rows), marked red by its
/// [`NOTE_KEYBIND_CONFLICT`] note. Unassigned keybinds and keybinds that can
/// never match (their keys collide with the trigger) do not conflict
/// (`conflict_key` returns `None`), so they produce no issue.
pub fn keybind_conflict_issues(settings: &Settings) -> Vec<ValidationIssue> {
    let conflicting = Keybind::all_conflicting_ids(
        &settings.keybinds,
        &settings.trigger_key,
        settings.side_dependent_trigger_key,
    );
    if conflicting.is_empty() {
        return Vec::new();
    }
    let mut issues = Vec::new();
    for keybind in &settings.keybinds {
        if !conflicting.contains(&keybind.id) {
            continue;
        }
        let label = keybind_label(keybind);
        let partners = conflict_partners(settings, keybind);
        let message = if partners.is_empty() {
            tf(
                "Keybind {label} conflicts with another keybind.",
                &[("label", &label)],
            )
        } else {
            tf(
                "Keybind {label} conflicts with {partners}.",
                &[("label", &label), ("partners", &partners.join(", "))],
            )
        };
        issues.push(ValidationIssue::warning(
            FIELD_KEYBINDS,
            Some(label),
            message,
            Some(t(NOTE_KEYBIND_CONFLICT)),
        ));
    }
    issues
}

/// The labels of the keybinds `keybind` conflicts with (`conflicting_ids`
/// without `keybind` itself).
fn conflict_partners(settings: &Settings, keybind: &Keybind) -> Vec<String> {
    let ids = keybind.conflicting_ids(
        &settings.trigger_key,
        settings.side_dependent_trigger_key,
        &settings.keybinds,
    );
    let mut partners: Vec<String> = settings
        .keybinds
        .iter()
        .filter(|other| other.id != keybind.id && ids.contains(&other.id))
        .map(keybind_label)
        .collect();
    partners.sort();
    partners.dedup();
    partners
}

// ---------------------------------------------------------------------------
// Windows reserved shortcuts (docs/09 U-02 / U-10)
// ---------------------------------------------------------------------------

/// The Windows-reserved second keys of `LWin/RWin + key` (`docs/09` U-10:
/// `L,E,D,I,R,S,Tab,V,X,A` and the arrow keys; `Print` has no `KeyCode`).
const RESERVED_WIN_KEYS: [(KeyCode, &str); 14] = [
    (KeyCode::L, "Win+L"),
    (KeyCode::E, "Win+E"),
    (KeyCode::D, "Win+D"),
    (KeyCode::I, "Win+I"),
    (KeyCode::R, "Win+R"),
    (KeyCode::S, "Win+S"),
    (KeyCode::Tab, "Win+Tab"),
    (KeyCode::V, "Win+V"),
    (KeyCode::X, "Win+X"),
    (KeyCode::A, "Win+A"),
    (KeyCode::Up, "Win+Up"),
    (KeyCode::Down, "Win+Down"),
    (KeyCode::Left, "Win+Left"),
    (KeyCode::Right, "Win+Right"),
];

/// The Windows shortcut `keys` would collide with, if any (`docs/09` U-02 /
/// U-10): `Win+{L,E,D,I,R,S,Tab,V,X,A,arrows}`, `Ctrl+Shift+Esc` and
/// `Ctrl+Alt+Del`. Sides are folded (`RWin+L` is `Win+L`); extra held keys do
/// not avoid the collision.
pub fn reserved_shortcut_label(keys: &BTreeSet<KeyCode>) -> Option<&'static str> {
    let folded = fold_sides(keys);
    if folded.contains(&KeyCode::LeftWin) {
        for (key, label) in RESERVED_WIN_KEYS {
            if folded.contains(&key) {
                return Some(label);
            }
        }
    }
    if contains_all(
        &folded,
        &[KeyCode::LeftControl, KeyCode::LeftShift, KeyCode::Escape],
    ) {
        return Some("Ctrl+Shift+Esc");
    }
    if contains_all(
        &folded,
        &[KeyCode::LeftControl, KeyCode::LeftAlt, KeyCode::Delete],
    ) {
        return Some("Ctrl+Alt+Del");
    }
    None
}

fn contains_all(keys: &BTreeSet<KeyCode>, required: &[KeyCode]) -> bool {
    required.iter().all(|key| keys.contains(key))
}

/// A warning for every keybind whose effective keys (trigger + keybind keys,
/// or the keys alone when it bypasses the trigger) hit a Windows reserved
/// shortcut. Warnings only: the binding still saves (`docs/09` U-10:
/// "`LWin+L` 警告可保存").
pub fn reserved_shortcut_issues(settings: &Settings) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    for keybind in &settings.keybinds {
        let effective = keybind.effective_keys(&settings.trigger_key);
        let Some(label) = reserved_shortcut_label(&effective) else {
            continue;
        };
        let label_key = keybind_label(keybind);
        issues.push(ValidationIssue::warning(
            FIELD_KEYBINDS,
            Some(label_key.clone()),
            tf(
                "Keybind {label} may conflict with the Windows shortcut {shortcut}.",
                &[("label", &label_key), ("shortcut", label)],
            ),
            Some(tf(
                "Windows handles {shortcut} itself; Loop cannot intercept it.",
                &[("shortcut", label)],
            )),
        ));
    }
    issues
}

// ---------------------------------------------------------------------------
// Single-side modifier trigger (docs/09 U-02)
// ---------------------------------------------------------------------------

/// A warning when a single-modifier trigger is side dependent and a keybind
/// uses the same modifier (`docs/09` U-02: "trigger 是单侧修饰键且 keybind
/// 使用同侧修饰键").
pub fn single_side_modifier_issues(settings: &Settings) -> Vec<ValidationIssue> {
    if !settings.side_dependent_trigger_key || settings.trigger_key.len() != 1 {
        return Vec::new();
    }
    let Some(trigger) = settings.trigger_key.iter().next().copied() else {
        return Vec::new();
    };
    if !trigger.is_modifier() {
        return Vec::new();
    }
    let base = trigger.base_modifier();
    let mut issues = Vec::new();
    for keybind in &settings.keybinds {
        let uses_same_modifier = keybind
            .keys
            .iter()
            .any(|key| *key == trigger || key.base_modifier() == base);
        if !uses_same_modifier {
            continue;
        }
        let label = keybind_label(keybind);
        issues.push(ValidationIssue::warning(
            FIELD_KEYBINDS,
            Some(label.clone()),
            tf(
                "Keybind {label} uses {modifier}, the same modifier as the single-side trigger {trigger}.",
                &[
                    ("label", &label),
                    ("modifier", &base.name()),
                    ("trigger", &trigger.name()),
                ],
            ),
            Some(t(
                "Holding the trigger already holds this modifier; pick another key for the keybind.",
            )),
        ));
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::action::{BindingTarget, WindowAction};
    use loop_core::bindings::{default_uuid, key_set};
    use loop_core::direction::WindowDirection;

    fn maximize() -> WindowAction {
        WindowAction::new(WindowDirection::Maximize)
    }

    fn keybind(seq: u32, config_id: &str, keys: &[KeyCode]) -> Keybind {
        Keybind::from_keys(
            default_uuid(seq),
            Some(config_id.to_owned()),
            keys,
            false,
            BindingTarget::Action { action: maximize() },
        )
    }

    fn default_settings() -> Settings {
        Settings::default()
    }

    // ----- defaults / trigger (U-01, U-10) ---------------------------------

    #[test]
    fn default_settings_have_no_issues() {
        let issues = validate_settings_with(&default_settings(), false);
        assert!(issues.is_empty(), "{issues:?}");
        assert!(can_save(&issues));
        // With AltGr the only finding is the hint (a warning).
        let altgr = validate_settings_with(&default_settings(), true);
        assert_eq!(altgr.len(), 1);
        assert_eq!(altgr[0].severity, Severity::Warning);
        assert!(can_save(&altgr));
        // The public entry point never fails the default settings.
        let live = validate_settings(&default_settings());
        assert!(!has_errors(&live), "{live:?}");
        assert!(can_save(&live));
    }

    #[test]
    fn empty_trigger_is_rejected_with_a_reason() {
        let settings = Settings {
            trigger_key: BTreeSet::new(),
            ..default_settings()
        };
        let issues = validate_settings_with(&settings, false);
        assert_eq!(issues.len(), 1, "{issues:?}");
        let issue = &issues[0];
        assert_eq!(issue.severity, Severity::Error);
        assert!(issue.is_error());
        assert_eq!(issue.field, FIELD_TRIGGER_KEY);
        assert_eq!(issue.key, None);
        assert!(
            issue.message.contains("cannot be empty"),
            "{}",
            issue.message
        );
        assert_eq!(issue.note.as_deref(), Some(NOTE_SET_A_TRIGGER));
        assert!(has_errors(&issues));
        assert!(!can_save(&issues), "an empty trigger must block saving");
    }

    #[test]
    fn plain_letter_and_digit_triggers_warn_but_can_be_saved() {
        for key in [KeyCode::A, KeyCode::Z, KeyCode::Digit7] {
            let settings = Settings {
                trigger_key: BTreeSet::from([key]),
                ..default_settings()
            };
            let issues = validate_settings_with(&settings, false);
            assert_eq!(issues.len(), 1, "{key:?}: {issues:?}");
            assert_eq!(issues[0].severity, Severity::Warning);
            assert_eq!(issues[0].field, FIELD_TRIGGER_KEY);
            assert!(
                issues[0].message.contains("intercept normal typing"),
                "{}",
                issues[0].message
            );
            assert!(can_save(&issues), "{key:?} is only a warning");
        }
        // Modifiers, F-keys and F13–F24 are not typing keys.
        for key in [KeyCode::RightAlt, KeyCode::F24, KeyCode::F13, KeyCode::F5] {
            assert!(!is_plain_typing_key(key), "{key:?}");
        }
    }

    #[test]
    fn win_and_f12_triggers_warn() {
        // No keybinds here: a Win trigger also flags every Win+arrow keybind
        // through the reserved-shortcut table (covered separately).
        let win = Settings {
            trigger_key: BTreeSet::from([KeyCode::LeftWin]),
            keybinds: Vec::new(),
            ..default_settings()
        };
        let issues = validate_settings_with(&win, false);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].severity, Severity::Warning);
        assert!(
            issues[0].message.contains("Windows"),
            "{}",
            issues[0].message
        );
        assert!(can_save(&issues));
        // With the default keybinds the Win trigger additionally hits the
        // reserved Win+arrow shortcuts; still warnings only.
        let with_defaults = Settings {
            trigger_key: BTreeSet::from([KeyCode::LeftWin]),
            ..default_settings()
        };
        let all = validate_settings_with(&with_defaults, false);
        assert!(all.iter().all(|issue| issue.severity == Severity::Warning));
        assert!(can_save(&all));
        assert!(
            all.iter()
                .any(|issue| issue.field == FIELD_KEYBINDS && issue.message.contains("Win+Left")),
            "{all:?}"
        );

        let f12 = Settings {
            trigger_key: BTreeSet::from([KeyCode::F12]),
            ..default_settings()
        };
        let issues = validate_settings_with(&f12, false);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].severity, Severity::Warning);
        assert!(issues[0].message.contains("F12"), "{}", issues[0].message);
        assert!(can_save(&issues));
    }

    #[test]
    fn altgr_layout_hints_against_a_right_alt_trigger() {
        let settings = default_settings();
        let Some(issue) = altgr_trigger_issue(&settings, true) else {
            panic!("AltGr layout must hint against RAlt");
        };
        assert_eq!(issue.severity, Severity::Warning);
        assert_eq!(issue.field, FIELD_TRIGGER_KEY);
        assert!(issue.message.contains("AltGr"), "{}", issue.message);
        assert!(issue.note.is_some());
        assert!(can_save(std::slice::from_ref(&issue)));

        // No AltGr layout → no hint; F24 is safe on AltGr layouts.
        assert!(altgr_trigger_issue(&settings, false).is_none());
        let f24 = Settings {
            trigger_key: BTreeSet::from([KeyCode::F24]),
            ..default_settings()
        };
        assert!(altgr_trigger_issue(&f24, true).is_none());
        let issues = validate_settings_with(&f24, true);
        assert!(!has_errors(&issues));
        assert!(issues.is_empty(), "{issues:?}");
    }

    // ----- keybind conflicts (docs/03 §4.3) -------------------------------

    #[test]
    fn conflicting_keybinds_are_marked_red_with_the_conflict_note() {
        // Two keybinds on the same keys (Space) share a conflict key.
        let settings = Settings {
            trigger_key: key_set([KeyCode::RightAlt]),
            keybinds: vec![
                keybind(10, "maximize", &[KeyCode::Space]),
                keybind(11, "maximize-again", &[KeyCode::Space]),
            ],
            ..default_settings()
        };
        let issues = keybind_conflict_issues(&settings);
        assert_eq!(issues.len(), 2, "{issues:?}");
        for (issue, (own, other)) in issues.iter().zip([
            ("maximize", "maximize-again"),
            ("maximize-again", "maximize"),
        ]) {
            // The row is marked by its `Conflicts with another keybind` note;
            // like the source app the conflicting keybind is kept, so saving
            // is not blocked (docs/06 `isActive: false` + `note`).
            assert_eq!(issue.severity, Severity::Warning);
            assert!(!issue.is_error());
            assert_eq!(issue.field, FIELD_KEYBINDS);
            assert_eq!(issue.key.as_deref(), Some(own));
            assert_eq!(issue.note.as_deref(), Some(NOTE_KEYBIND_CONFLICT));
            assert!(issue.message.contains(own), "{}", issue.message);
            assert!(issue.message.contains(other), "{}", issue.message);
        }
        assert!(can_save(&issues), "a conflict must not block saving");
        // The full validation reports the same conflict.
        let all = validate_settings_with(&settings, false);
        assert_eq!(
            all.iter()
                .filter(|issue| issue.note.as_deref() == Some(NOTE_KEYBIND_CONFLICT))
                .count(),
            2
        );
        assert!(can_save(&all));
        // Row lookup for the editor: both rows are marked.
        let rows = issues_for_keybind(&all, &settings.keybinds[0]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].note.as_deref(), Some(NOTE_KEYBIND_CONFLICT));

        // Distinct keys do not conflict.
        let clean = Settings {
            trigger_key: key_set([KeyCode::RightAlt]),
            keybinds: vec![
                keybind(10, "maximize", &[KeyCode::Space]),
                keybind(11, "center", &[KeyCode::Return]),
            ],
            ..default_settings()
        };
        assert!(keybind_conflict_issues(&clean).is_empty());
    }

    #[test]
    fn keybinds_that_cannot_match_do_not_conflict() {
        // The trigger already holds Space: a Space keybind is not matchable
        // (`conflict_key` is `None`), so two of them are not a conflict.
        let settings = Settings {
            trigger_key: key_set([KeyCode::Space]),
            keybinds: vec![
                keybind(10, "one", &[KeyCode::Space]),
                keybind(11, "two", &[KeyCode::Space]),
            ],
            ..default_settings()
        };
        // Only the plain-key trigger warning remains, no conflict issue.
        let conflicts = keybind_conflict_issues(&settings);
        assert!(conflicts.is_empty(), "{conflicts:?}");
    }

    // ----- Windows reserved shortcuts (U-02, U-10) -------------------------

    #[test]
    fn reserved_table_matches_windows_shortcuts() {
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::L])),
            Some("Win+L")
        );
        // Right Win folds to the same base modifier.
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::RightWin, KeyCode::L])),
            Some("Win+L")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::E])),
            Some("Win+E")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::D])),
            Some("Win+D")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::I])),
            Some("Win+I")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::R])),
            Some("Win+R")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::S])),
            Some("Win+S")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::Tab])),
            Some("Win+Tab")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::V])),
            Some("Win+V")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::X])),
            Some("Win+X")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::A])),
            Some("Win+A")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::Left])),
            Some("Win+Left")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([
                KeyCode::LeftControl,
                KeyCode::LeftShift,
                KeyCode::Escape
            ])),
            Some("Ctrl+Shift+Esc")
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([
                KeyCode::LeftControl,
                KeyCode::LeftAlt,
                KeyCode::Delete
            ])),
            Some("Ctrl+Alt+Del")
        );

        // Not reserved.
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftWin, KeyCode::Q])),
            None
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::LeftAlt, KeyCode::Tab])),
            None
        );
        assert_eq!(
            reserved_shortcut_label(&key_set([KeyCode::RightAlt, KeyCode::Space])),
            None
        );
        assert_eq!(reserved_shortcut_label(&BTreeSet::new()), None);
    }

    #[test]
    fn lwin_l_keybind_is_a_warning_and_can_be_saved() {
        let settings = Settings {
            trigger_key: key_set([KeyCode::RightAlt]),
            keybinds: vec![keybind(20, "win-l", &[KeyCode::LeftWin, KeyCode::L])],
            ..default_settings()
        };
        let issues = validate_settings_with(&settings, false);
        assert_eq!(issues.len(), 1, "{issues:?}");
        let issue = &issues[0];
        assert_eq!(issue.severity, Severity::Warning);
        assert!(!issue.is_error());
        assert_eq!(issue.field, FIELD_KEYBINDS);
        assert_eq!(issue.key.as_deref(), Some("win-l"));
        assert!(issue.message.contains("Win+L"), "{}", issue.message);
        assert!(issue.note.is_some());
        // "出现警告但可保存" (docs/09 U-10).
        assert!(can_save(&issues));
        assert!(!has_errors(&issues));
    }

    #[test]
    fn a_bypassing_keybind_is_checked_on_its_own_keys() {
        let mut bind = keybind(21, "win-e", &[KeyCode::LeftWin, KeyCode::E]);
        bind.bypass_trigger_key = true;
        let settings = Settings {
            trigger_key: key_set([KeyCode::RightAlt]),
            keybinds: vec![bind],
            ..default_settings()
        };
        let issues = reserved_shortcut_issues(&settings);
        assert_eq!(issues.len(), 1);
        assert!(issues[0].message.contains("Win+E"), "{}", issues[0].message);
        // The default trigger plus Win+E is also reserved (`Win+E` is a subset).
        let mut normal = keybind(22, "win-e", &[KeyCode::LeftWin, KeyCode::E]);
        normal.bypass_trigger_key = false;
        let settings = Settings {
            keybinds: vec![normal],
            ..default_settings()
        };
        assert_eq!(reserved_shortcut_issues(&settings).len(), 1);
    }

    // ----- single-side modifier (U-02) -------------------------------------

    #[test]
    fn single_side_trigger_modifier_used_by_a_keybind_warns() {
        let settings = Settings {
            trigger_key: key_set([KeyCode::RightAlt]),
            side_dependent_trigger_key: true,
            keybinds: vec![keybind(30, "alt-a", &[KeyCode::LeftAlt, KeyCode::A])],
            ..default_settings()
        };
        let issues = single_side_modifier_issues(&settings);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].severity, Severity::Warning);
        assert_eq!(issues[0].field, FIELD_KEYBINDS);
        assert_eq!(issues[0].key.as_deref(), Some("alt-a"));
        assert!(
            issues[0].message.contains("RightAlt"),
            "{}",
            issues[0].message
        );
        assert!(can_save(&issues));

        // With `sideDependentTriggerKey` off the sides do not matter.
        let folded = Settings {
            side_dependent_trigger_key: false,
            ..settings.clone()
        };
        assert!(single_side_modifier_issues(&folded).is_empty());
        // A multi-key or non-modifier trigger has no single-side modifier.
        let combo = Settings {
            trigger_key: key_set([KeyCode::RightAlt, KeyCode::LeftShift]),
            ..settings.clone()
        };
        assert!(single_side_modifier_issues(&combo).is_empty());
        let f24 = Settings {
            trigger_key: key_set([KeyCode::F24]),
            ..settings
        };
        assert!(single_side_modifier_issues(&f24).is_empty());
    }

    #[test]
    fn a_keybind_without_config_id_is_labelled_by_its_id() {
        let bind = Keybind::from_keys(
            default_uuid(40),
            None,
            &[KeyCode::LeftWin, KeyCode::L],
            false,
            BindingTarget::Action { action: maximize() },
        );
        assert_eq!(keybind_label(&bind), default_uuid(40).to_string());
        let settings = Settings {
            trigger_key: key_set([KeyCode::RightAlt]),
            keybinds: vec![bind],
            ..default_settings()
        };
        let issues = reserved_shortcut_issues(&settings);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].key.as_deref(),
            Some(default_uuid(40).to_string().as_str())
        );
    }
}
