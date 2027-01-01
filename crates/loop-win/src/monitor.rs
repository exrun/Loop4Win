//! Monitor enumeration and lookup.
//!
//! All geometry is in **physical pixels** (Per-Monitor-V2 DPI aware process, see
//! [`crate::dpi::enable_per_monitor_v2`]). Monitor ids are `HMONITOR` values cast to
//! `u32` (session-stable, docs/02 §9 W-06 / docs/06 §15 decision 10).

use std::ptr;

use loop_core::geom::{Point, Rect};
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, MONITORINFOF_PRIMARY, SM_CXSCREEN, SM_CYSCREEN,
};
use windows::core::BOOL;

use crate::win::rect_from_win32;
use crate::window_props::wide_to_string;

/// DPI assumed when `GetDpiForMonitor` fails (100% scaling).
const DEFAULT_DPI: u32 = 96;

/// Id used for the synthesized fallback monitor returned by [`primary_monitor`] when no
/// monitor information can be queried at all.
const FALLBACK_MONITOR_ID: u32 = 1;

/// Name used for the synthesized fallback monitor.
const FALLBACK_MONITOR_NAME: &str = r"\\.\DISPLAY1";

/// A display monitor.
///
/// * `id` — `HMONITOR` value cast to `u32` (`HMONITOR as usize as u32`); used as
///   `loop_core::ScreenId` in the automation protocol.
/// * `name` — GDI device name, e.g. `\\.\DISPLAY1` (`MONITORINFOEXW::szDevice`).
/// * `frame` — full monitor rectangle (`rcMonitor`), physical pixels.
/// * `work_area` — usable area excluding the taskbar and app bars (`rcWork`).
/// * `is_main` — `MONITORINFOF_PRIMARY`.
/// * `dpi` — effective DPI (`GetDpiForMonitor(MDT_EFFECTIVE_DPI)`, 96 = 100%).
#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    pub id: u32,
    pub name: String,
    pub frame: Rect,
    pub work_area: Rect,
    pub is_main: bool,
    pub dpi: u32,
}

/// Enumerates all display monitors.
///
/// The order is deterministic: the primary monitor first, then by vertical position,
/// horizontal position and id.
pub fn list_monitors() -> Vec<MonitorInfo> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    let lparam = LPARAM(ptr::from_mut(&mut monitors).addr() as isize);
    let result = unsafe { EnumDisplayMonitors(None, None, Some(enum_monitor_proc), lparam) };
    if !result.as_bool() {
        tracing::debug!("EnumDisplayMonitors failed: {:?}", unsafe {
            GetLastError()
        });
    }
    monitors.sort_by(|a, b| {
        b.is_main
            .cmp(&a.is_main)
            .then_with(|| a.frame.origin.y.total_cmp(&b.frame.origin.y))
            .then_with(|| a.frame.origin.x.total_cmp(&b.frame.origin.x))
            .then_with(|| a.id.cmp(&b.id))
    });
    monitors
}

/// Callback for [`EnumDisplayMonitors`]: collects monitor info into the `Vec<MonitorInfo>`
/// passed through `lparam`.
unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    // SAFETY: `lparam` is the live `&mut Vec<MonitorInfo>` owned by `list_monitors`
    // for the whole duration of the `EnumDisplayMonitors` call.
    let monitors = unsafe { &mut *(lparam.0 as *mut Vec<MonitorInfo>) };
    // SAFETY: `hmonitor` is supplied by the system and valid for this callback.
    if let Some(info) = unsafe { monitor_info_from_hmonitor(hmonitor) } {
        monitors.push(info);
    }
    BOOL(1)
}

/// Queries the monitor information for a raw `HMONITOR`.
///
/// # Safety
/// `hmonitor` must be a live monitor handle returned by the system (or null, which
/// yields `None`).
unsafe fn monitor_info_from_hmonitor(hmonitor: HMONITOR) -> Option<MonitorInfo> {
    if hmonitor.0.is_null() {
        return None;
    }
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `GetMonitorInfoW` writes into a `MONITORINFOEXW` whose `cbSize` we set
    // to the size of the extended structure; the pointer is cast to the base type.
    let ok = unsafe { GetMonitorInfoW(hmonitor, ptr::from_mut(&mut info).cast::<MONITORINFO>()) };
    if !ok.as_bool() {
        return None;
    }
    // SAFETY: `GetDpiForMonitor` only needs a valid monitor handle and two out params.
    let dpi = unsafe { effective_dpi(hmonitor) };
    Some(MonitorInfo {
        id: monitor_id(hmonitor),
        name: wide_to_string(&info.szDevice),
        frame: rect_from_win32(&info.monitorInfo.rcMonitor),
        work_area: rect_from_win32(&info.monitorInfo.rcWork),
        is_main: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        dpi,
    })
}

/// Returns the effective DPI of a monitor (falls back to 96 when the query fails).
unsafe fn effective_dpi(hmonitor: HMONITOR) -> u32 {
    let mut dpi_x = 0u32;
    let mut dpi_y = 0u32;
    // SAFETY: valid monitor handle plus two initialized out pointers.
    let result = unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    if result.is_ok() && dpi_x > 0 {
        dpi_x
    } else {
        DEFAULT_DPI
    }
}

/// Casts an `HMONITOR` to the `u32` screen id used by the protocol (`HMONITOR as u32`).
fn monitor_id(hmonitor: HMONITOR) -> u32 {
    hmonitor.0.addr() as u32
}

/// Returns the monitor that hosts the largest part of `hwnd`, or the nearest monitor when
/// the window is not on any display.
///
/// Returns `None` for a null handle.
pub fn monitor_from_window(hwnd: HWND) -> Option<MonitorInfo> {
    if hwnd.0.is_null() {
        return None;
    }
    // SAFETY: `MonitorFromWindow` returns a monitor handle or null.
    let hmonitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    // SAFETY: system-provided monitor handle.
    unsafe { monitor_info_from_hmonitor(hmonitor) }
}

/// Returns the monitor nearest to `p` (physical pixels). Returns `None` for non-finite
/// coordinates.
pub fn monitor_from_point(p: Point) -> Option<MonitorInfo> {
    if !p.x.is_finite() || !p.y.is_finite() {
        return None;
    }
    let pt = POINT {
        x: p.x.round() as i32,
        y: p.y.round() as i32,
    };
    // SAFETY: `MonitorFromPoint` with `MONITOR_DEFAULTTONEAREST` always yields a
    // monitor handle for a valid point, or null if none exists.
    let hmonitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    // SAFETY: system-provided monitor handle.
    unsafe { monitor_info_from_hmonitor(hmonitor) }
}

/// Returns the primary monitor (`MONITOR_DEFAULTTOPRIMARY` from the foreground window).
///
/// Never fails and never panics: when the system reports no monitor at all, a synthetic
/// monitor built from `GetSystemMetrics(SM_CXSCREEN/SM_CYSCREEN)` is returned.
pub fn primary_monitor() -> MonitorInfo {
    // SAFETY: both calls are plain Win32 queries.
    let foreground = unsafe { GetForegroundWindow() };
    // SAFETY: null foreground handle is allowed with MONITOR_DEFAULTTOPRIMARY.
    let hmonitor = unsafe { MonitorFromWindow(foreground, MONITOR_DEFAULTTOPRIMARY) };
    // SAFETY: system-provided monitor handle.
    if let Some(info) = unsafe { monitor_info_from_hmonitor(hmonitor) } {
        return info;
    }
    // `list_monitors` puts the primary monitor first, so the first entry is the primary
    // one (or, when nothing is flagged primary, an arbitrary but valid monitor).
    if let Some(info) = list_monitors().into_iter().next() {
        return info;
    }
    tracing::warn!("primary_monitor: no monitor information available, using synthesized monitor");
    synthesized_primary_monitor()
}

/// Builds a fallback monitor from the primary screen metrics.
fn synthesized_primary_monitor() -> MonitorInfo {
    // SAFETY: `GetSystemMetrics` is a plain query.
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    // SAFETY: same as above.
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let frame = Rect::new(0.0, 0.0, f64::from(width.max(0)), f64::from(height.max(0)));
    MonitorInfo {
        id: FALLBACK_MONITOR_ID,
        name: FALLBACK_MONITOR_NAME.to_owned(),
        frame,
        work_area: frame,
        is_main: true,
        dpi: DEFAULT_DPI,
    }
}
