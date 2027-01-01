//! Gestures tab (docs/09 U-12, docs/05 §9.6). The switch and the list are
//! saved; trackpad gestures have no runtime effect in this milestone.

use crate::i18n::{t, tf};
use crate::settings::actions::target_label;
use crate::settings::editors;
use crate::settings::session::Session;
use crate::settings::tabs::{TabContext, combo_row, warning_line};
use crate::settings::warnings::WarningSet;
use crate::settings::widgets::{self, inner_card, row_control, row_toggle};
use eframe::egui;
use loop_core::bindings::{ActivationZone, GestureBinding, GestureKind};
use loop_core::config::Settings;

/// The translated display name of a gesture binding (`2-finger Swipe Up`).
fn gesture_label(gesture: &GestureBinding) -> String {
    let fingers = gesture.finger_count.to_string();
    match gesture.kind {
        GestureKind::RadialMenu => tf(
            "{fingers}-finger Swipe or Magnify",
            &[("fingers", &fingers)],
        ),
        kind => tf(
            "{fingers}-finger {kind}",
            &[("fingers", &fingers), ("kind", &t(kind.display_name()))],
        ),
    }
}

/// Draws the Gestures page.
pub fn ui(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let settings: &mut Settings = cx.settings;
    let warnings = cx.warnings;
    let session: &mut Session = cx.session;
    let mut changed = false;

    changed |= widgets::card_titled(
        ui,
        &t("Gestures"),
        Some(&t(
            "Precision Touchpad gestures: swipe with 2-5 fingers or pinch to run the actions below. \
             Gestures require a Precision Touchpad (Windows Settings > Bluetooth & devices > Touchpad).",
        )),
        |ui| row_toggle(ui, &mut settings.enable_gestures, &t("Trackpad gestures")),
    );

    if settings.enable_gestures {
        ui.add_space(12.0);
        changed |= widgets::section_card(ui, |ui| list_ui(ui, settings, warnings, session));
    }

    cx.changed |= changed;
}

/// The gesture list: one nested card per gesture.
fn list_ui(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    warnings: &WarningSet,
    session: &mut Session,
) -> bool {
    let mut changed = false;
    if ui.button(t("Add gesture")).clicked() && editors::add_gesture(settings).is_some() {
        changed = true;
        session.forget_editors();
    }
    if settings.gestures.is_empty() {
        widgets::note_line(
            ui,
            &t("No gestures. Click \u{201c}Add gesture\u{201d} to add one."),
        );
    }

    let mut remove_request: Option<usize> = None;
    for (index, gesture) in settings.gestures.iter_mut().enumerate() {
        let mut row_changed = false;
        let label = gesture_label(gesture);
        let target = gesture
            .binding_target()
            .map_or_else(|| t("Radial menu"), target_label);
        inner_card(ui, |ui| {
            row_control(ui, &label, Some(&target), 82.0, |ui| {
                if ui.small_button(t("Remove")).clicked() {
                    remove_request = Some(index);
                }
            });
            row_changed |= combo_row(
                ui,
                &format!("gesture-kind-{index}"),
                "Gesture",
                &mut gesture.kind,
                &[
                    (GestureKind::RadialMenu, "Swipe or magnify"),
                    (GestureKind::SwipeUp, "Swipe up"),
                    (GestureKind::SwipeDown, "Swipe down"),
                    (GestureKind::SwipeLeft, "Swipe left"),
                    (GestureKind::SwipeRight, "Swipe right"),
                    (GestureKind::MagnifyOut, "Pinch"),
                    (GestureKind::MagnifyIn, "Spread"),
                ],
            );
            let control = widgets::combo_width(ui.available_width());
            row_changed |= row_control(ui, &t("Fingers"), None, control, |ui| {
                ui.spacing_mut().slider_width = (control - 52.0).max(60.0);
                widgets::int_slider(ui, &mut gesture.finger_count, 2..=5)
            });
            let zone_enabled = gesture.finger_count > 2;
            row_changed |= ui
                .add_enabled_ui(zone_enabled, |ui| {
                    // The zone has no caption of its own in the translation
                    // tables, so the combo sits alone on its row.
                    row_control(ui, "", None, control, |ui| {
                        egui::ComboBox::from_id_salt(format!("gesture-zone-{index}"))
                            .selected_text(t(gesture.activation_zone.display_name()))
                            .width(control)
                            .show_ui(ui, |ui| {
                                let mut zone_changed = false;
                                zone_changed |= ui
                                    .selectable_value(
                                        &mut gesture.activation_zone,
                                        ActivationZone::Titlebar,
                                        t(ActivationZone::Titlebar.display_name()),
                                    )
                                    .changed();
                                zone_changed |= ui
                                    .selectable_value(
                                        &mut gesture.activation_zone,
                                        ActivationZone::Anywhere,
                                        t(ActivationZone::Anywhere.display_name()),
                                    )
                                    .changed();
                                zone_changed
                            })
                            .inner
                            .unwrap_or(false)
                    })
                })
                .inner;
            if gesture.finger_count <= 2 {
                gesture.activation_zone = ActivationZone::Titlebar;
            }
            warning_line(ui, warnings.for_gesture(index));
        });
        changed |= row_changed;
    }

    if let Some(index) = remove_request
        && editors::remove_gesture(settings, index)
    {
        changed = true;
        session.forget_editors();
    }

    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::bindings::{GestureAction, default_uuid};

    fn gesture(finger_count: u32, kind: GestureKind) -> GestureBinding {
        GestureBinding::new(
            default_uuid(1),
            None,
            finger_count,
            kind,
            GestureAction::RadialMenuActions,
            ActivationZone::Titlebar,
        )
    }

    #[test]
    fn gesture_labels_keep_the_english_source_format() {
        assert_eq!(
            gesture_label(&gesture(2, GestureKind::RadialMenu)),
            "2-finger Swipe or Magnify"
        );
        assert_eq!(
            gesture_label(&gesture(3, GestureKind::SwipeUp)),
            "3-finger Swipe Up"
        );
    }
}
