//! Installer window: header, install location, options, status and actions.
//!
//! The visual language follows `design/loop-visual-refresh`: flat solid
//! surfaces, 1 px borders, 12 px card corners and 8 px control corners, with
//! the fixed lilac Loop brand accent.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Rect, Response,
    RichText, Sense, Shape, Stroke, StrokeKind, Visuals, Widget, WidgetInfo, WidgetType,
};

use crate::install::{self, InstallOptions, InstallReport};

/// Window and taskbar title of the installer.
pub const WINDOW_TITLE: &str = "Loop4Win 安装程序";

const APP_NAME: &str = "Loop4Win";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Card corner radius from the design tokens.
const CARD_RADIUS: u8 = 12;
/// Control (button, input, banner) corner radius from the design tokens.
const CONTROL_RADIUS: u8 = 8;
/// Checkbox corner radius.
const CHECK_RADIUS: u8 = 4;
/// Header brand mark size in points.
const MARK_SIZE: f32 = 48.0;

// Brand mark colours are fixed (independent of the Windows accent colour), as
// specified by `design/loop-visual-refresh/icons/loop-mark.svg`.
const MARK_TILE: Color32 = Color32::from_rgb(0x21, 0x17, 0x2B);
const MARK_RING: Color32 = Color32::from_rgb(0xB6, 0x5C, 0xEB);
const MARK_PANES: Color32 = Color32::from_rgb(0xF4, 0xEF, 0xF8);

/// Background install phase shared between the UI thread and the worker.
#[derive(Clone, Debug)]
enum Phase {
    Idle,
    Installing,
    Finished(Result<InstallReport, String>),
}

fn read_phase(state: &Arc<Mutex<Phase>>) -> Phase {
    state
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or(Phase::Idle)
}

/// Linear blend of two opaque colours (`t = 0` is `a`, `t = 1` is `b`).
fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |x: u8, y: u8| {
        let value = f32::from(x) + (f32::from(y) - f32::from(x)) * t;
        value.round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
    )
}

/// Flat colour palette from `design/loop-visual-refresh/design-tokens.json`.
#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
}

impl Palette {
    fn of(ui: &egui::Ui) -> Self {
        Self {
            dark: ui.visuals().dark_mode,
        }
    }

    /// Page background.
    fn page(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x17, 0x19, 0x1D)
        } else {
            Color32::from_rgb(0xF3, 0xF4, 0xF7)
        }
    }

    /// Card surface.
    fn card(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x20, 0x22, 0x28)
        } else {
            Color32::WHITE
        }
    }

    /// Secondary row / control surface.
    fn elevated(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x27, 0x2A, 0x31)
        } else {
            Color32::from_rgb(0xF7, 0xF8, 0xFA)
        }
    }

    /// 1 px border.
    fn border(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x2E, 0x32, 0x3A)
        } else {
            Color32::from_rgb(0xE2, 0xE5, 0xEB)
        }
    }

    /// Primary text.
    fn text(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0xF0, 0xF2, 0xF6)
        } else {
            Color32::from_rgb(0x1C, 0x1E, 0x23)
        }
    }

    /// Secondary text.
    fn muted(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x9A, 0xA3, 0xB2)
        } else {
            Color32::from_rgb(0x6B, 0x72, 0x80)
        }
    }

    /// Fixed brand lilac accent (static in the installer).
    fn accent(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0xB6, 0x5C, 0xEB)
        } else {
            Color32::from_rgb(0x8B, 0x35, 0xBD)
        }
    }

    fn success(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x4A, 0xD0, 0x7B)
        } else {
            Color32::from_rgb(0x1E, 0x8E, 0x3E)
        }
    }

    fn warning(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0xE8, 0xA0, 0x4D)
        } else {
            Color32::from_rgb(0xB4, 0x5F, 0x06)
        }
    }

    fn danger(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0xF0, 0x6B, 0x5E)
        } else {
            Color32::from_rgb(0xC0, 0x39, 0x2B)
        }
    }

    /// Control track (checkbox fill, pressed primary surfaces).
    fn track(self) -> Color32 {
        if self.dark {
            Color32::from_rgb(0x33, 0x37, 0x40)
        } else {
            Color32::from_rgb(0xE4, 0xE7, 0xED)
        }
    }
}

/// Applies the installer style (light or dark, following the Windows app
/// theme) to `ctx`.
pub fn apply_style(ctx: &egui::Context) {
    let dark = !loop_win::apps_use_light_theme();
    let p = Palette { dark };
    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.panel_fill = p.page();
    visuals.window_fill = p.card();
    visuals.window_stroke = Stroke::new(1.0_f32, p.border());
    visuals.window_corner_radius = CornerRadius::same(CARD_RADIUS);
    visuals.menu_corner_radius = CornerRadius::same(CONTROL_RADIUS);
    visuals.extreme_bg_color = p.track();
    visuals.faint_bg_color = p.elevated();
    visuals.code_bg_color = p.elevated();
    visuals.selection.bg_fill = blend(p.page(), p.accent(), if dark { 0.45 } else { 0.30 });
    visuals.selection.stroke = Stroke::new(1.0_f32, p.text());
    visuals.hyperlink_color = p.accent();

    let control = CornerRadius::same(CONTROL_RADIUS);
    visuals.widgets.noninteractive = egui::style::WidgetVisuals {
        bg_fill: p.card(),
        weak_bg_fill: p.card(),
        bg_stroke: Stroke::new(1.0_f32, p.border()),
        fg_stroke: Stroke::new(1.0_f32, p.text()),
        corner_radius: control,
        expansion: 0.0,
    };
    visuals.widgets.inactive = egui::style::WidgetVisuals {
        bg_fill: p.elevated(),
        weak_bg_fill: p.elevated(),
        bg_stroke: Stroke::new(1.0_f32, p.border()),
        fg_stroke: Stroke::new(1.0_f32, p.text()),
        corner_radius: control,
        expansion: 0.0,
    };
    visuals.widgets.hovered = egui::style::WidgetVisuals {
        bg_fill: blend(p.elevated(), p.accent(), 0.14),
        weak_bg_fill: blend(p.elevated(), p.accent(), 0.14),
        bg_stroke: Stroke::new(1.0_f32, blend(p.border(), p.accent(), 0.60)),
        fg_stroke: Stroke::new(1.0_f32, p.text()),
        corner_radius: control,
        expansion: 0.0,
    };
    visuals.widgets.active = egui::style::WidgetVisuals {
        bg_fill: blend(p.elevated(), p.accent(), 0.24),
        weak_bg_fill: blend(p.elevated(), p.accent(), 0.24),
        bg_stroke: Stroke::new(1.0_f32, p.accent()),
        fg_stroke: Stroke::new(1.0_f32, p.text()),
        corner_radius: control,
        expansion: 0.0,
    };
    visuals.widgets.open = visuals.widgets.inactive;

    let mut style = egui::Style {
        visuals,
        ..egui::Style::default()
    };
    // 8 px spacing base.
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(16.0, 8.0);
    style.spacing.interact_size = egui::vec2(40.0, 36.0);
    style.spacing.icon_width = 20.0;
    style.spacing.icon_spacing = 8.0;
    style.spacing.indent = 16.0;
    style.spacing.window_margin = Margin::same(16);
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.foreground_color = true;
    style.spacing.scroll.dormant_handle_opacity = 0.35;
    style.text_styles = [
        (
            egui::TextStyle::Heading,
            egui::FontId::new(22.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Body,
            egui::FontId::new(14.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Button,
            egui::FontId::new(14.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Small,
            egui::FontId::new(12.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Monospace,
            egui::FontId::new(12.5, egui::FontFamily::Monospace),
        ),
    ]
    .into_iter()
    .collect();
    ctx.set_style(style);
}

/// The installer application.
pub struct SetupApp {
    payload_available: bool,
    payload: &'static [(&'static str, &'static [u8])],
    install_dir: Result<PathBuf, String>,
    data_root: Option<PathBuf>,
    options: InstallOptions,
    phase: Arc<Mutex<Phase>>,
}

impl SetupApp {
    /// Builds the app from the embedded payload flag and files.
    pub fn new(payload_available: bool, payload: &'static [(&'static str, &'static [u8])]) -> Self {
        Self {
            payload_available,
            payload,
            install_dir: install::default_install_dir(),
            data_root: install::default_data_root(),
            options: InstallOptions::default(),
            phase: Arc::new(Mutex::new(Phase::Idle)),
        }
    }

    /// Runs the install on a worker thread so the window stays responsive.
    fn start_install(&mut self, ctx: &egui::Context) {
        if !self.payload_available || self.install_dir.is_err() {
            return;
        }
        let state = Arc::clone(&self.phase);
        {
            let Ok(mut guard) = state.lock() else {
                return;
            };
            if matches!(*guard, Phase::Installing) {
                return;
            }
            *guard = Phase::Installing;
        }
        let options = self.options.clone();
        let payload = self.payload;
        let ctx = ctx.clone();
        let worker_state = Arc::clone(&state);
        let spawned = std::thread::Builder::new()
            .name("loop-setup-install".to_string())
            .spawn(move || {
                let result = install::install(payload, &options);
                if let Ok(mut guard) = worker_state.lock() {
                    *guard = Phase::Finished(result);
                }
                ctx.request_repaint();
            });
        if let Err(error) = spawned {
            if let Ok(mut guard) = state.lock() {
                *guard = Phase::Finished(Err(format!("无法启动安装线程：{error}")));
            }
        }
    }

    fn header(&self, ui: &mut egui::Ui) {
        let p = Palette::of(ui);
        ui.horizontal(|ui| {
            loop_mark(ui, MARK_SIZE);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(APP_NAME).size(22.0).strong().color(p.text()));
                    chip(ui, &p, &format!("版本 {VERSION}"));
                });
                ui.add(
                    egui::Label::new(
                        RichText::new("为当前用户安装 Loop4Win，无需管理员权限。")
                            .size(13.0)
                            .color(p.muted()),
                    )
                    .wrap(),
                );
            });
        });
    }

    fn location_card(&self, ui: &mut egui::Ui) {
        let p = Palette::of(ui);
        card_frame(&p).show(ui, |ui| {
            fill_width(ui);
            ui.label(
                RichText::new("安装位置")
                    .size(14.0)
                    .strong()
                    .color(p.text()),
            );
            match &self.install_dir {
                Ok(dir) => {
                    Frame::new()
                        .fill(p.elevated())
                        .stroke(Stroke::new(1.0_f32, p.border()))
                        .corner_radius(CornerRadius::same(CONTROL_RADIUS))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            fill_width(ui);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(dir.display().to_string())
                                        .monospace()
                                        .size(13.0)
                                        .color(p.text()),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                        });
                }
                Err(error) => {
                    banner(ui, &p, error, p.danger());
                }
            }
            let data_hint = match &self.data_root {
                Some(root) => format!(
                    "配置与状态保留在 {}（settings.json、日志、更新），升级时会保留。",
                    root.display()
                ),
                None => {
                    "配置与状态保留在 %APPDATA%\\Loop（settings.json、日志、更新），升级时会保留。"
                        .to_string()
                }
            };
            ui.add(egui::Label::new(RichText::new(data_hint).size(12.0).color(p.muted())).wrap());
        });
    }

    fn options_card(&mut self, ui: &mut egui::Ui, enabled: bool) {
        let p = Palette::of(ui);
        card_frame(&p).show(ui, |ui| {
            fill_width(ui);
            ui.label(
                RichText::new("安装选项")
                    .size(14.0)
                    .strong()
                    .color(p.text()),
            );
            ui.add_enabled(
                enabled,
                FlatCheckbox::new(
                    &mut self.options.create_start_menu_shortcut,
                    "创建开始菜单快捷方式",
                ),
            );
            ui.add_enabled(
                enabled,
                FlatCheckbox::new(&mut self.options.register_protocol, "注册 loop:// 协议"),
            );
            ui.add_enabled(
                enabled,
                FlatCheckbox::new(&mut self.options.add_to_user_path, "添加到用户 PATH"),
            );
            ui.add_enabled(
                enabled,
                FlatCheckbox::new(&mut self.options.launch_after_install, "安装后启动 Loop"),
            );
        });
    }

    fn status_ui(&self, ui: &mut egui::Ui, phase: &Phase) {
        let p = Palette::of(ui);
        if !self.payload_available {
            banner(ui, &p, install::PAYLOAD_MISSING_MESSAGE, p.danger());
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "请先运行 scripts\\package.ps1（或设置 LOOP_PAYLOAD_DIR）重新生成带安装负载的 Loop4WinSetup.exe。",
                    )
                    .size(12.0)
                    .color(p.muted()),
                )
                .wrap(),
            );
            return;
        }
        match phase {
            Phase::Idle => {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "点击“安装”开始。安装会覆盖程序文件，但不会修改已有的设置、配置和日志。",
                        )
                        .size(13.0)
                        .color(p.muted()),
                    )
                    .wrap(),
                );
            }
            Phase::Installing => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(16.0).color(p.accent()));
                    ui.label(RichText::new("正在安装…").size(13.0).color(p.text()));
                });
            }
            Phase::Finished(Ok(report)) => {
                banner(
                    ui,
                    &p,
                    &format!("安装完成：{}", report.install_dir.display()),
                    p.success(),
                );
                if report.launched {
                    ui.add_space(8.0);
                    ui.label(RichText::new("已启动 Loop。").size(13.0).color(p.muted()));
                }
                if !report.warnings.is_empty() {
                    ui.add_space(8.0);
                    for warning in &report.warnings {
                        banner(ui, &p, &format!("警告：{warning}"), p.warning());
                        ui.add_space(8.0);
                    }
                }
            }
            Phase::Finished(Err(error)) => {
                banner(ui, &p, "安装失败", p.danger());
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(RichText::new(error.as_str()).size(13.0).color(p.danger()))
                        .wrap(),
                );
            }
        }
    }
}

impl eframe::App for SetupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let phase = read_phase(&self.phase);
        let installing = matches!(phase, Phase::Installing);
        let dark = ctx.style().visuals.dark_mode;
        let p = Palette { dark };

        let mut start_install = false;
        let mut close_window = false;

        egui::TopBottomPanel::bottom("actions")
            .frame(
                Frame::new()
                    .fill(p.page())
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(ctx, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match &phase {
                    Phase::Installing => {
                        ui.add_enabled(false, FlatButton::secondary("取消"));
                    }
                    Phase::Finished(Ok(_)) => {
                        if ui.add(FlatButton::primary("完成")).clicked() {
                            close_window = true;
                        }
                    }
                    Phase::Idle | Phase::Finished(Err(_)) => {
                        let can_install = self.payload_available && self.install_dir.is_ok();
                        if ui
                            .add_enabled(can_install, FlatButton::primary("安装"))
                            .clicked()
                        {
                            start_install = true;
                        }
                        if ui.add(FlatButton::secondary("取消")).clicked() {
                            close_window = true;
                        }
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.page())
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        self.header(ui);
                        ui.add_space(16.0);
                        self.location_card(ui);
                        ui.add_space(16.0);
                        self.options_card(ui, !installing);
                        ui.add_space(16.0);
                        self.status_ui(ui, &phase);
                    });
            });

        if start_install {
            self.start_install(ctx);
        }
        if close_window {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn card_frame(p: &Palette) -> Frame {
    Frame::new()
        .fill(p.card())
        .stroke(Stroke::new(1.0_f32, p.border()))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::symmetric(16, 16))
}

fn fill_width(ui: &mut egui::Ui) {
    let width = ui.available_width().max(0.0);
    ui.set_min_width(width);
}

/// A tinted, flat banner used for success, warning and error messages.
fn banner(ui: &mut egui::Ui, p: &Palette, text: &str, color: Color32) {
    let fill_tint = if p.dark { 0.18 } else { 0.10 };
    let stroke_tint = if p.dark { 0.40 } else { 0.28 };
    Frame::new()
        .fill(blend(p.page(), color, fill_tint))
        .stroke(Stroke::new(1.0_f32, blend(p.page(), color, stroke_tint)))
        .corner_radius(CornerRadius::same(CONTROL_RADIUS))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            fill_width(ui);
            ui.horizontal(|ui| {
                let (dot_rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 4.0, color);
                ui.add(egui::Label::new(RichText::new(text).size(13.0).color(color)).wrap());
            });
        });
}

/// Small rounded metadata pill (used for the version next to the app name).
fn chip(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(12.0), p.muted());
    let size = galley.size() + egui::vec2(16.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(CONTROL_RADIUS),
        p.elevated(),
        Stroke::new(1.0_f32, p.border()),
        StrokeKind::Inside,
    );
    let text_pos = rect.center() - galley.size() * 0.5;
    painter.galley(text_pos, galley, p.muted());
}

/// Paints the Loop brand mark: an 8-segment round-capped ring around four
/// small rounded window panes, on a dark purple-tinted rounded tile. Geometry
/// is scaled from the 128-unit `loop-mark.svg` viewBox.
fn loop_mark(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    let scale = size / 128.0;
    let painter = ui.painter();
    let tile_radius = CornerRadius::same((34.0 * scale).round().clamp(0.0, 255.0) as u8);
    painter.rect_filled(rect, tile_radius, MARK_TILE);

    let center = rect.center();
    let ring_radius = 42.0 * scale;
    let ring_width = 9.0 * scale;
    let half_width = ring_width * 0.5;
    // SVG dash pattern `23 10` on a radius-42 circle: 8 dashes, one per 45°.
    let dash_angle = 23.0 / 42.0;
    let period = std::f32::consts::TAU / 8.0;
    let start = -std::f32::consts::FRAC_PI_2;
    for segment in 0..8 {
        let angle0 = start + period * segment as f32;
        let mut points = Vec::with_capacity(9);
        for step in 0..=8 {
            let angle = angle0 + dash_angle * (step as f32 / 8.0);
            points.push(center + egui::vec2(angle.cos() * ring_radius, angle.sin() * ring_radius));
        }
        if let (Some(&cap_start), Some(&cap_end)) = (points.first(), points.last()) {
            painter.add(Shape::line(points, Stroke::new(ring_width, MARK_RING)));
            // Round caps, matching `stroke-linecap="round"` in the SVG.
            painter.circle_filled(cap_start, half_width, MARK_RING);
            painter.circle_filled(cap_end, half_width, MARK_RING);
        }
    }

    let pane_size = 13.0 * scale;
    let pane_radius = CornerRadius::same((3.0 * scale).round().max(1.0) as u8);
    for (x, y) in [(49.0, 49.0), (66.0, 49.0), (49.0, 66.0), (66.0, 66.0)] {
        let min = rect.min + egui::vec2(x * scale, y * scale);
        painter.rect_filled(
            Rect::from_min_size(min, egui::vec2(pane_size, pane_size)),
            pane_radius,
            MARK_PANES,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ButtonKind {
    Primary,
    Secondary,
}

/// Flat rounded button with hover, pressed, disabled and keyboard focus states.
struct FlatButton<'a> {
    label: &'a str,
    kind: ButtonKind,
}

impl<'a> FlatButton<'a> {
    fn primary(label: &'a str) -> Self {
        Self {
            label,
            kind: ButtonKind::Primary,
        }
    }

    fn secondary(label: &'a str) -> Self {
        Self {
            label,
            kind: ButtonKind::Secondary,
        }
    }
}

impl Widget for FlatButton<'_> {
    fn ui(self, ui: &mut egui::Ui) -> Response {
        let p = Palette::of(ui);
        let enabled = ui.is_enabled();
        let text_color = match (self.kind, enabled) {
            (ButtonKind::Primary, true) => Color32::WHITE,
            (ButtonKind::Primary, false) => blend(p.muted(), p.track(), 0.35),
            (ButtonKind::Secondary, true) => p.text(),
            (ButtonKind::Secondary, false) => blend(p.muted(), p.elevated(), 0.50),
        };
        let galley = ui.painter().layout_no_wrap(
            self.label.to_owned(),
            FontId::proportional(14.0),
            text_color,
        );
        let padding = egui::vec2(24.0, 10.0);
        let min_size = egui::vec2(96.0, 40.0);
        let size = (galley.size() + padding * 2.0).max(min_size);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, self.label));
        if ui.is_rect_visible(rect) {
            let hovered = enabled && response.hovered();
            let pressed = enabled && response.is_pointer_button_down_on();
            let (fill, stroke) = match self.kind {
                ButtonKind::Primary => {
                    let base = p.accent();
                    if !enabled {
                        (p.track(), Stroke::NONE)
                    } else if pressed {
                        (blend(base, Color32::BLACK, 0.14), Stroke::NONE)
                    } else if hovered {
                        (blend(base, Color32::WHITE, 0.12), Stroke::NONE)
                    } else {
                        (base, Stroke::NONE)
                    }
                }
                ButtonKind::Secondary => {
                    let base = p.elevated();
                    let border = p.border();
                    if !enabled {
                        (base, Stroke::new(1.0_f32, border))
                    } else if pressed {
                        (
                            blend(base, p.accent(), 0.20),
                            Stroke::new(1.0_f32, p.accent()),
                        )
                    } else if hovered {
                        (
                            blend(base, p.accent(), 0.12),
                            Stroke::new(1.0_f32, blend(border, p.accent(), 0.60)),
                        )
                    } else {
                        (base, Stroke::new(1.0_f32, border))
                    }
                }
            };
            let painter = ui.painter();
            painter.rect(
                rect,
                CornerRadius::same(CONTROL_RADIUS),
                fill,
                stroke,
                StrokeKind::Inside,
            );
            if response.has_focus() {
                painter.rect_stroke(
                    rect.expand(3.0),
                    CornerRadius::same(CONTROL_RADIUS + 3),
                    Stroke::new(2.0_f32, p.accent()),
                    StrokeKind::Middle,
                );
            }
            let text_pos = rect.center() - galley.size() * 0.5;
            painter.galley(text_pos, galley, text_color);
        }
        if enabled && response.hovered() {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    }
}

/// Square, 4 px rounded accent checkbox with a white check mark.
struct FlatCheckbox<'a> {
    checked: &'a mut bool,
    label: &'a str,
}

impl<'a> FlatCheckbox<'a> {
    fn new(checked: &'a mut bool, label: &'a str) -> Self {
        Self { checked, label }
    }
}

impl Widget for FlatCheckbox<'_> {
    fn ui(self, ui: &mut egui::Ui) -> Response {
        const BOX: f32 = 20.0;
        const ROW_HEIGHT: f32 = 32.0;
        const LABEL_GAP: f32 = 12.0;

        let p = Palette::of(ui);
        let enabled = ui.is_enabled();
        let label_color = if enabled {
            p.text()
        } else {
            blend(p.muted(), p.card(), 0.40)
        };
        let galley = ui.painter().layout_no_wrap(
            self.label.to_owned(),
            FontId::proportional(14.0),
            label_color,
        );
        let height = galley.size().y.max(ROW_HEIGHT);
        let width = BOX + LABEL_GAP + galley.size().x;
        let (rect, mut response) =
            ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
        if enabled && response.clicked() {
            *self.checked = !*self.checked;
            response.mark_changed();
        }
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::Checkbox, enabled, *self.checked, self.label)
        });
        if ui.is_rect_visible(rect) {
            let checked = *self.checked;
            let hovered = enabled && response.hovered();
            let box_rect = Rect::from_center_size(
                egui::pos2(rect.left() + BOX * 0.5, rect.center().y),
                egui::vec2(BOX, BOX),
            );
            let (fill, stroke) = if checked {
                let base = p.accent();
                if enabled {
                    let fill = if hovered {
                        blend(base, Color32::WHITE, 0.12)
                    } else {
                        base
                    };
                    (fill, Stroke::new(1.0_f32, fill))
                } else {
                    (
                        blend(base, p.card(), 0.50),
                        Stroke::new(1.0_f32, blend(base, p.card(), 0.40)),
                    )
                }
            } else if !enabled {
                (
                    blend(p.track(), p.card(), 0.50),
                    Stroke::new(1.0_f32, p.border()),
                )
            } else if hovered {
                (p.track(), Stroke::new(1.5_f32, p.accent()))
            } else {
                (
                    p.track(),
                    Stroke::new(1.0_f32, blend(p.track(), p.muted(), 0.35)),
                )
            };
            let painter = ui.painter();
            painter.rect(
                box_rect,
                CornerRadius::same(CHECK_RADIUS),
                fill,
                stroke,
                StrokeKind::Inside,
            );
            if checked {
                let check_color = if enabled {
                    Color32::WHITE
                } else {
                    blend(Color32::WHITE, p.card(), 0.30)
                };
                let points = [
                    egui::pos2(box_rect.left() + 5.0, box_rect.center().y + 0.5),
                    egui::pos2(box_rect.center().x - 1.5, box_rect.bottom() - 5.0),
                    egui::pos2(box_rect.right() - 5.0, box_rect.top() + 5.5),
                ];
                let stroke = Stroke::new(2.0_f32, check_color);
                painter.line_segment([points[0], points[1]], stroke);
                painter.line_segment([points[1], points[2]], stroke);
                for point in points {
                    painter.circle_filled(point, 1.0, check_color);
                }
            }
            if response.has_focus() {
                painter.rect_stroke(
                    box_rect.expand(3.0),
                    CornerRadius::same(CHECK_RADIUS + 3),
                    Stroke::new(2.0_f32, p.accent()),
                    StrokeKind::Middle,
                );
            }
            let text_pos = egui::pos2(
                box_rect.right() + LABEL_GAP,
                rect.center().y - galley.size().y * 0.5,
            );
            painter.galley(text_pos, galley, label_color);
        }
        if enabled && response.hovered() {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_hits_endpoints_and_clamps() {
        let a = Color32::from_rgb(0x10, 0x20, 0x30);
        let b = Color32::from_rgb(0x90, 0xA0, 0xB0);
        assert_eq!(blend(a, b, 0.0), a);
        assert_eq!(blend(a, b, 1.0), b);
        assert_eq!(blend(a, b, -0.5), a);
        assert_eq!(blend(a, b, 1.5), b);
    }

    #[test]
    fn palette_matches_design_tokens() {
        let dark = Palette { dark: true };
        assert_eq!(dark.page(), Color32::from_rgb(0x17, 0x19, 0x1D));
        assert_eq!(dark.card(), Color32::from_rgb(0x20, 0x22, 0x28));
        assert_eq!(dark.elevated(), Color32::from_rgb(0x27, 0x2A, 0x31));
        assert_eq!(dark.border(), Color32::from_rgb(0x2E, 0x32, 0x3A));
        assert_eq!(dark.text(), Color32::from_rgb(0xF0, 0xF2, 0xF6));
        assert_eq!(dark.muted(), Color32::from_rgb(0x9A, 0xA3, 0xB2));
        assert_eq!(dark.accent(), Color32::from_rgb(0xB6, 0x5C, 0xEB));
        assert_eq!(dark.success(), Color32::from_rgb(0x4A, 0xD0, 0x7B));
        assert_eq!(dark.warning(), Color32::from_rgb(0xE8, 0xA0, 0x4D));
        assert_eq!(dark.danger(), Color32::from_rgb(0xF0, 0x6B, 0x5E));
        assert_eq!(dark.track(), Color32::from_rgb(0x33, 0x37, 0x40));

        let light = Palette { dark: false };
        assert_eq!(light.page(), Color32::from_rgb(0xF3, 0xF4, 0xF7));
        assert_eq!(light.card(), Color32::WHITE);
        assert_eq!(light.elevated(), Color32::from_rgb(0xF7, 0xF8, 0xFA));
        assert_eq!(light.border(), Color32::from_rgb(0xE2, 0xE5, 0xEB));
        assert_eq!(light.text(), Color32::from_rgb(0x1C, 0x1E, 0x23));
        assert_eq!(light.muted(), Color32::from_rgb(0x6B, 0x72, 0x80));
        assert_eq!(light.accent(), Color32::from_rgb(0x8B, 0x35, 0xBD));
        assert_eq!(light.success(), Color32::from_rgb(0x1E, 0x8E, 0x3E));
        assert_eq!(light.warning(), Color32::from_rgb(0xB4, 0x5F, 0x06));
        assert_eq!(light.danger(), Color32::from_rgb(0xC0, 0x39, 0x2B));
        assert_eq!(light.track(), Color32::from_rgb(0xE4, 0xE7, 0xED));
    }
}
