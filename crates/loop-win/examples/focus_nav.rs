//! Prints directional focus-navigation candidates and the next stacked window
//! for the current foreground window (docs/07 M2-5).
//!
//! Usage: `cargo run -p loop-win --example focus_nav`
//! Open at least two top-level windows (e.g. two Notepad instances) first.

use std::process::ExitCode;

use loop_core::direction::NavDirection;
use loop_win::focus_nav::{directional_window, next_stacked_window};
use loop_win::win::visible_frame;
use loop_win::window_list::{foreground_window, list_top_level_windows};

fn main() -> ExitCode {
    let windows = list_top_level_windows();
    println!("top-level windows ({}):", windows.len());
    for window in &windows {
        let frame = match visible_frame(window.hwnd) {
            Ok(rect) => format!(
                "({:.0}, {:.0}, {:.0}x{:.0})",
                rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
            ),
            Err(err) => format!("<frame error: {err}>"),
        };
        println!(
            "  hwnd=0x{:x} pid={} title={:?} frame={}",
            window.hwnd.0 as usize,
            window.process_id(),
            window.title(),
            frame
        );
    }

    let foreground = foreground_window();
    match foreground {
        Some(window) => println!(
            "foreground: hwnd=0x{:x} title={:?}",
            window.hwnd.0 as usize,
            window.title()
        ),
        None => println!("foreground: <none; navigating from monitor center>"),
    }

    for direction in [
        NavDirection::Left,
        NavDirection::Right,
        NavDirection::Top,
        NavDirection::Bottom,
    ] {
        match directional_window(foreground, direction, &windows) {
            Some(window) => println!(
                "  {:<6} -> hwnd=0x{:x} title={:?}",
                format!("{direction:?}"),
                window.hwnd.0 as usize,
                window.title()
            ),
            None => println!("  {:<6} -> <none>", format!("{direction:?}")),
        }
    }

    match next_stacked_window(foreground, &windows) {
        Some(window) => println!(
            "next stacked -> hwnd=0x{:x} title={:?}",
            window.hwnd.0 as usize,
            window.title()
        ),
        None => println!("next stacked -> <none>"),
    }

    ExitCode::SUCCESS
}
