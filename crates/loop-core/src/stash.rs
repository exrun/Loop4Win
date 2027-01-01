//! Stash state rules: stored window info, throttling, overlap decisions and
//! resize effects. Pure state part of docs/04 §11.

use crate::action::WindowAction;
use crate::direction::{StashEdge, WindowDirection};
use crate::frame::stashed_frame;
use crate::geom::{Point, Rect};
use crate::{ScreenId, WindowId};
use std::collections::{HashMap, HashSet};

/// Reveal/hide throttle interval in seconds (docs/04 §11.6).
pub const REVEAL_THROTTLE_INTERVAL_SECS: f64 = 0.1;
/// Overlap tolerance in pixels (`minimumVisibleSizeToKeepWindowStacked`).
pub const STASH_OVERLAP_TOLERANCE: f64 = 100.0;
/// Mouse hide tolerance around the revealed frame.
pub const STASH_HIDE_TOLERANCE: f64 = 15.0;
/// Default max peek percent.
pub const DEFAULT_MAX_PEEK_PERCENT: f64 = 0.2;
/// Mouse-move debounce interval in seconds (platform layer uses this).
pub const MOUSE_MOVE_DEBOUNCE_SECS: f64 = 0.05;

/// A stashed window entry.
#[derive(Clone, Debug, PartialEq)]
pub struct StashedWindowInfo {
    pub window: WindowId,
    pub screen_id: ScreenId,
    pub action: WindowAction,
    pub restore_frame: Rect,
    pub revealed_frame: Rect,
    pub stashed_frame: Rect,
}

/// The stash edge for an action (`stash` anchor normalized; `None` otherwise).
pub fn stash_edge_of(action: &WindowAction) -> Option<StashEdge> {
    if action.direction != WindowDirection::Stash {
        return None;
    }
    let anchor = action
        .anchor
        .unwrap_or(crate::action::CustomWindowActionAnchor::TopLeft);
    let normalized = match anchor {
        crate::action::CustomWindowActionAnchor::None
        | crate::action::CustomWindowActionAnchor::Top
        | crate::action::CustomWindowActionAnchor::Center
        | crate::action::CustomWindowActionAnchor::MacOSCenter => {
            crate::action::CustomWindowActionAnchor::TopLeft
        }
        other => other,
    };
    WindowDirection::stash_edge_for_anchor(Some(normalized))
}

/// Builds a stash entry, computing the stashed frame from the padded revealed
/// frame (docs/04 B-4 uses the padded frame consistently).
pub fn stashed_window_info(
    window: WindowId,
    screen_id: ScreenId,
    action: WindowAction,
    restore_frame: Rect,
    revealed_frame: Rect,
    screen_bounds: Rect,
    peek_size: f64,
) -> StashedWindowInfo {
    let edge = stash_edge_of(&action).unwrap_or(StashEdge::Left);
    let stashed = stashed_frame(
        revealed_frame,
        screen_bounds,
        edge,
        peek_size,
        DEFAULT_MAX_PEEK_PERCENT,
    );
    StashedWindowInfo {
        window,
        screen_id,
        action,
        restore_frame,
        revealed_frame,
        stashed_frame: stashed,
    }
}

impl StashedWindowInfo {
    /// Recomputes only the stashed frame (peek size change).
    pub fn with_updated_peek(&self, screen_bounds: Rect, peek_size: f64) -> Self {
        let edge = stash_edge_of(&self.action).unwrap_or(StashEdge::Left);
        let stashed = stashed_frame(
            self.revealed_frame,
            screen_bounds,
            edge,
            peek_size,
            DEFAULT_MAX_PEEK_PERCENT,
        );
        Self {
            stashed_frame: stashed,
            ..self.clone()
        }
    }
}

/// What `onWindowResized` should do for a completed action (docs/04 §11.3 A–F).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum StashResizeEffect {
    /// Action is a stash action (possibly on another screen of the same row).
    Stash,
    /// `Unstash`: unmanage with resetFrame=false.
    Unstash,
    /// `Undo`: recurse using the window's current recorded action.
    Undo,
    /// Grow/shrink/adjust size: update frames if the window is stashed.
    UpdateFrames,
    /// Move: ignore (stash frame is recomputed on next show/dismiss).
    IgnoreMove,
    /// Any other action: unmanage the window.
    Unmanage,
}

/// Classifies the effect of `onWindowResized` for a completed action.
pub fn resize_effect(action: &WindowAction) -> StashResizeEffect {
    if stash_edge_of(action).is_some() {
        return StashResizeEffect::Stash;
    }
    match action.direction {
        WindowDirection::Unstash => StashResizeEffect::Unstash,
        WindowDirection::Undo => StashResizeEffect::Undo,
        d if d.will_grow() || d.will_shrink() || d.will_adjust_size() => {
            StashResizeEffect::UpdateFrames
        }
        d if d.will_move() => StashResizeEffect::IgnoreMove,
        _ => StashResizeEffect::Unmanage,
    }
}

/// Whether two ranges leave enough non-overlapping space (docs/04 §11.8).
pub fn are_ranges_non_overlapping_by_at_least(
    tolerance: f64,
    range1: (f64, f64),
    range2: (f64, f64),
) -> bool {
    let (low1, high1) = range1;
    let (low2, high2) = range2;
    if high1 < low2 || high2 < low1 {
        return true;
    }
    let len1 = high1 - low1;
    let len2 = high2 - low2;
    let (longer, shorter) = if len1 >= len2 {
        ((low1, high1), (low2, high2))
    } else {
        ((low2, high2), (low1, high1))
    };
    let below_extension = if shorter.0 < longer.0 {
        longer.0 - shorter.0
    } else {
        0.0
    };
    let above_extension = if shorter.1 > longer.1 {
        shorter.1 - longer.1
    } else {
        0.0
    };
    below_extension >= tolerance || above_extension >= tolerance
}

/// Whether enough non-overlapping space exists between two frames along the
/// stash edge direction (left/right -> y ranges; bottom -> x ranges).
pub fn is_there_enough_non_overlapping_space(
    between: Rect,
    and: Rect,
    edge: StashEdge,
    tolerance: f64,
) -> bool {
    let (range1, range2) = if matches!(edge, StashEdge::Left | StashEdge::Right) {
        (
            (between.min_y(), between.max_y()),
            (and.min_y(), and.max_y()),
        )
    } else {
        (
            (between.min_x(), between.max_x()),
            (and.min_x(), and.max_x()),
        )
    };
    are_ranges_non_overlapping_by_at_least(tolerance, range1, range2)
}

fn expanded_contains(frame: Rect, tolerance: f64, mouse: Point) -> bool {
    frame.inset_xy(-tolerance, -tolerance).contains(mouse)
}

/// `shouldHide`: the mouse is outside the revealed frame expanded by 15px and
/// outside the stashed frame.
pub fn should_hide_for_mouse(info: &StashedWindowInfo, mouse: Point) -> bool {
    !expanded_contains(info.revealed_frame, STASH_HIDE_TOLERANCE, mouse)
        && !info.stashed_frame.contains(mouse)
}

/// `isMouseOverStashed`: mouse inside the stashed frame.
pub fn is_mouse_over_stashed(info: &StashedWindowInfo, mouse: Point) -> bool {
    info.stashed_frame.contains(mouse)
}

/// In-memory stash state (pure; the platform layer applies frames).
#[derive(Default, Debug)]
pub struct StashStore {
    stashed: HashMap<WindowId, StashedWindowInfo>,
    revealed: HashSet<WindowId>,
    last_reveal_time: HashMap<WindowId, f64>,
    failed_to_restore: HashMap<WindowId, WindowAction>,
}

impl StashStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds or replaces an entry.
    pub fn set(&mut self, info: StashedWindowInfo) {
        self.stashed.insert(info.window, info);
    }

    /// Gets an entry by window id.
    pub fn get(&self, window: WindowId) -> Option<&StashedWindowInfo> {
        self.stashed.get(&window)
    }

    /// All stashed window ids (sorted for determinism).
    pub fn window_ids(&self) -> Vec<WindowId> {
        let mut ids: Vec<WindowId> = self.stashed.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Number of stashed entries.
    pub fn len(&self) -> usize {
        self.stashed.len()
    }

    /// Whether the store is empty.
    pub fn is_empty(&self) -> bool {
        self.stashed.is_empty()
    }

    /// Removes a window from management entirely (docs/04 §11.2).
    pub fn unmanage(&mut self, window: WindowId) {
        self.stashed.remove(&window);
        self.revealed.remove(&window);
        self.last_reveal_time.remove(&window);
    }

    /// Whether a window is currently revealed.
    pub fn is_revealed(&self, window: WindowId) -> bool {
        self.revealed.contains(&window)
    }

    /// Marks a window as revealed.
    pub fn mark_revealed(&mut self, window: WindowId) {
        self.revealed.insert(window);
    }

    /// Marks a window as hidden (not revealed).
    pub fn mark_hidden(&mut self, window: WindowId) {
        self.revealed.remove(&window);
    }

    /// Finds the stashed window matching an action's `stashID` on a screen.
    /// Deterministic: the smallest window id is chosen when several match (B-15).
    pub fn find_stashed(
        &self,
        action: &WindowAction,
        screen_id: ScreenId,
    ) -> Option<&StashedWindowInfo> {
        let stash_id = action.stash_id();
        self.stashed
            .values()
            .filter(|info| info.action.stash_id() == stash_id && info.screen_id == screen_id)
            .min_by_key(|info| info.window)
    }

    /// Revealed window ids on a screen, excluding `except`.
    pub fn revealed_on_screen(&self, screen_id: ScreenId, except: WindowId) -> Vec<WindowId> {
        let mut ids: Vec<WindowId> = self
            .stashed
            .values()
            .filter(|info| {
                info.window != except
                    && info.screen_id == screen_id
                    && self.revealed.contains(&info.window)
            })
            .map(|info| info.window)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// 0.1s reveal/hide throttle shared per window. Updates the timestamp when
    /// it returns `false` (docs/04 §11.6).
    pub fn should_throttle(&mut self, window: WindowId, now_secs: f64) -> bool {
        if let Some(last) = self.last_reveal_time.get(&window) {
            if now_secs - last < REVEAL_THROTTLE_INTERVAL_SECS {
                return true;
            }
        }
        self.last_reveal_time.insert(window, now_secs);
        false
    }

    /// Whether `reveal` is allowed by the throttle (reads `now_secs` without
    /// updating on rejection; updates on acceptance).
    pub fn allow_reveal(&mut self, window: WindowId, now_secs: f64) -> bool {
        !self.should_throttle(window, now_secs)
    }

    /// Windows that must be unstashed before stashing `new_info` (overlap rule).
    pub fn overlapping_windows_to_unstash(&self, new_info: &StashedWindowInfo) -> Vec<WindowId> {
        let Some(edge) = stash_edge_of(&new_info.action) else {
            return Vec::new();
        };
        let mut ids: Vec<WindowId> = Vec::new();
        for existing in self.stashed.values() {
            if existing.window == new_info.window {
                continue;
            }
            let Some(existing_edge) = stash_edge_of(&existing.action) else {
                continue;
            };
            if existing_edge != edge || existing.screen_id != new_info.screen_id {
                continue;
            }
            let same_spot = existing.action.stash_id() == new_info.action.stash_id();
            if same_spot
                || !is_there_enough_non_overlapping_space(
                    new_info.revealed_frame,
                    existing.stashed_frame,
                    edge,
                    STASH_OVERLAP_TOLERANCE,
                )
            {
                ids.push(existing.window);
            }
        }
        ids.sort_unstable();
        ids
    }

    /// Records a window that could not be restored yet (cross-space).
    pub fn mark_failed_restore(&mut self, window: WindowId, action: WindowAction) {
        self.failed_to_restore.insert(window, action);
    }

    /// Clears a failed-restore entry.
    pub fn clear_failed_restore(&mut self, window: WindowId) {
        self.failed_to_restore.remove(&window);
    }

    /// Number of failed-to-restore entries.
    pub fn failed_restore_count(&self) -> usize {
        self.failed_to_restore.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::CustomWindowActionAnchor;

    fn stash_action(anchor: CustomWindowActionAnchor) -> WindowAction {
        let mut action = WindowAction::new(WindowDirection::Stash);
        action.anchor = Some(anchor);
        action
    }

    fn info(
        window: WindowId,
        action: WindowAction,
        revealed: Rect,
        bounds: Rect,
    ) -> StashedWindowInfo {
        stashed_window_info(
            window,
            1,
            action,
            Rect::new(0.0, 0.0, 500.0, 500.0),
            revealed,
            bounds,
            20.0,
        )
    }

    #[test]
    fn stash_edge_mapping() {
        assert_eq!(
            stash_edge_of(&stash_action(CustomWindowActionAnchor::TopLeft)),
            Some(StashEdge::Left)
        );
        assert_eq!(
            stash_edge_of(&stash_action(CustomWindowActionAnchor::Right)),
            Some(StashEdge::Right)
        );
        assert_eq!(
            stash_edge_of(&stash_action(CustomWindowActionAnchor::Bottom)),
            Some(StashEdge::Bottom)
        );
        // Center/top normalize to left.
        assert_eq!(
            stash_edge_of(&stash_action(CustomWindowActionAnchor::Center)),
            Some(StashEdge::Left)
        );
        assert_eq!(
            stash_edge_of(&WindowAction::new(WindowDirection::LeftHalf)),
            None
        );
    }

    #[test]
    fn stashed_info_computes_frames() {
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let revealed = Rect::new(1000.0, 100.0, 800.0, 600.0);
        let info = info(
            1,
            stash_action(CustomWindowActionAnchor::Right),
            revealed,
            bounds,
        );
        assert_eq!(info.revealed_frame, revealed);
        assert_eq!(info.stashed_frame.origin.x, 1900.0);
        // Peek update only changes the stashed frame.
        let updated = info.with_updated_peek(bounds, 40.0);
        assert_eq!(updated.stashed_frame.origin.x, 1880.0);
        assert_eq!(updated.revealed_frame, revealed);
    }

    #[test]
    fn throttle_shared_window() {
        let mut store = StashStore::new();
        assert!(!store.should_throttle(1, 0.0));
        assert!(store.should_throttle(1, 0.05));
        assert!(!store.should_throttle(1, 0.1));
        assert!(store.should_throttle(1, 0.15));
        assert!(!store.should_throttle(2, 0.15));
    }

    #[test]
    fn find_stashed_is_deterministic() {
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let action = stash_action(CustomWindowActionAnchor::Left);
        let mut store = StashStore::new();
        let revealed = Rect::new(0.0, 100.0, 800.0, 600.0);
        store.set(info(9, action.clone(), revealed, bounds));
        store.set(info(3, action.clone(), revealed, bounds));
        let found = store.find_stashed(&action, 1).unwrap();
        assert_eq!(found.window, 3);
        assert!(store.find_stashed(&action, 2).is_none());
    }

    #[test]
    fn manage_reveal_and_unmanage() {
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let action = stash_action(CustomWindowActionAnchor::Right);
        let mut store = StashStore::new();
        store.set(info(
            1,
            action.clone(),
            Rect::new(1000.0, 100.0, 800.0, 600.0),
            bounds,
        ));
        store.set(info(
            2,
            action,
            Rect::new(1000.0, 100.0, 800.0, 600.0),
            bounds,
        ));
        assert_eq!(store.window_ids(), vec![1, 2]);
        assert_eq!(store.len(), 2);
        assert!(!store.is_empty());
        store.mark_revealed(1);
        assert!(store.is_revealed(1));
        assert_eq!(store.revealed_on_screen(1, 2), vec![1]);
        store.mark_hidden(1);
        assert!(!store.is_revealed(1));
        store.unmanage(1);
        assert!(store.get(1).is_none());
        assert_eq!(store.window_ids(), vec![2]);
    }

    #[test]
    fn range_non_overlap_rules() {
        // Completely disjoint.
        assert!(are_ranges_non_overlapping_by_at_least(
            100.0,
            (0.0, 100.0),
            (200.0, 300.0)
        ));
        // Overlapping ranges extend less than the tolerance at either end.
        assert!(!are_ranges_non_overlapping_by_at_least(
            100.0,
            (0.0, 100.0),
            (50.0, 150.0)
        ));
        // Shorter extends 140px beyond longer at the low end.
        assert!(are_ranges_non_overlapping_by_at_least(
            100.0,
            (0.0, 150.0),
            (140.0, 300.0)
        ));
        // Same range: no extension.
        assert!(!are_ranges_non_overlapping_by_at_least(
            100.0,
            (0.0, 100.0),
            (0.0, 100.0)
        ));
        // Shorter inside longer.
        assert!(!are_ranges_non_overlapping_by_at_least(
            100.0,
            (0.0, 100.0),
            (0.0, 400.0)
        ));
        // Exactly 100 extension passes.
        assert!(are_ranges_non_overlapping_by_at_least(
            100.0,
            (0.0, 150.0),
            (100.0, 300.0)
        ));
    }

    #[test]
    fn overlap_space_uses_edge_axis() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        // Overlap vertically, disjoint horizontally.
        let b = Rect::new(300.0, 0.0, 100.0, 100.0);
        assert!(!is_there_enough_non_overlapping_space(
            a,
            b,
            StashEdge::Left,
            100.0
        ));
        assert!(is_there_enough_non_overlapping_space(
            a,
            b,
            StashEdge::Bottom,
            100.0
        ));
        // Tiny 3D-ish mismatch: y ranges overlap.
        let c = Rect::new(300.0, 50.0, 100.0, 100.0);
        assert!(!is_there_enough_non_overlapping_space(
            a,
            c,
            StashEdge::Left,
            100.0
        ));
    }

    #[test]
    fn overlapping_windows_to_unstash() {
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let action = stash_action(CustomWindowActionAnchor::Left);
        let mut store = StashStore::new();
        // Existing window occupies y 100..700 on the left edge.
        store.set(info(
            1,
            action.clone(),
            Rect::new(0.0, 100.0, 800.0, 600.0),
            bounds,
        ));
        // New window fully overlaps it -> existing must be unstashed.
        let new_info = info(
            2,
            action.clone(),
            Rect::new(0.0, 120.0, 800.0, 600.0),
            bounds,
        );
        assert_eq!(store.overlapping_windows_to_unstash(&new_info), vec![1]);
        // New window far below (no overlap) -> nothing to unstash.
        let far_info = info(
            3,
            stash_action(CustomWindowActionAnchor::Left),
            Rect::new(0.0, 900.0, 800.0, 180.0),
            bounds,
        );
        assert!(store.overlapping_windows_to_unstash(&far_info).is_empty());
        // Different edge never conflicts.
        let right_info = info(
            4,
            stash_action(CustomWindowActionAnchor::Right),
            Rect::new(1120.0, 100.0, 800.0, 600.0),
            bounds,
        );
        assert!(store.overlapping_windows_to_unstash(&right_info).is_empty());
    }

    #[test]
    fn mouse_hide_and_over_rules() {
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let info = info(
            1,
            stash_action(CustomWindowActionAnchor::Right),
            Rect::new(1000.0, 100.0, 800.0, 600.0),
            bounds,
        );
        // Inside revealed frame -> keep visible.
        assert!(!should_hide_for_mouse(&info, Point::new(1500.0, 300.0)));
        // Within 15px tolerance outside revealed frame -> keep visible.
        assert!(!should_hide_for_mouse(&info, Point::new(990.0, 300.0)));
        // Far away -> hide.
        assert!(should_hide_for_mouse(&info, Point::new(500.0, 300.0)));
        // Mouse over stashed peek -> hide false.
        assert!(!should_hide_for_mouse(&info, Point::new(1910.0, 300.0)));
        assert!(is_mouse_over_stashed(&info, Point::new(1910.0, 300.0)));
        assert!(!is_mouse_over_stashed(&info, Point::new(500.0, 300.0)));
    }

    #[test]
    fn resize_effect_mapping() {
        assert_eq!(
            resize_effect(&stash_action(CustomWindowActionAnchor::Left)),
            StashResizeEffect::Stash
        );
        assert_eq!(
            resize_effect(&WindowAction::new(WindowDirection::Unstash)),
            StashResizeEffect::Unstash
        );
        assert_eq!(
            resize_effect(&WindowAction::new(WindowDirection::Undo)),
            StashResizeEffect::Undo
        );
        assert_eq!(
            resize_effect(&WindowAction::new(WindowDirection::GrowLeft)),
            StashResizeEffect::UpdateFrames
        );
        assert_eq!(
            resize_effect(&WindowAction::new(WindowDirection::ScaleDown)),
            StashResizeEffect::UpdateFrames
        );
        assert_eq!(
            resize_effect(&WindowAction::new(WindowDirection::MoveUp)),
            StashResizeEffect::IgnoreMove
        );
        assert_eq!(
            resize_effect(&WindowAction::new(WindowDirection::LeftHalf)),
            StashResizeEffect::Unmanage
        );
    }

    #[test]
    fn failed_restore_tracking() {
        let mut store = StashStore::new();
        store.mark_failed_restore(7, stash_action(CustomWindowActionAnchor::Left));
        assert_eq!(store.failed_restore_count(), 1);
        store.clear_failed_restore(7);
        assert_eq!(store.failed_restore_count(), 0);
    }
}
