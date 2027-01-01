//! Keybinds tab (docs/09 U-12, docs/05 §9.5): the trigger key recorder, the
//! trigger switches and the keybind list with its recorder and editors.

use crate::i18n::t;
use crate::settings::actions::target_label;
use crate::settings::editors::{self, ActionSlot};
use crate::settings::recorder::{ModifierSides, display_key, display_keys};
use crate::settings::session::Session;
use crate::settings::tabs::{TabContext, slider, warning_line};
use crate::settings::theme;
use crate::settings::warnings::WarningSet;
use crate::settings::widgets::{
    self, button_row, card_titled, colored_note, inner_card, note_line, row_control, row_toggle,
    row_toggle_with,
};
use eframe::egui;
use loop_core::config::Settings;
use loop_core::direction::WindowDirection;

/// Draws the Keybinds page.
pub fn ui(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let settings: &mut Settings = cx.settings;
    let warnings: &WarningSet = cx.warnings;
    let session: &mut Session = cx.session;
    let mut changed = false;

    card_titled(ui, &t("Trigger Key"), None, |ui| {
        trigger_ui(ui, settings, warnings, session);
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Cycles"), None, |ui| {
        let mut card_changed = false;
        card_changed |= row_toggle(
            ui,
            &mut settings.side_dependent_trigger_key,
            &t("Distinguish left and right modifier keys"),
        );
        card_changed |= slider(
            ui,
            "Trigger delay",
            &mut settings.trigger_delay,
            0.0..=1.0,
            " s",
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.double_click_to_trigger,
            &t("Double-click to trigger"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.middle_click_triggers_loop,
            &t("Middle-click to trigger"),
        );
        let middle_delay_applies =
            settings.middle_click_triggers_loop && settings.trigger_delay > 0.0;
        card_changed |= row_toggle_with(
            ui,
            middle_delay_applies,
            &mut settings.enable_trigger_delay_on_middle_click,
            &t("Apply the trigger delay to middle-click"),
            None,
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.cycle_backwards_on_shift_pressed,
            &t("Cycle backward with Shift"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.hide_on_no_selection_for_keybinds,
            &t("Hide when no action is selected"),
        );
        card_changed |= row_toggle(
            ui,
            &mut settings.cycle_mode_restart_enabled,
            &t("Always start from the first action"),
        );
        card_changed
    });
    ui.add_space(12.0);

    changed |= card_titled(ui, &t("Keybinds"), None, |ui| {
        list_ui(ui, settings, warnings, session)
    });

    cx.changed |= changed;
}

/// The trigger key card: the recorded key, the recorder and its warnings.
fn trigger_ui(
    ui: &mut egui::Ui,
    settings: &Settings,
    warnings: &WarningSet,
    session: &mut Session,
) {
    let label = format!("{}  {}", t("Hold"), display_keys(&settings.trigger_key));
    if session.recording_trigger() {
        if row_control(ui, &label, None, 110.0, |ui| {
            ui.button(t("Cancel")).clicked()
        }) {
            session.stop_recording();
        }
        colored_note(
            ui,
            &t("Press and release the trigger key\u{2026} (Esc cancels)"),
            widgets::accent(ui),
        );
        let pending: Vec<String> = session
            .trigger_recorder
            .pending()
            .into_iter()
            .map(display_key)
            .collect();
        if !pending.is_empty() {
            ui.monospace(pending.join(" + "));
        }
    } else if row_control(ui, &label, None, 110.0, |ui| {
        ui.button(t("Record\u{2026}")).clicked()
    }) {
        session.record_trigger();
    }
    warning_line(ui, warnings.general());
    if loop_win::registry::keyboard_is_altgr_layout() {
        colored_note(
            ui,
            &t("This keyboard layout uses AltGr: F24 is the safer trigger key."),
            theme::warning_color(widgets::is_light(ui)),
        );
    }
}

/// The keybind list: one nested card per keybind.
fn list_ui(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    warnings: &WarningSet,
    session: &mut Session,
) -> bool {
    let mut changed = false;
    if ui.button(t("Add keybind")).clicked() && editors::add_keybind(settings).is_some() {
        changed = true;
        session.forget_editors();
    }
    if settings.keybinds.is_empty() {
        note_line(
            ui,
            &t("No keybinds. Click \u{201c}Add keybind\u{201d} to add one."),
        );
    }

    let mut record_request: Option<usize> = None;
    let mut clear_request: Option<usize> = None;
    let mut pick_request: Option<ActionSlot> = None;
    let mut edit_request: Option<(ActionSlot, editors::EditorKind)> = None;
    let mut remove_request: Option<usize> = None;
    let mut stop_recording = false;

    for (index, keybind) in settings.keybinds.iter_mut().enumerate() {
        let slot = ActionSlot::Keybind(index);
        let mut row_changed = false;
        let direction = keybind
            .target
            .direct_action()
            .map_or(WindowDirection::NoAction, |action| action.direction);
        let keys_text = if keybind.is_assigned() {
            display_keys(&keybind.keys)
        } else {
            t("No keys")
        };
        let target_text = t(&target_label(&keybind.target));
        inner_card(ui, |ui| {
            row_control(ui, &keys_text, Some(&target_text), 82.0, |ui| {
                if ui.small_button(t("Remove")).clicked() {
                    remove_request = Some(index);
                }
            });
            button_row(ui, |ui| {
                if session.recording_keybind(index) {
                    if ui.button(t("Cancel")).clicked() {
                        stop_recording = true;
                    }
                } else {
                    if ui.button(t("Record\u{2026}")).clicked() {
                        record_request = Some(index);
                    }
                    if ui
                        .add_enabled(!keybind.keys.is_empty(), egui::Button::new(t("Clear")))
                        .clicked()
                    {
                        clear_request = Some(index);
                    }
                    if ui.button(t("Action\u{2026}")).clicked() {
                        pick_request = Some(slot.clone());
                    }
                    if let Some(kind) = editors::EditorKind::for_direction(direction)
                        && ui.button(t("Edit\u{2026}")).clicked()
                    {
                        edit_request = Some((slot.clone(), kind));
                    }
                }
            });
            if session.recording_keybind(index) {
                colored_note(
                    ui,
                    &t("Press the key combination\u{2026} (Esc cancels)"),
                    widgets::accent(ui),
                );
                let held = modifier_text(&session.last_modifiers);
                if !held.is_empty() {
                    ui.monospace(held);
                }
            }
            row_changed |= row_toggle(
                ui,
                &mut keybind.bypass_trigger_key,
                &t("Without the trigger key"),
            );
            warning_line(ui, warnings.for_keybind(index));
        });
        changed |= row_changed;
    }

    if stop_recording {
        session.stop_recording();
    }
    if let Some(index) = record_request {
        session.record_keybind(index);
    }
    if let Some(index) = clear_request
        && editors::clear_keybind_keys(settings, index)
    {
        changed = true;
    }
    if let Some(slot) = pick_request {
        session.open_picker(slot, false);
    }
    if let Some((slot, kind)) = edit_request {
        session.open_editor_for(settings, slot, kind);
        changed = true;
    }
    if let Some(index) = remove_request
        && editors::remove_keybind(settings, index)
    {
        changed = true;
        session.forget_editors();
    }

    changed
}

/// The modifier keys currently held, for the recorder display.
pub fn modifier_text(modifiers: &ModifierSides) -> String {
    modifiers
        .keycodes()
        .into_iter()
        .map(crate::settings::recorder::display_key)
        .collect::<Vec<_>>()
        .join(" + ")
}
