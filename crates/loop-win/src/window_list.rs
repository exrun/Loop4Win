//! Top-level window enumeration and the shared "listable window" filter.
//!
//! The filter is the one frozen in docs/06 §15 decision 8 and is shared by
//! `list windows` and the daemon's target-window resolution:
//!
//! * `IsWindowVisible`
//! * not `WS_EX_TOOLWINDOW`
//! * `DWMWA_CLOAKED == 0`
//! * not our own process
//! * non-empty title
//! * no owner (`GW_OWNER` null) or `WS_EX_APPWINDOW`
//!
//! In addition, the desktop/shell windows (`GetDesktopWindow`, `GetShellWindow`) are
//! never listed and zero-sized windows are skipped.

use std::ptr;

use loop_core::geom::Point;
use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GetAncestor, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
    IsWindowVisible, WindowFromPoint,
};
use windows::core::BOOL;

use crate::win::{WinWindow, window_rect};
use crate::window_props;

/// Returns `true` when `hwnd` is a user-facing top-level window that should be listed
/// and may be a target for window actions (docs/06 §15 decision 8).
pub fn is_listable(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    // Desktop and shell windows are not user windows.
    // SAFETY: plain Win32 queries.
    let (desktop, shell) = unsafe { (GetDesktopWindow(), GetShellWindow()) };
    if hwnd == desktop || hwnd == shell {
        return false;
    }
    // SAFETY: `IsWindowVisible` accepts any handle.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    if window_props::is_tool_window(hwnd) {
        return false;
    }
    if window_props::is_cloaked(hwnd) {
        return false;
    }
    if window_props::is_own_process(hwnd) {
        return false;
    }
    if window_props::owner_window(hwnd).is_some() && !window_props::has_app_window_style(hwnd) {
        return false;
    }
    if WinWindow::new(hwnd).title().trim().is_empty() {
        return false;
    }
    // Skip zero-sized (or unmeasurable) windows.
    match window_rect(hwnd) {
        Ok(rect) => rect.size.width > 0.0 && rect.size.height > 0.0,
        Err(_) => false,
    }
}

/// Enumerates all listable top-level windows in Z order (topmost first, as returned by
/// `EnumWindows`).
pub fn list_top_level_windows() -> Vec<WinWindow> {
    let mut windows: Vec<WinWindow> = Vec::new();
    let lparam = LPARAM(ptr::from_mut(&mut windows).addr() as isize);
    if let Err(err) = unsafe { EnumWindows(Some(enum_window_proc), lparam) } {
        tracing::debug!("EnumWindows failed: {err}");
    }
    windows
}

/// Callback for [`EnumWindows`]: pushes every listable window into the `Vec<WinWindow>`
/// passed through `lparam`. Always returns `TRUE` to continue enumeration.
unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if is_listable(hwnd) {
        // SAFETY: `lparam` is the live `&mut Vec<WinWindow>` owned by
        // `list_top_level_windows` for the duration of the `EnumWindows` call.
        let windows = unsafe { &mut *(lparam.0 as *mut Vec<WinWindow>) };
        windows.push(WinWindow::new(hwnd));
    }
    BOOL(1)
}

/// Returns the current foreground window, normalized to its root top-level window.
///
/// Returns `None` when there is no foreground window or when it belongs to this process
/// (our own overlay/tray windows are never actionable targets). The full
/// [`is_listable`] filter is intentionally **not** applied: an owned dialog can be the
/// foreground window and still be a valid action target.
pub fn raw_foreground_window() -> Option<WinWindow> {
    // SAFETY: plain Win32 query.
    let hwnd = unsafe { GetForegroundWindow() };
    root_window(hwnd).map(WinWindow::new)
}

pub fn foreground_window() -> Option<WinWindow> {
    let window = raw_foreground_window()?;
    if window_props::is_own_process(window.hwnd) {
        return None;
    }
    Some(window)
}

/// Returns the listable top-level window under `point` (physical pixels), or `None` when
/// the point is over the desktop or a non-listable window (tool window, cloaked, own
/// window, …).
pub fn window_at_point(point: Point) -> Option<WinWindow> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    let pt = POINT {
        x: point.x.round() as i32,
        y: point.y.round() as i32,
    };
    // SAFETY: `WindowFromPoint` accepts any point and returns null when nothing is there.
    let hwnd = unsafe { WindowFromPoint(pt) };
    let root = root_window(hwnd)?;
    if !is_listable(root) {
        return None;
    }
    Some(WinWindow::new(root))
}

/// Climbs from a (possibly child) handle to its root top-level window.
fn root_window(hwnd: HWND) -> Option<HWND> {
    if hwnd.0.is_null() {
        return None;
    }
    // SAFETY: `GetAncestor` returns null when the handle has no such ancestor.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.0.is_null() {
        Some(hwnd)
    } else {
        Some(root)
    }
}
