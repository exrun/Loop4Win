//! Physical modifier-key polling for the recorders.
//!
//! egui reports logical keys without left/right information and never reports
//! modifier presses on their own, so the recorders poll `GetAsyncKeyState` once
//! per frame while they listen. On other platforms (and if the call fails)
//! every side reads as released and the recorders fall back to the egui
//! modifier flags.

use crate::settings::recorder::ModifierSides;

#[cfg(windows)]
mod imp {
    use super::ModifierSides;

    const VK_LSHIFT: i32 = 0xA0;
    const VK_RSHIFT: i32 = 0xA1;
    const VK_LCONTROL: i32 = 0xA2;
    const VK_RCONTROL: i32 = 0xA3;
    const VK_LMENU: i32 = 0xA4;
    const VK_RMENU: i32 = 0xA5;
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }

    /// Whether `v_key` is down right now.
    fn down(v_key: i32) -> bool {
        // SAFETY: `GetAsyncKeyState` takes a virtual-key code and has no
        // pointer arguments; any failure only yields 0 (not pressed).
        (unsafe { GetAsyncKeyState(v_key) } as u16 & 0x8000) != 0
    }

    /// The modifier keys held right now.
    pub fn poll() -> ModifierSides {
        ModifierSides {
            left_shift: down(VK_LSHIFT),
            right_shift: down(VK_RSHIFT),
            left_control: down(VK_LCONTROL),
            right_control: down(VK_RCONTROL),
            left_alt: down(VK_LMENU),
            right_alt: down(VK_RMENU),
            left_win: down(VK_LWIN),
            right_win: down(VK_RWIN),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ModifierSides;

    /// No side information off Windows.
    pub fn poll() -> ModifierSides {
        ModifierSides::default()
    }
}

/// The modifier keys held right now.
pub fn poll() -> ModifierSides {
    imp::poll()
}
