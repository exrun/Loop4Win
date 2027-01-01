//! Key capture for the keybind and trigger recorders (docs/05 §9.5, M5-7).
//!
//! egui reports logical keys only, so the pure part of the recorder maps
//! [`egui::Key`] values to [`KeyCode`] names and decides which modifier keys are
//! held from [`ModifierSides`] (polled from Win32 by
//! [`crate::settings::syskeys`]) with the egui modifier flags as a fallback.
//! Everything in this module except the [`Key`] mapping is pure and unit tested.

use eframe::egui::{Key, Modifiers};
use loop_core::keycode::KeyCode;
use std::collections::BTreeSet;

/// Most keys a keybind may hold (docs/05 §9.5 `Keycorder.keyLimit`).
pub const KEYBIND_KEY_LIMIT: usize = 6;
/// Most keys a trigger key may hold (`TriggerKeycorder.keyLimit`).
pub const TRIGGER_KEY_LIMIT: usize = 5;

/// Which physical side of every modifier is held right now.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ModifierSides {
    /// Left Shift held.
    pub left_shift: bool,
    /// Right Shift held.
    pub right_shift: bool,
    /// Left Ctrl held.
    pub left_control: bool,
    /// Right Ctrl held.
    pub right_control: bool,
    /// Left Alt held.
    pub left_alt: bool,
    /// Right Alt held.
    pub right_alt: bool,
    /// Left Win held.
    pub left_win: bool,
    /// Right Win held.
    pub right_win: bool,
}

impl ModifierSides {
    /// The modifier keys held right now, in Shift / Ctrl / Alt / Win order.
    pub fn keycodes(self) -> Vec<KeyCode> {
        let mut keys = Vec::new();
        if self.left_shift {
            keys.push(KeyCode::LeftShift);
        }
        if self.right_shift {
            keys.push(KeyCode::RightShift);
        }
        if self.left_control {
            keys.push(KeyCode::LeftControl);
        }
        if self.right_control {
            keys.push(KeyCode::RightControl);
        }
        if self.left_alt {
            keys.push(KeyCode::LeftAlt);
        }
        if self.right_alt {
            keys.push(KeyCode::RightAlt);
        }
        if self.left_win {
            keys.push(KeyCode::LeftWin);
        }
        if self.right_win {
            keys.push(KeyCode::RightWin);
        }
        keys
    }

    /// Whether any modifier is held.
    pub fn any(self) -> bool {
        self.left_shift
            || self.right_shift
            || self.left_control
            || self.right_control
            || self.left_alt
            || self.right_alt
            || self.left_win
            || self.right_win
    }

    /// The modifier keys that went down between `before` and `after`.
    pub fn newly_pressed(before: Self, after: Self) -> Vec<KeyCode> {
        Self {
            left_shift: after.left_shift && !before.left_shift,
            right_shift: after.right_shift && !before.right_shift,
            left_control: after.left_control && !before.left_control,
            right_control: after.right_control && !before.right_control,
            left_alt: after.left_alt && !before.left_alt,
            right_alt: after.right_alt && !before.right_alt,
            left_win: after.left_win && !before.left_win,
            right_win: after.right_win && !before.right_win,
        }
        .keycodes()
    }
}

/// The [`KeyCode`] of an egui key, for every key the recorders accept.
///
/// Shifted characters (`:` `|` `?` …) and keys without a Loop equivalent
/// (`Copy`/`Cut`/`Paste`, `F25`+) return `None`.
pub fn keycode_for_key(key: Key) -> Option<KeyCode> {
    let code = match key {
        Key::A => KeyCode::A,
        Key::B => KeyCode::B,
        Key::C => KeyCode::C,
        Key::D => KeyCode::D,
        Key::E => KeyCode::E,
        Key::F => KeyCode::F,
        Key::G => KeyCode::G,
        Key::H => KeyCode::H,
        Key::I => KeyCode::I,
        Key::J => KeyCode::J,
        Key::K => KeyCode::K,
        Key::L => KeyCode::L,
        Key::M => KeyCode::M,
        Key::N => KeyCode::N,
        Key::O => KeyCode::O,
        Key::P => KeyCode::P,
        Key::Q => KeyCode::Q,
        Key::R => KeyCode::R,
        Key::S => KeyCode::S,
        Key::T => KeyCode::T,
        Key::U => KeyCode::U,
        Key::V => KeyCode::V,
        Key::W => KeyCode::W,
        Key::X => KeyCode::X,
        Key::Y => KeyCode::Y,
        Key::Z => KeyCode::Z,
        Key::Num0 => KeyCode::Digit0,
        Key::Num1 => KeyCode::Digit1,
        Key::Num2 => KeyCode::Digit2,
        Key::Num3 => KeyCode::Digit3,
        Key::Num4 => KeyCode::Digit4,
        Key::Num5 => KeyCode::Digit5,
        Key::Num6 => KeyCode::Digit6,
        Key::Num7 => KeyCode::Digit7,
        Key::Num8 => KeyCode::Digit8,
        Key::Num9 => KeyCode::Digit9,
        Key::F1 => KeyCode::F1,
        Key::F2 => KeyCode::F2,
        Key::F3 => KeyCode::F3,
        Key::F4 => KeyCode::F4,
        Key::F5 => KeyCode::F5,
        Key::F6 => KeyCode::F6,
        Key::F7 => KeyCode::F7,
        Key::F8 => KeyCode::F8,
        Key::F9 => KeyCode::F9,
        Key::F10 => KeyCode::F10,
        Key::F11 => KeyCode::F11,
        Key::F12 => KeyCode::F12,
        Key::F13 => KeyCode::F13,
        Key::F14 => KeyCode::F14,
        Key::F15 => KeyCode::F15,
        Key::F16 => KeyCode::F16,
        Key::F17 => KeyCode::F17,
        Key::F18 => KeyCode::F18,
        Key::F19 => KeyCode::F19,
        Key::F20 => KeyCode::F20,
        Key::F21 => KeyCode::F21,
        Key::F22 => KeyCode::F22,
        Key::F23 => KeyCode::F23,
        Key::F24 => KeyCode::F24,
        Key::ArrowUp => KeyCode::Up,
        Key::ArrowDown => KeyCode::Down,
        Key::ArrowLeft => KeyCode::Left,
        Key::ArrowRight => KeyCode::Right,
        Key::Home => KeyCode::Home,
        Key::End => KeyCode::End,
        Key::PageUp => KeyCode::PageUp,
        Key::PageDown => KeyCode::PageDown,
        Key::Insert => KeyCode::Insert,
        Key::Delete => KeyCode::Delete,
        Key::Escape => KeyCode::Escape,
        Key::Tab => KeyCode::Tab,
        Key::Enter => KeyCode::Return,
        Key::Backspace => KeyCode::Backspace,
        Key::Space => KeyCode::Space,
        Key::Minus => KeyCode::Minus,
        Key::Equals => KeyCode::Equal,
        Key::OpenBracket => KeyCode::LeftBracket,
        Key::CloseBracket => KeyCode::RightBracket,
        Key::Backslash => KeyCode::Backslash,
        Key::Semicolon => KeyCode::Semicolon,
        Key::Quote => KeyCode::Quote,
        Key::Backtick => KeyCode::Grave,
        Key::Comma => KeyCode::Comma,
        Key::Period => KeyCode::Period,
        Key::Slash => KeyCode::Slash,
        _ => return None,
    };
    Some(code)
}

/// The modifier keys held, from [`ModifierSides`] when Win32 reported them and
/// from the egui flags otherwise.
///
/// The flag fallback assumes the left side for Shift / Ctrl and the right side
/// for Alt: `RAlt` is Loop's default trigger and AltGr reports as Ctrl+Alt.
/// Win has no egui flag, so it only comes from `sides`.
pub fn held_modifiers(modifiers: Modifiers, sides: ModifierSides) -> Vec<KeyCode> {
    let mut keys = sides.keycodes();
    let mut push = |key: KeyCode| {
        if !keys.contains(&key) {
            keys.push(key);
        }
    };
    if modifiers.shift && !sides.left_shift && !sides.right_shift {
        push(KeyCode::LeftShift);
    }
    if modifiers.ctrl && !sides.left_control && !sides.right_control {
        push(KeyCode::LeftControl);
    }
    if modifiers.alt && !sides.left_alt && !sides.right_alt {
        push(KeyCode::RightAlt);
    }
    keys
}

/// The keys a key press records: the held modifiers first, then the key itself.
///
/// Returns an empty list for a key Loop has no [`KeyCode`] for.
pub fn keycodes_for_press(key: Key, modifiers: Modifiers, sides: ModifierSides) -> Vec<KeyCode> {
    let Some(code) = keycode_for_key(key) else {
        return Vec::new();
    };
    let mut keys = held_modifiers(modifiers, sides);
    if !keys.contains(&code) {
        keys.push(code);
    }
    keys
}

/// The key set a keybind records for one press, or `None` when the press is not
/// a usable keybind: an unmapped key, modifiers only, or more than
/// [`KEYBIND_KEY_LIMIT`] keys.
pub fn keybind_from_press(
    key: Key,
    modifiers: Modifiers,
    sides: ModifierSides,
) -> Option<BTreeSet<KeyCode>> {
    let keys = keycodes_for_press(key, modifiers, sides);
    accepts_keybind(&keys).then(|| keys.into_iter().collect())
}

/// What a key press contributes to the trigger recorder.
///
/// A press that carries modifiers contributes nothing: modifier presses are
/// recorded from [`ModifierSides`] instead, so `RAlt` alone becomes the trigger
/// even though egui reports no modifier key events. A bare key press (F24)
/// becomes the trigger on its own.
pub fn trigger_key_from_press(
    key: Key,
    modifiers: Modifiers,
    sides: ModifierSides,
) -> Option<KeyCode> {
    if !held_modifiers(modifiers, sides).is_empty() {
        return None;
    }
    keycode_for_key(key)
}

/// Whether a recorded key set is a usable keybind: at most
/// [`KEYBIND_KEY_LIMIT`] keys and at least one non-modifier key.
pub fn accepts_keybind(keys: &[KeyCode]) -> bool {
    keys.len() <= KEYBIND_KEY_LIMIT && keys.iter().any(|key| !key.is_modifier())
}

/// The short name shown in the recorders and lists: `RAlt`, `LCtrl`, `Space`,
/// `F24`, `7` …
pub fn display_key(key: KeyCode) -> String {
    let name = match key {
        KeyCode::LeftShift => "LShift",
        KeyCode::RightShift => "RShift",
        KeyCode::LeftControl => "LCtrl",
        KeyCode::RightControl => "RCtrl",
        KeyCode::LeftAlt => "LAlt",
        KeyCode::RightAlt => "RAlt",
        KeyCode::LeftWin => "LWin",
        KeyCode::RightWin => "RWin",
        KeyCode::Digit0 => "0",
        KeyCode::Digit1 => "1",
        KeyCode::Digit2 => "2",
        KeyCode::Digit3 => "3",
        KeyCode::Digit4 => "4",
        KeyCode::Digit5 => "5",
        KeyCode::Digit6 => "6",
        KeyCode::Digit7 => "7",
        KeyCode::Digit8 => "8",
        KeyCode::Digit9 => "9",
        other => return other.name(),
    };
    name.to_string()
}

/// Modifiers first (in Loop's key order), then the other keys.
pub fn ordered_keys(keys: &BTreeSet<KeyCode>) -> Vec<KeyCode> {
    let mut ordered: Vec<KeyCode> = keys.iter().copied().collect();
    ordered.sort_by_key(|key| (!key.is_modifier(), *key));
    ordered
}

/// `RAlt + Space`-style text for a key set.
pub fn display_keys(keys: &BTreeSet<KeyCode>) -> String {
    if keys.is_empty() {
        return "None".to_string();
    }
    ordered_keys(keys)
        .into_iter()
        .map(display_key)
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Keys recorded while the trigger recorder listens.
///
/// Modifier presses are added as they go down and the recorded trigger is
/// committed once every key was released (docs/05 §9.5 `TriggerKeycorder`):
/// the user presses `RAlt`, releases it, and `RAlt` becomes the trigger.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TriggerRecorder {
    pending: Vec<KeyCode>,
}

impl TriggerRecorder {
    /// The keys pressed so far.
    pub fn pending(&self) -> Vec<KeyCode> {
        self.pending.clone()
    }

    /// Whether this many keys still fit in a trigger.
    pub fn within_limit(&self) -> bool {
        self.pending.len() <= TRIGGER_KEY_LIMIT
    }

    /// Adds newly pressed keys.
    pub fn note_pressed(&mut self, keys: &[KeyCode]) {
        for key in keys {
            if !self.pending.contains(key) {
                self.pending.push(*key);
            }
        }
    }

    /// Called every frame with the keys still held: returns the recorded trigger
    /// once nothing is held any more, or `None` while keys stay down (or nothing
    /// was pressed yet).
    pub fn note_released(&mut self, still_held: &[KeyCode]) -> Option<BTreeSet<KeyCode>> {
        if !still_held.is_empty() || self.pending.is_empty() {
            return None;
        }
        Some(self.pending.drain(..).collect())
    }

    /// Forgets the keys pressed so far (Escape).
    pub fn cancel(&mut self) {
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shift_only() -> ModifierSides {
        ModifierSides {
            left_shift: true,
            ..ModifierSides::default()
        }
    }

    #[test]
    fn egui_keys_map_to_loop_keycode_names() {
        assert_eq!(keycode_for_key(Key::A), Some(KeyCode::A));
        assert_eq!(keycode_for_key(Key::Num7), Some(KeyCode::Digit7));
        assert_eq!(keycode_for_key(Key::F24), Some(KeyCode::F24));
        assert_eq!(keycode_for_key(Key::Enter), Some(KeyCode::Return));
        assert_eq!(keycode_for_key(Key::ArrowUp), Some(KeyCode::Up));
        assert_eq!(keycode_for_key(Key::Backtick), Some(KeyCode::Grave));
        assert_eq!(keycode_for_key(Key::Equals), Some(KeyCode::Equal));
        assert_eq!(
            keycode_for_key(Key::OpenBracket),
            Some(KeyCode::LeftBracket)
        );
        assert_eq!(keycode_for_key(Key::Space), Some(KeyCode::Space));
        assert_eq!(keycode_for_key(Key::Colon), None);
        assert_eq!(keycode_for_key(Key::F25), None);
        assert_eq!(keycode_for_key(Key::Copy), None);
    }

    #[test]
    fn a_press_records_the_held_modifiers_then_the_key() {
        let modifiers = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(
            keycodes_for_press(Key::A, modifiers, shift_only()),
            vec![KeyCode::LeftShift, KeyCode::A]
        );

        // RAlt + Space with the sides known from Win32.
        let modifiers = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        let sides = ModifierSides {
            right_alt: true,
            ..ModifierSides::default()
        };
        assert_eq!(
            keycodes_for_press(Key::Space, modifiers, sides),
            vec![KeyCode::RightAlt, KeyCode::Space]
        );

        // Without Win32 side information Alt falls back to RAlt and Ctrl to LCtrl.
        let modifiers = Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(
            keycodes_for_press(Key::Space, modifiers, ModifierSides::default()),
            vec![KeyCode::LeftControl, KeyCode::RightAlt, KeyCode::Space]
        );

        // An unmapped key records nothing.
        assert!(keycodes_for_press(Key::Colon, modifiers, sides).is_empty());
    }

    #[test]
    fn keybind_key_sets_respect_the_limit_and_need_a_real_key() {
        assert!(accepts_keybind(&[KeyCode::RightAlt, KeyCode::A]));
        assert!(!accepts_keybind(&[KeyCode::RightAlt, KeyCode::LeftShift]));
        assert!(!accepts_keybind(&[]));
        assert!(!accepts_keybind(&[
            KeyCode::LeftShift,
            KeyCode::RightAlt,
            KeyCode::LeftControl,
            KeyCode::A,
            KeyCode::B,
            KeyCode::C,
            KeyCode::D,
        ]));
    }

    #[test]
    fn keybind_and_trigger_presses_map_to_key_sets() {
        // RAlt + A records {RightAlt, A}.
        let modifiers = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        let sides = ModifierSides {
            right_alt: true,
            ..ModifierSides::default()
        };
        assert_eq!(
            keybind_from_press(Key::A, modifiers, sides),
            Some(BTreeSet::from([KeyCode::RightAlt, KeyCode::A]))
        );

        // Modifiers alone never make a keybind.
        assert_eq!(keybind_from_press(Key::Colon, modifiers, sides), None);

        // The trigger takes the bare key (F24) but ignores presses with modifiers.
        assert_eq!(
            trigger_key_from_press(Key::F24, Modifiers::default(), ModifierSides::default()),
            Some(KeyCode::F24)
        );
        assert_eq!(trigger_key_from_press(Key::Space, modifiers, sides), None);
    }

    #[test]
    fn newly_pressed_only_reports_new_keys() {
        let before = ModifierSides {
            left_shift: true,
            ..ModifierSides::default()
        };
        let after = ModifierSides {
            left_shift: true,
            right_alt: true,
            ..ModifierSides::default()
        };
        assert_eq!(
            ModifierSides::newly_pressed(before, after),
            vec![KeyCode::RightAlt]
        );
        assert_eq!(ModifierSides::newly_pressed(after, after), Vec::new());
        assert_eq!(
            ModifierSides::newly_pressed(after, ModifierSides::default()),
            Vec::new()
        );
        assert!(after.any());
        assert!(!ModifierSides::default().any());
    }

    #[test]
    fn trigger_recorder_commits_once_the_keys_are_released() {
        let mut recorder = TriggerRecorder::default();
        assert_eq!(recorder.note_released(&[]), None);

        recorder.note_pressed(&ModifierSides::newly_pressed(
            ModifierSides::default(),
            ModifierSides {
                right_alt: true,
                ..ModifierSides::default()
            },
        ));
        assert_eq!(recorder.pending(), vec![KeyCode::RightAlt]);
        assert!(recorder.within_limit());

        // Still held: nothing is committed yet.
        assert_eq!(recorder.note_released(&[KeyCode::RightAlt]), None);
        let recorded = recorder.note_released(&[]).unwrap();
        assert_eq!(recorded, BTreeSet::from([KeyCode::RightAlt]));
        assert!(recorder.pending().is_empty());

        // Escape forgets the pending keys.
        recorder.note_pressed(&[KeyCode::LeftShift]);
        recorder.cancel();
        assert_eq!(recorder.note_released(&[]), None);
    }

    #[test]
    fn trigger_recorder_reports_the_key_limit() {
        let mut recorder = TriggerRecorder::default();
        recorder.note_pressed(&[
            KeyCode::LeftShift,
            KeyCode::LeftControl,
            KeyCode::LeftAlt,
            KeyCode::LeftWin,
        ]);
        assert!(recorder.within_limit());
        recorder.note_pressed(&[KeyCode::RightShift, KeyCode::RightAlt]);
        assert!(!recorder.within_limit());
    }

    #[test]
    fn key_names_are_short_and_ordered() {
        assert_eq!(display_key(KeyCode::RightAlt), "RAlt");
        assert_eq!(display_key(KeyCode::LeftWin), "LWin");
        assert_eq!(display_key(KeyCode::Space), "Space");
        assert_eq!(display_key(KeyCode::Digit3), "3");
        assert_eq!(display_key(KeyCode::F24), "F24");

        let keys = BTreeSet::from([KeyCode::A, KeyCode::RightAlt, KeyCode::Space]);
        assert_eq!(
            ordered_keys(&keys),
            vec![KeyCode::RightAlt, KeyCode::A, KeyCode::Space]
        );
        assert_eq!(display_keys(&keys), "RAlt + A + Space");
        assert_eq!(display_keys(&BTreeSet::new()), "None");
    }
}
