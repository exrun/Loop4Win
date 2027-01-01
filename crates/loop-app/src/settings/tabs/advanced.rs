//! Advanced tab (docs/09 U-12, docs/05 §9.9): rarely used switches and numbers.

use crate::i18n::t;
use crate::settings::tabs::{TabContext, combo_row, slider};
use crate::settings::widgets::{card_titled, note_line, row_toggle};
use eframe::egui;
use loop_core::config::{ScreenOrder, Settings};

/// Draws the Advanced page.
pub fn ui(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let settings: &mut Settings = cx.settings;
    let mut changed = false;

    changed |= card_titled(ui, &t("General"), None, |ui| {
        let mut card_changed = false;
        card_changed |= row_toggle(
            ui,
            &mut settings.animate_window_resizes,
            &t("Animate window resizing"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.right_drag_gesture,
            &t("Right-drag radial gesture (hold the right button, drag 16 px)"),
        );
        note_line(
            ui,
            &t(
                "Off: the right mouse button is never hooked. A shorter right click always \
                 passes through to the app.",
            ),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.disable_cursor_interaction,
            &t("Hide the cursor while Loop is open"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.ignore_fullscreen,
            &t("Ignore full-screen windows"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.hide_on_no_selection_for_keybinds,
            &t("Hide the radial menu when a keybind selects nothing"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.hide_on_no_selection_for_gestures,
            &t("Hide the radial menu when a gesture selects nothing"),
        );
        card_changed |= combo_row(
            ui,
            "advanced-screen-order",
            "Next/previous screen order",
            &mut settings.screen_order,
            &[
                (ScreenOrder::ZShaped, ScreenOrder::ZShaped.display_name()),
                (
                    ScreenOrder::Clockwise,
                    ScreenOrder::Clockwise.display_name(),
                ),
            ],
        );
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Window"), None, |ui| {
        let mut card_changed = false;
        card_changed |= slider(
            ui,
            "Size increment",
            &mut settings.size_increment,
            5.0..=50.0,
            " pt",
        );
        card_changed |= slider(
            ui,
            "Close Loop after",
            &mut settings.trigger_key_timeout,
            0.0..=5.0,
            " s",
        );
        note_line(
            ui,
            &t("A timeout of 0 keeps Loop open until the trigger key is released."),
        );
        card_changed |= slider(
            ui,
            "Drag snap distance",
            &mut settings.snap_threshold,
            0.0..=20.0,
            " pt",
        );
        card_changed |= slider(
            ui,
            "Gesture title bar height",
            &mut settings.gesture_titlebar_height,
            10.0..=200.0,
            " pt",
        );
        card_changed |= slider(
            ui,
            "Padding only on screens larger than",
            &mut settings.padding_minimum_screen_size,
            0.0..=50.0,
            " in",
        );
        note_line(ui, &t("0 applies padding to every screen."));
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Radial menu"), None, |ui| {
        let mut card_changed = false;
        card_changed |= row_toggle(
            ui,
            &mut settings.enable_radial_menu_customization,
            &t("Customize radial menu actions"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.lock_radial_menu_to_center,
            &t("Open the radial menu at the centre of the screen"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.haptic_feedback,
            &t("Haptic feedback (no effect on Windows)"),
        );
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(
        ui,
        &t("Updates"),
        Some(&t(
            "Updates are not enabled in this build. The three switches are stored so the \
             configuration survives a later milestone.",
        )),
        |ui| {
            let mut card_changed = false;
            ui.add_enabled_ui(false, |ui| {
                card_changed |=
                    row_toggle(ui, &mut settings.updates_enabled, &t("Check for updates"));
                card_changed |= row_toggle(
                    ui,
                    &mut settings.automatically_update,
                    &t("Automatically install updates"),
                );
                card_changed |= row_toggle(
                    ui,
                    &mut settings.include_development_versions,
                    &t("Include development versions"),
                );
            });
            card_changed
        },
    );

    cx.changed |= changed;
}
