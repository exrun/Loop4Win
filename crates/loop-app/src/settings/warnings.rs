//! The warning model the settings window renders (docs/09 U-01/U-02/U-10).
//!
//! The rules themselves live in [`crate::settings::validation`] (M5-10, lane
//! L2): [`collect`] calls `validation::validate_settings` and maps every
//! [`ValidationIssue`] into a [`Warning`] the tabs can show, attaching keybind
//! issues to their row by `configID` / id. Gesture conflicts are not part of
//! the settings validation, so they are added here.

use crate::i18n::t;
use crate::settings::validation::{self, ValidationIssue};
use loop_core::bindings::GestureBinding;
use loop_core::config::Settings;

/// How serious a warning is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Valid but suspicious; the change is saved anyway.
    Warning,
    /// The change must not be saved until it is fixed.
    Error,
}

/// One problem shown in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    /// How serious the problem is.
    pub severity: Severity,
    /// The text shown in the window.
    pub message: String,
    /// Index into `Settings::keybinds` when this is about one keybind.
    pub keybind: Option<usize>,
    /// Index into `Settings::gestures` when this is about one gesture.
    pub gesture: Option<usize>,
}

impl Warning {
    /// A warning that is not tied to one row.
    fn general(severity: Severity, message: impl Into<String>) -> Self {
        Self {
            severity,
            message: message.into(),
            keybind: None,
            gesture: None,
        }
    }

    /// A warning shown on one gesture row.
    fn for_gesture(severity: Severity, message: impl Into<String>, index: usize) -> Self {
        Self {
            gesture: Some(index),
            ..Self::general(severity, message)
        }
    }

    /// Whether this warning blocks saving.
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

/// Every warning for a settings document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WarningSet {
    items: Vec<Warning>,
}

impl WarningSet {
    /// All warnings, in the order they were found.
    pub fn items(&self) -> &[Warning] {
        &self.items
    }

    /// Whether there is nothing to report.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Whether an error blocks saving the settings (`docs/09` U-10).
    pub fn blocks_save(&self) -> bool {
        self.items.iter().any(Warning::is_error)
    }

    /// The first error, when saving is blocked.
    pub fn first_error(&self) -> Option<&Warning> {
        self.items.iter().find(|warning| warning.is_error())
    }

    /// The first warning that is not tied to one row (trigger key problems).
    pub fn general(&self) -> Option<&Warning> {
        self.items
            .iter()
            .find(|warning| warning.keybind.is_none() && warning.gesture.is_none())
    }

    /// The warning about the keybind at `index`.
    pub fn for_keybind(&self, index: usize) -> Option<&Warning> {
        self.items
            .iter()
            .find(|warning| warning.keybind == Some(index))
    }

    /// The warning about the gesture at `index`.
    pub fn for_gesture(&self, index: usize) -> Option<&Warning> {
        self.items
            .iter()
            .find(|warning| warning.gesture == Some(index))
    }

    /// Every message, one per line, for the status bar and the About tab.
    pub fn summary(&self) -> String {
        self.items
            .iter()
            .map(|warning| warning.message.clone())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Collects the warnings for `settings`, including the layout-dependent rules
/// (`validation::validate_settings`).
pub fn collect(settings: &Settings) -> WarningSet {
    let issues = validation::validate_settings(settings);
    collect_from_issues(settings, &issues)
}

/// Maps validation issues into the warnings the tabs render and adds the
/// gesture conflicts the settings validation does not cover.
pub fn collect_from_issues(settings: &Settings, issues: &[ValidationIssue]) -> WarningSet {
    let labels: Vec<String> = settings
        .keybinds
        .iter()
        .map(validation::keybind_label)
        .collect();
    let mut items = Vec::new();
    for issue in issues {
        let severity = match issue.severity {
            validation::Severity::Error => Severity::Error,
            validation::Severity::Warning => Severity::Warning,
        };
        let message = match issue.note.as_deref() {
            Some(note) if !note.is_empty() && note != issue.message => {
                format!("{} \u{2014} {note}", issue.message)
            }
            _ => issue.message.clone(),
        };
        let keybind = issue
            .key
            .as_deref()
            .and_then(|key| labels.iter().position(|label| label == key));
        items.push(Warning {
            severity,
            message,
            keybind,
            gesture: None,
        });
    }

    let conflicting = GestureBinding::conflicting_ids(&settings.gestures);
    for (index, gesture) in settings.gestures.iter().enumerate() {
        if conflicting.contains(&gesture.id) {
            items.push(Warning::for_gesture(
                Severity::Warning,
                t("Another gesture is set up the same way."),
                index,
            ));
        }
    }

    WarningSet { items }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::editors::add_gesture;
    use loop_core::keycode::KeyCode;
    use std::collections::BTreeSet;

    /// `collect` with the AltGr layout decision fixed, so the tests do not
    /// depend on the keyboard layout of the machine running them.
    fn warnings_for(settings: &Settings) -> WarningSet {
        let issues = validation::validate_settings_with(settings, false);
        collect_from_issues(settings, &issues)
    }

    #[test]
    fn the_default_settings_have_nothing_to_report() {
        let warnings = warnings_for(&Settings::default());
        assert!(warnings.is_empty(), "{:?}", warnings.items());
        assert!(!warnings.blocks_save());
        assert_eq!(warnings.summary(), "");
    }

    #[test]
    fn an_empty_trigger_blocks_saving() {
        let settings = Settings {
            trigger_key: BTreeSet::new(),
            ..Settings::default()
        };
        let warnings = warnings_for(&settings);
        assert!(warnings.blocks_save());
        let error = warnings.first_error().unwrap();
        assert!(error.is_error());
        assert!(error.message.contains("trigger key"), "{}", error.message);
        assert_eq!(warnings.general(), Some(error));
        assert!(warnings.summary().contains("trigger key"));
    }

    #[test]
    fn a_plain_letter_trigger_warns_but_still_saves() {
        let settings = Settings {
            trigger_key: BTreeSet::from([KeyCode::A]),
            ..Settings::default()
        };
        let warnings = warnings_for(&settings);
        assert!(!warnings.blocks_save());
        assert_eq!(warnings.items().len(), 1);
        let warning = warnings.general().unwrap();
        assert!(
            warning.message.contains("regular typing key"),
            "{}",
            warning.message
        );
        assert!(warning.keybind.is_none());
    }

    #[test]
    fn f24_is_a_safe_trigger() {
        let settings = Settings {
            trigger_key: BTreeSet::from([KeyCode::F24]),
            ..Settings::default()
        };
        assert!(warnings_for(&settings).is_empty());
    }

    #[test]
    fn keybinds_sharing_keys_are_both_flagged() {
        let mut settings = Settings::default();
        // "maximize" and "center" default to Space and Return; give both Space.
        settings.keybinds[1].keys = BTreeSet::from([KeyCode::Space]);
        let warnings = warnings_for(&settings);
        assert!(!warnings.blocks_save());
        let first = warnings.for_keybind(0).unwrap();
        let second = warnings.for_keybind(1).unwrap();
        for warning in [first, second] {
            assert!(
                warning.message.contains(validation::NOTE_KEYBIND_CONFLICT),
                "{}",
                warning.message
            );
            assert!(warning.message.contains("Space") || warning.message.contains("conflict"));
        }
        assert!(warnings.for_keybind(2).is_none());
    }

    #[test]
    fn gestures_sharing_kind_and_fingers_are_flagged() {
        let mut settings = Settings::default();
        assert_eq!(add_gesture(&mut settings), Some(0));
        let warnings = warnings_for(&settings);
        assert!(warnings.for_gesture(0).is_some());
        assert!(warnings.for_gesture(1).is_some());
        assert!(!warnings.blocks_save());
    }
}
