//! Settings window (M5-1, M5-7): the eight-tab eframe window, instant save,
//! daemon reload notification, system theme and remembered layout.
//!
//! [`open_settings`] is the entry point the app dispatch calls for `--settings`
//! and for the tray's "Open Settings". Every edit is written to `settings.json`
//! immediately (`save_settings`, atomic temp file + rename) and the daemon is
//! asked to reload through `loop://internal/reload`; a failed notification is
//! logged and left to the daemon's file watcher. There is no Apply button.

pub mod actions;
pub mod editors;
pub mod live_preview;
pub mod recorder;
pub mod session;
pub mod state;
pub mod syskeys;
pub mod tabs;
pub mod theme;
// M5-10 / docs/09 U-01, U-02, U-10: settings validation (lane L2).
pub mod validation;
pub mod warnings;
pub mod widgets;

use crate::i18n::{t, tf};
use crate::settings::editors::{ActionSlot, EditorKind};
use crate::settings::session::{RecorderTarget, Session};
use crate::settings::state::{UiStateStore, WindowBounds};
use crate::settings::tabs::{Tab, TabContext};
use crate::settings::warnings::WarningSet;
use eframe::egui::{self, RichText};
use loop_core::action::{
    CustomWindowActionAnchor, CustomWindowActionPositionMode, CustomWindowActionSizeMode,
    CustomWindowActionUnit, WindowAction,
};
use loop_core::config::{ConfigError, Settings, save_settings};
use loop_core::direction::WindowDirection;
use loop_core::keycode::KeyCode;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use std::time::Instant;

/// The window title (docs/09 U-12).
pub const WINDOW_TITLE: &str = "Loop4Win Settings";
/// App id / window class name used to find an open settings window again.
pub const WINDOW_APP_ID: &str = "Loop4WinSettingsWindow";
/// The request the daemon answers by reloading `settings.json` (docs/06 §15.1).
pub const RELOAD_REQUEST: &str = "loop://internal/reload";

/// Opens the settings window for `settings_path` and blocks until it closes.
///
/// Every edit is saved as it is made, so closing the window never needs an
/// "Apply" step.
pub fn open_settings(settings_path: PathBuf) -> anyhow::Result<()> {
    let mut app = SettingsApp::new(settings_path, state::ui_state_path());
    // Resolve `language` (`"system"` asks the Windows UI language) before
    // the window is built so the very first frame is already translated.
    crate::i18n::init(&app.store.settings().language);
    let options = eframe::NativeOptions {
        viewport: app.viewport(),
        ..Default::default()
    };
    eframe::run_native(
        &t(WINDOW_TITLE),
        options,
        Box::new(move |cc| {
            app.install(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
    .map_err(|error| anyhow::anyhow!("failed to open the settings window: {error}"))
}

// ---------------------------------------------------------------------------
// Settings file
// ---------------------------------------------------------------------------

/// The settings document on disk plus the save and reset helpers.
#[derive(Debug)]
pub struct SettingsStore {
    path: PathBuf,
    settings: Settings,
}

impl SettingsStore {
    /// Loads `path` (`loop_core::config::load_settings`), falling back to the
    /// defaults on any problem.
    pub fn load(path: PathBuf) -> Self {
        let settings = loop_core::config::load_settings(&path);
        Self { path, settings }
    }

    /// The `settings.json` this window edits.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The settings being edited.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The settings being edited.
    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    /// Writes the settings atomically (`settings.json.tmp` then rename).
    pub fn save(&self) -> Result<(), ConfigError> {
        save_settings(&self.path, &self.settings)
    }

    /// The "Reset to defaults" action: deletes `settings.json` and resets the
    /// in-memory document. The daemon treats a removed file as a reset and
    /// writes the default configuration on reload (docs/09 U-12).
    pub fn reset_to_defaults(&mut self) -> std::io::Result<()> {
        self.settings = Settings::default();
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Re-reads `settings.json`.
    pub fn reload(&mut self) {
        self.settings = loop_core::config::load_settings(&self.path);
    }
}

/// Whether a change may be written to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveDecision {
    /// The change can be saved.
    Save,
    /// Saving is blocked; the message explains why.
    Blocked(String),
}

/// Applies the validation rules to a change: only errors block the save,
/// warnings are shown in red but saved anyway (docs/09 U-10).
pub fn save_decision(warnings: &WarningSet) -> SaveDecision {
    match warnings.first_error() {
        Some(error) => SaveDecision::Blocked(error.message.clone()),
        None => SaveDecision::Save,
    }
}

// ---------------------------------------------------------------------------
// Daemon reload notification
// ---------------------------------------------------------------------------

/// Sends [`RELOAD_REQUEST`] to the daemon from a worker thread, so the window
/// never blocks on the named pipe. Bursts (a slider drag) coalesce into one
/// request; the sender sits behind a [`Mutex`] so `&self` can queue one.
#[derive(Debug)]
pub struct ReloadNotifier {
    sender: Option<Mutex<Sender<()>>>,
}

impl ReloadNotifier {
    /// Starts the worker thread; without a thread the notifier is a no-op and
    /// the daemon's file watcher picks changes up.
    pub fn spawn() -> Self {
        let (sender, receiver) = channel::<()>();
        let worker = std::thread::Builder::new()
            .name("loop-settings-reload".to_string())
            .spawn(move || {
                while receiver.recv().is_ok() {
                    while receiver.try_recv().is_ok() {}
                    match loop_win::ipc::send_request(RELOAD_REQUEST) {
                        Ok(response) => tracing::debug!("daemon reload response: {response}"),
                        Err(error) => tracing::warn!(
                            "could not notify the daemon to reload ({error:#}); \
                             the settings file watcher picks the change up"
                        ),
                    }
                }
            });
        match worker {
            Ok(_) => Self {
                sender: Some(Mutex::new(sender)),
            },
            Err(error) => {
                tracing::warn!("could not start the settings reload worker: {error}");
                Self { sender: None }
            }
        }
    }

    /// Queues one reload request; never blocks.
    pub fn notify(&self) {
        if let Some(sender) = &self.sender
            && let Ok(sender) = sender.lock()
        {
            let _ = sender.send(());
        }
    }
}
// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

/// Width of the sidebar in logical points.
pub const SIDEBAR_WIDTH: f32 = 230.0;
/// Height of the bottom status bar in logical points.
pub const STATUS_BAR_HEIGHT: f32 = 36.0;
/// How often the window re-checks the Windows light/dark setting and accent.
const THEME_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// The eframe application behind the settings window.
pub struct SettingsApp {
    store: SettingsStore,
    session: Session,
    ui_state: UiStateStore,
    notifier: ReloadNotifier,
    /// Set when a tab, the picker or an editor changed `settings`.
    pending_save: bool,
    theme_applied: bool,
    /// The light/dark flag, system accent and accent settings last applied to
    /// the window.
    applied_theme: Option<ThemeState>,
    /// When the theme was last re-checked.
    theme_checked: Instant,
}

/// The theme inputs last applied to the window: the system light/dark flag and
/// accent plus the accent settings that may override the system accent.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ThemeState {
    light: bool,
    system_accent: egui::Color32,
    accent_mode: String,
    custom_accent_color: String,
}

impl ThemeState {
    /// Reads the system light/dark flag and accent alongside `settings`.
    fn current(settings: &Settings) -> Self {
        Self {
            light: theme::system_is_light(),
            system_accent: theme::system_accent(),
            accent_mode: settings.accent_color_mode.clone(),
            custom_accent_color: settings.custom_accent_color.clone(),
        }
    }

    /// Whether `settings` selects a different accent than this state.
    fn accent_settings_changed(&self, settings: &Settings) -> bool {
        self.accent_mode != settings.accent_color_mode
            || self.custom_accent_color != settings.custom_accent_color
    }
}

impl SettingsApp {
    /// Builds the window state for `settings_path`; the layout is read from
    /// `ui_state_path` (or kept in memory when there is none).
    pub fn new(settings_path: PathBuf, ui_state_path: Option<PathBuf>) -> Self {
        let store = SettingsStore::load(settings_path);
        let ui_state = UiStateStore::load(ui_state_path);
        let tab = Tab::from_key(&ui_state.state().tab).unwrap_or(Tab::RadialMenu);
        Self {
            store,
            session: Session::new(tab),
            ui_state,
            notifier: ReloadNotifier::spawn(),
            pending_save: false,
            theme_applied: false,
            applied_theme: None,
            theme_checked: Instant::now(),
        }
    }

    /// The viewport the window opens with: title, brand icon, remembered size
    /// and position.
    pub fn viewport(&self) -> egui::ViewportBuilder {
        let window = self.ui_state.state().window;
        let dark = !theme::system_is_light();
        let accent_argb = theme::accent_argb_for_settings(self.store.settings(), dark);
        let mut viewport = egui::ViewportBuilder::default()
            .with_title(t(WINDOW_TITLE))
            .with_app_id(WINDOW_APP_ID)
            .with_inner_size([window.width, window.height])
            .with_min_inner_size(state::MIN_SIZE)
            .with_icon(egui::IconData {
                rgba: loop_win::brand::loop_mark_rgba(64, accent_argb),
                width: 64,
                height: 64,
            });
        if let Some(position) = window.position() {
            viewport = viewport.with_position(position);
        }
        viewport
    }

    /// Applies the theme for the current settings; called once when the window
    /// is created.
    pub fn install(&mut self, ctx: &egui::Context) {
        theme::apply_for(ctx, self.store.settings());
        self.applied_theme = Some(ThemeState::current(self.store.settings()));
        self.theme_checked = Instant::now();
        crate::i18n::fonts::install(ctx);
        self.theme_applied = true;
    }

    /// Re-applies the theme when the accent mode or custom colour changed
    /// (immediately on the next frame) or when the Windows light/dark setting
    /// or the system accent changed; the system is polled at most every
    /// [`THEME_CHECK_INTERVAL`].
    fn refresh_theme(&mut self, ctx: &egui::Context) {
        let settings = self.store.settings();
        let settings_changed = self
            .applied_theme
            .as_ref()
            .is_none_or(|applied| applied.accent_settings_changed(settings));
        let poll_due = self.theme_checked.elapsed() >= THEME_CHECK_INTERVAL;
        if !settings_changed && !poll_due {
            return;
        }
        let current = ThemeState::current(settings);
        let changed = self.applied_theme.as_ref() != Some(&current);
        if changed {
            theme::apply_for(ctx, settings);
        }
        if poll_due {
            self.theme_checked = Instant::now();
        }
        if changed {
            self.applied_theme = Some(current);
            // Keep the window icon tinted with the selected accent (`docs/09` U-22).
            let dark = !self.applied_theme.as_ref().is_some_and(|state| state.light);
            let accent_argb = theme::accent_argb_for_settings(settings, dark);
            ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(
                egui::IconData {
                    rgba: loop_win::brand::loop_mark_rgba(64, accent_argb),
                    width: 64,
                    height: 64,
                },
            ))));
            ctx.request_repaint();
        }
    }

    /// The sidebar: the eight tabs in `Tab::ALL` order top to bottom, with the
    /// version line at the bottom.
    fn tab_bar(&mut self, ctx: &egui::Context) {
        let light = !ctx.style().visuals.dark_mode;
        egui::SidePanel::left("loop-settings-tabs")
            .resizable(false)
            .exact_width(SIDEBAR_WIDTH)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::sidebar_bg(light)))
            .show(ctx, |ui| {
                // A hairline instead of the hard panel separator.
                let panel = ui.max_rect();
                ui.painter().vline(
                    panel.right() - 0.5,
                    panel.y_range(),
                    egui::Stroke::new(1.0_f32, theme::divider(light)),
                );
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 12,
                        top: 16,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        for tab in tabs::SIDEBAR_TABS {
                            if widgets::sidebar_item(ui, tab, self.session.tab == tab) {
                                self.session.tab = tab;
                                self.ui_state.set_tab(tab.key());
                            }
                        }
                        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(format!("Loop v{}", env!("CARGO_PKG_VERSION")))
                                    .size(12.0)
                                    .color(theme::muted_text(light)),
                            );
                        });
                    });
            });
    }

    /// The bottom status line: a status dot, the last save result and the
    /// config path.
    /// The flat bottom status line: a success dot, the last save result or
    /// the autosave note and, when the window is wide, the config path.
    fn status_bar(&mut self, ctx: &egui::Context) {
        let light = !ctx.style().visuals.dark_mode;
        egui::TopBottomPanel::bottom("loop-settings-status")
            .show_separator_line(false)
            .exact_height(STATUS_BAR_HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(theme::panel_bg(light))
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range(),
                    rect.top(),
                    egui::Stroke::new(1.0_f32, theme::divider(light)),
                );
                ui.horizontal_centered(|ui| {
                    let (text, error, _saved) = match &self.session.status {
                        Some(status) => (status.text.clone(), status.error, true),
                        None => (t("Changes are saved as you make them."), false, false),
                    };
                    // Idle and saved states show the mint success dot; an
                    // error keeps the warning colour.
                    let dot_color = if error {
                        tabs::WARNING_COLOR
                    } else {
                        theme::success(light)
                    };
                    let path = self.store.path().display().to_string();
                    let available = ui.available_width().max(0.0);
                    // The path is only shown when there is room for it; the
                    // status text is truncated instead of pushing it out.
                    let show_path = available > 360.0;
                    let reserve = (available * 0.45).min(320.0);
                    let status_width = if show_path {
                        (available - reserve).max(120.0)
                    } else {
                        available
                    };
                    ui.allocate_ui_with_layout(
                        egui::vec2(status_width, 20.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let (dot, _) = ui
                                .allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot.center(), 4.0, dot_color);
                            let color = if error {
                                tabs::WARNING_COLOR
                            } else {
                                theme::muted_text(light)
                            };
                            ui.add(
                                egui::Label::new(RichText::new(text).size(12.0).color(color))
                                    .truncate(),
                            );
                        },
                    );
                    if show_path {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(path)
                                        .monospace()
                                        .size(11.0)
                                        .color(theme::muted_text(light)),
                                )
                                .truncate(),
                            );
                        });
                    }
                });
            });
    }

    /// The selected tab's page; returns whether it changed `settings`.
    fn page(&mut self, ctx: &egui::Context, warnings: &WarningSet) -> bool {
        let tab = self.session.tab;
        let config_path = self.store.path().to_path_buf();
        let light = !ctx.style().visuals.dark_mode;
        let mut changed = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::panel_bg(light)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(tab.key())
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                left: 26,
                                right: 26,
                                top: 20,
                                bottom: 28,
                            })
                            .show(ui, |ui| {
                                let inner = ui.available_width().max(0.0);
                                ui.set_min_width(inner);
                                widgets::page_header(ui, tab);
                                ui.add_space(16.0);
                                let mut cx = TabContext {
                                    settings: self.store.settings_mut(),
                                    warnings,
                                    session: &mut self.session,
                                    config_path: &config_path,
                                    changed: false,
                                };
                                tabs::ui(ui, tab, &mut cx);
                                changed = cx.changed;
                            });
                    });
            });
        changed
    }

    /// Writes the settings when the change is valid, then notifies the daemon.
    fn commit(&mut self) {
        self.pending_save = false;
        let warnings = warnings::collect(&self.store.settings);
        match save_decision(&warnings) {
            SaveDecision::Blocked(reason) => {
                self.session
                    .fail(tf("Not saved: {reason}", &[("reason", &reason)]));
            }
            SaveDecision::Save => match self.store.save() {
                Ok(()) => {
                    self.session.note(tf(
                        "Saved {path}",
                        &[("path", &self.store.path().display().to_string())],
                    ));
                    self.notifier.notify();
                }
                Err(error) => {
                    self.session.fail(tf(
                        "Could not save the settings: {error}",
                        &[("error", &error.to_string())],
                    ));
                }
            },
        }
    }

    /// Deletes `settings.json`, resets the window to the defaults and tells the
    /// daemon to reload.
    fn reset(&mut self) {
        match self.store.reset_to_defaults() {
            Ok(()) => {
                self.session.forget_editors();
                self.session.stop_recording();
                self.notifier.notify();
                // The defaults use `language: "system"` again.
                crate::i18n::init(&self.store.settings.language);
                self.session.note(t(
                    "Deleted settings.json: the default settings are now active.",
                ));
            }
            Err(error) => {
                self.session.fail(tf(
                    "Could not delete settings.json: {error}",
                    &[("error", &error.to_string())],
                ));
            }
        }
    }

    /// Feeds the active recorder with this frame's keys (docs/05 §9.5).
    fn poll_recorder(&mut self, ctx: &egui::Context) {
        let Some(target) = self.session.recorder else {
            return;
        };
        // Modifier presses produce no egui events, so keep the frames coming.
        ctx.request_repaint();

        let events = ctx.input(|i| i.events.clone());
        let now = syskeys::poll();
        let newly = recorder::ModifierSides::newly_pressed(self.session.last_modifiers, now);
        self.session.last_modifiers = now;

        let escape = events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                }
            )
        });
        if escape {
            self.session.stop_recording();
            return;
        }

        let pressed = events.iter().find_map(|event| match event {
            egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } => Some((*key, *modifiers)),
            _ => None,
        });

        match target {
            RecorderTarget::Trigger => {
                if let Some((key, modifiers)) = pressed
                    && let Some(code) = recorder::trigger_key_from_press(key, modifiers, now)
                {
                    self.commit_trigger(BTreeSet::from([code]));
                    return;
                }
                if !newly.is_empty() {
                    self.session.trigger_recorder.note_pressed(&newly);
                }
                if let Some(keys) = self.session.trigger_recorder.note_released(&now.keycodes()) {
                    self.commit_trigger(keys);
                }
            }
            RecorderTarget::Keybind(index) => {
                let Some((key, modifiers)) = pressed else {
                    return;
                };
                if recorder::keycodes_for_press(key, modifiers, now).is_empty() {
                    return;
                }
                match recorder::keybind_from_press(key, modifiers, now) {
                    Some(recorded) => {
                        if editors::set_keybind_keys(&mut self.store.settings, index, recorded) {
                            self.pending_save = true;
                        }
                        self.session.stop_recording();
                    }
                    None => {
                        self.session.fail(t(
                            "A keybind needs a key besides the modifiers and holds at most 6 keys.",
                        ));
                        self.session.stop_recording();
                    }
                }
            }
        }
    }

    /// Applies a recorded trigger key; empty or oversized sets are refused.
    fn commit_trigger(&mut self, keys: BTreeSet<KeyCode>) {
        if editors::set_trigger_key(&mut self.store.settings, keys) {
            self.pending_save = true;
        } else {
            self.session.fail(t(
                "A trigger key holds 1 to 5 keys; the recorded keys were not applied.",
            ));
        }
        self.session.stop_recording();
    }
    /// The action picker window (docs/05 §9.5 `ActionPickerView`).
    fn picker_window(&mut self, ctx: &egui::Context) {
        let Some(mut picker) = self.session.picker.clone() else {
            return;
        };
        let mut open = true;
        let mut picked: Option<WindowDirection> = None;
        egui::Window::new(t("Choose an action"))
            .collapsible(false)
            .resizable(true)
            .default_size([360.0, 460.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut picker.search)
                        .hint_text(t("Search actions"))
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        for (title, entries) in actions::sections(&picker.search, picker.in_cycle) {
                            widgets::caption(ui, &t(title));
                            for entry in entries {
                                if ui
                                    .selectable_label(
                                        false,
                                        format!("{}   ({})", t(&entry.label), entry.key),
                                    )
                                    .clicked()
                                {
                                    picked = Some(entry.direction);
                                }
                            }
                            ui.add_space(6.0);
                        }
                    });
            });

        if let Some(direction) = picked {
            if let Some(kind) =
                editors::pick_direction(&mut self.store.settings, picker.slot.clone(), direction)
            {
                self.session
                    .open_editor_for(&mut self.store.settings, picker.slot, kind);
            }
            self.session.picker = None;
            self.pending_save = true;
        } else if open {
            self.session.picker = Some(picker);
        } else {
            self.session.picker = None;
        }
    }

    /// The custom / cycle / stash editor window.
    fn editor_window(&mut self, ctx: &egui::Context) {
        let Some(editor) = self.session.editor.clone() else {
            return;
        };
        let mut open = true;
        let mut changed = false;
        let mut done = false;
        let store = &mut self.store;
        let session = &mut self.session;
        egui::Window::new(t(editor.kind.title()))
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .open(&mut open)
            .show(ctx, |ui| {
                let Some(action) = editor.slot.action_mut(&mut store.settings) else {
                    widgets::note_line(
                        ui,
                        &t("This action links to another binding and is edited there. \
                             Pick a direct action to edit it here."),
                    );
                    return;
                };
                changed = match editor.kind {
                    EditorKind::Custom => custom_fields(ui, action),
                    EditorKind::Cycle => cycle_fields(ui, action, &editor.slot, session),
                    EditorKind::Stash => stash_fields(ui, action),
                };
                ui.add_space(6.0);
                if widgets::primary_button(ui, &t("Done")) {
                    done = true;
                }
            });
        if changed {
            self.pending_save = true;
        }
        if done || !open {
            self.session.editor = None;
        }
    }

    /// The "Reset to defaults" confirmation.
    fn reset_window(&mut self, ctx: &egui::Context) {
        if !self.session.confirm_reset {
            return;
        }
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new(t("Reset to defaults?"))
            .collapsible(false)
            .resizable(false)
            .default_width(380.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(t(
                            "This deletes settings.json and restores the default configuration in \
                             every tab. Keybinds, gestures and radial menu slots you added are lost.",
                        ))
                        .size(13.0),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("Cancel")).clicked() {
                        cancel = true;
                    }
                    if widgets::danger_button(ui, &t("Reset to defaults")) {
                        confirm = true;
                    }
                });
            });
        if confirm {
            self.session.confirm_reset = false;
            self.reset();
            ctx.request_repaint();
        } else if cancel || !open {
            self.session.confirm_reset = false;
        }
    }

    /// Mirrors the window rectangle into `ui-state.json` (throttled) and writes
    /// it at once when the window is closing.
    fn remember_layout(&mut self, ctx: &egui::Context) {
        let closing = ctx.input(|i| i.viewport().close_requested());
        let (outer, inner) = ctx.input(|i| {
            let viewport = i.viewport();
            (viewport.outer_rect, viewport.inner_rect)
        });
        if let (Some(outer), Some(inner)) = (outer, inner) {
            let mut bounds = WindowBounds::from_rect(outer);
            bounds.width = inner.width();
            bounds.height = inner.height();
            self.ui_state.observe(bounds.clamped());
        }
        self.ui_state.flush(closing, Instant::now());
    }
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.theme_applied {
            self.install(ctx);
        }
        self.refresh_theme(ctx);
        self.poll_recorder(ctx);

        let warnings = warnings::collect(&self.store.settings);
        self.tab_bar(ctx);
        self.status_bar(ctx);
        let changed = self.page(ctx, &warnings);
        self.picker_window(ctx);
        self.editor_window(ctx);
        self.reset_window(ctx);

        if changed {
            self.pending_save = true;
        }
        if self.pending_save {
            self.commit();
        }
        self.remember_layout(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.ui_state.flush(true, Instant::now());
    }
}
// ---------------------------------------------------------------------------
// Editor fields
// ---------------------------------------------------------------------------

/// A slider for an optional field: the value is written back only when the
/// slider moved.
fn option_slider(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<f64>,
    default: f64,
    max: f64,
    suffix: &str,
) -> bool {
    let mut current = value.unwrap_or(default);
    if tabs::slider(ui, label, &mut current, 0.0..=max, suffix) {
        *value = Some(current);
        true
    } else {
        false
    }
}

/// The optional name box shared by the custom, cycle and stash editors.
fn name_field(ui: &mut egui::Ui, action: &mut WindowAction) -> bool {
    let mut name = action.name.clone().unwrap_or_default();
    let changed = widgets::text_row(ui, &t("Name"), &mut name, 190.0);
    if changed {
        action.name = if name.trim().is_empty() {
            None
        } else {
            Some(name.trim().to_string())
        };
    }
    changed
}

/// Custom action fields: name, unit, position mode / anchors and size mode.
fn custom_fields(ui: &mut egui::Ui, action: &mut WindowAction) -> bool {
    let mut changed = name_field(ui, action);

    let mut unit = action.unit.unwrap_or(CustomWindowActionUnit::Percentage);
    if tabs::combo_row(
        ui,
        "custom-unit",
        "Unit",
        &mut unit,
        &[
            (CustomWindowActionUnit::Percentage, "Percent"),
            (CustomWindowActionUnit::Pixels, "Points"),
        ],
    ) {
        action.unit = Some(unit);
        changed = true;
    }
    let max = match unit {
        CustomWindowActionUnit::Percentage => 100.0,
        CustomWindowActionUnit::Pixels => 4000.0,
    };
    let suffix = match unit {
        CustomWindowActionUnit::Percentage => " %",
        CustomWindowActionUnit::Pixels => " pt",
    };

    widgets::card_heading(ui, &t("Position"), None);
    let mut position_mode = action
        .position_mode
        .unwrap_or(CustomWindowActionPositionMode::Generic);
    if tabs::combo_row(
        ui,
        "custom-position-mode",
        "Mode",
        &mut position_mode,
        &[
            (CustomWindowActionPositionMode::Generic, "Anchored"),
            (CustomWindowActionPositionMode::Coordinates, "Coordinates"),
        ],
    ) {
        action.position_mode = Some(position_mode);
        changed = true;
    }
    match position_mode {
        CustomWindowActionPositionMode::Generic => {
            let anchor = action.anchor.unwrap_or(CustomWindowActionAnchor::Center);
            let mut picked: Option<CustomWindowActionAnchor> = None;
            egui::Grid::new("custom-anchor-grid")
                .num_columns(3)
                .show(ui, |ui| {
                    for (index, option) in editors::CUSTOM_ANCHORS.iter().enumerate() {
                        if ui
                            .selectable_label(anchor == *option, t(editors::anchor_name(*option)))
                            .clicked()
                        {
                            picked = Some(*option);
                        }
                        if (index + 1) % 3 == 0 {
                            ui.end_row();
                        }
                    }
                });
            if let Some(option) = picked {
                action.anchor = Some(option);
                changed = true;
            }
        }
        CustomWindowActionPositionMode::Coordinates => {
            changed |= option_slider(ui, "X", &mut action.x_point, 0.0, max, suffix);
            changed |= option_slider(ui, "Y", &mut action.y_point, 0.0, max, suffix);
        }
    }

    widgets::card_heading(ui, &t("Size"), None);
    let mut size_mode = action
        .size_mode
        .unwrap_or(CustomWindowActionSizeMode::Custom);
    if tabs::combo_row(
        ui,
        "custom-size-mode",
        "Mode",
        &mut size_mode,
        &[
            (CustomWindowActionSizeMode::Custom, "Custom"),
            (
                CustomWindowActionSizeMode::PreserveSize,
                editors::size_mode_name(CustomWindowActionSizeMode::PreserveSize),
            ),
            (
                CustomWindowActionSizeMode::InitialSize,
                editors::size_mode_name(CustomWindowActionSizeMode::InitialSize),
            ),
        ],
    ) {
        action.size_mode = Some(size_mode);
        changed = true;
    }
    if size_mode == CustomWindowActionSizeMode::Custom {
        changed |= option_slider(ui, "Width", &mut action.width, 80.0, max, suffix);
        changed |= option_slider(ui, "Height", &mut action.height, 80.0, max, suffix);
    }

    changed
}

/// Stash action fields: name, anchor edge and unstashed size.
fn stash_fields(ui: &mut egui::Ui, action: &mut WindowAction) -> bool {
    let mut changed = name_field(ui, action);

    let anchor = action.anchor.unwrap_or(CustomWindowActionAnchor::TopLeft);
    let mut picked: Option<CustomWindowActionAnchor> = None;
    widgets::card_heading(ui, &t("Position"), None);
    egui::Grid::new("stash-anchor-grid")
        .num_columns(3)
        .show(ui, |ui| {
            for (index, option) in editors::STASH_ANCHORS.iter().enumerate() {
                if option.is_selectable() {
                    if ui
                        .selectable_label(anchor == *option, t(editors::anchor_name(*option)))
                        .clicked()
                    {
                        picked = Some(*option);
                    }
                } else {
                    ui.label(RichText::new(t("(not available)")).weak());
                }
                if (index + 1) % 3 == 0 {
                    ui.end_row();
                }
            }
        });
    if let Some(option) = picked {
        action.anchor = Some(option);
        changed = true;
    }
    let anchor = action.anchor.unwrap_or(CustomWindowActionAnchor::TopLeft);
    ui.label(tf(
        "Hides against the {edge}.",
        &[("edge", &t(editors::stash_edge_label(anchor)))],
    ));

    let mut position_mode = action
        .position_mode
        .unwrap_or(CustomWindowActionPositionMode::Generic);
    if tabs::combo_row(
        ui,
        "stash-position-mode",
        "Position mode",
        &mut position_mode,
        &[
            (CustomWindowActionPositionMode::Generic, "Anchored"),
            (CustomWindowActionPositionMode::Coordinates, "Coordinates"),
        ],
    ) {
        action.position_mode = Some(position_mode);
        changed = true;
    }
    if position_mode == CustomWindowActionPositionMode::Coordinates {
        changed |= option_slider(ui, "X", &mut action.x_point, 0.0, 4000.0, " pt");
        changed |= option_slider(ui, "Y", &mut action.y_point, 0.0, 4000.0, " pt");
    }

    widgets::card_heading(ui, &t("Unstashed Size"), None);
    let mut size_mode = action
        .size_mode
        .unwrap_or(CustomWindowActionSizeMode::Custom);
    if tabs::combo_row(
        ui,
        "stash-size-mode",
        "Mode",
        &mut size_mode,
        &[
            (CustomWindowActionSizeMode::Custom, "Custom"),
            (
                CustomWindowActionSizeMode::PreserveSize,
                editors::size_mode_name(CustomWindowActionSizeMode::PreserveSize),
            ),
        ],
    ) {
        action.size_mode = Some(size_mode);
        changed = true;
    }
    if size_mode == CustomWindowActionSizeMode::Custom {
        changed |= option_slider(ui, "Width", &mut action.width, 80.0, 4000.0, " pt");
        changed |= option_slider(ui, "Height", &mut action.height, 80.0, 4000.0, " pt");
    }

    changed
}

/// Cycle action fields: name and the ordered step list.
fn cycle_fields(
    ui: &mut egui::Ui,
    action: &mut WindowAction,
    slot: &ActionSlot,
    session: &mut Session,
) -> bool {
    let mut changed = name_field(ui, action);

    if ui.button(t("Add step")).clicked() && editors::add_cycle_step(action) {
        changed = true;
    }
    let count = action.cycle.as_ref().map_or(0, Vec::len);
    if count == 0 {
        widgets::note_line(
            ui,
            &t("Nothing to cycle through yet. Click \u{201c}Add step\u{201d} to add an action."),
        );
        return changed;
    }

    let mut move_request: Option<(usize, isize)> = None;
    let mut remove_request: Option<usize> = None;
    let mut pick_request: Option<ActionSlot> = None;
    if let Some(cycle) = action.cycle.as_mut() {
        for (index, step) in cycle.iter_mut().enumerate() {
            let label = format!("{}. {}", index + 1, t(&actions::target_label(&step.target)));
            widgets::inner_card(ui, |ui| {
                widgets::item_title(ui, &label);
                widgets::button_row(ui, |ui| {
                    if ui.button(t("Action\u{2026}")).clicked() {
                        pick_request = Some(slot.step(index));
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
    }

    if let Some(step_slot) = pick_request {
        session.open_picker(step_slot, true);
    }
    if let Some((index, delta)) = move_request
        && editors::move_cycle_step(action, index, delta)
    {
        changed = true;
    }
    if let Some(index) = remove_request
        && editors::remove_cycle_step(action, index)
    {
        changed = true;
    }
    changed
}

// ---------------------------------------------------------------------------
// Test helpers and tests
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod test_util {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A unique directory under `target/test-tmp` for one test.
    pub(crate) fn temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let sub = format!(
            "loop-app-settings-{name}-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        // `LOOP_TEST_TMP` overrides the default `<workspace>/target/test-tmp`.
        let base = std::env::var_os("LOOP_TEST_TMP")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp"));
        let dir = base.join(&sub);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::test_util::temp_dir;

    /// `warnings::collect` with the AltGr layout decision fixed.
    fn warnings_for(settings: &Settings) -> WarningSet {
        let issues = validation::validate_settings_with(settings, false);
        warnings::collect_from_issues(settings, &issues)
    }

    #[test]
    fn editing_a_field_writes_the_changed_json() {
        let dir = temp_dir("save");
        let path = dir.join("settings.json");
        let mut store = SettingsStore::load(path.clone());
        assert_eq!(store.settings(), &Settings::default());

        store.settings_mut().window_snapping = true;
        store.settings_mut().preview_padding = 14.0;
        store.save().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["windowSnapping"], true);
        assert_eq!(json["previewPadding"], 14.0);
        assert_eq!(json["version"], 1);
        // The atomic temp file is gone.
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["settings.json".to_string()]);

        // A second window reads the change back.
        assert!(SettingsStore::load(path).settings().window_snapping);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_to_defaults_deletes_the_config_file() {
        let dir = temp_dir("reset");
        let path = dir.join("settings.json");
        let mut store = SettingsStore::load(path.clone());
        store.settings_mut().window_snapping = true;
        store.save().unwrap();
        assert!(path.exists());

        store.reset_to_defaults().unwrap();
        assert!(!path.exists(), "settings.json is deleted, not rewritten");
        assert_eq!(store.settings(), &Settings::default());

        // A missing file is not an error either.
        store.reset_to_defaults().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_trigger_blocks_the_save_but_a_conflict_only_warns() {
        let mut settings = Settings::default();
        assert_eq!(save_decision(&warnings_for(&settings)), SaveDecision::Save);

        settings.keybinds[1].keys = settings.keybinds[0].keys.clone();
        let warnings = warnings_for(&settings);
        assert!(!warnings.is_empty());
        assert_eq!(save_decision(&warnings), SaveDecision::Save);

        settings.trigger_key = BTreeSet::new();
        let warnings = warnings_for(&settings);
        match save_decision(&warnings) {
            SaveDecision::Blocked(reason) => assert!(reason.contains("trigger")),
            SaveDecision::Save => panic!("an empty trigger key must not be saved"),
        }
    }

    #[test]
    fn the_window_opens_on_the_remembered_tab_and_size() {
        let dir = temp_dir("window");
        let settings_path = dir.join("settings.json");
        let ui_path = dir.join("ui-state.json");
        let state = state::UiState {
            window: WindowBounds {
                width: 1200.0,
                height: 820.0,
                x: Some(40.0),
                y: Some(20.0),
            },
            tab: "keybinds".to_string(),
        };
        state::save_ui_state(&ui_path, &state).unwrap();

        let app = SettingsApp::new(settings_path, Some(ui_path));
        assert_eq!(app.session.tab, Tab::Keybinds);
        assert_eq!(app.ui_state.state().window.width, 1200.0);
        let viewport = app.viewport();
        assert_eq!(viewport.inner_size, Some(egui::vec2(1200.0, 820.0)));
        assert_eq!(viewport.position, Some(egui::pos2(40.0, 20.0)));
        assert_eq!(viewport.title.as_deref(), Some(WINDOW_TITLE));
        assert_eq!(viewport.app_id.as_deref(), Some(WINDOW_APP_ID));

        // Without a remembered tab the first tab opens.
        let app = SettingsApp::new(dir.join("other.json"), None);
        assert_eq!(app.session.tab, Tab::RadialMenu);
        assert_eq!(app.ui_state.state().window, WindowBounds::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_window_title_and_reload_request_match_the_document() {
        assert_eq!(WINDOW_TITLE, "Loop4Win Settings");
        assert_eq!(WINDOW_APP_ID, "Loop4WinSettingsWindow");
        assert_eq!(RELOAD_REQUEST, "loop://internal/reload");
    }
}
