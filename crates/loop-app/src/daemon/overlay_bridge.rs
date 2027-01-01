//! Overlay bridge: turns settings and the current action into the pure state
//! types of `loop_win::overlay` (docs/07 M3-7, docs/05 §7, §8, docs/09 U-11,
//! U-17).
//!
//! Everything here is pure: the coordinator builds the messages and sends them
//! to the overlay thread (`sender.send(msg)`). No handles, no sleeping, no
//! panics.
//!
//! Windows-specific mapping notes:
//! * no blur/shadows on layered windows: `previewBackgroundEnableBlur` is passed
//!   through and the renderer logs it once (docs/09 U-11);
//! * `previewCornerRadius` / `previewPadding` / `previewBorderThickness` come
//!   from settings;
//! * preview frames are desktop physical pixels (the overlay thread positions the
//!   layered window with [`PreviewState::window_origin`]), so no screen-local
//!   conversion is needed (docs/02 §7.5);
//! * high contrast and the system "show animations" switch are not exposed by
//!   loop-win; the coordinator passes the high-contrast flag (U-17) and may AND
//!   [`animations_enabled_with_system`] with a system flag once M5 queries
//!   `SPI_GETCLIENTAREAANIMATION` (U-11).

use crate::settings::theme::accent_argb_for_settings;
use loop_core::action::WindowAction;
use loop_core::config::{
    AnimationConfiguration, PreviewBackgroundStyle, PreviewStartingPosition, Settings,
};
use loop_core::geom::{Point, Rect};
use loop_win::overlay::{OverlayMsg, PreviewState, RadialState, StyleSnapshot};
use loop_win::registry::{DEFAULT_ACCENT_ARGB, apps_use_light_theme};

/// The radial menu's starting scale for `previewStartingPosition == .actionCenter`
/// (docs/05 §8.3: `w = target.width * 0.8`, centered on the target).
pub const PREVIEW_STARTING_SCALE: f64 = 0.8;

/// Visual style snapshot for the overlay renderers (docs/09 U-11 / U-17).
///
/// Reads the system accent colour and light/dark theme; high contrast defaults
/// to `false` because loop-win exposes no `SPI_GETHIGHCONTRAST` query — use
/// [`style_snapshot_with_high_contrast`] when the flag is known.
pub fn style_snapshot(settings: &Settings) -> StyleSnapshot {
    style_snapshot_with_high_contrast(settings, false)
}

/// [`style_snapshot`] with an explicit high-contrast flag (docs/09 U-17).
///
/// The accent is the one `settings` selects: the Windows accent in `"system"`
/// mode, the chosen palette colour in `"custom"` mode
/// ([`accent_argb_for_settings`]); the dark/light flag comes from Windows.
pub fn style_snapshot_with_high_contrast(
    settings: &Settings,
    high_contrast: bool,
) -> StyleSnapshot {
    let dark = !apps_use_light_theme();
    let accent = accent_argb_for_settings(settings, dark);
    style_snapshot_with(settings, accent, dark, high_contrast)
}

/// Pure core of [`style_snapshot`] (system inputs passed in for tests).
pub fn style_snapshot_with(
    settings: &Settings,
    accent: u32,
    dark: bool,
    high_contrast: bool,
) -> StyleSnapshot {
    StyleSnapshot {
        accent,
        high_contrast,
        dark,
        preview_custom_background: settings.preview_background_style
            == PreviewBackgroundStyle::Custom,
        preview_accent_opacity: settings.preview_background_accent_opacity.clamp(0.0, 1.0),
        preview_border_thickness: settings.preview_border_thickness.max(0.0),
        preview_enable_blur: settings.preview_background_enable_blur,
        radial_thickness: settings.radial_menu_thickness.clamp(10.0, 35.0),
        radial_corner_radius: settings.radial_menu_corner_radius.clamp(30.0, 50.0),
    }
}

/// `StyleSnapshot` with the documented defaults, without touching the system.
pub fn default_style_snapshot() -> StyleSnapshot {
    StyleSnapshot {
        accent: DEFAULT_ACCENT_ARGB,
        ..StyleSnapshot::default()
    }
}

/// Whether the radial menu shows a direction indicator for `action`
/// (`hasRadialMenuAngle || shouldFillRadialMenu`, docs/05 §7.6).
pub fn shows_radial_indicator(action: &WindowAction) -> bool {
    action.direction.has_radial_menu_angle() || action.direction.should_fill_radial_menu()
}

/// Direction-selector angle for an action given its normalized target frame
/// (`WindowAction.radialMenuAngle`, docs/05 §7.3). `None` when the action has no
/// radial angle or the normalized frame is empty.
pub fn radial_action_angle(action: &WindowAction, normalized_target: Rect) -> Option<f64> {
    action.radial_menu_angle(normalized_target)
}

/// Builds the radial menu state for the 180×180 panel (docs/05 §7.1, §7.3).
///
/// Slot angles follow `loop_win::slot_angle_deg` (last slot = center slot); the
/// direction selector angle is only set when the selected action actually shows
/// an indicator ([`shows_radial_indicator`]).
pub fn radial_state(
    center: Point,
    actions: &[WindowAction],
    selected: Option<usize>,
) -> RadialState {
    radial_state_with_angle(center, actions, selected, None)
}

/// [`radial_state`] with an explicit direction-selector angle (for example from
/// [`radial_action_angle`]); `selected_angle_deg` wins over the slot angle.
pub fn radial_state_with_angle(
    center: Point,
    actions: &[WindowAction],
    selected: Option<usize>,
    selected_angle_deg: Option<f64>,
) -> RadialState {
    let mut state = RadialState::from_actions(actions, selected, center);
    let slot_angle = selected
        .and_then(|index| actions.get(index))
        .filter(|action| shows_radial_indicator(action))
        .and_then(|_| selected.and_then(|index| state.slots.get(index)))
        .and_then(|slot| slot.angle_deg);
    state.selected_angle_deg = selected_angle_deg.or(slot_angle);
    state
}

/// Builds the preview state for `frame` (the `padded` target frame in desktop
/// physical pixels) or `None` when the action has no target frame (the preview
/// must then be hidden, docs/05 §8.3).
pub fn preview_state(
    frame: Rect,
    action: &WindowAction,
    settings: &Settings,
) -> Option<PreviewState> {
    if !action.direction.has_target_frame() {
        return None;
    }
    if !frame.is_finite() || frame.area() <= 0.0 {
        return None;
    }
    Some(PreviewState {
        frame,
        padding: settings.preview_padding.max(0.0),
        corner_radius: settings.preview_corner_radius.max(0.0),
        opacity: 1.0,
    })
}

/// Starting frame of the preview animation (docs/05 §8.3 `computeStartingFrame`).
///
/// * `actionCenter` (default): 80% of the target frame, centered on it;
/// * `screenCenter`: zero-sized rect at the screen centre;
/// * `radialMenu`: zero-sized rect at the mouse position.
///
/// All coordinates are desktop physical pixels, matching [`PreviewState::frame`].
pub fn preview_starting_frame(
    target: Rect,
    settings: &Settings,
    mouse: Point,
    screen_frame: Rect,
) -> Rect {
    match settings.preview_starting_position {
        PreviewStartingPosition::ActionCenter => {
            let width = target.size.width * PREVIEW_STARTING_SCALE;
            let height = target.size.height * PREVIEW_STARTING_SCALE;
            Rect::new(
                target.mid_x() - width / 2.0,
                target.mid_y() - height / 2.0,
                width,
                height,
            )
        }
        PreviewStartingPosition::ScreenCenter => {
            Rect::new(screen_frame.mid_x(), screen_frame.mid_y(), 0.0, 0.0)
        }
        PreviewStartingPosition::RadialMenu => Rect::new(mouse.x, mouse.y, 0.0, 0.0),
    }
}

/// Whether the configured animation feel animates at all (docs/05 §7.5: only
/// `Instant` disables it).
pub fn animations_enabled(settings: &Settings) -> bool {
    settings.animation_configuration != AnimationConfiguration::Instant
}

/// [`animations_enabled`] combined with the Windows "show animations" setting
/// (docs/09 U-11). Pass `system_animations` from `SPI_GETCLIENTAREAANIMATION`
/// once M5 can query it (`true` while loop-win has no query).
pub fn animations_enabled_with_system(settings: &Settings, system_animations: bool) -> bool {
    system_animations && animations_enabled(settings)
}

/// `OverlayMsg::HideAll` (session closed).
pub fn hide_all() -> OverlayMsg {
    OverlayMsg::HideAll
}

/// `OverlayMsg::HideRadial`.
pub fn hide_radial() -> OverlayMsg {
    OverlayMsg::HideRadial
}

/// `OverlayMsg::HidePreview`.
pub fn hide_preview() -> OverlayMsg {
    OverlayMsg::HidePreview
}

/// `OverlayMsg::SetStyle` with the style snapshot for `settings`.
pub fn set_style(settings: &Settings, high_contrast: bool) -> OverlayMsg {
    OverlayMsg::SetStyle(style_snapshot_with_high_contrast(settings, high_contrast))
}

/// `OverlayMsg::ShowRadial` built from the radial menu actions.
pub fn show_radial(center: Point, actions: &[WindowAction], selected: Option<usize>) -> OverlayMsg {
    OverlayMsg::ShowRadial(radial_state(center, actions, selected))
}

/// `OverlayMsg::ShowPreview` for `frame`, or `None` when the action has no
/// target frame (the caller hides the preview instead).
pub fn show_preview(frame: Rect, action: &WindowAction, settings: &Settings) -> Option<OverlayMsg> {
    preview_state(frame, action, settings).map(OverlayMsg::ShowPreview)
}

/// Inputs of [`overlay_messages_for_session`].
pub struct OverlaySession<'a> {
    pub settings: &'a Settings,
    /// High-contrast flag (docs/09 U-17).
    pub high_contrast: bool,
    /// Radial ring centre in desktop pixels (`initialMousePosition` or the
    /// screen centre when `lockRadialMenuToCenter`).
    pub center: Point,
    /// The radial menu slots (`Settings::radial_menu_actions_display` actions).
    pub radial_actions: &'a [WindowAction],
    /// Selected slot index.
    pub selected: Option<usize>,
    /// Current action (drives the preview visibility).
    pub action: &'a WindowAction,
    /// Target frame in desktop pixels, when the action has one.
    pub target_frame: Option<Rect>,
}

/// Messages to send to the overlay thread for one update: the style snapshot
/// plus show/hide for the radial menu and the preview, honouring
/// `radialMenuVisibility` / `previewVisibility` and hiding the preview when the
/// action has no target frame (docs/05 §8.3).
pub fn overlay_messages_for_session(session: &OverlaySession<'_>) -> Vec<OverlayMsg> {
    let settings = session.settings;
    let mut messages = vec![set_style(settings, session.high_contrast)];
    messages.push(if settings.radial_menu_visibility {
        show_radial(session.center, session.radial_actions, session.selected)
    } else {
        hide_radial()
    });
    let preview = if settings.preview_visibility {
        session
            .target_frame
            .and_then(|frame| show_preview(frame, session.action, settings))
    } else {
        None
    };
    messages.push(preview.unwrap_or_else(hide_preview));
    messages
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::direction::WindowDirection;
    use loop_win::overlay::{RadialSlot, slot_angle_deg};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn action(direction: WindowDirection) -> WindowAction {
        WindowAction::new(direction)
    }

    #[test]
    fn style_snapshot_maps_preview_settings() {
        let mut settings = Settings {
            preview_background_style: PreviewBackgroundStyle::Custom,
            preview_background_accent_opacity: 0.35,
            preview_border_thickness: 6.0,
            preview_background_enable_blur: true,
            ..Settings::default()
        };
        let style = style_snapshot_with(&settings, 0xFF11_2233, false, true);
        assert_eq!(style.accent, 0xFF11_2233);
        assert!(!style.dark);
        assert!(style.high_contrast);
        assert!(style.preview_custom_background);
        assert_eq!(style.preview_accent_opacity, 0.35);
        assert_eq!(style.preview_border_thickness, 6.0);
        assert!(style.preview_enable_blur);

        // Defaults: system background, 0.1 accent opacity, 4px border, no blur.
        let defaults = style_snapshot_with(&Settings::default(), 0xFF00_78D7, true, false);
        assert!(!defaults.preview_custom_background);
        assert_eq!(defaults.preview_accent_opacity, 0.1);
        assert_eq!(defaults.preview_border_thickness, 4.0);
        assert!(!defaults.preview_enable_blur);
        assert!(defaults.dark);
        assert!(!defaults.high_contrast);

        // Out-of-range values are clamped.
        settings.preview_background_accent_opacity = 4.0;
        settings.preview_border_thickness = -2.0;
        let clamped = style_snapshot_with(&settings, 0, true, false);
        assert_eq!(clamped.preview_accent_opacity, 1.0);
        assert_eq!(clamped.preview_border_thickness, 0.0);
    }

    #[test]
    fn style_snapshot_maps_radial_ring_settings() {
        let mut settings = Settings {
            radial_menu_thickness: 30.0,
            radial_menu_corner_radius: 40.0,
            ..Settings::default()
        };
        let style = style_snapshot_with(&settings, 0xFF00_78D7, true, false);
        assert!((style.radial_thickness - 30.0).abs() < f64::EPSILON);
        assert!((style.radial_corner_radius - 40.0).abs() < f64::EPSILON);

        // Defaults: thickness 22, corner radius 50 (circle).
        let defaults = style_snapshot(&Settings::default());
        assert!((defaults.radial_thickness - 22.0).abs() < f64::EPSILON);
        assert!((defaults.radial_corner_radius - 50.0).abs() < f64::EPSILON);

        // Out-of-range values clamp to the slider ranges.
        settings.radial_menu_thickness = 100.0;
        settings.radial_menu_corner_radius = 5.0;
        let clamped = style_snapshot_with_high_contrast(&settings, true);
        assert!((clamped.radial_thickness - 35.0).abs() < f64::EPSILON);
        assert!((clamped.radial_corner_radius - 30.0).abs() < f64::EPSILON);
        settings.radial_menu_thickness = 0.0;
        settings.radial_menu_corner_radius = 99.0;
        let clamped = style_snapshot(&settings);
        assert!((clamped.radial_thickness - 10.0).abs() < f64::EPSILON);
        assert!((clamped.radial_corner_radius - 50.0).abs() < f64::EPSILON);
    }

    #[test]
    fn default_style_snapshot_is_stable() {
        let style = default_style_snapshot();
        assert_eq!(style.accent, DEFAULT_ACCENT_ARGB);
        assert!(!style.high_contrast);
        assert!(style.dark);
    }

    #[test]
    fn radial_state_uses_slot_angles() {
        let actions = vec![
            action(WindowDirection::TopHalf),
            action(WindowDirection::RightHalf),
            action(WindowDirection::BottomHalf),
            action(WindowDirection::LeftHalf),
            action(WindowDirection::Maximize),
        ];
        let center = Point::new(500.0, 400.0);
        let state = radial_state(center, &actions, Some(1));
        assert_eq!(state.center, center);
        assert_eq!(state.radius, 90.0);
        assert_eq!(state.slots.len(), 5);
        assert_eq!(state.slots[0].angle_deg, Some(-90.0));
        assert_eq!(state.slots[1].angle_deg, Some(0.0));
        assert_eq!(state.slots[2].angle_deg, Some(90.0));
        assert_eq!(state.slots[3].angle_deg, Some(180.0));
        assert_eq!(state.slots[4].angle_deg, None);
        assert_eq!(state.slots[4].action.direction, WindowDirection::Maximize);
        // RightHalf shows a direction indicator -> its slot angle is the selector angle.
        assert_eq!(state.selected_angle_deg, Some(0.0));
        assert_eq!(state.selection_angle_deg(), Some(0.0));
        // The panel is 180x180 centered on `center`.
        assert_eq!(state.window_origin(), (410, 310));
        for (index, slot) in state.slots.iter().enumerate() {
            assert_eq!(slot.angle_deg, slot_angle_deg(index, 5));
            assert_eq!(
                slot,
                &RadialSlot {
                    action: slot.action.clone(),
                    angle_deg: slot.angle_deg
                }
            );
        }
    }

    #[test]
    fn radial_selection_angle_requires_an_indicator() {
        // Minimize has no radial menu angle, so no direction selector is drawn.
        let actions = vec![
            action(WindowDirection::TopHalf),
            action(WindowDirection::Minimize),
            action(WindowDirection::Maximize),
        ];
        // 3 slots -> 2 directional slots at -90 and 90 degrees, then the center slot.
        let state = radial_state(Point::new(0.0, 0.0), &actions, Some(1));
        assert_eq!(state.slots[1].angle_deg, Some(90.0));
        // Minimize has no radial angle, so no explicit selector angle is set.
        // (`RadialState::selection_angle_deg` still falls back to the slot angle
        // because loop-win has no separate "hide the selector" flag.)
        assert_eq!(state.selected_angle_deg, None);
        assert!(!shows_radial_indicator(&action(WindowDirection::Minimize)));

        // The center slot has no angle even though Maximize fills the menu.
        let state = radial_state(Point::new(0.0, 0.0), &actions, Some(2));
        assert_eq!(state.selected_angle_deg, None);
        assert!(shows_radial_indicator(&action(WindowDirection::Maximize)));
        assert!(shows_radial_indicator(&action(WindowDirection::Fullscreen)));
        assert!(!shows_radial_indicator(&action(WindowDirection::Close)));
        assert!(shows_radial_indicator(&action(WindowDirection::Custom)));

        // No selection -> no angle.
        let state = radial_state(Point::new(0.0, 0.0), &actions, None);
        assert_eq!(state.selected_angle_deg, None);
        assert_eq!(state.selection_angle_deg(), None);
    }

    #[test]
    fn radial_state_explicit_angle_wins() {
        let actions = vec![
            action(WindowDirection::TopHalf),
            action(WindowDirection::Maximize),
        ];
        let state = radial_state_with_angle(Point::new(10.0, 20.0), &actions, Some(0), Some(37.5));
        assert_eq!(state.selected_angle_deg, Some(37.5));
        assert_eq!(state.selection_angle_deg(), Some(37.5));
    }

    #[test]
    fn radial_action_angle_maps_target_frame_direction() {
        // Left half: normalized center (0.25, 0.5) -> 180 degrees.
        let left = action(WindowDirection::LeftHalf);
        let angle = radial_action_angle(&left, rect(0.0, 0.0, 0.5, 1.0))
            .unwrap_or_else(|| panic!("left half has a radial angle"));
        assert!((angle - 180.0).abs() < 0.001, "angle was {angle}");

        // Right half: normalized center (0.75, 0.5) -> 0 degrees.
        let right = action(WindowDirection::RightHalf);
        let angle = radial_action_angle(&right, rect(0.5, 0.0, 0.5, 1.0))
            .unwrap_or_else(|| panic!("right half has a radial angle"));
        assert!(angle.abs() < 0.001, "angle was {angle}");

        // Maximize fills the menu, and Minimize has no radial angle at all.
        assert!(
            radial_action_angle(&action(WindowDirection::Maximize), rect(0.0, 0.0, 1.0, 1.0))
                .is_none()
        );
        assert!(
            radial_action_angle(&action(WindowDirection::Minimize), rect(0.0, 0.0, 1.0, 1.0))
                .is_none()
        );
        // Empty normalized frame -> None.
        assert!(radial_action_angle(&left, Rect::ZERO).is_none());
    }

    #[test]
    fn preview_state_follows_settings_and_hides_without_frame() {
        let settings = Settings {
            preview_padding: 14.0,
            preview_corner_radius: 18.0,
            ..Settings::default()
        };
        let frame = rect(0.0, 0.0, 960.0, 1080.0);
        let state = preview_state(frame, &action(WindowDirection::LeftHalf), &settings)
            .unwrap_or_else(|| panic!("left half has a target frame"));
        assert_eq!(state.frame, frame);
        assert_eq!(state.padding, 14.0);
        assert_eq!(state.corner_radius, 18.0);
        assert_eq!(state.opacity, 1.0);
        assert_eq!(state.padded_frame(), rect(-14.0, -14.0, 988.0, 1108.0));

        // Actions without a target frame hide the preview.
        for direction in [
            WindowDirection::Minimize,
            WindowDirection::Close,
            WindowDirection::Hide,
            WindowDirection::MinimizeOthers,
            WindowDirection::FocusLeft,
            WindowDirection::NextScreen,
            WindowDirection::SwitchToNextSpace,
            WindowDirection::Cycle,
        ] {
            assert!(
                preview_state(frame, &action(direction), &settings).is_none(),
                "{direction:?} should hide the preview"
            );
        }
        // Empty frames hide the preview too.
        assert!(preview_state(Rect::ZERO, &action(WindowDirection::Maximize), &settings).is_none());
        assert!(
            preview_state(
                rect(0.0, 0.0, f64::NAN, 10.0),
                &action(WindowDirection::Maximize),
                &settings
            )
            .is_none()
        );
    }

    #[test]
    fn preview_starting_frame_is_eighty_percent_at_action_center() {
        let mut settings = Settings::default();
        let target = rect(0.0, 0.0, 960.0, 1080.0);
        let screen = rect(0.0, 0.0, 1920.0, 1080.0);
        let mouse = Point::new(700.0, 300.0);
        let start = preview_starting_frame(target, &settings, mouse, screen);
        assert_eq!(start, rect(96.0, 108.0, 768.0, 864.0));
        assert_eq!(start.center(), target.center());

        settings.preview_starting_position = PreviewStartingPosition::ScreenCenter;
        let start = preview_starting_frame(target, &settings, mouse, screen);
        assert_eq!(start, rect(960.0, 540.0, 0.0, 0.0));

        settings.preview_starting_position = PreviewStartingPosition::RadialMenu;
        let start = preview_starting_frame(target, &settings, mouse, screen);
        assert_eq!(start, rect(700.0, 300.0, 0.0, 0.0));
    }

    #[test]
    fn animations_follow_the_configuration_and_the_system_switch() {
        let mut settings = Settings::default();
        assert!(animations_enabled(&settings));
        assert!(animations_enabled_with_system(&settings, true));
        assert!(!animations_enabled_with_system(&settings, false));
        settings.animation_configuration = AnimationConfiguration::Instant;
        assert!(!animations_enabled(&settings));
        assert!(!animations_enabled_with_system(&settings, true));
    }

    #[test]
    fn session_messages_honour_visibility_flags() {
        let settings = Settings::default();
        let actions = vec![
            action(WindowDirection::TopHalf),
            action(WindowDirection::Maximize),
        ];
        let current = action(WindowDirection::TopHalf);
        let frame = rect(0.0, 0.0, 960.0, 540.0);
        let session = OverlaySession {
            settings: &settings,
            high_contrast: false,
            center: Point::new(400.0, 300.0),
            radial_actions: &actions,
            selected: Some(0),
            action: &current,
            target_frame: Some(frame),
        };
        let messages = overlay_messages_for_session(&session);
        assert_eq!(messages.len(), 3);
        assert!(matches!(messages[0], OverlayMsg::SetStyle(_)));
        assert!(matches!(messages[1], OverlayMsg::ShowRadial(_)));
        assert!(matches!(messages[2], OverlayMsg::ShowPreview(_)));
        match &messages[2] {
            OverlayMsg::ShowPreview(state) => assert_eq!(state.frame, frame),
            other => panic!("expected preview, got {other:?}"),
        }

        // Action without a target frame -> the preview is hidden.
        let hide = action(WindowDirection::Minimize);
        let session = OverlaySession {
            action: &hide,
            ..session
        };
        let messages = overlay_messages_for_session(&session);
        assert_eq!(messages[2], OverlayMsg::HidePreview);

        // Missing target frame -> hidden as well.
        let session = OverlaySession {
            action: &current,
            target_frame: None,
            ..session
        };
        assert_eq!(
            overlay_messages_for_session(&session)[2],
            OverlayMsg::HidePreview
        );

        // Visibility flags off -> hide messages instead of show messages.
        let hidden = Settings {
            radial_menu_visibility: false,
            preview_visibility: false,
            ..Settings::default()
        };
        let session = OverlaySession {
            settings: &hidden,
            action: &current,
            target_frame: Some(frame),
            ..session
        };
        let messages = overlay_messages_for_session(&session);
        assert_eq!(messages[1], OverlayMsg::HideRadial);
        assert_eq!(messages[2], OverlayMsg::HidePreview);
    }

    #[test]
    fn message_helpers_map_to_overlay_messages() {
        assert_eq!(hide_all(), OverlayMsg::HideAll);
        assert_eq!(hide_radial(), OverlayMsg::HideRadial);
        assert_eq!(hide_preview(), OverlayMsg::HidePreview);
        let settings = Settings::default();
        assert_eq!(
            set_style(&settings, true),
            OverlayMsg::SetStyle(style_snapshot_with_high_contrast(&settings, true))
        );
        let actions = [action(WindowDirection::TopHalf)];
        assert_eq!(
            show_radial(Point::new(1.0, 2.0), &actions, Some(0)),
            OverlayMsg::ShowRadial(radial_state(Point::new(1.0, 2.0), &actions, Some(0)))
        );
        assert!(
            show_preview(
                rect(0.0, 0.0, 10.0, 10.0),
                &action(WindowDirection::Minimize),
                &settings
            )
            .is_none()
        );
        assert!(
            show_preview(
                rect(0.0, 0.0, 10.0, 10.0),
                &action(WindowDirection::LeftHalf),
                &settings
            )
            .is_some()
        );
    }

    #[test]
    fn style_snapshot_accent_follows_the_accent_color_setting() {
        let dark = !apps_use_light_theme();

        // Default settings follow the Windows accent, exactly as before.
        let system = style_snapshot(&Settings::default());
        assert_eq!(system.accent, loop_win::registry::accent_color_argb());
        assert_eq!(system.dark, dark);

        // Custom mode uses the selected palette colour.
        let red = Settings {
            accent_color_mode: "custom".to_string(),
            custom_accent_color: "red".to_string(),
            ..Settings::default()
        };
        let blue = Settings {
            custom_accent_color: "blue".to_string(),
            ..red.clone()
        };
        let red_style = style_snapshot_with_high_contrast(&red, false);
        let blue_style = style_snapshot_with_high_contrast(&blue, false);
        assert_eq!(
            red_style.accent,
            loop_core::config::custom_accent_argb("red", dark)
        );
        assert_eq!(
            blue_style.accent,
            loop_core::config::custom_accent_argb("blue", dark)
        );
        assert_ne!(red_style.accent, blue_style.accent);
        assert_eq!(red_style.dark, dark);
        assert_eq!(blue_style.dark, dark);

        // The pure helper still takes the accent it is given.
        let pure = style_snapshot_with(&red, 0xFF11_2233, false, false);
        assert_eq!(pure.accent, 0xFF11_2233);
    }
}
