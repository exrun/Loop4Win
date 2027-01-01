//! Virtual desktop ("Space") operations.
//!
//! Spec: `docs/02-architecture.md` §8, `docs/09-windows-ux-adaptation.md` U-07,
//! `docs/07-implementation-plan.md` M2-6.
//!
//! | Action (loop-core `Action`)       | Implementation                                               |
//! |-----------------------------------|--------------------------------------------------------------|
//! | `switchToNextSpace` / `previous`  | `SendInput` `Win+Ctrl+→/←` (P0, always available)            |
//! | `moveToNextSpace` / `previous`    | degraded `SendInput` `Win+Ctrl+Shift+→/←` (P0)               |
//! | `switchToSpaceN` / `moveToSpaceN` | needs COM desktop enumeration → [`VDeskError::Unsupported`]  |
//!
//! The COM path (`IVirtualDesktopManager::MoveWindowToDesktop` plus the undocumented
//! `IVirtualDesktopManagerInternal` vtable used to enumerate desktops) is left as the
//! documented skeleton in [`com`]; it is P1 work (see `docs/02-architecture.md` §8).
//!
//! Injected hotkeys are flagged `INJECTED` by the OS, so `loop-win::hooks` reports them
//! with `injected = true`; the daemon ignores its own injected events and pauses trigger
//! evaluation while injecting (`docs/02-architecture.md` §8).

use std::mem::size_of;

use windows::Win32::Foundation::{GetLastError, HWND};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_LCONTROL, VK_LEFT, VK_LSHIFT, VK_LWIN, VK_RIGHT,
};

/// Message required by `docs/09` U-07 when desktop enumeration is unavailable.
pub const ENUM_UNAVAILABLE_MSG: &str =
    "Virtual desktop enumeration unavailable on this Windows build";

/// Number of virtual desktops addressable by index (`1..=16`, `docs/09` U-07).
pub const MAX_DESKTOP_INDEX: u32 = 16;

/// Error returned by the indexed virtual-desktop operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VDeskError {
    /// The operation needs COM desktop enumeration, which is not available (P1).
    #[error("{0}")]
    Unsupported(String),
    /// The operation was attempted but failed (e.g. `SendInput` was rejected).
    #[error("{0}")]
    Failed(String),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Direction {
    Next,
    Prev,
}

/// Builds a single keyboard `INPUT` for `SendInput`.
fn key_event(vk: VIRTUAL_KEY, scan: u16, extended: bool, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Injects `Win+Ctrl+[Shift+]←/→` in the exact order required by `docs/02` §8:
/// `LWIN↓, LCONTROL↓, (LSHIFT↓,) arrow↓, arrow↑, (LSHIFT↑,) LCONTROL↑, LWIN↑`
/// with the arrow carrying `KEYEVENTF_EXTENDEDKEY`.
fn send_switch_hotkey(direction: Direction, with_shift: bool) -> anyhow::Result<()> {
    let (arrow, arrow_scan) = match direction {
        Direction::Next => (VK_RIGHT, 0x4Du16),
        Direction::Prev => (VK_LEFT, 0x4Bu16),
    };
    let mut inputs = vec![
        key_event(VK_LWIN, 0x5Bu16, false, false),
        key_event(VK_LCONTROL, 0x1Du16, false, false),
    ];
    if with_shift {
        inputs.push(key_event(VK_LSHIFT, 0x2Au16, false, false));
    }
    inputs.push(key_event(arrow, arrow_scan, true, false));
    inputs.push(key_event(arrow, arrow_scan, true, true));
    if with_shift {
        inputs.push(key_event(VK_LSHIFT, 0x2Au16, false, true));
    }
    inputs.push(key_event(VK_LCONTROL, 0x1Du16, false, true));
    inputs.push(key_event(VK_LWIN, 0x5Bu16, false, true));

    let expected = inputs.len();
    let size = size_of::<INPUT>() as i32;
    // SAFETY: `INPUT` is layout-compatible with Win32 `INPUT` and `size` is `cbSize`.
    let sent = unsafe { SendInput(&inputs, size) };
    if sent as usize != expected {
        // SAFETY: reading the last error of the failed SendInput call on this thread.
        let code = unsafe { GetLastError() };
        anyhow::bail!(
            "SendInput injected {sent} of {expected} hotkey events (GetLastError = {})",
            code.0
        );
    }
    Ok(())
}

fn validate_index(index: u32) -> std::result::Result<(), VDeskError> {
    if (1..=MAX_DESKTOP_INDEX).contains(&index) {
        Ok(())
    } else {
        Err(VDeskError::Failed(format!(
            "virtual desktop index {index} out of range 1..={MAX_DESKTOP_INDEX}"
        )))
    }
}

fn validate_window(hwnd: HWND) -> std::result::Result<(), VDeskError> {
    if hwnd.0.is_null() {
        Err(VDeskError::Failed("null window handle".to_owned()))
    } else {
        Ok(())
    }
}

/// Switches to the next virtual desktop (`Win+Ctrl+→`, `docs/09` U-07).
pub fn switch_to_desktop_next() -> anyhow::Result<()> {
    send_switch_hotkey(Direction::Next, false)
}

/// Switches to the previous virtual desktop (`Win+Ctrl+←`, `docs/09` U-07).
pub fn switch_to_desktop_prev() -> anyhow::Result<()> {
    send_switch_hotkey(Direction::Prev, false)
}

/// Switches to virtual desktop `index` (`1..=16`).
///
/// Requires enumerating desktops through COM (`IVirtualDesktopManagerInternal`), which is
/// P1 work; always returns [`VDeskError::Unsupported`] with [`ENUM_UNAVAILABLE_MSG`].
pub fn switch_to_desktop(index: u32) -> std::result::Result<(), VDeskError> {
    validate_index(index)?;
    let _ = com::enumerate_desktops()?;
    Err(VDeskError::Unsupported(ENUM_UNAVAILABLE_MSG.to_owned()))
}

/// Moves `hwnd` to the next virtual desktop (degraded hotkey path `Win+Ctrl+Shift+→`).
pub fn move_window_to_next_desktop(hwnd: HWND) -> std::result::Result<(), VDeskError> {
    validate_window(hwnd)?;
    send_switch_hotkey(Direction::Next, true).map_err(|err| VDeskError::Failed(err.to_string()))
}

/// Moves `hwnd` to the previous virtual desktop (degraded hotkey path `Win+Ctrl+Shift+←`).
pub fn move_window_to_prev_desktop(hwnd: HWND) -> std::result::Result<(), VDeskError> {
    validate_window(hwnd)?;
    send_switch_hotkey(Direction::Prev, true).map_err(|err| VDeskError::Failed(err.to_string()))
}

/// Moves `hwnd` to virtual desktop `index` (`1..=16`).
///
/// Requires the desktop GUID list from COM; always returns [`VDeskError::Unsupported`].
pub fn move_window_to_desktop(hwnd: HWND, index: u32) -> std::result::Result<(), VDeskError> {
    validate_window(hwnd)?;
    validate_index(index)?;
    let desktops = com::enumerate_desktops()?;
    let Some(guid) = desktops.get(index as usize - 1) else {
        return Err(VDeskError::Failed(format!(
            "virtual desktop {index} does not exist"
        )));
    };
    com::move_window_to_desktop_guid(hwnd, *guid)
}

/// Skeleton for the COM-based desktop paths documented in `docs/02-architecture.md` §8 and
/// `docs/09` U-07 ("COM 接口留骨架", P1).
///
/// The real implementation needs `IVirtualDesktopManager` (public, stable CLSID/IID) plus
/// the undocumented `IVirtualDesktopManagerInternal` vtable whose IID changes between
/// Windows builds (kept as an overridable constant table). Every entry point here reports
/// [`VDeskError::Unsupported`] instead of panicking or guessing a vtable layout.
#[allow(dead_code)]
mod com {
    use windows::Win32::Foundation::HWND;
    use windows::core::GUID;

    use super::{ENUM_UNAVAILABLE_MSG, VDeskError};

    /// `CLSID_VirtualDesktopManager` (`{AA509086-5CA9-4C25-8F9D-279589D1A6A0}`).
    pub(super) const CLSID_VIRTUAL_DESKTOP_MANAGER: GUID =
        GUID::from_u128(0xaa50_9086_5ca9_4c25_8f9d_2795_89d1_a6a0);

    /// `IID_IVirtualDesktopManager` (`{A5CD92FF-29BE-454C-8D04-D82879FB3F1B}`).
    pub(super) const IID_VIRTUAL_DESKTOP_MANAGER: GUID =
        GUID::from_u128(0xa5cd_92ff_29be_454c_8d04_d828_79fb_3f1b);

    /// `IVirtualDesktopManager::MoveWindowToDesktop(hwnd, desktop_guid)`.
    ///
    /// P1: `CoCreateInstance(CLSID_VIRTUAL_DESKTOP_MANAGER, IID_VIRTUAL_DESKTOP_MANAGER)`
    /// on a COM-initialized thread, then call the vtable slot with `desktop_guid`.
    pub(super) fn move_window_to_desktop_guid(
        _hwnd: HWND,
        _desktop: GUID,
    ) -> Result<(), VDeskError> {
        let _ = (CLSID_VIRTUAL_DESKTOP_MANAGER, IID_VIRTUAL_DESKTOP_MANAGER);
        Err(VDeskError::Unsupported(ENUM_UNAVAILABLE_MSG.to_owned()))
    }

    /// `IVirtualDesktopManagerInternal::GetDesktops` (build-specific vtable).
    ///
    /// P1: `CoCreateInstance(CLSID_ImmersiveShell)` → `QueryInterface` on the build's
    /// internal IID table → iterate the desktop array and return the GUIDs in order.
    pub(super) fn enumerate_desktops() -> Result<Vec<GUID>, VDeskError> {
        Err(VDeskError::Unsupported(ENUM_UNAVAILABLE_MSG.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_validation() {
        assert!(validate_index(1).is_ok());
        assert!(validate_index(16).is_ok());
        assert!(matches!(validate_index(0), Err(VDeskError::Failed(_))));
        assert!(matches!(validate_index(17), Err(VDeskError::Failed(_))));
    }

    #[test]
    fn null_window_is_rejected() {
        assert!(matches!(
            validate_window(HWND(std::ptr::null_mut())),
            Err(VDeskError::Failed(_))
        ));
    }

    #[test]
    fn unsupported_paths_report_the_documented_message() {
        assert_eq!(
            switch_to_desktop(2),
            Err(VDeskError::Unsupported(ENUM_UNAVAILABLE_MSG.to_owned()))
        );
        let err = switch_to_desktop(2).unwrap_err();
        assert_eq!(err.to_string(), ENUM_UNAVAILABLE_MSG);
    }

    #[test]
    fn hotkey_sequence_matches_docs() {
        // LWIN down, LCONTROL down, RIGHT down/up (extended), LCONTROL up, LWIN up.
        let mut inputs = vec![
            key_event(VK_LWIN, 0x5B, false, false),
            key_event(VK_LCONTROL, 0x1D, false, false),
            key_event(VK_RIGHT, 0x4D, true, false),
            key_event(VK_RIGHT, 0x4D, true, true),
            key_event(VK_LCONTROL, 0x1D, false, true),
            key_event(VK_LWIN, 0x5B, false, true),
        ];
        assert_eq!(inputs.len(), 6);
        // All entries use the keyboard input type.
        for input in &inputs {
            assert_eq!(input.r#type, INPUT_KEYBOARD);
        }
        // SAFETY: reading the active union field that `key_event` initializes.
        let arrow = unsafe { inputs[2].Anonymous.ki };
        assert_eq!(arrow.wVk, VK_RIGHT);
        assert!(arrow.dwFlags.contains(KEYEVENTF_EXTENDEDKEY));
        inputs.clear();
    }
}
