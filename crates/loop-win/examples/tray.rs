//! M2-9 demo: adds a tray icon, waits `--seconds N` (default 2), removes the
//! icon and exits 0.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use loop_win::tray::{TrayHandle, TrayMenuEvent};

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
    let left_clicks = Arc::new(AtomicBool::new(false));
    let left_clicks_cb = Arc::clone(&left_clicks);

    let handle = match TrayHandle::spawn(
        move || {
            left_clicks_cb.store(true, Ordering::SeqCst);
            println!("tray: left click");
        },
        |event| match event {
            TrayMenuEvent::Settings => println!("tray: menu event Settings"),
            TrayMenuEvent::Pause => println!("tray: menu event Pause"),
            TrayMenuEvent::Resume => println!("tray: menu event Resume"),
            TrayMenuEvent::ReloadConfig => println!("tray: menu event ReloadConfig"),
            TrayMenuEvent::OpenConfigFolder => println!("tray: menu event OpenConfigFolder"),
            TrayMenuEvent::Exit => println!("tray: menu event Exit"),
        },
    ) {
        Ok(handle) => handle,
        Err(error) => {
            eprintln!("tray example failed: {error:#}");
            std::process::exit(1);
        }
    };

    println!("tray icon added (hwnd = 0x{:X})", handle.hwnd() as usize);
    std::thread::sleep(Duration::from_secs_f64(seconds));
    handle.shutdown();
    println!(
        "tray icon removed (left click received: {})",
        left_clicks.load(Ordering::SeqCst)
    );
    println!("tray example done, exit 0");
}
