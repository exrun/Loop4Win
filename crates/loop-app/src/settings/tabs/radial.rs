//! Radial Menu tab (docs/09 U-12): visibility, ring size and the nine slots.

use crate::i18n::{t, tf};
use crate::settings::actions::target_label;
use crate::settings::editors::{self, ActionSlot};
use crate::settings::live_preview;
use crate::settings::session::Session;
use crate::settings::tabs::{Tab, TabContext};
use crate::settings::theme;
use crate::settings::widgets::{self, button_row, row_toggle, section_card, slider};
use eframe::egui;
use loop_core::config::{CUSTOM_ACCENT_COLORS, Settings, normalize_custom_accent_color};

/// Draws the Radial Menu page.
pub fn ui(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let settings: &mut Settings = cx.settings;
    let session: &mut Session = cx.session;
    let mut changed = false;

    // The radial menu as the overlay draws it, re-rendered whenever the
    // appearance or the slots change.
    live_preview::radial_preview(ui, settings);
    ui.add_space(12.0);

    // Accent colour: follow Windows or pick one of the seven solid colours.
    changed |= accent_card(ui, settings);
    ui.add_space(12.0);

    section_card(ui, |ui| {
        changed |= row_toggle(
            ui,
            &mut settings.radial_menu_visibility,
            &t("Show radial menu while looping"),
        );
        let visible = settings.radial_menu_visibility;
        ui.add_enabled_ui(visible, |ui| {
            changed |= slider(
                ui,
                "Corner radius",
                &mut settings.radial_menu_corner_radius,
                30.0..=50.0,
                " pt",
            );
            changed |= slider(
                ui,
                "Thickness",
                &mut settings.radial_menu_thickness,
                10.0..=35.0,
                " pt",
            );
        });
    });

    ui.add_space(12.0);

    changed |= widgets::card_titled(ui, &t("Actions"), None, |ui| {
        if settings.enable_radial_menu_customization {
            slots_ui(ui, settings, session)
        } else {
            widgets::note_line(
                ui,
                &t(
                    "Loop shows the built-in radial menu. Turn on \u{201c}Customize radial menu actions\u{201d} \
                     on the Advanced tab to edit the nine slots.",
                ),
            );
            ui.add_space(4.0);
            if ui.button(t("Open Advanced")).clicked() {
                session.tab = Tab::Advanced;
            }
            false
        }
    });

    cx.changed |= changed;
}

/// The slot list: label, action picker, reorder and remove.
fn slots_ui(ui: &mut egui::Ui, settings: &mut Settings, session: &mut Session) -> bool {
    let mut changed = false;
    if ui.button(t("Add slot")).clicked() && editors::add_radial_slot(settings).is_some() {
        changed = true;
        session.forget_editors();
    }

    if settings.radial_menu_actions.is_empty() {
        widgets::note_line(
            ui,
            &t("No radial menu actions. Click \u{201c}Add slot\u{201d} to add one."),
        );
        return changed;
    }

    let count = settings.radial_menu_actions.len();
    let mut move_request: Option<(usize, isize)> = None;
    let mut remove_request: Option<usize> = None;
    let mut pick_request: Option<usize> = None;

    for (index, slot) in settings.radial_menu_actions.iter_mut().enumerate() {
        let label = format!("{}. {}", index + 1, t(&target_label(&slot.target)));
        widgets::inner_card(ui, |ui| {
            widgets::item_title(ui, &label);
            button_row(ui, |ui| {
                if ui.button(t("Action\u{2026}")).clicked() {
                    pick_request = Some(index);
                }
                if ui
                    .add_enabled(index > 0, egui::Button::new(t("Up")))
                    .clicked()
                {
                    move_request = Some((index, -1));
                }
                if ui
                    .add_enabled(index + 1 < count, egui::Button::new(t("Down")))
                    .clicked()
                {
                    move_request = Some((index, 1));
                }
                if ui.button(t("Remove")).clicked() {
                    remove_request = Some(index);
                }
            });
        });
    }

    if let Some(index) = pick_request {
        session.open_picker(ActionSlot::RadialSlot(index), false);
    }
    if let Some((index, delta)) = move_request
        && editors::move_item(&mut settings.radial_menu_actions, index, delta)
    {
        changed = true;
        session.forget_editors();
    }
    if let Some(index) = remove_request
        && editors::remove_radial_slot(settings, index)
    {
        changed = true;
        session.forget_editors();
    }
    changed
}

/// The "Accent color" card: follow the Windows accent colour or pick one of
/// the seven custom colours. Returns whether the setting changed.
fn accent_card(ui: &mut egui::Ui, settings: &mut Settings) -> bool {
    let mut changed = false;
    widgets::card_titled(ui, &t("Accent color"), None, |ui| {
        let custom_mode = settings
            .accent_color_mode
            .trim()
            .eq_ignore_ascii_case("custom");
        if mode_option(
            ui,
            "accent-mode-system",
            &t("Follow Windows system color"),
            !custom_mode,
        ) && settings.accent_color_mode != "system"
        {
            settings.accent_color_mode = "system".to_string();
            changed = true;
        }
        if mode_option(ui, "accent-mode-custom", &t("Custom color"), custom_mode)
            && settings.accent_color_mode != "custom"
        {
            settings.accent_color_mode = "custom".to_string();
            changed = true;
        }
        ui.add_space(8.0);
        if custom_mode {
            let selected = normalize_custom_accent_color(&settings.custom_accent_color);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                for color_id in CUSTOM_ACCENT_COLORS {
                    if swatch(ui, color_id, *color_id == selected)
                        && (settings.custom_accent_color != *color_id
                            || settings.accent_color_mode != "custom")
                    {
                        settings.accent_color_mode = "custom".to_string();
                        settings.custom_accent_color = (*color_id).to_string();
                        changed = true;
                    }
                }
            });
            ui.add_space(8.0);
            let name = t(accent_color_name(&selected));
            widgets::note_line(ui, &tf("Current color: {color}", &[("color", &name)]));
        } else {
            let light = widgets::is_light(ui);
            let accent = theme::accent_for_settings(settings, light);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, egui::CornerRadius::same(5), accent);
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same(5),
                egui::Stroke::new(1.0_f32, theme::card_stroke(light)),
                egui::StrokeKind::Inside,
            );
            ui.add_space(6.0);
            widgets::note_line(
                ui,
                &t("Uses the accent color from Windows Settings › Personalization › Colors."),
            );
        }
    });
    changed
}

/// A full-width radio option for the accent mode; returns whether it was
/// clicked (or activated with Enter/Space while focused).
fn mode_option(ui: &mut egui::Ui, id: &str, label: &str, selected: bool) -> bool {
    let light = widgets::is_light(ui);
    let accent = widgets::accent(ui);
    let width = ui.available_width().max(0.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 34.0), egui::Sense::hover());
    let response = ui.interact(rect, egui::Id::new(id), egui::Sense::click());
    let painter = ui.painter().clone();
    let radius = egui::CornerRadius::same(8);
    if selected {
        painter.rect_filled(rect, radius, theme::accent_tint(accent, 0.14));
    } else if response.hovered() {
        painter.rect_filled(rect, radius, theme::hover_bg(light));
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.5_f32, theme::accent_tint(accent, 0.80)),
            egui::StrokeKind::Inside,
        );
    }
    let center = egui::pos2(rect.left() + 18.0, rect.center().y);
    painter.circle_stroke(
        center,
        7.0,
        egui::Stroke::new(
            1.5_f32,
            if selected {
                accent
            } else {
                theme::muted_text(light)
            },
        ),
    );
    if selected {
        painter.circle_filled(center, 3.5, accent);
    }
    let font = egui::TextStyle::Button.resolve(ui.style());
    painter.text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        theme::strong_text(light),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    activated(&response, ui)
}

/// One of the seven custom accent swatches (a 36×36 rounded square); returns
/// whether it was clicked (or activated with Enter/Space while focused).
fn swatch(ui: &mut egui::Ui, color_id: &str, selected: bool) -> bool {
    let light = widgets::is_light(ui);
    let accent = widgets::accent(ui);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(36.0, 36.0), egui::Sense::hover());
    let response = ui.interact(
        rect,
        egui::Id::new(("accent-swatch", color_id)),
        egui::Sense::click(),
    );
    let painter = ui.painter().clone();
    let fill = theme::custom_accent(color_id, light);
    painter.rect_filled(rect, egui::CornerRadius::same(10), fill);
    if selected {
        // A 2px outer ring around the selected swatch.
        painter.rect_stroke(
            rect.expand(3.0),
            egui::CornerRadius::same(13),
            egui::Stroke::new(2.0_f32, accent),
            egui::StrokeKind::Middle,
        );
        // Check mark: dark on bright swatches (yellow), white otherwise.
        let luminance =
            0.299 * f32::from(fill.r()) + 0.587 * f32::from(fill.g()) + 0.114 * f32::from(fill.b());
        let check = if luminance > 160.0 {
            theme::strong_text(light)
        } else {
            egui::Color32::WHITE
        };
        let center = rect.center();
        let stroke = egui::Stroke::new(2.4_f32, check);
        painter.line_segment(
            [
                center + egui::vec2(-7.0, 0.0),
                center + egui::vec2(-2.0, 5.0),
            ],
            stroke,
        );
        painter.line_segment(
            [
                center + egui::vec2(-2.0, 5.0),
                center + egui::vec2(7.0, -5.0),
            ],
            stroke,
        );
    } else if response.hovered() {
        painter.rect_stroke(
            rect.expand(2.0),
            egui::CornerRadius::same(12),
            egui::Stroke::new(1.5_f32, theme::accent_tint(accent, 0.75)),
            egui::StrokeKind::Middle,
        );
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(3.0),
            egui::CornerRadius::same(13),
            egui::Stroke::new(1.5_f32, theme::accent_tint(accent, 0.90)),
            egui::StrokeKind::Middle,
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    activated(&response, ui)
}

/// Whether `response` was clicked or activated with Enter/Space while focused.
fn activated(response: &egui::Response, ui: &egui::Ui) -> bool {
    response.clicked()
        || (response.has_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space)))
}

/// The translation key of a custom accent colour's name.
fn accent_color_name(color_id: &str) -> &'static str {
    match color_id {
        "red" => "Red",
        "orange" => "Orange",
        "yellow" => "Yellow",
        "green" => "Green",
        "cyan" => "Cyan",
        "blue" => "Blue",
        _ => "Purple",
    }
}
