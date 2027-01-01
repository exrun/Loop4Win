//! M2-12 demo: shows a preview frame + placeholder radial ring for `--seconds N`
//! (default 2) and proves the overlay windows are click-through and do not
//! steal focus (foreground window handle unchanged).

use std::sync::mpsc::channel;
use std::time::Duration;

use loop_core::action::WindowAction;
use loop_core::direction::WindowDirection;
use loop_core::geom::{Point, Rect};
use loop_win::overlay::{
    OVERLAY_CLASS_NAME, OVERLAY_EX_STYLE_BITS, OverlayMsg, PreviewState, RadialState,
    StyleSnapshot, spawn_overlay_thread,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};
use windows::core::{PCWSTR, w};

fn parse_seconds() -> f64 {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--seconds" {
            let value = args.next().unwrap_or_default();
            if let Ok(parsed) = value.parse::<f64>() {
                return parsed.clamp(0.1, 600.0);
            }
        }
    }
    2.0
}

fn main() {
    let seconds = parse_seconds();
    let (tx, rx) = channel();
    let thread = spawn_overlay_thread(rx);

    let foreground_before = unsafe { GetForegroundWindow() };

    // Preview frame around the middle of the desktop + placeholder radial ring
    // centered on the same frame.
    let frame = Rect::new(360.0, 240.0, 640.0, 420.0);
    let preview = PreviewState::new(frame);
    let center = frame.center();
    let actions = [
        WindowAction::new(WindowDirection::TopHalf),
        WindowAction::new(WindowDirection::RightHalf),
        WindowAction::new(WindowDirection::BottomHalf),
        WindowAction::new(WindowDirection::LeftHalf),
        WindowAction::new(WindowDirection::Maximize),
    ];
    let radial = RadialState::from_actions(&actions, Some(1), Point::new(center.x, center.y));

    let _ = tx.send(OverlayMsg::SetStyle(StyleSnapshot::from_system()));
    let _ = tx.send(OverlayMsg::ShowPreview(preview));
    let _ = tx.send(OverlayMsg::ShowRadial(radial));

    // Give the overlay thread time to create and present both windows.
    std::thread::sleep(Duration::from_millis(400));

    let foreground_after = unsafe { GetForegroundWindow() };

    println!("overlay example: preview frame + placeholder radial ring for {seconds:.1} s");
    println!("foreground before = 0x{:X}", foreground_before.0 as usize);
    println!("foreground after  = 0x{:X}", foreground_after.0 as usize);
    println!(
        "foreground unchanged (no focus steal) = {}",
        foreground_before == foreground_after
    );

    match unsafe { FindWindowW(w!("LoopOverlay"), PCWSTR::null()) } {
        Ok(hwnd) => {
            let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
            println!("{OVERLAY_CLASS_NAME} hwnd = 0x{:X}", hwnd.0 as usize);
            println!("extended style = 0x{ex_style:08X} (expected 0x{OVERLAY_EX_STYLE_BITS:08X})");
            println!("WS_EX_LAYERED      = {}", ex_style & WS_EX_LAYERED.0 != 0);
            println!(
                "WS_EX_TRANSPARENT  = {} (click-through)",
                ex_style & WS_EX_TRANSPARENT.0 != 0
            );
            println!(
                "WS_EX_TOOLWINDOW   = {}",
                ex_style & WS_EX_TOOLWINDOW.0 != 0
            );
            println!(
                "WS_EX_NOACTIVATE   = {}",
                ex_style & WS_EX_NOACTIVATE.0 != 0
            );
            println!("WS_EX_TOPMOST      = {}", ex_style & WS_EX_TOPMOST.0 != 0);
        }
        Err(_) => {
            println!("{OVERLAY_CLASS_NAME} window not found (overlay may have failed to start)")
        }
    }

    std::thread::sleep(Duration::from_secs_f64(seconds));

    let _ = tx.send(OverlayMsg::HideAll);
    drop(tx);
    let _ = thread.join();
    println!("overlay hidden, overlay thread joined");
    println!("overlay example done, exit 0");
}
