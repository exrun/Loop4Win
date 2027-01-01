//! Individual Win32/DWM window property queries.
//!
//! These helpers back [`crate::win::WinWindow`] and [`crate::window_list`]; every
//! heuristic (resizable, fullscreen, corner radius, process path, …) lives here so
//! that the exact rule is documented and shared in one place.
//!
//! All rectangles are in physical pixels (the process is expected to be
//! Per-Monitor-V2 DPI aware, see [`crate::dpi::enable_per_monitor_v2`]).

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;

use loop_core::geom::Rect;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWINDOWATTRIBUTE, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetWindow, GetWindowLongW, GetWindowThreadProcessId,
    IsIconic, IsZoomed, WS_CAPTION, WS_DISABLED, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_THICKFRAME,
};

/// `DWMWA_WINDOW_CORNER_RADIUS` (Windows 11 build 22000+). Not exported by `windows` 0.61,
/// so the attribute id is spelled out here (value 33).
const DWMWA_WINDOW_CORNER_RADIUS: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);

/// `DWM_WINDOW_CORNER_PREFERENCE` values returned by `DWMWA_WINDOW_CORNER_RADIUS`.
const DWMWCP_DEFAULT: i32 = 0;
const DWMWCP_DONOTROUND: i32 = 1;
const DWMWCP_ROUND: i32 = 2;
const DWMWCP_ROUNDSMALL: i32 = 3;

/// Corner radius (physical pixels) Windows 11 draws for `DWMWCP_ROUND`.
const ROUND_RADIUS_PX: u32 = 8;
/// Corner radius (physical pixels) Windows 11 draws for `DWMWCP_ROUNDSMALL`.
const ROUND_SMALL_RADIUS_PX: u32 = 4;

/// Tolerance for the fullscreen heuristic (docs/02 §6: `±2px`).
const FULLSCREEN_TOLERANCE: f64 = 2.0;

/// Buffer size for `QueryFullProcessImageNameW` (UTF-16 units; matches the
/// extended-length path limit of 32,767 characters plus the NUL terminator).
const PROCESS_PATH_CAPACITY: usize = 32_768;

/// Decodes a fixed-size NUL-terminated UTF-16 buffer (e.g. `MONITORINFOEXW::szDevice`).
pub(crate) fn wide_to_string(buffer: &[u16]) -> String {
    let len = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

/// Reads the window style bits (`GWL_STYLE`).
pub fn style(hwnd: HWND) -> u32 {
    unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 }
}

/// Reads the extended window style bits (`GWL_EXSTYLE`).
pub fn ex_style(hwnd: HWND) -> u32 {
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 }
}

/// `true` when `WS_EX_TOOLWINDOW` is set (floating toolbars, overlays, tray helpers).
pub fn is_tool_window(hwnd: HWND) -> bool {
    ex_style(hwnd) & WS_EX_TOOLWINDOW.0 != 0
}

/// `true` when `WS_EX_APPWINDOW` is set (forces the window onto the taskbar).
pub fn has_app_window_style(hwnd: HWND) -> bool {
    ex_style(hwnd) & WS_EX_APPWINDOW.0 != 0
}

/// `true` when DWM reports the window as cloaked (`DWMWA_CLOAKED != 0`, e.g. windows on
/// another virtual desktop or suspended UWP apps).
pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            ptr::from_mut(&mut cloaked).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    };
    result.is_ok() && cloaked != 0
}

/// Returns the owner window (`GW_OWNER`) of `hwnd`, if it has one.
pub fn owner_window(hwnd: HWND) -> Option<HWND> {
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) }.ok()?;
    if owner.0.is_null() { None } else { Some(owner) }
}

/// `true` when the window is minimized (`IsIconic`).
pub fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) }.as_bool()
}

/// `true` when the window is maximized (`IsZoomed`).
pub fn is_maximized(hwnd: HWND) -> bool {
    unsafe { IsZoomed(hwnd) }.as_bool()
}

/// `WS_THICKFRAME && !WS_DISABLED` (docs/07 M2-3, docs/02 §6).
pub fn is_resizable(hwnd: HWND) -> bool {
    let style = style(hwnd);
    style & WS_THICKFRAME.0 != 0 && style & WS_DISABLED.0 == 0
}

/// Heuristic from docs/02 §6: the visible frame covers the monitor frame (`±2px`) and
/// the window either has no caption (borderless fullscreen) or is zoomed.
pub fn is_fullscreen(hwnd: HWND, visible: Rect, monitor_frame: Rect) -> bool {
    if !visible.approx_eq(&monitor_frame, FULLSCREEN_TOLERANCE) {
        return false;
    }
    let has_caption = style(hwnd) & WS_CAPTION.0 != 0;
    !has_caption || is_maximized(hwnd)
}

/// Returns the DWM corner radius of the window in physical pixels.
///
/// Queries `DWMWA_WINDOW_CORNER_RADIUS` (Windows 11 build 22000+), which reports a
/// `DWM_WINDOW_CORNER_PREFERENCE` rather than a pixel value:
///
/// | preference | result |
/// |---|---|
/// | `DWMWCP_ROUND` (2) | `Some(8)` |
/// | `DWMWCP_ROUNDSMALL` (3) | `Some(4)` |
/// | `DWMWCP_DONOTROUND` (1) | `Some(0)` |
/// | `DWMWCP_DEFAULT` (0), query failure or Windows 10 and older | `None` |
///
/// Callers should fall back to their configured radius when `None` is returned.
pub fn corner_radius(hwnd: HWND) -> Option<u32> {
    let mut preference: i32 = DWMWCP_DEFAULT;
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_RADIUS,
            ptr::from_mut(&mut preference).cast::<c_void>(),
            size_of::<i32>() as u32,
        )
    };
    if result.is_err() {
        return None;
    }
    match preference {
        DWMWCP_ROUND => Some(ROUND_RADIUS_PX),
        DWMWCP_ROUNDSMALL => Some(ROUND_SMALL_RADIUS_PX),
        DWMWCP_DONOTROUND => Some(0),
        _ => None,
    }
}

/// Returns the process id owning `hwnd` (`0` when the window handle is invalid).
pub fn process_id_of(hwnd: HWND) -> u32 {
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
    process_id
}

/// `true` when `hwnd` belongs to the current process (our own overlay/tray/message windows)
/// or to another instance of the same Loop executable (for example the separate
/// `Loop4Win.exe --settings` process).
pub fn is_own_process(hwnd: HWND) -> bool {
    let pid = process_id_of(hwnd);
    if pid == unsafe { GetCurrentProcessId() } {
        return true;
    }
    let Some(path) = process_path_for_pid(pid) else {
        return false;
    };
    let Ok(current) = std::env::current_exe() else {
        return false;
    };
    path.to_string_lossy()
        .eq_ignore_ascii_case(&current.to_string_lossy())
}

/// Returns the full executable path of the process with the given id.
///
/// Uses `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` +
/// `QueryFullProcessImageNameW`, which works for non-elevated processes of the same
/// user (elevated processes are only readable when we are elevated too, per UIPI).
pub fn process_path_for_pid(process_id: u32) -> Option<PathBuf> {
    if process_id == 0 {
        return None;
    }
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) }.ok()?;
    // Close the handle on every exit path.
    let _guard = HandleGuard(raw);

    let mut buffer = vec![0u16; PROCESS_PATH_CAPACITY];
    let mut len = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
    let result = unsafe {
        QueryFullProcessImageNameW(
            raw,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    };
    if result.is_err() {
        return None;
    }
    let text = buffer.get(..len as usize)?;
    Some(PathBuf::from(String::from_utf16_lossy(text)))
}

/// Returns the full executable path of the process owning `hwnd`.
pub fn process_path_of(hwnd: HWND) -> Option<PathBuf> {
    process_path_for_pid(process_id_of(hwnd))
}

/// Closes a raw handle when dropped.
struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
