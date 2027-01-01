//! About tab (docs/09 U-12, docs/05 §9.11): version, licence, attribution,
//! the configuration path, the interface language, Open Config Folder and
//! Reset to defaults.

use crate::i18n::{self, Lang, t, tf};
use crate::settings::tabs::TabContext;
use crate::settings::theme;
use crate::settings::widgets::{self, card_titled, danger_button, section_card};
use eframe::egui::{self, Margin, RichText};
use std::path::Path;

/// The upstream project this implementation is source-attributed to.
pub const UPSTREAM_URL: &str = "https://github.com/MrKai77/Loop";
/// The Windows port's own project page.
pub const PROJECT_URL: &str = "https://github.com/exrun/Loop4Win";

/// The stable egui id of the language picker combo box.
pub const LANGUAGE_COMBO_ID: &str = "about-language";

/// The text shown for `lang` in the picker: the native name, or the
/// translated "System default" for [`Lang::System`].
pub fn language_display(lang: Lang) -> String {
    if lang == Lang::System {
        t("System default")
    } else {
        lang.native_name().to_string()
    }
}

/// The "Language" combo row: offers "System default" plus the 14 translated
/// languages. Picking one stores its code in `settings.language`, re-initialises
/// the translation tables and marks the settings as changed so the window's
/// commit path saves `settings.json` and notifies the daemon.
fn language_row(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let current = Lang::parse(&cx.settings.language).unwrap_or(Lang::System);
    let mut selected = current;
    let control = widgets::combo_width(ui.available_width());
    widgets::row_control(ui, &t("Language"), None, control, |ui| {
        egui::ComboBox::from_id_salt(LANGUAGE_COMBO_ID)
            .selected_text(language_display(current))
            .width(control)
            .show_ui(ui, |ui| {
                for lang in Lang::ALL {
                    ui.selectable_value(&mut selected, lang, language_display(lang));
                }
            });
    });
    if selected != current {
        selected.code().clone_into(&mut cx.settings.language);
        i18n::init(&cx.settings.language);
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Title(t("Loop4Win Settings")));
        cx.mark_changed();
        ui.ctx().request_repaint();
    }
}

/// Draws the About page.
pub fn ui(ui: &mut egui::Ui, cx: &mut TabContext<'_>) {
    let config_path: &Path = cx.config_path;
    let light = widgets::is_light(ui);
    let strong = theme::strong_text(light);
    let muted = theme::muted_text(light);

    // Hero: the Loop mark tile, the name, the version, the licence and
    // attribution.
    section_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(56.0, 56.0), egui::Sense::hover());
            widgets::paint_loop_mark(
                ui.painter(),
                rect,
                theme::brand_tile_bg(),
                widgets::accent(ui),
                theme::brand_pane(),
            );
            ui.vertical(|ui| {
                ui.add(
                    egui::Label::new(RichText::new(t("Loop4Win")).size(22.0).color(strong)).wrap(),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(tf(
                            "Version {version} \u{2014} settings schema v{schema}",
                            &[
                                ("version", env!("CARGO_PKG_VERSION")),
                                ("schema", &loop_core::config::CURRENT_VERSION.to_string()),
                            ],
                        ))
                        .size(12.0)
                        .color(muted),
                    )
                    .wrap(),
                );
            });
        });
        ui.add_space(10.0);
        ui.add(
            egui::Label::new(
                RichText::new(t(
                    "License: GNU General Public License v3.0 (GPL-3.0-only).",
                ))
                .size(13.0)
                .color(strong),
            )
            .wrap(),
        );
        ui.add(
            egui::Label::new(
                RichText::new(t(
                    "Loop4Win is an independent Windows implementation inspired by, and \
                     source-attributed to, MrKai77/Loop. The upstream project is licensed under \
                     GPL-3.0, and this program is distributed under the same license.",
                ))
                .size(12.5)
                .color(muted),
            )
            .wrap(),
        );
        ui.add_space(2.0);
        ui.hyperlink_to(t("MrKai77/Loop on GitHub"), UPSTREAM_URL);
        ui.hyperlink_to(t("Loop4Win on GitHub"), PROJECT_URL);
    });
    ui.add_space(12.0);

    // Language picker.
    section_card(ui, |ui| language_row(ui, cx));
    ui.add_space(12.0);

    // Configuration file path and Open Config Folder.
    card_titled(ui, &t("Configuration file"), None, |ui| {
        egui::Frame::new()
            .fill(theme::elevated_bg(light))
            .stroke(egui::Stroke::new(1.0_f32, theme::card_stroke(light)))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                let inner = ui.available_width().max(0.0);
                ui.set_min_width(inner);
                ui.add(
                    egui::Label::new(
                        RichText::new(config_path.display().to_string())
                            .monospace()
                            .size(12.5)
                            .color(muted),
                    )
                    .wrap(),
                );
            });
        ui.add_space(6.0);
        if ui.button(t("Open Config Folder")).clicked()
            && let Some(folder) = config_path.parent()
        {
            let folder_text = folder.display().to_string();
            match open_folder(folder) {
                Ok(()) => {
                    let message = tf("Opened {path}", &[("path", &folder_text)]);
                    cx.session.note(message);
                }
                Err(error) => {
                    let message = tf(
                        "Could not open {path}: {error}",
                        &[("path", &folder_text), ("error", &error.to_string())],
                    );
                    cx.session.fail(message);
                }
            }
        }
    });
    ui.add_space(12.0);

    // Destructive reset.
    card_titled(
        ui,
        &t("Reset"),
        Some(&t(
            "Reset to defaults deletes settings.json after a confirmation and lets the daemon \
             write the default configuration.",
        )),
        |ui| {
            if danger_button(ui, &t("Reset to defaults\u{2026}")) {
                cx.session.confirm_reset = true;
            }
        },
    );
}

/// Opens `folder` in Windows Explorer.
pub fn open_folder(folder: &Path) -> std::io::Result<()> {
    std::process::Command::new("explorer")
        .arg(folder)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_picker_lists_system_and_every_translation() {
        // `Lang::ALL` is "System default" plus the 14 translated languages,
        // and the combo id is a stable Automation key.
        assert_eq!(Lang::ALL.len(), 15);
        assert_eq!(Lang::ALL[0], Lang::System);
        assert_eq!(LANGUAGE_COMBO_ID, "about-language");
        // Under the default test language (English) the labels are native.
        assert_eq!(language_display(Lang::ZhHans), "简体中文");
        assert_eq!(language_display(Lang::Ja), "日本語");
        assert_eq!(language_display(Lang::System), "System default");
    }
}
