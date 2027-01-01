//! Live software-rendered previews for the Radial Menu and Preview tabs.
//!
//! The images come from the same renderers the overlay uses
//! (`loop_win::render_radial::render_radial` and
//! `loop_win::render_preview::render_preview`), so the settings window shows
//! what Loop will actually draw. A rendered buffer is uploaded as an egui
//! texture and only re-rendered when one of the settings it depends on
//! changes; every step degrades silently, so a renderer that cannot produce an
//! image simply leaves the card without a preview.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions, Ui};
use loop_core::action::WindowAction;
use loop_core::config::{PreviewBackgroundStyle, Settings};
use loop_core::geom::Point;

use crate::settings::actions::action_label;
use crate::settings::theme;
use crate::settings::widgets;

/// Size of the rendered radial-menu preview in pixels: the overlay panel size.
pub const RADIAL_PREVIEW_SIZE: u32 = loop_win::overlay::RADIAL_WINDOW_SIZE as u32;
/// Size of the rendered window-preview sample.
pub const WINDOW_PREVIEW_SIZE: (u32, u32) = (320, 180);
/// The slot the radial-menu preview highlights (the first one, so the accent
/// sector is visible).
const PREVIEW_SELECTED_SLOT: usize = 0;

/// Converts a premultiplied BGRA buffer into an egui [`ColorImage`].
///
/// Returns `None` when `bgra` is not `width * height * 4` bytes long, so a
/// renderer that returned an unexpected buffer draws nothing.
pub fn bgra_to_color_image(bgra: &[u8], width: u32, height: u32) -> Option<ColorImage> {
    let width = width as usize;
    let height = height as usize;
    let expected = width.checked_mul(height)?.checked_mul(4)?;
    if width == 0 || height == 0 || bgra.len() != expected {
        return None;
    }
    let mut rgba = Vec::with_capacity(expected);
    for pixel in bgra.chunks_exact(4) {
        rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    Some(ColorImage::from_rgba_premultiplied([width, height], &rgba))
}

/// The texture of `name`, rendered by `render` whenever `key` differs from
/// the one the cached texture was rendered for.
fn cached_texture(
    ui: &Ui,
    name: &str,
    key: u64,
    render: impl FnOnce() -> Option<ColorImage>,
) -> Option<TextureHandle> {
    let ctx = ui.ctx().clone();
    let key_id = egui::Id::new((name, "key"));
    let texture_id = egui::Id::new((name, "texture"));
    let cached_key = ctx.data(|data| data.get_temp::<u64>(key_id));
    if cached_key == Some(key)
        && let Some(texture) = ctx.data(|data| data.get_temp::<TextureHandle>(texture_id))
    {
        return Some(texture);
    }
    let image = render()?;
    let texture = ctx.load_texture(name.to_owned(), image, TextureOptions::LINEAR);
    ctx.data_mut(|data| {
        data.insert_temp(key_id, key);
        data.insert_temp(texture_id, texture.clone());
    });
    Some(texture)
}

/// The actions the radial menu shows for `settings` (the default nine until the
/// user customizes them).
fn shown_actions(settings: &Settings) -> Vec<WindowAction> {
    settings
        .radial_menu_actions_display()
        .iter()
        .filter_map(|slot| slot.target.direct_action().cloned())
        .collect()
}

/// The settings and system colours the radial-menu preview depends on.
pub fn radial_preview_key(settings: &Settings) -> u64 {
    let mut hasher = DefaultHasher::new();
    "radial".hash(&mut hasher);
    settings.enable_radial_menu_customization.hash(&mut hasher);
    settings.radial_menu_visibility.hash(&mut hasher);
    settings.radial_menu_thickness.to_bits().hash(&mut hasher);
    settings
        .radial_menu_corner_radius
        .to_bits()
        .hash(&mut hasher);
    settings.lock_radial_menu_to_center.hash(&mut hasher);
    accent_settings_key(settings, &mut hasher);
    for action in shown_actions(settings) {
        action_label(&action).hash(&mut hasher);
    }
    system_style_key(&mut hasher);
    hasher.finish()
}

/// The settings and system colours the window preview depends on.
pub fn window_preview_key(settings: &Settings) -> u64 {
    let mut hasher = DefaultHasher::new();
    "window".hash(&mut hasher);
    settings.preview_visibility.hash(&mut hasher);
    settings.preview_corner_radius.to_bits().hash(&mut hasher);
    settings
        .preview_border_thickness
        .to_bits()
        .hash(&mut hasher);
    settings.preview_padding.to_bits().hash(&mut hasher);
    (settings.preview_background_style == PreviewBackgroundStyle::Custom).hash(&mut hasher);
    settings
        .preview_background_accent_opacity
        .to_bits()
        .hash(&mut hasher);
    settings.preview_background_enable_blur.hash(&mut hasher);
    accent_settings_key(settings, &mut hasher);
    system_style_key(&mut hasher);
    hasher.finish()
}

/// Hashes the accent settings, so switching the accent mode or the custom
/// colour re-renders the previews.
fn accent_settings_key(settings: &Settings, hasher: &mut DefaultHasher) {
    settings.accent_color_mode.hash(hasher);
    settings.custom_accent_color.hash(hasher);
}

/// Hashes the system accent colour and light/dark flag, so a Windows theme or
/// accent change re-renders the previews.
fn system_style_key(hasher: &mut DefaultHasher) {
    theme::system_accent().hash(hasher);
    theme::system_is_light().hash(hasher);
}

/// Renders the radial menu as the overlay draws it.
fn render_radial_image(settings: &Settings) -> Option<ColorImage> {
    let actions = shown_actions(settings);
    if actions.is_empty() {
        return None;
    }
    let center = Point::new(
        f64::from(RADIAL_PREVIEW_SIZE) / 2.0,
        f64::from(RADIAL_PREVIEW_SIZE) / 2.0,
    );
    let selected = (actions.len() > PREVIEW_SELECTED_SLOT).then_some(PREVIEW_SELECTED_SLOT);
    let state = crate::daemon::overlay_bridge::radial_state(center, &actions, selected);
    let style = crate::daemon::overlay_bridge::style_snapshot(settings);
    let buffer = loop_win::render_radial::render_radial(&state, &style);
    bgra_to_color_image(&buffer, RADIAL_PREVIEW_SIZE, RADIAL_PREVIEW_SIZE)
}

/// Renders the window preview as the overlay draws it.
fn render_window_image(settings: &Settings) -> Option<ColorImage> {
    let style = crate::daemon::overlay_bridge::style_snapshot(settings);
    let buffer = loop_win::render_preview::render_preview(
        WINDOW_PREVIEW_SIZE,
        settings.preview_corner_radius,
        &style,
    );
    bgra_to_color_image(&buffer, WINDOW_PREVIEW_SIZE.0, WINDOW_PREVIEW_SIZE.1)
}

/// Draws `texture` centred in `ui`, scaled down when the card is narrower than
/// the preview.
fn show_texture(ui: &mut Ui, texture: &TextureHandle, size: egui::Vec2) {
    let available = ui.available_width().max(0.0);
    let scale = if available > 0.0 {
        (available / size.x).min(1.0)
    } else {
        1.0
    };
    let drawn = egui::vec2((size.x * scale).max(1.0), (size.y * scale).max(1.0));
    ui.vertical_centered(|ui| {
        ui.add(egui::Image::new((texture.id(), drawn)));
    });
}

/// The live radial-menu preview card, drawn at the top of the Radial Menu tab.
pub fn radial_preview(ui: &mut Ui, settings: &Settings) {
    let key = radial_preview_key(settings);
    let texture = cached_texture(ui, "loop-radial-preview", key, || {
        render_radial_image(settings)
    });
    let Some(texture) = texture else {
        return;
    };
    widgets::section_card(ui, |ui| {
        show_texture(
            ui,
            &texture,
            egui::vec2(RADIAL_PREVIEW_SIZE as f32, RADIAL_PREVIEW_SIZE as f32),
        );
    });
}

/// The live window preview card, drawn at the top of the Preview tab.
pub fn window_preview(ui: &mut Ui, settings: &Settings) {
    let key = window_preview_key(settings);
    let texture = cached_texture(ui, "loop-window-preview", key, || {
        render_window_image(settings)
    });
    let Some(texture) = texture else {
        return;
    };
    widgets::section_card(ui, |ui| {
        show_texture(
            ui,
            &texture,
            egui::vec2(WINDOW_PREVIEW_SIZE.0 as f32, WINDOW_PREVIEW_SIZE.1 as f32),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_buffers_are_swapped_to_rgba() {
        // Two premultiplied BGRA pixels: opaque red-ish and half-transparent.
        let bgra = [0x00, 0x00, 0xFF, 0xFF, 0x20, 0x10, 0x00, 0x80];
        let image = bgra_to_color_image(&bgra, 2, 1).expect("two pixels");
        assert_eq!(image.size, [2, 1]);
        assert_eq!(image.pixels[0].to_srgba_unmultiplied(), [255, 0, 0, 255]);
        let second = image.pixels[1].to_srgba_unmultiplied();
        assert_eq!(second[3], 128);
        // BGRA blue 0x20 > green 0x10 > red 0x00 becomes R < G < B.
        assert!(second[0] < second[1] && second[1] < second[2], "{second:?}");
    }

    #[test]
    fn wrong_buffer_sizes_are_refused() {
        assert!(bgra_to_color_image(&[], 0, 0).is_none());
        assert!(bgra_to_color_image(&[0; 4], 2, 1).is_none());
        assert!(bgra_to_color_image(&[0; 7], 1, 1).is_none());
        assert!(bgra_to_color_image(&[0; 8], 1, 2).is_some());
    }

    #[test]
    fn preview_keys_change_with_the_settings_they_show() {
        let base = Settings::default();
        let radial = radial_preview_key(&base);
        let window = window_preview_key(&base);
        assert_ne!(radial, window);

        let mut thicker = base.clone();
        thicker.radial_menu_thickness += 5.0;
        assert_ne!(radial_preview_key(&thicker), radial);
        // The radial key ignores settings that do not change the drawing.
        let mut unrelated = base.clone();
        unrelated.window_snapping = !base.window_snapping;
        assert_eq!(radial_preview_key(&unrelated), radial);

        let mut radius = base.clone();
        radius.preview_corner_radius += 4.0;
        assert_ne!(window_preview_key(&radius), window);
        assert_eq!(radial_preview_key(&radius), radial);

        let mut custom = base.clone();
        custom.preview_background_style = PreviewBackgroundStyle::Custom;
        assert_ne!(window_preview_key(&custom), window);

        // Changing the accent mode or the custom colour re-renders both.
        let mut custom_mode = base.clone();
        custom_mode.accent_color_mode = "custom".to_string();
        assert_ne!(radial_preview_key(&custom_mode), radial);
        assert_ne!(window_preview_key(&custom_mode), window);

        let mut recoloured = custom_mode.clone();
        recoloured.custom_accent_color = "red".to_string();
        assert_ne!(
            radial_preview_key(&recoloured),
            radial_preview_key(&custom_mode)
        );
        assert_ne!(
            window_preview_key(&recoloured),
            window_preview_key(&custom_mode)
        );
    }

    #[test]
    fn the_default_settings_draw_a_radial_menu_and_a_window() {
        let settings = Settings::default();
        let radial = render_radial_image(&settings).expect("radial preview");
        assert_eq!(
            radial.size,
            [RADIAL_PREVIEW_SIZE as usize, RADIAL_PREVIEW_SIZE as usize]
        );
        // The ring is drawn: something is opaque.
        assert!(radial.pixels.iter().any(|pixel| pixel.a() > 0));
        assert_eq!(shown_actions(&settings).len(), 9);

        let window = render_window_image(&settings).expect("window preview");
        assert_eq!(
            window.size,
            [
                WINDOW_PREVIEW_SIZE.0 as usize,
                WINDOW_PREVIEW_SIZE.1 as usize
            ]
        );
        assert!(window.pixels.iter().any(|pixel| pixel.a() > 0));
    }
}
