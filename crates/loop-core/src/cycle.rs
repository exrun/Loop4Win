//! Cycle action coordinator and progress store (docs/04 §9).

use crate::WindowId;
use crate::action::WindowAction;
use crate::direction::WindowDirection;
use crate::keycode::KeyCode;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Cycle movement direction.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}

/// Progress cursor key: target window + parent cycle action.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub(crate) target_window_id: WindowId,
    pub(crate) parent_cycle_action_id: Uuid,
}

/// Stored cursor for one (window, cycle) pair.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Cursor {
    child_action_id: Uuid,
    last_known_index: i32,
}

/// Proposed selection from the progress store.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub action: WindowAction,
    pub index: i32,
    pub(crate) key: Key,
}

/// Where the next selection should start from.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// Session progress; `fallback` is used when no cursor exists.
    SessionProgress { fallback: Option<WindowAction> },
    /// Recorded/current action; `None` starts before the first child.
    Action(Option<WindowAction>),
}

/// Per-window cycle progress store.
#[derive(Default, Debug)]
pub struct CycleProgressStore {
    cursors: HashMap<Key, Cursor>,
}

fn index_of(action: Option<&WindowAction>, children: &[WindowAction]) -> Option<i32> {
    action.and_then(|action| {
        children
            .iter()
            .position(|child| child.id == action.id)
            .map(|index| index as i32)
    })
}

fn next_index(index: i32, count: usize, direction: Direction) -> i32 {
    let count = count as i32;
    match direction {
        Direction::Forward => (index + 1) % count,
        Direction::Backward => {
            if index <= 0 {
                count - 1
            } else {
                index - 1
            }
        }
    }
}

fn validated_index(cursor: &Cursor, children: &[WindowAction]) -> Option<i32> {
    let len = children.len() as i32;
    if cursor.last_known_index >= 0
        && cursor.last_known_index < len
        && children
            .get(cursor.last_known_index as usize)
            .is_some_and(|child| child.id == cursor.child_action_id)
    {
        return Some(cursor.last_known_index);
    }
    children
        .iter()
        .position(|child| child.id == cursor.child_action_id)
        .map(|index| index as i32)
}

/// Direct cycle children (link steps are not part of the progress list, like the
/// source `cycleActions`).
fn children_of(cycle: &WindowAction) -> Vec<WindowAction> {
    cycle.cycle_direct_actions().into_iter().cloned().collect()
}

impl CycleProgressStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Proposes a selection without updating progress.
    pub fn propose_selection(
        &mut self,
        for_window: WindowId,
        in_cycle: &WindowAction,
        from: Origin,
        moving: Option<Direction>,
    ) -> Option<Selection> {
        let key = Key {
            target_window_id: for_window,
            parent_cycle_action_id: in_cycle.id,
        };
        let children = children_of(in_cycle);
        if in_cycle.direction != WindowDirection::Cycle || children.is_empty() {
            self.cursors.remove(&key);
            return None;
        }

        let origin_index = match &from {
            Origin::SessionProgress { fallback } => self
                .session_index(&key, &children, fallback.as_ref())
                .or_else(|| index_of(fallback.as_ref(), &children)),
            Origin::Action(action) => index_of(action.as_ref(), &children),
        };

        let index = match (origin_index, moving) {
            (Some(origin), Some(direction)) => next_index(origin, children.len(), direction),
            (origin, _) => origin.unwrap_or(0),
        };

        let action = children.get(index as usize).cloned()?;
        Some(Selection { action, index, key })
    }

    /// Commits a proposal and returns the accepted child action.
    pub fn commit(
        &mut self,
        selection: Selection,
        for_window: WindowId,
        in_cycle: &WindowAction,
    ) -> Option<WindowAction> {
        let key = Key {
            target_window_id: for_window,
            parent_cycle_action_id: in_cycle.id,
        };
        if key != selection.key {
            return None;
        }
        let children = children_of(in_cycle);
        if in_cycle.direction != WindowDirection::Cycle || children.is_empty() {
            self.cursors.remove(&key);
            return None;
        }
        let index = selection.index as usize;
        let accepted_index = if children
            .get(index)
            .is_some_and(|child| child.id == selection.action.id)
        {
            Some(index)
        } else {
            children
                .iter()
                .position(|child| child.id == selection.action.id)
        };
        let Some(accepted_index) = accepted_index else {
            self.cursors.remove(&key);
            return None;
        };
        let accepted = children[accepted_index].clone();
        self.cursors.insert(
            key,
            Cursor {
                child_action_id: accepted.id,
                last_known_index: accepted_index as i32,
            },
        );
        Some(accepted)
    }

    fn session_index(
        &self,
        key: &Key,
        children: &[WindowAction],
        matching: Option<&WindowAction>,
    ) -> Option<i32> {
        let cursor = self.cursors.get(key)?;
        if let Some(action) = matching {
            if cursor.child_action_id != action.id {
                return None;
            }
        }
        validated_index(cursor, children)
    }

    /// Removes any cached cursor for a destroyed window (docs/04 B-9).
    pub fn remove_window(&mut self, window_id: WindowId) {
        self.cursors
            .retain(|key, _| key.target_window_id != window_id);
    }

    /// Removes cursors whose window id is not in `live_windows` (config reload cleanup).
    pub fn retain_windows(&mut self, live_windows: &HashSet<WindowId>) {
        self.cursors
            .retain(|key, _| live_windows.contains(&key.target_window_id));
    }
}

/// Selection mode for cycle proposals.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CycleMode {
    Advance(Direction),
    SelectCurrent,
    ResumeCurrent,
}

impl CycleMode {
    /// Convenience: advance forward.
    pub const fn forward() -> Self {
        Self::Advance(Direction::Forward)
    }
}

/// A cycle proposal containing the concrete child action.
#[derive(Clone, Debug, PartialEq)]
pub struct CycleProposal {
    pub action: WindowAction,
    pub selection: Selection,
}

type KeyLookup = Box<dyn Fn(&WindowAction) -> HashSet<KeyCode>>;

/// Coordinates cycle proposals, commits and keybind-sequence state.
pub struct CycleActionCoordinator {
    progress_store: CycleProgressStore,
    keybind_sequence_origin_action: Option<WindowAction>,
    keys: KeyLookup,
}

fn is_strict_subset(subset: &HashSet<KeyCode>, superset: &HashSet<KeyCode>) -> bool {
    subset.len() < superset.len() && subset.is_subset(superset)
}

impl CycleActionCoordinator {
    /// Creates a coordinator with a keybind key lookup.
    pub fn new(keys: KeyLookup) -> Self {
        Self {
            progress_store: CycleProgressStore::new(),
            keybind_sequence_origin_action: None,
            keys,
        }
    }

    /// Whether `action` belongs to `cycle` started from `parent`.
    pub fn belongs(
        action: &WindowAction,
        from_parent: Option<&WindowAction>,
        to_cycle: &WindowAction,
    ) -> bool {
        from_parent.is_some_and(|parent| parent.id == to_cycle.id)
            && to_cycle
                .cycle_direct_actions()
                .iter()
                .any(|child| child.id == action.id)
    }

    fn is_repeating_longer_keybind(
        &self,
        current_action: &WindowAction,
        current_parent: Option<&WindowAction>,
        cycle_action: &WindowAction,
    ) -> bool {
        let current = current_parent.unwrap_or(current_action);
        let current_keys = (self.keys)(current);
        self.keybind_sequence_origin_action
            .as_ref()
            .is_some_and(|origin| origin.id == cycle_action.id)
            && !current_keys.is_empty()
            && is_strict_subset(&current_keys, &(self.keys)(cycle_action))
    }

    /// Whether a cycle should restart at its first child when interrupted.
    #[allow(clippy::too_many_arguments)]
    pub fn should_restart_at_beginning(
        when_enabled: bool,
        current_action: &WindowAction,
        current_parent: Option<&WindowAction>,
        keybind_sequence_origin_action: Option<&WindowAction>,
        cycle_action: &WindowAction,
        keys: &dyn Fn(&WindowAction) -> HashSet<KeyCode>,
    ) -> bool {
        let current = current_parent.unwrap_or(current_action);
        let current_keys = keys(current);
        let is_repeating = keybind_sequence_origin_action
            .is_some_and(|origin| origin.id == cycle_action.id)
            && !current_keys.is_empty()
            && is_strict_subset(&current_keys, &keys(cycle_action));
        when_enabled
            && !is_repeating
            && (current_action.direction == WindowDirection::NoSelection
                || !Self::belongs(current_action, current_parent, cycle_action))
    }

    /// Proposes the next cycle action.
    #[allow(clippy::too_many_arguments)]
    pub fn propose_action(
        &mut self,
        target_window: WindowId,
        in_cycle: &WindowAction,
        current_action: &WindowAction,
        current_parent: Option<&WindowAction>,
        recorded_action: Option<&WindowAction>,
        restart_at_beginning_when_interrupted: bool,
        mode: CycleMode,
    ) -> Option<CycleProposal> {
        let belongs = Self::belongs(current_action, current_parent, in_cycle);
        let is_inside_cycle =
            belongs || self.is_repeating_longer_keybind(current_action, current_parent, in_cycle);
        let restart_at_beginning = Self::should_restart_at_beginning(
            restart_at_beginning_when_interrupted,
            current_action,
            current_parent,
            self.keybind_sequence_origin_action.as_ref(),
            in_cycle,
            &*self.keys,
        );

        let origin = if is_inside_cycle {
            Origin::SessionProgress {
                fallback: if belongs {
                    Some(current_action.clone())
                } else {
                    None
                },
            }
        } else if mode == CycleMode::ResumeCurrent {
            Origin::SessionProgress { fallback: None }
        } else {
            Origin::Action(if restart_at_beginning {
                None
            } else {
                recorded_action.cloned()
            })
        };

        let direction = match mode {
            CycleMode::Advance(direction) => Some(direction),
            CycleMode::SelectCurrent => {
                if is_inside_cycle {
                    None
                } else {
                    Some(Direction::Forward)
                }
            }
            CycleMode::ResumeCurrent => None,
        };

        let selection =
            self.progress_store
                .propose_selection(target_window, in_cycle, origin, direction)?;
        let action = selection.action.clone();
        Some(CycleProposal { action, selection })
    }

    /// Commits a proposal.
    pub fn commit(
        &mut self,
        proposal: CycleProposal,
        for_window: WindowId,
        in_cycle: &WindowAction,
    ) -> Option<WindowAction> {
        self.progress_store
            .commit(proposal.selection, for_window, in_cycle)
    }

    /// Updates the keybind-sequence origin after an action transition.
    pub fn record_action_transition(
        &mut self,
        current_action: &WindowAction,
        current_parent: Option<&WindowAction>,
        new_action: &WindowAction,
        new_parent: Option<&WindowAction>,
    ) {
        let current_binding = current_parent.unwrap_or(current_action);
        let next_binding = new_parent.unwrap_or(new_action);
        let current_keys = (self.keys)(current_binding);
        let continues =
            !current_keys.is_empty() && is_strict_subset(&current_keys, &(self.keys)(next_binding));
        if !continues {
            self.keybind_sequence_origin_action = Some(current_binding.clone());
        }
    }

    /// Removes progress for a destroyed window.
    pub fn remove_window(&mut self, window_id: WindowId) {
        self.progress_store.remove_window(window_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::CycleStep;

    fn no_keys(_: &WindowAction) -> HashSet<KeyCode> {
        HashSet::new()
    }

    fn make_cycle(steps: Vec<WindowAction>) -> WindowAction {
        WindowAction {
            cycle: Some(steps.into_iter().map(CycleStep::from_action).collect()),
            ..WindowAction::new(WindowDirection::Cycle)
        }
    }

    fn step_ids(cycle: &WindowAction) -> Vec<Uuid> {
        cycle.cycle_direct_actions().iter().map(|a| a.id).collect()
    }

    #[test]
    fn forward_and_backward_wrap() {
        let cycle = make_cycle(vec![
            WindowAction::new(WindowDirection::LeftHalf),
            WindowAction::new(WindowDirection::LeftThird),
            WindowAction::new(WindowDirection::LeftTwoThirds),
        ]);
        let ids = step_ids(&cycle);
        let mut store = CycleProgressStore::new();

        // First advance from Action(None): index 0.
        let s = store
            .propose_selection(1, &cycle, Origin::Action(None), Some(Direction::Forward))
            .unwrap();
        assert_eq!(s.action.id, ids[0]);
        let committed = store.commit(s, 1, &cycle).unwrap();
        assert_eq!(committed.id, ids[0]);

        // Next advance should use stored cursor (inside cycle fallback = committed action).
        let s2 = store
            .propose_selection(
                1,
                &cycle,
                Origin::SessionProgress {
                    fallback: Some(committed.clone()),
                },
                Some(Direction::Forward),
            )
            .unwrap();
        assert_eq!(s2.action.id, ids[1]);
        let c2 = store.commit(s2, 1, &cycle).unwrap();
        assert_eq!(c2.id, ids[1]);

        // Backward from index 1 -> index 0.
        let s3 = store
            .propose_selection(
                1,
                &cycle,
                Origin::SessionProgress {
                    fallback: Some(c2.clone()),
                },
                Some(Direction::Backward),
            )
            .unwrap();
        assert_eq!(s3.action.id, ids[0]);

        // Wrap backward from 0 -> last.
        store.commit(s3, 1, &cycle).unwrap();
        let s4 = store
            .propose_selection(
                1,
                &cycle,
                Origin::SessionProgress {
                    fallback: Some(step_ids_action(&cycle, 0)),
                },
                Some(Direction::Backward),
            )
            .unwrap();
        assert_eq!(s4.action.id, ids[2]);
    }

    fn step_ids_action(cycle: &WindowAction, index: usize) -> WindowAction {
        cycle.cycle_direct_actions()[index].clone()
    }

    #[test]
    fn no_cursor_with_nil_moving_starts_at_zero() {
        let cycle = make_cycle(vec![
            WindowAction::new(WindowDirection::TopHalf),
            WindowAction::new(WindowDirection::TopThird),
        ]);
        let mut store = CycleProgressStore::new();
        let s = store
            .propose_selection(7, &cycle, Origin::Action(None), None)
            .unwrap();
        assert_eq!(s.index, 0);
    }

    #[test]
    fn non_cycle_or_empty_clears_cursor_and_returns_none() {
        let mut store = CycleProgressStore::new();
        let empty = make_cycle(vec![]);
        assert!(
            store
                .propose_selection(1, &empty, Origin::Action(None), None)
                .is_none()
        );
        let not_cycle = WindowAction::new(WindowDirection::LeftHalf);
        assert!(
            store
                .propose_selection(1, &not_cycle, Origin::Action(None), None)
                .is_none()
        );
    }

    #[test]
    fn stored_progress_advances_and_wraps() {
        let cycle = make_cycle(vec![
            WindowAction::new(WindowDirection::TopHalf),
            WindowAction::new(WindowDirection::TopThird),
            WindowAction::new(WindowDirection::TopTwoThirds),
        ]);
        let ids = step_ids(&cycle);
        let mut store = CycleProgressStore::new();
        // Seed cursor at last child via a full forward cycle from None.
        let mut last = None;
        for _ in 0..3 {
            let s = store
                .propose_selection(
                    1,
                    &cycle,
                    Origin::Action(last.clone()),
                    Some(Direction::Forward),
                )
                .unwrap();
            last = Some(store.commit(s, 1, &cycle).unwrap());
        }
        assert_eq!(last.as_ref().unwrap().id, ids[2]);
        // Next from stored progress wraps to index 0.
        let next = store
            .propose_selection(
                1,
                &cycle,
                Origin::SessionProgress {
                    fallback: last.clone(),
                },
                Some(Direction::Forward),
            )
            .unwrap();
        assert_eq!(next.index, 0);
        assert_eq!(next.action.id, ids[0]);
    }

    #[test]
    fn caches_are_independent_per_window_and_per_cycle() {
        let a = make_cycle(vec![
            WindowAction::new(WindowDirection::TopHalf),
            WindowAction::new(WindowDirection::TopThird),
        ]);
        let b = make_cycle(vec![
            WindowAction::new(WindowDirection::LeftHalf),
            WindowAction::new(WindowDirection::LeftThird),
        ]);
        let mut store = CycleProgressStore::new();
        let sa = store
            .propose_selection(1, &a, Origin::Action(None), Some(Direction::Forward))
            .unwrap();
        store.commit(sa, 1, &a).unwrap();
        // Window 2 has its own cursor.
        let sb = store
            .propose_selection(
                2,
                &a,
                Origin::SessionProgress { fallback: None },
                Some(Direction::Forward),
            )
            .unwrap();
        assert_eq!(sb.index, 0);
        // Cycle b on window 1 has its own cursor.
        let sc = store
            .propose_selection(
                1,
                &b,
                Origin::SessionProgress { fallback: None },
                Some(Direction::Forward),
            )
            .unwrap();
        assert_eq!(sc.index, 0);
    }

    #[test]
    fn commit_rejects_mismatched_key() {
        let a = make_cycle(vec![
            WindowAction::new(WindowDirection::TopHalf),
            WindowAction::new(WindowDirection::TopThird),
        ]);
        let mut store = CycleProgressStore::new();
        let s = store
            .propose_selection(1, &a, Origin::Action(None), Some(Direction::Forward))
            .unwrap();
        assert!(store.commit(s.clone(), 2, &a).is_none());
        assert!(store.commit(s, 1, &a).is_some());
    }

    #[test]
    fn commit_follows_child_id_after_reorder() {
        let c1 = WindowAction::new(WindowDirection::TopHalf);
        let c2 = WindowAction::new(WindowDirection::TopThird);
        let cycle = make_cycle(vec![c1.clone(), c2.clone()]);
        let mut store = CycleProgressStore::new();
        let s = store
            .propose_selection(
                1,
                &cycle,
                Origin::Action(Some(c2.clone())),
                Some(Direction::Forward),
            )
            .unwrap();
        // index 0 selected (after c2 wraps to first)
        assert_eq!(s.action.id, c1.id);
        // Simulate reorder before commit: children order swapped by building a new cycle with same ids.
        let mut reordered_steps = cycle.cycle.clone().unwrap();
        reordered_steps.reverse();
        let reordered = WindowAction {
            cycle: Some(reordered_steps),
            ..cycle.clone()
        };
        let committed = store.commit(s, 1, &reordered).unwrap();
        assert_eq!(committed.id, c1.id);
    }

    #[test]
    fn commit_of_removed_child_returns_none() {
        let c1 = WindowAction::new(WindowDirection::TopHalf);
        let c2 = WindowAction::new(WindowDirection::TopThird);
        let cycle = make_cycle(vec![c1.clone(), c2]);
        let mut store = CycleProgressStore::new();
        let s = store
            .propose_selection(1, &cycle, Origin::Action(None), Some(Direction::Forward))
            .unwrap();
        assert_eq!(s.action.id, c1.id);
        let shorter = make_cycle(vec![WindowAction::new(WindowDirection::TopThird)]);
        assert!(store.commit(s, 1, &shorter).is_none());
    }

    #[test]
    fn duplicate_child_preserves_selected_occurrence() {
        let dup = WindowAction::new(WindowDirection::TopHalf);
        let cycle = make_cycle(vec![dup.clone(), dup.clone()]);
        let mut store = CycleProgressStore::new();
        // Advance once to index 1.
        let s = store
            .propose_selection(
                1,
                &cycle,
                Origin::SessionProgress {
                    fallback: Some(dup.clone()),
                },
                Some(Direction::Forward),
            )
            .unwrap();
        // No cursor yet -> session_index None -> index_of(fallback) = 0 -> forward -> 1.
        assert_eq!(s.index, 1);
        let committed = store.commit(s, 1, &cycle).unwrap();
        assert_eq!(committed.id, dup.id);
        // Next advance from session progress (cursor index 1) -> 0.
        let s2 = store
            .propose_selection(
                1,
                &cycle,
                Origin::SessionProgress {
                    fallback: Some(committed),
                },
                Some(Direction::Forward),
            )
            .unwrap();
        assert_eq!(s2.index, 0);
    }

    #[test]
    fn single_child_cycle_stays_at_zero() {
        let cycle = make_cycle(vec![WindowAction::new(WindowDirection::TopHalf)]);
        let mut store = CycleProgressStore::new();
        for _ in 0..3 {
            let s = store
                .propose_selection(1, &cycle, Origin::Action(None), Some(Direction::Forward))
                .unwrap();
            assert_eq!(s.index, 0);
            store.commit(s, 1, &cycle).unwrap();
        }
    }

    #[test]
    fn remove_window_clears_cursors() {
        let cycle = make_cycle(vec![
            WindowAction::new(WindowDirection::TopHalf),
            WindowAction::new(WindowDirection::TopThird),
        ]);
        let mut store = CycleProgressStore::new();
        let s = store
            .propose_selection(5, &cycle, Origin::Action(None), Some(Direction::Forward))
            .unwrap();
        store.commit(s, 5, &cycle).unwrap();
        store.remove_window(5);
        // After removal the cursor is gone: session_index misses, fallback child 0 -> index 1.
        let child0 = cycle.cycle_direct_actions()[0].clone();
        let s2 = store
            .propose_selection(
                5,
                &cycle,
                Origin::SessionProgress {
                    fallback: Some(child0),
                },
                Some(Direction::Forward),
            )
            .unwrap();
        assert_eq!(s2.index, 1);
    }

    #[test]
    fn coordinator_advance_and_commit() {
        let mut coordinator = CycleActionCoordinator::new(Box::new(no_keys));
        let cycle = make_cycle(vec![
            WindowAction::new(WindowDirection::LeftHalf),
            WindowAction::new(WindowDirection::LeftThird),
            WindowAction::new(WindowDirection::LeftTwoThirds),
        ]);
        let ids = step_ids(&cycle);
        let none = WindowAction::no_selection();
        let p1 = coordinator
            .propose_action(
                1,
                &cycle,
                &none,
                None,
                None,
                false,
                CycleMode::Advance(Direction::Forward),
            )
            .unwrap();
        assert_eq!(p1.action.id, ids[0]);
        let a1 = coordinator.commit(p1, 1, &cycle).unwrap();
        let p2 = coordinator
            .propose_action(
                1,
                &cycle,
                &a1,
                Some(&cycle),
                None,
                false,
                CycleMode::Advance(Direction::Forward),
            )
            .unwrap();
        assert_eq!(p2.action.id, ids[1]);
    }

    #[test]
    fn coordinator_select_current_outside_starts_forward() {
        let mut coordinator = CycleActionCoordinator::new(Box::new(no_keys));
        let cycle = make_cycle(vec![
            WindowAction::new(WindowDirection::LeftHalf),
            WindowAction::new(WindowDirection::LeftThird),
        ]);
        let ids = step_ids(&cycle);
        let none = WindowAction::no_selection();
        let p = coordinator
            .propose_action(
                1,
                &cycle,
                &none,
                None,
                None,
                false,
                CycleMode::SelectCurrent,
            )
            .unwrap();
        // Outside cycle + SelectCurrent => Some(Forward) => index 0.
        assert_eq!(p.action.id, ids[0]);
        // Inside cycle + SelectCurrent => direction None => current index.
        let inside = cycle.cycle_direct_actions()[1].clone();
        let p2 = coordinator
            .propose_action(
                1,
                &cycle,
                &inside,
                Some(&cycle),
                None,
                false,
                CycleMode::SelectCurrent,
            )
            .unwrap();
        assert_eq!(p2.action.id, ids[1]);
    }

    #[test]
    fn coordinator_restart_at_beginning() {
        let mut coordinator = CycleActionCoordinator::new(Box::new(no_keys));
        let cycle = make_cycle(vec![
            WindowAction::new(WindowDirection::LeftHalf),
            WindowAction::new(WindowDirection::LeftThird),
        ]);
        let ids = step_ids(&cycle);
        let none = WindowAction::no_selection();
        let recorded = cycle.cycle_direct_actions()[1].clone();
        let p = coordinator
            .propose_action(
                1,
                &cycle,
                &none,
                None,
                Some(&recorded),
                true,
                CycleMode::Advance(Direction::Forward),
            )
            .unwrap();
        assert_eq!(p.action.id, ids[0]);
        // With restart disabled, recorded progress continues from recorded child (index 1 -> 0 forward).
        let p2 = coordinator
            .propose_action(
                1,
                &cycle,
                &none,
                None,
                Some(&recorded),
                false,
                CycleMode::Advance(Direction::Forward),
            )
            .unwrap();
        assert_eq!(p2.action.id, ids[0]);
    }

    #[test]
    fn should_restart_static() {
        let none = WindowAction::no_selection();
        let cycle = make_cycle(vec![
            WindowAction::new(WindowDirection::LeftHalf),
            WindowAction::new(WindowDirection::LeftThird),
        ]);
        let keys = |_: &WindowAction| HashSet::new();
        assert!(CycleActionCoordinator::should_restart_at_beginning(
            true, &none, None, None, &cycle, &keys
        ));
        assert!(!CycleActionCoordinator::should_restart_at_beginning(
            false, &none, None, None, &cycle, &keys
        ));
        let child = cycle.cycle_direct_actions()[0].clone();
        assert!(!CycleActionCoordinator::should_restart_at_beginning(
            true,
            &child,
            Some(&cycle),
            None,
            &cycle,
            &keys
        ));
    }

    #[test]
    fn keybind_sequence_transition() {
        let mut coordinator = CycleActionCoordinator::new(Box::new(|action| {
            // Short keybind action has {A}; longer has {A, B}; cycle has {A, B, C}.
            if action.direction == WindowDirection::FocusUp {
                HashSet::from([KeyCode::A])
            } else if action.direction == WindowDirection::LeftHalf {
                HashSet::from([KeyCode::A, KeyCode::B])
            } else if action.direction == WindowDirection::RightHalf {
                HashSet::new()
            } else {
                HashSet::from([KeyCode::A, KeyCode::B, KeyCode::C])
            }
        }));
        let short = WindowAction::new(WindowDirection::FocusUp);
        let longer = WindowAction::new(WindowDirection::LeftHalf);
        coordinator.record_action_transition(&short, None, &longer, None);
        // {A} is a strict subset of {A, B}: the sequence continues, origin stays unset.
        assert!(coordinator.keybind_sequence_origin_action.is_none());
        // Transition from {} to short resets the origin to short.
        let empty = WindowAction::new(WindowDirection::RightHalf);
        coordinator.record_action_transition(&empty, None, &short, None);
        assert_eq!(
            coordinator
                .keybind_sequence_origin_action
                .as_ref()
                .map(|a| a.id),
            Some(empty.id)
        );
        // Continuing subset does not overwrite the origin.
        let before = coordinator.keybind_sequence_origin_action.clone().unwrap();
        coordinator.record_action_transition(&short, None, &longer, None);
        assert_eq!(
            coordinator.keybind_sequence_origin_action.unwrap().id,
            before.id
        );
    }
}
