//! Key codes (layout-independent logical names), Windows virtual keys and
//! US-layout scan codes (set 1), per docs/03 §5 and docs/09 U-03.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

macro_rules! define_keycodes {
    ($($variant:ident),+ $(,)?) => {
        /// A physical/logical key. `Unknown(vk)` keeps forward compatibility.
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum KeyCode {
            $($variant),+,
            Unknown(u16),
        }

        impl KeyCode {
            /// All named (non-`Unknown`) key codes.
            pub const ALL_KNOWN: &'static [KeyCode] = &[$(KeyCode::$variant),+];

            /// Canonical string name (`"A"`, `"LeftAlt"`, `"F13"`, `"VK_E5"`, ...).
            pub fn name(self) -> String {
                match self {
                    $(Self::$variant => stringify!($variant).to_string()),+,
                    Self::Unknown(vk) => format!("VK_{vk:02X}"),
                }
            }
        }
    };
}

define_keycodes!(
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    Escape,
    Tab,
    Return,
    Backspace,
    Space,
    LeftShift,
    RightShift,
    LeftControl,
    RightControl,
    LeftAlt,
    RightAlt,
    LeftWin,
    RightWin,
    CapsLock,
    Minus,
    Equal,
    LeftBracket,
    RightBracket,
    Backslash,
    Semicolon,
    Quote,
    Grave,
    Comma,
    Period,
    Slash,
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadMultiply,
    NumpadAdd,
    NumpadSubtract,
    NumpadDecimal,
    NumpadDivide,
    NumpadEnter,
    NumpadClear,
);

impl KeyCode {
    /// Whether this key is a modifier (left or right side).
    pub fn is_modifier(self) -> bool {
        matches!(
            self,
            Self::LeftShift
                | Self::RightShift
                | Self::LeftControl
                | Self::RightControl
                | Self::LeftAlt
                | Self::RightAlt
                | Self::LeftWin
                | Self::RightWin
        )
    }

    /// Whether this is a right-side modifier.
    pub fn is_right_side(self) -> bool {
        matches!(
            self,
            Self::RightShift
                | Self::RightControl
                | Self::RightAlt
                | Self::RightWin
                | Self::NumpadEnter
                | Self::NumpadDivide
        )
    }

    /// Folds right-side modifiers to their left-side equivalents.
    pub fn base_modifier(self) -> Self {
        match self {
            Self::RightShift => Self::LeftShift,
            Self::RightControl => Self::LeftControl,
            Self::RightAlt => Self::LeftAlt,
            Self::RightWin => Self::LeftWin,
            other => other,
        }
    }

    /// Windows virtual-key code (US/default layout).
    pub fn to_vk(self) -> u16 {
        match self {
            Self::A => 0x41,
            Self::B => 0x42,
            Self::C => 0x43,
            Self::D => 0x44,
            Self::E => 0x45,
            Self::F => 0x46,
            Self::G => 0x47,
            Self::H => 0x48,
            Self::I => 0x49,
            Self::J => 0x4A,
            Self::K => 0x4B,
            Self::L => 0x4C,
            Self::M => 0x4D,
            Self::N => 0x4E,
            Self::O => 0x4F,
            Self::P => 0x50,
            Self::Q => 0x51,
            Self::R => 0x52,
            Self::S => 0x53,
            Self::T => 0x54,
            Self::U => 0x55,
            Self::V => 0x56,
            Self::W => 0x57,
            Self::X => 0x58,
            Self::Y => 0x59,
            Self::Z => 0x5A,
            Self::Digit0 => 0x30,
            Self::Digit1 => 0x31,
            Self::Digit2 => 0x32,
            Self::Digit3 => 0x33,
            Self::Digit4 => 0x34,
            Self::Digit5 => 0x35,
            Self::Digit6 => 0x36,
            Self::Digit7 => 0x37,
            Self::Digit8 => 0x38,
            Self::Digit9 => 0x39,
            Self::F1 => 0x70,
            Self::F2 => 0x71,
            Self::F3 => 0x72,
            Self::F4 => 0x73,
            Self::F5 => 0x74,
            Self::F6 => 0x75,
            Self::F7 => 0x76,
            Self::F8 => 0x77,
            Self::F9 => 0x78,
            Self::F10 => 0x79,
            Self::F11 => 0x7A,
            Self::F12 => 0x7B,
            Self::F13 => 0x7C,
            Self::F14 => 0x7D,
            Self::F15 => 0x7E,
            Self::F16 => 0x7F,
            Self::F17 => 0x80,
            Self::F18 => 0x81,
            Self::F19 => 0x82,
            Self::F20 => 0x83,
            Self::F21 => 0x84,
            Self::F22 => 0x85,
            Self::F23 => 0x86,
            Self::F24 => 0x87,
            Self::Up => 0x26,
            Self::Down => 0x28,
            Self::Left => 0x25,
            Self::Right => 0x27,
            Self::Home => 0x24,
            Self::End => 0x23,
            Self::PageUp => 0x21,
            Self::PageDown => 0x22,
            Self::Insert => 0x2D,
            Self::Delete => 0x2E,
            Self::Escape => 0x1B,
            Self::Tab => 0x09,
            Self::Return | Self::NumpadEnter => 0x0D,
            Self::Backspace => 0x08,
            Self::Space => 0x20,
            Self::LeftShift => 0xA0,
            Self::RightShift => 0xA1,
            Self::LeftControl => 0xA2,
            Self::RightControl => 0xA3,
            Self::LeftAlt => 0xA4,
            Self::RightAlt => 0xA5,
            Self::LeftWin => 0x5B,
            Self::RightWin => 0x5C,
            Self::CapsLock => 0x14,
            Self::Minus => 0xBD,
            Self::Equal => 0xBB,
            Self::LeftBracket => 0xDB,
            Self::RightBracket => 0xDD,
            Self::Backslash => 0xDC,
            Self::Semicolon => 0xBA,
            Self::Quote => 0xDE,
            Self::Grave => 0xC0,
            Self::Comma => 0xBC,
            Self::Period => 0xBE,
            Self::Slash => 0xBF,
            Self::Numpad0 => 0x60,
            Self::Numpad1 => 0x61,
            Self::Numpad2 => 0x62,
            Self::Numpad3 => 0x63,
            Self::Numpad4 => 0x64,
            Self::Numpad5 => 0x65,
            Self::Numpad6 => 0x66,
            Self::Numpad7 => 0x67,
            Self::Numpad8 => 0x68,
            Self::Numpad9 => 0x69,
            Self::NumpadMultiply => 0x6A,
            Self::NumpadAdd => 0x6B,
            Self::NumpadSubtract => 0x6D,
            Self::NumpadDecimal => 0x6E,
            Self::NumpadDivide => 0x6F,
            Self::NumpadClear => 0x0C,
            Self::Unknown(vk) => vk,
        }
    }

    /// Maps a Windows virtual-key code back to a `KeyCode` (falling back to
    /// `Unknown(vk)`; returns `None` for `vk == 0`).
    pub fn from_vk(vk: u16) -> Option<Self> {
        match vk {
            0x10 => return Some(Self::LeftShift),
            0x11 => return Some(Self::LeftControl),
            0x12 => return Some(Self::LeftAlt),
            _ => {}
        }
        if let Some(found) = Self::ALL_KNOWN.iter().copied().find(|k| k.to_vk() == vk) {
            return Some(found);
        }
        if vk == 0 {
            None
        } else {
            Some(Self::Unknown(vk))
        }
    }

    /// US-layout scan code (set 1) and whether the extended (`E0`) prefix applies.
    pub fn scan_code(self) -> (u16, bool) {
        match self {
            Self::A => (0x1E, false),
            Self::B => (0x30, false),
            Self::C => (0x2E, false),
            Self::D => (0x20, false),
            Self::E => (0x12, false),
            Self::F => (0x21, false),
            Self::G => (0x22, false),
            Self::H => (0x23, false),
            Self::I => (0x17, false),
            Self::J => (0x24, false),
            Self::K => (0x25, false),
            Self::L => (0x26, false),
            Self::M => (0x32, false),
            Self::N => (0x31, false),
            Self::O => (0x18, false),
            Self::P => (0x19, false),
            Self::Q => (0x10, false),
            Self::R => (0x13, false),
            Self::S => (0x1F, false),
            Self::T => (0x14, false),
            Self::U => (0x16, false),
            Self::V => (0x2F, false),
            Self::W => (0x11, false),
            Self::X => (0x2D, false),
            Self::Y => (0x15, false),
            Self::Z => (0x2C, false),
            Self::Digit0 => (0x0B, false),
            Self::Digit1 => (0x02, false),
            Self::Digit2 => (0x03, false),
            Self::Digit3 => (0x04, false),
            Self::Digit4 => (0x05, false),
            Self::Digit5 => (0x06, false),
            Self::Digit6 => (0x07, false),
            Self::Digit7 => (0x08, false),
            Self::Digit8 => (0x09, false),
            Self::Digit9 => (0x0A, false),
            Self::F1 => (0x3B, false),
            Self::F2 => (0x3C, false),
            Self::F3 => (0x3D, false),
            Self::F4 => (0x3E, false),
            Self::F5 => (0x3F, false),
            Self::F6 => (0x40, false),
            Self::F7 => (0x41, false),
            Self::F8 => (0x42, false),
            Self::F9 => (0x43, false),
            Self::F10 => (0x44, false),
            Self::F11 => (0x57, false),
            Self::F12 => (0x58, false),
            Self::F13 => (0x64, false),
            Self::F14 => (0x65, false),
            Self::F15 => (0x66, false),
            Self::F16 => (0x67, false),
            Self::F17 => (0x68, false),
            Self::F18 => (0x69, false),
            Self::F19 => (0x6A, false),
            Self::F20 => (0x6B, false),
            Self::F21 => (0x6C, false),
            Self::F22 => (0x6D, false),
            Self::F23 => (0x6E, false),
            Self::F24 => (0x6F, false),
            Self::Up => (0x48, true),
            Self::Down => (0x50, true),
            Self::Left => (0x4B, true),
            Self::Right => (0x4D, true),
            Self::Home => (0x47, true),
            Self::End => (0x4F, true),
            Self::PageUp => (0x49, true),
            Self::PageDown => (0x51, true),
            Self::Insert => (0x52, true),
            Self::Delete => (0x53, true),
            Self::Escape => (0x01, false),
            Self::Tab => (0x0F, false),
            Self::Return => (0x1C, false),
            Self::NumpadEnter => (0x1C, true),
            Self::Backspace => (0x0E, false),
            Self::Space => (0x39, false),
            Self::LeftShift => (0x2A, false),
            Self::RightShift => (0x36, false),
            Self::LeftControl => (0x1D, false),
            Self::RightControl => (0x1D, true),
            Self::LeftAlt => (0x38, false),
            Self::RightAlt => (0x38, true),
            Self::LeftWin => (0x5B, true),
            Self::RightWin => (0x5C, true),
            Self::CapsLock => (0x3A, false),
            Self::Minus => (0x0C, false),
            Self::Equal => (0x0D, false),
            Self::LeftBracket => (0x1A, false),
            Self::RightBracket => (0x1B, false),
            Self::Backslash => (0x2B, false),
            Self::Semicolon => (0x27, false),
            Self::Quote => (0x28, false),
            Self::Grave => (0x29, false),
            Self::Comma => (0x33, false),
            Self::Period => (0x34, false),
            Self::Slash => (0x35, false),
            Self::Numpad0 => (0x52, false),
            Self::Numpad1 => (0x4F, false),
            Self::Numpad2 => (0x50, false),
            Self::Numpad3 => (0x51, false),
            Self::Numpad4 => (0x4B, false),
            Self::Numpad5 => (0x4C, false),
            Self::Numpad6 => (0x4D, false),
            Self::Numpad7 => (0x47, false),
            Self::Numpad8 => (0x48, false),
            Self::Numpad9 => (0x49, false),
            Self::NumpadMultiply => (0x37, false),
            Self::NumpadAdd => (0x4E, false),
            Self::NumpadSubtract => (0x4A, false),
            Self::NumpadDecimal => (0x53, false),
            Self::NumpadDivide => (0x35, true),
            Self::NumpadClear => (0x45, false),
            Self::Unknown(_) => (0, false),
        }
    }

    /// Reverse lookup by scan code + extended flag.
    pub fn scan_key(scan: u16, extended: bool) -> Option<Self> {
        if scan == 0 {
            return None;
        }
        Self::ALL_KNOWN
            .iter()
            .copied()
            .find(|k| k.scan_code() == (scan, extended))
    }

    /// Resolves a low-level hook event to a key: scan code first, VK fallback
    /// (used when scan == 0 or the scan code is unknown).
    pub fn key_from_event(scan: u16, extended: bool, vk: u16) -> Option<Self> {
        if scan != 0 {
            if let Some(key) = Self::scan_key(scan, extended) {
                return Some(key);
            }
        }
        if vk != 0 { Self::from_vk(vk) } else { None }
    }

    /// Parses a key name (`"A"`, `"LeftAlt"`, `"F13"`, `"VK_E5"`).
    pub fn from_name(name: &str) -> Option<Self> {
        if let Some(found) = Self::ALL_KNOWN.iter().copied().find(|k| k.name() == name) {
            return Some(found);
        }
        if let Some(hex) = name.strip_prefix("VK_") {
            if let Ok(vk) = u16::from_str_radix(hex, 16) {
                return Some(Self::Unknown(vk));
            }
        }
        None
    }
}

/// Folds all right-side modifiers to their left-side equivalents.
pub fn fold_sides(keys: &BTreeSet<KeyCode>) -> BTreeSet<KeyCode> {
    keys.iter().map(|k| k.base_modifier()).collect()
}

/// Default trigger keys: Right Alt (`RAlt`, docs/09 U-01).
pub fn default_trigger_keys() -> Vec<KeyCode> {
    vec![KeyCode::RightAlt]
}

/// Default keybind `(configID, keys)` table (10 entries, source order).
pub fn default_keybind_keys() -> Vec<(&'static str, Vec<KeyCode>)> {
    use KeyCode as K;
    vec![
        ("maximize", vec![K::Space]),
        ("center", vec![K::Return]),
        ("top-cycle", vec![K::Up]),
        ("bottom-cycle", vec![K::Down]),
        ("right-cycle", vec![K::Right]),
        ("left-cycle", vec![K::Left]),
        ("top-left-quarter", vec![K::Up, K::Left]),
        ("top-right-quarter", vec![K::Up, K::Right]),
        ("bottom-right-quarter", vec![K::Down, K::Right]),
        ("bottom-left-quarter", vec![K::Down, K::Left]),
    ]
}

impl fmt::Display for KeyCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

impl FromStr for KeyCode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_name(s).ok_or_else(|| format!("unknown key name: {s}"))
    }
}

impl Serialize for KeyCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name())
    }
}

impl<'de> Deserialize<'de> for KeyCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::from_name(&name)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown key name: {name}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_round_trip_all_known() {
        for &key in KeyCode::ALL_KNOWN {
            let name = key.name();
            assert_eq!(KeyCode::from_name(&name), Some(key), "{name}");
            let json = serde_json::to_string(&key).unwrap();
            assert_eq!(json, format!("\"{name}\""));
            let back: KeyCode = serde_json::from_str(&json).unwrap();
            assert_eq!(back, key);
        }
    }

    #[test]
    fn unknown_key_round_trip() {
        let k = KeyCode::Unknown(0xE5);
        assert_eq!(k.name(), "VK_E5");
        assert_eq!(KeyCode::from_name("VK_E5"), Some(k));
        let back: KeyCode = serde_json::from_str("\"VK_E5\"").unwrap();
        assert_eq!(back, k);
        assert!(serde_json::from_str::<KeyCode>("\"NotAKey\"").is_err());
    }

    #[test]
    fn modifiers_and_fold() {
        assert!(KeyCode::LeftAlt.is_modifier());
        assert!(KeyCode::RightWin.is_modifier());
        assert!(!KeyCode::Space.is_modifier());
        assert!(KeyCode::RightAlt.is_right_side());
        assert_eq!(KeyCode::RightAlt.base_modifier(), KeyCode::LeftAlt);
        assert_eq!(KeyCode::RightShift.base_modifier(), KeyCode::LeftShift);
        assert_eq!(KeyCode::RightControl.base_modifier(), KeyCode::LeftControl);
        assert_eq!(KeyCode::RightWin.base_modifier(), KeyCode::LeftWin);
        assert_eq!(KeyCode::A.base_modifier(), KeyCode::A);

        let keys: BTreeSet<KeyCode> = [KeyCode::RightAlt, KeyCode::A].into_iter().collect();
        let folded = fold_sides(&keys);
        assert!(folded.contains(&KeyCode::LeftAlt));
        assert!(!folded.contains(&KeyCode::RightAlt));
        assert!(folded.contains(&KeyCode::A));
    }

    #[test]
    fn vk_round_trip() {
        for &key in KeyCode::ALL_KNOWN {
            let vk = key.to_vk();
            assert_ne!(vk, 0, "{key:?}");
            if key != KeyCode::NumpadEnter {
                assert_eq!(KeyCode::from_vk(vk), Some(key), "{key:?} -> {vk:#x}");
            }
        }
        assert_eq!(KeyCode::from_vk(0), None);
        assert_eq!(KeyCode::from_vk(0xE5), Some(KeyCode::Unknown(0xE5)));
        assert_eq!(KeyCode::from_vk(0x10), Some(KeyCode::LeftShift));
    }

    #[test]
    fn scan_codes_are_unique() {
        use std::collections::HashSet;
        let mut seen: HashSet<(u16, bool)> = HashSet::new();
        for &key in KeyCode::ALL_KNOWN {
            let code = key.scan_code();
            assert_ne!(code.0, 0, "{key:?}");
            assert!(
                seen.insert(code),
                "duplicate scan code {code:?} for {key:?}"
            );
            assert_eq!(KeyCode::scan_key(code.0, code.1), Some(key));
        }
        assert_eq!(KeyCode::scan_key(0, false), None);
        assert_eq!(KeyCode::scan_key(0x1E, true), None);
    }

    #[test]
    fn key_from_event_prefers_scan_code() {
        // Right Alt: scan 0x38 + extended.
        assert_eq!(
            KeyCode::key_from_event(0x38, true, 0xA5),
            Some(KeyCode::RightAlt)
        );
        // Left Alt: same scan, not extended.
        assert_eq!(
            KeyCode::key_from_event(0x38, false, 0xA4),
            Some(KeyCode::LeftAlt)
        );
        // IME active: vk is VK_PROCESSKEY (0xE5) but scan still resolves A.
        assert_eq!(KeyCode::key_from_event(0x1E, false, 0xE5), Some(KeyCode::A));
        // scan == 0 falls back to VK.
        assert_eq!(
            KeyCode::key_from_event(0, false, 0xA0),
            Some(KeyCode::LeftShift)
        );
        assert_eq!(KeyCode::key_from_event(0, false, 0), None);
        // Unknown scan falls back to VK.
        assert_eq!(KeyCode::key_from_event(0x7F, false, 0x41), Some(KeyCode::A));
        // Numpad Enter distinguished from Return by extended.
        assert_eq!(
            KeyCode::key_from_event(0x1C, true, 0x0D),
            Some(KeyCode::NumpadEnter)
        );
        assert_eq!(
            KeyCode::key_from_event(0x1C, false, 0x0D),
            Some(KeyCode::Return)
        );
    }

    #[test]
    fn default_trigger_is_right_alt() {
        assert_eq!(default_trigger_keys(), vec![KeyCode::RightAlt]);
        let json = serde_json::to_string(&default_trigger_keys()).unwrap();
        assert_eq!(json, "[\"RightAlt\"]");
    }

    #[test]
    fn default_keybind_table() {
        let defs = default_keybind_keys();
        assert_eq!(defs.len(), 10);
        let ids: Vec<&str> = defs.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            ids,
            vec![
                "maximize",
                "center",
                "top-cycle",
                "bottom-cycle",
                "right-cycle",
                "left-cycle",
                "top-left-quarter",
                "top-right-quarter",
                "bottom-right-quarter",
                "bottom-left-quarter",
            ]
        );
        assert_eq!(defs[0].1, vec![KeyCode::Space]);
        assert_eq!(defs[6].1, vec![KeyCode::Up, KeyCode::Left]);
        assert_eq!(defs[9].1, vec![KeyCode::Down, KeyCode::Left]);
    }
}
