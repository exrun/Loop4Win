//! Prints every display monitor (id/name/frame/work area/primary/dpi).
//!
//! Run with: `cargo run -p loop-win --example monitors`

use loop_win::dpi::enable_per_monitor_v2;
use loop_win::monitor::{MonitorInfo, list_monitors, primary_monitor};

fn format_monitor(monitor: &MonitorInfo) -> String {
    format!(
        "id={} name={} frame=({:.0},{:.0} {:.0}x{:.0}) work_area=({:.0},{:.0} {:.0}x{:.0}) main={} dpi={} scale={:.0}%",
        monitor.id,
        monitor.name,
        monitor.frame.origin.x,
        monitor.frame.origin.y,
        monitor.frame.size.width,
        monitor.frame.size.height,
        monitor.work_area.origin.x,
        monitor.work_area.origin.y,
        monitor.work_area.size.width,
        monitor.work_area.size.height,
        monitor.is_main,
        monitor.dpi,
        f64::from(monitor.dpi) / 96.0 * 100.0,
    )
}

fn main() {
    // Must run before any monitor/coordinate API (docs/02 §7.1).
    enable_per_monitor_v2();

    let monitors = list_monitors();
    println!("monitor_count={}", monitors.len());
    for monitor in &monitors {
        println!("{}", format_monitor(monitor));
    }

    let primary = primary_monitor();
    println!("primary: {}", format_monitor(&primary));
}
