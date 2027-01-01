//! Behavior tab (docs/09 U-12, docs/05 §9.3 / §9.4): general switches, window
//! target, dragging, stash and the padding editor with its preview.

use crate::i18n::t;
use crate::settings::tabs::{TabContext, combo_row, padding_diagram, slider};
use crate::settings::widgets::{card_titled, row_toggle, row_toggle_with};
use eframe::egui;
use loop_core::config::{AnimationConfiguration, Settings};
use loop_core::padding::PaddingConfiguration;

/// Draws the Behavior page.
pub fn ui(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let settings: &mut Settings = cx.settings;
    let mut changed = false;

    changed |= card_titled(ui, &t("General"), None, |ui| {
        let mut card_changed = false;
        if row_toggle(ui, &mut settings.launch_at_login, &t("Launch at login")) {
            card_changed = true;
            apply_autostart(settings.launch_at_login);
        }
        card_changed |= combo_row(
            ui,
            "behavior-animation",
            "Animation speed",
            &mut settings.animation_configuration,
            &[
                (AnimationConfiguration::Instant, "Instant"),
                (AnimationConfiguration::Brisk, "Brisk"),
                (AnimationConfiguration::Snappy, "Snappy"),
                (AnimationConfiguration::Relaxed, "Relaxed"),
                (AnimationConfiguration::Fluid, "Fluid"),
            ],
        );
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Window"), None, |ui| {
        let mut card_changed = false;
        card_changed |= row_toggle(
            ui,
            &mut settings.resize_window_under_cursor,
            &t("Target the window under the cursor (off: the active window)"),
        );
        let under_cursor = settings.resize_window_under_cursor;
        card_changed |= row_toggle_with(
            ui,
            under_cursor,
            &mut settings.focus_window_on_resize,
            &t("Focus window on resize"),
            None,
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.use_screen_with_cursor,
            &t("Move to cursor's screen"),
        );
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Padding"), None, |ui| {
        let mut card_changed = false;
        card_changed |= row_toggle(ui, &mut settings.enable_padding, &t("Apply padding"));
        let padding_enabled = settings.enable_padding;
        ui.add_enabled_ui(padding_enabled, |ui| {
            card_changed |= padding_fields(ui, &mut settings.padding);
        });
        ui.add_space(6.0);
        padding_diagram(ui, &settings.padding, padding_enabled);
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Dragging"), None, |ui| {
        let mut card_changed = false;
        card_changed |= row_toggle(
            ui,
            &mut settings.restore_window_frame_on_drag,
            &t("Restore the window frame when a drag is cancelled"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.window_snapping,
            &t("Snap by dragging to screen edges"),
        );
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Stash"), None, |ui| {
        let mut card_changed = false;
        card_changed |= row_toggle(
            ui,
            &mut settings.animate_stashed_windows,
            &t("Animate stashing"),
        );
        card_changed |= slider(
            ui,
            "Peek size",
            &mut settings.stashed_window_visible_padding,
            1.0..=100.0,
            " pt",
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.shift_focus_when_stashed,
            &t("Focus next window when stashing"),
        );
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Cycles"), None, |ui| {
        row_toggle(
            ui,
            &mut settings.cycle_mode_restart_enabled,
            &t("Always start from the first action"),
        )
    });

    cx.changed |= changed;
}

/// Simple (one slider, `window` mirrored into the four edges) or Custom (four
/// edges, window gaps, external bar) padding fields, docs/05 §9.4.
fn padding_fields(ui: &mut egui::Ui, padding: &mut PaddingConfiguration) -> bool {
    let mut changed = false;
    changed |= combo_row(
        ui,
        "padding-mode",
        "Mode",
        &mut padding.configure_screen_padding,
        &[(false, "Simple"), (true, "Custom")],
    );
    if padding.configure_screen_padding {
        changed |= slider(ui, "Top", &mut padding.top, 0.0..=100.0, " pt");
        changed |= slider(ui, "Bottom", &mut padding.bottom, 0.0..=100.0, " pt");
        changed |= slider(ui, "Right", &mut padding.right, 0.0..=100.0, " pt");
        changed |= slider(ui, "Left", &mut padding.left, 0.0..=100.0, " pt");
        changed |= slider(ui, "Window gaps", &mut padding.window, 0.0..=100.0, " pt");
        changed |= slider(
            ui,
            "External bar",
            &mut padding.external_bar,
            0.0..=100.0,
            " pt",
        );
    } else {
        let mut simple = padding.window;
        if slider(ui, "Padding", &mut simple, 0.0..=100.0, " pt") {
            padding.window = simple;
            padding.top = simple;
            padding.bottom = simple;
            padding.right = simple;
            padding.left = simple;
            changed = true;
        }
    }
    changed
}

/// Mirrors `launchAtLogin` into the per-user Run key.
fn apply_autostart(enabled: bool) {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            tracing::warn!("cannot resolve Loop4Win.exe for launch at login: {error}");
            return;
        }
    };
    if let Err(error) = loop_win::registry::set_autostart(enabled, &exe) {
        tracing::warn!("failed to update launch at login: {error:#}");
    }
}
