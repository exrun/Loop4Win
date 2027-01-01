//! Transient state of the settings window: the open picker, editor, recorders
//! and the status line. Only the tab selection is remembered across runs (see
//! [`crate::settings::state`]).

use crate::settings::editors::{ActionSlot, EditorKind};
use crate::settings::recorder::{ModifierSides, TriggerRecorder};
use crate::settings::tabs::Tab;
use loop_core::config::Settings;

/// What the key recorder is listening for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecorderTarget {
    /// The trigger key.
    Trigger,
    /// The keys of `settings.keybinds[index]`.
    Keybind(usize),
}

/// An open action picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerState {
    /// The slot the picked action is written to.
    pub slot: ActionSlot,
    /// The search box text.
    pub search: String,
    /// Whether the slot is a cycle step (`Custom` only, no `Cycle`).
    pub in_cycle: bool,
}

/// An open custom / cycle / stash editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorState {
    /// The action being edited.
    pub slot: ActionSlot,
    /// Which editor is open.
    pub kind: EditorKind,
}

/// The status line under the tab bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// Whether the message reports a failure.
    pub error: bool,
    /// The message text.
    pub text: String,
}

impl Status {
    /// An informational message ("Saved").
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            error: false,
            text: text.into(),
        }
    }

    /// A failure message ("Not saved: ...").
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            error: true,
            text: text.into(),
        }
    }
}

/// Everything the window keeps while it is open.
#[derive(Clone, Debug)]
pub struct Session {
    /// The selected tab.
    pub tab: Tab,
    /// The last save result shown in the status line.
    pub status: Option<Status>,
    /// The recorder currently listening.
    pub recorder: Option<RecorderTarget>,
    /// Modifiers recorded so far by the trigger recorder.
    pub trigger_recorder: TriggerRecorder,
    /// Modifiers held in the previous frame (edge detection).
    pub last_modifiers: ModifierSides,
    /// The open action picker.
    pub picker: Option<PickerState>,
    /// The open editor.
    pub editor: Option<EditorState>,
    /// Whether the "Reset to defaults" confirmation is open.
    pub confirm_reset: bool,
    /// The text in the Excluded Apps "add a path" box.
    pub excluded_input: String,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            tab: Tab::RadialMenu,
            status: None,
            recorder: None,
            trigger_recorder: TriggerRecorder::default(),
            last_modifiers: ModifierSides::default(),
            picker: None,
            editor: None,
            confirm_reset: false,
            excluded_input: String::new(),
        }
    }
}

impl Session {
    /// A session that opens on `tab`.
    pub fn new(tab: Tab) -> Self {
        Self {
            tab,
            ..Self::default()
        }
    }

    /// Shows an informational status line.
    pub fn note(&mut self, text: impl Into<String>) {
        self.status = Some(Status::ok(text));
    }

    /// Shows an error status line.
    pub fn fail(&mut self, text: impl Into<String>) {
        self.status = Some(Status::error(text));
    }

    /// Starts listening for the trigger key.
    pub fn record_trigger(&mut self) {
        self.recorder = Some(RecorderTarget::Trigger);
        self.trigger_recorder = TriggerRecorder::default();
        self.last_modifiers = ModifierSides::default();
    }

    /// Starts listening for the keys of `settings.keybinds[index]`.
    pub fn record_keybind(&mut self, index: usize) {
        self.recorder = Some(RecorderTarget::Keybind(index));
        self.last_modifiers = ModifierSides::default();
    }

    /// Stops recording.
    pub fn stop_recording(&mut self) {
        self.recorder = None;
        self.trigger_recorder = TriggerRecorder::default();
    }

    /// Whether the recorder is listening for the trigger key.
    pub fn recording_trigger(&self) -> bool {
        self.recorder == Some(RecorderTarget::Trigger)
    }

    /// Whether the recorder is listening for the keybind at `index`.
    pub fn recording_keybind(&self, index: usize) -> bool {
        self.recorder == Some(RecorderTarget::Keybind(index))
    }

    /// Opens the action picker for `slot`.
    pub fn open_picker(&mut self, slot: ActionSlot, in_cycle: bool) {
        self.picker = Some(PickerState {
            slot,
            search: String::new(),
            in_cycle,
        });
    }

    /// Opens the editor for `slot`.
    pub fn open_editor(&mut self, slot: ActionSlot, kind: EditorKind) {
        self.editor = Some(EditorState { slot, kind });
    }

    /// Opens the editor for `slot`, filling the defaults the action needs.
    pub fn open_editor_for(&mut self, settings: &mut Settings, slot: ActionSlot, kind: EditorKind) {
        crate::settings::editors::prepare_editor(settings, slot.clone());
        self.open_editor(slot, kind);
    }

    /// Closes the picker and the editor, for when a list changed shape and the
    /// slots no longer point at the same bindings.
    pub fn forget_editors(&mut self) {
        self.picker = None;
        self.editor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorders_and_editors_open_and_close() {
        let mut session = Session::new(Tab::Keybinds);
        assert!(!session.recording_trigger());
        session.record_trigger();
        assert!(session.recording_trigger());
        session.record_keybind(2);
        assert!(session.recording_keybind(2));
        assert!(!session.recording_keybind(3));
        session.stop_recording();
        assert!(!session.recording_keybind(2));

        session.open_picker(ActionSlot::Keybind(1), false);
        assert_eq!(
            session.picker.as_ref().unwrap().slot,
            ActionSlot::Keybind(1)
        );
        session.open_editor(ActionSlot::RadialSlot(4), EditorKind::Custom);
        assert_eq!(
            session.editor,
            Some(EditorState {
                slot: ActionSlot::RadialSlot(4),
                kind: EditorKind::Custom,
            })
        );
        session.forget_editors();
        assert!(session.picker.is_none());
        assert!(session.editor.is_none());
    }

    #[test]
    fn status_lines_report_success_and_failure() {
        let mut session = Session::default();
        session.note("Saved");
        let status = session.status.clone().unwrap();
        assert!(!status.error);
        assert_eq!(status.text, "Saved");
        session.fail("Not saved");
        assert!(session.status.unwrap().error);
    }
}
