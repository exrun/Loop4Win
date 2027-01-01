//! Example: out-of-context WinEvent hooks (`loop_win::winevent`).
//!
//! Installs the `DESTROY` / `FOREGROUND` / `MOVESIZESTART` / `MOVESIZEEND` hooks, prints
//! incoming events and creates + destroys a hidden probe window so an `EVENT_OBJECT_DESTROY`
//! for the probe is always observed without user interaction.
//!
//! Run: `cargo run -p loop-win --example winevent -- --seconds 2`

use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use loop_win::winevent::{WinEvent, WinEventHook};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WINDOW_EX_STYLE, WNDCLASSW,
    WS_OVERLAPPED,
};
use windows::core::w;

fn parse_seconds() -> Result<u64> {
    let mut seconds = 2u64;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seconds" => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--seconds requires a value"))?;
                seconds = value.parse()?;
            }
            other => bail!("unknown argument: {other} (usage: winevent [--seconds N])"),
        }
    }
    Ok(seconds)
}

/// Window procedure for the probe window: forwards everything to `DefWindowProcW`.
unsafe extern "system" fn probe_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwards the message untouched to the default window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Creates a hidden top-level probe window (never shown) whose destruction raises
/// `EVENT_OBJECT_DESTROY`.
fn create_probe_window() -> Result<HWND> {
    // SAFETY: plain Win32 window creation with a static window procedure.
    unsafe {
        let hmodule = GetModuleHandleW(None)?;
        let hinstance: HINSTANCE = hmodule.into();
        let class_name = w!("LoopWinEventProbe");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(probe_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("Loop WinEvent probe"),
            WS_OVERLAPPED,
            0,
            0,
            200,
            100,
            None,
            None,
            Some(hinstance),
            None,
        )?;
        Ok(hwnd)
    }
}

fn destroy_probe_window(hwnd: HWND) -> Result<()> {
    // SAFETY: `hwnd` was created by `create_probe_window` in this process.
    unsafe {
        DestroyWindow(hwnd)?;
    }
    Ok(())
}

fn describe(event: WinEvent) -> String {
    match event {
        WinEvent::Destroy { hwnd } => format!("destroy hwnd=0x{:X}", hwnd.0 as usize),
        WinEvent::Foreground { hwnd } => format!("foreground hwnd=0x{:X}", hwnd.0 as usize),
        WinEvent::MoveSizeStart { hwnd } => format!("movesizestart hwnd=0x{:X}", hwnd.0 as usize),
        WinEvent::MoveSizeEnd { hwnd } => format!("movesizeend hwnd=0x{:X}", hwnd.0 as usize),
    }
}

fn main() -> Result<()> {
    let seconds = parse_seconds()?;

    let (tx, rx) = mpsc::channel::<WinEvent>();
    let hook = WinEventHook::spawn(move |event| {
        let _ = tx.send(event);
    })?;
    println!(
        "winevent hooks installed on thread {} (DESTROY/FOREGROUND/MOVESIZESTART/MOVESIZEEND, WINEVENT_OUTOFCONTEXT); recording for {seconds}s",
        hook.thread_id()
    );

    let start = Instant::now();
    let deadline = start + Duration::from_secs(seconds);
    let create_at = start + Duration::from_millis(150);
    let destroy_at = start + Duration::from_millis(450);
    let mut probe: Option<HWND> = None;
    let mut probe_destroyed = false;

    let mut foreground = 0u64;
    let mut destroys = 0u64;
    let mut movesize = 0u64;
    let mut probe_destroy_seen = false;

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if probe.is_none() && now >= create_at {
            let hwnd = create_probe_window()?;
            println!(
                "-- created hidden probe window hwnd=0x{:X} --",
                hwnd.0 as usize
            );
            probe = Some(hwnd);
            continue;
        }
        if let Some(hwnd) = probe {
            if !probe_destroyed && now >= destroy_at {
                destroy_probe_window(hwnd)?;
                probe_destroyed = true;
                println!("-- destroyed probe window hwnd=0x{:X} --", hwnd.0 as usize);
                continue;
            }
        }
        let next_wake = if probe.is_none() {
            deadline.min(create_at)
        } else if !probe_destroyed {
            deadline.min(destroy_at)
        } else {
            deadline
        };
        let wait = next_wake.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(event) => {
                println!("event: {}", describe(event));
                match event {
                    WinEvent::Destroy { hwnd } => {
                        destroys += 1;
                        if probe == Some(hwnd) {
                            probe_destroy_seen = true;
                        }
                    }
                    WinEvent::Foreground { .. } => foreground += 1,
                    WinEvent::MoveSizeStart { .. } | WinEvent::MoveSizeEnd { .. } => movesize += 1,
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    // Clean up the probe window if the recording window ended before its destroy step.
    if let Some(hwnd) = probe {
        if !probe_destroyed {
            let _ = destroy_probe_window(hwnd);
        }
    }

    let stats = hook.stats();
    hook.stop();
    println!(
        "summary: foreground={foreground} destroy={destroys} movesize={movesize} probe_destroy_seen={probe_destroy_seen} delivered={} dropped={}",
        stats.delivered, stats.dropped
    );
    Ok(())
}
