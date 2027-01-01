//! `WindowAction` and its supporting custom-action enums / binding targets.
//!
//! JSON shape is the clean v1 schema from docs/03-data-model.md §9.2.

use crate::direction::WindowDirection;
use crate::geom::Rect;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::OnceLock;
use uuid::Uuid;

/// Unit for custom window sizes (`CustomWindowActionUnit`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CustomWindowActionUnit {
    Pixels = 0,
    Percentage = 1,
}

/// Size mode for custom actions (`CustomWindowActionSizeMode`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CustomWindowActionSizeMode {
    Custom = 0,
    PreserveSize = 1,
    InitialSize = 2,
}

/// Position mode for custom actions (`CustomWindowActionPositionMode`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CustomWindowActionPositionMode {
    Generic = 0,
    Coordinates = 1,
}

/// Anchor for custom actions (`CustomWindowActionAnchor`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum CustomWindowActionAnchor {
    None = -1,
    TopLeft = 0,
    Top = 1,
    TopRight = 2,
    Right = 3,
    BottomRight = 4,
    Bottom = 5,
    BottomLeft = 6,
    Left = 7,
    Center = 8,
    MacOSCenter = 9,
}

impl CustomWindowActionAnchor {
    /// Whether this anchor can be chosen in the picker (`anchor != none`).
    pub fn is_selectable(self) -> bool {
        self != Self::None
    }

    /// The built-in `WindowDirection` this anchor corresponds to.
    pub fn icon_direction(self) -> Option<WindowDirection> {
        match self {
            Self::None => None,
            Self::TopLeft => Some(WindowDirection::TopLeftQuarter),
            Self::Top => Some(WindowDirection::TopHalf),
            Self::TopRight => Some(WindowDirection::TopRightQuarter),
            Self::Right => Some(WindowDirection::RightHalf),
            Self::BottomRight => Some(WindowDirection::BottomRightQuarter),
            Self::Bottom => Some(WindowDirection::BottomHalf),
            Self::BottomLeft => Some(WindowDirection::BottomLeftQuarter),
            Self::Left => Some(WindowDirection::LeftHalf),
            Self::Center => Some(WindowDirection::Center),
            Self::MacOSCenter => Some(WindowDirection::MacOSCenter),
        }
    }
}

macro_rules! impl_code_enum {
    ($name:ident, $($variant:ident = $code:literal),+ $(,)?) => {
        impl $name {
            /// Numeric storage code.
            pub const fn code(self) -> i32 {
                match self { $(Self::$variant => $code),+ }
            }

            /// Parses a numeric storage code.
            pub const fn from_code(code: i32) -> Option<Self> {
                match code { $($code => Some(Self::$variant),)+ _ => None }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_i32(self.code())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let code = i64::deserialize(deserializer)?;
                let code = i32::try_from(code)
                    .map_err(|_| serde::de::Error::custom(concat!("invalid ", stringify!($name), " code")))?;
                Self::from_code(code)
                    .ok_or_else(|| serde::de::Error::custom(concat!("invalid ", stringify!($name), " code")))
            }
        }
    };
}

impl_code_enum!(CustomWindowActionUnit, Pixels = 0, Percentage = 1);
impl_code_enum!(
    CustomWindowActionSizeMode,
    Custom = 0,
    PreserveSize = 1,
    InitialSize = 2
);
impl_code_enum!(CustomWindowActionPositionMode, Generic = 0, Coordinates = 1);
impl_code_enum!(
    CustomWindowActionAnchor,
    None = -1,
    TopLeft = 0,
    Top = 1,
    TopRight = 2,
    Right = 3,
    BottomRight = 4,
    Bottom = 5,
    BottomLeft = 6,
    Left = 7,
    Center = 8,
    MacOSCenter = 9
);

/// Kind of a binding that can be referenced by a [`BindingLink`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindingLinkKind {
    Keybind,
    Gesture,
    RadialMenu,
}

/// A reference to another binding (by `configID` or UUID string).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingLink {
    pub kind: BindingLinkKind,
    #[serde(rename = "ref")]
    pub reference: String,
}

/// Either an action or a link to another binding (v1 tagged shape).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BindingTarget {
    Action { action: WindowAction },
    Link { link: BindingLink },
}

impl BindingTarget {
    /// The direct action, if this target is not a link.
    pub fn direct_action(&self) -> Option<&WindowAction> {
        match self {
            Self::Action { action } => Some(action),
            Self::Link { .. } => None,
        }
    }

    /// A copy that shares `id` with its owner (keybind/step/radial slot).
    pub fn sharing_id(self, id: Uuid) -> Self {
        match self {
            Self::Action { action } => Self::Action {
                action: action.with_id(id),
            },
            Self::Link { link } => Self::Link { link },
        }
    }
}

/// One step of a cycle action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CycleStep {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    pub target: BindingTarget,
}

impl CycleStep {
    /// Creates a step from an action, sharing the step id with the action.
    pub fn from_action(action: WindowAction) -> Self {
        let id = action.id;
        Self {
            id,
            target: BindingTarget::Action {
                action: action.with_id(id),
            },
        }
    }

    /// A copy with new ids for direct actions (links keep their target).
    pub fn detached(&self) -> Self {
        match &self.target {
            BindingTarget::Action { action } => {
                let detached = action.detached();
                Self {
                    id: detached.id,
                    target: BindingTarget::Action { action: detached },
                }
            }
            BindingTarget::Link { link } => Self {
                id: Uuid::new_v4(),
                target: BindingTarget::Link { link: link.clone() },
            },
        }
    }
}

fn no_selection_uuid() -> Uuid {
    static ID: OnceLock<Uuid> = OnceLock::new();
    *ID.get_or_init(|| Uuid::from_u128(0x4c6f_6f70_0000_4000_8000_0000_0000_0002))
}

fn xor_uuid(a: Uuid, b: Uuid) -> Uuid {
    let mut bytes = *a.as_bytes();
    let other = b.as_bytes();
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte ^= other[index];
    }
    Uuid::from_bytes(bytes)
}

/// A runnable window action (built-in, custom, stash or cycle).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowAction {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    pub direction: WindowDirection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<CustomWindowActionUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<CustomWindowActionAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_mode: Option<CustomWindowActionSizeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_mode: Option<CustomWindowActionPositionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_point: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_point: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle: Option<Vec<CycleStep>>,
    /// Original stash action id for a linked stash action (not serialized).
    #[serde(skip)]
    pub linked_stash_id: Option<Uuid>,
}

impl WindowAction {
    /// Creates an action with a fresh UUID.
    pub fn new(direction: WindowDirection) -> Self {
        Self {
            id: Uuid::new_v4(),
            direction,
            name: None,
            unit: None,
            anchor: None,
            size_mode: None,
            width: None,
            height: None,
            position_mode: None,
            x_point: None,
            y_point: None,
            cycle: None,
            linked_stash_id: None,
        }
    }

    /// The shared `noSelection` action (fixed UUID).
    pub fn no_selection() -> Self {
        Self {
            id: no_selection_uuid(),
            ..Self::new(WindowDirection::NoSelection)
        }
    }

    /// Whether `getName()` accepts the user-provided `name` (custom/stash/cycle).
    pub fn has_customizable_name(&self) -> bool {
        matches!(
            self.direction,
            WindowDirection::Custom | WindowDirection::Stash | WindowDirection::Cycle
        )
    }

    /// Direct cycle actions (link steps resolve to nothing here, like the source).
    pub fn cycle_direct_actions(&self) -> Vec<&WindowAction> {
        self.cycle
            .as_ref()
            .map(|steps| {
                steps
                    .iter()
                    .filter_map(|step| step.target.direct_action())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Display name: custom name -> cycle step names -> direction display name.
    pub fn get_name(&self, resolve: &dyn Fn(Uuid) -> Option<WindowAction>) -> String {
        if let Some(name) = &self.name {
            if !name.is_empty() && self.has_customizable_name() {
                return name.clone();
            }
        }
        if self.direction == WindowDirection::Cycle {
            if let Some(name) = self.cycle_steps_name(resolve) {
                return name;
            }
        }
        self.direction.display_name()
    }

    fn cycle_steps_name(&self, resolve: &dyn Fn(Uuid) -> Option<WindowAction>) -> Option<String> {
        let names: Vec<String> = self
            .cycle_direct_actions()
            .iter()
            .map(|action| action.get_name(resolve))
            .collect();
        match names.len() {
            0 => None,
            1 => Some(names[0].clone()),
            count => Some(format!("{} & {} more", names[0], count - 1)),
        }
    }

    /// Fills in the defaults required by `custom`, `stash` and `cycle` actions.
    pub fn fill_defaults(&mut self) {
        match self.direction {
            WindowDirection::Custom | WindowDirection::Stash => {
                self.unit.get_or_insert(CustomWindowActionUnit::Percentage);
                self.size_mode
                    .get_or_insert(CustomWindowActionSizeMode::Custom);
                self.width.get_or_insert(80.0);
                self.height.get_or_insert(80.0);
                self.position_mode
                    .get_or_insert(CustomWindowActionPositionMode::Generic);
                self.anchor
                    .get_or_insert(if self.direction == WindowDirection::Stash {
                        CustomWindowActionAnchor::TopLeft
                    } else {
                        CustomWindowActionAnchor::Center
                    });
            }
            WindowDirection::Cycle => {
                self.cycle.get_or_insert_with(Vec::new);
            }
            _ => {}
        }
    }

    /// Changes only the direction, then fills its defaults.
    pub fn pick(&mut self, direction: WindowDirection) {
        self.direction = direction;
        self.fill_defaults();
    }

    /// Whether the action manipulates an existing window frame (size/grow/shrink/move).
    pub fn will_manipulate_existing_frame(&self) -> bool {
        self.direction.will_adjust_size()
            || self.direction.will_shrink()
            || self.direction.will_grow()
            || self.direction.will_move()
    }

    /// Whether held keys / gestures may repeat this action.
    pub fn allows_rapid_repeat(&self) -> bool {
        self.will_manipulate_existing_frame() || self.direction.will_focus_window()
    }

    /// Whether selecting this action again still runs the pipeline.
    pub fn allows_repeated_selection(&self) -> bool {
        self.allows_rapid_repeat()
            || self.direction == WindowDirection::Undo
            || self.direction == WindowDirection::Stash
    }

    /// Whether inner padding applies to this action.
    pub fn is_inner_padding_applicable(&self) -> bool {
        if matches!(
            self.direction,
            WindowDirection::Undo | WindowDirection::InitialFrame
        ) {
            return false;
        }
        if self.will_manipulate_existing_frame() {
            return false;
        }
        if self.direction.is_customizable()
            && matches!(
                self.size_mode,
                Some(CustomWindowActionSizeMode::InitialSize)
                    | Some(CustomWindowActionSizeMode::PreserveSize)
            )
        {
            return false;
        }
        true
    }

    /// Whether a screen switch should preserve the proportional frame.
    pub fn force_proportional_frame_on_screen_change(&self) -> bool {
        self.direction.will_center() || self.will_manipulate_existing_frame()
    }

    /// A copy with the given id.
    pub fn with_id(&self, id: Uuid) -> Self {
        let mut copy = self.clone();
        copy.id = id;
        copy
    }

    /// A copy with fresh ids for this action and any nested actions.
    pub fn detached(&self) -> Self {
        let mut copy = self.clone();
        copy.id = Uuid::new_v4();
        copy.linked_stash_id = None;
        copy.cycle = self
            .cycle
            .as_ref()
            .map(|steps| steps.iter().map(CycleStep::detached).collect());
        copy
    }

    /// The id used to find the window this stash action hid.
    pub fn stash_id(&self) -> Uuid {
        self.linked_stash_id.unwrap_or(self.id)
    }

    /// A linked copy under `id` (the id of the binding that references it).
    pub fn linked(&self, id: Uuid) -> Self {
        let mut copy = self.with_id(id);
        if self.direction == WindowDirection::Stash {
            copy.linked_stash_id = Some(self.stash_id());
        }
        copy.cycle = self.cycle.as_ref().map(|steps| {
            steps
                .iter()
                .map(|step| {
                    let step_id = xor_uuid(step.id, id);
                    match &step.target {
                        BindingTarget::Action { action } => CycleStep {
                            id: step_id,
                            target: BindingTarget::Action {
                                action: action.linked(step_id),
                            },
                        },
                        BindingTarget::Link { link } => CycleStep {
                            id: step_id,
                            target: BindingTarget::Link { link: link.clone() },
                        },
                    }
                })
                .collect()
        });
        copy
    }

    /// Angle (degrees, 0..360) of the normalized target frame center relative to
    /// the radial-menu center `(0.5, 0.5)`.
    pub fn radial_menu_angle(&self, normalized_target: Rect) -> Option<f64> {
        if !self.direction.has_radial_menu_angle() || normalized_target.area() <= 0.0 {
            return None;
        }
        let center = normalized_target.center();
        let angle = -(center.y - 0.5).atan2(center.x - 0.5);
        let result = -angle;
        Some(result.to_degrees().rem_euclid(360.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::direction::WindowDirection;

    fn resolved(_: Uuid) -> Option<WindowAction> {
        None
    }

    #[test]
    fn new_and_no_selection() {
        let a = WindowAction::new(WindowDirection::RightHalf);
        let b = WindowAction::new(WindowDirection::RightHalf);
        assert_ne!(a.id, b.id);
        assert_eq!(
            WindowAction::no_selection().id,
            WindowAction::no_selection().id
        );
        assert_eq!(
            WindowAction::no_selection().direction,
            WindowDirection::NoSelection
        );
    }

    #[test]
    fn json_minimal_shape() {
        let a = WindowAction::new(WindowDirection::RightHalf);
        let value = serde_json::to_value(&a).unwrap();
        let obj = value.as_object().unwrap();
        assert_eq!(obj.get("direction").unwrap(), "RightHalf");
        assert!(obj.get("id").is_some());
        assert!(!obj.contains_key("name"));
        assert!(!obj.contains_key("cycle"));
        let back: WindowAction = serde_json::from_value(value).unwrap();
        assert_eq!(back.direction, WindowDirection::RightHalf);
        assert_eq!(back.id, a.id);
    }

    #[test]
    fn json_custom_full_round_trip() {
        let json = r#"{
            "id": "11111111-1111-4111-8111-111111111111",
            "direction": "Custom",
            "name": "Portrait",
            "unit": 1, "anchor": 8, "sizeMode": 0,
            "width": 50.0, "height": 80.0,
            "positionMode": 0
        }"#;
        let a: WindowAction = serde_json::from_str(json).unwrap();
        assert_eq!(a.direction, WindowDirection::Custom);
        assert_eq!(a.unit, Some(CustomWindowActionUnit::Percentage));
        assert_eq!(a.anchor, Some(CustomWindowActionAnchor::Center));
        assert_eq!(a.size_mode, Some(CustomWindowActionSizeMode::Custom));
        assert_eq!(a.width, Some(50.0));
        assert_eq!(
            a.position_mode,
            Some(CustomWindowActionPositionMode::Generic)
        );
        let out = serde_json::to_value(&a).unwrap();
        assert_eq!(out.get("unit").unwrap(), 1);
        assert_eq!(out.get("anchor").unwrap(), 8);
        assert_eq!(out.get("sizeMode").unwrap(), 0);
        assert_eq!(out.get("xPoint"), None);
    }

    #[test]
    fn json_binding_target_shapes() {
        let action_target: BindingTarget =
            serde_json::from_str(r#"{"type":"action","action":{"direction":"Maximize"}}"#).unwrap();
        assert!(matches!(action_target, BindingTarget::Action { .. }));
        let link_target: BindingTarget =
            serde_json::from_str(r#"{"type":"link","link":{"kind":"keybind","ref":"maximize"}}"#)
                .unwrap();
        assert_eq!(
            link_target,
            BindingTarget::Link {
                link: BindingLink {
                    kind: BindingLinkKind::Keybind,
                    reference: "maximize".to_string()
                }
            }
        );
        let link_json = serde_json::to_value(&link_target).unwrap();
        assert_eq!(link_json["type"], "link");
        assert_eq!(link_json["link"]["kind"], "keybind");
        assert_eq!(link_json["link"]["ref"], "maximize");
    }

    #[test]
    fn json_cycle_shape() {
        let json = r#"{
            "direction": "Cycle",
            "name": "Top Cycle",
            "cycle": [
                {"id": "22222222-2222-4222-8222-222222222222",
                 "target": {"type":"action","action":{"direction":"TopHalf"}}},
                {"id": "33333333-3333-4333-8333-333333333333",
                 "target": {"type":"link","link":{"kind":"keybind","ref":"maximize"}}}
            ]
        }"#;
        let a: WindowAction = serde_json::from_str(json).unwrap();
        let steps = a.cycle.as_ref().unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(a.cycle_direct_actions().len(), 1);
        assert_eq!(a.get_name(&resolved), "Top Cycle");
        assert!(!a.allows_repeated_selection());
    }

    #[test]
    fn get_name_rules() {
        let mut custom = WindowAction::new(WindowDirection::Custom);
        assert_eq!(custom.get_name(&resolved), "Custom");
        custom.name = Some("Portrait".into());
        assert_eq!(custom.get_name(&resolved), "Portrait");
        custom.direction = WindowDirection::Maximize;
        assert_eq!(custom.get_name(&resolved), "Maximize"); // name ignored for built-ins
        let one = WindowAction {
            cycle: Some(vec![CycleStep::from_action(WindowAction::new(
                WindowDirection::TopHalf,
            ))]),
            ..WindowAction::new(WindowDirection::Cycle)
        };
        assert_eq!(one.get_name(&resolved), "Top Half");
        let two = WindowAction {
            cycle: Some(vec![
                CycleStep::from_action(WindowAction::new(WindowDirection::Maximize)),
                CycleStep::from_action(WindowAction::new(WindowDirection::Center)),
                CycleStep::from_action(WindowAction::new(WindowDirection::Undo)),
            ]),
            ..WindowAction::new(WindowDirection::Cycle)
        };
        assert_eq!(two.get_name(&resolved), "Maximize & 2 more");
    }

    #[test]
    fn fill_defaults_branches() {
        let mut custom = WindowAction::new(WindowDirection::Custom);
        custom.fill_defaults();
        assert_eq!(custom.unit, Some(CustomWindowActionUnit::Percentage));
        assert_eq!(custom.size_mode, Some(CustomWindowActionSizeMode::Custom));
        assert_eq!(custom.width, Some(80.0));
        assert_eq!(custom.height, Some(80.0));
        assert_eq!(
            custom.position_mode,
            Some(CustomWindowActionPositionMode::Generic)
        );
        assert_eq!(custom.anchor, Some(CustomWindowActionAnchor::Center));

        let mut stash = WindowAction::new(WindowDirection::Stash);
        stash.fill_defaults();
        assert_eq!(stash.anchor, Some(CustomWindowActionAnchor::TopLeft));

        let mut cycle = WindowAction::new(WindowDirection::Cycle);
        cycle.fill_defaults();
        assert_eq!(cycle.cycle.as_deref(), Some(&[][..]));

        let mut builtin = WindowAction::new(WindowDirection::Maximize);
        builtin.fill_defaults();
        assert!(builtin.width.is_none());
        assert!(builtin.unit.is_none());
    }

    #[test]
    fn pick_keeps_other_fields() {
        let mut a = WindowAction::new(WindowDirection::Custom);
        a.name = Some("Portrait".into());
        a.width = Some(50.0);
        a.pick(WindowDirection::RightHalf);
        assert_eq!(a.direction, WindowDirection::RightHalf);
        assert_eq!(a.name.as_deref(), Some("Portrait"));
        assert_eq!(a.width, Some(50.0));
    }

    #[test]
    fn classification_helpers() {
        assert!(WindowAction::new(WindowDirection::Custom).is_inner_padding_applicable());
        assert!(!WindowAction::new(WindowDirection::Undo).is_inner_padding_applicable());
        assert!(!WindowAction::new(WindowDirection::InitialFrame).is_inner_padding_applicable());
        assert!(!WindowAction::new(WindowDirection::Larger).is_inner_padding_applicable());
        let mut preserve = WindowAction::new(WindowDirection::Custom);
        preserve.size_mode = Some(CustomWindowActionSizeMode::PreserveSize);
        assert!(!preserve.is_inner_padding_applicable());
        assert!(WindowAction::new(WindowDirection::MoveUp).allows_rapid_repeat());
        assert!(WindowAction::new(WindowDirection::Undo).allows_repeated_selection());
        assert!(WindowAction::new(WindowDirection::Stash).allows_repeated_selection());
        assert!(!WindowAction::new(WindowDirection::Maximize).allows_repeated_selection());
        assert!(
            WindowAction::new(WindowDirection::Center).force_proportional_frame_on_screen_change()
        );
    }

    #[test]
    fn linked_and_detached_ids() {
        let mut stash = WindowAction::new(WindowDirection::Stash);
        stash.fill_defaults();
        let base_id = stash.id;
        let linked = stash.linked(Uuid::new_v4());
        assert_ne!(linked.id, base_id);
        assert_eq!(linked.stash_id(), base_id);

        let detached = stash.detached();
        assert_ne!(detached.id, base_id);
        assert_eq!(detached.stash_id(), detached.id);

        // Cycle step ids via XOR are deterministic.
        let cycle = WindowAction {
            cycle: Some(vec![CycleStep::from_action(WindowAction::new(
                WindowDirection::TopHalf,
            ))]),
            ..WindowAction::new(WindowDirection::Cycle)
        };
        let target_id = Uuid::from_u128(0x1234);
        let l1 = cycle.linked(target_id);
        let l2 = cycle.linked(target_id);
        assert_eq!(l1.cycle, l2.cycle);
    }

    #[test]
    fn radial_menu_angle_basics() {
        let top_half = WindowAction::new(WindowDirection::TopHalf);
        let angle = top_half
            .radial_menu_angle(Rect::new(0.0, 0.0, 1.0, 0.5))
            .unwrap();
        assert!((angle - 270.0).abs() < 1e-9);
        let right_half = WindowAction::new(WindowDirection::RightHalf);
        let angle = right_half
            .radial_menu_angle(Rect::new(0.5, 0.0, 0.5, 1.0))
            .unwrap();
        assert!((angle - 0.0).abs() < 1e-9);
        assert!(
            WindowAction::new(WindowDirection::Maximize)
                .radial_menu_angle(Rect::new(0.0, 0.0, 1.0, 1.0))
                .is_none()
        );
        assert!(top_half.radial_menu_angle(Rect::default()).is_none());
    }

    #[test]
    fn custom_enum_codes() {
        assert_eq!(CustomWindowActionUnit::Percentage.code(), 1);
        assert_eq!(
            CustomWindowActionUnit::from_code(0),
            Some(CustomWindowActionUnit::Pixels)
        );
        assert_eq!(CustomWindowActionAnchor::None.code(), -1);
        assert_eq!(CustomWindowActionAnchor::MacOSCenter.code(), 9);
        assert_eq!(CustomWindowActionAnchor::from_code(10), None);
        assert_eq!(
            CustomWindowActionAnchor::TopLeft.icon_direction(),
            Some(WindowDirection::TopLeftQuarter)
        );
        assert_eq!(CustomWindowActionAnchor::None.icon_direction(), None);
        assert!(!CustomWindowActionAnchor::None.is_selectable());
        assert!(serde_json::from_str::<CustomWindowActionAnchor>("10").is_err());
    }
}
