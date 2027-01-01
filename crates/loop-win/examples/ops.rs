//! Manual test driver for `WinWindow` operations (docs/07 M2-4).
//!
//! Usage:
//!   cargo run -p loop-win --example ops -- --list
//!   cargo run -p loop-win --example ops -- <hwnd> <action>
//!
//! Actions: `leftHalf`, `maximize`, `minimize`, `restore`, `fullscreen`,
//! `focus`, `hide`, `close`, `info`.
//!
//! With no arguments (or `--list`) the usage text and the current top-level
//! windows (hwnd + title) are printed so a window handle can be picked.

use std::ffi::c_void;
use std::mem::size_of;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use loop_core::geom::Rect;
use loop_win::monitor::monitor_from_window;
use loop_win::win::{WinWindow, visible_frame, window_rect};
use loop_win::win_ops::is_borderless_fullscreen;
use loop_win::window_list::list_top_level_windows;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetForegroundWindow, GetWindowLongPtrW, GetWindowPlacement, IsWindow,
    WINDOWPLACEMENT, WS_EX_TOPMOST,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<()> {
    match args {
        [] => {
            print_usage();
            Ok(())
        }
        [flag] if matches!(flag.as_str(), "--list" | "-l" | "--help" | "-h" | "help") => {
            print_usage();
            Ok(())
        }
        [raw, action] => {
            let window = parse_window(raw)?;
            match action.as_str() {
                "leftHalf" => action_left_half(&window),
                "maximize" => action_maximize(&window),
                "minimize" => action_minimize(&window),
                "restore" => action_restore(&window),
                "fullscreen" => action_fullscreen(&window),
                "focus" => action_focus(&window),
                "hide" => action_hide(&window),
                "close" => action_close(&window),
                "info" => {
                    print_info(&window);
                    Ok(())
                }
                other => {
                    print_usage();
                    bail!("unknown action {other:?}");
                }
            }
        }
        _ => {
            print_usage();
            bail!("expected <hwnd> <action>");
        }
    }
}

fn print_usage() {
    println!("usage: ops <hwnd> <action>");
    println!("       ops --list");
    println!(
        "actions: leftHalf | maximize | minimize | restore | fullscreen | focus | hide | close | info"
    );
    println!("hwnd may be decimal or 0x-prefixed hex; see the list below.");
    println!();
    print_windows();
}

fn print_windows() {
    let windows = list_top_level_windows();
    println!("top-level windows ({}):", windows.len());
    for window in &windows {
        let frame = match visible_frame(window.hwnd) {
            Ok(rect) => fmt_rect(rect),
            Err(err) => format!("<frame error: {err}>"),
        };
        println!(
            "  hwnd=0x{:x} pid={} visible={} title={:?} frame={}",
            window.hwnd.0 as usize,
            window.process_id(),
            window.is_visible(),
            window.title(),
            frame
        );
    }
}

fn print_info(window: &WinWindow) {
    let hwnd = window.hwnd;
    println!("hwnd: 0x{:x}", hwnd.0 as usize);
    println!("title: {:?}", window.title());
    println!("pid: {}", window.process_id());
    println!("minimized: {}", window.is_minimized());
    println!("maximized: {}", window.is_maximized());
    println!("fullscreen tracked: {}", is_borderless_fullscreen(hwnd));
    match snapshot(window) {
        Ok(snap) => println!("snapshot: {snap:?}"),
        Err(err) => println!("snapshot error: {err:#}"),
    }
}

fn parse_window(raw: &str) -> Result<WinWindow> {
    let trimmed = raw.trim();
    let parsed = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        usize::from_str_radix(hex, 16)
    } else {
        trimmed.parse::<usize>()
    }
    .map_err(|_| anyhow!("invalid hwnd {raw:?}"))?;
    if parsed == 0 {
        bail!("hwnd must be non-zero");
    }
    let hwnd = HWND(parsed as *mut c_void);
    let alive = unsafe { IsWindow(Some(hwnd)).as_bool() };
    if !alive {
        bail!("0x{parsed:x} is not a live window handle");
    }
    Ok(WinWindow { hwnd })
}

fn fmt_rect(rect: Rect) -> String {
    format!(
        "({:.0}, {:.0}, {:.0}x{:.0})",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
    )
}

#[derive(Debug)]
struct WindowSnapshot {
    style: u32,
    ex_style: u32,
    topmost: bool,
    window: Rect,
    visible: Rect,
    show_cmd: u32,
}

fn snapshot(window: &WinWindow) -> Result<WindowSnapshot> {
    let hwnd = window.hwnd;
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(hwnd, &mut placement) }
        .map_err(|err| anyhow!("GetWindowPlacement failed: {err}"))?;
    Ok(WindowSnapshot {
        style,
        ex_style,
        topmost: (ex_style & WS_EX_TOPMOST.0) != 0,
        window: window_rect(hwnd)?,
        visible: visible_frame(hwnd)?,
        show_cmd: placement.showCmd,
    })
}

fn action_left_half(window: &WinWindow) -> Result<()> {
    let monitor =
        monitor_from_window(window.hwnd).ok_or_else(|| anyhow!("no monitor for window"))?;
    let work = monitor.work_area;
    let target = Rect::new(
        work.min_x(),
        work.min_y(),
        work.size.width / 2.0,
        work.size.height,
    );
    let before_visible = visible_frame(window.hwnd)?;
    let before_window = window_rect(window.hwnd)?;
    println!(
        "monitor: frame={} work_area={} dpi={}",
        fmt_rect(monitor.frame),
        fmt_rect(work),
        monitor.dpi
    );
    println!(
        "before: visible={} window={} maximized={} minimized={}",
        fmt_rect(before_visible),
        fmt_rect(before_window),
        window.is_maximized(),
        window.is_minimized()
    );
    let actual = window.set_frame(target)?;
    let after_window = window_rect(window.hwnd)?;
    println!("target visible: {}", fmt_rect(target));
    println!(
        "after: visible={} window={} maximized={}",
        fmt_rect(actual),
        fmt_rect(after_window),
        window.is_maximized()
    );
    let dx = (actual.min_x() - target.min_x()).abs();
    let dy = (actual.min_y() - target.min_y()).abs();
    let dw = (actual.size.width - target.size.width).abs();
    let dh = (actual.size.height - target.size.height).abs();
    println!("delta vs target: dx={dx:.1} dy={dy:.1} dw={dw:.1} dh={dh:.1}");
    if dx <= 2.0 && dy <= 2.0 && dw <= 2.0 && dh <= 2.0 {
        println!("leftHalf: PASS");
        Ok(())
    } else {
        bail!("visible frame deviates from target by more than 2px");
    }
}

fn action_maximize(window: &WinWindow) -> Result<()> {
    println!(
        "before: maximized={} visible={}",
        window.is_maximized(),
        fmt_rect(visible_frame(window.hwnd)?)
    );
    window.maximize()?;
    thread::sleep(Duration::from_millis(250));
    let maximized = window.is_maximized();
    println!(
        "after: maximized={} visible={}",
        maximized,
        fmt_rect(visible_frame(window.hwnd)?)
    );
    if maximized {
        println!("maximize: PASS");
        Ok(())
    } else {
        bail!("window is not maximized after maximize()");
    }
}

fn action_minimize(window: &WinWindow) -> Result<()> {
    println!("before: minimized={}", window.is_minimized());
    window.minimize()?;
    thread::sleep(Duration::from_millis(150));
    let minimized = window.is_minimized();
    println!("after: minimized={minimized}");
    if minimized {
        Ok(())
    } else {
        bail!("window is not minimized after minimize()");
    }
}

fn action_restore(window: &WinWindow) -> Result<()> {
    println!(
        "before: minimized={} maximized={}",
        window.is_minimized(),
        window.is_maximized()
    );
    window.restore()?;
    thread::sleep(Duration::from_millis(200));
    let minimized = window.is_minimized();
    let maximized = window.is_maximized();
    println!("after: minimized={minimized} maximized={maximized}");
    if minimized || maximized {
        bail!("window is still minimized/maximized after restore()");
    }
    println!("restore: PASS");
    Ok(())
}

fn action_fullscreen(window: &WinWindow) -> Result<()> {
    let before = snapshot(window)?;
    println!("before: {before:?}");
    window.toggle_fullscreen_borderless()?;
    let during = snapshot(window)?;
    let monitor = monitor_from_window(window.hwnd);
    println!(
        "monitor frame: {}",
        monitor
            .as_ref()
            .map_or_else(|| "<none>".to_string(), |m| fmt_rect(m.frame))
    );
    println!(
        "during: style={:#010x} exStyle={:#010x} topmost={} window={} visible={} tracked={}",
        during.style,
        during.ex_style,
        during.topmost,
        fmt_rect(during.window),
        fmt_rect(during.visible),
        is_borderless_fullscreen(window.hwnd)
    );
    let popup_style = (during.style & windows::Win32::UI::WindowsAndMessaging::WS_POPUP.0) != 0;
    let no_caption = (during.style & windows::Win32::UI::WindowsAndMessaging::WS_CAPTION.0) == 0;
    let topmost = during.topmost;
    let covers_monitor = monitor
        .as_ref()
        .is_some_and(|m| during.visible.approx_eq(&m.frame, 2.0));

    window.toggle_fullscreen_borderless()?;
    let after = snapshot(window)?;
    println!("after: {after:?}");
    let style_ok = before.style == after.style;
    let ex_style_ok = before.ex_style == after.ex_style;
    let topmost_ok = before.topmost == after.topmost;
    let window_rect_ok = before.window.approx_eq(&after.window, 2.0);
    let visible_rect_ok = before.visible.approx_eq(&after.visible, 2.0);
    let show_cmd_ok = before.show_cmd == after.show_cmd;
    let untracked = !is_borderless_fullscreen(window.hwnd);
    println!(
        "enter check: popup={popup_style} no_caption={no_caption} topmost={topmost} covers_monitor={covers_monitor}"
    );
    println!(
        "restore check: style={style_ok} exStyle={ex_style_ok} topmost={topmost_ok} window_rect={window_rect_ok} visible_rect={visible_rect_ok} showCmd={show_cmd_ok} tracked_removed={untracked}"
    );
    if style_ok
        && ex_style_ok
        && topmost_ok
        && window_rect_ok
        && visible_rect_ok
        && show_cmd_ok
        && untracked
        && popup_style
        && no_caption
        && topmost
    {
        println!("fullscreen toggle: PASS");
        Ok(())
    } else {
        bail!("fullscreen toggle did not restore the original state");
    }
}

fn action_focus(window: &WinWindow) -> Result<()> {
    let before = unsafe { GetForegroundWindow() };
    println!("foreground before: 0x{:x}", before.0 as usize);
    window.focus()?;
    thread::sleep(Duration::from_millis(100));
    let after = unsafe { GetForegroundWindow() };
    println!(
        "foreground after: 0x{:x} (target 0x{:x})",
        after.0 as usize, window.hwnd.0 as usize
    );
    if after == window.hwnd {
        println!("focus: PASS");
        Ok(())
    } else {
        bail!(
            "focus did not change the foreground window (still 0x{:x})",
            after.0 as usize
        )
    }
}

fn action_hide(window: &WinWindow) -> Result<()> {
    println!(
        "hide: minimizing all top-level windows of pid {}",
        window.process_id()
    );
    window.hide_minimize_all_siblings()?;
    thread::sleep(Duration::from_millis(150));
    println!("target minimized after hide: {}", window.is_minimized());
    Ok(())
}

fn action_close(window: &WinWindow) -> Result<()> {
    let hwnd = window.hwnd;
    window.close()?;
    for _ in 0..40 {
        thread::sleep(Duration::from_millis(50));
        let alive = unsafe { IsWindow(Some(hwnd)).as_bool() };
        if !alive {
            println!("closed: 0x{:x}", hwnd.0 as usize);
            return Ok(());
        }
    }
    bail!(
        "window 0x{:x} still alive 2s after WM_CLOSE",
        hwnd.0 as usize
    )
}
