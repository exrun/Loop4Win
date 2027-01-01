//! The eight settings tabs (docs/09 U-12) and the widgets they share.

pub mod about;
pub mod advanced;
pub mod behavior;
pub mod excluded;
pub mod gestures;
pub mod keybinds;
pub mod preview;
pub mod radial;

use crate::settings::session::Session;
use crate::settings::theme;
use crate::settings::warnings::WarningSet;
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, StrokeKind};
use loop_core::config::Settings;
use loop_core::padding::PaddingConfiguration;

// The shared rows (and the sidebar's widgets) live in `widgets`; they are
// re-exported here so the tabs, the dialogs and the tests keep one path.
pub use crate::settings::widgets::{combo_row, slider, warning_line};

/// The tab titles, in the order docs/09 U-12 lists them.
pub const TAB_TITLES: [&str; 8] = [
    "Radial Menu",
    "Preview",
    "Behavior",
    "Keybinds",
    "Gestures",
    "Advanced",
    "Excluded Apps",
    "About",
];

/// The red used for conflicts and errors.
pub const WARNING_COLOR: Color32 = Color32::from_rgb(0xD9, 0x3B, 0x3B);

/// The tabs in sidebar order: every tab appears exactly once, top to bottom,
/// with `About` last.
pub const SIDEBAR_TABS: [Tab; 8] = Tab::ALL;

/// Reference height of the padding diagram in points.
const DIAGRAM_REFERENCE: f32 = 400.0;

/// One settings tab.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Tab {
    /// Radial menu appearance and slots.
    RadialMenu,
    /// Preview window appearance.
    Preview,
    /// Behaviour switches and padding.
    Behavior,
    /// Trigger key and keybinds.
    Keybinds,
    /// Trackpad gesture list.
    Gestures,
    /// Advanced switches.
    Advanced,
    /// Excluded applications.
    ExcludedApps,
    /// Version, licence and reset.
    About,
}

impl Tab {
    /// Every tab, in sidebar order.
    pub const ALL: [Tab; 8] = [
        Self::RadialMenu,
        Self::Preview,
        Self::Behavior,
        Self::Keybinds,
        Self::Gestures,
        Self::Advanced,
        Self::ExcludedApps,
        Self::About,
    ];

    /// The title shown in the sidebar and as the page heading.
    pub fn title(self) -> &'static str {
        match self {
            Self::RadialMenu => "Radial Menu",
            Self::Preview => "Preview",
            Self::Behavior => "Behavior",
            Self::Keybinds => "Keybinds",
            Self::Gestures => "Gestures",
            Self::Advanced => "Advanced",
            Self::ExcludedApps => "Excluded Apps",
            Self::About => "About",
        }
    }

    /// A stable key, stored in `ui-state.json`.
    pub fn key(self) -> &'static str {
        match self {
            Self::RadialMenu => "radial-menu",
            Self::Preview => "preview",
            Self::Behavior => "behavior",
            Self::Keybinds => "keybinds",
            Self::Gestures => "gestures",
            Self::Advanced => "advanced",
            Self::ExcludedApps => "excluded-apps",
            Self::About => "about",
        }
    }

    /// The tab for a stored key, if it is one this build knows.
    pub fn from_key(key: &str) -> Option<Tab> {
        Self::ALL.into_iter().find(|tab| tab.key() == key)
    }

    /// Position in the sidebar.
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|tab| *tab == self)
            .unwrap_or_default()
    }
}

/// What every tab needs to draw itself.
pub struct TabContext<'a> {
    /// The settings being edited; any change sets `changed`.
    pub settings: &'a mut Settings,
    /// The warnings for `settings`, computed before the tab was drawn.
    pub warnings: &'a WarningSet,
    /// The transient window state.
    pub session: &'a mut Session,
    /// Path of `settings.json`, shown on the About tab.
    pub config_path: &'a std::path::Path,
    /// Set when the tab changed `settings`.
    pub changed: bool,
}

impl TabContext<'_> {
    /// Records that `settings` changed and must be saved.
    pub fn mark_changed(&mut self) {
        self.changed = true;
    }
}

/// Draws the page of `tab`.
pub fn ui(ui: &mut egui::Ui, tab: Tab, cx: &mut TabContext<'_>) {
    match tab {
        Tab::RadialMenu => radial::ui(ui, cx),
        Tab::Preview => preview::ui(ui, cx),
        Tab::Behavior => behavior::ui(ui, cx),
        Tab::Keybinds => keybinds::ui(ui, cx),
        Tab::Gestures => gestures::ui(ui, cx),
        Tab::Advanced => advanced::ui(ui, cx),
        Tab::ExcludedApps => excluded::ui(ui, cx),
        Tab::About => about::ui(ui, cx),
    }
}

/// The window rectangle inside `area` with screen padding and window gaps
/// applied, scaled from points to pixels with `scale`.
pub fn padded_window_rect(area: Rect, padding: &PaddingConfiguration, scale: f32) -> Rect {
    let half_window = (padding.window / 2.0) as f32;
    let left = (padding.left as f32 + half_window) * scale;
    let right = (padding.right as f32 + half_window) * scale;
    let top = ((padding.top + padding.external_bar) as f32 + half_window) * scale;
    let bottom = (padding.bottom as f32 + half_window) * scale;
    let min = Pos2::new(area.min.x + left, area.min.y + top);
    let max = Pos2::new(
        (area.max.x - right).max(min.x + 1.0),
        (area.max.y - bottom).max(min.y + 1.0),
    );
    Rect::from_min_max(min, max)
}

/// Draws the screen / padding / window diagram (docs/05 §9.4 `PaddingPreview`).
pub fn padding_diagram(ui: &mut egui::Ui, padding: &PaddingConfiguration, enabled: bool) {
    let size = egui::vec2(ui.available_width().clamp(200.0, 360.0), 180.0);
    let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(area);
    let light = !ui.visuals().dark_mode;
    let accent = ui.visuals().hyperlink_color;
    let outer = area.shrink(2.0);
    let radius = egui::CornerRadius::same(8);
    painter.rect_filled(outer, radius, theme::extreme_bg(light));
    painter.rect_stroke(
        outer,
        radius,
        Stroke::new(1.0_f32, theme::card_stroke(light)),
        StrokeKind::Inside,
    );

    let scale = outer.width().min(outer.height()) / DIAGRAM_REFERENCE;
    let window = padded_window_rect(outer, padding, scale);
    let fill = if enabled {
        theme::accent_tint(accent, 0.28)
    } else {
        theme::control_bg(light)
    };
    let window_radius = egui::CornerRadius::same(9);
    painter.rect_filled(window, window_radius, fill);
    painter.rect_stroke(
        window,
        window_radius,
        Stroke::new(
            2.0_f32,
            if enabled {
                accent
            } else {
                theme::muted_text(light)
            },
        ),
        StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidebar_lists_exactly_the_eight_tabs_of_u_12() {
        assert_eq!(Tab::ALL.len(), 8);
        assert_eq!(
            TAB_TITLES.to_vec(),
            vec![
                "Radial Menu",
                "Preview",
                "Behavior",
                "Keybinds",
                "Gestures",
                "Advanced",
                "Excluded Apps",
                "About",
            ]
        );
        let titles: Vec<&str> = Tab::ALL.iter().map(|tab| tab.title()).collect();
        assert_eq!(titles, TAB_TITLES.to_vec());
        // Icon and Accent Color are not ported (docs/09 W-25).
        assert!(!titles.iter().any(|title| title.contains("Icon")));
        assert!(!titles.iter().any(|title| title.contains("Accent")));
    }

    #[test]
    fn tab_keys_are_unique_and_round_trip() {
        let mut keys: Vec<&str> = Tab::ALL.iter().map(|tab| tab.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 8);
        for tab in Tab::ALL {
            assert_eq!(Tab::from_key(tab.key()), Some(tab));
            assert_eq!(Tab::ALL[tab.index()], tab);
        }
        assert_eq!(Tab::from_key("icon"), None);
        assert_eq!(Tab::from_key(""), None);
    }

    #[test]
    fn the_sidebar_lists_every_tab_once_in_tab_order() {
        assert_eq!(SIDEBAR_TABS, Tab::ALL);
        let mut seen: Vec<Tab> = Vec::new();
        for tab in SIDEBAR_TABS {
            assert!(!seen.contains(&tab), "{tab:?} is listed twice");
            seen.push(tab);
        }
        assert_eq!(seen.len(), Tab::ALL.len());
        // The sidebar order follows `Tab::ALL` (and the stable keys/titles).
        let keys: Vec<&str> = SIDEBAR_TABS.iter().map(|tab| tab.key()).collect();
        assert_eq!(
            keys,
            vec![
                "radial-menu",
                "preview",
                "behavior",
                "keybinds",
                "gestures",
                "advanced",
                "excluded-apps",
                "about",
            ]
        );
        // About is the last tab and stays reachable at the bottom.
        assert_eq!(SIDEBAR_TABS[SIDEBAR_TABS.len() - 1], Tab::About);
    }

    #[test]
    fn padding_diagram_rect_follows_the_padding_values() {
        let area = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(400.0, 300.0));
        let zero = PaddingConfiguration::ZERO;
        assert_eq!(padded_window_rect(area, &zero, 1.0), area);

        let padded = PaddingConfiguration {
            left: 20.0,
            right: 10.0,
            top: 10.0,
            bottom: 30.0,
            external_bar: 5.0,
            window: 0.0,
            configure_screen_padding: true,
        };
        let rect = padded_window_rect(area, &padded, 1.0);
        assert_eq!(rect.min.x, 20.0);
        assert_eq!(rect.max.x, 390.0);
        // The external bar is part of the top padding (`totalTopPadding`).
        assert_eq!(rect.min.y, 15.0);
        assert_eq!(rect.max.y, 270.0);

        // Window gaps shrink the window on every side by half.
        let gaps = PaddingConfiguration {
            window: 40.0,
            ..PaddingConfiguration::ZERO
        };
        let rect = padded_window_rect(area, &gaps, 1.0);
        assert_eq!(rect.min.x, 20.0);
        assert_eq!(rect.max.x, 380.0);
        assert_eq!(rect.max.y, 280.0);

        // Huge padding never collapses the window to nothing.
        let huge = PaddingConfiguration {
            left: 900.0,
            top: 900.0,
            ..PaddingConfiguration::ZERO
        };
        let rect = padded_window_rect(area, &huge, 1.0);
        assert!(rect.width() >= 1.0);
        assert!(rect.height() >= 1.0);
    }
}
