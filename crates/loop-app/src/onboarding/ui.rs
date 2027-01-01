//! The egui window of the first-run wizard (`docs/09` U-13, `M5-8`).
//!
//! Four pages — Welcome, Trigger key, Options, Done — rendered from the pure
//! data in [`super::wizard`]. `Record…` captures the next key press from the
//! egui input events; the recorded trigger is written to `settings.json` by the
//! Done page and picked up by the running daemon (reload request or config
//! watcher).
//!
//! The page is a centred column of at most [`COLUMN_WIDTH`] points: a thin
//! segmented progress bar, then one card with the heading, the step text and
//! the actions (`Get Started`/`Next`/`Finish` are the accent primary button,
//! `Skip`/`Back` the quiet one).

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::i18n::{t, tf};
use crate::settings::theme;
use crate::settings::widgets::{
    self, caption, colored_note, note_line, primary_button, section_card,
};
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Layout, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, pos2, vec2,
};
use loop_core::keycode::KeyCode;

use super::wizard::{
    self, FinishReport, OnboardingAnswers, Step, TriggerChoice, altgr_hint, recommended_trigger,
};

/// The widest the wizard column gets; narrower windows use all of it.
pub const COLUMN_WIDTH: f32 = 520.0;
/// Height of one segmented progress bar segment.
const PROGRESS_HEIGHT: f32 = 4.0;
/// Gap between two progress segments.
const PROGRESS_GAP: f32 = 6.0;
/// Height of a trigger-key choice row.
const CHOICE_HEIGHT: f32 = 38.0;

/// The wizard window state.
pub struct OnboardingApp {
    settings_path: PathBuf,
    altgr_layout: bool,
    step: Step,
    answers: OnboardingAnswers,
    choice: TriggerChoice,
    recording: bool,
    has_recorded: bool,
    report: Option<FinishReport>,
    error: Option<String>,
}

impl OnboardingApp {
    /// Creates the wizard at step 1 with the answers the keyboard layout
    /// recommends (`docs/09` U-01: `F24` on AltGr layouts, `RightAlt` else).
    pub fn new(settings_path: PathBuf, altgr_layout: bool) -> Self {
        Self {
            settings_path,
            altgr_layout,
            step: Step::Welcome,
            answers: OnboardingAnswers::initial(altgr_layout),
            choice: recommended_trigger(altgr_layout),
            recording: false,
            has_recorded: false,
            report: None,
            error: None,
        }
    }

    /// `Skip` (`docs/09` U-13): default answers (`RAlt`), finish and close.
    fn skip(&mut self, ctx: &egui::Context) {
        self.answers = OnboardingAnswers::defaults();
        self.choice = TriggerChoice::RightAlt;
        self.recording = false;
        self.finish(ctx);
        if self.error.is_none() {
            close_window(ctx);
        }
    }

    /// The Done step (`docs/09` U-13 step 4): write `settings.json`, register
    /// `loop://`, update the Run key, start the daemon when needed.
    fn finish(&mut self, _ctx: &egui::Context) {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("Loop4Win.exe"));
        match wizard::finish_onboarding(&self.settings_path, &self.answers, &exe) {
            Ok(report) => {
                self.report = Some(report);
                self.error = None;
            }
            Err(error) => {
                self.report = None;
                self.error = Some(format!("{error:#}"));
            }
        }
    }

    /// Turns the next key press into the trigger while `Record…` listens.
    fn poll_recorder(&mut self, ctx: &egui::Context) {
        if !self.recording {
            return;
        }
        let events = ctx.input(|input| input.events.clone());
        for event in events {
            let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if key == egui::Key::Escape {
                self.recording = false;
                return;
            }
            // A lone modifier key never arrives as a key event, so every
            // recorded trigger has a main key (modifiers are kept in the set).
            if let Some(trigger) = recorded_trigger(key, modifiers) {
                self.answers.set_recorded_trigger(trigger);
                self.choice = TriggerChoice::Recorded;
                self.has_recorded = true;
                self.recording = false;
                return;
            }
        }
    }

    /// The segmented progress bar above the card.
    fn progress(&self, ui: &mut egui::Ui) {
        let accent = widgets::accent(ui);
        let light = widgets::is_light(ui);
        let width = ui.available_width().max(0.0);
        let (area, _) = ui.allocate_exact_size(vec2(width, PROGRESS_HEIGHT), Sense::hover());
        let painter = ui.painter().clone();
        for (index, segment) in progress_segments(area, Step::COUNT, PROGRESS_GAP)
            .into_iter()
            .enumerate()
        {
            let fill = if index <= self.step.index() {
                accent
            } else {
                theme::control_bg(light)
            };
            painter.rect_filled(segment, CornerRadius::same(2), fill);
        }
    }

    /// The card heading with the translated `Step {index} of {count}` on the
    /// right.
    fn heading(&self, ui: &mut egui::Ui) {
        let light = widgets::is_light(ui);
        let strong = theme::strong_text(light);
        let muted = theme::muted_text(light);
        let width = ui.available_width().max(0.0);
        let step_text = tf(
            "Step {index} of {count}",
            &[
                ("index", &(self.step.index() + 1).to_string()),
                ("count", &Step::COUNT.to_string()),
            ],
        );
        let step_galley = ui
            .painter()
            .layout_no_wrap(step_text, FontId::proportional(12.0), muted);
        let heading_width = (width - step_galley.size().x - 14.0).max(80.0);
        let heading_galley = ui.painter().layout(
            t(self.step.heading()),
            FontId::proportional(22.0),
            strong,
            heading_width,
        );
        let height = heading_galley.size().y.max(step_galley.size().y);
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let painter = ui.painter().clone();
        painter.galley(pos2(rect.left(), rect.top()), heading_galley, strong);
        painter.galley(
            pos2(
                rect.right() - step_galley.size().x,
                rect.center().y - step_galley.size().y / 2.0,
            ),
            step_galley,
            muted,
        );
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        let light = widgets::is_light(ui);
        let (rect, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
        widgets::paint_loop_mark(
            ui.painter(),
            rect,
            theme::brand_tile_bg(),
            theme::BRAND_ACCENT,
            theme::brand_pane(),
        );
        ui.add_space(12.0);
        ui.add(
            egui::Label::new(
                RichText::new(t(wizard::WELCOME_TEXT))
                    .size(15.0)
                    .color(theme::strong_text(light)),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        colored_note(ui, &t(wizard::UIPI_TEXT), theme::warning_color(light));
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            if primary_button(ui, &t("Get Started")) {
                self.step = self.step.next();
            }
            if ui.button(t("Skip")).clicked() {
                self.skip(ui.ctx());
            }
        });
    }

    fn trigger_key(&mut self, ui: &mut egui::Ui) {
        let light = widgets::is_light(ui);
        note_line(
            ui,
            &t("Hold this key to open Loop. Choose one of the presets or record any key."),
        );
        ui.add_space(10.0);
        for choice in TriggerChoice::ALL {
            let label = t(choice.label(self.altgr_layout));
            if choice_row(ui, self.choice == choice, &label) {
                self.choice = choice;
                if choice == TriggerChoice::Recorded {
                    self.recording = true;
                } else {
                    self.recording = false;
                    self.answers.choose_trigger(choice);
                }
            }
            ui.add_space(6.0);
        }
        if self.recording {
            colored_note(
                ui,
                &t("Press the key you want to use as the trigger (Esc cancels)\u{2026}"),
                widgets::accent(ui),
            );
        } else if self.choice == TriggerChoice::Recorded && !self.has_recorded {
            colored_note(
                ui,
                &t("Click Record\u{2026} and press a key."),
                widgets::accent(ui),
            );
        }
        if let Some(hint) = altgr_hint(self.altgr_layout) {
            ui.add_space(8.0);
            colored_note(ui, &t(hint), theme::warning_color(light));
        }
        ui.add_space(12.0);
        caption(
            ui,
            &tf(
                "Current trigger: {trigger}",
                &[("trigger", &t(&self.answers.trigger_label()))],
            ),
        );
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if ui.button(t("Back")).clicked() {
                self.recording = false;
                self.step = self.step.previous();
            }
            if primary_button(ui, &t("Next")) {
                self.recording = false;
                self.step = Step::Options;
            }
        });
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        let light = widgets::is_light(ui);
        let muted = theme::muted_text(light);
        widgets::row_toggle(
            ui,
            &mut self.answers.middle_click,
            &t("Enable middle-click radial menu"),
        );
        ui.add(
            egui::Label::new(
                RichText::new(t(
                    "Middle click opens the radial menu around the cursor (off by default).",
                ))
                .size(12.0)
                .color(muted),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        widgets::row_toggle(
            ui,
            &mut self.answers.launch_at_login,
            &t("Launch Loop4Win at login"),
        );
        ui.add_space(8.0);
        widgets::row_toggle(
            ui,
            &mut self.answers.default_keybinds,
            &t("Use Loop's default keybinds"),
        );
        ui.add(
            egui::Label::new(
                RichText::new(t(
                    "Space maximizes, Return centers, the arrow keys choose halves and quarters \u{2014} always held together with the trigger key.",
                ))
                .size(12.0)
                .color(muted),
            )
            .wrap(),
        );
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            if ui.button(t("Back")).clicked() {
                self.step = Step::TriggerKey;
            }
            if primary_button(ui, &t("Next")) {
                self.step = Step::Done;
                self.finish(ui.ctx());
            }
        });
    }

    fn done_page(&mut self, ui: &mut egui::Ui) {
        let light = widgets::is_light(ui);
        if let Some(error) = self.error.clone() {
            colored_note(
                ui,
                &tf("Could not finish the setup: {error}", &[("error", &error)]),
                theme::danger(light),
            );
            ui.add_space(10.0);
            if ui.button(t("Try again")).clicked() {
                self.finish(ui.ctx());
            }
        } else if let Some(report) = self.report.clone() {
            ui.add(
                egui::Label::new(
                    RichText::new(tf(
                        "Settings written to {path}",
                        &[("path", &self.settings_path.display().to_string())],
                    ))
                    .size(14.0)
                    .color(theme::strong_text(light)),
                )
                .wrap(),
            );
            note_line(
                ui,
                &if report.spawned_daemon {
                    t("Loop4Win is running in the notification area.")
                } else {
                    t("Loop4Win is running and picked up the new configuration.")
                },
            );
            ui.add_space(10.0);
            note_line(ui, &t(wizard::DONE_HINT));
            for text in &report.warnings {
                ui.add_space(4.0);
                colored_note(ui, text, theme::warning_color(light));
            }
        }
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            if primary_button(ui, &t("Finish")) {
                close_window(ui.ctx());
            }
        });
    }
}

impl eframe::App for OnboardingApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_recorder(ctx);
        if self.recording {
            ctx.request_repaint();
        }
        let light = !ctx.style().visuals.dark_mode;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::panel_bg(light)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        centered_column(ui, |ui| {
                            self.progress(ui);
                            ui.add_space(16.0);
                            section_card(ui, |ui| {
                                self.heading(ui);
                                ui.add_space(12.0);
                                match self.step {
                                    Step::Welcome => self.welcome(ui),
                                    Step::TriggerKey => self.trigger_key(ui),
                                    Step::Options => self.options(ui),
                                    Step::Done => self.done_page(ui),
                                }
                            });
                        });
                    });
            });
    }
}

/// Runs `add_contents` in a column of at most [`COLUMN_WIDTH`] points,
/// horizontally centred in `ui`, and allocates the height it used.
fn centered_column(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let available = ui.available_width().max(0.0);
    let width = available.min(COLUMN_WIDTH);
    let left = ui.cursor().left() + ((available - width) / 2.0).max(0.0);
    let top = ui.cursor().top();
    let column = Rect::from_min_size(pos2(left, top), vec2(width, ui.available_height().max(0.0)));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(column)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_width(width);
    add_contents(&mut child);
    let used = child.min_rect();
    ui.allocate_rect(
        Rect::from_min_max(column.min, pos2(column.max.x, used.max.y)),
        Sense::hover(),
    );
}

/// The rectangles of the `count` progress-bar segments inside `area`.
pub fn progress_segments(area: Rect, count: usize, gap: f32) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let gap = gap.max(0.0);
    let width = area.width().max(0.0);
    let segment = ((width - gap * (count as f32 - 1.0)) / count as f32).max(0.0);
    (0..count)
        .map(|index| {
            let left = area.left() + index as f32 * (segment + gap);
            Rect::from_min_size(pos2(left, area.top()), vec2(segment, area.height()))
        })
        .collect()
}

/// One trigger-key choice: a full-width selectable row with an accent border
/// and tint when it is the selected one. Returns whether it was clicked.
fn choice_row(ui: &mut Ui, selected: bool, label: &str) -> bool {
    let light = widgets::is_light(ui);
    let accent = widgets::accent(ui);
    let width = ui.available_width().max(0.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, CHOICE_HEIGHT), Sense::click());
    let painter = ui.painter().clone();
    let (fill, stroke, text_color) = if selected {
        (
            theme::accent_tint(accent, 0.14),
            Stroke::new(1.0_f32, theme::accent_tint(accent, 0.75)),
            accent,
        )
    } else if response.hovered() {
        (
            theme::hover_bg(light),
            Stroke::new(1.0_f32, theme::card_stroke(light)),
            theme::strong_text(light),
        )
    } else {
        (
            theme::elevated_bg(light),
            Stroke::new(1.0_f32, theme::card_stroke(light)),
            theme::strong_text(light),
        )
    };
    let radius = CornerRadius::same(8);
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    // Radio dot on the left: filled accent ring when selected.
    let dot_center = pos2(rect.left() + 17.0, rect.center().y);
    if selected {
        painter.circle_filled(dot_center, 7.0, accent);
        painter.circle_filled(dot_center, 3.0, Color32::from_rgb(0xFF, 0xFF, 0xFF));
    } else {
        painter.circle_stroke(
            dot_center,
            7.0,
            Stroke::new(1.4_f32, theme::muted_text(light)),
        );
    }
    let galley = painter.layout(
        label.to_owned(),
        FontId::proportional(14.0),
        text_color,
        (width - 44.0).max(40.0),
    );
    painter.galley(
        pos2(rect.left() + 34.0, rect.center().y - galley.size().y / 2.0),
        galley,
        text_color,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.clicked()
}

/// Maps a recorded key press plus the held modifiers to the trigger key set
/// (`docs/09` U-13 `Record…`). `None` when the key has no `KeyCode` (egui-only
/// keys such as `Copy`/`Cut`).
pub fn recorded_trigger(key: egui::Key, modifiers: egui::Modifiers) -> Option<BTreeSet<KeyCode>> {
    let mut keys = BTreeSet::new();
    if modifiers.ctrl || modifiers.command {
        keys.insert(KeyCode::LeftControl);
    }
    if modifiers.alt {
        keys.insert(KeyCode::LeftAlt);
    }
    if modifiers.shift {
        keys.insert(KeyCode::LeftShift);
    }
    keys.insert(egui_key_code(key)?);
    Some(keys)
}

/// US-layout `KeyCode` of an egui key (`docs/09` U-03 maps physical keys).
fn egui_key_code(key: egui::Key) -> Option<KeyCode> {
    use egui::Key as K;
    Some(match key {
        K::A => KeyCode::A,
        K::B => KeyCode::B,
        K::C => KeyCode::C,
        K::D => KeyCode::D,
        K::E => KeyCode::E,
        K::F => KeyCode::F,
        K::G => KeyCode::G,
        K::H => KeyCode::H,
        K::I => KeyCode::I,
        K::J => KeyCode::J,
        K::K => KeyCode::K,
        K::L => KeyCode::L,
        K::M => KeyCode::M,
        K::N => KeyCode::N,
        K::O => KeyCode::O,
        K::P => KeyCode::P,
        K::Q => KeyCode::Q,
        K::R => KeyCode::R,
        K::S => KeyCode::S,
        K::T => KeyCode::T,
        K::U => KeyCode::U,
        K::V => KeyCode::V,
        K::W => KeyCode::W,
        K::X => KeyCode::X,
        K::Y => KeyCode::Y,
        K::Z => KeyCode::Z,
        K::Num0 => KeyCode::Digit0,
        K::Num1 => KeyCode::Digit1,
        K::Num2 => KeyCode::Digit2,
        K::Num3 => KeyCode::Digit3,
        K::Num4 => KeyCode::Digit4,
        K::Num5 => KeyCode::Digit5,
        K::Num6 => KeyCode::Digit6,
        K::Num7 => KeyCode::Digit7,
        K::Num8 => KeyCode::Digit8,
        K::Num9 => KeyCode::Digit9,
        K::F1 => KeyCode::F1,
        K::F2 => KeyCode::F2,
        K::F3 => KeyCode::F3,
        K::F4 => KeyCode::F4,
        K::F5 => KeyCode::F5,
        K::F6 => KeyCode::F6,
        K::F7 => KeyCode::F7,
        K::F8 => KeyCode::F8,
        K::F9 => KeyCode::F9,
        K::F10 => KeyCode::F10,
        K::F11 => KeyCode::F11,
        K::F12 => KeyCode::F12,
        K::F13 => KeyCode::F13,
        K::F14 => KeyCode::F14,
        K::F15 => KeyCode::F15,
        K::F16 => KeyCode::F16,
        K::F17 => KeyCode::F17,
        K::F18 => KeyCode::F18,
        K::F19 => KeyCode::F19,
        K::F20 => KeyCode::F20,
        K::F21 => KeyCode::F21,
        K::F22 => KeyCode::F22,
        K::F23 => KeyCode::F23,
        K::F24 => KeyCode::F24,
        K::ArrowUp => KeyCode::Up,
        K::ArrowDown => KeyCode::Down,
        K::ArrowLeft => KeyCode::Left,
        K::ArrowRight => KeyCode::Right,
        K::Space => KeyCode::Space,
        K::Enter => KeyCode::Return,
        K::Tab => KeyCode::Tab,
        K::Escape => KeyCode::Escape,
        K::Backspace => KeyCode::Backspace,
        K::Delete => KeyCode::Delete,
        K::Insert => KeyCode::Insert,
        K::Home => KeyCode::Home,
        K::End => KeyCode::End,
        K::PageUp => KeyCode::PageUp,
        K::PageDown => KeyCode::PageDown,
        K::Minus => KeyCode::Minus,
        K::Period => KeyCode::Period,
        K::Comma => KeyCode::Comma,
        K::Slash => KeyCode::Slash,
        K::Backslash => KeyCode::Backslash,
        K::Semicolon => KeyCode::Semicolon,
        K::Quote => KeyCode::Quote,
        K::Equals | K::Plus => KeyCode::Equal,
        K::OpenBracket => KeyCode::LeftBracket,
        K::CloseBracket => KeyCode::RightBracket,
        K::Backtick => KeyCode::Grave,
        _ => return None,
    })
}

/// Closes the wizard window. Requesting a repaint makes eframe apply the
/// queued viewport command even when the click was the last input event.
fn close_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_trigger_maps_a_bare_key() {
        let trigger = recorded_trigger(egui::Key::F24, egui::Modifiers::default());
        assert_eq!(trigger, Some(BTreeSet::from([KeyCode::F24])));
        let trigger = recorded_trigger(egui::Key::F13, egui::Modifiers::default());
        assert_eq!(trigger, Some(BTreeSet::from([KeyCode::F13])));
    }

    #[test]
    fn recorded_trigger_keeps_the_held_modifiers() {
        let modifiers = egui::Modifiers {
            alt: true,
            ctrl: true,
            shift: true,
            ..egui::Modifiers::default()
        };
        let trigger = recorded_trigger(egui::Key::A, modifiers);
        assert_eq!(
            trigger,
            Some(BTreeSet::from([
                KeyCode::LeftAlt,
                KeyCode::LeftControl,
                KeyCode::LeftShift,
                KeyCode::A,
            ]))
        );
    }

    #[test]
    fn recorded_trigger_maps_arrows_and_digits() {
        assert_eq!(
            recorded_trigger(egui::Key::ArrowUp, egui::Modifiers::default()),
            Some(BTreeSet::from([KeyCode::Up]))
        );
        assert_eq!(
            recorded_trigger(egui::Key::Num5, egui::Modifiers::default()),
            Some(BTreeSet::from([KeyCode::Digit5]))
        );
    }

    #[test]
    fn recorded_trigger_ignores_keys_without_a_key_code() {
        assert_eq!(
            recorded_trigger(egui::Key::Copy, egui::Modifiers::default()),
            None
        );
    }

    #[test]
    fn progress_segments_split_the_bar_evenly() {
        let area = Rect::from_min_size(egui::Pos2::ZERO, vec2(100.0, PROGRESS_HEIGHT));
        let segments = progress_segments(area, 4, 4.0);
        assert_eq!(segments.len(), 4);
        // 100 = 4 segments + 3 gaps of 4 -> 22 per segment.
        for segment in &segments {
            assert!((segment.width() - 22.0).abs() < 0.001, "{segment:?}");
            assert_eq!(segment.height(), PROGRESS_HEIGHT);
        }
        assert_eq!(segments[0].left(), 0.0);
        assert_eq!(segments[0].right(), 22.0);
        assert_eq!(segments[1].left(), 26.0);
        // The bar never extends past the area.
        let last = segments.last().copied().unwrap_or(area);
        assert!(last.right() <= area.right() + 0.001);
        // A single step fills the whole width; an empty count yields nothing.
        let one = progress_segments(area, 1, 4.0);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].width(), 100.0);
        assert!(progress_segments(area, 0, 4.0).is_empty());
        // A zero width bar degrades to zero-width segments.
        let flat = Rect::from_min_size(egui::Pos2::ZERO, vec2(0.0, PROGRESS_HEIGHT));
        assert!(
            progress_segments(flat, 4, 6.0)
                .iter()
                .all(|segment| segment.width() == 0.0)
        );
    }
}
