//! v1 `settings.json`: the full [`Settings`] model, its defaults and its file
//! handling.
//!
//! The key set is exactly docs/03-data-model.md §9.3; defaults follow docs/03
//! §6 with the `triggerKey = ["RAlt"]` decision from docs/09 U-01. Version
//! handling follows docs/09 U-16.

use crate::bindings::{
    BindingLinkResolver, GestureBinding, Keybind, RadialMenuBinding, TriggerConfiguration,
    default_gestures, default_keybinds, default_radial_menu_actions, user_configured_radial_menu,
};
use crate::keycode::{KeyCode, default_trigger_keys};
use crate::padding::PaddingConfiguration;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The settings schema version this build reads and writes (docs/09 U-16).
pub const CURRENT_VERSION: u32 = 1;

/// Every top-level key of a v1 `settings.json` (docs/03 §9.3), in the order
/// they are written.
pub const KNOWN_KEYS: &[&str] = &[
    "version",
    "radialMenuVisibility",
    "radialMenuCornerRadius",
    "radialMenuThickness",
    "radialMenuActions",
    "previewVisibility",
    "previewPadding",
    "previewCornerRadius",
    "previewBorderThickness",
    "previewUseWindowCornerRadius",
    "previewBackgroundStyle",
    "previewBackgroundEnableBlur",
    "previewBackgroundAccentOpacity",
    "previewStartingPosition",
    "launchAtLogin",
    "animationConfiguration",
    "windowSnapping",
    "restoreWindowFrameOnDrag",
    "enablePadding",
    "padding",
    "useScreenWithCursor",
    "resizeWindowUnderCursor",
    "focusWindowOnResize",
    "animateStashedWindows",
    "stashedWindowVisiblePadding",
    "shiftFocusWhenStashed",
    "cycleModeRestartEnabled",
    "triggerKey",
    "sideDependentTriggerKey",
    "triggerDelay",
    "doubleClickToTrigger",
    "middleClickTriggersLoop",
    "enableTriggerDelayOnMiddleClick",
    "cycleBackwardsOnShiftPressed",
    "keybinds",
    "enableGestures",
    "gestures",
    "animateWindowResizes",
    "disableCursorInteraction",
    "ignoreFullscreen",
    "hideOnNoSelectionForKeybinds",
    "hapticFeedback",
    "enableRadialMenuCustomization",
    "sizeIncrement",
    "screenOrder",
    "excludedApps",
    "hideOnNoSelectionForGestures",
    "lockRadialMenuToCenter",
    "startHidden",
    "hideMenuBarIcon",
    "moveCursorWithWindow",
    "paddingMinimumScreenSize",
    "snapThreshold",
    "triggerKeyTimeout",
    "gestureTitlebarHeight",
    "updatesEnabled",
    "automaticallyUpdate",
    "includeDevelopmentVersions",
    // P2 (`docs/09` U-04): optional extra key; v1 files without it read `false`.
    "rightDragGesture",
    // Multi-language settings: `"system"` or a BCP-47-ish code (`LANGUAGE_CODES`).
    "language",
    // Accent colour: `"system"` (follow Windows) or `"custom"` with one of
    // `CUSTOM_ACCENT_COLORS`.
    "accentColorMode",
    "customAccentColor",
];

/// Something that went wrong reading or writing `settings.json`.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read, written or replaced.
    #[error("failed to access the settings file: {0}")]
    Io(#[from] std::io::Error),
    /// The file is not valid JSON, or its values have the wrong shape.
    #[error("invalid settings JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// The file parsed as JSON but is not a settings document.
    #[error("invalid settings file: {0}")]
    Invalid(String),
    /// The file was written by a newer version of Loop.
    #[error(
        "unsupported settings version {found}; this build understands up to version {supported}"
    )]
    UnsupportedVersion {
        /// The version found in the file.
        found: u64,
        /// The newest version this build can read.
        supported: u64,
    },
}

/// How the preview window's background is drawn (`previewBackgroundStyle`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewBackgroundStyle {
    /// A translucent black fill, like the system tiling preview.
    #[default]
    System,
    /// A configurable blur and accent colour gradient.
    Custom,
}

impl PreviewBackgroundStyle {
    /// The style's name as shown in the settings window.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Custom => "Custom",
        }
    }
}

/// Where the preview grows from (`previewStartingPosition`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewStartingPosition {
    /// The centre of the screen.
    ScreenCenter,
    /// The centre of the radial menu.
    RadialMenu,
    /// The centre of the selected action's frame.
    #[default]
    ActionCenter,
}

impl PreviewStartingPosition {
    /// The position's name as shown in the settings window.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::ScreenCenter => "Screen Center",
            Self::RadialMenu => "Radial Menu",
            Self::ActionCenter => "Action Center",
        }
    }
}

/// The order `Next Screen` / `Previous Screen` visit screens in (`screenOrder`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScreenOrder {
    /// Left to right, top to bottom.
    #[default]
    ZShaped,
    /// Around the outermost ring of screens.
    Clockwise,
}

impl ScreenOrder {
    /// The order's name as shown in the settings window.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::ZShaped => "Z-shaped",
            Self::Clockwise => "Clockwise",
        }
    }
}

/// The animation feel (`animationConfiguration`), stored as the integer 0..=4
/// of `AnimationConfiguration` in the Swift source.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum AnimationConfiguration {
    /// 0 — fluid.
    Fluid,
    /// 1 — relaxed.
    Relaxed,
    /// 2 — snappy (the default).
    #[default]
    Snappy,
    /// 3 — brisk.
    Brisk,
    /// 4 — instant.
    Instant,
}

impl AnimationConfiguration {
    /// Every configuration, in code order.
    pub const ALL: &'static [AnimationConfiguration] = &[
        Self::Fluid,
        Self::Relaxed,
        Self::Snappy,
        Self::Brisk,
        Self::Instant,
    ];

    /// The integer stored in JSON.
    pub const fn code(self) -> i32 {
        match self {
            Self::Fluid => 0,
            Self::Relaxed => 1,
            Self::Snappy => 2,
            Self::Brisk => 3,
            Self::Instant => 4,
        }
    }

    /// Parses the integer stored in JSON; `None` outside 0..=4.
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::Fluid),
            1 => Some(Self::Relaxed),
            2 => Some(Self::Snappy),
            3 => Some(Self::Brisk),
            4 => Some(Self::Instant),
            _ => None,
        }
    }

    /// The configuration's name as shown in the settings window.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Fluid => "Fluid",
            Self::Relaxed => "Relaxed",
            Self::Snappy => "Snappy",
            Self::Brisk => "Brisk",
            Self::Instant => "Instant",
        }
    }
}

impl Serialize for AnimationConfiguration {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(self.code())
    }
}

impl<'de> Deserialize<'de> for AnimationConfiguration {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = i64::deserialize(deserializer)?;
        let code = i32::try_from(code)
            .map_err(|_| serde::de::Error::custom("animationConfiguration is out of range"))?;
        Self::from_code(code)
            .ok_or_else(|| serde::de::Error::custom("animationConfiguration must be 0..=4"))
    }
}

/// Every accepted value of the `language` setting: `"system"` (follow the
/// Windows UI language) or one of the 14 translation tables Loop ships.
pub const LANGUAGE_CODES: &[&str] = &[
    "system", "ar", "de", "en", "es", "fr", "it", "ja", "ko", "nl-BE", "pl", "pt-BR", "ru",
    "zh-Hans", "zh-Hant",
];

/// The default `language` value: follow the Windows UI language.
pub fn default_language() -> String {
    "system".to_string()
}

/// Normalises a `language` value: a known code (matched ignoring case and
/// surrounding whitespace) is returned in its canonical spelling, anything
/// else becomes `"system"`. A damaged or unknown value never resets the whole
/// configuration (`docs/03` §9.3 lenient loading).
pub fn normalize_language(code: &str) -> String {
    let trimmed = code.trim();
    for known in LANGUAGE_CODES {
        if trimmed.eq_ignore_ascii_case(known) {
            return (*known).to_string();
        }
    }
    default_language()
}

/// Deserialises `language` leniently: a string is kept (and normalised later
/// by [`normalize_language`]), any other JSON value becomes `"system"`.
fn deserialize_language<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::String(text) => text,
        _ => default_language(),
    })
}

// ---------------------------------------------------------------------------
// Accent colour (`accentColorMode`, `customAccentColor`)
// ---------------------------------------------------------------------------

/// Every accepted value of the `accentColorMode` setting: `"system"` follows
/// the Windows personalisation accent, `"custom"` uses `customAccentColor`.
pub const ACCENT_COLOR_MODES: &[&str] = &["system", "custom"];

/// Every accepted value of the `customAccentColor` setting, in swatch order.
pub const CUSTOM_ACCENT_COLORS: &[&str] =
    &["red", "orange", "yellow", "green", "cyan", "blue", "purple"];

/// The default `accentColorMode`: follow the Windows accent colour.
pub fn default_accent_color_mode() -> String {
    "system".to_string()
}

/// The default `customAccentColor`: the design's brand purple.
pub fn default_custom_accent_color() -> String {
    "purple".to_string()
}

/// Normalises an `accentColorMode` value: a known mode (matched ignoring case
/// and surrounding whitespace) is returned in its canonical spelling,
/// anything else becomes `"system"`.
pub fn normalize_accent_color_mode(mode: &str) -> String {
    let trimmed = mode.trim();
    for known in ACCENT_COLOR_MODES {
        if trimmed.eq_ignore_ascii_case(known) {
            return (*known).to_string();
        }
    }
    default_accent_color_mode()
}

/// Normalises a `customAccentColor` value: a known colour ID (matched ignoring
/// case and surrounding whitespace) is returned in its canonical spelling,
/// anything else becomes `"purple"`.
pub fn normalize_custom_accent_color(color: &str) -> String {
    let trimmed = color.trim();
    for known in CUSTOM_ACCENT_COLORS {
        if trimmed.eq_ignore_ascii_case(known) {
            return (*known).to_string();
        }
    }
    default_custom_accent_color()
}

/// Deserialises a lenient string setting: a string is kept (and normalised
/// later), any other JSON value becomes `default()`.
fn deserialize_lenient_string<'de, D>(
    deserializer: D,
    default: fn() -> String,
) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::String(text) => text,
        _ => default(),
    })
}

/// Deserialises `accentColorMode` leniently (non-strings become `"system"`).
fn deserialize_accent_color_mode<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    deserialize_lenient_string(deserializer, default_accent_color_mode)
}

/// Deserialises `customAccentColor` leniently (non-strings become `"purple"`).
fn deserialize_custom_accent_color<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    deserialize_lenient_string(deserializer, default_custom_accent_color)
}

/// The opaque `0xAARRGGBB` value of a custom accent colour in dark or light
/// mode. Unknown IDs fall back to purple. Pure: no dependency on `loop-win`.
///
/// * red `#E5484D`, orange `#F76B15`, yellow `#EAB308`, green `#30A46C`,
///   cyan `#12A594`, blue `#3B82F6`;
/// * purple `#B65CEB` in dark mode and `#8B35BD` in light mode (design token
///   brand purple).
pub fn custom_accent_argb(color_id: &str, dark: bool) -> u32 {
    let purple = if dark { 0xFFB6_5CEB } else { 0xFF8B_35BD };
    let id = color_id.trim();
    if id.eq_ignore_ascii_case("red") {
        0xFFE5_484D
    } else if id.eq_ignore_ascii_case("orange") {
        0xFFF7_6B15
    } else if id.eq_ignore_ascii_case("yellow") {
        0xFFEA_B308
    } else if id.eq_ignore_ascii_case("green") {
        0xFF30_A46C
    } else if id.eq_ignore_ascii_case("cyan") {
        0xFF12_A594
    } else if id.eq_ignore_ascii_case("blue") {
        0xFF3B_82F6
    } else {
        // `"purple"` and any invalid ID.
        purple
    }
}

/// The schema version written for a fresh settings file.
fn default_version() -> u32 {
    CURRENT_VERSION
}

/// The v1 settings document (docs/03 §9.3). Missing keys are filled from
/// [`Settings::default`] on load, so a partial file always produces a complete
/// [`Settings`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Schema version; always [`CURRENT_VERSION`] once validated.
    #[serde(default = "default_version")]
    pub version: u32,

    /// Whether the radial menu is shown.
    pub radial_menu_visibility: bool,
    /// Corner radius of the radial menu.
    pub radial_menu_corner_radius: f64,
    /// Thickness of the radial menu's ring.
    pub radial_menu_thickness: f64,
    /// The radial menu's saved slots.
    pub radial_menu_actions: Vec<RadialMenuBinding>,

    /// Whether the preview window is shown.
    pub preview_visibility: bool,
    /// Padding between the preview and the screen.
    pub preview_padding: f64,
    /// Corner radius of the preview window.
    pub preview_corner_radius: f64,
    /// Border thickness of the preview window.
    pub preview_border_thickness: f64,
    /// Whether the preview follows the target window's corner radius.
    pub preview_use_window_corner_radius: bool,
    /// How the preview's background is drawn.
    pub preview_background_style: PreviewBackgroundStyle,
    /// Whether the custom preview background is blurred.
    pub preview_background_enable_blur: bool,
    /// Opacity of the accent colour in the custom preview background.
    pub preview_background_accent_opacity: f64,
    /// Where the preview grows from.
    pub preview_starting_position: PreviewStartingPosition,

    /// Whether Loop starts at login.
    pub launch_at_login: bool,
    /// Animation feel.
    pub animation_configuration: AnimationConfiguration,
    /// Whether dragging a window to a screen edge snaps it.
    pub window_snapping: bool,
    /// Whether the window frame is restored when a drag is cancelled.
    pub restore_window_frame_on_drag: bool,
    /// Whether padding is applied.
    pub enable_padding: bool,
    /// Screen and window padding.
    pub padding: PaddingConfiguration,
    /// Whether actions apply to the screen under the cursor.
    pub use_screen_with_cursor: bool,
    /// Whether resizing applies to the window under the cursor.
    pub resize_window_under_cursor: bool,
    /// Whether a resized window is focused.
    pub focus_window_on_resize: bool,
    /// Whether stashed windows animate.
    pub animate_stashed_windows: bool,
    /// How much of a stashed window stays visible.
    pub stashed_window_visible_padding: f64,
    /// Whether focus moves to the next window when a window is stashed.
    pub shift_focus_when_stashed: bool,
    /// Whether `Cycle` restarts from the first step after the last one.
    pub cycle_mode_restart_enabled: bool,

    /// Keys that hold Loop open (default `["RAlt"]`, docs/09 U-01).
    pub trigger_key: BTreeSet<KeyCode>,
    /// Whether the side of a modifier in the trigger matters.
    pub side_dependent_trigger_key: bool,
    /// Delay in seconds before holding the trigger opens Loop.
    pub trigger_delay: f64,
    /// Whether the trigger has to be double tapped.
    pub double_click_to_trigger: bool,
    /// Whether a middle click triggers Loop.
    pub middle_click_triggers_loop: bool,
    /// Whether the trigger delay also applies to a middle click.
    pub enable_trigger_delay_on_middle_click: bool,
    /// Whether Shift reverses a cycle while the trigger is held.
    pub cycle_backwards_on_shift_pressed: bool,
    /// The keybinds.
    pub keybinds: Vec<Keybind>,

    /// Whether trackpad gestures trigger Loop.
    pub enable_gestures: bool,
    /// The gesture bindings.
    pub gestures: Vec<GestureBinding>,

    /// Whether window resizes are animated.
    pub animate_window_resizes: bool,
    /// Whether the cursor is hidden while Loop is open.
    pub disable_cursor_interaction: bool,
    /// Whether fullscreen windows are ignored.
    pub ignore_fullscreen: bool,
    /// Whether the radial menu hides when a keybind selects nothing.
    pub hide_on_no_selection_for_keybinds: bool,
    /// Whether gestures give haptic feedback.
    pub haptic_feedback: bool,
    /// Whether the saved radial menu slots replace the built-in menu.
    pub enable_radial_menu_customization: bool,
    /// Step size for `Larger`/`Smaller`.
    pub size_increment: f64,
    /// The order screens are cycled in.
    pub screen_order: ScreenOrder,
    /// Executable paths Loop ignores, lower case.
    pub excluded_apps: Vec<String>,

    /// Whether the radial menu hides when a gesture selects nothing.
    pub hide_on_no_selection_for_gestures: bool,
    /// Whether the radial menu opens at the centre of the screen.
    pub lock_radial_menu_to_center: bool,
    /// Whether Loop starts hidden.
    pub start_hidden: bool,
    /// Whether the tray/menu bar icon is hidden.
    pub hide_menu_bar_icon: bool,
    /// Whether the cursor moves to the window's centre after an action.
    pub move_cursor_with_window: bool,
    /// Minimum screen size in inches for padding to apply; 0 disables it.
    pub padding_minimum_screen_size: f64,
    /// Distance in points at which window snapping engages.
    pub snap_threshold: f64,
    /// Seconds before Loop closes on its own; 0 disables it.
    pub trigger_key_timeout: f64,
    /// Height of the title bar gesture activation zone.
    pub gesture_titlebar_height: f64,
    /// Whether updates are checked at all.
    pub updates_enabled: bool,
    /// Whether updates are installed automatically.
    pub automatically_update: bool,
    /// Whether pre-release versions are offered.
    pub include_development_versions: bool,
    /// Whether holding the right mouse button and dragging at least 16 px opens
    /// the radial menu (`rightDragGesture`, default `false`, `docs/09` U-04,
    /// `M6-6`). Off: right-button events are never hooked.
    pub right_drag_gesture: bool,
    /// UI language: `"system"` (follow the Windows UI language) or one of
    /// [`LANGUAGE_CODES`]. Unknown values read as `"system"` (English unless
    /// the Windows UI language is translated).
    #[serde(
        default = "default_language",
        deserialize_with = "deserialize_language"
    )]
    pub language: String,
    /// Accent colour source: `"system"` (follow the Windows accent colour) or
    /// `"custom"` (use [`Self::custom_accent_color`]); see [`ACCENT_COLOR_MODES`].
    #[serde(
        default = "default_accent_color_mode",
        deserialize_with = "deserialize_accent_color_mode"
    )]
    pub accent_color_mode: String,
    /// The custom accent colour, one of [`CUSTOM_ACCENT_COLORS`]; only used
    /// while [`Self::accent_color_mode`] is `"custom"`.
    #[serde(
        default = "default_custom_accent_color",
        deserialize_with = "deserialize_custom_accent_color"
    )]
    pub custom_accent_color: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            radial_menu_visibility: true,
            radial_menu_corner_radius: 50.0,
            radial_menu_thickness: 22.0,
            radial_menu_actions: default_radial_menu_actions(),
            preview_visibility: true,
            preview_padding: 10.0,
            preview_corner_radius: 10.0,
            preview_border_thickness: 4.0,
            preview_use_window_corner_radius: true,
            preview_background_style: PreviewBackgroundStyle::System,
            preview_background_enable_blur: false,
            preview_background_accent_opacity: 0.1,
            preview_starting_position: PreviewStartingPosition::ActionCenter,
            launch_at_login: false,
            animation_configuration: AnimationConfiguration::Snappy,
            window_snapping: false,
            restore_window_frame_on_drag: false,
            enable_padding: false,
            padding: PaddingConfiguration::ZERO,
            use_screen_with_cursor: true,
            resize_window_under_cursor: false,
            focus_window_on_resize: true,
            animate_stashed_windows: true,
            stashed_window_visible_padding: 20.0,
            shift_focus_when_stashed: true,
            cycle_mode_restart_enabled: false,
            trigger_key: default_trigger_keys().into_iter().collect(),
            side_dependent_trigger_key: true,
            trigger_delay: 0.0,
            double_click_to_trigger: false,
            middle_click_triggers_loop: false,
            enable_trigger_delay_on_middle_click: false,
            cycle_backwards_on_shift_pressed: true,
            keybinds: default_keybinds(),
            enable_gestures: false,
            gestures: default_gestures(),
            animate_window_resizes: false,
            disable_cursor_interaction: false,
            ignore_fullscreen: false,
            hide_on_no_selection_for_keybinds: false,
            haptic_feedback: true,
            enable_radial_menu_customization: false,
            size_increment: 20.0,
            screen_order: ScreenOrder::ZShaped,
            excluded_apps: Vec::new(),
            hide_on_no_selection_for_gestures: true,
            lock_radial_menu_to_center: false,
            start_hidden: false,
            hide_menu_bar_icon: false,
            move_cursor_with_window: false,
            padding_minimum_screen_size: 0.0,
            snap_threshold: 2.0,
            trigger_key_timeout: 0.0,
            gesture_titlebar_height: 50.0,
            updates_enabled: true,
            automatically_update: false,
            include_development_versions: false,
            right_drag_gesture: false,
            language: default_language(),
            accent_color_mode: default_accent_color_mode(),
            custom_accent_color: default_custom_accent_color(),
        }
    }
}

impl Settings {
    /// The trigger configuration the keybind matcher uses.
    pub fn trigger_configuration(&self) -> TriggerConfiguration {
        TriggerConfiguration {
            keys: self.trigger_key.clone(),
            is_side_dependent: self.side_dependent_trigger_key,
        }
    }

    /// The radial menu Loop shows: the saved slots when customization is
    /// enabled, otherwise the built-in menu (`RadialMenuBinding.userConfigured`).
    pub fn radial_menu_actions_display(&self) -> Vec<RadialMenuBinding> {
        user_configured_radial_menu(
            self.enable_radial_menu_customization,
            Some(self.radial_menu_actions.clone()),
        )
    }

    /// The link resolver for this configuration: links resolve against the
    /// saved radial menu slots while Loop shows [`Self::radial_menu_actions_display`]
    /// (`BindingLinkResolver.current`).
    pub fn link_resolver(&self) -> BindingLinkResolver {
        BindingLinkResolver::new(
            self.keybinds.clone(),
            self.gestures.clone(),
            self.radial_menu_actions_display(),
            Some(self.radial_menu_actions.clone()),
        )
    }
}

/// `path` with `.<suffix>` appended to its file name, so temp and backup files
/// stay next to the original (`settings.json.tmp`, `settings.json.bad-<ts>`).
fn appended_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

/// Moves an unusable settings file aside to `<path>.<reason>-<unix_secs>`.
///
/// A failure to rename is logged and otherwise ignored: the caller is already
/// falling back to the default settings.
fn backup_file(path: &Path, reason: &str) {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let backup = appended_path(path, &format!("{reason}-{seconds}"));
    if let Err(error) = std::fs::rename(path, &backup) {
        tracing::warn!(
            "failed to back up {} to {}: {error}",
            path.display(),
            backup.display()
        );
    }
}

/// Replaces `to` with `from`, retrying through a remove when the platform
/// refuses to rename over an existing file.
fn replace_file(from: &Path, to: &Path) -> Result<(), ConfigError> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) => {
            if !to.exists() {
                let _ = std::fs::remove_file(from);
                return Err(ConfigError::Io(error));
            }
            std::fs::remove_file(to)?;
            if let Err(retry_error) = std::fs::rename(from, to) {
                let _ = std::fs::remove_file(from);
                return Err(ConfigError::Io(retry_error));
            }
            Ok(())
        }
    }
}

/// Reads the `version` entry, treating a missing or null version as v1
/// (docs/09 U-16).
fn parse_version(object: &serde_json::Map<String, serde_json::Value>) -> Result<u64, ConfigError> {
    match object.get("version") {
        None | Some(serde_json::Value::Null) => Ok(u64::from(CURRENT_VERSION)),
        Some(value) => value.as_u64().ok_or_else(|| {
            ConfigError::Invalid(format!(
                "'version' must be a non-negative integer, found {value}"
            ))
        }),
    }
}

/// Loads `path`, reporting any problem instead of hiding it.
///
/// * A missing file yields the default settings.
/// * A file that is not valid JSON, or not a settings object, is moved to
///   `<path>.bad-<unix_secs>` and reported as [`ConfigError::Json`] /
///   [`ConfigError::Invalid`].
/// * `version > CURRENT_VERSION` is moved to `<path>.unsupported-<unix_secs>`
///   and reported as [`ConfigError::UnsupportedVersion`] (docs/09 U-16).
/// * `version < 1` or a missing `version` is read as v1.
/// * Unknown top-level keys are logged and dropped; missing keys are filled
///   from the defaults, and the complete file is written back (docs/03 §9.3).
pub fn try_load_settings(path: &Path) -> Result<Settings, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Settings::default());
        }
        Err(error) => return Err(ConfigError::Io(error)),
    };

    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            backup_file(path, "bad");
            return Err(ConfigError::Json(error));
        }
    };

    let Some(object) = value.as_object() else {
        backup_file(path, "bad");
        return Err(ConfigError::Invalid(
            "the settings file must contain a JSON object".to_string(),
        ));
    };

    let version = match parse_version(object) {
        Ok(version) => version,
        Err(error) => {
            backup_file(path, "bad");
            return Err(error);
        }
    };
    if version > u64::from(CURRENT_VERSION) {
        backup_file(path, "unsupported");
        return Err(ConfigError::UnsupportedVersion {
            found: version,
            supported: u64::from(CURRENT_VERSION),
        });
    }

    // Unknown keys are dropped when the file is written back; log them first so
    // a typo or a newer version's key doesn't vanish silently.
    let mut needs_rewrite = !object.contains_key("version");
    for key in object.keys() {
        if !KNOWN_KEYS.contains(&key.as_str()) {
            tracing::warn!(
                "dropping unknown settings key '{key}' from {}",
                path.display()
            );
            needs_rewrite = true;
        }
    }
    for key in KNOWN_KEYS {
        if !object.contains_key(*key) {
            needs_rewrite = true;
        }
    }

    let mut settings: Settings = match serde_json::from_value(value) {
        Ok(settings) => settings,
        Err(error) => {
            backup_file(path, "bad");
            return Err(ConfigError::Json(error));
        }
    };
    if settings.version != CURRENT_VERSION {
        settings.version = CURRENT_VERSION;
        needs_rewrite = true;
    }
    // `language` is lenient: an unknown code is written back as `"system"`
    // while every other setting of the file is kept (docs/03 §9.3).
    let normalized_language = normalize_language(&settings.language);
    if settings.language != normalized_language {
        settings.language = normalized_language;
        needs_rewrite = true;
    }
    // The accent settings are lenient in the same way: an unknown mode or
    // colour falls back to its default without resetting anything else.
    let normalized_mode = normalize_accent_color_mode(&settings.accent_color_mode);
    if settings.accent_color_mode != normalized_mode {
        settings.accent_color_mode = normalized_mode;
        needs_rewrite = true;
    }
    let normalized_color = normalize_custom_accent_color(&settings.custom_accent_color);
    if settings.custom_accent_color != normalized_color {
        settings.custom_accent_color = normalized_color;
        needs_rewrite = true;
    }
    let rewrite_error = if needs_rewrite {
        save_settings(path, &settings).err()
    } else {
        None
    };
    if let Some(error) = rewrite_error {
        tracing::warn!(
            "failed to write the complete v1 settings to {}: {error}",
            path.display()
        );
    }

    Ok(settings)
}

/// Loads `path`, falling back to the default settings on any problem.
///
/// Bad files are backed up as `<path>.bad-<unix_secs>` and files from a newer
/// version as `<path>.unsupported-<unix_secs>` before this returns the defaults
/// (docs/09 U-16). See [`try_load_settings`] for the full rules.
pub fn load_settings(path: &Path) -> Settings {
    match try_load_settings(path) {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!(
                "failed to load settings from {}: {error}; using the default settings",
                path.display()
            );
            Settings::default()
        }
    }
}

/// Writes `settings` to `path` as pretty JSON, creating parent directories and
/// replacing the file atomically through `<path>.tmp`.
///
/// `std::fs::rename` replaces an existing file on Windows through
/// `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`, but if it is refused the existing
/// file is removed and the rename retried once.
pub fn save_settings(path: &Path, settings: &Settings) -> Result<(), ConfigError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        std::fs::create_dir_all(parent)?;
    }

    let json = serde_json::to_string_pretty(settings)?;
    let temp_path = appended_path(path, "tmp");
    if let Err(error) = std::fs::write(&temp_path, json) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(ConfigError::Io(error));
    }
    replace_file(&temp_path, path)
}

/// Loads `path`, writing the default settings when the file does not exist yet
/// (docs/03 §9.3: a first run writes the complete file).
pub fn load_or_init(path: &Path) -> Settings {
    if path.exists() {
        return load_settings(path);
    }

    let settings = Settings::default();
    if let Err(error) = save_settings(path, &settings) {
        tracing::warn!(
            "failed to write the default settings to {}: {error}",
            path.display()
        );
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::default_uuid;
    use crate::keycode::KeyCode;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A unique directory under the workspace target directory.
    fn temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "loop-core-config-{name}-{}-{nanos}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn defaults_match_the_document() {
        let settings = Settings::default();
        assert_eq!(settings.version, CURRENT_VERSION);
        assert_eq!(settings.trigger_key, BTreeSet::from([KeyCode::RightAlt]));
        assert!(settings.side_dependent_trigger_key);
        assert_eq!(settings.trigger_delay, 0.0);
        assert!(!settings.double_click_to_trigger);
        assert!(!settings.middle_click_triggers_loop);
        assert!(!settings.enable_trigger_delay_on_middle_click);
        assert!(settings.cycle_backwards_on_shift_pressed);

        assert_eq!(settings.keybinds.len(), 10);
        let keybind_ids: Vec<&str> = settings
            .keybinds
            .iter()
            .map(|keybind| keybind.config_id.as_deref().unwrap())
            .collect();
        assert_eq!(
            keybind_ids,
            vec![
                "maximize",
                "center",
                "top-cycle",
                "bottom-cycle",
                "right-cycle",
                "left-cycle",
                "top-left-quarter",
                "top-right-quarter",
                "bottom-right-quarter",
                "bottom-left-quarter",
            ]
        );
        assert_eq!(settings.keybinds[0].id, default_uuid(1));

        assert_eq!(settings.radial_menu_actions.len(), 9);
        assert_eq!(
            settings.radial_menu_actions[8].config_id.as_deref(),
            Some("maximize-macos-center")
        );
        assert_eq!(settings.radial_menu_actions[0].id, default_uuid(11));

        assert_eq!(settings.gestures.len(), 1);
        assert_eq!(settings.gestures[0].id, default_uuid(20));
        assert!(!settings.enable_gestures);

        assert!(settings.radial_menu_visibility);
        assert_eq!(settings.radial_menu_corner_radius, 50.0);
        assert_eq!(settings.radial_menu_thickness, 22.0);
        assert!(settings.preview_visibility);
        assert_eq!(settings.preview_padding, 10.0);
        assert_eq!(settings.preview_corner_radius, 10.0);
        assert_eq!(settings.preview_border_thickness, 4.0);
        assert!(settings.preview_use_window_corner_radius);
        assert_eq!(
            settings.preview_background_style,
            PreviewBackgroundStyle::System
        );
        assert!(!settings.preview_background_enable_blur);
        assert_eq!(settings.preview_background_accent_opacity, 0.1);
        assert_eq!(
            settings.preview_starting_position,
            PreviewStartingPosition::ActionCenter
        );

        assert!(!settings.launch_at_login);
        assert_eq!(
            settings.animation_configuration,
            AnimationConfiguration::Snappy
        );
        assert_eq!(settings.animation_configuration.code(), 2);
        assert!(!settings.window_snapping);
        assert!(!settings.restore_window_frame_on_drag);
        assert!(!settings.enable_padding);
        assert_eq!(settings.padding, PaddingConfiguration::ZERO);
        assert_eq!(settings.padding.window, 0.0);
        assert!(!settings.padding.configure_screen_padding);
        assert!(settings.use_screen_with_cursor);
        assert!(!settings.resize_window_under_cursor);
        assert!(settings.focus_window_on_resize);
        assert!(settings.animate_stashed_windows);
        assert_eq!(settings.stashed_window_visible_padding, 20.0);
        assert!(settings.shift_focus_when_stashed);
        assert!(!settings.cycle_mode_restart_enabled);

        assert!(!settings.animate_window_resizes);
        assert!(!settings.disable_cursor_interaction);
        assert!(!settings.ignore_fullscreen);
        assert!(!settings.hide_on_no_selection_for_keybinds);
        assert!(settings.haptic_feedback);
        assert!(!settings.enable_radial_menu_customization);
        assert_eq!(settings.size_increment, 20.0);
        assert_eq!(settings.screen_order, ScreenOrder::ZShaped);
        assert!(settings.excluded_apps.is_empty());

        assert!(settings.hide_on_no_selection_for_gestures);
        assert!(!settings.lock_radial_menu_to_center);
        assert!(!settings.start_hidden);
        assert!(!settings.hide_menu_bar_icon);
        assert!(!settings.move_cursor_with_window);
        assert_eq!(settings.padding_minimum_screen_size, 0.0);
        assert_eq!(settings.snap_threshold, 2.0);
        assert_eq!(settings.trigger_key_timeout, 0.0);
        assert_eq!(settings.gesture_titlebar_height, 50.0);
        assert!(settings.updates_enabled);
        assert!(!settings.automatically_update);
        assert!(!settings.include_development_versions);
        assert!(!settings.right_drag_gesture);
    }

    #[test]
    fn default_json_writes_every_v1_key() {
        let value = serde_json::to_value(Settings::default()).unwrap();
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), KNOWN_KEYS.len());

        let mut serialized: Vec<&str> = object.keys().map(String::as_str).collect();
        serialized.sort_unstable();
        let mut expected: Vec<&str> = KNOWN_KEYS.to_vec();
        expected.sort_unstable();
        assert_eq!(serialized, expected);

        assert_eq!(value["version"], 1);
        assert_eq!(value["triggerKey"], serde_json::json!(["RightAlt"]));
        assert_eq!(value["sideDependentTriggerKey"], true);
        assert_eq!(value["animationConfiguration"], 2);
        assert_eq!(value["screenOrder"], "zShaped");
        assert_eq!(value["previewBackgroundStyle"], "system");
        assert_eq!(value["previewStartingPosition"], "actionCenter");
        assert_eq!(value["padding"]["configureScreenPadding"], false);
        assert_eq!(value["triggerDelay"], 0.0);
        assert_eq!(value["excludedApps"], serde_json::json!([]));
        assert_eq!(value["rightDragGesture"], false);
        assert_eq!(value["keybinds"].as_array().unwrap().len(), 10);
        assert_eq!(value["radialMenuActions"].as_array().unwrap().len(), 9);
        assert_eq!(value["gestures"].as_array().unwrap().len(), 1);
        assert_eq!(value["gestures"][0]["fingerCount"], 2);
        assert_eq!(value["gestures"][0]["kind"], "radialMenu");
        assert_eq!(
            value["gestures"][0]["action"],
            serde_json::json!({"type": "radialMenuActions"})
        );
        assert_eq!(value["gestures"][0]["activationZone"], "titlebar");
        assert_eq!(value["keybinds"][0]["configID"], "maximize");
        assert_eq!(value["keybinds"][0]["keys"], serde_json::json!(["Space"]));
        assert_eq!(
            value["keybinds"][0]["target"]["action"]["id"],
            "00000000-0000-4000-8000-000000000001"
        );
    }

    #[test]
    fn default_settings_round_trip_through_json() {
        let settings = Settings::default();
        let json = serde_json::to_string_pretty(&settings).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, settings);
    }

    #[test]
    fn animation_configuration_codes() {
        assert_eq!(
            AnimationConfiguration::default(),
            AnimationConfiguration::Snappy
        );
        for (index, configuration) in AnimationConfiguration::ALL.iter().enumerate() {
            assert_eq!(configuration.code(), index as i32);
            assert_eq!(
                AnimationConfiguration::from_code(index as i32),
                Some(*configuration)
            );
            let json = serde_json::to_string(configuration).unwrap();
            assert_eq!(json, index.to_string());
            let back: AnimationConfiguration = serde_json::from_str(&json).unwrap();
            assert_eq!(back, *configuration);
        }
        assert_eq!(AnimationConfiguration::from_code(5), None);
        assert_eq!(AnimationConfiguration::from_code(-1), None);
        assert!(serde_json::from_str::<AnimationConfiguration>("5").is_err());
        assert!(serde_json::from_str::<AnimationConfiguration>("\"snappy\"").is_err());
        assert_eq!(AnimationConfiguration::Snappy.display_name(), "Snappy");
    }

    #[test]
    fn enum_json_strings() {
        assert_eq!(
            serde_json::to_string(&PreviewBackgroundStyle::Custom).unwrap(),
            "\"custom\""
        );
        assert_eq!(
            serde_json::to_string(&PreviewStartingPosition::RadialMenu).unwrap(),
            "\"radialMenu\""
        );
        assert_eq!(
            serde_json::to_string(&PreviewStartingPosition::ScreenCenter).unwrap(),
            "\"screenCenter\""
        );
        assert_eq!(
            serde_json::to_string(&ScreenOrder::Clockwise).unwrap(),
            "\"clockwise\""
        );
        assert_eq!(ScreenOrder::default(), ScreenOrder::ZShaped);
        assert_eq!(ScreenOrder::ZShaped.display_name(), "Z-shaped");
        assert_eq!(
            PreviewBackgroundStyle::default(),
            PreviewBackgroundStyle::System
        );
        assert_eq!(
            PreviewStartingPosition::default(),
            PreviewStartingPosition::ActionCenter
        );
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = temp_dir("round-trip");
        let path = dir.join("settings.json");

        let settings = Settings {
            trigger_key: BTreeSet::from([KeyCode::F24]),
            side_dependent_trigger_key: false,
            trigger_delay: 0.25,
            animation_configuration: AnimationConfiguration::Instant,
            screen_order: ScreenOrder::Clockwise,
            preview_background_style: PreviewBackgroundStyle::Custom,
            preview_starting_position: PreviewStartingPosition::ScreenCenter,
            padding: PaddingConfiguration {
                window: 12.0,
                configure_screen_padding: true,
                ..PaddingConfiguration::ZERO
            },
            excluded_apps: vec!["c:\\windows\\system32\\notepad.exe".to_string()],
            enable_gestures: true,
            ..Settings::default()
        };

        save_settings(&path, &settings).unwrap();
        assert_eq!(file_names(&dir), vec!["settings.json".to_string()]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"version\": 1"));
        assert!(text.contains("\"triggerKey\""));

        assert_eq!(try_load_settings(&path).unwrap(), settings);
        assert_eq!(load_settings(&path), settings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_creates_parent_directories() {
        let dir = temp_dir("nested");
        let path = dir.join("a").join("b").join("settings.json");
        save_settings(&path, &Settings::default()).unwrap();
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_yields_defaults() {
        let dir = temp_dir("missing");
        let path = dir.join("settings.json");
        assert_eq!(load_settings(&path), Settings::default());
        assert_eq!(try_load_settings(&path).unwrap(), Settings::default());
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_or_init_writes_the_complete_default_file() {
        let dir = temp_dir("init");
        let path = dir.join("settings.json");
        assert!(!path.exists());

        let settings = load_or_init(&path);
        assert_eq!(settings, Settings::default());
        assert!(path.exists());

        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value.as_object().unwrap().len(), KNOWN_KEYS.len());
        assert_eq!(value["version"], 1);

        // An existing file is loaded instead of rewritten.
        let custom = Settings {
            window_snapping: true,
            ..Settings::default()
        };
        save_settings(&path, &custom).unwrap();
        assert_eq!(load_or_init(&path), custom);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_right_drag_gesture_reads_false() {
        // P2 key (`docs/09` U-04): a v1 file written before M6-6 has no
        // `rightDragGesture`; it loads as `false` and is written back.
        let dir = temp_dir("right-drag-default");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"triggerDelay": 1.0}"#).unwrap();

        let settings = try_load_settings(&path).unwrap();
        assert!(!settings.right_drag_gesture);
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["rightDragGesture"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn partial_file_fills_defaults_and_writes_them_back() {
        let dir = temp_dir("partial");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"triggerDelay": 5.0}"#).unwrap();

        let settings = load_settings(&path);
        assert_eq!(settings.trigger_delay, 5.0);
        assert_eq!(settings.trigger_key, BTreeSet::from([KeyCode::RightAlt]));
        assert_eq!(settings.version, CURRENT_VERSION);
        assert_eq!(settings.keybinds.len(), 10);

        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), KNOWN_KEYS.len());
        assert_eq!(value["version"], 1);
        assert_eq!(value["triggerDelay"], 5.0);
        assert_eq!(value["triggerKey"], serde_json::json!(["RightAlt"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_version_is_read_as_v1() {
        let dir = temp_dir("no-version");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"windowSnapping": true}"#).unwrap();

        let settings = load_settings(&path);
        assert!(settings.window_snapping);
        assert_eq!(settings.version, CURRENT_VERSION);

        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["windowSnapping"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_zero_is_read_as_v1() {
        let dir = temp_dir("version-zero");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"version": 0, "startHidden": true}"#).unwrap();

        let settings = load_settings(&path);
        assert!(settings.start_hidden);
        assert_eq!(settings.version, CURRENT_VERSION);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn newer_version_is_backed_up_and_defaults_are_used() {
        let dir = temp_dir("unsupported");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"version": 2, "windowSnapping": true}"#).unwrap();

        let settings = load_settings(&path);
        assert_eq!(settings, Settings::default());
        assert!(!settings.window_snapping);
        assert!(!path.exists());

        let names = file_names(&dir);
        assert_eq!(names.len(), 1);
        assert!(
            names[0].starts_with("settings.json.unsupported-"),
            "{:?}",
            names
        );
        // `load_or_init` then writes a fresh default file.
        assert_eq!(load_or_init(&path), Settings::default());
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_json_is_backed_up_and_defaults_are_used() {
        let dir = temp_dir("bad-json");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();

        assert_eq!(load_settings(&path), Settings::default());
        assert!(!path.exists());
        let names = file_names(&dir);
        assert_eq!(names.len(), 1);
        assert!(names[0].starts_with("settings.json.bad-"), "{:?}", names);
        assert!(try_load_settings(&path).is_ok()); // missing file => defaults
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_object_json_is_backed_up() {
        let dir = temp_dir("not-object");
        let path = dir.join("settings.json");
        std::fs::write(&path, "[1, 2, 3]").unwrap();

        assert!(matches!(
            try_load_settings(&path),
            Err(ConfigError::Invalid(_))
        ));
        let names = file_names(&dir);
        assert!(names[0].starts_with("settings.json.bad-"), "{:?}", names);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_value_shape_is_backed_up() {
        let dir = temp_dir("bad-shape");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"version": 1, "animationConfiguration": 9}"#).unwrap();

        assert!(matches!(
            try_load_settings(&path),
            Err(ConfigError::Json(_))
        ));
        assert_eq!(load_settings(&path), Settings::default());
        let names = file_names(&dir);
        assert!(names[0].starts_with("settings.json.bad-"), "{:?}", names);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_keys_are_dropped_and_the_file_rewritten() {
        let dir = temp_dir("unknown-keys");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"version": 1, "bogusKey": 42, "triggerDelay": 1.5}"#,
        )
        .unwrap();

        let settings = load_settings(&path);
        assert_eq!(settings.trigger_delay, 1.5);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("bogusKey"), "{text}");
        assert!(text.contains("\"triggerKey\""));
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value.as_object().unwrap().len(), KNOWN_KEYS.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn complete_v1_file_is_not_rewritten() {
        let dir = temp_dir("complete");
        let path = dir.join("settings.json");
        let settings = Settings {
            trigger_key: BTreeSet::from([KeyCode::F24]),
            ..Settings::default()
        };
        save_settings(&path, &settings).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        assert!(try_load_settings(&path).is_ok());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trigger_configuration_reflects_settings() {
        let settings = Settings::default();
        let trigger = settings.trigger_configuration();
        assert_eq!(trigger.keys, BTreeSet::from([KeyCode::RightAlt]));
        assert!(trigger.is_side_dependent);
        // Every default keybind is matchable with the default trigger.
        for keybind in &settings.keybinds {
            assert!(keybind.is_matchable(&trigger.keys, trigger.is_side_dependent));
        }

        let settings = Settings {
            trigger_key: BTreeSet::from([KeyCode::LeftShift, KeyCode::RightShift]),
            side_dependent_trigger_key: false,
            ..Settings::default()
        };
        let trigger = settings.trigger_configuration();
        assert_eq!(
            trigger.normalized_keys(),
            BTreeSet::from([KeyCode::LeftShift])
        );
    }

    #[test]
    fn radial_menu_actions_display_follows_customization() {
        let defaults = default_radial_menu_actions();
        let settings = Settings::default();
        assert_eq!(settings.radial_menu_actions_display(), defaults);

        let custom = vec![settings.radial_menu_actions[0].clone()];
        // Customization is still disabled, so the built-in menu is shown.
        let saved = Settings {
            radial_menu_actions: custom.clone(),
            ..Settings::default()
        };
        assert_eq!(saved.radial_menu_actions_display(), defaults);

        let enabled = Settings {
            radial_menu_actions: custom.clone(),
            enable_radial_menu_customization: true,
            ..Settings::default()
        };
        assert_eq!(enabled.radial_menu_actions_display(), custom);

        // An empty saved menu falls back to the built-in one.
        let empty = Settings {
            radial_menu_actions: Vec::new(),
            enable_radial_menu_customization: true,
            ..Settings::default()
        };
        assert_eq!(empty.radial_menu_actions_display(), defaults);
    }

    #[test]
    fn link_resolver_uses_saved_slots_for_links() {
        // Customization off: Loop shows the built-in menu but links still
        // resolve against the saved slots.
        let settings = Settings {
            radial_menu_actions: vec![RadialMenuBinding::new(
                default_uuid(80),
                Some("only-slot".into()),
                crate::action::BindingTarget::Action {
                    action: crate::action::WindowAction::new(
                        crate::direction::WindowDirection::Maximize,
                    ),
                },
            )],
            ..Settings::default()
        };
        let resolver = settings.link_resolver();
        assert_eq!(resolver.keybinds.len(), 10);
        assert_eq!(resolver.gestures.len(), 1);
        assert_eq!(resolver.radial_menu_actions, default_radial_menu_actions());
        assert_eq!(resolver.saved_radial_menu_actions.len(), 1);
        assert_eq!(
            resolver
                .identity_of(crate::action::BindingLinkKind::RadialMenu, "only-slot")
                .map(|identity| identity.id),
            Some(default_uuid(80))
        );
    }

    // ----- multi-language (`language`) ------------------------------------

    #[test]
    fn language_defaults_to_system_and_round_trips() {
        assert_eq!(Settings::default().language, "system");
        let value = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(value["language"], "system");

        let dir = temp_dir("language-round-trip");
        let path = dir.join("settings.json");
        let settings = Settings {
            language: "zh-Hans".to_string(),
            ..Settings::default()
        };
        save_settings(&path, &settings).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"language\": \"zh-Hans\""), "{text}");
        assert_eq!(load_settings(&path).language, "zh-Hans");
        assert_eq!(try_load_settings(&path).unwrap(), settings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_language_code_normalizes_to_its_canonical_spelling() {
        assert_eq!(LANGUAGE_CODES.len(), 15);
        assert_eq!(LANGUAGE_CODES[0], "system");
        for code in LANGUAGE_CODES {
            assert_eq!(normalize_language(code), *code);
        }
        assert_eq!(normalize_language("  ZH-HANS "), "zh-Hans");
        assert_eq!(normalize_language("nl-be"), "nl-BE");
        assert_eq!(normalize_language("pt-br"), "pt-BR");
        // Unknown codes fall back to `system`.
        assert_eq!(normalize_language("klingon"), "system");
        assert_eq!(normalize_language(""), "system");
    }

    #[test]
    fn unknown_language_is_normalized_without_resetting_the_config() {
        let dir = temp_dir("language-unknown");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"version": 1, "language": "tlh", "triggerDelay": 1.25}"#,
        )
        .unwrap();

        let settings = load_settings(&path);
        // The rest of the file survives; only `language` becomes `system`.
        assert_eq!(settings.trigger_delay, 1.25);
        assert_eq!(settings.language, "system");
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["language"], "system");
        assert_eq!(value["triggerDelay"], 1.25);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_string_language_reads_as_system() {
        let dir = temp_dir("language-type");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"version": 1, "language": 42, "windowSnapping": true}"#,
        )
        .unwrap();

        let settings = load_settings(&path);
        assert_eq!(settings.language, "system");
        assert!(settings.window_snapping);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_language_reads_as_system_and_is_written_back() {
        let dir = temp_dir("language-missing");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"version": 1, "triggerDelay": 2.0}"#).unwrap();

        let settings = load_settings(&path);
        assert_eq!(settings.language, "system");
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["language"], "system");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ----- accent colour (`accentColorMode`, `customAccentColor`) ----------

    #[test]
    fn accent_color_defaults_and_round_trips() {
        let settings = Settings::default();
        assert_eq!(settings.accent_color_mode, "system");
        assert_eq!(settings.custom_accent_color, "purple");
        let value = serde_json::to_value(&settings).unwrap();
        assert_eq!(value["accentColorMode"], "system");
        assert_eq!(value["customAccentColor"], "purple");

        let dir = temp_dir("accent-round-trip");
        let path = dir.join("settings.json");
        let settings = Settings {
            accent_color_mode: "custom".to_string(),
            custom_accent_color: "blue".to_string(),
            ..Settings::default()
        };
        save_settings(&path, &settings).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"accentColorMode\": \"custom\""), "{text}");
        assert!(text.contains("\"customAccentColor\": \"blue\""), "{text}");
        assert_eq!(load_settings(&path), settings);
        assert_eq!(try_load_settings(&path).unwrap(), settings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn accent_color_values_normalize_to_their_canonical_spelling() {
        assert_eq!(ACCENT_COLOR_MODES, &["system", "custom"]);
        assert_eq!(
            CUSTOM_ACCENT_COLORS,
            &["red", "orange", "yellow", "green", "cyan", "blue", "purple"]
        );
        for mode in ACCENT_COLOR_MODES {
            assert_eq!(normalize_accent_color_mode(mode), *mode);
        }
        for color in CUSTOM_ACCENT_COLORS {
            assert_eq!(normalize_custom_accent_color(color), *color);
        }
        assert_eq!(normalize_accent_color_mode("  CUSTOM "), "custom");
        assert_eq!(normalize_custom_accent_color(" Blue "), "blue");
        // Unknown values fall back to the defaults.
        assert_eq!(normalize_accent_color_mode("rainbow"), "system");
        assert_eq!(normalize_accent_color_mode(""), "system");
        assert_eq!(normalize_custom_accent_color("magenta"), "purple");
        assert_eq!(normalize_custom_accent_color(""), "purple");
    }

    #[test]
    fn unknown_accent_settings_are_normalized_without_resetting_the_config() {
        let dir = temp_dir("accent-unknown");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"version": 1, "accentColorMode": "rainbow", "customAccentColor": "magenta", "triggerDelay": 1.25}"#,
        )
        .unwrap();

        let settings = load_settings(&path);
        assert_eq!(settings.trigger_delay, 1.25);
        assert_eq!(settings.accent_color_mode, "system");
        assert_eq!(settings.custom_accent_color, "purple");
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["accentColorMode"], "system");
        assert_eq!(value["customAccentColor"], "purple");
        assert_eq!(value["triggerDelay"], 1.25);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_string_accent_settings_read_as_defaults() {
        let dir = temp_dir("accent-type");
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"version": 1, "accentColorMode": 42, "customAccentColor": true, "windowSnapping": true}"#,
        )
        .unwrap();

        let settings = load_settings(&path);
        assert_eq!(settings.accent_color_mode, "system");
        assert_eq!(settings.custom_accent_color, "purple");
        assert!(settings.window_snapping);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_accent_settings_read_as_defaults_and_are_written_back() {
        let dir = temp_dir("accent-missing");
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"version": 1, "triggerDelay": 2.0}"#).unwrap();

        let settings = load_settings(&path);
        assert_eq!(settings.accent_color_mode, "system");
        assert_eq!(settings.custom_accent_color, "purple");
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["accentColorMode"], "system");
        assert_eq!(value["customAccentColor"], "purple");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_accent_palette_values_are_opaque_and_match_the_design() {
        assert_eq!(custom_accent_argb("red", false), 0xFFE5_484D);
        assert_eq!(custom_accent_argb("orange", false), 0xFFF7_6B15);
        assert_eq!(custom_accent_argb("yellow", false), 0xFFEA_B308);
        assert_eq!(custom_accent_argb("green", false), 0xFF30_A46C);
        assert_eq!(custom_accent_argb("cyan", false), 0xFF12_A594);
        assert_eq!(custom_accent_argb("blue", false), 0xFF3B_82F6);
        assert_eq!(custom_accent_argb("purple", true), 0xFFB6_5CEB);
        assert_eq!(custom_accent_argb("purple", false), 0xFF8B_35BD);

        for color in CUSTOM_ACCENT_COLORS {
            for dark in [true, false] {
                let argb = custom_accent_argb(color, dark);
                assert_eq!(argb >> 24, 0xFF, "{color} must be opaque");
                assert_ne!(argb & 0x00FF_FFFF, 0, "{color} must not be black");
                if *color != "purple" {
                    // The other six colours are the same in dark and light.
                    assert_eq!(argb, custom_accent_argb(color, !dark), "{color}");
                }
            }
        }
        // Unknown IDs fall back to purple, with the matching mode variant.
        assert_eq!(
            custom_accent_argb("magenta", true),
            custom_accent_argb("purple", true)
        );
        assert_eq!(
            custom_accent_argb("magenta", false),
            custom_accent_argb("purple", false)
        );
        assert_eq!(
            custom_accent_argb(" BLUE ", true),
            custom_accent_argb("blue", true)
        );
    }
}
