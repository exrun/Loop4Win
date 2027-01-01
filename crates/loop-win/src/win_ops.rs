//! Window operations (docs/07 M2-4): frame writes, state changes, `.hide`
//! semantics, borderless fullscreen (docs/09 U-06) and forced-foreground focus.
//!
//! All coordinates are physical pixels on a per-monitor-v2 DPI aware process
//! (see `docs/04-core-engine.md` §13 item 10).
//!
//! The `impl WinWindow` block here complements the getters defined in
//! [`crate::win`].

use std::collections::HashMap;
use std::mem::size_of;
use std::sync::{Mutex, MutexGuard, OnceLock};

use anyhow::{Result, anyhow, bail};
use loop_core::geom::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GWL_EXSTYLE, GWL_STYLE, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowPlacement, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow,
    IsZoomed, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPlacement, SetWindowPos, ShowWindow, ShowWindowAsync, WINDOWPLACEMENT, WM_CLOSE,
    WS_CAPTION, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE, WS_EX_TOPMOST,
    WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    WS_VISIBLE,
};

use crate::monitor::monitor_from_window;
use crate::win::{WinWindow, visible_frame, window_rect};
use crate::window_list::list_top_level_windows;

/// Largest frame inset (per side) honoured when converting visible bounds into
/// a window rect. DWM shadow insets are ~7-8 px; anything beyond this is
/// treated as a measurement glitch and clamped.
const MAX_FRAME_INSET: f64 = 64.0;

/// Decoration styles stripped while a window is in borderless fullscreen.
const FULLSCREEN_STRIP_STYLE: u32 =
    WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_SYSMENU.0;

/// Extended styles stripped while a window is in borderless fullscreen.
const FULLSCREEN_STRIP_EX_STYLE: u32 =
    WS_EX_DLGMODALFRAME.0 | WS_EX_WINDOWEDGE.0 | WS_EX_CLIENTEDGE.0 | WS_EX_STATICEDGE.0;

/// Insets between the window rect (`GetWindowRect`) and the visible frame
/// (DWM extended bounds), per side.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
struct FrameInsets {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl FrameInsets {
    /// Computes insets from the current window rect and visible frame. Values
    /// are clamped to `0..=MAX_FRAME_INSET` so a broken measurement cannot push
    /// the window far off target.
    fn from_rects(window: Rect, visible: Rect) -> Self {
        fn clamp(value: f64) -> f64 {
            if value.is_finite() {
                value.clamp(0.0, MAX_FRAME_INSET)
            } else {
                0.0
            }
        }
        Self {
            left: clamp(visible.min_x() - window.min_x()),
            top: clamp(visible.min_y() - window.min_y()),
            right: clamp(window.max_x() - visible.max_x()),
            bottom: clamp(window.max_y() - visible.max_y()),
        }
    }

    /// Converts a target visible frame into the window rect to pass to
    /// `SetWindowPos`.
    fn to_window_rect(self, visible: Rect) -> Rect {
        Rect::new(
            visible.min_x() - self.left,
            visible.min_y() - self.top,
            visible.size.width + self.left + self.right,
            visible.size.height + self.top + self.bottom,
        )
    }
}

/// Saved state for a window currently in Loop-managed borderless fullscreen.
#[derive(Clone, Copy, Debug)]
struct SavedFullscreenState {
    placement: WINDOWPLACEMENT,
    style: isize,
    ex_style: isize,
    topmost: bool,
}

fn fullscreen_states() -> &'static Mutex<HashMap<isize, SavedFullscreenState>> {
    static STATES: OnceLock<Mutex<HashMap<isize, SavedFullscreenState>>> = OnceLock::new();
    STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_fullscreen_states() -> MutexGuard<'static, HashMap<isize, SavedFullscreenState>> {
    match fullscreen_states().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn hwnd_key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

/// Returns `true` if `hwnd` is a live window handle.
fn window_exists(hwnd: HWND) -> bool {
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() }
}

/// Converts a finite coordinate to `i32` (rounded), clamping to the `i32` range.
fn coord_to_i32(value: f64, what: &str) -> Result<i32> {
    if !value.is_finite() {
        bail!("{what} is not finite: {value}");
    }
    let rounded = value.round();
    Ok(rounded.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32)
}

/// Converts a finite size component to a positive `i32` (rounded, minimum 1).
fn size_to_i32(value: f64, what: &str) -> Result<i32> {
    if !value.is_finite() {
        bail!("{what} is not finite: {value}");
    }
    Ok(value.round().clamp(1.0, f64::from(i32::MAX)) as i32)
}

/// Returns `true` while `hwnd` is tracked as borderless-fullscreen by this module.
pub fn is_borderless_fullscreen(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    lock_fullscreen_states().contains_key(&hwnd_key(hwnd))
}

/// Drops any saved borderless-fullscreen state for `hwnd` (called from
/// `WindowDestroyed` handling). Returns `true` if an entry was removed.
pub fn clear_fullscreen_state(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    lock_fullscreen_states().remove(&hwnd_key(hwnd)).is_some()
}

/// Operations on a top-level window.
impl WinWindow {
    /// Returns the handle if the window still exists, otherwise an error.
    fn require_window(&self) -> Result<HWND> {
        if window_exists(self.hwnd) {
            Ok(self.hwnd)
        } else {
            bail!("window {:#x} no longer exists", self.hwnd.0 as usize)
        }
    }

    /// Moves/resizes the window so its *visible* frame (DWM extended bounds)
    /// matches `visible`.
    ///
    /// Maximized or minimized windows are restored first (`SW_RESTORE`), then
    /// the window-rect ↔ visible-frame insets are measured on the restored
    /// window and applied to `SetWindowPos(HWND_TOP, SWP_NOZORDER | SWP_NOACTIVATE)`.
    /// Returns the visible frame read back after the operation.
    pub fn set_frame(&self, visible: Rect) -> Result<Rect> {
        let hwnd = self.require_window()?;
        if !visible.is_finite() {
            bail!("target visible frame is not finite: {visible:?}");
        }
        if visible.size.width <= 0.0 || visible.size.height <= 0.0 {
            bail!(
                "target visible frame has non-positive size: {}x{}",
                visible.size.width,
                visible.size.height
            );
        }

        // docs/04 §13 item 3: failing to restore first makes SetWindowPos a no-op
        // for the size on zoomed windows.
        unsafe {
            if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        }

        let window = window_rect(hwnd)?;
        let current_visible = visible_frame(hwnd)?;
        let insets = FrameInsets::from_rects(window, current_visible);
        let target = insets.to_window_rect(visible);

        let x = coord_to_i32(target.min_x(), "target x")?;
        let y = coord_to_i32(target.min_y(), "target y")?;
        let cx = size_to_i32(target.size.width, "target width")?;
        let cy = size_to_i32(target.size.height, "target height")?;

        unsafe {
            SetWindowPos(hwnd, None, x, y, cx, cy, SWP_NOZORDER | SWP_NOACTIVATE).map_err(
                |err| {
                    anyhow!(
                        "SetWindowPos({hwnd:?}, {x}, {y}, {cx}, {cy}) failed: {err}",
                        hwnd = hwnd
                    )
                },
            )?;
        }

        visible_frame(hwnd)
    }

    /// Minimizes the window (`ShowWindow(SW_MINIMIZE)`).
    pub fn minimize(&self) -> Result<()> {
        let hwnd = self.require_window()?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        Ok(())
    }

    /// Restores the window (`ShowWindow(SW_RESTORE)`).
    pub fn restore(&self) -> Result<()> {
        let hwnd = self.require_window()?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        Ok(())
    }

    /// Maximizes the window (`ShowWindow(SW_MAXIMIZE)`).
    pub fn maximize(&self) -> Result<()> {
        let hwnd = self.require_window()?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
        Ok(())
    }

    /// Requests the window to close via `PostMessageW(WM_CLOSE)`.
    pub fn close(&self) -> Result<()> {
        let hwnd = self.require_window()?;
        unsafe {
            PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))
                .map_err(|err| anyhow!("PostMessageW(WM_CLOSE) failed: {err}"))?;
        }
        Ok(())
    }

    /// `.hide` semantics (docs/02 W-01, docs/09): Windows has no `app.hide()`,
    /// so every top-level visible window of the same process — including this
    /// one — is minimized.
    pub fn hide_minimize_all_siblings(&self) -> Result<()> {
        let hwnd = self.require_window()?;
        let pid = self.process_id();
        if pid == 0 {
            bail!("window {:#x} has no process id", hwnd.0 as usize);
        }
        let mut minimized = 0usize;
        for window in list_top_level_windows() {
            if window.process_id() != pid {
                continue;
            }
            if !window.is_visible() || window.is_minimized() {
                continue;
            }
            unsafe {
                let _ = ShowWindow(window.hwnd, SW_MINIMIZE);
            }
            minimized += 1;
        }
        tracing::debug!(
            "hide: minimized {minimized} top-level window(s) of pid {pid} (self {:#x})",
            hwnd.0 as usize
        );
        Ok(())
    }

    /// Toggles Loop-managed borderless fullscreen (docs/09 U-06).
    ///
    /// First call: saves `WINDOWPLACEMENT`, `GWL_STYLE`, `GWL_EXSTYLE` and the
    /// topmost flag, restores a minimized/maximized window, strips the frame
    /// decorations, adds `WS_POPUP`, and covers the current monitor's full
    /// `rcMonitor` rect as `HWND_TOPMOST` with
    /// `SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_SHOWWINDOW`.
    ///
    /// Second call: restores the original style, exStyle, topmost flag and
    /// placement (including the maximized state) exactly.
    pub fn toggle_fullscreen_borderless(&self) -> Result<()> {
        let hwnd = self.require_window()?;
        let key = hwnd_key(hwnd);
        let mut states = lock_fullscreen_states();

        if let Some(saved) = states.remove(&key) {
            drop(states);
            self.restore_borderless_fullscreen(hwnd, saved)?;
            tracing::debug!(
                "fullscreen: restored window {:#x} (topmost={})",
                key as usize,
                saved.topmost
            );
            return Ok(());
        }

        let saved = self.capture_fullscreen_state(hwnd)?;
        drop(states);
        self.enter_borderless_fullscreen(hwnd, saved)?;
        lock_fullscreen_states().insert(key, saved);
        tracing::debug!(
            "fullscreen: entered borderless fullscreen for window {:#x} (was topmost={})",
            key as usize,
            saved.topmost
        );
        Ok(())
    }

    /// Captures placement/style/exStyle/topmost before entering fullscreen.
    fn capture_fullscreen_state(&self, hwnd: HWND) -> Result<SavedFullscreenState> {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe {
            GetWindowPlacement(hwnd, &mut placement)
                .map_err(|err| anyhow!("GetWindowPlacement failed: {err}"))?;
        }
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let topmost = (ex_style as u32 & WS_EX_TOPMOST.0) != 0;
        Ok(SavedFullscreenState {
            placement,
            style,
            ex_style,
            topmost,
        })
    }

    /// Enters borderless fullscreen using a previously captured state.
    fn enter_borderless_fullscreen(&self, hwnd: HWND, saved: SavedFullscreenState) -> Result<()> {
        let monitor = monitor_from_window(hwnd)
            .ok_or_else(|| anyhow!("no monitor found for window {:#x}", hwnd_key(hwnd) as usize))?;
        let target = monitor.frame;
        let x = coord_to_i32(target.min_x(), "monitor x")?;
        let y = coord_to_i32(target.min_y(), "monitor y")?;
        let cx = size_to_i32(target.size.width, "monitor width")?;
        let cy = size_to_i32(target.size.height, "monitor height")?;

        unsafe {
            if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let new_style =
                ((saved.style as u32) & !FULLSCREEN_STRIP_STYLE) | WS_POPUP.0 | WS_VISIBLE.0;
            let new_ex_style = (saved.ex_style as u32) & !FULLSCREEN_STRIP_EX_STYLE;
            SetWindowLongPtrW(hwnd, GWL_STYLE, new_style as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex_style as isize);
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                cx,
                cy,
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .map_err(|err| anyhow!("SetWindowPos(fullscreen) failed: {err}"))?;
        }
        Ok(())
    }

    /// Restores style/exStyle/topmost/placement captured before fullscreen.
    fn restore_borderless_fullscreen(&self, hwnd: HWND, saved: SavedFullscreenState) -> Result<()> {
        let insert_after = if saved.topmost {
            Some(HWND_TOPMOST)
        } else {
            Some(HWND_NOTOPMOST)
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, saved.style);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, saved.ex_style);
            SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .map_err(|err| anyhow!("SetWindowPos(restore z-order) failed: {err}"))?;
            SetWindowPlacement(hwnd, &saved.placement)
                .map_err(|err| anyhow!("SetWindowPlacement(restore) failed: {err}"))?;
        }
        Ok(())
    }

    /// Forces the window to the foreground (docs/04 §13 item 13).
    ///
    /// Restores a minimized window asynchronously, attaches the current thread
    /// input to the foreground and target threads, brings the window to the
    /// top, calls `SetForegroundWindow` + `SetFocus`, then detaches.
    pub fn focus(&self) -> Result<()> {
        let hwnd = self.require_window()?;
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
            if GetForegroundWindow() == hwnd {
                let _ = BringWindowToTop(hwnd);
                return Ok(());
            }

            let current_tid = GetCurrentThreadId();
            let foreground = GetForegroundWindow();
            let foreground_tid = if foreground.is_invalid() {
                0
            } else {
                GetWindowThreadProcessId(foreground, None)
            };
            let target_tid = GetWindowThreadProcessId(hwnd, None);

            let mut attached_foreground = false;
            if foreground_tid != 0 && foreground_tid != current_tid {
                attached_foreground =
                    AttachThreadInput(current_tid, foreground_tid, true).as_bool();
            }
            let mut attached_target = false;
            if target_tid != 0 && target_tid != current_tid && target_tid != foreground_tid {
                attached_target = AttachThreadInput(current_tid, target_tid, true).as_bool();
            }

            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));

            if attached_target {
                let _ = AttachThreadInput(current_tid, target_tid, false);
            }
            if attached_foreground {
                let _ = AttachThreadInput(current_tid, foreground_tid, false);
            }

            if GetForegroundWindow() != hwnd {
                let fg = GetForegroundWindow();
                bail!(
                    "failed to bring window {:#x} to the foreground (foreground is {:#x})",
                    hwnd_key(hwnd) as usize,
                    fg.0 as usize
                );
            }
        }
        Ok(())
    }
}

/// Utility helpers owned by `loop-win` and used by the daemon.
pub mod utils {
    /// Protocol window id ↔ HWND mapping (docs/02 §5.5).
    pub mod window_registry {
        use std::collections::HashMap;
        use std::sync::{Mutex, MutexGuard};

        use windows::Win32::Foundation::HWND;

        fn hwnd_key(hwnd: HWND) -> isize {
            hwnd.0 as isize
        }

        fn hwnd_from_key(key: isize) -> HWND {
            HWND(key as *mut core::ffi::c_void)
        }

        #[derive(Debug, Default)]
        struct Inner {
            next_id: u32,
            by_hwnd: HashMap<isize, u32>,
            by_id: HashMap<u32, isize>,
        }

        /// Stable `u32` window ids for the automation protocol.
        ///
        /// Ids start at 1 and strictly increase; an id is never reused even
        /// after the window is destroyed. Thread-safe (`&self` methods).
        #[derive(Debug, Default)]
        pub struct WindowRegistry {
            inner: Mutex<Inner>,
        }

        impl WindowRegistry {
            /// Creates an empty registry.
            pub fn new() -> Self {
                Self::default()
            }

            fn lock(&self) -> MutexGuard<'_, Inner> {
                match self.inner.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                }
            }

            /// Returns the stable id for `hwnd`, allocating the next unused id
            /// on first sight. Returns `0` for an invalid (null) handle.
            pub fn id_of(&self, hwnd: HWND) -> u32 {
                if hwnd.is_invalid() {
                    return 0;
                }
                let key = hwnd_key(hwnd);
                let mut inner = self.lock();
                if let Some(id) = inner.by_hwnd.get(&key) {
                    return *id;
                }
                let mut id = inner.next_id.saturating_add(1);
                while inner.by_id.contains_key(&id) && id < u32::MAX {
                    id += 1;
                }
                inner.next_id = id;
                inner.by_hwnd.insert(key, id);
                inner.by_id.insert(id, key);
                id
            }

            /// Returns the live HWND mapped to `id`, if any.
            pub fn hwnd_of(&self, id: u32) -> Option<HWND> {
                let inner = self.lock();
                inner.by_id.get(&id).map(|key| hwnd_from_key(*key))
            }

            /// Removes the mappings for a destroyed window. The id is retired
            /// and never handed out again. Also drops any Loop borderless
            /// fullscreen state saved for the handle (docs/09 U-06).
            pub fn on_destroyed(&self, hwnd: HWND) {
                if hwnd.is_invalid() {
                    return;
                }
                let key = hwnd_key(hwnd);
                {
                    let mut inner = self.lock();
                    if let Some(id) = inner.by_hwnd.remove(&key) {
                        inner.by_id.remove(&id);
                    }
                }
                super::super::clear_fullscreen_state(hwnd);
            }

            /// Number of live window mappings.
            pub fn len(&self) -> usize {
                self.lock().by_hwnd.len()
            }

            /// Whether the registry has no mappings.
            pub fn is_empty(&self) -> bool {
                self.len() == 0
            }

            /// Whether `id` is currently mapped.
            pub fn contains(&self, id: u32) -> bool {
                self.lock().by_id.contains_key(&id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn frame_insets_roundtrip() {
        // Typical Win10/11 shadow: visible frame inset by 7 px left/right/bottom, 0 top.
        let window = r(93.0, 100.0, 814.0, 607.0);
        let visible = r(100.0, 100.0, 800.0, 600.0);
        let insets = FrameInsets::from_rects(window, visible);
        assert_eq!(
            insets,
            FrameInsets {
                left: 7.0,
                top: 0.0,
                right: 7.0,
                bottom: 7.0,
            }
        );
        let target = insets.to_window_rect(r(0.0, 0.0, 960.0, 1080.0));
        assert_eq!(target, r(-7.0, 0.0, 974.0, 1087.0));
    }

    #[test]
    fn frame_insets_clamped() {
        let window = r(0.0, 0.0, 100.0, 100.0);
        let visible = r(500.0, 500.0, 10.0, 10.0);
        let insets = FrameInsets::from_rects(window, visible);
        assert_eq!(insets.left, MAX_FRAME_INSET);
        assert_eq!(insets.top, MAX_FRAME_INSET);
        // right/bottom would be negative -> 0
        assert_eq!(insets.right, 0.0);
        assert_eq!(insets.bottom, 0.0);
    }

    #[test]
    fn registry_allocates_monotonic_ids_and_retires_them() {
        let a = HWND(std::ptr::without_provenance_mut::<c_void>(1));
        let b = HWND(std::ptr::without_provenance_mut::<c_void>(2));
        let reg = utils::window_registry::WindowRegistry::new();
        assert!(reg.is_empty());
        assert_eq!(reg.id_of(HWND::default()), 0);
        assert_eq!(reg.id_of(a), 1);
        assert_eq!(reg.id_of(b), 2);
        assert_eq!(reg.id_of(a), 1);
        assert_eq!(reg.hwnd_of(1), Some(a));
        assert_eq!(reg.hwnd_of(2), Some(b));
        assert_eq!(reg.hwnd_of(3), None);
        assert_eq!(reg.len(), 2);
        assert!(reg.contains(1));

        reg.on_destroyed(a);
        assert_eq!(reg.hwnd_of(1), None);
        assert!(!reg.contains(1));
        assert_eq!(reg.id_of(a), 3, "ids are never reused");
        assert_eq!(reg.hwnd_of(3), Some(a));
    }
}
