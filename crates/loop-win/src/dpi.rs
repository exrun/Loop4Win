//! Process DPI awareness.
//!
//! **Call [`enable_per_monitor_v2`] first**, before any window, monitor or coordinate
//! API (docs/02 §7.1 step 1). Once a process has set its DPI awareness it cannot be
//! changed again, so the call is idempotent and may be issued from any entry point.

use std::sync::Once;

use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, PROCESS_PER_MONITOR_DPI_AWARE,
    SetProcessDpiAwareness, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;

/// Runs the awareness setup exactly once per process.
static DPI_AWARENESS: Once = Once::new();

/// Enables Per-Monitor-V2 DPI awareness for this process.
///
/// Order of attempts:
/// 1. `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`
///    (Windows 10 1703+).
/// 2. `SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE)` (Windows 8.1+, Shcore).
/// 3. `SetProcessDPIAware()` (Windows Vista+, system-aware fallback).
///
/// Failure of every step (e.g. the awareness was already set by a manifest or an
/// earlier call) is not fatal: all geometry then simply follows the process awareness
/// that is already in effect.
///
/// # When to call
/// Call this **before any other `loop-win` function** — in particular before creating
/// windows, enumerating monitors or converting coordinates.
pub fn enable_per_monitor_v2() {
    DPI_AWARENESS.call_once(|| {
        if let Err(err) =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        {
            tracing::debug!(
                "SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) failed: {err}; trying fallbacks"
            );
            if let Err(err) = unsafe { SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE) } {
                tracing::debug!(
                    "SetProcessDpiAwareness(PER_MONITOR_DPI_AWARE) failed: {err}; trying SetProcessDPIAware"
                );
                let _ = unsafe { SetProcessDPIAware() };
            }
        }
        tracing::debug!("DPI awareness configured (system dpi = {})", system_dpi());
    });
}

/// Returns the system DPI (`GetDpiForSystem`, 96 = 100% scaling). Useful for logging.
pub fn system_dpi() -> u32 {
    unsafe { GetDpiForSystem() }
}
