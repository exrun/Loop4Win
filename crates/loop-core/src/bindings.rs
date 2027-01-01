//! Bindings: keybinds, gesture bindings and radial menu slots, plus the link
//! resolver that follows links between them.
//!
//! Field names, JSON keys and algorithms follow docs/03-data-model.md §4 and
//! §9.2, which mirror `Keybind.swift`, `GestureBinding.swift`,
//! `RadialMenuBinding.swift` and `BindingLink.swift` in the Swift source.

use crate::action::{BindingLink, BindingLinkKind, BindingTarget, CycleStep, WindowAction};
use crate::direction::WindowDirection;
use crate::keycode::{self, KeyCode, fold_sides};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

/// Base value of the deterministic UUIDs used by the default settings:
/// `00000000-0000-4000-8000-000000000000`.
const DEFAULT_UUID_BASE: u128 = 0x0000_0000_0000_4000_8000_0000_0000_0000;

/// Deterministic UUID for default settings (docs/03 §9.3): `seq` 1 is
/// `00000000-0000-4000-8000-000000000001`.
pub fn default_uuid(seq: u32) -> Uuid {
    Uuid::from_u128(DEFAULT_UUID_BASE | seq as u128)
}

/// Builds a key set from any iterator of key codes.
pub fn key_set(keys: impl IntoIterator<Item = KeyCode>) -> BTreeSet<KeyCode> {
    keys.into_iter().collect()
}

// ---------------------------------------------------------------------------
// Trigger configuration
// ---------------------------------------------------------------------------

/// Right-side partner of a base modifier, as used by `can_match`'s pair table.
fn right_side_of(key: KeyCode) -> Option<KeyCode> {
    match key {
        KeyCode::LeftShift => Some(KeyCode::RightShift),
        KeyCode::LeftControl => Some(KeyCode::RightControl),
        KeyCode::LeftAlt => Some(KeyCode::RightAlt),
        KeyCode::LeftWin => Some(KeyCode::RightWin),
        _ => None,
    }
}

/// The keys that hold Loop open, and whether the side of a modifier matters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerConfiguration {
    /// Trigger keys (`triggerKey` in settings).
    pub keys: BTreeSet<KeyCode>,
    /// `sideDependentTriggerKey` in settings.
    pub is_side_dependent: bool,
}

impl TriggerConfiguration {
    /// Builds a configuration from any iterator of trigger keys.
    pub fn new(keys: impl IntoIterator<Item = KeyCode>, is_side_dependent: bool) -> Self {
        Self {
            keys: keys.into_iter().collect(),
            is_side_dependent,
        }
    }

    /// Builds a configuration from a slice of trigger keys.
    pub fn from_keys(keys: &[KeyCode], is_side_dependent: bool) -> Self {
        Self::new(keys.iter().copied(), is_side_dependent)
    }

    /// The trigger keys with sides folded when the trigger is not side dependent.
    pub fn normalized_keys(&self) -> BTreeSet<KeyCode> {
        if self.is_side_dependent {
            self.keys.clone()
        } else {
            fold_sides(&self.keys)
        }
    }

    /// Whether a keybind's `action_keys` can be matched while this trigger is
    /// held (docs/03 §4.3, `KeybindResolver.TriggerConfiguration.canMatch`).
    pub fn can_match(&self, action_keys: &BTreeSet<KeyCode>) -> bool {
        Self::can_match_keys(&self.keys, self.is_side_dependent, action_keys)
    }

    /// Literal port of `TriggerConfiguration.canMatch(_:)` (docs/03 §9.1 item 5):
    ///
    /// 1. `action_keys` must already be folded to base modifiers;
    /// 2. a non side-dependent trigger only has to be disjoint from `action_keys`;
    /// 3. a side-dependent trigger rejects a key it holds only when the opposite
    ///    side is also held (or when the key has no opposite, such as a
    ///    non-modifier).
    ///
    /// The single-sided case from docs/03 §8 item 5 is implemented literally: a
    /// trigger holding only `LeftShift` still lets `[LeftShift, A]` through.
    pub fn can_match_keys(
        trigger_keys: &BTreeSet<KeyCode>,
        is_side_dependent: bool,
        action_keys: &BTreeSet<KeyCode>,
    ) -> bool {
        if *action_keys != fold_sides(action_keys) {
            return false;
        }
        if !is_side_dependent {
            return action_keys.is_disjoint(&fold_sides(trigger_keys));
        }
        !action_keys.iter().any(|key| {
            trigger_keys.contains(key)
                && right_side_of(*key).is_none_or(|opposite| trigger_keys.contains(&opposite))
        })
    }
}

// ---------------------------------------------------------------------------
// Keybind
// ---------------------------------------------------------------------------

/// The key set two keybinds share when they conflict (docs/03 §4.3).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ConflictKey {
    /// The keys that have to be pressed, with sides folded.
    pub keys: BTreeSet<KeyCode>,
    /// Whether the keybind bypasses the trigger and the trigger is side dependent.
    pub bypasses_side_dependent_trigger: bool,
}

/// Keys that run an action, or the action of a binding it links to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "KeybindRepr")]
pub struct Keybind {
    /// Immutable primary key.
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// Stable, human readable handle used by links and the CLI (`configID`).
    #[serde(rename = "configID", default, skip_serializing_if = "Option::is_none")]
    pub config_id: Option<String>,
    /// The keys pressed on top of the trigger (or alone when bypassing it).
    #[serde(default)]
    pub keys: BTreeSet<KeyCode>,
    /// Whether the keybind runs without the trigger key held.
    #[serde(default)]
    pub bypass_trigger_key: bool,
    /// An action shares the keybind's id, so cycle progress stays its own.
    pub target: BindingTarget,
}

/// Deserialization view of a [`Keybind`]; keeps `target.sharing_id(id)` on read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeybindRepr {
    #[serde(default = "Uuid::new_v4")]
    id: Uuid,
    #[serde(rename = "configID", default)]
    config_id: Option<String>,
    #[serde(default)]
    keys: BTreeSet<KeyCode>,
    #[serde(default)]
    bypass_trigger_key: bool,
    target: BindingTarget,
}

impl From<KeybindRepr> for Keybind {
    fn from(repr: KeybindRepr) -> Self {
        Self::new(
            repr.id,
            repr.config_id,
            repr.keys,
            repr.bypass_trigger_key,
            repr.target,
        )
    }
}

impl Keybind {
    /// Creates a keybind; a direct action target shares the keybind's id.
    pub fn new(
        id: Uuid,
        config_id: Option<String>,
        keys: BTreeSet<KeyCode>,
        bypass_trigger_key: bool,
        target: BindingTarget,
    ) -> Self {
        Self {
            id,
            config_id,
            keys,
            bypass_trigger_key,
            target: target.sharing_id(id),
        }
    }

    /// Convenience constructor taking the keys as a slice.
    pub fn from_keys(
        id: Uuid,
        config_id: Option<String>,
        keys: &[KeyCode],
        bypass_trigger_key: bool,
        target: BindingTarget,
    ) -> Self {
        Self::new(
            id,
            config_id,
            key_set(keys.iter().copied()),
            bypass_trigger_key,
            target,
        )
    }

    /// Whether it has a key besides modifiers, which a keybind needs to run.
    pub fn is_assigned(&self) -> bool {
        self.keys.iter().any(|key| !key.is_modifier())
    }

    /// The full key set that has to be held: the keys alone when bypassing the
    /// trigger, otherwise the trigger plus the keys.
    pub fn effective_keys(&self, trigger_keys: &BTreeSet<KeyCode>) -> BTreeSet<KeyCode> {
        if self.bypass_trigger_key {
            self.keys.clone()
        } else {
            trigger_keys.union(&self.keys).copied().collect()
        }
    }

    /// Whether the keybind can ever match while the trigger is held
    /// (docs/03 §4.3 `Keybind.isMatchable`).
    pub fn is_matchable(&self, trigger_keys: &BTreeSet<KeyCode>, side_dependent: bool) -> bool {
        if !self.is_assigned() {
            return false;
        }
        if self.bypass_trigger_key {
            return self.keys == fold_sides(&self.keys);
        }
        TriggerConfiguration::can_match_keys(trigger_keys, side_dependent, &self.keys)
    }

    /// The key two keybinds share when they conflict, or `None` when this
    /// keybind never matches (docs/03 §4.3 `Keybind.conflictKey`).
    pub fn conflict_key(
        &self,
        trigger_keys: &BTreeSet<KeyCode>,
        side_dependent: bool,
    ) -> Option<ConflictKey> {
        if !self.is_matchable(trigger_keys, side_dependent) {
            return None;
        }

        let trigger = if side_dependent {
            trigger_keys.clone()
        } else {
            fold_sides(trigger_keys)
        };
        let has_two_sided_modifier = trigger.iter().any(|key| {
            matches!(
                key.base_modifier(),
                KeyCode::LeftShift | KeyCode::LeftControl | KeyCode::LeftAlt | KeyCode::LeftWin
            )
        });
        let distinguishes_trigger_side = side_dependent && has_two_sided_modifier;
        let keys = if distinguishes_trigger_side {
            self.keys.clone()
        } else {
            self.effective_keys(&trigger)
        };

        Some(ConflictKey {
            keys: fold_sides(&keys),
            bypasses_side_dependent_trigger: self.bypass_trigger_key && distinguishes_trigger_side,
        })
    }

    /// The ids of every keybind that conflicts with this one, including this
    /// one's id when it conflicts. Empty when nothing else shares its keys.
    ///
    /// Keybinds sharing a [`ConflictKey`] all fail to run, so nothing depends
    /// on their order (docs/03 §4.3).
    pub fn conflicting_ids(
        &self,
        trigger_keys: &BTreeSet<KeyCode>,
        side_dependent: bool,
        others: &[Keybind],
    ) -> Vec<Uuid> {
        let candidates: Vec<&Keybind> = std::iter::once(self)
            .chain(others.iter().filter(|other| other.id != self.id))
            .collect();

        let mut groups: HashMap<ConflictKey, Vec<Uuid>> = HashMap::new();
        for candidate in candidates {
            if let Some(key) = candidate.conflict_key(trigger_keys, side_dependent) {
                groups.entry(key).or_default().push(candidate.id);
            }
        }

        let Some(key) = self.conflict_key(trigger_keys, side_dependent) else {
            return Vec::new();
        };
        let mut ids = groups.remove(&key).unwrap_or_default();
        ids.sort_unstable();
        ids.dedup();
        if ids.len() > 1 { ids } else { Vec::new() }
    }

    /// Every keybind in `keybinds` that shares its keys with another one.
    pub fn all_conflicting_ids(
        keybinds: &[Keybind],
        trigger_keys: &BTreeSet<KeyCode>,
        side_dependent: bool,
    ) -> Vec<Uuid> {
        let mut groups: HashMap<ConflictKey, Vec<Uuid>> = HashMap::new();
        for keybind in keybinds {
            if let Some(key) = keybind.conflict_key(trigger_keys, side_dependent) {
                groups.entry(key).or_default().push(keybind.id);
            }
        }

        let mut ids: Vec<Uuid> = groups
            .into_values()
            .filter(|group| group.len() > 1)
            .flatten()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The action to edit, which is the linked one with its cycle's links kept
    /// (`ActionBinding` + `BindingTarget.editableAction`).
    pub fn editable_action(&self, resolver: &BindingLinkResolver) -> Option<WindowAction> {
        match &self.target {
            BindingTarget::Link { link } => resolver.editable_action(link),
            BindingTarget::Action { action } => Some(action.clone()),
        }
    }

    /// The action the keybind runs, under its own id when it links to another
    /// binding (`ActionBinding.resolvedAction(with:)`). `None` when the link is
    /// broken or leads to a binding that holds no action.
    pub fn resolved_action(&self, resolver: &BindingLinkResolver) -> Option<WindowAction> {
        match &self.target {
            BindingTarget::Link { link } => resolver
                .resolved_action_for(link)
                .map(|action| action.linked(self.id)),
            BindingTarget::Action { action } => Some(resolver.resolving_cycle(action)),
        }
    }
}

// ---------------------------------------------------------------------------
// Gestures
// ---------------------------------------------------------------------------

/// The trigger of a gesture binding.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GestureKind {
    /// Swipe gesture that maps angle to radial menu directional slots.
    RadialMenu,
    /// Directional swipes that trigger a single action.
    SwipeUp,
    SwipeDown,
    SwipeLeft,
    SwipeRight,
    /// Magnify Out (fingers together, scale < 1).
    MagnifyOut,
    /// Magnify In (fingers apart, scale > 1).
    MagnifyIn,
}

impl GestureKind {
    /// Every kind, in the source's `CaseIterable` order.
    pub const ALL: &'static [GestureKind] = &[
        GestureKind::RadialMenu,
        GestureKind::SwipeUp,
        GestureKind::SwipeDown,
        GestureKind::SwipeLeft,
        GestureKind::SwipeRight,
        GestureKind::MagnifyOut,
        GestureKind::MagnifyIn,
    ];

    /// Angle of the gesture's direction in degrees (source
    /// `GestureBinding.Kind.radialMenuAngle`): up −90, right 0, down 90,
    /// left 180; `None` for the radial menu and magnify gestures.
    pub fn radial_menu_angle(self) -> Option<f64> {
        match self {
            Self::SwipeUp => Some(-90.0),
            Self::SwipeRight => Some(0.0),
            Self::SwipeDown => Some(90.0),
            Self::SwipeLeft => Some(180.0),
            Self::RadialMenu | Self::MagnifyOut | Self::MagnifyIn => None,
        }
    }

    /// Whether this is one of the four directional swipes.
    pub fn is_directional_swipe(self) -> bool {
        matches!(
            self,
            Self::SwipeUp | Self::SwipeDown | Self::SwipeLeft | Self::SwipeRight
        )
    }

    /// The kind's name as shown in the settings window.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::RadialMenu => "Both",
            Self::SwipeUp => "Swipe Up",
            Self::SwipeDown => "Swipe Down",
            Self::SwipeLeft => "Swipe Left",
            Self::SwipeRight => "Swipe Right",
            Self::MagnifyOut => "Pinch",
            Self::MagnifyIn => "Spread",
        }
    }
}

/// Where on a window a gesture may start.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivationZone {
    /// Only within the window's title bar.
    #[default]
    Titlebar,
    /// Anywhere on the window.
    Anywhere,
}

impl ActivationZone {
    /// The zone's name as shown in the settings window.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Titlebar => "Title Bar Only",
            Self::Anywhere => "Anywhere",
        }
    }
}

/// What a gesture runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum GestureAction {
    /// Uses the radial menu's actions (`radialMenuActions`).
    RadialMenuActions,
    /// Runs one action or the action of a binding it links to.
    SingleAction { target: BindingTarget },
}

/// A trackpad gesture binding. `kind` is required in v1, unlike the Swift
/// `Kind?` that also models "no gesture picked yet".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureBinding {
    /// Immutable primary key.
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// Stable, human readable handle used by links and the CLI (`configID`).
    #[serde(rename = "configID", default, skip_serializing_if = "Option::is_none")]
    pub config_id: Option<String>,
    /// Number of fingers involved.
    #[serde(default = "default_finger_count")]
    pub finger_count: u32,
    /// Which gesture activates the binding.
    pub kind: GestureKind,
    /// What the gesture runs.
    pub action: GestureAction,
    /// Where the gesture may start (ignored for 2-finger gestures).
    #[serde(default)]
    pub activation_zone: ActivationZone,
}

/// Default finger count of a gesture binding.
fn default_finger_count() -> u32 {
    2
}

impl GestureBinding {
    /// Creates a gesture binding with explicit fields.
    pub fn new(
        id: Uuid,
        config_id: Option<String>,
        finger_count: u32,
        kind: GestureKind,
        action: GestureAction,
        activation_zone: ActivationZone,
    ) -> Self {
        Self {
            id,
            config_id,
            finger_count,
            kind,
            action,
            activation_zone,
        }
    }

    /// What the gesture runs, or `None` when it opens the radial menu.
    pub fn binding_target(&self) -> Option<&BindingTarget> {
        match &self.action {
            GestureAction::RadialMenuActions => None,
            GestureAction::SingleAction { target } => Some(target),
        }
    }

    /// Replaces the target; returns `false` for gestures that open the radial
    /// menu (source `setTarget`).
    pub fn set_target(&mut self, target: BindingTarget) -> bool {
        match self.action {
            GestureAction::RadialMenuActions => false,
            GestureAction::SingleAction { .. } => {
                self.action = GestureAction::SingleAction { target };
                true
            }
        }
    }

    /// Two-finger gestures always activate on the title bar
    /// (`effectiveActivationZone`).
    pub fn effective_activation_zone(&self) -> ActivationZone {
        if self.finger_count <= 2 {
            ActivationZone::Titlebar
        } else {
            self.activation_zone
        }
    }

    /// Whether the gesture is assigned, which a gesture needs to run. `kind` is
    /// required in v1, so this is always `true`; it mirrors `isAssigned` in the
    /// source, where it is `kind != nil`.
    pub fn is_assigned(&self) -> bool {
        true
    }

    /// The gesture's display name: `"N-finger Swipe or Magnify"` for the radial
    /// menu, `"N-finger <kind>"` otherwise.
    pub fn display_name(&self) -> String {
        match self.kind {
            GestureKind::RadialMenu => format!("{}-finger Swipe or Magnify", self.finger_count),
            kind => format!("{}-finger {}", self.finger_count, kind.display_name()),
        }
    }

    /// Two gestures conflict when they have the same finger count and kind. A
    /// swipe or magnify sharing a radial menu's finger count overrides that
    /// direction instead.
    pub fn conflicts_with(&self, other: &GestureBinding) -> bool {
        self.id != other.id
            && self.is_assigned()
            && other.is_assigned()
            && self.finger_count == other.finger_count
            && self.kind == other.kind
    }

    /// The ids of every gesture that conflicts with at least one other gesture.
    pub fn conflicting_ids(gestures: &[GestureBinding]) -> Vec<Uuid> {
        let mut result: Vec<Uuid> = Vec::new();
        for (index, left) in gestures.iter().enumerate() {
            for right in gestures.iter().skip(index + 1) {
                if left.conflicts_with(right) {
                    result.push(left.id);
                    result.push(right.id);
                }
            }
        }
        result.sort_unstable();
        result.dedup();
        result
    }

    /// Gestures that have a trigger and don't conflict with another gesture.
    pub fn active_gestures(gestures: &[GestureBinding]) -> Vec<GestureBinding> {
        let conflicting = Self::conflicting_ids(gestures);
        gestures
            .iter()
            .filter(|gesture| gesture.is_assigned() && !conflicting.contains(&gesture.id))
            .cloned()
            .collect()
    }

    /// Ids of active gestures that take over a direction of an active radial
    /// menu gesture.
    pub fn radial_menu_override_ids(gestures: &[GestureBinding]) -> Vec<Uuid> {
        let active = Self::active_gestures(gestures);
        let radial_finger_counts: BTreeSet<u32> = active
            .iter()
            .filter(|gesture| gesture.kind == GestureKind::RadialMenu)
            .map(|gesture| gesture.finger_count)
            .collect();
        let mut ids: Vec<Uuid> = active
            .iter()
            .filter(|gesture| {
                gesture.kind != GestureKind::RadialMenu
                    && radial_finger_counts.contains(&gesture.finger_count)
            })
            .map(|gesture| gesture.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// The action to edit (`ActionBinding.editableAction`).
    pub fn editable_action(&self, resolver: &BindingLinkResolver) -> Option<WindowAction> {
        match &self.action {
            GestureAction::RadialMenuActions => None,
            GestureAction::SingleAction { target } => match target {
                BindingTarget::Link { link } => resolver.editable_action(link),
                BindingTarget::Action { action } => Some(action.clone()),
            },
        }
    }

    /// The action the gesture runs, under its own id when it links to another
    /// binding. `None` when it opens the radial menu or the link is broken.
    pub fn resolved_action(&self, resolver: &BindingLinkResolver) -> Option<WindowAction> {
        match &self.action {
            GestureAction::RadialMenuActions => None,
            GestureAction::SingleAction { target } => match target {
                BindingTarget::Link { link } => resolver
                    .resolved_action_for(link)
                    .map(|action| action.linked(self.id)),
                BindingTarget::Action { action } => Some(resolver.resolving_cycle(action)),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Radial menu slots
// ---------------------------------------------------------------------------

/// A radial menu slot. Each slot has its own id, so the same action can appear
/// more than once; unlike [`Keybind`], the action keeps an id of its own
/// (docs/03 §9.1 item 8).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RadialMenuBinding {
    /// Immutable primary key of the slot.
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    /// Stable, human readable handle used by links and the CLI (`configID`).
    #[serde(rename = "configID", default, skip_serializing_if = "Option::is_none")]
    pub config_id: Option<String>,
    /// What the slot runs; `target` is written under the JSON key `target`.
    pub target: BindingTarget,
}

impl RadialMenuBinding {
    /// Creates a slot. The target is stored as given: the action keeps its own
    /// id instead of sharing the slot's id.
    pub fn new(id: Uuid, config_id: Option<String>, target: BindingTarget) -> Self {
        Self {
            id,
            config_id,
            target,
        }
    }

    /// The action to edit (`ActionBinding.editableAction`).
    pub fn editable_action(&self, resolver: &BindingLinkResolver) -> Option<WindowAction> {
        match &self.target {
            BindingTarget::Link { link } => resolver.editable_action(link),
            BindingTarget::Action { action } => Some(action.clone()),
        }
    }

    /// The action the slot runs, under the slot's id when it links to another
    /// binding. `None` when the link is broken.
    pub fn resolved_action(&self, resolver: &BindingLinkResolver) -> Option<WindowAction> {
        match &self.target {
            BindingTarget::Link { link } => resolver
                .resolved_action_for(link)
                .map(|action| action.linked(self.id)),
            BindingTarget::Action { action } => Some(resolver.resolving_cycle(action)),
        }
    }
}

// ---------------------------------------------------------------------------
// Link resolver
// ---------------------------------------------------------------------------

/// The runtime identity of a binding: its kind and its immutable `id`.
/// `configID` is not part of it, since it can change or be absent.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct BindingIdentity {
    /// Which kind of binding this is.
    pub kind: BindingLinkKind,
    /// The binding's `id`.
    pub id: Uuid,
}

impl BindingIdentity {
    /// Creates an identity from a kind and an id.
    pub fn new(kind: BindingLinkKind, id: Uuid) -> Self {
        Self { kind, id }
    }
}

/// Follows links between keybinds, gestures and radial menu actions to the
/// action they run (docs/03 §4.4, `BindingLinkResolver`).
///
/// Links never chain: only bindings holding an action of their own can be
/// linked to, so following a link stops after one hop and cannot loop.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BindingLinkResolver {
    /// The keybinds in settings.
    pub keybinds: Vec<Keybind>,
    /// The gestures in settings.
    pub gestures: Vec<GestureBinding>,
    /// The radial menu Loop shows.
    pub radial_menu_actions: Vec<RadialMenuBinding>,
    /// The radial menu saved in settings, which links keep resolving against
    /// while Loop shows the built-in one.
    pub saved_radial_menu_actions: Vec<RadialMenuBinding>,
}

/// One binding's `id`, `configID` and target, for kind-agnostic lookups.
struct BindingEntry<'a> {
    id: Uuid,
    config_id: Option<&'a str>,
    target: Option<&'a BindingTarget>,
}

/// Whether `link_id` refers to the binding with the given `id` and `config_id`
/// (`ActionBinding.isLinked(by:)`): exact `configID`, its `id` as a UUID
/// string, or a `configID` that parses to the same UUID.
fn is_linked_by(id: Uuid, config_id: Option<&str>, reference: &str) -> bool {
    if config_id == Some(reference) {
        return true;
    }
    let Some(uuid) = Uuid::parse_str(reference).ok() else {
        return false;
    };
    if uuid == id {
        return true;
    }
    config_id.and_then(|value| Uuid::parse_str(value).ok()) == Some(uuid)
}

/// Every link a target holds, including the links of its cycle steps.
fn target_links(target: &BindingTarget) -> Vec<&BindingLink> {
    let mut links = Vec::new();
    match target {
        BindingTarget::Link { link } => links.push(link),
        BindingTarget::Action { action } => {
            if let Some(cycle) = &action.cycle {
                for step in cycle {
                    if let BindingTarget::Link { link } = &step.target {
                        links.push(link);
                    }
                }
            }
        }
    }
    links
}

impl BindingLinkResolver {
    /// Creates a resolver. `saved_radial_menu_actions` defaults to
    /// `radial_menu_actions` when `None`.
    pub fn new(
        keybinds: Vec<Keybind>,
        gestures: Vec<GestureBinding>,
        radial_menu_actions: Vec<RadialMenuBinding>,
        saved_radial_menu_actions: Option<Vec<RadialMenuBinding>>,
    ) -> Self {
        let saved = saved_radial_menu_actions.unwrap_or_else(|| radial_menu_actions.clone());
        Self {
            keybinds,
            gestures,
            radial_menu_actions,
            saved_radial_menu_actions: saved,
        }
    }

    fn entries_of(&self, kind: BindingLinkKind) -> Vec<BindingEntry<'_>> {
        match kind {
            BindingLinkKind::Keybind => self
                .keybinds
                .iter()
                .map(|keybind| BindingEntry {
                    id: keybind.id,
                    config_id: keybind.config_id.as_deref(),
                    target: Some(&keybind.target),
                })
                .collect(),
            BindingLinkKind::Gesture => self
                .gestures
                .iter()
                .map(|gesture| BindingEntry {
                    id: gesture.id,
                    config_id: gesture.config_id.as_deref(),
                    target: gesture.binding_target(),
                })
                .collect(),
            BindingLinkKind::RadialMenu => self
                .saved_radial_menu_actions
                .iter()
                .map(|slot| BindingEntry {
                    id: slot.id,
                    config_id: slot.config_id.as_deref(),
                    target: Some(&slot.target),
                })
                .collect(),
        }
    }

    /// The binding a link refers to (`identity(of:)`): first by `configID`,
    /// then by its UUID string, then by any binding the reference matches.
    pub fn identity_of(&self, kind: BindingLinkKind, reference: &str) -> Option<BindingIdentity> {
        let entries = self.entries_of(kind);
        let parsed = Uuid::parse_str(reference).ok();
        let by_config = entries
            .iter()
            .position(|entry| entry.config_id == Some(reference));
        let by_uuid = parsed.and_then(|uuid| entries.iter().position(|entry| entry.id == uuid));
        let by_link = || {
            entries
                .iter()
                .position(|entry| is_linked_by(entry.id, entry.config_id, reference))
        };
        let index = by_config.or(by_uuid).or_else(by_link)?;
        entries
            .get(index)
            .map(|entry| BindingIdentity::new(kind, entry.id))
    }

    /// The target of `identity`, or `None` when the binding is gone. A gesture
    /// that opens the radial menu has no target.
    pub fn target_of(&self, identity: BindingIdentity) -> Option<BindingTarget> {
        self.entries_of(identity.kind)
            .into_iter()
            .find(|entry| entry.id == identity.id)
            .and_then(|entry| entry.target.cloned())
    }

    /// The `configID` of `identity`, if it has one.
    pub fn config_id_of(&self, identity: BindingIdentity) -> Option<String> {
        self.entries_of(identity.kind)
            .into_iter()
            .find(|entry| entry.id == identity.id)
            .and_then(|entry| entry.config_id.map(str::to_string))
    }

    /// The action of the binding `identity` holds itself, which edits through a
    /// link change that binding. `None` when it holds no action of its own
    /// (it is a link, or a gesture that opens the radial menu).
    pub fn editable_action_for(&self, kind: BindingLinkKind, id: Uuid) -> Option<WindowAction> {
        self.target_of(BindingIdentity::new(kind, id))?
            .direct_action()
            .cloned()
    }

    /// The action `link` links to, which edits through the link change
    /// (`editableAction(for:)`).
    pub fn editable_action(&self, link: &BindingLink) -> Option<WindowAction> {
        let identity = self.identity_of(link.kind, &link.reference)?;
        self.editable_action_for(identity.kind, identity.id)
    }

    /// The action `link` links to, with its cycle resolved. `None` when the
    /// linked binding was removed, is itself a link, or opens the radial menu.
    pub fn resolved_action_for(&self, link: &BindingLink) -> Option<WindowAction> {
        self.editable_action(link)
            .map(|action| self.resolving_cycle(&action))
    }

    /// The action a reference of `kind` runs. `reference` is a `configID` or a
    /// UUID string (UUIDs are matched case-insensitively). A binding that is a
    /// link resolves one hop to the action it links to; links never chain.
    pub fn resolved_action(&self, kind: BindingLinkKind, reference: &str) -> Option<WindowAction> {
        let identity = self.identity_of(kind, reference)?;
        match self.target_of(identity)? {
            BindingTarget::Action { action } => Some(self.resolving_cycle(&action)),
            BindingTarget::Link { link } => self.resolved_action_for(&link),
        }
    }

    /// `action` with linked cycle steps swapped for the linked action under the
    /// step's id, so cycle progress follows the step. Steps that lead nowhere
    /// or to a cycle are left out, as cycles don't nest (`resolvingCycle(of:)`).
    pub fn resolving_cycle(&self, action: &WindowAction) -> WindowAction {
        let Some(cycle) = &action.cycle else {
            return action.clone();
        };
        if !cycle
            .iter()
            .any(|step| matches!(&step.target, BindingTarget::Link { .. }))
        {
            return action.clone();
        }

        let mut resolved = action.clone();
        resolved.cycle = Some(
            cycle
                .iter()
                .filter_map(|step| self.resolve_cycle_step(step))
                .collect(),
        );
        resolved
    }

    fn resolve_cycle_step(&self, step: &CycleStep) -> Option<CycleStep> {
        let BindingTarget::Link { link } = &step.target else {
            return Some(step.clone());
        };
        let linked = self.editable_action(link)?;
        if !Self::can_use_as_cycle_step(&linked) {
            return None;
        }
        Some(CycleStep {
            id: step.id,
            target: BindingTarget::Action {
                action: linked.linked(step.id),
            },
        })
    }

    /// Cycle steps only link to a single action that doesn't repeat while held
    /// (`canUseAsCycleStep`).
    pub fn can_use_as_cycle_step(action: &WindowAction) -> bool {
        action.direction != WindowDirection::Cycle && !action.allows_rapid_repeat()
    }

    /// Whether `identity` holds an action usable as a cycle step
    /// (`canBeLinked(fromCycle:)`).
    pub fn can_be_linked_from_cycle(&self, identity: BindingIdentity) -> bool {
        self.target_of(identity)
            .and_then(|target| target.direct_action().cloned())
            .is_some_and(|action| Self::can_use_as_cycle_step(&action))
    }

    /// Only bindings holding an action of their own can be linked to, so links
    /// never chain or loop (`canBeLinked(_:)`).
    pub fn can_be_linked(&self, identity: BindingIdentity) -> bool {
        self.target_of(identity)
            .is_some_and(|target| target.direct_action().is_some())
    }

    /// Every saved binding with its target: keybinds, gestures that don't open
    /// the radial menu, and the saved radial menu slots. Leaves out the
    /// built-in radial menu, which links don't need to rewrite.
    fn saved_bindings_with_targets(&self) -> Vec<(BindingIdentity, &BindingTarget)> {
        let keybinds = self.keybinds.iter().map(|keybind| {
            (
                BindingIdentity::new(BindingLinkKind::Keybind, keybind.id),
                &keybind.target,
            )
        });
        let gestures = self.gestures.iter().filter_map(|gesture| {
            gesture.binding_target().map(|target| {
                (
                    BindingIdentity::new(BindingLinkKind::Gesture, gesture.id),
                    target,
                )
            })
        });
        let slots = self.saved_radial_menu_actions.iter().map(|slot| {
            (
                BindingIdentity::new(BindingLinkKind::RadialMenu, slot.id),
                &slot.target,
            )
        });
        keybinds.chain(gestures).chain(slots).collect()
    }

    /// Every reference links use to reach a binding of `kind`, including
    /// broken ones, collected from the saved bindings (`linkedIDs(of:)`).
    pub fn link_references(&self, kind: BindingLinkKind) -> BTreeSet<String> {
        let mut references = BTreeSet::new();
        for (_, target) in self.saved_bindings_with_targets() {
            for link in target_links(target) {
                if link.kind == kind {
                    references.insert(link.reference.clone());
                }
            }
        }
        references
    }

    /// The bindings whose target, or cycle steps, link to the binding
    /// `(kind, id)`. Broken links are not matched.
    pub fn linked_ids(&self, kind: BindingLinkKind, id: Uuid) -> Vec<BindingIdentity> {
        let target_identity = BindingIdentity::new(kind, id);
        let mut owners = Vec::new();
        for (owner, target) in self.saved_bindings_with_targets() {
            if owner == target_identity {
                continue;
            }
            let links_here = target_links(target)
                .into_iter()
                .any(|link| self.identity_of(link.kind, &link.reference) == Some(target_identity));
            if links_here {
                owners.push(owner);
            }
        }
        owners
    }
}

// ---------------------------------------------------------------------------
// Defaults
// ---------------------------------------------------------------------------

/// Builds an action with an explicit id, so defaults stay deterministic.
fn action_with_id(direction: WindowDirection, id: Uuid) -> WindowAction {
    WindowAction::new(direction).with_id(id)
}

/// Builds a cycle action with an explicit id, name and fixed step ids.
fn cycle_with_id(id: Uuid, name: &str, steps: &[(u32, WindowDirection)]) -> WindowAction {
    let mut action = WindowAction::new(WindowDirection::Cycle).with_id(id);
    action.name = Some(name.to_string());
    action.cycle = Some(
        steps
            .iter()
            .map(|(seq, direction)| {
                CycleStep::from_action(WindowAction::new(*direction).with_id(default_uuid(*seq)))
            })
            .collect(),
    );
    action
}

/// Builds a radial menu slot from a deterministic slot id and an action.
fn radial_slot(slot_seq: u32, config_id: &str, action: WindowAction) -> RadialMenuBinding {
    RadialMenuBinding::new(
        default_uuid(slot_seq),
        Some(config_id.to_string()),
        BindingTarget::Action { action },
    )
}

/// The 10 default keybinds (docs/03 §6, `Keybind.swift:184-227`), in source
/// order. Slot ids are `default_uuid(1..=10)`; cycle step ids are
/// `default_uuid(101..=112)`. None of them bypass the trigger.
pub fn default_keybinds() -> Vec<Keybind> {
    use WindowDirection as D;

    let mut keybinds = Vec::with_capacity(10);
    for (index, (config_id, keys)) in keycode::default_keybind_keys().into_iter().enumerate() {
        let id = default_uuid(index as u32 + 1);
        let action = match config_id {
            "maximize" => action_with_id(D::Maximize, id),
            "center" => action_with_id(D::Center, id),
            "top-cycle" => cycle_with_id(
                id,
                "Top Cycle",
                &[
                    (101, D::TopHalf),
                    (102, D::TopThird),
                    (103, D::TopTwoThirds),
                ],
            ),
            "bottom-cycle" => cycle_with_id(
                id,
                "Bottom Cycle",
                &[
                    (104, D::BottomHalf),
                    (105, D::BottomThird),
                    (106, D::BottomTwoThirds),
                ],
            ),
            "right-cycle" => cycle_with_id(
                id,
                "Right Cycle",
                &[
                    (107, D::RightHalf),
                    (108, D::RightThird),
                    (109, D::RightTwoThirds),
                ],
            ),
            "left-cycle" => cycle_with_id(
                id,
                "Left Cycle",
                &[
                    (110, D::LeftHalf),
                    (111, D::LeftThird),
                    (112, D::LeftTwoThirds),
                ],
            ),
            "top-left-quarter" => action_with_id(D::TopLeftQuarter, id),
            "top-right-quarter" => action_with_id(D::TopRightQuarter, id),
            "bottom-right-quarter" => action_with_id(D::BottomRightQuarter, id),
            "bottom-left-quarter" => action_with_id(D::BottomLeftQuarter, id),
            _ => action_with_id(D::NoAction, id),
        };

        keybinds.push(Keybind::new(
            id,
            Some(config_id.to_string()),
            key_set(keys),
            false,
            BindingTarget::Action { action },
        ));
    }
    keybinds
}

/// The 9 default radial menu slots (docs/03 §6, `RadialMenuBinding.swift:50-75`),
/// in source order. Slot ids are `default_uuid(11..=19)`, the actions keep their
/// own ids `default_uuid(21..=29)`, and cycle step ids are
/// `default_uuid(201..=214)`.
pub fn default_radial_menu_actions() -> Vec<RadialMenuBinding> {
    use WindowDirection as D;

    vec![
        radial_slot(
            11,
            "top-cycle",
            cycle_with_id(
                default_uuid(21),
                "Top Cycle",
                &[
                    (201, D::TopHalf),
                    (202, D::TopThird),
                    (203, D::TopTwoThirds),
                ],
            ),
        ),
        radial_slot(
            12,
            "top-right-quarter",
            action_with_id(D::TopRightQuarter, default_uuid(22)),
        ),
        radial_slot(
            13,
            "right-cycle",
            cycle_with_id(
                default_uuid(23),
                "Right Cycle",
                &[
                    (204, D::RightHalf),
                    (205, D::RightThird),
                    (206, D::RightTwoThirds),
                ],
            ),
        ),
        radial_slot(
            14,
            "bottom-right-quarter",
            action_with_id(D::BottomRightQuarter, default_uuid(24)),
        ),
        radial_slot(
            15,
            "bottom-cycle",
            cycle_with_id(
                default_uuid(25),
                "Bottom Cycle",
                &[
                    (207, D::BottomHalf),
                    (208, D::BottomThird),
                    (209, D::BottomTwoThirds),
                ],
            ),
        ),
        radial_slot(
            16,
            "bottom-left-quarter",
            action_with_id(D::BottomLeftQuarter, default_uuid(26)),
        ),
        radial_slot(
            17,
            "left-cycle",
            cycle_with_id(
                default_uuid(27),
                "Left Cycle",
                &[
                    (210, D::LeftHalf),
                    (211, D::LeftThird),
                    (212, D::LeftTwoThirds),
                ],
            ),
        ),
        radial_slot(
            18,
            "top-left-quarter",
            action_with_id(D::TopLeftQuarter, default_uuid(28)),
        ),
        radial_slot(
            19,
            "maximize-macos-center",
            cycle_with_id(
                default_uuid(29),
                "Maximize + macOS Center",
                &[(213, D::Maximize), (214, D::MacOSCenter)],
            ),
        ),
    ]
}

/// The single default gesture binding (docs/03 §6, `GestureBinding.swift:212-220`):
/// 2-finger radial menu, title bar activation zone.
pub fn default_gestures() -> Vec<GestureBinding> {
    vec![GestureBinding::new(
        default_uuid(20),
        None,
        2,
        GestureKind::RadialMenu,
        GestureAction::RadialMenuActions,
        ActivationZone::Titlebar,
    )]
}

/// The radial menu Loop actually shows (`RadialMenuBinding.userConfigured`):
/// the saved slots when customization is enabled and they are non-empty,
/// otherwise the built-in defaults.
pub fn user_configured_radial_menu(
    enable: bool,
    saved: Option<Vec<RadialMenuBinding>>,
) -> Vec<RadialMenuBinding> {
    match (enable, saved) {
        (true, Some(actions)) if !actions.is_empty() => actions,
        _ => default_radial_menu_actions(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(keys: &[KeyCode]) -> BTreeSet<KeyCode> {
        key_set(keys.iter().copied())
    }

    fn identity(kind: BindingLinkKind, seq: u32) -> BindingIdentity {
        BindingIdentity::new(kind, default_uuid(seq))
    }

    fn keybind_with_action(seq: u32, config_id: Option<&str>, action: WindowAction) -> Keybind {
        Keybind::new(
            default_uuid(seq),
            config_id.map(str::to_string),
            keys(&[KeyCode::F1]),
            false,
            BindingTarget::Action { action },
        )
    }

    fn link_keybind(seq: u32, config_id: Option<&str>, reference: &str) -> Keybind {
        Keybind::new(
            default_uuid(seq),
            config_id.map(str::to_string),
            keys(&[KeyCode::F2]),
            false,
            BindingTarget::Link {
                link: BindingLink {
                    kind: BindingLinkKind::Keybind,
                    reference: reference.to_string(),
                },
            },
        )
    }

    #[test]
    fn default_uuid_is_deterministic() {
        assert_eq!(
            default_uuid(1).to_string(),
            "00000000-0000-4000-8000-000000000001"
        );
        assert_eq!(
            default_uuid(214).to_string(),
            "00000000-0000-4000-8000-0000000000d6"
        );
        assert_eq!(
            default_uuid(0).to_string(),
            "00000000-0000-4000-8000-000000000000"
        );
    }

    #[test]
    fn can_match_rejects_right_side_modifier_action_keys() {
        let trigger = keys(&[KeyCode::RightAlt]);
        // Action keys must already be folded to base modifiers.
        assert!(!TriggerConfiguration::can_match_keys(
            &trigger,
            true,
            &keys(&[KeyCode::RightShift, KeyCode::A])
        ));
        assert!(!TriggerConfiguration::can_match_keys(
            &trigger,
            true,
            &keys(&[KeyCode::RightAlt])
        ));
        assert!(TriggerConfiguration::can_match_keys(
            &trigger,
            true,
            &keys(&[KeyCode::LeftShift, KeyCode::A])
        ));
    }

    #[test]
    fn can_match_non_side_dependent_is_disjoint_from_folded_trigger() {
        let trigger = keys(&[KeyCode::RightAlt]);
        // Folding makes the right Alt trigger the left Alt base modifier.
        assert!(!TriggerConfiguration::can_match_keys(
            &trigger,
            false,
            &keys(&[KeyCode::LeftAlt, KeyCode::A])
        ));
        assert!(TriggerConfiguration::can_match_keys(
            &trigger,
            false,
            &keys(&[KeyCode::A])
        ));
        assert!(TriggerConfiguration::can_match_keys(
            &trigger,
            false,
            &keys(&[KeyCode::LeftShift, KeyCode::A])
        ));
    }

    #[test]
    fn can_match_side_dependent_literal_rules() {
        // docs/03 §8 item 5, locked literally: a single-sided trigger lets the
        // same-sided modifier through `can_match`.
        let left_shift_only = keys(&[KeyCode::LeftShift]);
        assert!(TriggerConfiguration::can_match_keys(
            &left_shift_only,
            true,
            &keys(&[KeyCode::LeftShift, KeyCode::A])
        ));
        // With both sides in the trigger the modifier is rejected.
        let both_shifts = keys(&[KeyCode::LeftShift, KeyCode::RightShift]);
        assert!(!TriggerConfiguration::can_match_keys(
            &both_shifts,
            true,
            &keys(&[KeyCode::LeftShift, KeyCode::A])
        ));
        // A key with no opposite side in the trigger is fine.
        assert!(TriggerConfiguration::can_match_keys(
            &both_shifts,
            true,
            &keys(&[KeyCode::A])
        ));
        // A non-modifier held by the trigger always rejects.
        let space_trigger = keys(&[KeyCode::Space]);
        assert!(!TriggerConfiguration::can_match_keys(
            &space_trigger,
            true,
            &keys(&[KeyCode::Space, KeyCode::A])
        ));
    }

    #[test]
    fn trigger_configuration_helpers() {
        let trigger = TriggerConfiguration::from_keys(&[KeyCode::RightAlt], false);
        assert_eq!(trigger.normalized_keys(), keys(&[KeyCode::LeftAlt]));
        assert!(trigger.can_match(&keys(&[KeyCode::A])));
        let side_dependent = TriggerConfiguration::new([KeyCode::RightAlt], true);
        assert_eq!(side_dependent.normalized_keys(), keys(&[KeyCode::RightAlt]));
        assert!(side_dependent.can_match(&keys(&[KeyCode::A])));
    }

    #[test]
    fn keybind_assignment_and_effective_keys() {
        let trigger = keys(&[KeyCode::RightAlt]);
        let modifiers_only = Keybind::from_keys(
            default_uuid(1),
            None,
            &[KeyCode::LeftShift],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert!(!modifiers_only.is_assigned());

        let space = Keybind::from_keys(
            default_uuid(2),
            None,
            &[KeyCode::Space],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert!(space.is_assigned());
        assert_eq!(
            space.effective_keys(&trigger),
            keys(&[KeyCode::RightAlt, KeyCode::Space])
        );

        let bypass = Keybind::from_keys(
            default_uuid(3),
            None,
            &[KeyCode::Space],
            true,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert_eq!(bypass.effective_keys(&trigger), keys(&[KeyCode::Space]));
    }

    #[test]
    fn keybind_shares_id_with_direct_action() {
        let keybind = Keybind::new(
            default_uuid(7),
            Some("maximize".into()),
            keys(&[KeyCode::Space]),
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        let action = keybind.target.direct_action().unwrap();
        assert_eq!(action.id, keybind.id);
        assert_eq!(
            keybind.target,
            keybind.target.clone().sharing_id(keybind.id)
        );
    }

    #[test]
    fn keybind_is_matchable_rules() {
        let trigger = keys(&[KeyCode::RightAlt]);
        let plain = Keybind::from_keys(
            default_uuid(1),
            None,
            &[KeyCode::Space],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert!(plain.is_matchable(&trigger, true));
        assert!(plain.is_matchable(&trigger, false));

        let unassigned = Keybind::from_keys(
            default_uuid(2),
            None,
            &[KeyCode::LeftShift],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert!(!unassigned.is_matchable(&trigger, true));

        // Trigger modifiers inside the keys collide with the trigger.
        let collides = Keybind::from_keys(
            default_uuid(3),
            None,
            &[KeyCode::LeftAlt, KeyCode::Space],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert!(!collides.is_matchable(&trigger, false));
        // Side dependent triggers only reject a modifier when both sides are held.
        assert!(collides.is_matchable(&trigger, true));
        let both_alts = keys(&[KeyCode::LeftAlt, KeyCode::RightAlt]);
        assert!(!collides.is_matchable(&both_alts, true));

        // Bypassing keybinds must be folded to base modifiers.
        let folded_bypass = Keybind::from_keys(
            default_uuid(4),
            None,
            &[KeyCode::LeftShift, KeyCode::Space],
            true,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert!(folded_bypass.is_matchable(&trigger, true));
        let unfolded_bypass = Keybind::from_keys(
            default_uuid(5),
            None,
            &[KeyCode::RightShift, KeyCode::Space],
            true,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert!(!unfolded_bypass.is_matchable(&trigger, true));
    }

    #[test]
    fn conflict_key_uses_effective_keys_when_trigger_side_does_not_matter() {
        let trigger = keys(&[KeyCode::RightAlt]);
        let plain = Keybind::from_keys(
            default_uuid(1),
            None,
            &[KeyCode::Space],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );

        // Side dependent: the trigger is a two-sided modifier, so raw keys are used.
        let key = plain.conflict_key(&trigger, true).unwrap();
        assert_eq!(key.keys, keys(&[KeyCode::Space]));
        assert!(!key.bypasses_side_dependent_trigger);

        // Not side dependent: the folded trigger joins the key set.
        let key = plain.conflict_key(&trigger, false).unwrap();
        assert_eq!(key.keys, keys(&[KeyCode::LeftAlt, KeyCode::Space]));
        assert!(!key.bypasses_side_dependent_trigger);
    }

    #[test]
    fn conflict_key_distinguishes_bypass_and_side() {
        let trigger = keys(&[KeyCode::RightAlt]);
        let plain = Keybind::from_keys(
            default_uuid(1),
            None,
            &[KeyCode::Space],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        let bypass = Keybind::from_keys(
            default_uuid(2),
            None,
            &[KeyCode::Space],
            true,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );

        // Side dependent trigger: both share raw keys but differ in bypassing it.
        assert_ne!(
            plain.conflict_key(&trigger, true),
            bypass.conflict_key(&trigger, true)
        );
        assert!(
            bypass
                .conflict_key(&trigger, true)
                .unwrap()
                .bypasses_side_dependent_trigger
        );
        // Not side dependent: the bypassing keybind drops the trigger from its
        // keys while the other one keeps it, so they no longer conflict.
        assert_ne!(
            plain.conflict_key(&trigger, false),
            bypass.conflict_key(&trigger, false)
        );
        assert_eq!(
            bypass.conflict_key(&trigger, false).unwrap().keys,
            keys(&[KeyCode::Space])
        );
    }

    #[test]
    fn conflict_key_needs_a_modifier_backed_trigger_to_distinguish_sides() {
        // A trigger made of a non-modifier key has no two-sided modifier.
        let trigger = keys(&[KeyCode::Space]);
        let plain = Keybind::from_keys(
            default_uuid(1),
            None,
            &[KeyCode::A],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        let key = plain.conflict_key(&trigger, true).unwrap();
        assert_eq!(key.keys, keys(&[KeyCode::Space, KeyCode::A]));

        // Keybinds the trigger rejects are not part of any conflict group.
        let collides = Keybind::from_keys(
            default_uuid(2),
            None,
            &[KeyCode::Space, KeyCode::A],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert!(collides.conflict_key(&trigger, true).is_none());
    }

    #[test]
    fn conflicting_ids_reports_whole_group() {
        let trigger = keys(&[KeyCode::RightAlt]);
        let first = Keybind::from_keys(
            default_uuid(1),
            Some("first".into()),
            &[KeyCode::Space],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        let second = Keybind::from_keys(
            default_uuid(2),
            Some("second".into()),
            &[KeyCode::Space],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Center),
            },
        );
        let third = Keybind::from_keys(
            default_uuid(3),
            Some("third".into()),
            &[KeyCode::Return],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Center),
            },
        );

        let others = vec![second.clone(), third.clone()];
        let ids = first.conflicting_ids(&trigger, true, &others);
        assert_eq!(ids, vec![default_uuid(1), default_uuid(2)]);
        // Passing a list that already contains `self` does not double count.
        let all = vec![first.clone(), second.clone(), third.clone()];
        assert_eq!(
            first.conflicting_ids(&trigger, true, &all),
            vec![default_uuid(1), default_uuid(2)]
        );
        assert!(third.conflicting_ids(&trigger, true, &others).is_empty());

        assert_eq!(
            Keybind::all_conflicting_ids(&all, &trigger, true),
            vec![default_uuid(1), default_uuid(2)]
        );
    }

    #[test]
    fn default_keybinds_have_no_conflicts() {
        let keybinds = default_keybinds();
        for side_dependent in [true, false] {
            let trigger = keys(&[KeyCode::RightAlt]);
            assert!(Keybind::all_conflicting_ids(&keybinds, &trigger, side_dependent).is_empty());
            for keybind in &keybinds {
                assert!(
                    keybind.is_matchable(&trigger, side_dependent),
                    "{:?}",
                    keybind.config_id
                );
            }
        }
    }

    #[test]
    fn keybind_json_shape() {
        let keybind = Keybind::new(
            default_uuid(1),
            Some("maximize".into()),
            keys(&[KeyCode::Space]),
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        let value = serde_json::to_value(&keybind).unwrap();
        assert_eq!(value["id"], "00000000-0000-4000-8000-000000000001");
        assert_eq!(value["configID"], "maximize");
        assert_eq!(value["keys"], serde_json::json!(["Space"]));
        assert_eq!(value["bypassTriggerKey"], false);
        assert_eq!(value["target"]["type"], "action");
        assert_eq!(value["target"]["action"]["direction"], "Maximize");
        assert_eq!(
            value["target"]["action"]["id"],
            "00000000-0000-4000-8000-000000000001"
        );

        let back: Keybind = serde_json::from_value(value).unwrap();
        assert_eq!(back, keybind);
    }

    #[test]
    fn keybind_json_defaults_and_omitted_config_id() {
        let json = r#"{
            "id": "00000000-0000-4000-8000-000000000009",
            "keys": ["Space"],
            "target": {"type":"action","action":{"direction":"Maximize"}}
        }"#;
        let keybind: Keybind = serde_json::from_str(json).unwrap();
        assert!(keybind.config_id.is_none());
        assert!(!keybind.bypass_trigger_key);
        // A direct action always shares the keybind's id, even when it was
        // written with another one.
        assert_eq!(keybind.target.direct_action().unwrap().id, keybind.id);

        let value = serde_json::to_value(&keybind).unwrap();
        assert!(value.get("configID").is_none());
    }

    #[test]
    fn keybind_json_link_target() {
        let keybind = link_keybind(4, Some("linked"), "maximize");
        let value = serde_json::to_value(&keybind).unwrap();
        assert_eq!(value["target"]["type"], "link");
        assert_eq!(value["target"]["link"]["kind"], "keybind");
        assert_eq!(value["target"]["link"]["ref"], "maximize");
        let back: Keybind = serde_json::from_value(value).unwrap();
        assert_eq!(back, keybind);
    }

    #[test]
    fn gesture_kind_values() {
        assert_eq!(GestureKind::SwipeUp.radial_menu_angle(), Some(-90.0));
        assert_eq!(GestureKind::SwipeRight.radial_menu_angle(), Some(0.0));
        assert_eq!(GestureKind::SwipeDown.radial_menu_angle(), Some(90.0));
        assert_eq!(GestureKind::SwipeLeft.radial_menu_angle(), Some(180.0));
        assert_eq!(GestureKind::RadialMenu.radial_menu_angle(), None);
        assert_eq!(GestureKind::MagnifyOut.radial_menu_angle(), None);
        assert_eq!(GestureKind::MagnifyIn.radial_menu_angle(), None);

        assert!(GestureKind::SwipeLeft.is_directional_swipe());
        assert!(!GestureKind::RadialMenu.is_directional_swipe());
        assert!(!GestureKind::MagnifyOut.is_directional_swipe());

        assert_eq!(GestureKind::RadialMenu.display_name(), "Both");
        assert_eq!(GestureKind::MagnifyOut.display_name(), "Pinch");
        assert_eq!(GestureKind::MagnifyIn.display_name(), "Spread");
        assert_eq!(ActivationZone::Titlebar.display_name(), "Title Bar Only");

        assert_eq!(
            serde_json::to_string(&GestureKind::RadialMenu).unwrap(),
            "\"radialMenu\""
        );
        assert_eq!(
            serde_json::to_string(&GestureKind::MagnifyIn).unwrap(),
            "\"magnifyIn\""
        );
        for kind in GestureKind::ALL {
            let json = serde_json::to_string(kind).unwrap();
            let back: GestureKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, *kind);
        }
    }

    #[test]
    fn gesture_json_shape_radial_menu() {
        let gesture = GestureBinding::new(
            default_uuid(20),
            None,
            2,
            GestureKind::RadialMenu,
            GestureAction::RadialMenuActions,
            ActivationZone::Titlebar,
        );
        let value = serde_json::to_value(&gesture).unwrap();
        assert_eq!(value["id"], "00000000-0000-4000-8000-000000000014");
        assert_eq!(value["fingerCount"], 2);
        assert_eq!(value["kind"], "radialMenu");
        assert_eq!(
            value["action"],
            serde_json::json!({"type": "radialMenuActions"})
        );
        assert_eq!(value["activationZone"], "titlebar");
        assert!(value.get("configID").is_none());
        let back: GestureBinding = serde_json::from_value(value).unwrap();
        assert_eq!(back, gesture);
    }

    #[test]
    fn gesture_json_shape_single_action_and_defaults() {
        let json = r#"{
            "id": "00000000-0000-4000-8000-000000000021",
            "configID": "three-finger-swipe-left",
            "fingerCount": 3,
            "kind": "swipeLeft",
            "action": {"type": "singleAction", "target": {"type": "link", "link": {"kind": "keybind", "ref": "maximize"}}},
            "activationZone": "anywhere"
        }"#;
        let gesture: GestureBinding = serde_json::from_str(json).unwrap();
        assert_eq!(
            gesture.config_id.as_deref(),
            Some("three-finger-swipe-left")
        );
        assert_eq!(gesture.finger_count, 3);
        assert_eq!(gesture.kind, GestureKind::SwipeLeft);
        assert_eq!(gesture.activation_zone, ActivationZone::Anywhere);
        assert_eq!(gesture.display_name(), "3-finger Swipe Left");
        assert!(matches!(
            gesture.binding_target(),
            Some(BindingTarget::Link { .. })
        ));

        // Missing optional fields fall back to the documented defaults.
        let minimal = r#"{
            "kind": "radialMenu",
            "action": {"type": "radialMenuActions"}
        }"#;
        let gesture: GestureBinding = serde_json::from_str(minimal).unwrap();
        assert_eq!(gesture.finger_count, 2);
        assert_eq!(gesture.activation_zone, ActivationZone::Titlebar);
        assert!(gesture.config_id.is_none());
        assert!(gesture.binding_target().is_none());
        assert!(gesture.is_assigned());
    }

    #[test]
    fn gesture_effective_zone_and_display_name() {
        let mut gesture = GestureBinding::new(
            default_uuid(30),
            None,
            2,
            GestureKind::RadialMenu,
            GestureAction::RadialMenuActions,
            ActivationZone::Anywhere,
        );
        assert_eq!(
            gesture.effective_activation_zone(),
            ActivationZone::Titlebar
        );
        assert_eq!(gesture.display_name(), "2-finger Swipe or Magnify");

        gesture.finger_count = 3;
        assert_eq!(
            gesture.effective_activation_zone(),
            ActivationZone::Anywhere
        );
        assert_eq!(gesture.display_name(), "3-finger Swipe or Magnify");

        gesture.kind = GestureKind::MagnifyOut;
        assert_eq!(gesture.display_name(), "3-finger Pinch");
    }

    #[test]
    fn gesture_set_target_only_for_single_actions() {
        let mut radial = default_gestures().remove(0);
        let target = BindingTarget::Action {
            action: WindowAction::new(WindowDirection::Maximize),
        };
        assert!(!radial.set_target(target.clone()));
        assert!(radial.binding_target().is_none());

        let mut single = GestureBinding::new(
            default_uuid(31),
            None,
            3,
            GestureKind::SwipeUp,
            GestureAction::SingleAction {
                target: BindingTarget::Action {
                    action: WindowAction::new(WindowDirection::Center),
                },
            },
            ActivationZone::Anywhere,
        );
        assert!(single.set_target(target.clone()));
        assert_eq!(single.binding_target(), Some(&target));
        assert!(
            single
                .resolved_action(&BindingLinkResolver::default())
                .is_some()
        );
    }

    #[test]
    fn gesture_conflicts_active_and_radial_overrides() {
        let radial = default_gestures().remove(0); // 2-finger radial menu
        let swipe_left = GestureBinding::new(
            default_uuid(32),
            None,
            2,
            GestureKind::SwipeLeft,
            GestureAction::RadialMenuActions,
            ActivationZone::Titlebar,
        );
        let mut conflicting_a = GestureBinding::new(
            default_uuid(33),
            None,
            3,
            GestureKind::SwipeUp,
            GestureAction::RadialMenuActions,
            ActivationZone::Titlebar,
        );
        let mut conflicting_b = GestureBinding::new(
            default_uuid(34),
            None,
            3,
            GestureKind::SwipeUp,
            GestureAction::RadialMenuActions,
            ActivationZone::Titlebar,
        );

        assert!(!radial.conflicts_with(&swipe_left));
        assert!(conflicting_a.conflicts_with(&conflicting_b));
        assert!(!conflicting_a.conflicts_with(&conflicting_a));

        let gestures = vec![
            radial.clone(),
            swipe_left.clone(),
            conflicting_a.clone(),
            conflicting_b.clone(),
        ];
        assert_eq!(
            GestureBinding::conflicting_ids(&gestures),
            vec![default_uuid(33), default_uuid(34)]
        );
        let active = GestureBinding::active_gestures(&gestures);
        assert_eq!(active.len(), 2);
        assert_eq!(active[0].id, default_uuid(20));
        assert_eq!(active[1].id, default_uuid(32));
        // A swipe sharing an active radial menu's finger count overrides it.
        assert_eq!(
            GestureBinding::radial_menu_override_ids(&gestures),
            vec![default_uuid(32)]
        );

        // Without an active radial menu gesture nothing overrides it.
        conflicting_a.finger_count = 4;
        conflicting_b.finger_count = 4;
        let gestures = vec![swipe_left, conflicting_a, conflicting_b];
        assert!(GestureBinding::radial_menu_override_ids(&gestures).is_empty());
    }

    #[test]
    fn radial_menu_binding_keeps_its_action_id() {
        let action = WindowAction::new(WindowDirection::Maximize).with_id(default_uuid(50));
        let slot = RadialMenuBinding::new(
            default_uuid(51),
            Some("maximize".into()),
            BindingTarget::Action {
                action: action.clone(),
            },
        );
        assert_ne!(slot.id, action.id);
        assert_eq!(slot.target.direct_action(), Some(&action));
        assert_eq!(
            slot.editable_action(&BindingLinkResolver::default()),
            Some(action)
        );
    }

    #[test]
    fn radial_menu_binding_json_shape() {
        let slot = default_radial_menu_actions().remove(0);
        let value = serde_json::to_value(&slot).unwrap();
        assert_eq!(value["id"], "00000000-0000-4000-8000-00000000000b");
        assert_eq!(value["configID"], "top-cycle");
        assert_eq!(value["target"]["type"], "action");
        assert_eq!(value["target"]["action"]["name"], "Top Cycle");
        assert_eq!(
            value["target"]["action"]["id"],
            "00000000-0000-4000-8000-000000000015"
        );
        let back: RadialMenuBinding = serde_json::from_value(value).unwrap();
        assert_eq!(back, slot);
    }

    #[test]
    fn default_keybinds_match_the_document() {
        let keybinds = default_keybinds();
        assert_eq!(keybinds.len(), 10);
        let config_ids: Vec<&str> = keybinds
            .iter()
            .map(|keybind| keybind.config_id.as_deref().unwrap())
            .collect();
        assert_eq!(
            config_ids,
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

        let table = keycode::default_keybind_keys();
        for (index, keybind) in keybinds.iter().enumerate() {
            assert_eq!(keybind.id, default_uuid(index as u32 + 1));
            assert_eq!(keybind.keys, key_set(table[index].1.clone()));
            assert!(!keybind.bypass_trigger_key);
            let action = keybind.target.direct_action().unwrap();
            assert_eq!(action.id, keybind.id);
        }

        let maximize = keybinds[0].target.direct_action().unwrap();
        assert_eq!(maximize.direction, WindowDirection::Maximize);
        let center = keybinds[1].target.direct_action().unwrap();
        assert_eq!(center.direction, WindowDirection::Center);

        let top_cycle = keybinds[2].target.direct_action().unwrap();
        assert_eq!(top_cycle.direction, WindowDirection::Cycle);
        assert_eq!(top_cycle.name.as_deref(), Some("Top Cycle"));
        let steps = top_cycle.cycle.as_ref().unwrap();
        assert_eq!(steps.len(), 3);
        let directions: Vec<WindowDirection> = steps
            .iter()
            .map(|step| step.target.direct_action().unwrap().direction)
            .collect();
        assert_eq!(
            directions,
            vec![
                WindowDirection::TopHalf,
                WindowDirection::TopThird,
                WindowDirection::TopTwoThirds
            ]
        );
        let step_ids: Vec<Uuid> = steps.iter().map(|step| step.id).collect();
        assert_eq!(
            step_ids,
            vec![default_uuid(101), default_uuid(102), default_uuid(103)]
        );
        for step in steps {
            assert_eq!(step.target.direct_action().unwrap().id, step.id);
        }

        let right_cycle = keybinds[4].target.direct_action().unwrap();
        assert_eq!(right_cycle.name.as_deref(), Some("Right Cycle"));
        assert_eq!(right_cycle.cycle.as_ref().unwrap()[0].id, default_uuid(107));
        let left_cycle = keybinds[5].target.direct_action().unwrap();
        assert_eq!(left_cycle.name.as_deref(), Some("Left Cycle"));
        assert_eq!(left_cycle.cycle.as_ref().unwrap()[2].id, default_uuid(112));
        let bottom_cycle = keybinds[3].target.direct_action().unwrap();
        assert_eq!(bottom_cycle.name.as_deref(), Some("Bottom Cycle"));
        assert_eq!(
            bottom_cycle.cycle.as_ref().unwrap()[1].id,
            default_uuid(105)
        );

        assert_eq!(
            keybinds[9].target.direct_action().unwrap().direction,
            WindowDirection::BottomLeftQuarter
        );
    }

    #[test]
    fn default_radial_menu_actions_match_the_document() {
        let slots = default_radial_menu_actions();
        assert_eq!(slots.len(), 9);
        let config_ids: Vec<&str> = slots
            .iter()
            .map(|slot| slot.config_id.as_deref().unwrap())
            .collect();
        assert_eq!(
            config_ids,
            vec![
                "top-cycle",
                "top-right-quarter",
                "right-cycle",
                "bottom-right-quarter",
                "bottom-cycle",
                "bottom-left-quarter",
                "left-cycle",
                "top-left-quarter",
                "maximize-macos-center",
            ]
        );

        for (index, slot) in slots.iter().enumerate() {
            assert_eq!(slot.id, default_uuid(11 + index as u32));
            let action = slot.target.direct_action().unwrap();
            assert_eq!(action.id, default_uuid(21 + index as u32));
            // Slots never share their id with the action they hold.
            assert_ne!(action.id, slot.id);
        }

        assert_eq!(
            slots[1].target.direct_action().unwrap().direction,
            WindowDirection::TopRightQuarter
        );
        assert_eq!(
            slots[3].target.direct_action().unwrap().direction,
            WindowDirection::BottomRightQuarter
        );
        assert_eq!(
            slots[5].target.direct_action().unwrap().direction,
            WindowDirection::BottomLeftQuarter
        );
        assert_eq!(
            slots[7].target.direct_action().unwrap().direction,
            WindowDirection::TopLeftQuarter
        );

        let mut step_ids = Vec::new();
        for slot in &slots {
            let action = slot.target.direct_action().unwrap();
            if let Some(steps) = &action.cycle {
                for step in steps {
                    step_ids.push(step.id);
                    assert_eq!(step.target.direct_action().unwrap().id, step.id);
                }
            }
        }
        let expected: Vec<Uuid> = (201..=214).map(default_uuid).collect();
        assert_eq!(step_ids, expected);

        let last = slots[8].target.direct_action().unwrap();
        assert_eq!(last.direction, WindowDirection::Cycle);
        assert_eq!(last.name.as_deref(), Some("Maximize + macOS Center"));
        let steps = last.cycle.as_ref().unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(
            steps[0].target.direct_action().unwrap().direction,
            WindowDirection::Maximize
        );
        assert_eq!(
            steps[1].target.direct_action().unwrap().direction,
            WindowDirection::MacOSCenter
        );

        let top_cycle = slots[0].target.direct_action().unwrap();
        assert_eq!(top_cycle.name.as_deref(), Some("Top Cycle"));
        assert_eq!(top_cycle.cycle.as_ref().unwrap().len(), 3);
    }

    #[test]
    fn default_gestures_match_the_document() {
        let gestures = default_gestures();
        assert_eq!(gestures.len(), 1);
        let gesture = &gestures[0];
        assert_eq!(gesture.id, default_uuid(20));
        assert_eq!(gesture.config_id, None);
        assert_eq!(gesture.finger_count, 2);
        assert_eq!(gesture.kind, GestureKind::RadialMenu);
        assert_eq!(gesture.action, GestureAction::RadialMenuActions);
        assert_eq!(gesture.activation_zone, ActivationZone::Titlebar);
        assert_eq!(
            gesture.effective_activation_zone(),
            ActivationZone::Titlebar
        );
        assert!(gesture.binding_target().is_none());
    }

    #[test]
    fn user_configured_radial_menu_rules() {
        let defaults = default_radial_menu_actions();
        assert_eq!(user_configured_radial_menu(false, None), defaults);
        assert_eq!(
            user_configured_radial_menu(false, Some(Vec::new())),
            defaults
        );
        assert_eq!(user_configured_radial_menu(true, None), defaults);
        assert_eq!(
            user_configured_radial_menu(true, Some(Vec::new())),
            defaults
        );

        let custom = vec![RadialMenuBinding::new(
            default_uuid(70),
            Some("custom".into()),
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        )];
        assert_eq!(
            user_configured_radial_menu(true, Some(custom.clone())),
            custom
        );
        // Customization disabled: the saved slots are ignored.
        assert_eq!(user_configured_radial_menu(false, Some(custom)), defaults);
    }

    fn sample_resolver() -> BindingLinkResolver {
        let maximize = keybind_with_action(
            1,
            Some("maximize"),
            WindowAction::new(WindowDirection::Maximize),
        );
        let move_up = keybind_with_action(
            2,
            Some("move-up"),
            WindowAction::new(WindowDirection::MoveUp),
        );
        let cycle_source = keybind_with_action(
            3,
            Some("cycle-source"),
            WindowAction::new(WindowDirection::Cycle),
        );
        let link_to_maximize = link_keybind(5, Some("link-to-maximize"), "maximize");
        let link_to_link = link_keybind(4, Some("chained"), "link-to-maximize");

        let mut cycle_action = WindowAction::new(WindowDirection::Cycle).with_id(default_uuid(6));
        cycle_action.name = Some("Mixed Cycle".into());
        cycle_action.cycle = Some(vec![
            CycleStep {
                id: default_uuid(101),
                target: BindingTarget::Link {
                    link: BindingLink {
                        kind: BindingLinkKind::Keybind,
                        reference: "maximize".into(),
                    },
                },
            },
            CycleStep::from_action(
                WindowAction::new(WindowDirection::TopHalf).with_id(default_uuid(102)),
            ),
            CycleStep {
                id: default_uuid(103),
                target: BindingTarget::Link {
                    link: BindingLink {
                        kind: BindingLinkKind::Keybind,
                        reference: "move-up".into(),
                    },
                },
            },
            CycleStep {
                id: default_uuid(104),
                target: BindingTarget::Link {
                    link: BindingLink {
                        kind: BindingLinkKind::Keybind,
                        reference: "cycle-source".into(),
                    },
                },
            },
            CycleStep {
                id: default_uuid(105),
                target: BindingTarget::Link {
                    link: BindingLink {
                        kind: BindingLinkKind::Keybind,
                        reference: "missing".into(),
                    },
                },
            },
        ]);
        let cycle_user = Keybind::new(
            default_uuid(6),
            Some("cycle-user".into()),
            keys(&[KeyCode::F3]),
            false,
            BindingTarget::Action {
                action: cycle_action,
            },
        );

        BindingLinkResolver::new(
            vec![
                maximize,
                move_up,
                cycle_source,
                link_to_link,
                link_to_maximize,
                cycle_user,
            ],
            default_gestures(),
            default_radial_menu_actions(),
            None,
        )
    }

    #[test]
    fn resolver_identity_matches_config_id_and_uuid() {
        let resolver = sample_resolver();
        assert_eq!(
            resolver.identity_of(BindingLinkKind::Keybind, "maximize"),
            Some(identity(BindingLinkKind::Keybind, 1))
        );
        assert_eq!(
            resolver.identity_of(BindingLinkKind::Keybind, &default_uuid(1).to_string()),
            Some(identity(BindingLinkKind::Keybind, 1))
        );
        // UUID strings are matched regardless of case.
        assert_eq!(
            resolver.identity_of(
                BindingLinkKind::Keybind,
                &default_uuid(1).to_string().to_uppercase()
            ),
            Some(identity(BindingLinkKind::Keybind, 1))
        );
        assert_eq!(
            resolver.identity_of(BindingLinkKind::Keybind, "missing"),
            None
        );
        // The wrong kind never resolves.
        assert_eq!(
            resolver.identity_of(BindingLinkKind::Gesture, "maximize"),
            None
        );
        assert_eq!(
            resolver.identity_of(BindingLinkKind::Gesture, &default_uuid(20).to_string()),
            Some(identity(BindingLinkKind::Gesture, 20))
        );
        assert_eq!(
            resolver.identity_of(BindingLinkKind::RadialMenu, "top-cycle"),
            Some(identity(BindingLinkKind::RadialMenu, 11))
        );
        assert_eq!(
            resolver
                .config_id_of(identity(BindingLinkKind::Keybind, 1))
                .as_deref(),
            Some("maximize")
        );
    }

    #[test]
    fn resolver_targets_and_editable_actions() {
        let resolver = sample_resolver();
        let maximize_identity = identity(BindingLinkKind::Keybind, 1);
        let target = resolver.target_of(maximize_identity).unwrap();
        assert_eq!(
            target.direct_action().unwrap().direction,
            WindowDirection::Maximize
        );
        assert_eq!(
            resolver.editable_action_for(BindingLinkKind::Keybind, default_uuid(1)),
            target.direct_action().cloned()
        );

        // A link's editable action is the source binding's own action.
        let link = BindingLink {
            kind: BindingLinkKind::Keybind,
            reference: "maximize".into(),
        };
        assert_eq!(
            resolver.editable_action(&link),
            target.direct_action().cloned()
        );
        assert_eq!(
            resolver.resolved_action(BindingLinkKind::Keybind, "maximize"),
            target.direct_action().cloned()
        );

        // A gesture that opens the radial menu has an identity but no target.
        let gesture = identity(BindingLinkKind::Gesture, 20);
        assert!(resolver.target_of(gesture).is_none());
        assert!(
            resolver
                .editable_action_for(BindingLinkKind::Gesture, default_uuid(20))
                .is_none()
        );
        // Broken links resolve to nothing.
        assert_eq!(
            resolver.resolved_action(BindingLinkKind::Keybind, "missing"),
            None
        );
    }

    #[test]
    fn links_do_not_chain() {
        let resolver = sample_resolver();
        let chained = resolver
            .keybinds
            .iter()
            .find(|keybind| keybind.config_id.as_deref() == Some("chained"))
            .unwrap();
        assert!(chained.resolved_action(&resolver).is_none());
        assert!(chained.editable_action(&resolver).is_none());

        let chained_identity = identity(BindingLinkKind::Keybind, 4);
        assert!(!resolver.can_be_linked(chained_identity));
        assert!(resolver.can_be_linked(identity(BindingLinkKind::Keybind, 1)));
        // A gesture that opens the radial menu holds no action either.
        assert!(!resolver.can_be_linked(identity(BindingLinkKind::Gesture, 20)));
    }

    #[test]
    fn keybind_linked_action_takes_the_keybinds_id() {
        let resolver = sample_resolver();
        let linked = resolver
            .keybinds
            .iter()
            .find(|keybind| keybind.config_id.as_deref() == Some("link-to-maximize"))
            .unwrap();
        let resolved = linked.resolved_action(&resolver).unwrap();
        assert_eq!(resolved.direction, WindowDirection::Maximize);
        assert_eq!(resolved.id, default_uuid(5));
    }

    #[test]
    fn cycle_step_links_resolve_to_the_step_id() {
        let resolver = sample_resolver();
        let cycle_user = resolver
            .keybinds
            .iter()
            .find(|keybind| keybind.config_id.as_deref() == Some("cycle-user"))
            .unwrap();
        let resolved = cycle_user.resolved_action(&resolver).unwrap();
        assert_eq!(resolved.id, default_uuid(6));
        let steps = resolved.cycle.as_ref().unwrap();
        // The link to `maximize` resolves; MoveUp repeats, the cycle source
        // nests cycles and the broken link leads nowhere, so all three are left out.
        assert_eq!(steps.len(), 2);

        let first = &steps[0];
        assert_eq!(first.id, default_uuid(101));
        let first_action = first.target.direct_action().unwrap();
        assert_eq!(first_action.direction, WindowDirection::Maximize);
        assert_eq!(first_action.id, default_uuid(101));

        let second = &steps[1];
        assert_eq!(second.id, default_uuid(102));
        assert_eq!(
            second.target.direct_action().unwrap().direction,
            WindowDirection::TopHalf
        );

        // Editing keeps the cycle's links intact.
        let editable = cycle_user.editable_action(&resolver).unwrap();
        assert_eq!(editable.cycle.as_ref().unwrap().len(), 5);
    }

    #[test]
    fn cycle_step_helpers() {
        assert!(BindingLinkResolver::can_use_as_cycle_step(
            &WindowAction::new(WindowDirection::Maximize)
        ));
        assert!(!BindingLinkResolver::can_use_as_cycle_step(
            &WindowAction::new(WindowDirection::Cycle)
        ));
        assert!(!BindingLinkResolver::can_use_as_cycle_step(
            &WindowAction::new(WindowDirection::MoveUp)
        ));

        let resolver = sample_resolver();
        assert!(resolver.can_be_linked_from_cycle(identity(BindingLinkKind::Keybind, 1)));
        assert!(!resolver.can_be_linked_from_cycle(identity(BindingLinkKind::Keybind, 2)));
        assert!(!resolver.can_be_linked_from_cycle(identity(BindingLinkKind::Keybind, 3)));
    }

    #[test]
    fn resolver_link_references_and_linked_ids() {
        let resolver = sample_resolver();
        let references = resolver.link_references(BindingLinkKind::Keybind);
        assert_eq!(
            references,
            [
                "cycle-source",
                "link-to-maximize",
                "maximize",
                "missing",
                "move-up"
            ]
            .into_iter()
            .map(str::to_string)
            .collect::<BTreeSet<String>>()
        );
        assert!(
            resolver
                .link_references(BindingLinkKind::Gesture)
                .is_empty()
        );
        assert!(
            resolver
                .link_references(BindingLinkKind::RadialMenu)
                .is_empty()
        );

        let owners = resolver.linked_ids(BindingLinkKind::Keybind, default_uuid(1));
        assert_eq!(owners.len(), 2);
        assert!(owners.contains(&identity(BindingLinkKind::Keybind, 5)));
        assert!(owners.contains(&identity(BindingLinkKind::Keybind, 6)));
        // A binding never links to itself.
        assert!(
            !resolver
                .linked_ids(BindingLinkKind::Keybind, default_uuid(5))
                .contains(&identity(BindingLinkKind::Keybind, 5))
        );
        // Broken links are not matched.
        assert!(
            resolver
                .linked_ids(BindingLinkKind::Keybind, default_uuid(99))
                .is_empty()
        );
    }

    #[test]
    fn radial_menu_links_resolve_against_saved_slots() {
        let empty_menu = Vec::new();
        let resolver = BindingLinkResolver::new(
            vec![Keybind::new(
                default_uuid(40),
                Some("to-menu".to_string()),
                key_set([KeyCode::F2]),
                false,
                BindingTarget::Link {
                    link: BindingLink {
                        kind: BindingLinkKind::RadialMenu,
                        reference: "top-cycle".to_string(),
                    },
                },
            )],
            Vec::new(),
            empty_menu,
            Some(default_radial_menu_actions()),
        );
        assert_eq!(
            resolver.identity_of(BindingLinkKind::RadialMenu, "top-cycle"),
            Some(identity(BindingLinkKind::RadialMenu, 11))
        );
        let keybind = resolver
            .keybinds
            .iter()
            .find(|keybind| keybind.config_id.as_deref() == Some("to-menu"))
            .unwrap();
        let resolved = keybind.resolved_action(&resolver).unwrap();
        assert_eq!(resolved.direction, WindowDirection::Cycle);
        assert_eq!(resolved.name.as_deref(), Some("Top Cycle"));
        // The resolved action takes the keybind's id.
        assert_eq!(resolved.id, default_uuid(40));
        assert_eq!(resolved.cycle.as_ref().unwrap().len(), 3);

        // Displayed menu is separate from the saved slots links resolve against.
        assert!(resolver.radial_menu_actions.is_empty());
        assert_eq!(resolver.saved_radial_menu_actions.len(), 9);
    }

    #[test]
    fn resolver_radial_slot_runs_linked_action_under_its_own_id() {
        let slot = RadialMenuBinding::new(
            default_uuid(60),
            Some("slot".into()),
            BindingTarget::Link {
                link: BindingLink {
                    kind: BindingLinkKind::Keybind,
                    reference: "maximize".into(),
                },
            },
        );
        let resolver = BindingLinkResolver::new(
            vec![keybind_with_action(
                1,
                Some("maximize"),
                WindowAction::new(WindowDirection::Maximize),
            )],
            Vec::new(),
            vec![slot.clone()],
            None,
        );
        let resolved = slot.resolved_action(&resolver).unwrap();
        assert_eq!(resolved.direction, WindowDirection::Maximize);
        assert_eq!(resolved.id, default_uuid(60));
        assert_eq!(slot.editable_action(&resolver).unwrap().id, default_uuid(1));
        // `saved_radial_menu_actions` defaults to the displayed slots.
        assert_eq!(resolver.saved_radial_menu_actions, vec![slot]);
    }

    #[test]
    fn resolver_follows_cycle_links_inside_resolved_actions() {
        let resolver = BindingLinkResolver::new(
            vec![
                keybind_with_action(
                    1,
                    Some("maximize"),
                    WindowAction::new(WindowDirection::Maximize),
                ),
                keybind_with_action(
                    2,
                    Some("menu"),
                    cycle_with_id(
                        default_uuid(2),
                        "Menu Cycle",
                        &[
                            (101, WindowDirection::LeftHalf),
                            (102, WindowDirection::RightHalf),
                        ],
                    ),
                ),
                link_keybind(3, Some("link-to-menu"), "menu"),
            ],
            Vec::new(),
            Vec::new(),
            None,
        );
        // Resolver level resolution keeps the source action's ids, so the same
        // action can be found again when editing.
        let resolved = resolver
            .resolved_action(BindingLinkKind::Keybind, "link-to-menu")
            .unwrap();
        assert_eq!(resolved.id, default_uuid(2));
        assert_eq!(resolved.cycle.as_ref().unwrap()[0].id, default_uuid(101));

        // A binding's own `resolved_action` runs the linked action under its own
        // id, rewriting the cycle step ids with it.
        let link = resolver
            .keybinds
            .iter()
            .find(|keybind| keybind.config_id.as_deref() == Some("link-to-menu"))
            .unwrap();
        let linked = link.resolved_action(&resolver).unwrap();
        assert_eq!(linked.id, default_uuid(3));
        let steps = linked.cycle.as_ref().unwrap();
        assert_eq!(steps.len(), 2);
        assert_ne!(steps[0].id, default_uuid(101));
        assert_eq!(
            steps[0].target.direct_action().unwrap().direction,
            WindowDirection::LeftHalf
        );
        assert_eq!(steps[0].target.direct_action().unwrap().id, steps[0].id);
    }
}
