//! Example: low-level keyboard/mouse hook (`loop_win::hooks`).
//!
//! Installs `WH_KEYBOARD_LL` + `WH_MOUSE_LL`, prints keyboard events with
//! `scan` / `extended` / `injected`, mouse moves/buttons, then injects a `SendInput`
//! probe (two keys + a mouse move) so the log also shows `injected=true` events.
//!
//! Run: `cargo run -p loop-win --example hooks -- --seconds 2`

use std::mem::size_of;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use loop_win::hooks::{Decision, HookEvent, InputHook};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput, VIRTUAL_KEY,
    VK_F24, VK_RIGHT,
};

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
            other => bail!("unknown argument: {other} (usage: hooks [--seconds N])"),
        }
    }
    Ok(seconds)
}

fn key_input(vk: VIRTUAL_KEY, scan: u16, extended: bool, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn mouse_move_input(dx: i32, dy: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Injects a `SendInput` probe: `F24` down/up (non-extended), `Right` down/up (extended),
/// then a 20px right move and a 20px left move (cursor ends where it started).
fn inject_probe() -> Result<()> {
    let inputs = [
        key_input(VK_F24, 0x76, false, false),
        key_input(VK_F24, 0x76, false, true),
        key_input(VK_RIGHT, 0x4D, true, false),
        key_input(VK_RIGHT, 0x4D, true, true),
        mouse_move_input(20, 0),
        mouse_move_input(-20, 0),
    ];
    // SAFETY: `INPUT` is layout-compatible with Win32 `INPUT`.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        bail!("SendInput inserted {sent} of {} events", inputs.len());
    }
    Ok(())
}

fn print_event(event: &HookEvent) {
    match event {
        HookEvent::Key {
            down,
            vk,
            scan,
            extended,
            injected,
            repeat,
        } => {
            let state = if *down { "down" } else { "up" };
            println!(
                "key {state:<4} vk=0x{vk:02X} scan={scan} extended={extended} injected={injected} repeat={repeat}"
            );
        }
        HookEvent::MouseMove { pt, injected } => {
            println!(
                "mouse move pt=({:.0},{:.0}) injected={injected}",
                pt.x, pt.y
            );
        }
        HookEvent::MouseButton {
            down,
            button,
            pt,
            injected,
        } => {
            let state = if *down { "down" } else { "up" };
            println!(
                "mouse button {state:<4} button={button:?} pt=({:.0},{:.0}) injected={injected}",
                pt.x, pt.y
            );
        }
    }
}

fn main() -> Result<()> {
    let seconds = parse_seconds()?;

    let (tx, rx) = mpsc::channel::<HookEvent>();
    let hook = InputHook::spawn(
        move |event| {
            let _ = tx.send(*event);
            Decision::Pass
        },
        |_| false,
    )?;
    println!(
        "input hooks installed on thread {} (WH_KEYBOARD_LL + WH_MOUSE_LL); recording for {seconds}s",
        hook.thread_id()
    );

    let start = Instant::now();
    let deadline = start + Duration::from_secs(seconds);
    let probe_at = start + Duration::from_millis(200);
    let mut probe_sent = false;

    let mut key_events = 0u64;
    let mut injected_keys = 0u64;
    let mut mouse_moves = 0u64;
    let mut injected_moves = 0u64;
    let mut mouse_buttons = 0u64;
    let mut last_key: Option<(u16, u16, bool, bool)> = None;

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if !probe_sent && now >= probe_at {
            inject_probe()?;
            probe_sent = true;
            println!("-- SendInput probe sent: injected key events + mouse move follow --");
            continue;
        }
        let next_wake = if probe_sent {
            deadline
        } else {
            deadline.min(probe_at)
        };
        let wait = next_wake.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(event) => {
                print_event(&event);
                match event {
                    HookEvent::Key {
                        vk,
                        scan,
                        extended,
                        injected,
                        ..
                    } => {
                        key_events += 1;
                        if injected {
                            injected_keys += 1;
                        }
                        last_key = Some((vk, scan, extended, injected));
                    }
                    HookEvent::MouseMove { injected, .. } => {
                        mouse_moves += 1;
                        if injected {
                            injected_moves += 1;
                        }
                    }
                    HookEvent::MouseButton { .. } => mouse_buttons += 1,
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    let stats = hook.stats();
    hook.stop();

    match last_key {
        Some((vk, scan, extended, injected)) => println!(
            "summary: key_events={key_events} (injected={injected_keys}) mouse_moves={mouse_moves} (injected={injected_moves}) mouse_buttons={mouse_buttons} last_key vk=0x{vk:02X} scan={scan} extended={extended} injected={injected}"
        ),
        None => println!(
            "summary: key_events={key_events} mouse_moves={mouse_moves} mouse_buttons={mouse_buttons} last_key scan=0 extended=false injected=false"
        ),
    }
    println!(
        "stats: heartbeat={} handled={} dropped={} swallowed={}",
        stats.heartbeat, stats.handled, stats.dropped, stats.swallowed
    );
    Ok(())
}
