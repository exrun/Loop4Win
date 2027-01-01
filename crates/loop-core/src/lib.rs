//! Pure logic for Loop4Win: geometry, window actions, frame resolution,
//! bindings, cycles, records, stashing rules and automation models.
//!
//! This crate must not depend on Win32 or any UI framework.

pub mod action;
pub mod automation;
pub mod bindings;
pub mod config;
pub mod cycle;
pub mod direction;
pub mod frame;
pub mod geom;
pub mod keycode;
pub mod padding;
pub mod records;
pub mod screen_order;
pub mod snap;
pub mod stash;

use crate::geom::Rect;

/// Stable window identifier used inside loop-core (platform layer maps HWND -> u64).
pub type WindowId = u64;

/// Screen identifier (platform layer maps HMONITOR -> u32).
pub type ScreenId = u32;

/// Snapshot of the window properties needed by frame resolution.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ResolvedProps {
    pub frame: Rect,
    pub is_resizable: bool,
    pub is_fullscreen: bool,
}

impl ResolvedProps {
    /// Returns a copy with a replaced frame (used after a resize).
    pub fn with_frame(mut self, frame: Rect) -> Self {
        self.frame = frame;
        self
    }
}
