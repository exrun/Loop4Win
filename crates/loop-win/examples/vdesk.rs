//! Example: virtual desktop switching (`loop_win::vdesk`, `docs/09` U-07).
//!
//! Usage: `cargo run -p loop-win --example vdesk -- [--next|--prev]`
//!
//! * `--next`: switch to the next virtual desktop (`Win+Ctrl+→`) once, then exit 0.
//! * `--prev`: switch to the previous virtual desktop (`Win+Ctrl+←`) once, then exit 0.
//! * no arguments (or `--help`): print usage and exit 0 without switching.

use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};

use loop_win::vdesk::{
    ENUM_UNAVAILABLE_MSG, VDeskError, move_window_to_desktop, switch_to_desktop,
    switch_to_desktop_next, switch_to_desktop_prev,
};

const USAGE: &str = "\
usage: vdesk [--next|--prev]

  --next   switch to the next virtual desktop (SendInput Win+Ctrl+Right)
  --prev   switch to the previous virtual desktop (SendInput Win+Ctrl+Left)
  (no args) print this usage and exit without switching";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let action = args.first().map(String::as_str);
    match action {
        Some("--next") => {
            switch_to_desktop_next()?;
            thread::sleep(Duration::from_millis(150));
            println!("vdesk: sent Win+Ctrl+Right (switch to next virtual desktop)");
        }
        Some("--prev") => {
            switch_to_desktop_prev()?;
            thread::sleep(Duration::from_millis(150));
            println!("vdesk: sent Win+Ctrl+Left (switch to previous virtual desktop)");
        }
        None | Some("--help") | Some("-h") => {
            println!("{USAGE}");
            // Also demonstrate the documented P1 degradation path (no side effects).
            match switch_to_desktop(2) {
                Err(VDeskError::Unsupported(message)) => {
                    println!("vdesk: switch_to_desktop(2) -> unsupported: {message}");
                    debug_assert_eq!(message, ENUM_UNAVAILABLE_MSG);
                }
                other => println!("vdesk: switch_to_desktop(2) -> {other:?}"),
            }
            match move_window_to_desktop(windows::Win32::Foundation::HWND(std::ptr::null_mut()), 2)
            {
                Err(VDeskError::Failed(message)) => {
                    println!("vdesk: move_window_to_desktop(null, 2) -> failed: {message}");
                }
                other => println!("vdesk: move_window_to_desktop(null, 2) -> {other:?}"),
            }
        }
        Some(other) => bail!("unknown argument: {other}\n\n{USAGE}"),
    }
    Ok(())
}
