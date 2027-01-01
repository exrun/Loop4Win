//! Lists every listable top-level window with its visible frame, window rect and the
//! `window_rect - visible_frame` delta (the invisible DWM border, ~7 px per side on
//! Windows 10/11).
//!
//! Run with: `cargo run -p loop-win --example list_windows`

use loop_win::dpi::enable_per_monitor_v2;
use loop_win::win::{visible_frame, window_rect};
use loop_win::window_list::list_top_level_windows;

fn main() {
    // Must run before any window/coordinate API (docs/02 §7.1).
    enable_per_monitor_v2();

    let windows = list_top_level_windows();
    println!("window_count={}", windows.len());
    for window in &windows {
        let title = window.title();
        let process_path = window
            .process_path()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "<unavailable>".to_owned());
        let visible = match visible_frame(window.hwnd) {
            Ok(rect) => format!(
                "({:.0},{:.0} {:.0}x{:.0})",
                rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
            ),
            Err(err) => format!("<error: {err}>"),
        };
        let windowbox = match window_rect(window.hwnd) {
            Ok(rect) => format!(
                "({:.0},{:.0} {:.0}x{:.0})",
                rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
            ),
            Err(err) => format!("<error: {err}>"),
        };
        let delta = match (visible_frame(window.hwnd), window_rect(window.hwnd)) {
            (Ok(visible), Ok(rect)) => format!(
                "dx={:.0} dy={:.0} dw={:.0} dh={:.0}",
                rect.origin.x - visible.origin.x,
                rect.origin.y - visible.origin.y,
                rect.size.width - visible.size.width,
                rect.size.height - visible.size.height,
            ),
            _ => "<unavailable>".to_owned(),
        };
        let corner_radius = window
            .corner_radius()
            .map(|radius| format!("{radius}px"))
            .unwrap_or_else(|| "n/a".to_owned());
        println!(
            "hwnd=0x{:x} id={} pid={} title=\"{}\" path=\"{}\" visible={} window={} delta=({}) minimized={} maximized={} resizable={} fullscreen={} corner_radius={}",
            window.hwnd.0 as usize,
            window.id(),
            window.process_id(),
            title,
            process_path,
            visible,
            windowbox,
            delta,
            window.is_minimized(),
            window.is_maximized(),
            window.is_resizable(),
            window.is_fullscreen(),
            corner_radius,
        );
    }
}
