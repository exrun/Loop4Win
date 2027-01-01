//! Pure mutations behind the settings editors (M5-7): the keybind, radial-slot,
//! gesture, cycle, custom and stash editors and the action picker all change
//! [`Settings`] through the functions in this module, so the behaviour is unit
//! tested without opening a window.

use loop_core::action::{
    BindingTarget, CustomWindowActionAnchor, CustomWindowActionPositionMode,
    CustomWindowActionSizeMode, CustomWindowActionUnit, CycleStep, WindowAction,
};
use loop_core::bindings::{GestureAction, GestureBinding, Keybind, RadialMenuBinding};
use loop_core::config::Settings;
use loop_core::direction::{StashEdge, WindowDirection};
use loop_core::keycode::KeyCode;
use std::collections::BTreeSet;

/// Anchors offered by the custom editor, row by row (docs/05 §9.5).
pub const CUSTOM_ANCHORS: [CustomWindowActionAnchor; 9] = [
    CustomWindowActionAnchor::TopLeft,
    CustomWindowActionAnchor::Top,
    CustomWindowActionAnchor::TopRight,
    CustomWindowActionAnchor::Left,
    CustomWindowActionAnchor::Center,
    CustomWindowActionAnchor::Right,
    CustomWindowActionAnchor::BottomLeft,
    CustomWindowActionAnchor::Bottom,
    CustomWindowActionAnchor::BottomRight,
];

/// Anchors offered by the stash editor: the centre column is `None`, because a
/// stashed window cannot hide against the middle of the screen.
pub const STASH_ANCHORS: [CustomWindowActionAnchor; 9] = [
    CustomWindowActionAnchor::TopLeft,
    CustomWindowActionAnchor::None,
    CustomWindowActionAnchor::TopRight,
    CustomWindowActionAnchor::Left,
    CustomWindowActionAnchor::None,
    CustomWindowActionAnchor::Right,
    CustomWindowActionAnchor::BottomLeft,
    CustomWindowActionAnchor::Bottom,
    CustomWindowActionAnchor::BottomRight,
];

/// Size modes of the custom editor.
pub const CUSTOM_SIZE_MODES: [CustomWindowActionSizeMode; 3] = [
    CustomWindowActionSizeMode::Custom,
    CustomWindowActionSizeMode::PreserveSize,
    CustomWindowActionSizeMode::InitialSize,
];

/// Size modes of the stash editor.
pub const STASH_SIZE_MODES: [CustomWindowActionSizeMode; 2] = [
    CustomWindowActionSizeMode::Custom,
    CustomWindowActionSizeMode::PreserveSize,
];

/// Which action the picker or an editor works on, by position in [`Settings`].
///
/// `loop-app` does not depend on `uuid`, so bindings are addressed by index;
/// [`crate::settings::Session::forget_editors`] clears open editors whenever a
/// list changes shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionSlot {
    /// `settings.keybinds[index]`.
    Keybind(usize),
    /// `settings.radial_menu_actions[index]`.
    RadialSlot(usize),
    /// `settings.gestures[index]`; only gestures with a single action.
    Gesture(usize),
    /// Step `step` of the cycle action held by `owner`.
    CycleStep {
        /// The slot that holds the cycle action.
        owner: Box<ActionSlot>,
        /// Index of the step in its cycle.
        step: usize,
    },
}

impl ActionSlot {
    /// A stable number for egui ids.
    pub fn seed(&self) -> u64 {
        match self {
            Self::Keybind(index) => 1_000 + *index as u64,
            Self::RadialSlot(index) => 2_000 + *index as u64,
            Self::Gesture(index) => 3_000 + *index as u64,
            Self::CycleStep { owner, step } => 4_000 + (owner.seed() % 1_000) * 100 + *step as u64,
        }
    }

    /// The binding target behind this slot.
    pub fn target<'a>(&self, settings: &'a Settings) -> Option<&'a BindingTarget> {
        match self {
            Self::Keybind(index) => settings.keybinds.get(*index).map(|keybind| &keybind.target),
            Self::RadialSlot(index) => settings
                .radial_menu_actions
                .get(*index)
                .map(|slot| &slot.target),
            Self::Gesture(index) => settings
                .gestures
                .get(*index)
                .and_then(GestureBinding::binding_target),
            Self::CycleStep { owner, step } => owner
                .action(settings)?
                .cycle
                .as_ref()?
                .get(*step)
                .map(|step| &step.target),
        }
    }

    /// The binding target, for editing.
    pub fn target_mut<'a>(&self, settings: &'a mut Settings) -> Option<&'a mut BindingTarget> {
        match self {
            Self::Keybind(index) => settings
                .keybinds
                .get_mut(*index)
                .map(|keybind| &mut keybind.target),
            Self::RadialSlot(index) => settings
                .radial_menu_actions
                .get_mut(*index)
                .map(|slot| &mut slot.target),
            Self::Gesture(index) => match settings.gestures.get_mut(*index) {
                Some(GestureBinding {
                    action: GestureAction::SingleAction { target },
                    ..
                }) => Some(target),
                _ => None,
            },
            Self::CycleStep { owner, step } => owner
                .action_mut(settings)?
                .cycle
                .as_mut()?
                .get_mut(*step)
                .map(|step| &mut step.target),
        }
    }

    /// The editable action: only direct actions can be edited, a link keeps the
    /// editor of the binding it points at.
    pub fn action<'a>(&self, settings: &'a Settings) -> Option<&'a WindowAction> {
        self.target(settings)?.direct_action()
    }

    /// The editable action, for editing.
    pub fn action_mut<'a>(&self, settings: &'a mut Settings) -> Option<&'a mut WindowAction> {
        direct_action_mut(self.target_mut(settings)?)
    }

    /// The slot of step `step` of the cycle action this slot holds.
    pub fn step(&self, step: usize) -> Self {
        Self::CycleStep {
            owner: Box::new(self.clone()),
            step,
        }
    }
}
/// The direct action of a target, when it is not a link.
pub fn direct_action_mut(target: &mut BindingTarget) -> Option<&mut WindowAction> {
    match target {
        BindingTarget::Action { action } => Some(action),
        BindingTarget::Link { .. } => None,
    }
}

/// The modal editor a `custom` / `cycle` / `stash` action opens.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EditorKind {
    /// Custom size and position.
    Custom,
    /// Ordered list of cycle steps.
    Cycle,
    /// Stash anchor, size and peek.
    Stash,
}

impl EditorKind {
    /// The editor a direction opens, when it has one.
    pub fn for_direction(direction: WindowDirection) -> Option<Self> {
        match direction {
            WindowDirection::Custom => Some(Self::Custom),
            WindowDirection::Cycle => Some(Self::Cycle),
            WindowDirection::Stash => Some(Self::Stash),
            _ => None,
        }
    }

    /// The editor window title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Custom => "Custom Action",
            Self::Cycle => "Cycle Action",
            Self::Stash => "Stash Action",
        }
    }
}

/// Picks `direction` for the slot's action; returns the editor it opens.
pub fn pick_direction(
    settings: &mut Settings,
    slot: ActionSlot,
    direction: WindowDirection,
) -> Option<EditorKind> {
    let action = slot.action_mut(settings)?;
    action.pick(direction);
    EditorKind::for_direction(direction)
}

/// Fills the defaults a custom / stash / cycle action needs (editor opening).
pub fn prepare_editor(settings: &mut Settings, slot: ActionSlot) -> bool {
    let Some(action) = slot.action_mut(settings) else {
        return false;
    };
    action.fill_defaults();
    true
}

/// A brand-new keybind: no keys, `No Action` target, a fresh id.
///
/// `loop-app` does not depend on `uuid`, so the binding is built from its JSON
/// shape and the id comes from `loop-core`'s `Uuid::new_v4` default.
pub fn new_keybind() -> Option<Keybind> {
    serde_json::from_value(serde_json::json!({
        "target": { "type": "action", "action": { "direction": "NoAction" } }
    }))
    .ok()
}

/// A brand-new radial menu slot with a fresh id.
pub fn new_radial_slot() -> Option<RadialMenuBinding> {
    serde_json::from_value(serde_json::json!({
        "target": { "type": "action", "action": { "direction": "NoAction" } }
    }))
    .ok()
}

/// A brand-new gesture binding (radial menu, two fingers).
pub fn new_gesture() -> Option<GestureBinding> {
    serde_json::from_value(serde_json::json!({
        "kind": "radialMenu",
        "action": { "type": "radialMenuActions" }
    }))
    .ok()
}

/// Adds a keybind at the top of the list; returns its index.
pub fn add_keybind(settings: &mut Settings) -> Option<usize> {
    let keybind = new_keybind()?;
    settings.keybinds.insert(0, keybind);
    Some(0)
}

/// Removes the keybind at `index`.
pub fn remove_keybind(settings: &mut Settings, index: usize) -> bool {
    if index < settings.keybinds.len() {
        settings.keybinds.remove(index);
        true
    } else {
        false
    }
}

/// Replaces a keybind's keys (the keybind recorder).
pub fn set_keybind_keys(settings: &mut Settings, index: usize, keys: BTreeSet<KeyCode>) -> bool {
    let Some(keybind) = settings.keybinds.get_mut(index) else {
        return false;
    };
    keybind.keys = keys;
    true
}

/// Clears a keybind's keys (the "Clear" button).
pub fn clear_keybind_keys(settings: &mut Settings, index: usize) -> bool {
    set_keybind_keys(settings, index, BTreeSet::new())
}

/// Adds a radial menu slot at the top of the menu; returns its index.
pub fn add_radial_slot(settings: &mut Settings) -> Option<usize> {
    let slot = new_radial_slot()?;
    settings.radial_menu_actions.insert(0, slot);
    Some(0)
}

/// Removes the radial menu slot at `index`.
pub fn remove_radial_slot(settings: &mut Settings, index: usize) -> bool {
    if index < settings.radial_menu_actions.len() {
        settings.radial_menu_actions.remove(index);
        true
    } else {
        false
    }
}

/// Adds a gesture binding at the top of the list; returns its index.
pub fn add_gesture(settings: &mut Settings) -> Option<usize> {
    let gesture = new_gesture()?;
    settings.gestures.insert(0, gesture);
    Some(0)
}

/// Removes the gesture binding at `index`.
pub fn remove_gesture(settings: &mut Settings, index: usize) -> bool {
    if index < settings.gestures.len() {
        settings.gestures.remove(index);
        true
    } else {
        false
    }
}

/// Swaps the item at `index` with its neighbour `delta` positions away
/// (`-1` = up/earlier, `1` = down/later). Out-of-range moves are ignored.
pub fn move_item<T>(items: &mut [T], index: usize, delta: isize) -> bool {
    let Some(target) = index.checked_add_signed(delta) else {
        return false;
    };
    if index >= items.len() || target >= items.len() || index == target {
        return false;
    }
    items.swap(index, target);
    true
}

/// Appends a `No Action` step to a cycle action.
pub fn add_cycle_step(action: &mut WindowAction) -> bool {
    if action.direction != WindowDirection::Cycle {
        return false;
    }
    let step = CycleStep::from_action(WindowAction::new(WindowDirection::NoAction));
    action.cycle.get_or_insert_default().push(step);
    true
}

/// Removes cycle step `index`.
pub fn remove_cycle_step(action: &mut WindowAction, index: usize) -> bool {
    let Some(cycle) = action.cycle.as_mut() else {
        return false;
    };
    if index >= cycle.len() {
        return false;
    }
    cycle.remove(index);
    true
}

/// Moves cycle step `index` one slot earlier (`-1`) or later (`1`).
pub fn move_cycle_step(action: &mut WindowAction, index: usize, delta: isize) -> bool {
    let Some(cycle) = action.cycle.as_mut() else {
        return false;
    };
    move_item(cycle, index, delta)
}

/// Replaces the trigger key set; an empty set or more keys than a trigger may
/// hold is refused (docs/09 U-01 / U-10).
pub fn set_trigger_key(settings: &mut Settings, keys: BTreeSet<KeyCode>) -> bool {
    if keys.is_empty() || keys.len() > crate::settings::recorder::TRIGGER_KEY_LIMIT {
        return false;
    }
    settings.trigger_key = keys;
    true
}

/// The 9-grid label of a custom action anchor.
pub fn anchor_name(anchor: CustomWindowActionAnchor) -> &'static str {
    match anchor {
        CustomWindowActionAnchor::None => "None",
        CustomWindowActionAnchor::TopLeft => "Top Left",
        CustomWindowActionAnchor::Top => "Top",
        CustomWindowActionAnchor::TopRight => "Top Right",
        CustomWindowActionAnchor::Right => "Right",
        CustomWindowActionAnchor::BottomRight => "Bottom Right",
        CustomWindowActionAnchor::Bottom => "Bottom",
        CustomWindowActionAnchor::BottomLeft => "Bottom Left",
        CustomWindowActionAnchor::Left => "Left",
        CustomWindowActionAnchor::Center => "Center",
        CustomWindowActionAnchor::MacOSCenter => "macOS Center",
    }
}

/// The name of a custom action size mode.
pub fn size_mode_name(mode: CustomWindowActionSizeMode) -> &'static str {
    match mode {
        CustomWindowActionSizeMode::Custom => "Custom",
        CustomWindowActionSizeMode::PreserveSize => "Preserve Size",
        CustomWindowActionSizeMode::InitialSize => "Initial Size",
    }
}

/// The name of a custom action position mode.
pub fn position_mode_name(mode: CustomWindowActionPositionMode) -> &'static str {
    match mode {
        CustomWindowActionPositionMode::Generic => "Anchored",
        CustomWindowActionPositionMode::Coordinates => "Coordinates",
    }
}

/// The name of a custom action unit.
pub fn unit_name(unit: CustomWindowActionUnit) -> &'static str {
    match unit {
        CustomWindowActionUnit::Pixels => "Points",
        CustomWindowActionUnit::Percentage => "Percent",
    }
}

/// The screen edge a stash action with `anchor` hides against.
pub fn stash_edge_label(anchor: CustomWindowActionAnchor) -> &'static str {
    match WindowDirection::stash_edge_for_anchor(Some(anchor)) {
        Some(StashEdge::Left) => "left edge",
        Some(StashEdge::Right) => "right edge",
        Some(StashEdge::Bottom) => "bottom edge",
        None => "no edge (anchor is not set)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot_for(action: WindowAction) -> (Settings, ActionSlot) {
        let mut settings = Settings::default();
        settings.keybinds[0].target = BindingTarget::Action { action };
        (settings, ActionSlot::Keybind(0))
    }

    #[test]
    fn adding_and_removing_keybinds_creates_unique_bindings() {
        let mut settings = Settings::default();
        let first = add_keybind(&mut settings).unwrap();
        let second = add_keybind(&mut settings).unwrap();
        assert_eq!(first, 0);
        assert_eq!(second, 0);
        assert_eq!(settings.keybinds.len(), 12);
        assert_ne!(settings.keybinds[0].id, settings.keybinds[1].id);
        assert!(!settings.keybinds[0].is_assigned());
        assert!(!settings.keybinds[1].is_assigned());
        assert_eq!(
            settings.keybinds[0]
                .target
                .direct_action()
                .unwrap()
                .direction,
            WindowDirection::NoAction
        );
        // The action shares the keybind's id.
        assert_eq!(
            settings.keybinds[0].target.direct_action().unwrap().id,
            settings.keybinds[0].id
        );

        assert!(remove_keybind(&mut settings, 0));
        assert_eq!(settings.keybinds.len(), 11);
        assert!(!remove_keybind(&mut settings, 11));
    }

    #[test]
    fn keybind_keys_can_be_recorded_and_cleared() {
        let mut settings = Settings::default();
        let keys = BTreeSet::from([KeyCode::RightAlt, KeyCode::A]);
        assert!(set_keybind_keys(&mut settings, 0, keys.clone()));
        assert_eq!(settings.keybinds[0].keys, keys);
        assert!(settings.keybinds[0].is_assigned());
        assert!(clear_keybind_keys(&mut settings, 0));
        assert!(settings.keybinds[0].keys.is_empty());
        assert!(!set_keybind_keys(&mut settings, 99, keys));
    }

    #[test]
    fn radial_slots_and_gestures_can_be_added_reordered_and_removed() {
        let mut settings = Settings::default();
        assert_eq!(settings.radial_menu_actions.len(), 9);
        assert_eq!(add_radial_slot(&mut settings), Some(0));
        assert_eq!(settings.radial_menu_actions.len(), 10);
        assert_ne!(
            settings.radial_menu_actions[0].id,
            settings.radial_menu_actions[1].id
        );

        let moved_id = settings.radial_menu_actions[0].id;
        assert!(move_item(&mut settings.radial_menu_actions, 0, 1));
        assert_eq!(settings.radial_menu_actions[1].id, moved_id);
        assert!(!move_item(&mut settings.radial_menu_actions, 0, -1));
        assert!(!move_item(&mut settings.radial_menu_actions, 9, 1));
        assert!(remove_radial_slot(&mut settings, 1));
        assert_eq!(settings.radial_menu_actions.len(), 9);

        assert_eq!(settings.gestures.len(), 1);
        assert_eq!(add_gesture(&mut settings), Some(0));
        assert_eq!(settings.gestures.len(), 2);
        assert_ne!(settings.gestures[0].id, settings.gestures[1].id);
        assert!(remove_gesture(&mut settings, 0));
        assert!(!remove_gesture(&mut settings, 5));
    }

    #[test]
    fn picking_a_direction_updates_the_action_and_opens_its_editor() {
        let (mut settings, slot) = slot_for(WindowAction::new(WindowDirection::Maximize));
        assert_eq!(
            pick_direction(&mut settings, slot.clone(), WindowDirection::LeftHalf),
            None
        );
        assert_eq!(
            slot.action(&settings).unwrap().direction,
            WindowDirection::LeftHalf
        );

        assert_eq!(
            pick_direction(&mut settings, slot.clone(), WindowDirection::Custom),
            Some(EditorKind::Custom)
        );
        let action = slot.action(&settings).unwrap();
        assert_eq!(action.direction, WindowDirection::Custom);
        // `pick` filled the custom defaults.
        assert!(action.unit.is_some());
        assert!(action.size_mode.is_some());
        assert_eq!(action.anchor, Some(CustomWindowActionAnchor::Center));
        assert!(prepare_editor(&mut settings, slot));
    }

    #[test]
    fn links_cannot_be_edited_through_a_slot() {
        let mut settings = Settings::default();
        settings.keybinds[0].target = BindingTarget::Link {
            link: loop_core::action::BindingLink {
                kind: loop_core::action::BindingLinkKind::Keybind,
                reference: "maximize".to_string(),
            },
        };
        let slot = ActionSlot::Keybind(0);
        assert!(slot.action(&settings).is_none());
        assert!(slot.action_mut(&mut settings).is_none());
        assert_eq!(
            pick_direction(&mut settings, slot.clone(), WindowDirection::LeftHalf),
            None
        );
        assert!(!prepare_editor(&mut settings, slot));
    }

    #[test]
    fn cycle_steps_can_be_added_reordered_and_removed() {
        let (mut settings, slot) = slot_for(WindowAction::new(WindowDirection::Maximize));
        // Not a cycle yet.
        let not_cycle = slot.action_mut(&mut settings).unwrap();
        assert!(!add_cycle_step(not_cycle));

        let custom = slot.action_mut(&mut settings).unwrap();
        custom.pick(WindowDirection::Cycle);
        assert!(add_cycle_step(custom));
        assert!(add_cycle_step(custom));
        assert_eq!(custom.cycle.as_ref().unwrap().len(), 2);
        assert_eq!(
            custom.cycle.as_ref().unwrap()[0]
                .target
                .direct_action()
                .unwrap()
                .direction,
            WindowDirection::NoAction
        );

        let first_id = custom.cycle.as_ref().unwrap()[0].id;
        assert!(move_cycle_step(custom, 0, 1));
        assert_eq!(custom.cycle.as_ref().unwrap()[1].id, first_id);
        assert!(!move_cycle_step(custom, 0, -1));
        assert!(!move_cycle_step(custom, 5, 1));

        assert!(remove_cycle_step(custom, 0));
        assert_eq!(custom.cycle.as_ref().unwrap().len(), 1);
        assert!(!remove_cycle_step(custom, 4));
    }

    #[test]
    fn a_cycle_step_slot_reaches_the_step_action() {
        let (mut settings, slot) = slot_for(WindowAction::new(WindowDirection::Maximize));
        let action = slot.action_mut(&mut settings).unwrap();
        action.pick(WindowDirection::Cycle);
        add_cycle_step(action);
        add_cycle_step(action);

        let step = ActionSlot::Keybind(0).step(1);
        assert_eq!(
            step.action(&settings).unwrap().direction,
            WindowDirection::NoAction
        );
        assert_eq!(
            pick_direction(&mut settings, step.clone(), WindowDirection::RightThird),
            None
        );
        assert_eq!(
            step.action(&settings).unwrap().direction,
            WindowDirection::RightThird
        );
    }

    #[test]
    fn an_empty_or_oversized_trigger_is_refused() {
        let mut settings = Settings::default();
        assert!(!set_trigger_key(&mut settings, BTreeSet::new()));
        assert_eq!(settings.trigger_key, BTreeSet::from([KeyCode::RightAlt]));

        assert!(set_trigger_key(
            &mut settings,
            BTreeSet::from([KeyCode::F24])
        ));
        assert_eq!(settings.trigger_key, BTreeSet::from([KeyCode::F24]));

        let too_many: BTreeSet<KeyCode> = [
            KeyCode::LeftShift,
            KeyCode::LeftControl,
            KeyCode::LeftAlt,
            KeyCode::LeftWin,
            KeyCode::RightShift,
            KeyCode::RightAlt,
        ]
        .into_iter()
        .collect();
        assert!(!set_trigger_key(&mut settings, too_many));
        assert_eq!(settings.trigger_key, BTreeSet::from([KeyCode::F24]));
    }

    #[test]
    fn editor_tables_and_labels_match_the_document() {
        assert_eq!(CUSTOM_ANCHORS.len(), 9);
        assert_eq!(CUSTOM_ANCHORS[4], CustomWindowActionAnchor::Center);
        assert_eq!(STASH_ANCHORS[1], CustomWindowActionAnchor::None);
        assert_eq!(STASH_ANCHORS[4], CustomWindowActionAnchor::None);
        assert_eq!(STASH_ANCHORS[7], CustomWindowActionAnchor::Bottom);
        assert_eq!(CUSTOM_SIZE_MODES.len(), 3);
        assert_eq!(STASH_SIZE_MODES.len(), 2);

        assert_eq!(
            stash_edge_label(CustomWindowActionAnchor::Left),
            "left edge"
        );
        assert_eq!(
            stash_edge_label(CustomWindowActionAnchor::Right),
            "right edge"
        );
        assert_eq!(
            stash_edge_label(CustomWindowActionAnchor::Bottom),
            "bottom edge"
        );
        assert_eq!(anchor_name(CustomWindowActionAnchor::TopLeft), "Top Left");
        assert_eq!(size_mode_name(CustomWindowActionSizeMode::Custom), "Custom");
        assert_eq!(
            position_mode_name(CustomWindowActionPositionMode::Coordinates),
            "Coordinates"
        );
        assert_eq!(unit_name(CustomWindowActionUnit::Pixels), "Points");
        assert_eq!(EditorKind::Custom.title(), "Custom Action");
        assert_eq!(EditorKind::Cycle.title(), "Cycle Action");
        assert_eq!(EditorKind::Stash.title(), "Stash Action");
        assert_eq!(ActionSlot::Keybind(3).seed(), 1_003);
        assert_eq!(ActionSlot::RadialSlot(0).seed(), 2_000);
        assert_eq!(ActionSlot::Keybind(3).step(2).seed(), 4_302);
    }
}
