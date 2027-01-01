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
