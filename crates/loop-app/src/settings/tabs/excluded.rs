//! Excluded Apps tab (docs/09 U-12, docs/05 §9.10).

use crate::i18n::t;
use crate::settings::tabs::TabContext;
use crate::settings::widgets::{button_row, card_titled, inner_card, note_line, row_control};
use eframe::egui;
use loop_core::config::Settings;

/// Draws the Excluded Apps page.
pub fn ui(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let settings: &mut Settings = cx.settings;
    let session: &mut crate::settings::session::Session = cx.session;
    let mut changed = false;

    changed |= card_titled(
        ui,
        &t("Excluded Apps"),
        Some(&t(
            "Loop ignores windows of these applications. Paths are stored in lower case.",
        )),
        |ui| {
            let mut card_changed = false;
            button_row(ui, |ui| {
                if ui.button(t("Add application\u{2026}")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter(t("Applications"), &["exe"])
                        .pick_file()
                {
                    card_changed |=
                        push_excluded(&mut settings.excluded_apps, &path.to_string_lossy());
                }
                ui.label(t("or"));
                ui.add(
                    egui::TextEdit::singleline(&mut session.excluded_input)
                        .hint_text("C:\\Program Files\\App\\app.exe")
                        .desired_width(200.0),
                );
                if ui.button(t("Add path")).clicked()
                    && push_excluded(&mut settings.excluded_apps, &session.excluded_input)
                {
                    session.excluded_input.clear();
                    card_changed = true;
                }
            });
            ui.add_space(2.0);

            if settings.excluded_apps.is_empty() {
                note_line(
                    ui,
                    &t(
                        "No excluded apps. Click \u{201c}Add application\u{2026}\u{201d} to add one.",
                    ),
                );
            }
            let mut remove_request: Option<usize> = None;
            for (index, path) in settings.excluded_apps.iter().enumerate() {
                inner_card(ui, |ui| {
                    row_control(ui, path, None, 82.0, |ui| {
                        if ui.small_button(t("Remove")).clicked() {
                            remove_request = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = remove_request {
                settings.excluded_apps.remove(index);
                card_changed = true;
            }
            card_changed
        },
    );

    cx.changed |= changed;
}

/// Normalises and appends an excluded path; empty and duplicate paths are
/// ignored (`excludedApps` is stored lower case, docs/03 §9.3).
pub fn push_excluded(list: &mut Vec<String>, path: &str) -> bool {
    let path = path.trim().to_ascii_lowercase();
    if path.is_empty() || list.contains(&path) {
        return false;
    }
    list.push(path);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excluded_paths_are_lower_cased_and_deduplicated() {
        let mut list = Vec::new();
        assert!(push_excluded(&mut list, "  C:\\Windows\\Notepad.exe "));
        assert_eq!(list, vec!["c:\\windows\\notepad.exe".to_string()]);
        assert!(!push_excluded(&mut list, "c:\\windows\\notepad.exe"));
        assert!(!push_excluded(&mut list, "   "));
        assert!(push_excluded(&mut list, "C:\\Apps\\Game.exe"));
        assert_eq!(list.len(), 2);
    }
}
