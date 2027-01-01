#![cfg_attr(not(test), windows_subsystem = "windows")]

//! `Loop4WinSetup.exe`: single-file per-user installer for Loop4Win.
//!
//! The GUI installs the embedded payload into `%LOCALAPPDATA%\Programs\Loop4Win`
//! for the current user (no administrator rights), keeps configuration and
//! state in `%APPDATA%\Loop4Win` and registers the Start Menu shortcut, `loop://`
//! protocol, user PATH entry and uninstall entry per the chosen options.

mod fonts;
mod install;
mod ui;

use eframe::egui;

include!(concat!(env!("OUT_DIR"), "/payload.rs"));

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(ui::WINDOW_TITLE)
            .with_inner_size([600.0, 660.0])
            .with_min_inner_size([540.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        ui::WINDOW_TITLE,
        options,
        Box::new(|cc| {
            let _ = fonts::install(&cc.egui_ctx);
            ui::apply_style(&cc.egui_ctx);
            Ok(Box::new(ui::SetupApp::new(
                PAYLOAD_AVAILABLE,
                PAYLOAD_FILES,
            )))
        }),
    )
}
