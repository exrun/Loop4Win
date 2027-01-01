//! Settings-window theme: follows the Windows light/dark setting and the
//! system accent colour (docs/09 U-12, U-17).
//!
//! The look follows the flat Loop visual refresh (design/loop-visual-refresh):
//! quiet surfaces with a 1px border, no shadows or gradients, one accent
//! colour for selected and active states, rebuilt with native egui widgets.
//! [`visuals`] keeps the original contract (light/dark plus the system
//! accent); [`style`] adds the typography, spacing and widget states on top,
//! and [`apply_style`] installs both for the light and the dark theme so the
//! window follows Windows at any time.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Visuals,
    style::HandleShape, style::ScrollStyle,
};
use loop_core::config::{Settings, custom_accent_argb};

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

/// The page background behind the settings cards.
pub fn panel_bg(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xF3, 0xF4, 0xF7)
    } else {
        Color32::from_rgb(0x17, 0x19, 0x1D)
    }
}

/// The sidebar background (a little darker than the page in light mode and
/// deeper than the page in dark mode, like Loop's translucent sidebar).
pub fn sidebar_bg(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xEA, 0xEC, 0xF1)
    } else {
        Color32::from_rgb(0x11, 0x13, 0x16)
    }
}

/// The fill of a settings card.
pub fn card_bg(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xFF, 0xFF, 0xFF)
    } else {
        Color32::from_rgb(0x20, 0x22, 0x28)
    }
}

/// The 1px outline of a settings card or an input box.
pub fn card_stroke(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xE2, 0xE5, 0xEB)
    } else {
        Color32::from_rgb(0x2E, 0x32, 0x3A)
    }
}

/// The fill of a row nested inside a card (keybind rows, gesture rows).
pub fn elevated_bg(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xF7, 0xF8, 0xFA)
    } else {
        Color32::from_rgb(0x27, 0x2A, 0x31)
    }
}

/// The neutral fill of an inactive control: slider rail, switch track,
/// unchecked box.
pub fn control_bg(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xE4, 0xE7, 0xED)
    } else {
        Color32::from_rgb(0x33, 0x37, 0x40)
    }
}

/// A barely visible fill (`faint_bg_color`).
pub fn faint_bg(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xF1, 0xF2, 0xF5)
    } else {
        Color32::from_rgb(0x25, 0x28, 0x2E)
    }
}

/// The background of text fields and diagrams (`extreme_bg_color`).
pub fn extreme_bg(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xF7, 0xF8, 0xFA)
    } else {
        Color32::from_rgb(0x14, 0x16, 0x1A)
    }
}

/// Primary text.
pub fn strong_text(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0x1C, 0x1E, 0x23)
    } else {
        Color32::from_rgb(0xF0, 0xF2, 0xF6)
    }
}

/// Secondary text: notes, descriptions, the version line.
pub fn muted_text(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0x6B, 0x72, 0x80)
    } else {
        Color32::from_rgb(0x9A, 0xA3, 0xB2)
    }
}

/// 1px dividers: the sidebar edge, the status bar top border, separators.
pub fn divider(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xD8, 0xDC, 0xE3)
    } else {
        Color32::from_rgb(0x2A, 0x2E, 0x35)
    }
}

/// The subtle hover fill of a sidebar row or list row.
pub fn hover_bg(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xEE, 0xF0, 0xF4)
    } else {
        Color32::from_rgb(0x2A, 0x2D, 0x35)
    }
}

/// Errors, conflicts and destructive buttons.
pub fn danger(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xC0, 0x39, 0x2B)
    } else {
        Color32::from_rgb(0xF0, 0x6B, 0x5E)
    }
}

/// A saved / healthy state dot.
pub fn success(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0x1E, 0x8E, 0x3E)
    } else {
        Color32::from_rgb(0x4A, 0xD0, 0x7B)
    }
}

/// Non-fatal problems (layout hints, disabled features).
pub fn warning_color(light: bool) -> Color32 {
    if light {
        Color32::from_rgb(0xB4, 0x5F, 0x06)
    } else {
        Color32::from_rgb(0xE8, 0xA0, 0x4D)
    }
}

/// The lilac brand accent of the Loop mark, fixed in both themes so the
/// brand stays recognisable when the Windows accent colour changes.
pub const BRAND_ACCENT: Color32 = Color32::from_rgb(0xB6, 0x5C, 0xEB);

/// The default fill of the rounded tile behind the Loop mark.
pub fn brand_tile_bg() -> Color32 {
    Color32::from_rgb(0x21, 0x17, 0x2B)
}

/// The fill of the four window panes inside the Loop mark.
pub fn brand_pane() -> Color32 {
    Color32::from_rgb(0xF4, 0xEF, 0xF8)
}

/// The flat fill of the selected sidebar row: a deep accent pill over the
/// dark sidebar and a lighter accent tint over the light one.
pub fn sidebar_selected_bg(accent: Color32, light: bool) -> Color32 {
    accent_tint(accent, if light { 0.14 } else { 0.34 })
}

/// `accent` at `alpha` opacity (0.0–1.0), for tinted fills such as the
/// selected sidebar row or a hovered button.
pub fn accent_tint(accent: Color32, alpha: f32) -> Color32 {
    let alpha = alpha.clamp(0.0, 1.0);
    let byte = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), byte)
}

/// `accent` mixed with white by `amount` (0.0–1.0).
pub fn accent_lighten(accent: Color32, amount: f32) -> Color32 {
    let amount = amount.clamp(0.0, 1.0);
    let mix = |channel: u8| -> u8 {
        let value = f32::from(channel);
        (value + (255.0 - value) * amount).round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(mix(accent.r()), mix(accent.g()), mix(accent.b()))
}

/// `accent` mixed with black by `amount` (0.0–1.0).
pub fn accent_darken(accent: Color32, amount: f32) -> Color32 {
    let amount = amount.clamp(0.0, 1.0);
    let mix = |channel: u8| -> u8 {
        (f32::from(channel) * (1.0 - amount))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(mix(accent.r()), mix(accent.g()), mix(accent.b()))
}

// ---------------------------------------------------------------------------
// System theme
// ---------------------------------------------------------------------------

/// Whether Windows is in light mode (`AppsUseLightTheme`).
pub fn system_is_light() -> bool {
    loop_win::apps_use_light_theme()
}

/// The system accent colour (`DwmGetColorizationColor`-style ARGB).
pub fn system_accent() -> Color32 {
    accent_from_argb(loop_win::registry::accent_color_argb())
}

/// Converts a `0xAARRGGBB` accent value into an opaque [`Color32`].
pub fn accent_from_argb(argb: u32) -> Color32 {
    Color32::from_rgb(
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
    )
}
/// The custom accent palette colour for `color_id` in light or dark mode
/// ([`custom_accent_argb`] converted to an egui [`Color32`]).
pub fn custom_accent(color_id: &str, light: bool) -> Color32 {
    accent_from_argb(custom_accent_argb(color_id, !light))
}

/// The accent colour `settings` selects for a light or dark window: the
/// custom palette in `"custom"` mode, the Windows accent in `"system"` mode.
pub fn accent_for_settings(settings: &Settings, light: bool) -> Color32 {
    if settings
        .accent_color_mode
        .trim()
        .eq_ignore_ascii_case("custom")
    {
        custom_accent(&settings.custom_accent_color, light)
    } else {
        system_accent()
    }
}

/// The opaque `0xAARRGGBB` accent `settings` selects in a dark or light
/// overlay, for [`loop_win::overlay::StyleSnapshot`].
pub fn accent_argb_for_settings(settings: &Settings, dark: bool) -> u32 {
    if settings
        .accent_color_mode
        .trim()
        .eq_ignore_ascii_case("custom")
    {
        custom_accent_argb(&settings.custom_accent_color, dark)
    } else {
        loop_win::registry::accent_color_argb()
    }
}

/// The visuals for a light or dark window tinted with `accent`.
pub fn visuals(light: bool, accent: Color32) -> Visuals {
    let mut visuals = if light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    visuals.selection.bg_fill = accent.linear_multiply(0.45);
    visuals.selection.stroke.color = Color32::WHITE;
    visuals.hyperlink_color = accent;

    let card = card_bg(light);
    let border = card_stroke(light);
    let strong = strong_text(light);

    visuals.panel_fill = panel_bg(light);
    visuals.window_fill = card;
    visuals.window_stroke = Stroke::new(1.0_f32, border);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(8);
    // Flat surfaces: no window or popup shadows (the native title bar stays).
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.extreme_bg_color = extreme_bg(light);
    visuals.faint_bg_color = faint_bg(light);
    visuals.code_bg_color = faint_bg(light);
    visuals.warn_fg_color = warning_color(light);
    visuals.error_fg_color = danger(light);
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = HandleShape::Circle;

    let radius = CornerRadius::same(8);
    visuals.widgets.noninteractive = egui::style::WidgetVisuals {
        bg_fill: card,
        weak_bg_fill: card,
        bg_stroke: Stroke::new(1.0_f32, divider(light)),
        fg_stroke: Stroke::new(1.0_f32, strong),
        corner_radius: radius,
        expansion: 0.0,
    };
    // Quiet flat controls: an elevated fill with a 1px border for buttons and
    // value pills, and a neutral track for slider rails and unchecked boxes.
    visuals.widgets.inactive = egui::style::WidgetVisuals {
        bg_fill: control_bg(light),
        weak_bg_fill: elevated_bg(light),
        bg_stroke: Stroke::new(1.0_f32, border),
        fg_stroke: Stroke::new(1.0_f32, strong),
        corner_radius: radius,
        expansion: 0.0,
    };
    visuals.widgets.hovered = egui::style::WidgetVisuals {
        bg_fill: accent_tint(accent, if light { 0.20 } else { 0.30 }),
        weak_bg_fill: accent_tint(accent, if light { 0.10 } else { 0.16 }),
        bg_stroke: Stroke::new(1.0_f32, accent_tint(accent, 0.55)),
        fg_stroke: Stroke::new(1.0_f32, strong),
        corner_radius: radius,
        expansion: 0.0,
    };
    visuals.widgets.active = egui::style::WidgetVisuals {
        bg_fill: accent_tint(accent, if light { 0.28 } else { 0.40 }),
        weak_bg_fill: accent_tint(accent, if light { 0.18 } else { 0.26 }),
        bg_stroke: Stroke::new(1.0_f32, accent_tint(accent, 0.80)),
        fg_stroke: Stroke::new(1.0_f32, strong),
        corner_radius: radius,
        expansion: 0.0,
    };
    visuals.widgets.open = egui::style::WidgetVisuals {
        bg_fill: accent_tint(accent, if light { 0.14 } else { 0.22 }),
        weak_bg_fill: accent_tint(accent, if light { 0.10 } else { 0.16 }),
        bg_stroke: Stroke::new(1.0_f32, accent_tint(accent, 0.50)),
        fg_stroke: Stroke::new(1.0_f32, strong),
        corner_radius: radius,
        expansion: 0.0,
    };
    visuals
}

/// The full style (visuals, typography, spacing, scroll bars) for a light or
/// dark window tinted with `accent`.
pub fn style(light: bool, accent: Color32) -> egui::Style {
    let mut style = egui::Style {
        visuals: visuals(light, accent),
        ..egui::Style::default()
    };

    // Type scale: a clear heading, comfortable body text and a small muted size.
    style.text_styles = [
        (
            TextStyle::Heading,
            FontId::new(19.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(13.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(12.5, FontFamily::Monospace),
        ),
    ]
    .into_iter()
    .collect();

    style.spacing.item_spacing = egui::vec2(10.0, 9.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.window_margin = Margin::same(14);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.menu_spacing = 4.0;
    style.spacing.interact_size = egui::vec2(40.0, 24.0);
    style.spacing.slider_width = 180.0;
    style.spacing.slider_rail_height = 6.0;
    style.spacing.combo_width = 180.0;
    style.spacing.indent = 20.0;
    style.spacing.icon_width = 16.0;
    style.spacing.icon_width_inner = 9.0;
    style.spacing.icon_spacing = 6.0;

    // Thin, rounded scroll bars that take their own space, so a card never
    // ends up underneath the handle.
    style.spacing.scroll = ScrollStyle {
        bar_width: 8.0,
        handle_min_length: 32.0,
        bar_inner_margin: 4.0,
        bar_outer_margin: 4.0,
        dormant_handle_opacity: 0.35,
        active_handle_opacity: 0.75,
        interact_handle_opacity: 0.9,
        ..ScrollStyle::solid()
    };

    style
}

/// Applies the system theme (visuals, typography and spacing) to `ctx`.
pub fn apply(ctx: &egui::Context) {
    apply_style(ctx);
}

/// Applies [`style`] for both themes with the accents `settings` selects and
/// selects the light/dark theme Windows is in, so the window follows the
/// system setting and the configured accent colour.
pub fn apply_for(ctx: &egui::Context, settings: &Settings) {
    let light = system_is_light();
    let accent_light = accent_for_settings(settings, true);
    let accent_dark = accent_for_settings(settings, false);
    ctx.set_theme(if light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    ctx.set_style_of(egui::Theme::Light, style(true, accent_light));
    ctx.set_style_of(egui::Theme::Dark, style(false, accent_dark));
}

/// Installs [`style`] for both the light and the dark theme using the system
/// accent and selects the one Windows is in.
pub fn apply_style(ctx: &egui::Context) {
    apply_for(ctx, &Settings::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_colour_comes_from_the_low_three_bytes() {
        assert_eq!(
            accent_from_argb(0xFF4A78D0),
            Color32::from_rgb(0x4A, 0x78, 0xD0)
        );
        assert_eq!(accent_from_argb(0x00000000), Color32::from_rgb(0, 0, 0));
    }

    #[test]
    fn light_and_dark_visuals_follow_the_system_setting() {
        let accent = accent_from_argb(0xFF4A78D0);
        assert!(visuals(false, accent).dark_mode);
        assert!(!visuals(true, accent).dark_mode);
        assert_eq!(visuals(true, accent).hyperlink_color, accent);
        assert_eq!(
            visuals(true, accent).selection.bg_fill,
            accent.linear_multiply(0.45)
        );
    }

    #[test]
    fn accent_tints_clamp_the_alpha_and_keep_the_hue() {
        let accent = Color32::from_rgb(0x20, 0x40, 0x80);
        assert_eq!(accent_tint(accent, 0.0).to_srgba_unmultiplied()[3], 0);
        // Fully opaque tints keep the colour (within the rounding of the
        // premultiplied -> straight round trip).
        let near = |got: [u8; 4], want: [u8; 3]| {
            for (channel, expected) in got[..3].iter().zip(want) {
                assert!(
                    (i32::from(*channel) - i32::from(expected)).abs() <= 2,
                    "{got:?} is not near {want:?}"
                );
            }
        };
        let full = accent_tint(accent, 1.0).to_srgba_unmultiplied();
        assert_eq!(full[3], 255);
        near(full, [0x20, 0x40, 0x80]);
        assert_eq!(accent_tint(accent, 2.0).to_srgba_unmultiplied()[3], 255);
        assert_eq!(accent_tint(accent, -1.0).to_srgba_unmultiplied()[3], 0);
        let half = accent_tint(accent, 0.5).to_srgba_unmultiplied();
        assert_eq!(half[3], 128);
        near(half, [0x20, 0x40, 0x80]);
    }

    #[test]
    fn accent_lighten_and_darken_move_towards_the_ends() {
        let accent = Color32::from_rgb(0x80, 0x80, 0x80);
        assert_eq!(accent_lighten(accent, 0.0), accent);
        assert_eq!(accent_darken(accent, 0.0), accent);
        assert_eq!(
            accent_lighten(accent, 1.0),
            Color32::from_rgb(255, 255, 255)
        );
        assert_eq!(accent_darken(accent, 1.0), Color32::from_rgb(0, 0, 0));
        let lighter = accent_lighten(accent, 0.5);
        assert!(lighter.r() > accent.r());
        let darker = accent_darken(accent, 0.5);
        assert!(darker.r() < accent.r());
        // Out-of-range amounts are clamped instead of overflowing.
        assert_eq!(
            accent_lighten(accent, 5.0),
            Color32::from_rgb(255, 255, 255)
        );
        assert_eq!(accent_darken(accent, 5.0), Color32::from_rgb(0, 0, 0));
    }

    #[test]
    fn light_and_dark_palettes_keep_text_readable() {
        for light in [true, false] {
            let card = card_bg(light);
            let strong = strong_text(light);
            let muted = muted_text(light);
            // Cards and text never share a colour, and the page differs from
            // the cards so the cards stand out.
            assert_ne!(card, strong);
            assert_ne!(card, muted);
            assert_ne!(card, panel_bg(light));
            assert_ne!(card, sidebar_bg(light));
            assert_ne!(card, card_stroke(light));
            assert_ne!(danger(light), success(light));
            assert_ne!(divider(light), card);
        }
    }

    #[test]
    fn the_style_has_the_documented_type_scale_and_spacing() {
        let accent = accent_from_argb(0xFF4A78D0);
        for light in [true, false] {
            let style = style(light, accent);
            let size = |text_style: TextStyle| style.text_styles[&text_style].size;
            assert_eq!(size(TextStyle::Heading), 19.0);
            assert_eq!(size(TextStyle::Body), 14.0);
            assert_eq!(size(TextStyle::Button), 13.5);
            assert_eq!(size(TextStyle::Small), 11.5);
            assert_eq!(size(TextStyle::Monospace), 12.5);
            assert_eq!(style.spacing.button_padding, egui::vec2(12.0, 6.0));
            assert!(style.spacing.item_spacing.y >= 8.0);
            assert_eq!(style.spacing.scroll.bar_width, 8.0);
            assert_eq!(
                style.visuals.selection.bg_fill,
                accent.linear_multiply(0.45)
            );
            assert_eq!(style.visuals.hyperlink_color, accent);
            assert!(style.visuals.slider_trailing_fill);
            assert_eq!(style.visuals.window_corner_radius, CornerRadius::same(12));
            assert_eq!(style.visuals.panel_fill, panel_bg(light));
            assert_eq!(
                style.visuals.widgets.inactive.corner_radius,
                CornerRadius::same(8)
            );
            assert_eq!(style.visuals.dark_mode, !light);
        }
    }

    #[test]
    fn apply_style_installs_the_system_theme_without_panicking() {
        let ctx = egui::Context::default();
        apply(&ctx);
        apply_style(&ctx);
        let light = system_is_light();
        assert_eq!(ctx.style().visuals.dark_mode, !light);
        assert_eq!(ctx.style().spacing.scroll.bar_width, 8.0);
    }

    #[test]
    fn custom_accent_uses_the_palette_in_light_and_dark_mode() {
        // Purple has distinct dark and light variants.
        assert_eq!(
            custom_accent("purple", false),
            Color32::from_rgb(0xB6, 0x5C, 0xEB)
        );
        assert_eq!(
            custom_accent("purple", true),
            Color32::from_rgb(0x8B, 0x35, 0xBD)
        );
        // Red is the same in both modes.
        assert_eq!(
            custom_accent("red", true),
            Color32::from_rgb(0xE5, 0x48, 0x4D)
        );
        assert_eq!(custom_accent("red", false), custom_accent("red", true));
        // Unknown IDs fall back to purple.
        assert_eq!(
            custom_accent("magenta", true),
            custom_accent("purple", true)
        );
    }

    #[test]
    fn accent_for_settings_follows_the_accent_mode() {
        let system = Settings::default();
        assert_eq!(accent_for_settings(&system, true), system_accent());
        assert_eq!(accent_for_settings(&system, false), system_accent());

        let custom = Settings {
            accent_color_mode: "custom".to_string(),
            custom_accent_color: "blue".to_string(),
            ..Settings::default()
        };
        assert_eq!(
            accent_for_settings(&custom, true),
            Color32::from_rgb(0x3B, 0x82, 0xF6)
        );
        assert_eq!(
            accent_for_settings(&custom, false),
            Color32::from_rgb(0x3B, 0x82, 0xF6)
        );
        // The ARGB helper agrees with the Color32 helper.
        assert_eq!(
            accent_argb_for_settings(&custom, true),
            loop_core::config::custom_accent_argb("blue", true)
        );
        assert_eq!(
            accent_argb_for_settings(&system, false),
            loop_win::registry::accent_color_argb()
        );
    }

    #[test]
    fn apply_for_installs_the_configured_accent() {
        let ctx = egui::Context::default();
        let custom = Settings {
            accent_color_mode: "custom".to_string(),
            custom_accent_color: "green".to_string(),
            ..Settings::default()
        };
        apply_for(&ctx, &custom);
        let light = system_is_light();
        assert_eq!(ctx.style().visuals.dark_mode, !light);
        assert_eq!(
            ctx.style().visuals.hyperlink_color,
            accent_for_settings(&custom, light)
        );

        // Back to the system accent.
        apply_for(&ctx, &Settings::default());
        assert_eq!(ctx.style().visuals.hyperlink_color, system_accent());
    }

    #[test]
    fn the_refresh_palette_is_flat_and_branded() {
        for light in [true, false] {
            let visuals = visuals(light, accent_from_argb(0xFF4A78D0));
            // Flat surfaces: no shadow and no gradient would be added on top.
            assert_eq!(visuals.window_shadow, Shadow::NONE);
            assert_eq!(visuals.popup_shadow, Shadow::NONE);
            assert_eq!(
                visuals.widgets.inactive.corner_radius,
                CornerRadius::same(8)
            );
            assert_eq!(visuals.widgets.hovered.corner_radius, CornerRadius::same(8));
        }
        // The brand lilac and the mark tile live in both themes.
        assert_eq!(BRAND_ACCENT, Color32::from_rgb(0xB6, 0x5C, 0xEB));
        assert_ne!(brand_tile_bg(), BRAND_ACCENT);
        assert_ne!(brand_pane(), brand_tile_bg());
    }

    #[test]
    fn the_selected_sidebar_row_is_a_flat_accent_pill() {
        let accent = Color32::from_rgb(0xB6, 0x5C, 0xEB);
        let dark = sidebar_selected_bg(accent, false).to_srgba_unmultiplied();
        let light = sidebar_selected_bg(accent, true).to_srgba_unmultiplied();
        // Deep purple pill in dark mode, a lighter tint in light mode.
        assert!(dark[3] > 80 && dark[3] < 120);
        assert!(light[3] < dark[3]);
        for tint in [dark, light] {
            for (channel, expected) in tint[..3].iter().zip([accent.r(), accent.g(), accent.b()]) {
                assert!((i32::from(*channel) - i32::from(expected)).abs() <= 2);
            }
        }
    }
}
