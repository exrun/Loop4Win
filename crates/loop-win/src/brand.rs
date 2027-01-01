//! Loop brand mark renderer (`design/loop-visual-refresh/icons/loop-mark.svg`).
//!
//! The mark is a rounded square tile (`#21172B`, inset 5/128 like the SVG
//! viewBox) carrying an eight-dash accent ring (r=42, stroke 9, round caps,
//! dash 23 / gap 10, rotated -90°) around four light window panes (`#F4EFF8`,
//! 13x13 with radius 3). Rendered with tiny-skia at any pixel size and returned
//! as straight (non-premultiplied) 8-bit RGBA for egui / tray conversion.

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::render_preview::{argb_components, rounded_rect_path};

/// Brand accent color (lilac `#B65CEB`) as opaque ARGB.
pub const BRAND_ACCENT_ARGB: u32 = 0xFFB6_5CEB;

/// Tile background color (`#21172B`) as straight RGB.
const TILE_RGB: (u8, u8, u8) = (0x21, 0x17, 0x2B);
/// Window pane color (`#F4EFF8`) as straight RGB.
const PANE_RGB: (u8, u8, u8) = (0xF4, 0xEF, 0xF8);
/// Reference size of the SVG coordinate system (`viewBox="0 0 128 128"`).
const MARK_UNITS: f32 = 128.0;
/// Number of ring dashes around the full circle.
const RING_DASH_COUNT: usize = 8;
/// Ring centerline radius in mark units.
const RING_RADIUS: f32 = 42.0;
/// Ring stroke width in mark units.
const RING_STROKE: f32 = 9.0;
/// Ring dash length in mark units (dash 23, gap 10 around the circumference).
const RING_DASH_LENGTH: f32 = 23.0;

fn paint() -> Paint<'static> {
    Paint {
        anti_alias: true,
        ..Paint::default()
    }
}

fn fill_round_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    color: (u8, u8, u8, u8),
) {
    let Some(path) = rounded_rect_path(x, y, width, height, radius) else {
        return;
    };
    let mut paint = paint();
    paint.set_color_rgba8(color.0, color.1, color.2, color.3);
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

/// Open arc polyline from `start_deg` to `end_deg` around `center`.
fn arc_path(
    center: (f32, f32),
    radius: f32,
    start_deg: f32,
    end_deg: f32,
) -> Option<tiny_skia::Path> {
    let span = (end_deg - start_deg).abs();
    let steps = ((span / 2.0).ceil() as usize).max(2);
    let mut builder = PathBuilder::new();
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let angle = (start_deg + (end_deg - start_deg) * t).to_radians();
        let x = center.0 + radius * angle.cos();
        let y = center.1 + radius * angle.sin();
        if step == 0 {
            builder.move_to(x, y);
        } else {
            builder.line_to(x, y);
        }
    }
    builder.finish()
}

fn stroke_round_path(
    pixmap: &mut Pixmap,
    path: &tiny_skia::Path,
    color: (u8, u8, u8, u8),
    width: f32,
) {
    let mut paint = paint();
    paint.set_color_rgba8(color.0, color.1, color.2, color.3);
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

/// Converts premultiplied RGBA pixels (tiny-skia's pixmap layout) into straight
/// (non-premultiplied) RGBA bytes.
fn premultiplied_to_straight_rgba(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; data.len()];
    for (src, dst) in data.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let alpha = src[3];
        if alpha == 0 {
            continue;
        }
        if alpha == 255 {
            dst.copy_from_slice(src);
            continue;
        }
        let alpha16 = u16::from(alpha);
        for channel in 0..3 {
            let value = (u16::from(src[channel]) * 255 + alpha16 / 2) / alpha16;
            dst[channel] = value.min(255) as u8;
        }
        dst[3] = alpha;
    }
    out
}

/// Renders the Loop brand mark at `size x size` pixels with the given opaque
/// ARGB accent color, returning straight (non-premultiplied) RGBA bytes of
/// exactly `size * size * 4` bytes.
///
/// Returns an empty vector for `size == 0` (or if the pixmap cannot be
/// allocated).
pub fn loop_mark_rgba(size: u32, accent_argb: u32) -> Vec<u8> {
    if size == 0 {
        return Vec::new();
    }
    let Some(mut pixmap) = Pixmap::new(size, size) else {
        return Vec::new();
    };
    let scale = size as f32 / MARK_UNITS;
    let (r, g, b) = argb_components(accent_argb);
    let accent = (r, g, b, 255);
    let tile = (TILE_RGB.0, TILE_RGB.1, TILE_RGB.2, 255);
    let pane = (PANE_RGB.0, PANE_RGB.1, PANE_RGB.2, 255);

    // Rounded square tile: <rect x="5" y="5" width="118" height="118" rx="34"/>.
    fill_round_rect(
        &mut pixmap,
        5.0 * scale,
        5.0 * scale,
        118.0 * scale,
        118.0 * scale,
        34.0 * scale,
        tile,
    );

    // Ring: r=42, stroke 9, eight round-capped dashes of length 23 (gap 10
    // around the circumference), first dash starting at the top (-90°).
    let center = (64.0 * scale, 64.0 * scale);
    let ring_radius = RING_RADIUS * scale;
    let dash_degrees = (RING_DASH_LENGTH / RING_RADIUS).to_degrees();
    let period_degrees = (360.0 / RING_DASH_COUNT as f32).to_radians();
    for index in 0..RING_DASH_COUNT {
        let start_deg = -90.0 + index as f32 * period_degrees;
        let end_deg = start_deg + dash_degrees;
        if let Some(path) = arc_path(center, ring_radius, start_deg, end_deg) {
            stroke_round_path(&mut pixmap, &path, accent, RING_STROKE * scale);
        }
    }

    // Four window panes: 13x13 with rx 3 at (49,49), (66,49), (49,66), (66,66).
    for (x, y) in [
        (49.0_f32, 49.0_f32),
        (66.0, 49.0),
        (49.0, 66.0),
        (66.0, 66.0),
    ] {
        fill_round_rect(
            &mut pixmap,
            x * scale,
            y * scale,
            13.0 * scale,
            13.0 * scale,
            3.0 * scale,
            pane,
        );
    }

    premultiplied_to_straight_rgba(pixmap.data())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel_at(buffer: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let index = ((y * size + x) * 4) as usize;
        [
            buffer[index],
            buffer[index + 1],
            buffer[index + 2],
            buffer[index + 3],
        ]
    }

    #[test]
    fn zero_size_returns_an_empty_buffer() {
        assert!(loop_mark_rgba(0, BRAND_ACCENT_ARGB).is_empty());
    }

    #[test]
    fn buffer_has_exact_rgba_size_for_any_size() {
        for size in [1u32, 16, 20, 24, 32, 48, 64, 128, 256] {
            let buffer = loop_mark_rgba(size, BRAND_ACCENT_ARGB);
            assert_eq!(
                buffer.len(),
                (size as usize) * (size as usize) * 4,
                "size {size}"
            );
        }
    }

    #[test]
    fn center_is_opaque_tile_color_between_the_panes() {
        let size = 128;
        let buffer = loop_mark_rgba(size, BRAND_ACCENT_ARGB);
        // (64,64) lies in the 4-unit gap between the four panes: opaque tile.
        assert_eq!(pixel_at(&buffer, size, 64, 64), [0x21, 0x17, 0x2B, 255]);
    }

    #[test]
    fn panes_are_filled_with_the_light_pane_color() {
        let size = 128;
        let buffer = loop_mark_rgba(size, BRAND_ACCENT_ARGB);
        for (x, y) in [(55u32, 55u32), (72, 55), (55, 72), (72, 72)] {
            assert_eq!(
                pixel_at(&buffer, size, x, y),
                [0xF4, 0xEF, 0xF8, 255],
                "pane sample ({x}, {y})"
            );
        }
    }

    #[test]
    fn ring_dashes_use_the_accent_color_and_follow_its_changes() {
        let size = 128;
        let lilac = loop_mark_rgba(size, BRAND_ACCENT_ARGB);
        // Top dash midpoint (radius 42 at about -74°) is solid accent.
        assert_eq!(pixel_at(&lilac, size, 75, 23), [0xB6, 0x5C, 0xEB, 255]);
        let red = loop_mark_rgba(size, 0xFFE7_4833);
        assert_ne!(lilac, red);
        assert_eq!(pixel_at(&red, size, 75, 23), [0xE7, 0x48, 0x33, 255]);
    }

    #[test]
    fn tile_background_fills_near_the_corners_and_outside_stays_transparent() {
        let size = 128;
        let buffer = loop_mark_rgba(size, BRAND_ACCENT_ARGB);
        // Inside the rounded tile corner (away from the ring): opaque #21172B.
        for (x, y) in [(20u32, 20u32), (107, 20), (20, 107), (107, 107)] {
            assert_eq!(
                pixel_at(&buffer, size, x, y),
                [0x21, 0x17, 0x2B, 255],
                "tile corner sample ({x}, {y})"
            );
        }
        // The 5/128 SVG margin and the rounded corners stay transparent.
        for (x, y) in [(0u32, 0u32), (127, 0), (0, 127), (127, 127)] {
            assert_eq!(pixel_at(&buffer, size, x, y)[3], 0, "corner ({x}, {y})");
        }
    }

    #[test]
    fn smaller_sizes_stay_opaque_at_the_center() {
        for size in [16u32, 32, 64] {
            let buffer = loop_mark_rgba(size, BRAND_ACCENT_ARGB);
            let center = size / 2;
            assert!(
                pixel_at(&buffer, size, center, center)[3] > 200,
                "size {size} center is opaque"
            );
        }
    }
}
