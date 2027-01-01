//! Software renderer for the 180x180 radial menu panel (M2-12).
//!
//! Geometry follows `docs/05-input-ui.md` §7: 180x180 panel (`100 + 2*40`),
//! ring thickness from the `radialMenuThickness` slider (default 22, clamped
//! to 10..=35), the ring shape morphing between a rounded square ("squircle",
//! `radialMenuCornerRadius` 30) and a circle (50, the default), slot angles
//! `index * (360 / (count - 1)) - 90` for the directional slots and a center
//! slot for the last entry, direction selector sector spanning ±22.5° around
//! the selection angle (`05 §7.3`), accent color for the selection, and a
//! high-contrast branch (`09 U-11`).
//!
//! Visual style follows `design/loop-visual-refresh`: flat and restrained. A
//! flat neutral ring band with thin neutral outer/inner borders and radial
//! segment separators between adjacent directional slots, a solid accent
//! sector for the selected direction, crisp geometric action glyphs (no font
//! files) and a flat center disc carrying the center-slot glyph (or the Loop
//! mark) with a 2 px accent outline. There are no shadows, gradients, sheens
//! or glow halos; high contrast stays pure black and white.

use loop_core::action::WindowAction;
use loop_core::direction::WindowDirection;
use tiny_skia::{FillRule, LineCap, LineJoin, Mask, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::overlay::{
    RADIAL_OUTER_RADIUS, RADIAL_RING_THICKNESS, RADIAL_WINDOW_SIZE, RadialSlot, RadialState,
    StyleSnapshot,
};
use crate::render_preview::{Rgba, argb_components, pixmap_to_bgra, rounded_rect_path};

/// Half span of the direction selector sector (`05 §7.3`: ±22.5°).
pub const SECTOR_HALF_SPAN_DEG: f64 = 22.5;

/// `radialMenuThickness` slider minimum (px).
const RADIAL_THICKNESS_MIN: f64 = 10.0;
/// `radialMenuThickness` slider maximum (px).
const RADIAL_THICKNESS_MAX: f64 = 35.0;
/// `radialMenuCornerRadius` value that draws a perfect circle.
const RADIAL_CORNER_RADIUS_CIRCLE: f64 = 50.0;
/// `radialMenuCornerRadius` value that draws the most square "squircle" ring.
const RADIAL_CORNER_RADIUS_SQUIRCLE: f64 = 30.0;

/// Palette for one flat render pass.
struct Palette {
    /// Flat neutral ring band fill.
    ring: Rgba,
    /// Outer/inner border strokes and segment dividers.
    border: Rgba,
    /// Unselected action glyphs.
    marker: Rgba,
    /// Accent color of the selected sector and active state.
    accent: Rgba,
    /// Glyph color drawn on top of the accent (white, black in high contrast).
    glyph_selected: Rgba,
    /// Center disc fill.
    center_fill: Rgba,
    /// Center disc 2 px outline (accent).
    center_outline: Rgba,
    /// Center disc glyph (unselected).
    center_glyph: Rgba,
    /// Loop mark inside the center disc when no center action is bound.
    loop_mark: Rgba,
    /// Center disc fill when the center slot is selected (or the list is empty).
    center_fill_selected: Rgba,
    /// Center disc glyph when the center slot is selected.
    center_glyph_selected: Rgba,
}

fn palette(style: &StyleSnapshot) -> Palette {
    let (r, g, b) = argb_components(style.accent);
    if style.high_contrast {
        Palette {
            ring: (0, 0, 0, 255),
            border: (255, 255, 255, 255),
            marker: (255, 255, 255, 255),
            accent: (255, 255, 255, 255),
            glyph_selected: (0, 0, 0, 255),
            center_fill: (0, 0, 0, 255),
            center_outline: (255, 255, 255, 255),
            center_glyph: (255, 255, 255, 255),
            loop_mark: (255, 255, 255, 255),
            center_fill_selected: (255, 255, 255, 255),
            center_glyph_selected: (0, 0, 0, 255),
        }
    } else if style.dark {
        Palette {
            ring: (0x27, 0x2A, 0x31, 255),
            border: (0x8E, 0x95, 0xA3, 200),
            marker: (0xF0, 0xF2, 0xF6, 255),
            accent: (r, g, b, 255),
            glyph_selected: (255, 255, 255, 255),
            center_fill: (0x17, 0x19, 0x1D, 255),
            center_outline: (r, g, b, 255),
            center_glyph: (0xF0, 0xF2, 0xF6, 255),
            loop_mark: (r, g, b, 255),
            center_fill_selected: (r, g, b, 255),
            center_glyph_selected: (255, 255, 255, 255),
        }
    } else {
        Palette {
            ring: (0xF7, 0xF8, 0xFA, 255),
            border: (0x9A, 0xA3, 0xB2, 255),
            marker: (0x1C, 0x1E, 0x23, 255),
            accent: (r, g, b, 255),
            glyph_selected: (255, 255, 255, 255),
            center_fill: (255, 255, 255, 255),
            center_outline: (r, g, b, 255),
            center_glyph: (0x1C, 0x1E, 0x23, 255),
            loop_mark: (r, g, b, 255),
            center_fill_selected: (r, g, b, 255),
            center_glyph_selected: (255, 255, 255, 255),
        }
    }
}

/// Ring geometry of one render pass (canvas centered).
///
/// The band lies between an outer and an inner rounded rectangle, both
/// centered on the canvas with square bounding boxes (`outer * 2` and
/// `inner * 2`). Their corner radii follow `radialMenuCornerRadius`: at 50 the
/// corner radius equals the half extent (a circle), at 30 it is 0.6 of it (a
/// rounded square / "squircle"), and the values in between morph linearly.
struct Geometry {
    cx: f32,
    cy: f32,
    outer: f32,
    inner: f32,
    /// Corner radius of the outer boundary.
    outer_corner: f32,
    /// Corner radius of the inner boundary.
    inner_corner: f32,
}

impl Geometry {
    /// Whether the ring is a circle (the default `radialMenuCornerRadius` 50).
    fn circular(&self) -> bool {
        self.outer_corner >= self.outer - 0.01
    }
}

/// Rectangle given as `(x, y, width, height)`.
type RectF = (f32, f32, f32, f32);

fn fill(pixmap: &mut Pixmap, path: &tiny_skia::Path, color: Rgba, rule: FillRule) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(color.0, color.1, color.2, color.3);
    pixmap.fill_path(path, &paint, rule, Transform::identity(), None);
}

fn stroke(pixmap: &mut Pixmap, path: &tiny_skia::Path, color: Rgba, width: f32) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(color.0, color.1, color.2, color.3);
    let stroke = Stroke {
        width,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

/// Strokes `path` with round caps and joins (used by all glyph strokes).
fn stroke_round(pixmap: &mut Pixmap, path: &tiny_skia::Path, color: Rgba, width: f32) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(color.0, color.1, color.2, color.3);
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

fn circle_path(cx: f32, cy: f32, radius: f32) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();
    builder.push_circle(cx, cy, radius.max(0.0));
    builder.finish()
}

/// Appends an arc (degrees, 0° = right, positive = clockwise on screen) as
/// line segments. The first point is a `move_to` when `move_first` is set.
fn push_arc(
    builder: &mut PathBuilder,
    cx: f32,
    cy: f32,
    radius: f32,
    start_deg: f64,
    end_deg: f64,
    move_first: bool,
) {
    let span = (end_deg - start_deg).abs();
    let steps = ((span / 3.0).ceil() as usize).max(2);
    for step in 0..=steps {
        let t = step as f64 / steps as f64;
        let angle = (start_deg + (end_deg - start_deg) * t).to_radians();
        let x = cx + radius * angle.cos() as f32;
        let y = cy + radius * angle.sin() as f32;
        if move_first && step == 0 {
            builder.move_to(x, y);
        } else {
            builder.line_to(x, y);
        }
    }
}

/// Annular sector from `angle_deg - half_span` to `angle_deg + half_span`.
fn sector_path(
    cx: f32,
    cy: f32,
    inner: f32,
    outer: f32,
    angle_deg: f64,
    half_span: f64,
) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();
    push_arc(
        &mut builder,
        cx,
        cy,
        outer,
        angle_deg - half_span,
        angle_deg + half_span,
        true,
    );
    push_arc(
        &mut builder,
        cx,
        cy,
        inner,
        angle_deg + half_span,
        angle_deg - half_span,
        false,
    );
    builder.close();
    builder.finish()
}

fn polar(cx: f32, cy: f32, radius: f32, angle_deg: f64) -> (f32, f32) {
    let angle = angle_deg.to_radians();
    (
        cx + radius * angle.cos() as f32,
        cy + radius * angle.sin() as f32,
    )
}

// ---------------------------------------------------------------------------
// Ring shape helpers (`radialMenuCornerRadius` morphs circle <-> squircle).
// ---------------------------------------------------------------------------

/// Closed shape of half extent `half` around `(cx, cy)`: an exact circle when
/// `corner` reaches `half` (the circular default), a rounded rectangle
/// otherwise.
fn shape_path(cx: f32, cy: f32, half: f32, corner: f32) -> Option<tiny_skia::Path> {
    let half = half.max(0.0);
    if corner >= half - 0.01 {
        circle_path(cx, cy, half)
    } else {
        rounded_rect_path(cx - half, cy - half, half * 2.0, half * 2.0, corner)
    }
}

/// Ring band between the outer and the inner boundary (EvenOdd: the inner
/// shape is the hole). The circular default uses exact circle subpaths so the
/// default render stays pixel-identical to the pre-shape renderer.
fn ring_path(geometry: &Geometry) -> Option<tiny_skia::Path> {
    if geometry.circular() && geometry.inner_corner >= geometry.inner - 0.01 {
        let mut builder = PathBuilder::new();
        builder.push_circle(geometry.cx, geometry.cy, geometry.outer);
        builder.push_circle(geometry.cx, geometry.cy, geometry.inner);
        return builder.finish();
    }
    let outer = rounded_rect_path(
        geometry.cx - geometry.outer,
        geometry.cy - geometry.outer,
        geometry.outer * 2.0,
        geometry.outer * 2.0,
        geometry.outer_corner,
    )?;
    let inner = rounded_rect_path(
        geometry.cx - geometry.inner,
        geometry.cy - geometry.inner,
        geometry.inner * 2.0,
        geometry.inner * 2.0,
        geometry.inner_corner,
    )?;
    let mut builder = PathBuilder::new();
    builder.push_path(&outer);
    builder.push_path(&inner);
    builder.finish()
}

/// Distance from the center to the boundary of a rounded rectangle with half
/// extent `half` and corner radius `corner` along `angle` (radians).
fn boundary_radius(half: f32, corner: f32, angle: f32) -> f32 {
    let half = half.max(0.0);
    let r = corner.clamp(0.0, half);
    // Corner arc centers sit `half - r` from the axes.
    let corner_center = half - r;
    let cos = angle.cos().abs();
    let sin = angle.sin().abs();
    if corner_center <= 1e-4 {
        // `r == half`: a circle, every ray reaches the boundary at `half`.
        return half;
    }
    let (major, minor) = if cos >= sin { (cos, sin) } else { (sin, cos) };
    if major <= 1e-6 {
        return half;
    }
    if minor * half <= corner_center * major {
        // The ray hits the flat side before the corner arc.
        return (half / major).max(0.0);
    }
    // Intersect the ray with the corner circle centered at
    // `(corner_center, corner_center)`.
    let projection = corner_center * (cos + sin);
    let discriminant = r * r - 2.0 * corner_center * corner_center + projection * projection;
    if discriminant <= 0.0 {
        return half;
    }
    projection + discriminant.sqrt()
}

/// Mid-band radius along `angle_deg`: keeps glyphs centered in the ring band
/// for both the circular and the squircle shape.
fn mid_radius(geometry: &Geometry, angle_deg: f64) -> f32 {
    let angle = (angle_deg as f32).to_radians();
    let outer = boundary_radius(geometry.outer, geometry.outer_corner, angle);
    let inner = boundary_radius(geometry.inner, geometry.inner_corner, angle);
    (outer + inner) / 2.0
}

/// Polar wedge from the center out to `reach`: the accent sector shape used
/// for non-circular rings, clipped to the ring band with a mask.
fn wedge_path(
    cx: f32,
    cy: f32,
    reach: f32,
    angle_deg: f64,
    half_span: f64,
) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();
    builder.move_to(cx, cy);
    push_arc(
        &mut builder,
        cx,
        cy,
        reach,
        angle_deg - half_span,
        angle_deg + half_span,
        false,
    );
    builder.close();
    builder.finish()
}

/// Fills `path` with a solid color clipped by `mask`.
fn fill_masked(
    pixmap: &mut Pixmap,
    path: &tiny_skia::Path,
    color: Rgba,
    rule: FillRule,
    mask: &Mask,
) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(color.0, color.1, color.2, color.3);
    pixmap.fill_path(path, &paint, rule, Transform::identity(), Some(mask));
}

// ---------------------------------------------------------------------------
// Small vector primitives used by the glyphs.
// ---------------------------------------------------------------------------

fn fill_rect(pixmap: &mut Pixmap, rect: RectF, color: Rgba) {
    let mut builder = PathBuilder::new();
    builder.push_rect(
        match tiny_skia::Rect::from_xywh(rect.0, rect.1, rect.2.max(0.0), rect.3.max(0.0)) {
            Some(rect) => rect,
            None => return,
        },
    );
    if let Some(path) = builder.finish() {
        fill(pixmap, &path, color, FillRule::Winding);
    }
}

fn fill_round_rect(pixmap: &mut Pixmap, rect: RectF, radius: f32, color: Rgba) {
    if let Some(path) = rounded_rect_path(rect.0, rect.1, rect.2, rect.3, radius) {
        fill(pixmap, &path, color, FillRule::Winding);
    }
}

fn stroke_round_rect(pixmap: &mut Pixmap, rect: RectF, radius: f32, width: f32, color: Rgba) {
    if let Some(path) = rounded_rect_path(rect.0, rect.1, rect.2, rect.3, radius) {
        stroke_round(pixmap, &path, color, width);
    }
}

fn fill_circle(pixmap: &mut Pixmap, center: (f32, f32), radius: f32, color: Rgba) {
    if let Some(path) = circle_path(center.0, center.1, radius) {
        fill(pixmap, &path, color, FillRule::Winding);
    }
}

fn stroke_circle(pixmap: &mut Pixmap, center: (f32, f32), radius: f32, width: f32, color: Rgba) {
    if let Some(path) = circle_path(center.0, center.1, radius) {
        stroke_round(pixmap, &path, color, width);
    }
}

fn stroke_arc(
    pixmap: &mut Pixmap,
    center: (f32, f32),
    radius: f32,
    start_deg: f64,
    end_deg: f64,
    width: f32,
    color: Rgba,
) {
    let mut builder = PathBuilder::new();
    push_arc(
        &mut builder,
        center.0,
        center.1,
        radius,
        start_deg,
        end_deg,
        true,
    );
    if let Some(path) = builder.finish() {
        stroke_round(pixmap, &path, color, width);
    }
}

fn stroke_line(pixmap: &mut Pixmap, from: (f32, f32), to: (f32, f32), width: f32, color: Rgba) {
    let mut builder = PathBuilder::new();
    builder.move_to(from.0, from.1);
    builder.line_to(to.0, to.1);
    if let Some(path) = builder.finish() {
        stroke_round(pixmap, &path, color, width);
    }
}

fn stroke_polyline(pixmap: &mut Pixmap, points: &[(f32, f32)], width: f32, color: Rgba) {
    let Some(first) = points.first() else {
        return;
    };
    let mut builder = PathBuilder::new();
    builder.move_to(first.0, first.1);
    for (x, y) in points.iter().skip(1) {
        builder.line_to(*x, *y);
    }
    if let Some(path) = builder.finish() {
        stroke_round(pixmap, &path, color, width);
    }
}

fn fill_polygon(pixmap: &mut Pixmap, points: &[(f32, f32)], color: Rgba) {
    let Some(first) = points.first() else {
        return;
    };
    let mut builder = PathBuilder::new();
    builder.move_to(first.0, first.1);
    for (x, y) in points.iter().skip(1) {
        builder.line_to(*x, *y);
    }
    builder.close();
    if let Some(path) = builder.finish() {
        fill(pixmap, &path, color, FillRule::Winding);
    }
}

fn normalize(v: (f32, f32)) -> (f32, f32) {
    let len = (v.0 * v.0 + v.1 * v.1).sqrt();
    if len <= f32::EPSILON {
        (0.0, 0.0)
    } else {
        (v.0 / len, v.1 / len)
    }
}

/// Filled triangular arrowhead with its base centered at `base` and its tip at
/// `tip`.
fn fill_arrow(
    pixmap: &mut Pixmap,
    base: (f32, f32),
    tip: (f32, f32),
    half_width: f32,
    color: Rgba,
) {
    let dir = normalize((tip.0 - base.0, tip.1 - base.1));
    if dir.0 == 0.0 && dir.1 == 0.0 {
        return;
    }
    let perpendicular = (-dir.1, dir.0);
    let left = (
        base.0 + perpendicular.0 * half_width,
        base.1 + perpendicular.1 * half_width,
    );
    let right = (
        base.0 - perpendicular.0 * half_width,
        base.1 - perpendicular.1 * half_width,
    );
    fill_polygon(pixmap, &[tip, left, right], color);
}

fn rect_around(center: (f32, f32), half: f32) -> RectF {
    (center.0 - half, center.1 - half, half * 2.0, half * 2.0)
}

fn inset_rect(rect: RectF, inset: f32) -> RectF {
    (
        rect.0 + inset,
        rect.1 + inset,
        (rect.2 - inset * 2.0).max(0.0),
        (rect.3 - inset * 2.0).max(0.0),
    )
}

// ---------------------------------------------------------------------------
// Action glyphs (drawn geometrically, no font files).
// ---------------------------------------------------------------------------

/// Normalized `(x0, y0, x1, y1)` sub-rectangle of the "window layout" glyphs
/// (halves, center halves, quarters, thirds and fourths).
fn layout_block_fraction(direction: WindowDirection) -> Option<[f32; 4]> {
    use WindowDirection as D;
    Some(match direction {
        D::TopHalf => [0.0, 0.0, 1.0, 0.5],
        D::BottomHalf => [0.0, 0.5, 1.0, 1.0],
        D::LeftHalf => [0.0, 0.0, 0.5, 1.0],
        D::RightHalf => [0.5, 0.0, 1.0, 1.0],
        D::HorizontalCenterHalf => [0.0, 0.25, 1.0, 0.75],
        D::VerticalCenterHalf => [0.25, 0.0, 0.75, 1.0],
        D::TopLeftQuarter => [0.0, 0.0, 0.5, 0.5],
        D::TopRightQuarter => [0.5, 0.0, 1.0, 0.5],
        D::BottomRightQuarter => [0.5, 0.5, 1.0, 1.0],
        D::BottomLeftQuarter => [0.0, 0.5, 0.5, 1.0],
        D::LeftThird => [0.0, 0.0, 1.0 / 3.0, 1.0],
        D::RightThird => [2.0 / 3.0, 0.0, 1.0, 1.0],
        D::TopThird => [0.0, 0.0, 1.0, 1.0 / 3.0],
        D::BottomThird => [0.0, 2.0 / 3.0, 1.0, 1.0],
        D::HorizontalCenterThird => [0.0, 1.0 / 3.0, 1.0, 2.0 / 3.0],
        D::VerticalCenterThird => [1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0],
        D::LeftTwoThirds => [0.0, 0.0, 2.0 / 3.0, 1.0],
        D::RightTwoThirds => [1.0 / 3.0, 0.0, 1.0, 1.0],
        D::TopTwoThirds => [0.0, 0.0, 1.0, 2.0 / 3.0],
        D::BottomTwoThirds => [0.0, 1.0 / 3.0, 1.0, 1.0],
        D::FirstFourth => [0.0, 0.0, 0.25, 1.0],
        D::SecondFourth => [0.25, 0.0, 0.5, 1.0],
        D::ThirdFourth => [0.5, 0.0, 0.75, 1.0],
        D::FourthFourth => [0.75, 0.0, 1.0, 1.0],
        D::LeftThreeFourths => [0.0, 0.0, 0.75, 1.0],
        D::RightThreeFourths => [0.25, 0.0, 1.0, 1.0],
        _ => return None,
    })
}

/// Cardinal/vector direction of the single-arrow glyphs.
fn arrow_direction(direction: WindowDirection) -> Option<(f32, f32)> {
    use WindowDirection as D;
    Some(match direction {
        D::MoveUp | D::FocusUp | D::GrowTop | D::Unstash => (0.0, -1.0),
        D::MoveDown | D::FocusDown | D::GrowBottom | D::ShrinkTop => (0.0, 1.0),
        D::MoveLeft | D::FocusLeft | D::GrowLeft | D::ShrinkLeft => (-1.0, 0.0),
        D::MoveRight | D::FocusRight | D::GrowRight | D::ShrinkRight => (1.0, 0.0),
        D::Larger | D::ScaleUp => (1.0, -1.0),
        D::Smaller | D::ScaleDown => (-1.0, 1.0),
        _ => return None,
    })
}

/// Number of a `MoveToSpaceN` / `SwitchToSpaceN` action (`0` for anything else).
fn space_index(direction: WindowDirection) -> u8 {
    use WindowDirection as D;
    match direction {
        D::MoveToSpace1 | D::SwitchToSpace1 => 1,
        D::MoveToSpace2 | D::SwitchToSpace2 => 2,
        D::MoveToSpace3 | D::SwitchToSpace3 => 3,
        D::MoveToSpace4 | D::SwitchToSpace4 => 4,
        D::MoveToSpace5 | D::SwitchToSpace5 => 5,
        D::MoveToSpace6 | D::SwitchToSpace6 => 6,
        D::MoveToSpace7 | D::SwitchToSpace7 => 7,
        D::MoveToSpace8 | D::SwitchToSpace8 => 8,
        D::MoveToSpace9 | D::SwitchToSpace9 => 9,
        D::MoveToSpace10 | D::SwitchToSpace10 => 10,
        D::MoveToSpace11 | D::SwitchToSpace11 => 11,
        D::MoveToSpace12 | D::SwitchToSpace12 => 12,
        D::MoveToSpace13 | D::SwitchToSpace13 => 13,
        D::MoveToSpace14 | D::SwitchToSpace14 => 14,
        D::MoveToSpace15 | D::SwitchToSpace15 => 15,
        D::MoveToSpace16 | D::SwitchToSpace16 => 16,
        _ => 0,
    }
}

/// Window-layout glyph: a rounded outline with a filled sub-rectangle.
fn draw_layout_block(
    pixmap: &mut Pixmap,
    center: (f32, f32),
    half: f32,
    fraction: [f32; 4],
    color: Rgba,
) {
    let x0 = center.0 - half;
    let y0 = center.1 - half;
    let side = half * 2.0;
    let fx0 = x0 + fraction[0] * side;
    let fy0 = y0 + fraction[1] * side;
    let fx1 = x0 + fraction[2] * side;
    let fy1 = y0 + fraction[3] * side;
    // Filled part first: the outline stroke drawn afterwards covers the sub-pixel
    // overhang where the square fill meets the rounded box corners.
    fill_rect(pixmap, (fx0, fy0, fx1 - fx0, fy1 - fy0), color);
    stroke_round_rect(
        pixmap,
        (x0, y0, side, side),
        half * 0.24,
        (half * 0.26).max(1.1),
        color,
    );
}

/// Single arrow pointing along `dir`.
fn draw_arrow_glyph(
    pixmap: &mut Pixmap,
    center: (f32, f32),
    half: f32,
    dir: (f32, f32),
    color: Rgba,
) {
    let (dx, dy) = normalize(dir);
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    let reach = half * 0.98;
    let tip = (center.0 + dx * reach, center.1 + dy * reach);
    let tail = (center.0 - dx * half * 0.95, center.1 - dy * half * 0.95);
    let head = (half * 0.78).max(1.5);
    let base = (tip.0 - dx * head, tip.1 - dy * head);
    stroke_line(pixmap, tail, base, (half * 0.26).max(1.1), color);
    fill_arrow(pixmap, base, tip, half * 0.56, color);
}

/// Double-headed arrow along `dir` (maximize width/height, grow/shrink).
fn draw_double_arrow(
    pixmap: &mut Pixmap,
    center: (f32, f32),
    half: f32,
    dir: (f32, f32),
    color: Rgba,
) {
    let (dx, dy) = normalize(dir);
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    let reach = half * 0.98;
    let head = (half * 0.66).max(1.5);
    let positive = (center.0 + dx * reach, center.1 + dy * reach);
    let negative = (center.0 - dx * reach, center.1 - dy * reach);
    let base_positive = (positive.0 - dx * head, positive.1 - dy * head);
    let base_negative = (negative.0 + dx * head, negative.1 + dy * head);
    stroke_line(
        pixmap,
        base_negative,
        base_positive,
        (half * 0.26).max(1.1),
        color,
    );
    fill_arrow(pixmap, base_positive, positive, half * 0.5, color);
    fill_arrow(pixmap, base_negative, negative, half * 0.5, color);
}

/// Screen symbol (rounded outline) with an arrow pointing along `dir`.
fn draw_screen_arrow(
    pixmap: &mut Pixmap,
    center: (f32, f32),
    half: f32,
    dir: (f32, f32),
    color: Rgba,
) {
    stroke_round_rect(
        pixmap,
        rect_around(center, half),
        half * 0.24,
        (half * 0.22).max(1.0),
        color,
    );
    draw_arrow_glyph(pixmap, center, half * 0.72, dir, color);
}

/// Two overlapping "space" cards; the front card (filled) sits in the travel
/// direction so next/previous stay distinguishable.
fn draw_space_cards(
    pixmap: &mut Pixmap,
    center: (f32, f32),
    half: f32,
    direction: f32,
    color: Rgba,
) {
    let card_w = half * 1.0;
    let card_h = half * 0.9;
    let stroke_width = (half * 0.24).max(1.0);
    let back_x = center.0 - direction * half * 0.5;
    let front_x = center.0 + direction * half * 0.5;
    stroke_round_rect(
        pixmap,
        (
            back_x - card_w / 2.0,
            center.1 - card_h / 2.0 - half * 0.3,
            card_w,
            card_h,
        ),
        half * 0.22,
        stroke_width,
        color,
    );
    fill_round_rect(
        pixmap,
        (
            front_x - card_w / 2.0,
            center.1 - card_h / 2.0 + half * 0.3,
            card_w,
            card_h,
        ),
        half * 0.22,
        color,
    );
}

/// Two stacked cards (cycle / focus-next-in-stack).
fn draw_stack(pixmap: &mut Pixmap, center: (f32, f32), half: f32, color: Rgba) {
    let stroke_width = (half * 0.24).max(1.0);
    stroke_round_rect(
        pixmap,
        (
            center.0 - half * 0.95,
            center.1 - half * 0.9,
            half * 1.35,
            half * 1.2,
        ),
        half * 0.22,
        stroke_width,
        color,
    );
    fill_round_rect(
        pixmap,
        (
            center.0 - half * 0.4,
            center.1 - half * 0.3,
            half * 1.35,
            half * 1.2,
        ),
        half * 0.22,
        color,
    );
}

/// "Move to space N" symbol: a card plus up to four pips.
fn draw_space_pips(pixmap: &mut Pixmap, center: (f32, f32), half: f32, index: u8, color: Rgba) {
    stroke_round_rect(
        pixmap,
        (
            center.0 - half * 0.9,
            center.1 - half * 0.95,
            half * 1.8,
            half * 1.05,
        ),
        half * 0.22,
        (half * 0.24).max(1.0),
        color,
    );
    let count = usize::from(index.clamp(1, 4));
    let spacing = half * 0.45;
    let start = center.0 - spacing * (count as f32 - 1.0) / 2.0;
    for pip in 0..count {
        fill_circle(
            pixmap,
            (start + spacing * pip as f32, center.1 + half * 0.58),
            half * 0.16,
            color,
        );
    }
}

/// Circular arrow (undo / revert).
fn draw_undo_glyph(pixmap: &mut Pixmap, center: (f32, f32), half: f32, color: Rgba) {
    let radius = half * 0.66;
    let start = 40.0_f64;
    let end = 320.0_f64;
    stroke_arc(
        pixmap,
        center,
        radius,
        start,
        end,
        (half * 0.26).max(1.1),
        color,
    );
    let angle = end.to_radians();
    let base = (
        center.0 + radius * angle.cos() as f32,
        center.1 + radius * angle.sin() as f32,
    );
    // Tangent of a clockwise sweep: (-sin, cos).
    let tangent = (-angle.sin() as f32, angle.cos() as f32);
    let tip = (
        base.0 + tangent.0 * half * 0.7,
        base.1 + tangent.1 * half * 0.7,
    );
    fill_arrow(pixmap, base, tip, half * 0.46, color);
}

/// Four corner brackets (initial frame).
fn draw_corner_brackets(pixmap: &mut Pixmap, center: (f32, f32), half: f32, color: Rgba) {
    let arm = half * 0.72;
    let stroke_width = (half * 0.26).max(1.1);
    let reach = half * 0.92;
    let left = center.0 - reach;
    let right = center.0 + reach;
    let top = center.1 - reach;
    let bottom = center.1 + reach;
    for (corner, horizontal, vertical) in [
        ((left, top), (left + arm, top), (left, top + arm)),
        ((right, top), (right - arm, top), (right, top + arm)),
        ((left, bottom), (left + arm, bottom), (left, bottom - arm)),
        (
            (right, bottom),
            (right - arm, bottom),
            (right, bottom - arm),
        ),
    ] {
        stroke_line(pixmap, corner, horizontal, stroke_width, color);
        stroke_line(pixmap, corner, vertical, stroke_width, color);
    }
}

/// Fallback marker: a clean circle outline.
fn draw_default_marker(pixmap: &mut Pixmap, center: (f32, f32), half: f32, color: Rgba) {
    stroke_circle(pixmap, center, half * 0.72, (half * 0.28).max(1.1), color);
}

/// Draws the action glyph for `action` centered at `center` inside a
/// `size x size` square box.
fn draw_glyph(
    pixmap: &mut Pixmap,
    action: &WindowAction,
    center: (f32, f32),
    size: f32,
    color: Rgba,
) {
    use WindowDirection as D;
    let half = size / 2.0;
    let stroke_width = (half * 0.26).max(1.1);
    let direction = action.direction;

    if let Some(fraction) = layout_block_fraction(direction) {
        draw_layout_block(pixmap, center, half, fraction, color);
        return;
    }
    if let Some(dir) = arrow_direction(direction) {
        draw_arrow_glyph(pixmap, center, half, dir, color);
        return;
    }
    let space = space_index(direction);
    if space > 0 {
        draw_space_pips(pixmap, center, half, space, color);
        return;
    }

    match direction {
        D::Maximize => stroke_round_rect(
            pixmap,
            rect_around(center, half),
            half * 0.22,
            stroke_width,
            color,
        ),
        D::AlmostMaximize => {
            stroke_round_rect(
                pixmap,
                rect_around(center, half),
                half * 0.22,
                stroke_width,
                color,
            );
            stroke_round_rect(
                pixmap,
                inset_rect(rect_around(center, half), half * 0.46),
                half * 0.12,
                stroke_width * 0.8,
                color,
            );
        }
        D::FillAvailableSpace => {
            stroke_round_rect(
                pixmap,
                rect_around(center, half),
                half * 0.22,
                stroke_width,
                color,
            );
            fill_round_rect(
                pixmap,
                inset_rect(rect_around(center, half), half * 0.34),
                half * 0.12,
                color,
            );
        }
        D::Fullscreen => fill_round_rect(pixmap, rect_around(center, half), half * 0.22, color),
        D::MaximizeWidth | D::GrowHorizontal | D::ShrinkHorizontal => {
            draw_double_arrow(pixmap, center, half, (1.0, 0.0), color);
        }
        D::MaximizeHeight | D::GrowVertical | D::ShrinkVertical => {
            draw_double_arrow(pixmap, center, half, (0.0, 1.0), color);
        }
        D::Center => {
            stroke_round_rect(
                pixmap,
                rect_around(center, half),
                half * 0.22,
                stroke_width,
                color,
            );
            fill_round_rect(
                pixmap,
                inset_rect(rect_around(center, half), half * 0.6),
                half * 0.12,
                color,
            );
        }
        D::MacOSCenter => {
            stroke_circle(pixmap, center, half * 0.95, stroke_width, color);
            fill_circle(pixmap, center, half * 0.36, color);
        }
        D::Undo => draw_undo_glyph(pixmap, center, half, color),
        D::InitialFrame => draw_corner_brackets(pixmap, center, half, color),
        D::Hide | D::Stash => {
            stroke_round_rect(
                pixmap,
                rect_around(center, half),
                half * 0.22,
                stroke_width,
                color,
            );
            stroke_line(
                pixmap,
                (center.0 - half * 0.8, center.1 - half * 0.8),
                (center.0 + half * 0.8, center.1 + half * 0.8),
                stroke_width,
                color,
            );
        }
        D::Minimize => {
            stroke_polyline(
                pixmap,
                &[
                    (center.0 - half * 0.7, center.1 - half * 0.8),
                    (center.0, center.1 - half * 0.1),
                    (center.0 + half * 0.7, center.1 - half * 0.8),
                ],
                stroke_width,
                color,
            );
            fill_round_rect(
                pixmap,
                (
                    center.0 - half * 0.85,
                    center.1 + half * 0.42,
                    half * 1.7,
                    (half * 0.35).max(1.2),
                ),
                half * 0.15,
                color,
            );
        }
        D::MinimizeOthers => {
            fill_round_rect(
                pixmap,
                (
                    center.0 - half * 0.8,
                    center.1 - half * 0.82,
                    half * 0.54,
                    half * 1.64,
                ),
                half * 0.14,
                color,
            );
            fill_round_rect(
                pixmap,
                (
                    center.0 + half * 0.26,
                    center.1 - half * 0.82,
                    half * 0.54,
                    half * 1.64,
                ),
                half * 0.14,
                color,
            );
        }
        D::Close => {
            stroke_line(
                pixmap,
                (center.0 - half * 0.72, center.1 - half * 0.72),
                (center.0 + half * 0.72, center.1 + half * 0.72),
                stroke_width,
                color,
            );
            stroke_line(
                pixmap,
                (center.0 + half * 0.72, center.1 - half * 0.72),
                (center.0 - half * 0.72, center.1 + half * 0.72),
                stroke_width,
                color,
            );
        }
        D::NextScreen | D::RightScreen => {
            draw_screen_arrow(pixmap, center, half, (1.0, 0.0), color)
        }
        D::PreviousScreen | D::LeftScreen => {
            draw_screen_arrow(pixmap, center, half, (-1.0, 0.0), color);
        }
        D::TopScreen => draw_screen_arrow(pixmap, center, half, (0.0, -1.0), color),
        D::BottomScreen => draw_screen_arrow(pixmap, center, half, (0.0, 1.0), color),
        D::NextSpace | D::SwitchToNextSpace => draw_space_cards(pixmap, center, half, 1.0, color),
        D::PreviousSpace | D::SwitchToPreviousSpace => {
            draw_space_cards(pixmap, center, half, -1.0, color);
        }
        D::FocusNextInStack | D::Cycle => draw_stack(pixmap, center, half, color),
        _ => draw_default_marker(pixmap, center, half, color),
    }
}

// ---------------------------------------------------------------------------
// Segment dividers.
// ---------------------------------------------------------------------------

/// Boundary angles halfway between adjacent directional slots (normalized to
/// `0..360` and sorted clockwise). Empty when fewer than two directional slots
/// exist, so single-direction and center-only menus have no separators.
fn divider_angles(slots: &[RadialSlot]) -> Vec<f64> {
    let mut angles: Vec<f64> = slots
        .iter()
        .filter_map(|slot| slot.angle_deg)
        .filter(|angle| angle.is_finite())
        .map(|angle| angle.rem_euclid(360.0))
        .collect();
    if angles.len() < 2 {
        return Vec::new();
    }
    angles.sort_by(f64::total_cmp);
    let mut dividers = Vec::with_capacity(angles.len());
    for (index, angle) in angles.iter().enumerate() {
        let next = angles.get(index + 1).copied().unwrap_or(angles[0] + 360.0);
        dividers.push((angle + next) / 2.0);
    }
    dividers
}

/// Butt-capped straight stroke (separators stay inside the ring band).
fn stroke_separator(
    pixmap: &mut Pixmap,
    from: (f32, f32),
    to: (f32, f32),
    width: f32,
    color: Rgba,
) {
    let mut builder = PathBuilder::new();
    builder.move_to(from.0, from.1);
    builder.line_to(to.0, to.1);
    if let Some(path) = builder.finish() {
        stroke(pixmap, &path, color, width);
    }
}

/// Thin radial separator lines at the boundaries between adjacent directional
/// slots. Each line runs between the inner and outer shape intersections along
/// its boundary ray (shortened by the border width), so squircle rings and
/// thickness changes clip cleanly without bleeding outside the ring.
fn draw_segment_dividers(
    pixmap: &mut Pixmap,
    state: &RadialState,
    geometry: &Geometry,
    colors: &Palette,
    border_width: f32,
    separator_width: f32,
) {
    if colors.border.3 == 0 || separator_width <= 0.0 {
        return;
    }
    for angle in divider_angles(&state.slots) {
        let radians = (angle as f32).to_radians();
        let outer_reach = boundary_radius(geometry.outer, geometry.outer_corner, radians);
        let inner_reach = boundary_radius(geometry.inner, geometry.inner_corner, radians);
        let start = inner_reach + border_width;
        let end = outer_reach - border_width;
        if end <= start {
            continue;
        }
        let from = polar(geometry.cx, geometry.cy, start, angle);
        let to = polar(geometry.cx, geometry.cy, end, angle);
        stroke_separator(pixmap, from, to, separator_width, colors.border);
    }
}

/// Action glyphs of the directional slots.
fn draw_slot_glyphs(
    pixmap: &mut Pixmap,
    state: &RadialState,
    geometry: &Geometry,
    colors: &Palette,
) {
    for (index, slot) in state.slots.iter().enumerate() {
        let Some(angle_deg) = slot.angle_deg else {
            // The center slot is drawn with the center disc.
            continue;
        };
        let selected = state.selected == Some(index);
        let radius = mid_radius(geometry, angle_deg);
        let (x, y) = polar(geometry.cx, geometry.cy, radius, angle_deg);
        // Exact box sizes so half sizes are representable and the filled half of
        // the layout glyphs ends on a pixel boundary.
        let size = if selected { 15.0 } else { 13.0 };
        let color = if selected {
            colors.glyph_selected
        } else {
            colors.marker
        };
        draw_glyph(pixmap, &slot.action, (x, y), size, color);
    }
}

/// Center disc carrying the center slot glyph (or the Loop mark when the slot
/// list has no center action). Flat: a neutral disc with a 2 px accent outline
/// that fills with the accent (and a contrasting glyph) while selected.
fn draw_center_disc(
    pixmap: &mut Pixmap,
    state: &RadialState,
    geometry: &Geometry,
    colors: &Palette,
) {
    let center = (geometry.cx, geometry.cy);
    let radius = (geometry.inner * 0.36).clamp(10.0, 26.0);
    let center_slot = state.slots.iter().find(|slot| slot.angle_deg.is_none());
    let highlighted = state.slots.is_empty()
        || state
            .selected
            .and_then(|index| state.slots.get(index))
            .is_some_and(|slot| slot.angle_deg.is_none());

    let fill_color = if highlighted {
        colors.center_fill_selected
    } else {
        colors.center_fill
    };
    fill_circle(pixmap, center, radius, fill_color);

    // Flat 2 px accent outline (white in high contrast) just inside the rim.
    stroke_circle(
        pixmap,
        center,
        (radius - 1.0).max(1.0),
        2.0,
        colors.center_outline,
    );

    let size = if highlighted { 20.0 } else { 18.0 };
    let glyph_color = if highlighted {
        colors.center_glyph_selected
    } else {
        colors.center_glyph
    };
    match center_slot {
        Some(slot) => draw_glyph(pixmap, &slot.action, center, size, glyph_color),
        None => {
            let mark_color = if highlighted {
                colors.center_glyph_selected
            } else {
                colors.loop_mark
            };
            draw_loop_mark(pixmap, center, size / 2.0, mark_color);
        }
    }
}

/// The Loop mark: an open ring with a dot at the arc start.
fn draw_loop_mark(pixmap: &mut Pixmap, center: (f32, f32), half: f32, color: Rgba) {
    let radius = half * 0.72;
    let width = (half * 0.3).max(1.4);
    stroke_arc(pixmap, center, radius, -60.0, 210.0, width, color);
    let angle = (-60.0_f64).to_radians();
    fill_circle(
        pixmap,
        (
            center.0 + radius * angle.cos() as f32,
            center.1 + radius * angle.sin() as f32,
        ),
        width * 0.8,
        color,
    );
}

/// Renders the radial menu into a premultiplied BGRA buffer of exactly
/// `RADIAL_WINDOW_SIZE * RADIAL_WINDOW_SIZE * 4` bytes (180x180).
///
/// The ring is transparent outside the annulus. An empty slot list still draws
/// a placeholder ring with the accent center mark.
pub fn render_radial(state: &RadialState, style: &StyleSnapshot) -> Vec<u8> {
    let canvas = RADIAL_WINDOW_SIZE as u32;
    let Some(mut pixmap) = Pixmap::new(canvas, canvas) else {
        return vec![0u8; (canvas as usize) * (canvas as usize) * 4];
    };
    let colors = palette(style);
    let cx = canvas as f32 / 2.0;
    let cy = canvas as f32 / 2.0;

    let outer = state.radius.clamp(20.0, RADIAL_OUTER_RADIUS) as f32;
    let thickness = if style.radial_thickness.is_finite() {
        style
            .radial_thickness
            .clamp(RADIAL_THICKNESS_MIN, RADIAL_THICKNESS_MAX) as f32
    } else {
        RADIAL_RING_THICKNESS as f32
    };
    let inner = (outer - thickness).max(4.0);
    let corner_setting = if style.radial_corner_radius.is_finite() {
        style
            .radial_corner_radius
            .clamp(RADIAL_CORNER_RADIUS_SQUIRCLE, RADIAL_CORNER_RADIUS_CIRCLE)
    } else {
        RADIAL_CORNER_RADIUS_CIRCLE
    };
    // A corner radius of 50 maps the rounded-rectangle corner radius onto the
    // half extent (a circle); 30 maps it to 0.6 of the half extent (squircle).
    let outer_corner = outer * (corner_setting / RADIAL_CORNER_RADIUS_CIRCLE) as f32;
    let inner_corner = if corner_setting >= RADIAL_CORNER_RADIUS_CIRCLE {
        inner
    } else {
        (outer_corner - (outer - inner)).clamp(0.0, inner)
    };
    let geometry = Geometry {
        cx,
        cy,
        outer,
        inner,
        outer_corner,
        inner_corner,
    };
    let stroke_width = if style.high_contrast { 3.0 } else { 1.5 };
    let separator_width = if style.high_contrast { 1.5 } else { 1.25 };

    // Flat neutral ring band (outer minus inner shape via EvenOdd).
    let ring = ring_path(&geometry);
    let mut ring_mask: Option<Mask> = None;
    if let Some(ring) = &ring {
        fill(&mut pixmap, ring, colors.ring, FillRule::EvenOdd);
        if !geometry.circular()
            && let Some(mut mask) = Mask::new(canvas, canvas)
        {
            mask.fill_path(ring, FillRule::EvenOdd, true, Transform::identity());
            ring_mask = Some(mask);
        }
    }

    // Thin radial separators between adjacent directional slots.
    draw_segment_dividers(
        &mut pixmap,
        state,
        &geometry,
        &colors,
        stroke_width,
        separator_width,
    );

    // Selected direction sector (±22.5°) drawn on top of the ring band. The
    // circular ring keeps the exact annular sector; shaped rings clip a polar
    // wedge to the ring band so the accent follows the rounded-square edges.
    let selection_angle = state.selection_angle_deg();
    if let Some(angle_deg) = selection_angle {
        if geometry.circular() {
            if let Some(path) = sector_path(cx, cy, inner, outer, angle_deg, SECTOR_HALF_SPAN_DEG) {
                fill(&mut pixmap, &path, colors.accent, FillRule::Winding);
            }
        } else if let Some(mask) = ring_mask.as_ref()
            && let Some(path) = wedge_path(cx, cy, outer * 1.6, angle_deg, SECTOR_HALF_SPAN_DEG)
        {
            fill_masked(&mut pixmap, &path, colors.accent, FillRule::Winding, mask);
        }
    }

    // Action glyphs on the ring.
    draw_slot_glyphs(&mut pixmap, state, &geometry, &colors);

    // Thin neutral outer and inner borders (`stroke(.quinary, lineWidth: 2)` in
    // 05 §7.4, flattened to a crisp 1.5 px line).
    let outer_border = shape_path(
        cx,
        cy,
        outer - stroke_width / 2.0,
        outer_corner - stroke_width / 2.0,
    );
    if let Some(path) = outer_border {
        stroke(&mut pixmap, &path, colors.border, stroke_width);
    }
    let inner_border = shape_path(
        cx,
        cy,
        inner + stroke_width / 2.0,
        inner_corner + stroke_width / 2.0,
    );
    if let Some(path) = inner_border {
        stroke(&mut pixmap, &path, colors.border, stroke_width);
    }

    // Center disc with the center-slot glyph (or the Loop mark).
    draw_center_disc(&mut pixmap, state, &geometry, &colors);

    pixmap_to_bgra(&pixmap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::{RadialSlot, RadialState};
    use loop_core::action::WindowAction;
    use loop_core::direction::WindowDirection;
    use loop_core::geom::Point;

    fn style() -> StyleSnapshot {
        StyleSnapshot::default()
    }

    fn sample_state(selected: Option<usize>) -> RadialState {
        let actions: Vec<WindowAction> = [
            WindowDirection::TopHalf,
            WindowDirection::RightHalf,
            WindowDirection::BottomHalf,
            WindowDirection::LeftHalf,
            WindowDirection::Maximize,
        ]
        .into_iter()
        .map(WindowAction::new)
        .collect();
        RadialState::from_actions(&actions, selected, Point::new(500.0, 400.0))
    }

    fn single_action_state(direction: WindowDirection) -> RadialState {
        RadialState::from_actions(
            &[WindowAction::new(direction)],
            None,
            Point::new(100.0, 100.0),
        )
    }

    fn alpha_at(buffer: &[u8], x: u32, y: u32) -> u8 {
        buffer[((y * 180 + x) * 4 + 3) as usize]
    }

    fn pixel_at(buffer: &[u8], x: u32, y: u32) -> [u8; 4] {
        let index = ((y * 180 + x) * 4) as usize;
        [
            buffer[index],
            buffer[index + 1],
            buffer[index + 2],
            buffer[index + 3],
        ]
    }

    #[test]
    fn canvas_is_180_square_and_transparent_corners() {
        let buffer = render_radial(&sample_state(None), &style());
        assert_eq!(buffer.len(), 180 * 180 * 4);
        // Corners are outside the ring.
        assert_eq!(alpha_at(&buffer, 0, 0), 0);
        assert_eq!(alpha_at(&buffer, 179, 179), 0);
        // Ring band (top center, radius 79) is opaque.
        assert!(alpha_at(&buffer, 90, 11) > 0);
        // Center glyph is visible.
        assert!(alpha_at(&buffer, 90, 90) > 0);
    }

    #[test]
    fn empty_slots_still_draw_placeholder_ring() {
        let state = RadialState {
            center: Point::new(0.0, 0.0),
            radius: RADIAL_OUTER_RADIUS,
            slots: Vec::new(),
            selected: None,
            selected_angle_deg: None,
        };
        let buffer = render_radial(&state, &style());
        assert_eq!(buffer.len(), 180 * 180 * 4);
        assert!(alpha_at(&buffer, 90, 11) > 0);
        assert!(alpha_at(&buffer, 90, 90) > 0);
    }

    #[test]
    fn slot_angles_follow_docs_formula() {
        // 9 slots => 8 directional at 45° steps starting at -90°, last is center.
        for index in 0..8 {
            let angle = crate::overlay::slot_angle_deg(index, 9);
            assert_eq!(angle, Some(index as f64 * 45.0 - 90.0));
        }
        assert_eq!(crate::overlay::slot_angle_deg(8, 9), None);
        // Single slot is the center slot.
        assert_eq!(crate::overlay::slot_angle_deg(0, 1), None);
        assert_eq!(crate::overlay::slot_angle_deg(0, 0), None);
    }

    #[test]
    fn selection_highlights_the_slot_sector() {
        let state = sample_state(None);
        let selected = sample_state(Some(0)); // angle -90° => top of the ring
        let plain = render_radial(&state, &style());
        let highlighted = render_radial(&selected, &style());
        assert_ne!(plain, highlighted);
        // The selected sector is filled with the accent color (BGR of #0078D7).
        let index = ((11 * 180 + 90) * 4) as usize;
        assert_eq!(&highlighted[index..index + 3], &[0xD7, 0x78, 0x00]);
        // Unselected top pixel is the neutral ring color.
        assert_ne!(&plain[index..index + 3], &[0xD7, 0x78, 0x00]);
    }

    #[test]
    fn high_contrast_differs_from_normal() {
        let state = sample_state(Some(0));
        let mut hc = style();
        hc.high_contrast = true;
        let normal = render_radial(&state, &style());
        let contrast = render_radial(&state, &hc);
        assert_ne!(normal, contrast);
        // High contrast selected sector is pure white.
        let index = ((11 * 180 + 90) * 4) as usize;
        assert_eq!(&contrast[index..index + 3], &[0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn accent_color_controls_highlight() {
        let mut red = style();
        red.accent = 0xFFE7_4833;
        let buffer = render_radial(&sample_state(Some(3)), &red);
        // Slot 3 angle = 3 * 90 - 90 = 180° => left side of ring.
        let index = ((90 * 180 + 11) * 4) as usize;
        assert_eq!(&buffer[index..index + 3], &[0x33, 0x48, 0xE7]);
    }

    #[test]
    fn radial_slot_constructors_are_usable() {
        let directional =
            RadialSlot::directional(WindowAction::new(WindowDirection::Maximize), -90.0);
        assert_eq!(directional.angle_deg, Some(-90.0));
        let center = RadialSlot::center(WindowAction::new(WindowDirection::Center));
        assert_eq!(center.angle_deg, None);

        let state = RadialState::from_actions(
            &[
                WindowAction::new(WindowDirection::Maximize),
                WindowAction::new(WindowDirection::Center),
            ],
            Some(1),
            Point::new(100.0, 100.0),
        );
        assert_eq!(state.slots.len(), 2);
        assert_eq!(state.slots[0].angle_deg, Some(-90.0));
        assert_eq!(state.slots[1].angle_deg, None);
        // Selected slot is the center slot => no directional highlight angle.
        assert_eq!(state.selection_angle_deg(), None);
        let mut with_angle = state.clone();
        with_angle.selected_angle_deg = Some(45.0);
        assert_eq!(with_angle.selection_angle_deg(), Some(45.0));
    }

    #[test]
    fn selected_slot_draws_a_white_glyph_over_the_accent_sector() {
        let plain = render_radial(&sample_state(None), &style());
        let selected = render_radial(&sample_state(Some(0)), &style());
        // Pixel inside the filled top half of the "top half" glyph (slot 0).
        let (x, y) = (90u32, 7u32);
        assert_eq!(pixel_at(&selected, x, y), [0xFF, 0xFF, 0xFF, 0xFF]);
        assert_ne!(pixel_at(&plain, x, y), [0xFF, 0xFF, 0xFF, 0xFF]);
        // A pixel inside the accent sector (radius 82, angle -110°) away from the
        // glyph box: accent in the selected render, neutral ring otherwise.
        let (sector_x, sector_y) = polar(90.0, 90.0, 82.0, -110.0);
        let (sector_x, sector_y) = (sector_x as u32, sector_y as u32);
        assert_eq!(
            pixel_at(&selected, sector_x, sector_y),
            [0xD7, 0x78, 0x00, 0xFF]
        );
        assert_ne!(
            pixel_at(&plain, sector_x, sector_y),
            pixel_at(&selected, sector_x, sector_y)
        );
    }

    #[test]
    fn center_disc_is_visible_and_highlights_when_selected() {
        let plain = render_radial(&sample_state(None), &style());
        assert!(alpha_at(&plain, 90, 90) > 0);
        // Slot 4 is the center slot (angle None).
        let selected = render_radial(&sample_state(Some(4)), &style());
        let center = pixel_at(&selected, 90, 90);
        // Selected center disc is filled with the opaque accent color (BGRA).
        assert_eq!(center, [0xD7, 0x78, 0x00, 0xFF]);
        assert_ne!(pixel_at(&plain, 90, 90), center);
        // The disc extends away from the center pixel as well.
        assert!(alpha_at(&selected, 90, 72) > 0);
        assert_ne!(pixel_at(&selected, 90, 72), pixel_at(&plain, 90, 72));
    }

    #[test]
    fn glyphs_change_pixels_for_different_actions() {
        let top = render_radial(&single_action_state(WindowDirection::TopHalf), &style());
        let maximize = render_radial(&single_action_state(WindowDirection::Maximize), &style());
        let close = render_radial(&single_action_state(WindowDirection::Close), &style());
        let thirds = render_radial(&single_action_state(WindowDirection::LeftThird), &style());
        assert_ne!(top, maximize);
        assert_ne!(maximize, close);
        assert_ne!(top, close);
        assert_ne!(close, thirds);
        assert_ne!(maximize, thirds);
    }

    #[test]
    fn every_window_direction_renders_as_ring_and_center_glyph() {
        let center = Point::new(50.0, 50.0);
        for direction in WindowDirection::ALL {
            let actions = [
                WindowAction::new(direction),
                WindowAction::new(WindowDirection::Maximize),
            ];
            // The action under test is a directional slot (top, -90°).
            let state = RadialState::from_actions(&actions, Some(0), center);
            let buffer = render_radial(&state, &style());
            assert_eq!(buffer.len(), 180 * 180 * 4, "direction {direction:?}");
            assert!(alpha_at(&buffer, 90, 11) > 0, "direction {direction:?}");
            assert_eq!(alpha_at(&buffer, 0, 0), 0, "direction {direction:?}");
            // And as the center slot glyph inside the center disc.
            let center_state =
                RadialState::from_actions(&[WindowAction::new(direction)], Some(0), center);
            let center_buffer = render_radial(&center_state, &style());
            assert_eq!(center_buffer.len(), 180 * 180 * 4);
            assert!(alpha_at(&center_buffer, 90, 90) > 0);
        }
    }

    #[test]
    fn small_radius_panels_still_render() {
        let mut state = sample_state(Some(0));
        state.radius = 30.0;
        let buffer = render_radial(&state, &style());
        assert_eq!(buffer.len(), 180 * 180 * 4);
        assert!(alpha_at(&buffer, 90, 70) > 0);
        assert_eq!(alpha_at(&buffer, 0, 0), 0);
        // High contrast with a small radius as well.
        let mut hc = style();
        hc.high_contrast = true;
        let contrast = render_radial(&state, &hc);
        assert!(alpha_at(&contrast, 90, 70) > 0);
    }

    #[test]
    fn ring_is_flat_without_sheen_or_glow() {
        let plain = render_radial(&sample_state(None), &style());
        // Symmetric ring points away from glyphs and dividers (angles -30° and
        // 210°, radius 79) carry the exact flat ring color.
        let ring = [0x31, 0x2A, 0x27, 0xFF];
        for angle in [-30.0_f64, 210.0] {
            let (x, y) = polar(90.0, 90.0, 79.0, angle);
            assert_eq!(
                pixel_at(&plain, x as u32, y as u32),
                ring,
                "ring sample at {angle}°"
            );
        }

        // Selection draws only the sector: the ring hole stays transparent
        // (no glow hugging the sector edges).
        let selected = render_radial(&sample_state(Some(0)), &style());
        let (x, y) = polar(90.0, 90.0, 67.0, -90.0);
        let (x, y) = (x as u32, y as u32);
        assert_eq!(alpha_at(&plain, x, y), 0);
        assert_eq!(alpha_at(&selected, x, y), 0);
        // And no drop shadow outside the outer edge of a smaller ring.
        let mut small = sample_state(Some(0));
        small.radius = 60.0;
        let small_selected = render_radial(&small, &style());
        for angle in [-90.0_f64, 0.0, 45.0, 180.0] {
            let (x, y) = polar(90.0, 90.0, 70.0, angle);
            let (x, y) = (x as u32, y as u32);
            assert_eq!(alpha_at(&small_selected, x, y), 0, "angle {angle}°");
        }
    }

    #[test]
    fn segment_separators_sit_between_adjacent_slots() {
        let state = sample_state(None); // 4 directional slots at -90°, 0°, 90°, 180°
        let buffer = render_radial(&state, &style());
        let ring = pixel_at(&buffer, 90, 160); // slot center (90°, radius 70.5)
        assert_eq!(ring, [0x31, 0x2A, 0x27, 0xFF]);
        // Boundary halfway between slots (45°, radius 70) is the divider line.
        let divider = pixel_at(&buffer, 139, 139);
        assert_ne!(divider, ring);
        let brightness = |p: [u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
        assert!(
            brightness(divider) > brightness(ring) + 60,
            "divider = {divider:?} ring = {ring:?}"
        );
        // Dividers exist at all four boundaries.
        for angle in [45.0_f64, 135.0, 225.0, 315.0] {
            let (x, y) = polar(90.0, 90.0, 70.5, angle);
            let (x, y) = (x as u32, y as u32);
            let all_ring = (-2i32..=2).all(|dx| {
                (-2i32..=2).all(|dy| {
                    let px = (x as i32 + dx).clamp(0, 179) as u32;
                    let py = (y as i32 + dy).clamp(0, 179) as u32;
                    pixel_at(&buffer, px, py) == ring
                })
            });
            assert!(!all_ring, "missing divider at {angle}°");
        }
    }

    #[test]
    fn fewer_than_two_directional_slots_have_no_separators() {
        // Two actions => one directional slot (top) + center: no dividers.
        let state = RadialState::from_actions(
            &[
                WindowAction::new(WindowDirection::TopHalf),
                WindowAction::new(WindowDirection::Center),
            ],
            None,
            Point::new(100.0, 100.0),
        );
        let buffer = render_radial(&state, &style());
        assert_eq!(pixel_at(&buffer, 140, 140), [0x31, 0x2A, 0x27, 0xFF]);
        assert!(divider_angles(&state.slots).is_empty());
        assert_eq!(divider_angles(&sample_state(None).slots).len(), 4);
    }

    #[test]
    fn thickness_setting_controls_ring_band() {
        let state = sample_state(None);
        let mut thin = style();
        thin.radial_thickness = 12.0;
        let mut thick = style();
        thick.radial_thickness = 35.0;
        let thin_buf = render_radial(&state, &thin);
        let thick_buf = render_radial(&state, &thick);
        assert_ne!(thin_buf, thick_buf);

        // Radius 70 at -45° (no glyph slot): inside the band for thickness 35
        // (inner radius 55) and inside the center hole for thickness 12
        // (inner radius 78).
        let (x, y) = polar(90.0, 90.0, 70.0, -45.0);
        let (x, y) = (x as u32, y as u32);
        assert!(alpha_at(&thick_buf, x, y) > 128);
        assert!(alpha_at(&thin_buf, x, y) < 16);
        // The outer band is still opaque for the thin ring (radius 84).
        let (x, y) = polar(90.0, 90.0, 84.0, -45.0);
        let (x, y) = (x as u32, y as u32);
        assert!(alpha_at(&thin_buf, x, y) > 128);

        // Out-of-range values clamp to 10..=35.
        let mut too_thick = style();
        too_thick.radial_thickness = 100.0;
        assert_eq!(render_radial(&state, &too_thick), thick_buf);
        let mut too_thin = style();
        too_thin.radial_thickness = 1.0;
        let mut min_thin = style();
        min_thin.radial_thickness = 10.0;
        assert_eq!(
            render_radial(&state, &too_thin),
            render_radial(&state, &min_thin)
        );
    }

    #[test]
    fn corner_radius_morphs_ring_between_squircle_and_circle() {
        let state = sample_state(None);
        let circle_buf = render_radial(&state, &style());
        let mut squircle = style();
        squircle.radial_corner_radius = 30.0;
        let squircle_buf = render_radial(&state, &squircle);
        assert_ne!(squircle_buf, circle_buf);

        // Corner pixels stay transparent for both shapes.
        assert_eq!(alpha_at(&squircle_buf, 0, 0), 0);
        assert_eq!(alpha_at(&circle_buf, 0, 0), 0);
        // Top center is inside both bands.
        assert!(alpha_at(&squircle_buf, 90, 11) > 0);
        assert!(alpha_at(&circle_buf, 90, 11) > 0);
        // On the diagonal the squircle extends past the circle: radius 100 at
        // -45° lies in the squircle band (82.9..104.9) but outside the circle
        // (radius 90).
        let (x, y) = polar(90.0, 90.0, 100.0, -45.0);
        let (x, y) = (x as u32, y as u32);
        assert_eq!(alpha_at(&circle_buf, x, y), 0);
        assert!(alpha_at(&squircle_buf, x, y) > 128);

        // Default (50) matches an explicit 50 exactly, and out-of-range values
        // clamp to the 30..=50 range.
        let mut circle = style();
        circle.radial_corner_radius = 50.0;
        assert_eq!(render_radial(&state, &circle), circle_buf);
        let mut too_round = style();
        too_round.radial_corner_radius = 100.0;
        assert_eq!(render_radial(&state, &too_round), circle_buf);
        let mut too_square = style();
        too_square.radial_corner_radius = 0.0;
        assert_eq!(render_radial(&state, &too_square), squircle_buf);
        // Intermediate values sit between the two extremes.
        let mut middle = style();
        middle.radial_corner_radius = 40.0;
        let middle_buf = render_radial(&state, &middle);
        assert_ne!(middle_buf, circle_buf);
        assert_ne!(middle_buf, squircle_buf);
    }

    #[test]
    fn squircle_selection_is_clipped_to_the_ring_and_high_contrast_works() {
        let mut squircle = style();
        squircle.radial_corner_radius = 30.0;
        let mut state = sample_state(None);
        // Direction selector at -45°: the wedge spans -67.5°..-22.5°.
        state.selected_angle_deg = Some(-45.0);
        let buffer = render_radial(&state, &squircle);
        // Inside the squircle band on the diagonal (radius 95) the accent fills
        // the sector.
        let (x, y) = polar(90.0, 90.0, 95.0, -45.0);
        let (x, y) = (x as u32, y as u32);
        assert_eq!(pixel_at(&buffer, x, y), [0xD7, 0x78, 0x00, 0xFF]);
        // Radius 115 at -45° is inside the wedge angle but outside the squircle
        // shape (outer diagonal reach 104.9): the mask keeps it transparent.
        let (x, y) = polar(90.0, 90.0, 115.0, -45.0);
        let (x, y) = (x as u32, y as u32);
        assert_eq!(alpha_at(&buffer, x, y), 0);

        // High contrast squircle still renders white selection on black ring.
        let mut hc = squircle;
        hc.high_contrast = true;
        let contrast = render_radial(&sample_state(Some(0)), &hc);
        let index = ((11 * 180 + 90) * 4) as usize;
        assert_eq!(&contrast[index..index + 3], &[0xFF, 0xFF, 0xFF]);
        assert_eq!(alpha_at(&contrast, 0, 0), 0);
        assert!(alpha_at(&contrast, 90, 90) > 0);
    }

    #[test]
    fn high_contrast_stays_pure_black_and_white() {
        let mut hc = style();
        hc.high_contrast = true;
        let plain = render_radial(&sample_state(None), &hc);
        // Neutral ring sample away from glyphs/dividers (angle -30°, radius 79)
        // is pure opaque black.
        let (x, y) = polar(90.0, 90.0, 79.0, -30.0);
        assert_eq!(pixel_at(&plain, x as u32, y as u32), [0, 0, 0, 255]);
        // The center disc is black with a white glyph/outline.
        assert_eq!(pixel_at(&plain, 90, 90), [0, 0, 0, 255]);
        let selected = render_radial(&sample_state(Some(0)), &hc);
        // Selected sector is pure white and its glyph pure black.
        assert_eq!(pixel_at(&selected, 90, 11), [255, 255, 255, 255]);
        assert_eq!(pixel_at(&selected, 90, 7), [0, 0, 0, 255]);
        // Selected center disc is pure white.
        let center_selected = render_radial(&sample_state(Some(4)), &hc);
        assert_eq!(pixel_at(&center_selected, 90, 90), [255, 255, 255, 255]);
    }

    #[test]
    fn light_theme_uses_the_flat_light_palette() {
        let mut light = style();
        light.dark = false;
        let buffer = render_radial(&sample_state(None), &light);
        // Neutral ring fill is #F7F8FA (BGRA order below).
        assert_eq!(pixel_at(&buffer, 90, 160), [0xFA, 0xF8, 0xF7, 0xFF]);
        // Center disc is flat white.
        assert_eq!(pixel_at(&buffer, 90, 90), [0xFF, 0xFF, 0xFF, 0xFF]);
        // Corners stay transparent.
        assert_eq!(alpha_at(&buffer, 0, 0), 0);
    }

    #[test]
    fn center_disc_outline_is_a_flat_accent_ring() {
        let plain = render_radial(&sample_state(None), &style());
        // Disc radius is inner * 0.36 ≈ 24.48; the 2 px outline sits just
        // inside the rim (radius 22.5..24.5). Pixel (90, 66) is ~23.5 px from
        // the center and lands on the accent outline.
        assert_eq!(pixel_at(&plain, 90, 66), [0xD7, 0x78, 0x00, 0xFF]);
        // The disc interior is the flat dark neutral, not accent.
        assert_eq!(pixel_at(&plain, 90, 90), [0x1D, 0x19, 0x17, 0xFF]);
    }
}
