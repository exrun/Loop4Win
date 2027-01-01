//! Win32 platform layer: window/monitor enumeration, window operations,
//! input hooks, layered overlay windows, tray icon, named pipes and registry.

pub mod brand;
pub mod dpi;
pub mod focus_nav;
pub mod hooks;
pub mod ipc;
pub mod monitor;
pub mod overlay;
pub mod raw_input;
pub mod registry;
pub mod render_preview;
pub mod render_radial;
pub mod single_instance;
pub mod tray;
pub mod vdesk;
pub mod win;
pub mod win_ops;
pub mod window_list;
pub mod window_props;
pub mod winevent;

pub use dpi::enable_per_monitor_v2;
pub use hooks::{Decision, HookEvent, HookStats, InputHook, MouseButton};
pub use ipc::{
    IO_TIMEOUT, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, PIPE_NAME, PipeRequest, RESPONSE_TIMEOUT,
    send_request, send_request_to, spawn_pipe_server, spawn_pipe_server_named,
};
pub use monitor::{
    MonitorInfo, list_monitors, monitor_from_point, monitor_from_window, primary_monitor,
};
pub use overlay::{
    OverlayMsg, PreviewState, RadialSlot, RadialState, StyleSnapshot, spawn_overlay_thread,
};
pub use raw_input::{RawInputReport, RawInputTouchpad};
pub use registry::{
    accent_color_argb, apps_use_light_theme, client_area_animations_enabled, is_autostart_enabled,
    keyboard_is_altgr_layout, register_loop_url_scheme, set_autostart,
};
pub use win::{WinWindow, visible_frame, window_rect};
pub use window_list::{foreground_window, list_top_level_windows, window_at_point};
pub use winevent::{WinEvent, WinEventHook};

/// Shows a native error message box (used by the GUI-subsystem `Loop4Win.exe`
/// when startup fails, since stderr is not visible when double-clicked).
pub fn show_error_message(title: &str, message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::PCWSTR;

    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let title = wide(title);
    let message = wide(message);
    // SAFETY: both strings are NUL-terminated UTF-16 buffers alive for the call.
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Waits for the process with the given Windows PID to exit, up to
/// `timeout_ms`.
///
/// Returns `true` when the process has exited or no longer exists (Windows
/// reports `ERROR_INVALID_PARAMETER` / `ERROR_NOT_FOUND` from `OpenProcess`
/// for PIDs that are gone), and `false` on timeout or when the process cannot
/// be opened for any other reason (for example `ERROR_ACCESS_DENIED` for a
/// protected process).
pub fn wait_for_process_exit(pid: u32, timeout_ms: u32) -> bool {
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, ERROR_NOT_FOUND, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    // SAFETY: `OpenProcess` is a plain kernel32 call with no pointer arguments.
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) => handle,
        Err(error) => {
            // `Error::from_win32` encodes the raw Win32 code as
            // `0x8007_0000 | code`; the condition (low 16 bits) is the code.
            let code = (error.code().0 as u32) & 0xFFFF;
            return code == ERROR_INVALID_PARAMETER.0 || code == ERROR_NOT_FOUND.0;
        }
    };

    // SAFETY: `handle` is a valid process handle from `OpenProcess` with
    // SYNCHRONIZE access; `WaitForSingleObject` and `CloseHandle` do not take
    // ownership of it.
    let wait = unsafe { WaitForSingleObject(handle, timeout_ms) };
    // SAFETY: the handle is closed exactly once, after the wait.
    let _ = unsafe { CloseHandle(handle) };
    wait == WAIT_OBJECT_0
}

#[cfg(test)]
mod tests {
    use super::wait_for_process_exit;

    #[test]
    fn nonexistent_pid_counts_as_exited() {
        // 0xFFFF_FFFE is not a valid PID; OpenProcess rejects it, which we
        // treat as "the process no longer exists".
        assert!(wait_for_process_exit(0xFFFF_FFFE, 0));
    }

    #[test]
    fn live_process_times_out() {
        // Our own process is alive, so a zero timeout must report a timeout.
        assert!(!wait_for_process_exit(std::process::id(), 0));
    }
}
