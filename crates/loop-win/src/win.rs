//! Window handle wrapper and visible/window rectangle conversion.
//!
//! All rectangles returned by this module are in **physical pixels** with the
//! origin at the top-left of the primary monitor and `y` growing downward
//! (docs/02 §7.2). Call [`crate::dpi::enable_per_monitor_v2`] before using any of
//! these functions.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::ptr;

use loop_core::ResolvedProps;
use loop_core::WindowId;
use loop_core::geom::Rect;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible,
};

use crate::monitor;
use crate::window_props;

/// A top-level Win32 window identified by its `HWND`.
///
/// `HWND` values are session-stable but reused by the OS after a window is
/// destroyed; long-lived state is keyed by [`WinWindow::id`] through the daemon's
/// `WindowRegistry` (docs/02 §9 W-07).
///
/// Note: `windows` 0.61 does not implement `Hash` for `HWND`, so `Hash` is
/// implemented manually on the handle value (consistent with `PartialEq`/`Eq`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WinWindow {
    /// Raw window handle.
    pub hwnd: HWND,
}

impl Hash for WinWindow {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.hwnd.0 as usize).hash(state);
    }
}

impl WinWindow {
    /// Wraps a raw window handle.
    pub const fn new(hwnd: HWND) -> Self {
        Self { hwnd }
    }

    /// Stable id used inside `loop-core` (derived from the handle value).
    pub fn id(&self) -> WindowId {
        (self.hwnd.0 as usize) as u64
    }

    /// `true` when the handle is non-null (does not check whether the window still exists).
    pub fn is_valid(&self) -> bool {
        !self.hwnd.0.is_null()
    }

    /// Process id owning the window (`0` when the handle is invalid).
    pub fn process_id(&self) -> u32 {
        window_props::process_id_of(self.hwnd)
    }

    /// Full executable path of the owning process, when readable.
    pub fn process_path(&self) -> Option<PathBuf> {
        window_props::process_path_of(self.hwnd)
    }

    /// Window caption (`GetWindowTextW`); empty when the window has no title.
    pub fn title(&self) -> String {
        let len = unsafe { GetWindowTextLengthW(self.hwnd) };
        if len <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let written = unsafe { GetWindowTextW(self.hwnd, &mut buffer) };
        if written <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..written as usize])
    }

    /// `true` when the window is minimized (`IsIconic`).
    pub fn is_minimized(&self) -> bool {
        window_props::is_minimized(self.hwnd)
    }

    /// `true` when the window is maximized (`IsZoomed`).
    pub fn is_maximized(&self) -> bool {
        window_props::is_maximized(self.hwnd)
    }

    /// `true` when `WS_VISIBLE` is set (`IsWindowVisible`).
    pub fn is_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd) }.as_bool()
    }

    /// `true` when DWM reports the window as cloaked (other virtual desktop, suspended UWP).
    pub fn is_cloaked(&self) -> bool {
        window_props::is_cloaked(self.hwnd)
    }

    /// `WS_THICKFRAME && !WS_DISABLED`.
    pub fn is_resizable(&self) -> bool {
        window_props::is_resizable(self.hwnd)
    }

    /// Fullscreen heuristic (docs/02 §6): visible frame covers the monitor (`±2px`) and the
    /// window either has no caption or is zoomed.
    pub fn is_fullscreen(&self) -> bool {
        let Ok(visible) = visible_frame(self.hwnd) else {
            return false;
        };
        let Some(monitor) = monitor::monitor_from_window(self.hwnd) else {
            return false;
        };
        window_props::is_fullscreen(self.hwnd, visible, monitor.frame)
    }

    /// `true` when the window belongs to this process (overlay/tray/message windows).
    pub fn is_own_window(&self) -> bool {
        window_props::is_own_process(self.hwnd)
    }

    /// Snapshot of the properties used by `loop-core` frame resolution.
    ///
    /// `frame` is the visible frame (falls back to the window rect, then a zero rect
    /// if the window cannot be measured, e.g. just destroyed).
    pub fn props(&self) -> ResolvedProps {
        let frame = visible_frame(self.hwnd)
            .or_else(|_| window_rect(self.hwnd))
            .unwrap_or(Rect::ZERO);
        ResolvedProps {
            frame,
            is_resizable: self.is_resizable(),
            is_fullscreen: self.is_fullscreen(),
        }
    }

    /// DWM corner radius in physical pixels (Windows 11), see
    /// [`window_props::corner_radius`]. `None` on Windows 10 or unknown preference.
    pub fn corner_radius(&self) -> Option<u32> {
        window_props::corner_radius(self.hwnd)
    }
}

/// Converts a Win32 `RECT` (inclusive/exclusive pixel bounds) to an `f64` rectangle.
pub(crate) fn rect_from_win32(rect: &RECT) -> Rect {
    Rect::new(
        f64::from(rect.left),
        f64::from(rect.top),
        f64::from(rect.right - rect.left),
        f64::from(rect.bottom - rect.top),
    )
}

/// Returns the **visible** frame of the window in physical pixels.
///
/// Uses `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`, which excludes the
/// invisible resize borders that `GetWindowRect` includes (on Windows 10/11 these
/// differ by roughly 7 px horizontally/vertically). Falls back to `GetWindowRect`
/// when the DWM query fails or returns a degenerate rectangle.
///
/// The result must be finite with a positive size (docs/02 §7.2); otherwise an
/// error is returned.
pub fn visible_frame(hwnd: HWND) -> anyhow::Result<Rect> {
    if hwnd.0.is_null() {
        anyhow::bail!("visible_frame: null window handle");
    }

    let mut rect = RECT::default();
    let dwm_result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            ptr::from_mut(&mut rect).cast(),
            size_of::<RECT>() as u32,
        )
    };
    let dwm_ok = dwm_result.is_ok() && rect.right > rect.left && rect.bottom > rect.top;
    if !dwm_ok {
        let mut fallback = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut fallback) }
            .map_err(|err| anyhow::anyhow!("visible_frame: GetWindowRect failed: {err}"))?;
        rect = fallback;
    }

    let frame = rect_from_win32(&rect);
    if !frame.is_finite() || frame.size.width <= 0.0 || frame.size.height <= 0.0 {
        anyhow::bail!(
            "visible_frame: degenerate frame {}x{} at ({}, {})",
            frame.size.width,
            frame.size.height,
            frame.origin.x,
            frame.origin.y
        );
    }
    Ok(frame)
}

/// Returns the **window** rectangle (`GetWindowRect`) in physical pixels, including the
/// invisible resize borders. Together with [`visible_frame`] this yields the
/// `window_rect - visible_frame` delta used when applying frames (docs/02 §7.2).
pub fn window_rect(hwnd: HWND) -> anyhow::Result<Rect> {
    if hwnd.0.is_null() {
        anyhow::bail!("window_rect: null window handle");
    }
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }
        .map_err(|err| anyhow::anyhow!("window_rect: GetWindowRect failed: {err}"))?;
    let frame = rect_from_win32(&rect);
    if !frame.is_finite() {
        anyhow::bail!("window_rect: non-finite rectangle");
    }
    Ok(frame)
}
