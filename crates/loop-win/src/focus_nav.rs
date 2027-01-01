//! Directional and stacked focus navigation (docs/07 M2-5).
//!
//! Mirrors `WindowUtility+FocusNavigation.swift` and
//! `DirectionalNavigationUtility.swift` with decision **B-5** applied: every
//! direction test uses the window-center vector in screen coordinates (y grows
//! downward):
//!
//! * `Left`:   `other.center.x < current.center.x`
//! * `Right`:  `other.center.x > current.center.x`
//! * `Top`:    `other.center.y < current.center.y`
//! * `Bottom`: `other.center.y > current.center.y`
//!
//! A zero difference on the direction axis never counts. Candidates must share
//! enough span on the orthogonal axis (>10% of the current window's extent, or
//! be fully contained in it) before they are considered neighbours.

use loop_core::direction::NavDirection;
use loop_core::geom::{Point, Rect};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::monitor::list_monitors;
use crate::win::{WinWindow, visible_frame};
use crate::window_list::{foreground_window, list_top_level_windows};

/// Minimum shared orthogonal-axis span, in percent of the current window's
/// extent (`minDirectionalSpan = .percentage(10)`).
const MIN_DIRECTIONAL_SPAN_PERCENT: f64 = 10.0;

/// Minimum shared area, in percent of either window's area
/// (`minStackedArea = .percentage(50)`).
const MIN_STACKED_AREA_PERCENT: f64 = 50.0;

fn is_horizontal(direction: NavDirection) -> bool {
    matches!(direction, NavDirection::Left | NavDirection::Right)
}

/// Decision B-5 center-vector test: whether `center` lies strictly in
/// `direction` from `origin`. A zero difference on the direction axis returns
/// `false`.
pub fn is_in_direction(center: Point, origin: Point, direction: NavDirection) -> bool {
    match direction {
        NavDirection::Left => center.x < origin.x,
        NavDirection::Right => center.x > origin.x,
        NavDirection::Top => center.y < origin.y,
        NavDirection::Bottom => center.y > origin.y,
    }
}

/// `filterItemsBySharedSpan` (10%): whether `other` overlaps `current` enough
/// on the axis orthogonal to `direction` to be considered aligned.
fn shares_directional_span(current: Rect, other: Rect, direction: NavDirection) -> bool {
    let horizontal = is_horizontal(direction);
    let shared = if horizontal {
        current.max_y().min(other.max_y()) - current.min_y().max(other.min_y())
    } else {
        current.max_x().min(other.max_x()) - current.min_x().max(other.min_x())
    };
    let full_overlap = if horizontal {
        shared == other.size.height
    } else {
        shared == other.size.width
    };
    if full_overlap {
        return true;
    }
    let considered = if horizontal {
        current.size.height
    } else {
        current.size.width
    };
    if considered > 0.0 {
        (shared.max(0.0) / considered) * 100.0 > MIN_DIRECTIONAL_SPAN_PERCENT
    } else {
        false
    }
}

/// `furthestItemInDirection`: picks the item that extends furthest in
/// `direction` (keeps the first item on ties).
fn furthest_in_direction(
    others: &[Rect],
    indices: &[usize],
    direction: NavDirection,
) -> Option<usize> {
    let mut best: Option<usize> = None;
    for &index in indices {
        let candidate = others[index];
        let Some(best_index) = best else {
            best = Some(index);
            continue;
        };
        let current = others[best_index];
        let better = match direction {
            NavDirection::Left => candidate.min_x() < current.min_x(),
            NavDirection::Right => candidate.max_x() > current.max_x(),
            NavDirection::Top => candidate.min_y() < current.min_y(),
            NavDirection::Bottom => candidate.max_y() > current.max_y(),
        };
        if better {
            best = Some(index);
        }
    }
    best
}

/// `directionalItem` (docs/04 §10.7) with B-5 center checks. Returns the index
/// into `others` of the chosen candidate.
///
/// 1. Keep candidates sharing enough orthogonal span.
/// 2. Pick the closest candidate whose center is strictly in `direction`
///    (Euclidean center distance; ties keep the earlier entry = z-order front).
/// 3. If none and `can_wrap`, pick the furthest item in the flipped direction
///    (falling back to all candidates when the span filter emptied the list).
pub fn pick_directional(
    current: Rect,
    others: &[Rect],
    direction: NavDirection,
    can_wrap: bool,
) -> Option<usize> {
    if others.is_empty() {
        return None;
    }
    let in_span: Vec<usize> = others
        .iter()
        .enumerate()
        .filter(|(_, other)| shares_directional_span(current, **other, direction))
        .map(|(index, _)| index)
        .collect();

    let current_center = current.center();
    let mut best: Option<(usize, f64)> = None;
    for &index in &in_span {
        let center = others[index].center();
        if !is_in_direction(center, current_center, direction) {
            continue;
        }
        let distance = current_center.distance(center);
        let replace = match best {
            None => true,
            Some((_, best_distance)) => distance < best_distance,
        };
        if replace {
            best = Some((index, distance));
        }
    }
    if let Some((index, _)) = best {
        return Some(index);
    }
    if !can_wrap {
        return None;
    }

    let pool: Vec<usize> = if in_span.is_empty() {
        (0..others.len()).collect()
    } else {
        in_span
    };
    furthest_in_direction(others, &pool, direction.flipped())
}

/// `filterItemsBySharedArea` (50%): whether two windows are stacked on top of
/// each other (shared area >50% of either window's area).
fn shares_stacked_area(current: Rect, other: Rect) -> bool {
    let shared = other.intersection(current).area();
    let current_area = current.area();
    let other_area = other.area();
    let overlaps_current =
        current_area > 0.0 && 100.0 * (shared / current_area) > MIN_STACKED_AREA_PERCENT;
    let overlaps_other =
        other_area > 0.0 && 100.0 * (shared / other_area) > MIN_STACKED_AREA_PERCENT;
    overlaps_current || overlaps_other
}

/// `cycleInStack`: returns the index of the last (z-order back) candidate that
/// overlaps `current` by more than 50% of either window's area.
pub fn pick_stacked(current: Rect, others: &[Rect]) -> Option<usize> {
    others
        .iter()
        .enumerate()
        .rev()
        .find(|(_, other)| shares_stacked_area(current, **other))
        .map(|(index, _)| index)
}

/// Returns `true` when a window may take part in focus navigation
/// (`!minimized && !isWindowHidden`; excluded apps are filtered by the caller).
fn is_navigable(window: &WinWindow) -> bool {
    window.is_visible() && !window.is_minimized()
}

/// Finds the next window to focus in `direction` starting from `from`
/// (docs/04 §10.6).
///
/// * `from = Some(window)`: closest neighbour by center vector, wrapping to
///   the furthest window on the opposite side when no direct neighbour exists.
/// * `from = None`: navigates from the center of the monitor under the cursor
///   (falls back to the primary monitor) and picks the nearest window whose
///   center is in `direction` from that point.
///
/// Only visible, non-minimized windows in `windows` are considered; `from` is
/// never returned even if it appears in `windows`.
pub fn directional_window(
    from: Option<WinWindow>,
    direction: NavDirection,
    windows: &[WinWindow],
) -> Option<WinWindow> {
    let available: Vec<&WinWindow> = windows.iter().filter(|w| is_navigable(w)).collect();
    if available.is_empty() {
        return None;
    }

    match from {
        Some(current) => {
            let current_frame = visible_frame(current.hwnd).ok()?;
            let mut others: Vec<&WinWindow> = Vec::new();
            let mut frames: Vec<Rect> = Vec::new();
            for window in available {
                if window.hwnd == current.hwnd {
                    continue;
                }
                if let Ok(frame) = visible_frame(window.hwnd) {
                    others.push(window);
                    frames.push(frame);
                }
            }
            if others.is_empty() {
                return None;
            }
            pick_directional(current_frame, &frames, direction, true).map(|index| *others[index])
        }
        None => {
            let center = screen_center();
            let mut best: Option<(&WinWindow, f64)> = None;
            for window in available {
                let Ok(frame) = visible_frame(window.hwnd) else {
                    continue;
                };
                let window_center = frame.center();
                if !is_in_direction(window_center, center, direction) {
                    continue;
                }
                let distance = center.distance(window_center);
                let replace = match best {
                    None => true,
                    Some((_, best_distance)) => distance < best_distance,
                };
                if replace {
                    best = Some((window, distance));
                }
            }
            best.map(|(window, _)| *window)
        }
    }
}

/// Finds the next window in `direction` starting from the current foreground
/// window, enumerating top-level windows internally.
pub fn directional_window_from_foreground(direction: NavDirection) -> Option<WinWindow> {
    let windows = list_top_level_windows();
    directional_window(foreground_window(), direction, &windows)
}

/// Finds the next window in the stack cycle (docs/04 §10.8).
///
/// With `current = None` the last available window (z-order back) is chosen.
/// Otherwise the candidate list keeps z-order and the last window overlapping
/// `current` by more than 50% of either area wins.
pub fn next_stacked_window(current: Option<WinWindow>, windows: &[WinWindow]) -> Option<WinWindow> {
    let available: Vec<&WinWindow> = windows.iter().filter(|w| is_navigable(w)).collect();
    if available.is_empty() {
        return None;
    }
    let Some(current) = current else {
        return available.last().map(|window| **window);
    };
    let current_frame = visible_frame(current.hwnd).ok()?;
    let mut others: Vec<&WinWindow> = Vec::new();
    let mut frames: Vec<Rect> = Vec::new();
    for window in available {
        if window.hwnd == current.hwnd {
            continue;
        }
        if let Ok(frame) = visible_frame(window.hwnd) {
            others.push(window);
            frames.push(frame);
        }
    }
    if others.is_empty() {
        return None;
    }
    pick_stacked(current_frame, &frames).map(|index| *others[index])
}

/// Finds the next stacked window starting from the current foreground window,
/// enumerating top-level windows internally.
pub fn next_stacked_window_from_foreground() -> Option<WinWindow> {
    let windows = list_top_level_windows();
    next_stacked_window(foreground_window(), &windows)
}

/// Center of the monitor under the cursor (source: `screenWithMouse ??
/// screen.main`), falling back to the primary monitor and then to `(0, 0)`.
fn screen_center() -> Point {
    let monitors = list_monitors();
    let mut cursor = POINT::default();
    let has_cursor = unsafe { GetCursorPos(&mut cursor) }.is_ok();
    if has_cursor {
        let point = Point::new(f64::from(cursor.x), f64::from(cursor.y));
        if let Some(monitor) = monitors.iter().find(|m| m.frame.contains(point)) {
            return monitor.frame.center();
        }
    }
    monitors
        .iter()
        .find(|m| m.is_main)
        .or_else(|| monitors.first())
        .map(|m| m.frame.center())
        .unwrap_or(Point::new(0.0, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn side_by_side() -> (Rect, Vec<Rect>) {
        let current = r(500.0, 100.0, 300.0, 400.0);
        let others = vec![
            r(100.0, 100.0, 300.0, 400.0),  // index 0: left
            r(900.0, 100.0, 300.0, 400.0),  // index 1: right
            r(500.0, -300.0, 300.0, 300.0), // index 2: top (shares x span)
            r(500.0, 600.0, 300.0, 300.0),  // index 3: bottom (shares x span)
        ];
        (current, others)
    }

    #[test]
    fn center_vector_directions() {
        let (current, others) = side_by_side();
        assert_eq!(
            pick_directional(current, &others, NavDirection::Left, true),
            Some(0)
        );
        assert_eq!(
            pick_directional(current, &others, NavDirection::Right, true),
            Some(1)
        );
        assert_eq!(
            pick_directional(current, &others, NavDirection::Top, true),
            Some(2)
        );
        assert_eq!(
            pick_directional(current, &others, NavDirection::Bottom, true),
            Some(3)
        );
    }

    #[test]
    fn top_is_smaller_y_and_bottom_is_larger_y() {
        let current = r(0.0, 500.0, 200.0, 200.0);
        let above = vec![r(0.0, 100.0, 200.0, 200.0)];
        let below = vec![r(0.0, 900.0, 200.0, 200.0)];
        assert_eq!(
            pick_directional(current, &above, NavDirection::Top, true),
            Some(0)
        );
        assert_eq!(
            pick_directional(current, &below, NavDirection::Bottom, true),
            Some(0)
        );
        assert_eq!(
            pick_directional(current, &above, NavDirection::Top, false),
            Some(0)
        );
        assert_eq!(
            pick_directional(current, &below, NavDirection::Top, false),
            None
        );
    }

    #[test]
    fn zero_difference_is_not_a_direction() {
        let current = r(100.0, 100.0, 200.0, 200.0);
        let centered = Point::new(current.center().x, current.center().y);
        assert!(!is_in_direction(
            centered,
            current.center(),
            NavDirection::Left
        ));
        assert!(!is_in_direction(
            centered,
            current.center(),
            NavDirection::Right
        ));
        assert!(!is_in_direction(
            centered,
            current.center(),
            NavDirection::Top
        ));
        assert!(!is_in_direction(
            centered,
            current.center(),
            NavDirection::Bottom
        ));
        // Same-frame candidate is never selected.
        let others = vec![current];
        assert_eq!(
            pick_directional(current, &others, NavDirection::Left, false),
            None
        );
    }

    #[test]
    fn closest_by_center_distance_wins_with_deterministic_tiebreak() {
        let current = r(0.0, 0.0, 100.0, 100.0);
        let near = r(150.0, 0.0, 100.0, 100.0);
        let far = r(400.0, 0.0, 100.0, 100.0);
        let others = vec![far, near];
        assert_eq!(
            pick_directional(current, &others, NavDirection::Right, false),
            Some(1)
        );

        // Two candidates at the same distance: the earlier (z-order front) wins.
        let a = r(150.0, 0.0, 100.0, 100.0);
        let b = r(150.0, 0.0, 100.0, 100.0);
        let tied = vec![a, b];
        assert_eq!(
            pick_directional(current, &tied, NavDirection::Right, false),
            Some(0)
        );
    }

    #[test]
    fn wrap_picks_furthest_in_opposite_direction() {
        // `current` is the leftmost window: no candidate lies to its left, so
        // Left wraps to the furthest window on the opposite (right) side.
        let current = r(0.0, 100.0, 300.0, 400.0);
        let others = vec![r(500.0, 100.0, 300.0, 400.0), r(900.0, 100.0, 300.0, 400.0)];
        assert_eq!(
            pick_directional(current, &others, NavDirection::Left, true),
            Some(1)
        );
        assert_eq!(
            pick_directional(current, &others, NavDirection::Left, false),
            None
        );
        // A direct neighbour always wins over wrapping.
        assert_eq!(
            pick_directional(current, &others, NavDirection::Right, true),
            Some(0)
        );
        // No candidate lies right of `current`'s center -> wrap to furthest left.
        let current = r(500.0, 100.0, 300.0, 400.0);
        let others = vec![r(100.0, 100.0, 200.0, 400.0), r(550.0, 100.0, 100.0, 400.0)];
        assert_eq!(
            pick_directional(current, &others, NavDirection::Right, true),
            Some(0)
        );
    }

    #[test]
    fn shared_span_filter_rejects_non_aligned_candidates() {
        let current = r(0.0, 0.0, 200.0, 200.0);
        // Far above and offset horizontally: no y overlap at all, and x overlap is 0.
        let diagonal = vec![r(500.0, -500.0, 200.0, 200.0)];
        assert_eq!(
            pick_directional(current, &diagonal, NavDirection::Right, false),
            None
        );
        // Full span containment counts even for a thin candidate.
        let thin = vec![r(300.0, 0.0, 50.0, 50.0)];
        assert_eq!(
            pick_directional(current, &thin, NavDirection::Right, false),
            Some(0)
        );
    }

    #[test]
    fn stacked_prefers_last_overlapping_window() {
        let current = r(0.0, 0.0, 1000.0, 1000.0);
        let mostly = r(10.0, 10.0, 1000.0, 1000.0); // >50% shared
        let corner = r(900.0, 900.0, 200.0, 200.0); // 10% of current, 4% of other -> not stacked
        let others = vec![mostly, corner, mostly];
        assert_eq!(pick_stacked(current, &others), Some(2));
        let only_corner = vec![corner];
        assert_eq!(pick_stacked(current, &only_corner), None);
    }

    #[test]
    fn stacked_accepts_other_smaller_than_half_of_current() {
        let current = r(0.0, 0.0, 1000.0, 1000.0);
        let small = r(0.0, 0.0, 200.0, 200.0); // 4% of current but 100% of itself
        let others = vec![small];
        assert_eq!(pick_stacked(current, &others), Some(0));
    }
}
