//! Remembered settings-window layout (`%APPDATA%\Loop4Win\ui-state.json`,
//! docs/09 U-12 / U-20).
//!
//! The file is read once when the window opens and written back through a temp
//! file while the window is resized and when it closes. Every failure (missing
//! `APPDATA`, unreadable JSON, read-only disk) falls back to the default
//! layout and never stops the settings window from opening. A pre-U-20
//! `%LOCALAPPDATA%\Loop4Win\ui-state.json` is copied over once when the new file
//! does not exist yet.

use eframe::egui::Rect;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Default window size in logical points.
pub const DEFAULT_SIZE: [f32; 2] = [980.0, 660.0];
/// Smallest size the window remembers; also the eframe `min_inner_size`.
pub const MIN_SIZE: [f32; 2] = [780.0, 520.0];
/// Largest size accepted from the file (protects against a damaged value).
pub const MAX_SIZE: f32 = 8000.0;
/// Smallest interval between two writes while the user drags the window.
pub const WRITE_INTERVAL: Duration = Duration::from_millis(750);

/// The remembered window rectangle.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowBounds {
    /// Inner width in logical points.
    pub width: f32,
    /// Inner height in logical points.
    pub height: f32,
    /// Outer x position; `None` lets Windows place the window.
    pub x: Option<f32>,
    /// Outer y position; `None` lets Windows place the window.
    pub y: Option<f32>,
}

impl Default for WindowBounds {
    fn default() -> Self {
        Self {
            width: DEFAULT_SIZE[0],
            height: DEFAULT_SIZE[1],
            x: None,
            y: None,
        }
    }
}

impl WindowBounds {
    /// Clamps the size to sane values and drops non-finite positions read from a
    /// damaged file.
    pub fn clamped(self) -> Self {
        let width = if self.width.is_finite() {
            self.width.clamp(MIN_SIZE[0], MAX_SIZE)
        } else {
            DEFAULT_SIZE[0]
        };
        let height = if self.height.is_finite() {
            self.height.clamp(MIN_SIZE[1], MAX_SIZE)
        } else {
            DEFAULT_SIZE[1]
        };
        let finite = |value: Option<f32>| value.filter(|value| value.is_finite());
        Self {
            width,
            height,
            x: finite(self.x),
            y: finite(self.y),
        }
    }

    /// The bounds of a visible egui window (viewport `outer_rect`).
    pub fn from_rect(rect: Rect) -> Self {
        Self {
            width: rect.width(),
            height: rect.height(),
            x: Some(rect.min.x),
            y: Some(rect.min.y),
        }
        .clamped()
    }

    /// Top-left corner to restore, when the file remembered one.
    pub fn position(self) -> Option<[f32; 2]> {
        match (self.x, self.y) {
            (Some(x), Some(y)) => Some([x, y]),
            _ => None,
        }
    }
}

/// Everything the settings window remembers between runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiState {
    /// Window size and position.
    pub window: WindowBounds,
    /// Key of the tab that was open (`Tab::key`); empty means the first tab.
    pub tab: String,
}

/// `%APPDATA%\Loop4Win\ui-state.json`; `None` when `APPDATA` is unset.
pub fn ui_state_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    if base.is_empty() {
        return None;
    }
    let path = crate::paths::data_root().join("ui-state.json");
    let legacy_base = std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    migrate_legacy_ui_state(&path, legacy_base.as_deref());
    Some(path)
}

/// Copies the old `%LOCALAPPDATA%\Loop4Win\ui-state.json` into the unified
/// `%APPDATA%\Loop4Win` root when the new file does not exist yet. Best effort.
fn migrate_legacy_ui_state(new_path: &Path, local_appdata: Option<&Path>) {
    if new_path.exists() {
        return;
    }
    let Some(base) = local_appdata else {
        return;
    };
    let legacy = base.join("Loop").join("ui-state.json");
    if !legacy.is_file() {
        return;
    }
    if let Some(parent) = new_path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        tracing::debug!(
            "could not create {} for the ui-state migration: {error}",
            parent.display()
        );
        return;
    }
    if let Err(error) = std::fs::copy(&legacy, new_path) {
        tracing::debug!(
            "could not migrate {} to {}: {error}",
            legacy.display(),
            new_path.display()
        );
    }
}

/// Reads the remembered layout; a missing or damaged file yields the defaults.
pub fn load_ui_state(path: &Path) -> UiState {
    let Ok(text) = std::fs::read_to_string(path) else {
        return UiState::default();
    };
    match serde_json::from_str::<UiState>(&text) {
        Ok(mut state) => {
            state.window = state.window.clamped();
            state
        }
        Err(error) => {
            tracing::debug!(
                "ignoring unreadable settings layout {}: {error}",
                path.display()
            );
            UiState::default()
        }
    }
}

/// Writes `state` through `<path>.tmp` and renames it into place.
pub fn save_ui_state(path: &Path, state: &UiState) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
    let mut temp_name = path.as_os_str().to_os_string();
    temp_name.push(".tmp");
    let temp = PathBuf::from(temp_name);
    std::fs::write(&temp, json)?;
    match std::fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            if !path.exists() {
                let _ = std::fs::remove_file(&temp);
                return Err(error);
            }
            std::fs::remove_file(path)?;
            if let Err(retry) = std::fs::rename(&temp, path) {
                let _ = std::fs::remove_file(&temp);
                return Err(retry);
            }
            Ok(())
        }
    }
}

/// Keeps the layout in memory and writes it at most once per [`WRITE_INTERVAL`].
#[derive(Debug)]
pub struct UiStateStore {
    path: Option<PathBuf>,
    state: UiState,
    dirty: bool,
    last_write: Option<Instant>,
}

impl UiStateStore {
    /// Loads `path` (or starts from the defaults when there is no path).
    pub fn load(path: Option<PathBuf>) -> Self {
        let state = path.as_deref().map(load_ui_state).unwrap_or_default();
        Self {
            path,
            state,
            dirty: false,
            last_write: None,
        }
    }

    /// The current layout.
    pub fn state(&self) -> &UiState {
        &self.state
    }

    /// The current layout, for the tab selection.
    pub fn state_mut(&mut self) -> &mut UiState {
        &mut self.state
    }

    /// Remembers the selected tab.
    pub fn set_tab(&mut self, key: &str) {
        if self.state.tab != key {
            key.clone_into(&mut self.state.tab);
            self.dirty = true;
        }
    }

    /// Remembers the window bounds reported by the viewport.
    pub fn observe(&mut self, bounds: WindowBounds) {
        if self.state.window != bounds {
            self.state.window = bounds;
            self.dirty = true;
        }
    }

    /// Writes the layout when it changed and either `force` is set (closing) or
    /// the throttle interval elapsed. Returns whether a write happened.
    pub fn flush(&mut self, force: bool, now: Instant) -> bool {
        if !self.dirty {
            return false;
        }
        let due = force
            || self
                .last_write
                .is_none_or(|last| now.duration_since(last) >= WRITE_INTERVAL);
        if !due {
            return false;
        }
        self.dirty = false;
        let Some(path) = self.path.as_deref() else {
            // No path (`APPDATA` unset): memory only.
            return false;
        };
        match save_ui_state(path, &self.state) {
            Ok(()) => {
                self.last_write = Some(now);
                true
            }
            Err(error) => {
                tracing::warn!(
                    "failed to remember the settings window layout in {}: {error}",
                    path.display()
                );
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::test_util::temp_dir;

    #[test]
    fn ui_state_round_trips_through_the_file() {
        let dir = temp_dir("ui-state-round-trip");
        let path = dir.join("ui-state.json");
        let state = UiState {
            window: WindowBounds {
                width: 1200.0,
                height: 800.0,
                x: Some(-1400.0),
                y: Some(64.0),
            },
            tab: "keybinds".to_string(),
        };
        save_ui_state(&path, &state).unwrap();
        assert_eq!(load_ui_state(&path), state);
        // The temp file is gone and only the state file is left.
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["ui-state.json".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_damaged_ui_state_falls_back_to_defaults() {
        let dir = temp_dir("ui-state-fallback");
        let path = dir.join("ui-state.json");
        assert_eq!(load_ui_state(&path), UiState::default());

        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load_ui_state(&path), UiState::default());

        std::fs::write(&path, r#"{"window": {"width": 10.0, "height": 5.0}}"#).unwrap();
        let state = load_ui_state(&path);
        assert_eq!(state.window.width, MIN_SIZE[0]);
        assert_eq!(state.window.height, MIN_SIZE[1]);
        assert_eq!(state.window.position(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_bounds_clamp_and_expose_their_position() {
        let bounds = WindowBounds {
            width: 100.0,
            height: 9000.0,
            x: Some(120.0),
            y: Some(f32::NAN),
        }
        .clamped();
        assert_eq!(bounds.width, MIN_SIZE[0]);
        assert_eq!(bounds.height, MAX_SIZE);
        assert_eq!(bounds.position(), None);

        let rect = Rect::from_min_size(
            eframe::egui::pos2(40.0, 50.0),
            eframe::egui::vec2(1000.0, 700.0),
        );
        let bounds = WindowBounds::from_rect(rect);
        assert_eq!(bounds.width, 1000.0);
        assert_eq!(bounds.position(), Some([40.0, 50.0]));
    }

    #[test]
    fn throttled_flush_writes_once_per_interval() {
        let dir = temp_dir("ui-state-throttle");
        let path = dir.join("ui-state.json");
        let mut store = UiStateStore::load(Some(path.clone()));
        let start = Instant::now();

        // Nothing changed yet.
        assert!(!store.flush(false, start));

        store.set_tab("preview");
        assert!(store.flush(false, start));
        assert!(path.exists());

        store.observe(WindowBounds {
            width: 1100.0,
            height: 700.0,
            x: None,
            y: None,
        });
        let early = start + Duration::from_millis(50);
        assert!(!store.flush(false, early));
        assert_eq!(load_ui_state(&path).window.width, DEFAULT_SIZE[0]);

        let due = start + WRITE_INTERVAL;
        assert!(store.flush(false, due));
        assert_eq!(load_ui_state(&path).window.width, 1100.0);
        assert_eq!(load_ui_state(&path).tab, "preview");

        // Force writes without waiting for the interval (window closing).
        store.set_tab("about");
        assert!(store.flush(true, due));
        assert_eq!(load_ui_state(&path).tab, "about");
        assert!(!store.flush(true, due));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_without_a_path_keeps_the_layout_in_memory() {
        let mut store = UiStateStore::load(None);
        store.set_tab("advanced");
        assert!(!store.flush(true, Instant::now()));
        assert_eq!(store.state().tab, "advanced");
    }

    #[test]
    fn legacy_ui_state_is_migrated_once_without_overwriting() {
        let dir = temp_dir("ui-state-migrate");
        let local = dir.join("local");
        let roaming = dir.join("roaming");
        std::fs::create_dir_all(local.join("Loop")).unwrap();
        let legacy = local.join("Loop").join("ui-state.json");
        let new_path = roaming.join("Loop4Win").join("ui-state.json");
        let expected = UiState {
            tab: "gestures".to_string(),
            ..UiState::default()
        };
        save_ui_state(&legacy, &expected).unwrap();

        migrate_legacy_ui_state(&new_path, Some(&local));
        assert_eq!(load_ui_state(&new_path), expected);

        let newer = UiState {
            tab: "preview".to_string(),
            ..UiState::default()
        };
        save_ui_state(&new_path, &newer).unwrap();
        migrate_legacy_ui_state(&new_path, Some(&local));
        assert_eq!(load_ui_state(&new_path), newer);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
