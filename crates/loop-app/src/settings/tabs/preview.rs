//! Preview tab (docs/09 U-12, docs/05 §9.8).

use crate::i18n::t;
use crate::settings::live_preview;
use crate::settings::tabs::{TabContext, combo_row, slider};
use crate::settings::theme;
use crate::settings::widgets::{card_titled, row_toggle, section_card};
use eframe::egui;
use loop_core::config::{PreviewBackgroundStyle, PreviewStartingPosition, Settings};

/// Draws the Preview page.
pub fn ui(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let settings: &mut Settings = cx.settings;
    let mut changed = false;

    // The preview window as the overlay draws it (border, radius, background).
    live_preview::window_preview(ui, settings);
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Preview"), None, |ui| {
        let mut card_changed = false;
        card_changed |= row_toggle(
            ui,
            &mut settings.preview_visibility,
            &t("Show preview while looping"),
        );
        card_changed |= slider(
            ui,
            "Padding",
            &mut settings.preview_padding,
            0.0..=20.0,
            " pt",
        );
        card_changed |= slider(
            ui,
            "Corner radius",
            &mut settings.preview_corner_radius,
            0.0..=25.0,
            " pt",
        );
        card_changed |= slider(
            ui,
            "Border thickness",
            &mut settings.preview_border_thickness,
            0.0..=10.0,
            " pt",
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.preview_use_window_corner_radius,
            &t("Match the target window's corner radius"),
        );
        ui.add_space(6.0);
        preview_diagram(ui, settings);
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Background"), None, |ui| {
        let mut card_changed = false;
        card_changed |= combo_row(
            ui,
            "preview-background-style",
            "Style",
            &mut settings.preview_background_style,
            &[
                (PreviewBackgroundStyle::System, "System"),
                (PreviewBackgroundStyle::Custom, "Custom"),
            ],
        );
        if settings.preview_background_style == PreviewBackgroundStyle::Custom {
            card_changed |= row_toggle(
                ui,
                &mut settings.preview_background_enable_blur,
                &t("Blur (ignored on Windows, docs/09 W-26)"),
            );
            let mut opacity = settings.preview_background_accent_opacity * 100.0;
            if slider(ui, "Accent opacity", &mut opacity, 0.0..=100.0, " %") {
                settings.preview_background_accent_opacity = opacity / 100.0;
                card_changed = true;
            }
        }
        card_changed
    });
    ui.add_space(12.0);

    section_card(ui, |ui| {
        combo_row(
            ui,
            "preview-starting-position",
            "Grows from",
            &mut settings.preview_starting_position,
            &[
                (PreviewStartingPosition::ScreenCenter, "Screen Center"),
                (PreviewStartingPosition::RadialMenu, "Radial Menu"),
                (PreviewStartingPosition::ActionCenter, "Action Center"),
            ],
        )
    });

    cx.changed |= changed;
}

/// A painted sketch of the preview window: screen, padding, border and radius.
fn preview_diagram(ui: &mut egui::Ui, settings: &Settings) {
    let size = egui::vec2(ui.available_width().clamp(200.0, 420.0), 180.0);
    let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(area);
    let light = !ui.visuals().dark_mode;
    let accent = ui.visuals().hyperlink_color;
    let outer = area.shrink(2.0);
    let radius = egui::CornerRadius::same(8);
    painter.rect_filled(outer, radius, theme::extreme_bg(light));
    painter.rect_stroke(
        outer,
        radius,
        egui::Stroke::new(1.0_f32, theme::card_stroke(light)),
        egui::StrokeKind::Inside,
    );

    let scale = outer.width().min(outer.height()) / 200.0;
    let pad = (settings.preview_padding as f32 * scale).clamp(0.0, outer.width() / 3.0);
    let target = outer.shrink(pad);
    let corner = (settings.preview_corner_radius as f32 * scale).clamp(0.0, 24.0);
    let fill = if settings.preview_visibility {
        theme::accent_tint(accent, 0.24)
    } else {
        theme::control_bg(light)
    };
    painter.rect_filled(target, corner, fill);
    let border = (settings.preview_border_thickness as f32 * scale).clamp(0.0, 10.0);
    if border > 0.0 {
        painter.rect_stroke(
            target,
            corner,
            egui::Stroke::new(
                border,
                if settings.preview_visibility {
                    accent
                } else {
                    theme::muted_text(light)
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
}
