//! Shared widgets for the settings window: flat cards, rows, switches,
//! buttons, the page header badge and the painted tab icons.
//!
//! Everything here is native egui: cards are [`egui::Frame`]s, rows are laid
//! out by hand so a long (or CJK) label wraps instead of being clipped, and the
//! small icons are painted with a [`egui::Painter`] (no external assets). The
//! look follows the flat Loop visual refresh: quiet surfaces, 1px borders,
//! 12pt cards, 8pt controls and one accent colour. All text is translated by
//! the caller with [`crate::i18n::t`] / `tf`.

use std::ops::RangeInclusive;

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Layout, Margin, Painter, Pos2, Rect,
    Response, RichText, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui, UiBuilder, Vec2, pos2,
    vec2,
};

use crate::i18n::{t, tf};
use crate::settings::tabs::Tab;
use crate::settings::theme;
use crate::settings::warnings::Warning;

/// Corner radius of a settings card.
pub const CARD_RADIUS: u8 = 12;
/// Corner radius of a row-nested card (keybind and gesture rows).
pub const INNER_RADIUS: u8 = 10;
/// Minimum height of one settings row.
pub const ROW_HEIGHT: f32 = 36.0;
/// Size of a toggle switch.
pub const SWITCH_SIZE: Vec2 = vec2(44.0, 24.0);
/// Size of the page-header badge.
pub const BADGE_SIZE: f32 = 36.0;
/// Horizontal gap between a row's label and its control.
pub const ROW_GAP: f32 = 14.0;
/// Smallest label column a row keeps before text wraps.
pub const MIN_LABEL_WIDTH: f32 = 80.0;
/// Size of a muted note / description.
pub const NOTE_SIZE: f32 = 12.0;
/// Size of a card title.
pub const CARD_TITLE_SIZE: f32 = 15.0;
/// Size of the page title.
pub const PAGE_TITLE_SIZE: f32 = 30.0;
/// Space reserved for the value box to the right of a slider rail.
const SLIDER_VALUE_WIDTH: f32 = 78.0;
/// Stroke width of the navigation icons at their 24-unit reference size.
const ICON_STROKE: f32 = 1.8;

// ---------------------------------------------------------------------------
// Small colour / text helpers
// ---------------------------------------------------------------------------

/// Whether the current theme is the light one.
pub fn is_light(ui: &Ui) -> bool {
    !ui.visuals().dark_mode
}

/// The accent colour of the current theme (Windows' accent).
pub fn accent(ui: &Ui) -> Color32 {
    ui.visuals().hyperlink_color
}

/// The font of row labels and buttons (14pt body scale).
fn label_font(_ui: &Ui) -> FontId {
    FontId::proportional(14.0)
}

/// The font of muted notes and descriptions.
fn note_font() -> FontId {
    FontId::proportional(NOTE_SIZE)
}

/// The readable foreground for text drawn on a solid `background` (white on
/// dark accents, the dark text colour on bright accents such as yellow).
pub fn foreground_on(background: Color32) -> Color32 {
    let luminance = 0.299 * f32::from(background.r())
        + 0.587 * f32::from(background.g())
        + 0.114 * f32::from(background.b());
    if luminance > 170.0 {
        Color32::from_rgb(0x1C, 0x1E, 0x23)
    } else {
        Color32::from_rgb(0xFF, 0xFF, 0xFF)
    }
}

/// Mixes `from` into `to` by `t` (0.0–1.0).
pub fn lerp_color(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| -> u8 {
        (f32::from(a) + (f32::from(b) - f32::from(a)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
    )
}

// ---------------------------------------------------------------------------
// Pure layout helpers
// ---------------------------------------------------------------------------

/// The width left for a row's label when a control of `control_width` sits on
/// the right.
pub fn label_width(available: f32, control_width: f32, gap: f32) -> f32 {
    (available - control_width - gap).max(MIN_LABEL_WIDTH)
}

/// The control column width of a slider or combo row in a page `available`
/// points wide: a bit under half of it, clamped so the control stays usable in
/// the smallest window and never grows absurdly wide.
pub fn control_width(available: f32) -> f32 {
    (available * 0.46).clamp(170.0, 260.0)
}

/// The width of a combo box in a row of `available` points.
pub fn combo_width(available: f32) -> f32 {
    (available * 0.45).clamp(160.0, 240.0)
}

/// Where the toggle switch of a row sits.
pub fn switch_rect(row: Rect) -> Rect {
    Rect::from_center_size(
        pos2(row.right() - SWITCH_SIZE.x / 2.0, row.center().y),
        SWITCH_SIZE,
    )
}

/// The centre of a switch knob: left when off, right when on.
pub fn knob_center(track: Rect, on: bool) -> Pos2 {
    let inset = track.height() / 2.0;
    let x = if on {
        track.right() - inset
    } else {
        track.left() + inset
    };
    pos2(x, track.center().y)
}

/// `count` points on a circle around `center`, starting at `phase_deg`.
pub fn radial_points(center: Pos2, radius: f32, count: usize, phase_deg: f32) -> Vec<Pos2> {
    (0..count)
        .map(|index| {
            let angle = (phase_deg + 360.0 * index as f32 / count.max(1) as f32).to_radians();
            pos2(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            )
        })
        .collect()
}

/// Points along a circular arc, `steps + 1` of them, from `start_deg` to
/// `end_deg` (screen coordinates: 0° points right, 90° points down).
pub fn arc_points(
    center: Pos2,
    radius: f32,
    start_deg: f32,
    end_deg: f32,
    steps: usize,
) -> Vec<Pos2> {
    let steps = steps.max(1);
    (0..=steps)
        .map(|step| {
            let angle =
                (start_deg + (end_deg - start_deg) * step as f32 / steps as f32).to_radians();
            pos2(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Painting helpers
// ---------------------------------------------------------------------------

/// Maps the 24 × 24 navigation-icon canvas (design/loop-visual-refresh/
/// icons/settings-navigation.svg) onto a square `rect`.
#[derive(Clone, Copy)]
struct IconCanvas {
    origin: Pos2,
    scale: f32,
}

impl IconCanvas {
    fn new(rect: Rect) -> Self {
        let scale = rect.width().min(rect.height()).max(0.0) / 24.0;
        let origin = rect.center() - vec2(12.0 * scale, 12.0 * scale);
        Self { origin, scale }
    }

    fn pos(self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x * self.scale, y * self.scale)
    }

    fn len(self, value: f32) -> f32 {
        value * self.scale
    }

    fn rect(self, x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect::from_min_size(self.pos(x, y), vec2(self.len(width), self.len(height)))
    }
}

/// Draws a polyline with round caps and round joins (small filled circles on
/// every vertex, like the SVG's `stroke-linecap="round"`).
fn rounded_stroke(painter: &Painter, points: &[Pos2], stroke: Stroke) {
    if points.is_empty() {
        return;
    }
    if points.len() >= 2 {
        painter.add(Shape::line(points.to_vec(), stroke));
    }
    let radius = (stroke.width / 2.0).max(0.0);
    for point in points {
        painter.circle_filled(*point, radius, stroke.color);
    }
}

/// Strokes a rounded rectangle with the stroke centred on the outline, like
/// the SVG (the default `StrokeKind::Inside` would shift the border inwards).
fn stroke_round_rect(painter: &Painter, rect: Rect, radius: f32, stroke: Stroke) {
    let radius = radius.round().clamp(0.0, 255.0) as u8;
    painter.rect_stroke(rect, CornerRadius::same(radius), stroke, StrokeKind::Middle);
}

/// Samples one cubic Bézier segment (without its first point) on the icon
/// canvas.
fn cubic_points(
    canvas: IconCanvas,
    from: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    to: (f32, f32),
    steps: usize,
) -> Vec<Pos2> {
    let steps = steps.max(1);
    (1..=steps)
        .map(|step| {
            let t = step as f32 / steps as f32;
            let u = 1.0 - t;
            let x = u * u * u * from.0
                + 3.0 * u * u * t * control_a.0
                + 3.0 * u * t * t * control_b.0
                + t * t * t * to.0;
            let y = u * u * u * from.1
                + 3.0 * u * u * t * control_a.1
                + 3.0 * u * t * t * control_b.1
                + t * t * t * to.1;
            canvas.pos(x, y)
        })
        .collect()
}

/// Paints the flat accent badge with the navigation icon of `tab`.
pub fn paint_badge(painter: &Painter, rect: Rect, tab: Tab, accent: Color32) {
    let radius = (rect.width() * 0.28).round().clamp(0.0, 255.0) as u8;
    painter.rect_filled(rect, CornerRadius::same(radius), accent);
    let glyph = rect.shrink(rect.width() * 0.22);
    let white = Color32::from_rgb(0xFF, 0xFF, 0xFF);
    paint_tab_glyph_colored(
        painter,
        glyph,
        tab,
        white,
        white,
        Color32::TRANSPARENT,
        ICON_STROKE,
    );
}

/// Paints the navigation icon of `tab` from the 24-unit SVG geometry inside
/// `rect`: `main` strokes the outline, `accent` the highlighted detail and
/// `knob_fill` (when opaque) the knob background that hides the rails behind
/// it. `width` is the 1.8-unit stroke width in points at the 24pt reference
/// size; it scales with the rect.
pub fn paint_tab_glyph_colored(
    painter: &Painter,
    rect: Rect,
    tab: Tab,
    main: Color32,
    accent: Color32,
    knob_fill: Color32,
    width: f32,
) {
    let canvas = IconCanvas::new(rect);
    if canvas.scale <= 0.0 {
        return;
    }
    let unit = (width.max(0.4) * canvas.scale).max(0.6);
    let main_stroke = Stroke::new(unit, main);
    let accent_stroke = Stroke::new(unit, accent);
    let center = canvas.pos(12.0, 12.0);

    match tab {
        Tab::RadialMenu => {
            painter.circle_stroke(center, canvas.len(8.25), main_stroke);
            // The highlighted top arc: from (7.3, 5.2) to (16.7, 5.2) on the
            // r = 8.25 ring, 2 units wide with round caps.
            let start = canvas.pos(7.3, 5.2);
            let end = canvas.pos(16.7, 5.2);
            let start_deg = (start - center).angle().to_degrees();
            let end_deg = (end - center).angle().to_degrees();
            let arc = arc_points(center, canvas.len(8.25), start_deg, end_deg, 16);
            rounded_stroke(
                painter,
                &arc,
                Stroke::new(unit * (2.0 / ICON_STROKE), accent),
            );
            painter.circle_stroke(center, canvas.len(2.15), main_stroke);
        }
        Tab::Preview => {
            stroke_round_rect(
                painter,
                canvas.rect(3.5, 4.25, 17.0, 15.5),
                2.5 * canvas.scale,
                main_stroke,
            );
            rounded_stroke(
                painter,
                &[canvas.pos(4.0, 8.5), canvas.pos(20.0, 8.5)],
                Stroke::new(unit * (1.6 / ICON_STROKE), main),
            );
            stroke_round_rect(
                painter,
                canvas.rect(7.0, 11.0, 10.0, 6.0),
                1.25 * canvas.scale,
                accent_stroke,
            );
        }
        Tab::Behavior => {
            for y in [6.5_f32, 12.0, 17.5] {
                rounded_stroke(
                    painter,
                    &[canvas.pos(4.0, y), canvas.pos(20.0, y)],
                    main_stroke,
                );
            }
            for (x, y, stroke_color) in [
                (9.0_f32, 6.5_f32, accent),
                (15.0, 12.0, main),
                (7.0, 17.5, main),
            ] {
                let knob = canvas.pos(x, y);
                let radius = canvas.len(1.9);
                if knob_fill.a() > 0 {
                    painter.circle_filled(knob, radius, knob_fill);
                }
                painter.circle_stroke(knob, radius, Stroke::new(unit, stroke_color));
            }
        }
        Tab::Keybinds => {
            stroke_round_rect(
                painter,
                canvas.rect(3.25, 6.0, 17.5, 12.0),
                2.5 * canvas.scale,
                main_stroke,
            );
            for x in [6.5_f32, 9.1, 11.7, 14.3, 16.9] {
                rounded_stroke(
                    painter,
                    &[canvas.pos(x, 9.5), canvas.pos(x + 1.0, 9.5)],
                    accent_stroke,
                );
            }
            rounded_stroke(
                painter,
                &[canvas.pos(7.2, 14.0), canvas.pos(16.8, 14.0)],
                accent_stroke,
            );
        }
        Tab::Gestures => {
            let mut path = vec![canvas.pos(3.5, 17.5)];
            path.extend(cubic_points(
                canvas,
                (3.5, 17.5),
                (6.7, 17.5),
                (6.7, 8.0),
                (10.6, 8.0),
                12,
            ));
            path.extend(cubic_points(
                canvas,
                (10.6, 8.0),
                (13.9, 8.0),
                (13.2, 15.2),
                (16.8, 15.2),
                12,
            ));
            path.extend(cubic_points(
                canvas,
                (16.8, 15.2),
                (18.4, 15.2),
                (19.4, 14.2),
                (20.5, 12.4),
                8,
            ));
            rounded_stroke(painter, &path, main_stroke);
            rounded_stroke(
                painter,
                &[
                    canvas.pos(17.2, 12.4),
                    canvas.pos(20.5, 12.2),
                    canvas.pos(20.3, 15.5),
                ],
                accent_stroke,
            );
            painter.circle_filled(canvas.pos(3.5, 17.5), canvas.len(1.4), accent);
        }
        Tab::Advanced => {
            painter.circle_stroke(center, canvas.len(3.25), accent_stroke);
            let inner_radius = canvas.len(6.9);
            for point in radial_points(center, canvas.len(9.1), 8, 0.0) {
                let direction = (point - center).normalized();
                rounded_stroke(
                    painter,
                    &[center + direction * inner_radius, point],
                    main_stroke,
                );
            }
        }
        Tab::ExcludedApps => {
            stroke_round_rect(
                painter,
                canvas.rect(3.5, 4.0, 17.0, 16.0),
                2.4 * canvas.scale,
                main_stroke,
            );
            rounded_stroke(
                painter,
                &[canvas.pos(7.0, 17.0), canvas.pos(17.0, 7.0)],
                Stroke::new(unit * (2.0 / ICON_STROKE), accent),
            );
        }
        Tab::About => {
            painter.circle_stroke(center, canvas.len(8.5), main_stroke);
            painter.circle_filled(canvas.pos(12.0, 8.0), canvas.len(1.15), accent);
            rounded_stroke(
                painter,
                &[canvas.pos(12.0, 11.0), canvas.pos(12.0, 16.0)],
                main_stroke,
            );
        }
    }
}

/// Paints the navigation icon of `tab` in a single `color` (accent details
/// included). Kept for callers that do not distinguish the detail colour.
pub fn paint_tab_glyph(painter: &Painter, rect: Rect, tab: Tab, color: Color32, width: f32) {
    paint_tab_glyph_colored(
        painter,
        rect,
        tab,
        color,
        color,
        Color32::TRANSPARENT,
        width,
    );
}

/// Paints the Loop mark from icons/loop-mark.svg (a 128-unit canvas): a
/// rounded tile, an eight-dash orbit ring in `accent` and the four window
/// panes in `pane_color`.
pub fn paint_loop_mark(
    painter: &Painter,
    rect: Rect,
    tile_fill: Color32,
    accent: Color32,
    pane_color: Color32,
) {
    let scale = rect.width().min(rect.height()).max(0.0) / 128.0;
    if scale <= 0.0 {
        return;
    }
    let origin = rect.center() - vec2(64.0 * scale, 64.0 * scale);
    let pos = |x: f32, y: f32| origin + vec2(x * scale, y * scale);

    let tile = Rect::from_min_size(pos(5.0, 5.0), vec2(118.0 * scale, 118.0 * scale));
    let tile_radius = (34.0 * scale).round().clamp(0.0, 255.0) as u8;
    painter.rect_filled(tile, CornerRadius::same(tile_radius), tile_fill);

    // Eight round-capped dashes: dash 23, gap 10 along the r = 42 ring, the
    // pattern starting at the top (-90°).
    let center = pos(64.0, 64.0);
    let ring_radius = 42.0 * scale;
    let ring_stroke = Stroke::new((9.0 * scale).max(0.8), accent);
    let dash_deg = (23.0_f32 / 42.0).to_degrees();
    let period_deg = 360.0 / 8.0;
    for index in 0..8 {
        let start = -90.0 + period_deg * index as f32;
        let dash = arc_points(center, ring_radius, start, start + dash_deg, 10);
        rounded_stroke(painter, &dash, ring_stroke);
    }

    let pane_side = 13.0 * scale;
    let pane_radius = (3.0 * scale).round().clamp(0.0, 255.0) as u8;
    for (x, y) in [
        (49.0_f32, 49.0_f32),
        (66.0, 49.0),
        (49.0, 66.0),
        (66.0, 66.0),
    ] {
        painter.rect_filled(
            Rect::from_min_size(pos(x, y), vec2(pane_side, pane_side)),
            CornerRadius::same(pane_radius),
            pane_color,
        );
    }
}

/// Paints a toggle switch in `track`.
pub fn paint_switch(
    painter: &Painter,
    track: Rect,
    on: bool,
    enabled: bool,
    accent: Color32,
    light: bool,
) {
    let radius = CornerRadius::same((track.height() / 2.0).round() as u8);
    let track_fill = match (on, enabled) {
        (true, true) => accent,
        (true, false) => theme::accent_tint(accent, 0.35),
        (false, _) => theme::control_bg(light),
    };
    painter.rect_filled(track, radius, track_fill);
    if !on {
        painter.rect_stroke(
            track,
            radius,
            Stroke::new(1.0_f32, theme::card_stroke(light)),
            StrokeKind::Inside,
        );
    }
    let knob_radius = (track.height() / 2.0 - 3.0).max(2.0);
    let knob_fill = if enabled {
        Color32::from_rgb(0xFF, 0xFF, 0xFF)
    } else {
        Color32::from_rgb(0xC9, 0xCE, 0xD8)
    };
    painter.circle_filled(knob_center(track, on), knob_radius, knob_fill);
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

/// A full-width settings card: card fill, hairline border, 12pt corners and a
/// comfortable inner margin.
pub fn section_card<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let light = is_light(ui);
    egui::Frame::new()
        .fill(theme::card_bg(light))
        .stroke(Stroke::new(1.0_f32, theme::card_stroke(light)))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::symmetric(18, 16))
        .show(ui, |ui| {
            // Cards span the whole page width.
            let inner = ui.available_width().max(0.0);
            ui.set_min_width(inner);
            add_contents(ui)
        })
        .inner
}

/// A card with a title and an optional muted description above its rows. Both
/// texts are already translated by the caller.
pub fn card_titled<R>(
    ui: &mut Ui,
    title: &str,
    description: Option<&str>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    section_card(ui, |ui| {
        card_heading(ui, title, description);
        add_contents(ui)
    })
}

/// The title and description at the top of a card.
pub fn card_heading(ui: &mut Ui, title: &str, description: Option<&str>) {
    let light = is_light(ui);
    ui.add(
        egui::Label::new(
            RichText::new(title)
                .size(CARD_TITLE_SIZE)
                .color(theme::strong_text(light)),
        )
        .wrap(),
    );
    if let Some(description) = description {
        ui.add(
            egui::Label::new(
                RichText::new(description)
                    .size(NOTE_SIZE)
                    .color(theme::muted_text(light)),
            )
            .wrap(),
        );
    }
    ui.add_space(6.0);
}

/// A nested card inside a card: the container of one keybind or gesture row.
pub fn inner_card<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let light = is_light(ui);
    egui::Frame::new()
        .fill(theme::elevated_bg(light))
        .stroke(Stroke::new(1.0_f32, theme::card_stroke(light)))
        .corner_radius(CornerRadius::same(INNER_RADIUS))
        .inner_margin(Margin::symmetric(14, 11))
        .show(ui, |ui| {
            let inner = ui.available_width().max(0.0);
            ui.set_min_width(inner);
            ui.spacing_mut().item_spacing.y = 8.0;
            add_contents(ui)
        })
        .inner
}

// ---------------------------------------------------------------------------
// Page header
// ---------------------------------------------------------------------------

/// The top of every settings page: the flat accent badge with the tab's
/// navigation icon and the 30pt title.
pub fn page_header(ui: &mut Ui, tab: Tab) {
    let light = is_light(ui);
    let accent = accent(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (rect, _) = ui.allocate_exact_size(vec2(BADGE_SIZE, BADGE_SIZE), Sense::hover());
        paint_badge(ui.painter(), rect, tab, accent);
        ui.add(
            egui::Label::new(
                RichText::new(t(tab.title()))
                    .size(PAGE_TITLE_SIZE)
                    .color(theme::strong_text(light)),
            )
            .extend(),
        );
    });
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

/// One settings row: a wrapped label (and an optional muted note) on the left,
/// a control of `control_width` on the right. `label` and `note` are already
/// translated; the control is created in a child `Ui` of exactly
/// `control_width` points.
pub fn row_control<R>(
    ui: &mut Ui,
    label: &str,
    note: Option<&str>,
    control_width: f32,
    add_control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let light = is_light(ui);
    let enabled = ui.is_enabled();
    let available = ui.available_width().max(0.0);
    let text_width = label_width(available, control_width, ROW_GAP);
    let strong = theme::strong_text(light);
    let muted = theme::muted_text(light);
    let label_color = if enabled { strong } else { muted };

    let label_galley = if label.is_empty() {
        None
    } else {
        Some(
            ui.painter()
                .layout(label.to_owned(), label_font(ui), label_color, text_width),
        )
    };
    let note_galley = note.map(|note| {
        ui.painter()
            .layout(note.to_owned(), note_font(), muted, text_width)
    });
    let label_height = label_galley.as_ref().map_or(0.0, |galley| galley.size().y);
    let note_height = note_galley
        .as_ref()
        .map_or(0.0, |galley| galley.size().y + 2.0);
    let text_height = label_height + note_height;
    let height = text_height.max(ROW_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(vec2(available, height), Sense::hover());

    let painter = ui.painter().clone();
    let mut y = rect.center().y - text_height / 2.0;
    if let Some(galley) = label_galley {
        painter.galley(pos2(rect.left(), y), galley.clone(), label_color);
        y += label_height + 2.0;
    }
    if let Some(galley) = note_galley {
        painter.galley(pos2(rect.left(), y), galley, muted);
    }

    let control_rect = Rect::from_min_size(
        pos2(rect.right() - control_width, rect.top()),
        vec2(control_width, height),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(control_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    add_control(&mut child)
}

/// A labelled toggle row; returns whether the value changed. `label` must
/// already be translated.
pub fn row_toggle(ui: &mut Ui, checked: &mut bool, label: &str) -> bool {
    row_toggle_with(ui, true, checked, label, None)
}

/// A labelled toggle row with a muted note under the label.
pub fn row_toggle_note(ui: &mut Ui, checked: &mut bool, label: &str, note: &str) -> bool {
    row_toggle_with(ui, true, checked, label, Some(note))
}

/// A labelled toggle row that is only interactive while `enabled` (and while
/// the surrounding [`Ui`] is enabled).
pub fn row_toggle_with(
    ui: &mut Ui,
    enabled: bool,
    checked: &mut bool,
    label: &str,
    note: Option<&str>,
) -> bool {
    let light = is_light(ui);
    let active = enabled && ui.is_enabled();
    let accent = accent(ui);
    let available = ui.available_width().max(0.0);
    let text_width = label_width(available, SWITCH_SIZE.x, ROW_GAP);
    let strong = theme::strong_text(light);
    let muted = theme::muted_text(light);
    let label_color = if active { strong } else { muted };

    let label_galley =
        ui.painter()
            .layout(label.to_owned(), label_font(ui), label_color, text_width);
    let note_galley = note.map(|note| {
        ui.painter()
            .layout(note.to_owned(), note_font(), muted, text_width)
    });
    let label_height = label_galley.size().y;
    let note_height = note_galley
        .as_ref()
        .map_or(0.0, |galley| galley.size().y + 2.0);
    let text_height = label_height + note_height;
    let height = text_height.max(ROW_HEIGHT);
    let sense = if active {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(available, height), sense);

    let painter = ui.painter().clone();
    let y = rect.center().y - text_height / 2.0;
    painter.galley(pos2(rect.left(), y), label_galley, label_color);
    if let Some(galley) = note_galley {
        painter.galley(pos2(rect.left(), y + label_height + 2.0), galley, muted);
    }
    if active && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    paint_switch(&painter, switch_rect(rect), *checked, active, accent, light);

    let mut changed = false;
    if active && response.clicked() {
        *checked = !*checked;
        changed = true;
    }
    changed
}

/// A labelled slider row; returns whether the value changed.
pub fn slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    range: RangeInclusive<f64>,
    suffix: &str,
) -> bool {
    let available = ui.available_width().max(0.0);
    let control = control_width(available);
    row_control(ui, &t(label), None, control, |ui| {
        ui.spacing_mut().slider_width = (control - SLIDER_VALUE_WIDTH).max(60.0);
        let slider_response = ui.add(
            egui::Slider::new(&mut *value, range.clone())
                .show_value(false)
                .trailing_fill(false)
                .max_decimals(1),
        );
        paint_slider_overlay(ui, slider_response.rect, *value, range.clone());
        let span = (*range.end() - *range.start()).abs().max(0.1);
        let speed = (span / 200.0).clamp(0.05, 1.0);
        let previous = swap_button_font(ui);
        let pill = ui.add(
            egui::DragValue::new(value)
                .speed(speed)
                .range(range)
                .max_decimals(1)
                .suffix(suffix.to_string()),
        );
        restore_button_font(ui, previous);
        slider_response.changed() || pill.changed()
    })
}

/// An integer slider with the same flat rail and value pill (the gesture
/// finger count).
pub fn int_slider(ui: &mut Ui, value: &mut u32, range: RangeInclusive<u32>) -> bool {
    let float_range = f64::from(*range.start())..=f64::from(*range.end());
    let mut as_float = f64::from(*value);
    let slider_response = ui.add(
        egui::Slider::new(&mut as_float, float_range)
            .show_value(false)
            .trailing_fill(false)
            .max_decimals(0),
    );
    let mut changed = false;
    if slider_response.changed() {
        let rounded = as_float
            .round()
            .clamp(f64::from(*range.start()), f64::from(*range.end()));
        let next = rounded as u32;
        if next != *value {
            *value = next;
            changed = true;
        }
        as_float = rounded;
    }
    paint_slider_overlay(
        ui,
        slider_response.rect,
        as_float,
        f64::from(*range.start())..=f64::from(*range.end()),
    );
    let previous = swap_button_font(ui);
    let pill = ui.add(egui::DragValue::new(value).speed(0.05).range(range.clone()));
    restore_button_font(ui, previous);
    changed || pill.changed()
}

/// Paints the accent active track and white round thumb over an
/// [`egui::Slider`] that was added with `.show_value(false)` so the control
/// matches the flat design while keeping egui's drag and keyboard handling.
fn paint_slider_overlay(ui: &Ui, rect: Rect, value: f64, range: RangeInclusive<f64>) {
    let light = is_light(ui);
    let accent = accent(ui);
    let enabled = ui.is_enabled();
    let thickness = ui
        .text_style_height(&TextStyle::Body)
        .max(ui.spacing().interact_size.y);
    let slider_rect = Rect::from_min_size(rect.min, vec2(rect.width(), thickness));
    let handle_radius = thickness / 2.5;
    let movement = slider_rect.x_range().shrink(handle_radius);
    let min = *range.start();
    let max = *range.end();
    let normalized = if (max - min).abs() < f64::EPSILON {
        0.5
    } else {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    };
    let center_x = movement.min + (movement.max - movement.min) * normalized as f32;
    let rail_height = ui.spacing().slider_rail_height.max(2.0);
    let rail_radius = rail_height / 2.0;
    let rail_rect = Rect::from_min_max(
        pos2(slider_rect.left(), slider_rect.center().y - rail_radius),
        pos2(slider_rect.right(), slider_rect.center().y + rail_radius),
    );
    let painter = ui.painter();
    if enabled {
        let track =
            Rect::from_min_max(rail_rect.min, pos2(center_x + rail_radius, rail_rect.max.y));
        painter.rect_filled(
            track,
            CornerRadius::same(rail_radius.round().clamp(0.0, 255.0) as u8),
            accent,
        );
    }
    let knob_center = pos2(center_x, slider_rect.center().y);
    let (knob_fill, knob_border) = if enabled {
        (
            Color32::from_rgb(0xFF, 0xFF, 0xFF),
            theme::card_stroke(light),
        )
    } else {
        (theme::card_bg(light), theme::divider(light))
    };
    painter.circle_filled(knob_center, handle_radius, knob_fill);
    painter.circle_stroke(
        knob_center,
        handle_radius,
        Stroke::new(1.0_f32, knob_border),
    );
}

/// Switches the button text style to the monospace scale for the value pill
/// and returns the previous font.
fn swap_button_font(ui: &mut Ui) -> FontId {
    let previous = ui
        .style()
        .text_styles
        .get(&TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(13.5));
    ui.style_mut()
        .text_styles
        .insert(TextStyle::Button, FontId::monospace(12.5));
    previous
}

/// Restores the button text style after a value pill.
fn restore_button_font(ui: &mut Ui, previous: FontId) {
    ui.style_mut()
        .text_styles
        .insert(TextStyle::Button, previous);
}

/// A labelled combo box row; returns whether the selection changed.
pub fn combo_row<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: &str,
    label: &str,
    current: &mut T,
    options: &[(T, &str)],
) -> bool {
    let available = ui.available_width().max(0.0);
    let control = combo_width(available);
    let selected = options
        .iter()
        .find(|(value, _)| value == current)
        .map_or_else(String::new, |(_, name)| t(name));
    row_control(ui, &t(label), None, control, |ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(selected)
            .width(control)
            .show_ui(ui, |ui| {
                let mut changed = false;
                for (value, name) in options {
                    changed |= ui.selectable_value(current, *value, t(name)).changed();
                }
                changed
            })
            .inner
            .unwrap_or(false)
    })
}

// ---------------------------------------------------------------------------
// Notes, warnings and buttons
// ---------------------------------------------------------------------------

/// A full-width muted note under a control.
pub fn note_line(ui: &mut Ui, text: &str) {
    let muted = theme::muted_text(is_light(ui));
    ui.add(egui::Label::new(RichText::new(text).size(NOTE_SIZE).color(muted)).wrap());
}

/// A full-width note in a specific colour (layout hints, recording prompts).
pub fn colored_note(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(NOTE_SIZE).color(color)).wrap());
}

/// A flat tinted banner used for warnings and errors.
fn banner(ui: &mut Ui, text: &str, color: Color32) {
    let light = is_light(ui);
    egui::Frame::new()
        .fill(theme::accent_tint(color, if light { 0.10 } else { 0.16 }))
        .stroke(Stroke::new(1.0_f32, theme::accent_tint(color, 0.35)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            let inner = ui.available_width().max(0.0);
            ui.set_min_width(inner);
            ui.add(egui::Label::new(RichText::new(text).size(NOTE_SIZE).color(color)).wrap());
        });
}

/// The red (danger-tinted) note under a control that has a warning; the text
/// is the translated `Warning: {message}` line.
pub fn warning_line(ui: &mut Ui, warning: Option<&Warning>) {
    if let Some(warning) = warning {
        let color = theme::danger(is_light(ui));
        let text = tf("Warning: {message}", &[("message", &warning.message)]);
        banner(ui, &text, color);
    }
}

/// The accent-filled primary action button (`Get Started`, `Done`, `Finish`).
pub fn primary_button(ui: &mut Ui, label: &str) -> bool {
    let accent = accent(ui);
    let enabled = ui.is_enabled();
    // Dark text on bright accents (yellow, cyan), white otherwise.
    let text_color = foreground_on(accent);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), label_font(ui), text_color);
    let size = galley.size() + vec2(30.0, 16.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let fill = if !enabled {
        theme::accent_tint(accent, 0.35)
    } else if response.is_pointer_button_down_on() {
        theme::accent_darken(accent, 0.10)
    } else if response.hovered() {
        theme::accent_lighten(accent, 0.10)
    } else {
        accent
    };
    let painter = ui.painter().clone();
    painter.rect_filled(rect, CornerRadius::same(8), fill);
    let text_pos = pos2(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(text_pos, galley, text_color);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    enabled && response.clicked()
}

/// A destructive action button: danger text and border on a danger-tinted
/// fill.
pub fn danger_button(ui: &mut Ui, label: &str) -> bool {
    let light = is_light(ui);
    let color = theme::danger(light);
    let enabled = ui.is_enabled();
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), label_font(ui), color);
    let size = galley.size() + vec2(28.0, 14.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let alpha = if response.hovered() && enabled {
        0.22
    } else {
        0.12
    };
    let painter = ui.painter().clone();
    painter.rect_filled(
        rect,
        CornerRadius::same(8),
        theme::accent_tint(color, alpha),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(
            1.0_f32,
            theme::accent_tint(color, if enabled { 0.50 } else { 0.25 }),
        ),
        StrokeKind::Inside,
    );
    let text_pos = pos2(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(
        text_pos,
        galley,
        if enabled {
            color
        } else {
            theme::muted_text(light)
        },
    );
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    enabled && response.clicked()
}

/// A small rounded value pill, e.g. the recorded trigger keys: elevated
/// fill, 1px border, 8pt corners and the monospace scale.
pub fn pill(ui: &mut Ui, text: &str) -> Response {
    let light = is_light(ui);
    let color = theme::strong_text(light);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::monospace(12.0), color);
    let size = galley.size() + vec2(16.0, 8.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, CornerRadius::same(8), theme::elevated_bg(light));
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, theme::card_stroke(light)),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
    response
}

/// A labelled text field row, used by the action editors.
pub fn text_row(ui: &mut Ui, label: &str, text: &mut String, width: f32) -> bool {
    row_control(ui, label, None, width, |ui| {
        ui.add(egui::TextEdit::singleline(text).desired_width(width))
            .changed()
    })
}

/// A horizontal group of compact row buttons (`Action…`, `Up`, `Down`,
/// `Remove`) that never overflows the row: the buttons are laid out on one
/// line and wrap to the next line when the card is narrow.
pub fn button_row(ui: &mut Ui, add_buttons: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.spacing_mut().button_padding = vec2(9.0, 4.0);
        add_buttons(ui);
    });
}

/// Height of one sidebar row.
pub const SIDEBAR_ITEM_HEIGHT: f32 = 42.0;

/// One sidebar row: the tab's painted navigation icon and its title. The
/// selected row is a flat 10pt accent pill (deep purple in dark mode) with
/// white/strong text and an accent detail; unselected rows are transparent
/// with a subtle hover fill. Returns whether the row was clicked.
pub fn sidebar_item(ui: &mut Ui, tab: Tab, selected: bool) -> bool {
    let light = is_light(ui);
    let accent = accent(ui);
    let width = ui.available_width().max(0.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, SIDEBAR_ITEM_HEIGHT), Sense::click());
    let painter = ui.painter().clone();
    let radius = CornerRadius::same(10);
    let selected_alpha = if light { 0.14 } else { 0.34 };
    if selected {
        painter.rect_filled(rect, radius, theme::sidebar_selected_bg(accent, light));
    } else if response.hovered() {
        painter.rect_filled(rect, radius, theme::hover_bg(light));
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(20.0, 20.0));
    let (main, detail, knob_fill, text_color) = if selected {
        let text = if light {
            theme::strong_text(light)
        } else {
            Color32::from_rgb(0xFF, 0xFF, 0xFF)
        };
        let knob = lerp_color(theme::sidebar_bg(light), accent, selected_alpha);
        (text, accent, knob, text)
    } else {
        let muted = theme::muted_text(light);
        (
            muted,
            muted,
            theme::sidebar_bg(light),
            theme::strong_text(light),
        )
    };
    paint_tab_glyph_colored(
        &painter,
        icon_rect,
        tab,
        main,
        detail,
        knob_fill,
        ICON_STROKE,
    );
    let galley = painter.layout_no_wrap(t(tab.title()), FontId::proportional(14.0), text_color);
    painter.galley(
        pos2(rect.left() + 46.0, rect.center().y - galley.size().y / 2.0),
        galley,
        text_color,
    );
    response.clicked()
}

/// The title line of one item in a list card (a radial slot, a keybind, a
/// gesture). The text is already translated.
pub fn item_title(ui: &mut Ui, text: &str) {
    let light = is_light(ui);
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .size(14.0)
                .color(theme::strong_text(light)),
        )
        .wrap(),
    );
}

/// A small muted section caption (the action picker's group headings).
pub fn caption(ui: &mut Ui, text: &str) {
    let muted = theme::muted_text(is_light(ui));
    ui.add(egui::Label::new(
        RichText::new(text).size(12.0).color(muted),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_label_gets_the_space_left_of_the_control() {
        assert_eq!(label_width(500.0, 200.0, 14.0), 286.0);
        // A very narrow row keeps a minimum label column instead of going
        // negative; the control is clamped by the callers.
        assert_eq!(label_width(120.0, 200.0, 14.0), MIN_LABEL_WIDTH);
        assert!(label_width(1000.0, 260.0, 14.0) > label_width(400.0, 260.0, 14.0));
    }

    #[test]
    fn control_widths_stay_inside_their_limits() {
        assert_eq!(control_width(0.0), 170.0);
        assert_eq!(control_width(500.0), 230.0);
        assert_eq!(control_width(5000.0), 260.0);
        assert_eq!(combo_width(0.0), 160.0);
        assert_eq!(combo_width(400.0), 180.0);
        assert_eq!(combo_width(5000.0), 240.0);
        // The control never takes more than half of a normal page.
        for available in [320.0, 480.0, 640.0, 1200.0] {
            assert!(control_width(available) <= available * 0.55);
            assert!(label_width(available, control_width(available), ROW_GAP) >= MIN_LABEL_WIDTH);
        }
    }

    #[test]
    fn the_switch_sits_at_the_right_end_of_its_row() {
        let row = Rect::from_min_size(pos2(0.0, 10.0), vec2(400.0, ROW_HEIGHT));
        let track = switch_rect(row);
        assert_eq!(track.size(), SWITCH_SIZE);
        assert_eq!(track.right(), row.right());
        assert_eq!(track.center().y, row.center().y);
    }

    #[test]
    fn the_knob_moves_from_left_to_right() {
        let track = Rect::from_min_size(pos2(100.0, 50.0), SWITCH_SIZE);
        let off = knob_center(track, false);
        let on = knob_center(track, true);
        assert_eq!(off.y, track.center().y);
        assert_eq!(on.y, track.center().y);
        assert!(off.x < on.x);
        // Both stay inside the track with room for the knob.
        assert!(off.x - track.left() >= track.height() / 2.0 - 0.001);
        assert!(track.right() - on.x >= track.height() / 2.0 - 0.001);
        assert_eq!(track.center().x - off.x, on.x - track.center().x);
    }

    #[test]
    fn colors_mix_linearly() {
        let black = Color32::from_rgb(0, 0, 0);
        let white = Color32::from_rgb(255, 255, 255);
        assert_eq!(lerp_color(black, white, 0.0), black);
        assert_eq!(lerp_color(black, white, 1.0), white);
        assert_eq!(
            lerp_color(black, white, 0.5),
            Color32::from_rgb(128, 128, 128)
        );
        // Out-of-range factors are clamped.
        assert_eq!(lerp_color(black, white, -2.0), black);
        assert_eq!(lerp_color(black, white, 3.0), white);
    }

    #[test]
    fn radial_points_land_on_the_circle() {
        let center = pos2(10.0, 20.0);
        let points = radial_points(center, 5.0, 8, 22.5);
        assert_eq!(points.len(), 8);
        for point in &points {
            let distance = (*point - center).length();
            assert!((distance - 5.0).abs() < 0.001, "{point:?} {distance}");
        }
        // The first spoke starts at `phase_deg`.
        assert!((points[0].x - center.x - 5.0 * 22.5_f32.to_radians().cos()).abs() < 0.001);
    }

    #[test]
    fn arc_points_walk_from_start_to_end() {
        let center = pos2(0.0, 0.0);
        let arc = arc_points(center, 2.0, 0.0, 90.0, 2);
        assert_eq!(arc.len(), 3);
        assert!((arc[0].x - 2.0).abs() < 0.001 && arc[0].y.abs() < 0.001);
        assert!((arc[2].x).abs() < 0.001 && (arc[2].y - 2.0).abs() < 0.001);
        for point in &arc {
            assert!((point.to_vec2().length() - 2.0).abs() < 0.001);
        }
        // A degenerate step count still yields a usable polyline.
        assert_eq!(arc_points(center, 1.0, 0.0, 90.0, 0).len(), 2);
    }

    #[test]
    fn foreground_on_picks_dark_text_on_bright_accents() {
        // Purple and blue accents take white text; yellow and cyan take the
        // dark text colour.
        assert_eq!(
            foreground_on(Color32::from_rgb(0xB6, 0x5C, 0xEB)),
            Color32::WHITE
        );
        assert_eq!(
            foreground_on(Color32::from_rgb(0x3B, 0x82, 0xF6)),
            Color32::WHITE
        );
        assert_eq!(
            foreground_on(Color32::from_rgb(0xF2, 0xC9, 0x4C)),
            Color32::from_rgb(0x1C, 0x1E, 0x23)
        );
        assert_eq!(
            foreground_on(Color32::from_rgb(0x5B, 0xD5, 0xE5)),
            Color32::from_rgb(0x1C, 0x1E, 0x23)
        );
    }

    #[test]
    fn the_icon_canvas_maps_the_24_unit_grid_into_the_rect() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(48.0, 48.0));
        let canvas = IconCanvas::new(rect);
        assert!((canvas.scale - 2.0).abs() < 0.001);
        assert_eq!(canvas.pos(0.0, 0.0), rect.min);
        assert_eq!(canvas.pos(24.0, 24.0), rect.max);
        assert!((canvas.len(1.8) - 3.6).abs() < 0.001);
        // A non-square rect keeps the icon centred on its short side.
        let wide = Rect::from_min_size(pos2(0.0, 0.0), vec2(48.0, 24.0));
        let canvas = IconCanvas::new(wide);
        assert!((canvas.scale - 1.0).abs() < 0.001);
        assert_eq!(canvas.pos(12.0, 12.0), wide.center());
    }

    #[test]
    fn painting_the_navigation_icons_and_loop_mark_does_not_panic() {
        let ctx = egui::Context::default();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for tab in Tab::ALL {
                    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                    paint_tab_glyph_colored(
                        ui.painter(),
                        rect,
                        tab,
                        Color32::WHITE,
                        theme::BRAND_ACCENT,
                        theme::brand_tile_bg(),
                        ICON_STROKE,
                    );
                    paint_tab_glyph(ui.painter(), rect, tab, Color32::WHITE, ICON_STROKE);
                    paint_badge(ui.painter(), rect, tab, theme::BRAND_ACCENT);
                }
                let (mark, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                paint_loop_mark(
                    ui.painter(),
                    mark,
                    theme::brand_tile_bg(),
                    theme::BRAND_ACCENT,
                    theme::brand_pane(),
                );
                // Degenerate rects are ignored instead of panicking.
                paint_loop_mark(
                    ui.painter(),
                    Rect::ZERO,
                    theme::brand_tile_bg(),
                    theme::BRAND_ACCENT,
                    theme::brand_pane(),
                );
                paint_badge(ui.painter(), Rect::ZERO, Tab::About, theme::BRAND_ACCENT);
            });
        });
        assert!(!output.shapes.is_empty());
    }
}
