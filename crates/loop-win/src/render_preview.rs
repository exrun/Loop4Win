//! Software renderer for the preview frame overlay (M2-12).
//!
//! Flat visual refresh: a rounded translucent panel with a solid accent border
//! rendered into a premultiplied BGRA buffer suitable for `UpdateLayeredWindow`
//! (`ULW_ALPHA` + `AC_SRC_ALPHA`). Appearance follows `docs/05-input-ui.md` §8,
//! `docs/09-windows-ux-adaptation.md` U-11 and the flat design system in
//! `design/loop-visual-refresh`: no outer shadow, no gloss, no inner shadow and
//! no border gradient. No blur on layered windows: `previewBackgroundEnableBlur`
//! is accepted but ignored and logged once.

use std::sync::atomic::{AtomicBool, Ordering};

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect as SkRect, Stroke, Transform};

use crate::overlay::StyleSnapshot;

/// RGBA color tuple `(r, g, b, a)` used by the software renderers.
pub(crate) type Rgba = (u8, u8, u8, u8);

/// `Color.black.opacity(0.15)` used by the `system` preview background.
pub const PREVIEW_SYSTEM_BACKGROUND_ALPHA: f64 = 0.15;

/// Fallback border thickness used when the style carries a non-finite value
/// (`previewBorderThickness` default, `05 §8.1`).
const PREVIEW_DEFAULT_BORDER_THICKNESS: f32 = 4.0;

/// `previewBackgroundEnableBlur` is unsupported on layered overlay windows (09 U-11).
static BLUR_WARNED: AtomicBool = AtomicBool::new(false);

fn warn_blur_ignored_once() {
    if !BLUR_WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            "previewBackgroundEnableBlur=true is ignored on Windows: layered overlay windows do not blur (09 U-11)"
        );
    }
}

/// Splits an ARGB `0xAARRGGBB` value into its RGB components.
pub(crate) fn argb_components(argb: u32) -> (u8, u8, u8) {
    (
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
    )
}

fn scale_alpha(alpha: f64) -> u8 {
    (alpha.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Appends a rounded-rectangle subpath with cubic corners to `builder`.
///
/// Returns `None` for degenerate rectangles.
fn push_rounded_rect(
    builder: &mut PathBuilder,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
) -> Option<()> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, w.min(h) / 2.0);
    if r < 0.01 {
        builder.push_rect(SkRect::from_xywh(x, y, w, h)?);
        return Some(());
    }
    // Cubic approximation of a quarter circle (kappa).
    let k = r * 0.552_284_8;
    builder.move_to(x + r, y);
    builder.line_to(x + w - r, y);
    builder.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    builder.line_to(x + w, y + h - r);
    builder.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    builder.line_to(x + r, y + h);
    builder.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    builder.line_to(x, y + r);
    builder.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    builder.close();
    Some(())
}

/// Builds a rounded-rectangle path with cubic corners.
pub(crate) fn rounded_rect_path(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();
    push_rounded_rect(&mut builder, x, y, w, h, radius)?;
    builder.finish()
}

/// Converts a premultiplied RGBA pixmap into premultiplied BGRA bytes.
pub(crate) fn pixmap_to_bgra(pixmap: &Pixmap) -> Vec<u8> {
    let source = pixmap.data();
    let mut out = vec![0u8; source.len()];
    for (src, dst) in source.chunks(4).zip(out.chunks_mut(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
    out
}

fn fill_path(
    pixmap: &mut Pixmap,
    path: &tiny_skia::Path,
    color: (u8, u8, u8, u8),
    fill_rule: FillRule,
) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(color.0, color.1, color.2, color.3);
    pixmap.fill_path(path, &paint, fill_rule, Transform::identity(), None);
}

fn stroke_path(pixmap: &mut Pixmap, path: &tiny_skia::Path, color: (u8, u8, u8, u8), width: f32) {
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

/// Preview background / border colors for the given style.
///
/// `system` = translucent black `rgba(0,0,0,0.15)`; `custom` = accent color at
/// `previewBackgroundAccentOpacity`; high contrast = opaque black + white border.
fn preview_colors(style: &StyleSnapshot) -> (Rgba, Rgba) {
    let (r, g, b) = argb_components(style.accent);
    if style.high_contrast {
        return ((0, 0, 0, 235), (255, 255, 255, 255));
    }
    let border = (r, g, b, 255);
    if style.preview_custom_background {
        let alpha = scale_alpha(style.preview_accent_opacity);
        ((r, g, b, alpha), border)
    } else {
        let alpha = scale_alpha(PREVIEW_SYSTEM_BACKGROUND_ALPHA);
        ((0, 0, 0, alpha), border)
    }
}

/// Renders the preview frame into a premultiplied BGRA buffer of exactly
/// `size.0 * size.1 * 4` bytes.
///
/// Flat design: the panel fills the whole buffer with the background rounded
/// rect inset by the border thickness and a solid accent border stroke
/// (`previewBorderThickness`, default 4 px, clamped so the panel stays visible)
/// whose corners follow `corner_radius`. Everything outside the rounded
/// silhouette stays transparent (alpha 0); there is no shadow, gloss, inner
/// shadow or gradient.
pub fn render_preview(size: (u32, u32), corner_radius: f64, style: &StyleSnapshot) -> Vec<u8> {
    let (width, height) = size;
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let expected = (width as usize) * (height as usize) * 4;
    if style.preview_enable_blur {
        warn_blur_ignored_once();
    }
    let Some(mut pixmap) = Pixmap::new(width, height) else {
        return vec![0u8; expected];
    };

    let w = width as f32;
    let h = height as f32;
    let min_side = w.min(h);
    let radius = if corner_radius.is_finite() {
        (corner_radius.max(0.0) as f32).min(min_side / 2.0)
    } else {
        0.0
    };
    let requested_thickness = if style.preview_border_thickness.is_finite() {
        style.preview_border_thickness.max(0.0) as f32
    } else {
        PREVIEW_DEFAULT_BORDER_THICKNESS
    };
    let thickness = if style.high_contrast {
        requested_thickness.max(6.0)
    } else {
        requested_thickness
    };
    // Keep at least a 1 px tall/wide interior so the panel never degenerates.
    let max_thickness = (min_side / 2.0 - 1.0).max(0.0);
    let thickness = thickness.min(max_thickness);

    let (background, border) = preview_colors(style);

    // Flat background fill inside the border.
    let inner_inset = thickness.max(1.0);
    let inner_radius = (radius - inner_inset).max(0.0);
    if let Some(path) = rounded_rect_path(
        inner_inset,
        inner_inset,
        (w - inner_inset * 2.0).max(0.0),
        (h - inner_inset * 2.0).max(0.0),
        inner_radius,
    ) {
        fill_path(&mut pixmap, &path, background, FillRule::Winding);
    }

    // Solid flat accent border stroke, centered on its midline so the stroke
    // stays inside the buffer and the border midpoint keeps the exact accent.
    if thickness > 0.0 {
        let inset = thickness / 2.0;
        if let Some(path) = rounded_rect_path(
            inset,
            inset,
            (w - thickness).max(0.0),
            (h - thickness).max(0.0),
            (radius - inset).max(0.0),
        ) {
            stroke_path(&mut pixmap, &path, border, thickness);
        }
    }

    pixmap_to_bgra(&pixmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> StyleSnapshot {
        StyleSnapshot::default()
    }

    fn alpha_at(buffer: &[u8], size: (u32, u32), x: u32, y: u32) -> u8 {
        let index = ((y * size.0 + x) * 4 + 3) as usize;
        buffer[index]
    }

    fn pixel_at(buffer: &[u8], size: (u32, u32), x: u32, y: u32) -> [u8; 4] {
        let index = ((y * size.0 + x) * 4) as usize;
        [
            buffer[index],
            buffer[index + 1],
            buffer[index + 2],
            buffer[index + 3],
        ]
    }

    #[test]
    fn buffer_has_exact_size_and_visible_pixels() {
        let size = (320, 200);
        let buffer = render_preview(size, 10.0, &style());
        assert_eq!(buffer.len(), 320 * 200 * 4);
        // Border region is opaque.
        assert!(alpha_at(&buffer, size, 160, 1) > 0);
        // Rounded corners stay transparent.
        assert_eq!(alpha_at(&buffer, size, 0, 0), 0);
        // Center is translucent (system background alpha 0.15 => ~38).
        let center = alpha_at(&buffer, size, 160, 100);
        assert_eq!(center, scale_alpha(PREVIEW_SYSTEM_BACKGROUND_ALPHA));
    }

    #[test]
    fn zero_size_returns_empty_buffer() {
        assert!(render_preview((0, 100), 10.0, &style()).is_empty());
        assert!(render_preview((100, 0), 10.0, &style()).is_empty());
    }

    #[test]
    fn accent_change_changes_border_pixels() {
        let mut blue = style();
        blue.accent = 0xFF00_78D7;
        let mut red = style();
        red.accent = 0xFFE7_4833;
        let a = render_preview((160, 120), 10.0, &blue);
        let b = render_preview((160, 120), 10.0, &red);
        assert_ne!(a, b);
        // Top border midpoint should be the accent color (BGR order).
        let idx = ((240) * 4) as usize;
        assert_eq!(&a[idx..idx + 3], &[0xD7, 0x78, 0x00]);
        assert_eq!(&b[idx..idx + 3], &[0x33, 0x48, 0xE7]);
    }

    #[test]
    fn flat_border_is_one_solid_accent_all_around() {
        let size = (160, 120);
        let buffer = render_preview(size, 10.0, &style());
        // No sheen/gradient: every sampled border pixel is the exact accent.
        let accent = [0xD7, 0x78, 0x00, 0xFF];
        for x in [20u32, 80, 140] {
            assert_eq!(pixel_at(&buffer, size, x, 1), accent, "top x = {x}");
            assert_eq!(pixel_at(&buffer, size, x, 118), accent, "bottom x = {x}");
        }
        for y in [20u32, 60, 100] {
            assert_eq!(pixel_at(&buffer, size, 1, y), accent, "left y = {y}");
            assert_eq!(pixel_at(&buffer, size, 158, y), accent, "right y = {y}");
        }
    }

    #[test]
    fn flat_panel_has_no_gloss_or_shadow() {
        let size = (160, 120);
        let buffer = render_preview(size, 10.0, &style());
        // Interior top and bottom are identical: no vertical gloss or inner shadow.
        let top = pixel_at(&buffer, size, 80, 8);
        let bottom = pixel_at(&buffer, size, 80, 111);
        let center = pixel_at(&buffer, size, 80, 60);
        assert_eq!(top, bottom);
        assert_eq!(top, center);
        assert_eq!(top, [0, 0, 0, scale_alpha(PREVIEW_SYSTEM_BACKGROUND_ALPHA)]);
        // No drop shadow in the transparent corner cut-outs.
        for (x, y) in [(0u32, 0u32), (2, 2), (159, 0), (0, 119), (159, 119)] {
            assert_eq!(alpha_at(&buffer, size, x, y), 0, "corner ({x}, {y})");
        }
    }

    #[test]
    fn custom_background_uses_flat_accent_tint() {
        let mut custom = style();
        custom.preview_custom_background = true;
        custom.preview_accent_opacity = 0.5;
        custom.accent = 0xFF33_6699;
        let size = (120, 80);
        let buffer = render_preview(size, 6.0, &custom);
        // Interior top, center and bottom carry the same flat accent tint.
        let top = pixel_at(&buffer, size, 60, 8);
        let center = pixel_at(&buffer, size, 60, 40);
        let bottom = pixel_at(&buffer, size, 60, 72);
        assert_eq!(top, center);
        assert_eq!(top, bottom);
        assert_eq!(center[3], scale_alpha(0.5));
        // Premultiplied accent hue: blue > green > red in BGRA order.
        assert!(
            center[0] > center[1] && center[1] > center[2],
            "center = {center:?}"
        );
        assert_ne!(&center[..4], &[0, 0, 0, center[3]]);
        // The border stays the exact opaque accent.
        assert_eq!(pixel_at(&buffer, size, 60, 1), [0x99, 0x66, 0x33, 0xFF]);
    }

    #[test]
    fn high_contrast_differs_from_normal() {
        let mut hc = style();
        hc.high_contrast = true;
        let normal = render_preview((160, 120), 10.0, &style());
        let contrast = render_preview((160, 120), 10.0, &hc);
        assert_ne!(normal, contrast);
        // High contrast border is white.
        let idx = ((240) * 4) as usize;
        assert_eq!(&contrast[idx..idx + 3], &[0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn blur_flag_is_ignored_and_logged_once() {
        let mut blurred = style();
        blurred.preview_enable_blur = true;
        let plain = style();
        let a = render_preview((80, 60), 8.0, &blurred);
        let b = render_preview((80, 60), 8.0, &blurred);
        let c = render_preview((80, 60), 8.0, &plain);
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(a.len(), 80 * 60 * 4);
    }

    #[test]
    fn high_contrast_stays_pure_black_and_white() {
        let mut hc = style();
        hc.high_contrast = true;
        let size = (160, 120);
        let buffer = render_preview(size, 10.0, &hc);
        for x in [20u32, 80, 140] {
            assert_eq!(
                pixel_at(&buffer, size, x, 1),
                [255, 255, 255, 255],
                "border sample x = {x}"
            );
        }
        // Flat interior is pure black at the documented high-contrast alpha.
        for (x, y) in [(80u32, 10u32), (80, 60), (80, 100)] {
            let center = pixel_at(&buffer, size, x, y);
            assert_eq!(&center[..3], &[0, 0, 0], "interior ({x}, {y})");
            assert_eq!(center[3], 235, "interior ({x}, {y})");
        }
        assert_eq!(alpha_at(&buffer, size, 0, 0), 0);
    }

    #[test]
    fn border_thickness_and_corner_radius_change_the_render() {
        let size = (160, 120);
        let mut thick = style();
        thick.preview_border_thickness = 8.0;
        let thin = render_preview(size, 10.0, &style());
        let thick = render_preview(size, 10.0, &thick);
        assert_ne!(thin, thick);
        // Row 6 is still background for the 4 px border, but border for 8 px.
        assert_eq!(alpha_at(&thin, size, 80, 6), 38);
        assert_eq!(pixel_at(&thick, size, 80, 6), [0xD7, 0x78, 0x00, 0xFF]);
        // Center stays the documented background alpha.
        assert_eq!(alpha_at(&thick, size, 80, 60), 38);

        // Corner radius 0 squares off the silhouette (top-left pixel opaque).
        let square = render_preview(size, 0.0, &style());
        let rounded = render_preview(size, 10.0, &style());
        assert_ne!(square, rounded);
        assert_eq!(alpha_at(&square, size, 0, 0), 255);
        assert_eq!(alpha_at(&rounded, size, 0, 0), 0);
    }

    #[test]
    fn absurd_thickness_clamps_and_keeps_the_center_visible() {
        let size = (160, 120);
        let mut huge = style();
        huge.preview_border_thickness = 10_000.0;
        let buffer = render_preview(size, 10.0, &huge);
        assert_eq!(buffer.len(), 160 * 120 * 4);
        assert_eq!(alpha_at(&buffer, size, 80, 60), 38);
        assert_eq!(alpha_at(&buffer, size, 80, 1), 255);
        let mut zero = style();
        zero.preview_border_thickness = 0.0;
        let buffer = render_preview(size, 10.0, &zero);
        assert_eq!(buffer.len(), 160 * 120 * 4);
        // No border stroke at thickness 0.
        assert!(alpha_at(&buffer, size, 80, 2) < 60);
    }
}
