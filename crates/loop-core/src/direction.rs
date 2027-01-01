//! `WindowDirection`: all window actions and their classification properties.
//!
//! Mirrors `Loop/Window Management/Window Action/WindowDirection.swift`
//! (see docs/03-data-model.md §1 for the authoritative table).

use crate::action::CustomWindowActionAnchor;
use crate::geom::Rect;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// Direction used by focus-navigation actions.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NavDirection {
    Top,
    Bottom,
    Right,
    Left,
}

impl NavDirection {
    /// The opposite direction.
    pub const fn flipped(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Destination of a space (virtual desktop) action.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SpaceDestination {
    PreviousSpace,
    NextSpace,
    Desktop(u8),
}

/// Edge a stashed window is hidden against.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum StashEdge {
    Left,
    Right,
    Bottom,
}

/// All window actions (113 variants, declaration order matches the source).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum WindowDirection {
    NoAction,
    NoSelection,
    Maximize,
    AlmostMaximize,
    Fullscreen,
    MaximizeHeight,
    MaximizeWidth,
    FillAvailableSpace,
    Undo,
    InitialFrame,
    Hide,
    Close,
    Minimize,
    MinimizeOthers,
    MacOSCenter,
    Center,
    TopHalf,
    RightHalf,
    BottomHalf,
    LeftHalf,
    HorizontalCenterHalf,
    VerticalCenterHalf,
    TopLeftQuarter,
    TopRightQuarter,
    BottomRightQuarter,
    BottomLeftQuarter,
    RightThird,
    RightTwoThirds,
    HorizontalCenterThird,
    LeftThird,
    LeftTwoThirds,
    FirstFourth,
    SecondFourth,
    ThirdFourth,
    FourthFourth,
    LeftThreeFourths,
    RightThreeFourths,
    TopThird,
    TopTwoThirds,
    VerticalCenterThird,
    BottomThird,
    BottomTwoThirds,
    NextScreen,
    PreviousScreen,
    LeftScreen,
    RightScreen,
    TopScreen,
    BottomScreen,
    NextSpace,
    PreviousSpace,
    MoveToSpace1,
    MoveToSpace2,
    MoveToSpace3,
    MoveToSpace4,
    MoveToSpace5,
    MoveToSpace6,
    MoveToSpace7,
    MoveToSpace8,
    MoveToSpace9,
    MoveToSpace10,
    MoveToSpace11,
    MoveToSpace12,
    MoveToSpace13,
    MoveToSpace14,
    MoveToSpace15,
    MoveToSpace16,
    SwitchToPreviousSpace,
    SwitchToNextSpace,
    SwitchToSpace1,
    SwitchToSpace2,
    SwitchToSpace3,
    SwitchToSpace4,
    SwitchToSpace5,
    SwitchToSpace6,
    SwitchToSpace7,
    SwitchToSpace8,
    SwitchToSpace9,
    SwitchToSpace10,
    SwitchToSpace11,
    SwitchToSpace12,
    SwitchToSpace13,
    SwitchToSpace14,
    SwitchToSpace15,
    SwitchToSpace16,
    Larger,
    Smaller,
    ScaleUp,
    ScaleDown,
    ShrinkTop,
    ShrinkBottom,
    ShrinkRight,
    ShrinkLeft,
    ShrinkHorizontal,
    ShrinkVertical,
    GrowTop,
    GrowBottom,
    GrowRight,
    GrowLeft,
    GrowHorizontal,
    GrowVertical,
    MoveUp,
    MoveDown,
    MoveRight,
    MoveLeft,
    FocusUp,
    FocusDown,
    FocusRight,
    FocusLeft,
    FocusNextInStack,
    Stash,
    Unstash,
    Custom,
    Cycle,
}

/// Splits a camel-case string into lowercase kebab-case words.
///
/// Rules (source `LoopAutomationIdentity.kebabCase`): ASCII alphanumeric only;
/// a new word starts at an uppercase letter followed by a lowercase letter, and
/// at a digit/letter boundary. `HTTPServer` -> `http-server`,
/// `macOSCenter` -> `macos-center`, `MoveToSpace1` -> `move-to-space-1`.
pub fn kebab_case(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for (index, ch) in chars.iter().copied().enumerate() {
        let is_ascii_alnum = ch.is_ascii_alphanumeric();
        if !is_ascii_alnum {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        let next_is_lower = chars
            .get(index + 1)
            .is_some_and(|next| next.is_ascii_lowercase());
        let changes_digit_letter = word
            .chars()
            .last()
            .is_some_and(|last| last.is_ascii_digit() != ch.is_ascii_digit());
        if ((ch.is_ascii_uppercase() && next_is_lower) || changes_digit_letter) && !word.is_empty()
        {
            words.push(std::mem::take(&mut word));
        }
        word.push(ch.to_ascii_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words.join("-")
}

fn split_camel_words(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len() + 4);
    for (index, ch) in chars.iter().copied().enumerate() {
        if index > 0 && ch.is_ascii_uppercase() {
            let prev = chars[index - 1];
            let next_is_lower = chars
                .get(index + 1)
                .is_some_and(|next| next.is_ascii_lowercase());
            let digit_to_letter = prev.is_ascii_digit();
            if prev.is_ascii_lowercase()
                || (prev.is_ascii_uppercase() && next_is_lower)
                || digit_to_letter
            {
                out.push(' ');
            }
        }
        out.push(ch);
    }
    out
}

const ALL_DIRECTIONS: [WindowDirection; 113] = [
    WindowDirection::NoAction,
    WindowDirection::NoSelection,
    WindowDirection::Maximize,
    WindowDirection::AlmostMaximize,
    WindowDirection::Fullscreen,
    WindowDirection::MaximizeHeight,
    WindowDirection::MaximizeWidth,
    WindowDirection::FillAvailableSpace,
    WindowDirection::Undo,
    WindowDirection::InitialFrame,
    WindowDirection::Hide,
    WindowDirection::Close,
    WindowDirection::Minimize,
    WindowDirection::MinimizeOthers,
    WindowDirection::MacOSCenter,
    WindowDirection::Center,
    WindowDirection::TopHalf,
    WindowDirection::RightHalf,
    WindowDirection::BottomHalf,
    WindowDirection::LeftHalf,
    WindowDirection::HorizontalCenterHalf,
    WindowDirection::VerticalCenterHalf,
    WindowDirection::TopLeftQuarter,
    WindowDirection::TopRightQuarter,
    WindowDirection::BottomRightQuarter,
    WindowDirection::BottomLeftQuarter,
    WindowDirection::RightThird,
    WindowDirection::RightTwoThirds,
    WindowDirection::HorizontalCenterThird,
    WindowDirection::LeftThird,
    WindowDirection::LeftTwoThirds,
    WindowDirection::FirstFourth,
    WindowDirection::SecondFourth,
    WindowDirection::ThirdFourth,
    WindowDirection::FourthFourth,
    WindowDirection::LeftThreeFourths,
    WindowDirection::RightThreeFourths,
    WindowDirection::TopThird,
    WindowDirection::TopTwoThirds,
    WindowDirection::VerticalCenterThird,
    WindowDirection::BottomThird,
    WindowDirection::BottomTwoThirds,
    WindowDirection::NextScreen,
    WindowDirection::PreviousScreen,
    WindowDirection::LeftScreen,
    WindowDirection::RightScreen,
    WindowDirection::TopScreen,
    WindowDirection::BottomScreen,
    WindowDirection::NextSpace,
    WindowDirection::PreviousSpace,
    WindowDirection::MoveToSpace1,
    WindowDirection::MoveToSpace2,
    WindowDirection::MoveToSpace3,
    WindowDirection::MoveToSpace4,
    WindowDirection::MoveToSpace5,
    WindowDirection::MoveToSpace6,
    WindowDirection::MoveToSpace7,
    WindowDirection::MoveToSpace8,
    WindowDirection::MoveToSpace9,
    WindowDirection::MoveToSpace10,
    WindowDirection::MoveToSpace11,
    WindowDirection::MoveToSpace12,
    WindowDirection::MoveToSpace13,
    WindowDirection::MoveToSpace14,
    WindowDirection::MoveToSpace15,
    WindowDirection::MoveToSpace16,
    WindowDirection::SwitchToPreviousSpace,
    WindowDirection::SwitchToNextSpace,
    WindowDirection::SwitchToSpace1,
    WindowDirection::SwitchToSpace2,
    WindowDirection::SwitchToSpace3,
    WindowDirection::SwitchToSpace4,
    WindowDirection::SwitchToSpace5,
    WindowDirection::SwitchToSpace6,
    WindowDirection::SwitchToSpace7,
    WindowDirection::SwitchToSpace8,
    WindowDirection::SwitchToSpace9,
    WindowDirection::SwitchToSpace10,
    WindowDirection::SwitchToSpace11,
    WindowDirection::SwitchToSpace12,
    WindowDirection::SwitchToSpace13,
    WindowDirection::SwitchToSpace14,
    WindowDirection::SwitchToSpace15,
    WindowDirection::SwitchToSpace16,
    WindowDirection::Larger,
    WindowDirection::Smaller,
    WindowDirection::ScaleUp,
    WindowDirection::ScaleDown,
    WindowDirection::ShrinkTop,
    WindowDirection::ShrinkBottom,
    WindowDirection::ShrinkRight,
    WindowDirection::ShrinkLeft,
    WindowDirection::ShrinkHorizontal,
    WindowDirection::ShrinkVertical,
    WindowDirection::GrowTop,
    WindowDirection::GrowBottom,
    WindowDirection::GrowRight,
    WindowDirection::GrowLeft,
    WindowDirection::GrowHorizontal,
    WindowDirection::GrowVertical,
    WindowDirection::MoveUp,
    WindowDirection::MoveDown,
    WindowDirection::MoveRight,
    WindowDirection::MoveLeft,
    WindowDirection::FocusUp,
    WindowDirection::FocusDown,
    WindowDirection::FocusRight,
    WindowDirection::FocusLeft,
    WindowDirection::FocusNextInStack,
    WindowDirection::Stash,
    WindowDirection::Unstash,
    WindowDirection::Custom,
    WindowDirection::Cycle,
];

impl WindowDirection {
    /// All variants in source declaration order.
    pub const ALL: [WindowDirection; 113] = ALL_DIRECTIONS;

    /// The raw storage value (`"RightHalf"`, `"MacOSCenter"`, ...).
    pub const fn raw(self) -> &'static str {
        match self {
            Self::NoAction => "NoAction",
            Self::NoSelection => "NoSelection",
            Self::Maximize => "Maximize",
            Self::AlmostMaximize => "AlmostMaximize",
            Self::Fullscreen => "Fullscreen",
            Self::MaximizeHeight => "MaximizeHeight",
            Self::MaximizeWidth => "MaximizeWidth",
            Self::FillAvailableSpace => "FillAvailableSpace",
            Self::Undo => "Undo",
            Self::InitialFrame => "InitialFrame",
            Self::Hide => "Hide",
            Self::Close => "Close",
            Self::Minimize => "Minimize",
            Self::MinimizeOthers => "MinimizeOthers",
            Self::MacOSCenter => "MacOSCenter",
            Self::Center => "Center",
            Self::TopHalf => "TopHalf",
            Self::RightHalf => "RightHalf",
            Self::BottomHalf => "BottomHalf",
            Self::LeftHalf => "LeftHalf",
            Self::HorizontalCenterHalf => "HorizontalCenterHalf",
            Self::VerticalCenterHalf => "VerticalCenterHalf",
            Self::TopLeftQuarter => "TopLeftQuarter",
            Self::TopRightQuarter => "TopRightQuarter",
            Self::BottomRightQuarter => "BottomRightQuarter",
            Self::BottomLeftQuarter => "BottomLeftQuarter",
            Self::RightThird => "RightThird",
            Self::RightTwoThirds => "RightTwoThirds",
            Self::HorizontalCenterThird => "HorizontalCenterThird",
            Self::LeftThird => "LeftThird",
            Self::LeftTwoThirds => "LeftTwoThirds",
            Self::FirstFourth => "FirstFourth",
            Self::SecondFourth => "SecondFourth",
            Self::ThirdFourth => "ThirdFourth",
            Self::FourthFourth => "FourthFourth",
            Self::LeftThreeFourths => "LeftThreeFourths",
            Self::RightThreeFourths => "RightThreeFourths",
            Self::TopThird => "TopThird",
            Self::TopTwoThirds => "TopTwoThirds",
            Self::VerticalCenterThird => "VerticalCenterThird",
            Self::BottomThird => "BottomThird",
            Self::BottomTwoThirds => "BottomTwoThirds",
            Self::NextScreen => "NextScreen",
            Self::PreviousScreen => "PreviousScreen",
            Self::LeftScreen => "LeftScreen",
            Self::RightScreen => "RightScreen",
            Self::TopScreen => "TopScreen",
            Self::BottomScreen => "BottomScreen",
            Self::NextSpace => "NextSpace",
            Self::PreviousSpace => "PreviousSpace",
            Self::MoveToSpace1 => "MoveToSpace1",
            Self::MoveToSpace2 => "MoveToSpace2",
            Self::MoveToSpace3 => "MoveToSpace3",
            Self::MoveToSpace4 => "MoveToSpace4",
            Self::MoveToSpace5 => "MoveToSpace5",
            Self::MoveToSpace6 => "MoveToSpace6",
            Self::MoveToSpace7 => "MoveToSpace7",
            Self::MoveToSpace8 => "MoveToSpace8",
            Self::MoveToSpace9 => "MoveToSpace9",
            Self::MoveToSpace10 => "MoveToSpace10",
            Self::MoveToSpace11 => "MoveToSpace11",
            Self::MoveToSpace12 => "MoveToSpace12",
            Self::MoveToSpace13 => "MoveToSpace13",
            Self::MoveToSpace14 => "MoveToSpace14",
            Self::MoveToSpace15 => "MoveToSpace15",
            Self::MoveToSpace16 => "MoveToSpace16",
            Self::SwitchToPreviousSpace => "SwitchToPreviousSpace",
            Self::SwitchToNextSpace => "SwitchToNextSpace",
            Self::SwitchToSpace1 => "SwitchToSpace1",
            Self::SwitchToSpace2 => "SwitchToSpace2",
            Self::SwitchToSpace3 => "SwitchToSpace3",
            Self::SwitchToSpace4 => "SwitchToSpace4",
            Self::SwitchToSpace5 => "SwitchToSpace5",
            Self::SwitchToSpace6 => "SwitchToSpace6",
            Self::SwitchToSpace7 => "SwitchToSpace7",
            Self::SwitchToSpace8 => "SwitchToSpace8",
            Self::SwitchToSpace9 => "SwitchToSpace9",
            Self::SwitchToSpace10 => "SwitchToSpace10",
            Self::SwitchToSpace11 => "SwitchToSpace11",
            Self::SwitchToSpace12 => "SwitchToSpace12",
            Self::SwitchToSpace13 => "SwitchToSpace13",
            Self::SwitchToSpace14 => "SwitchToSpace14",
            Self::SwitchToSpace15 => "SwitchToSpace15",
            Self::SwitchToSpace16 => "SwitchToSpace16",
            Self::Larger => "Larger",
            Self::Smaller => "Smaller",
            Self::ScaleUp => "ScaleUp",
            Self::ScaleDown => "ScaleDown",
            Self::ShrinkTop => "ShrinkTop",
            Self::ShrinkBottom => "ShrinkBottom",
            Self::ShrinkRight => "ShrinkRight",
            Self::ShrinkLeft => "ShrinkLeft",
            Self::ShrinkHorizontal => "ShrinkHorizontal",
            Self::ShrinkVertical => "ShrinkVertical",
            Self::GrowTop => "GrowTop",
            Self::GrowBottom => "GrowBottom",
            Self::GrowRight => "GrowRight",
            Self::GrowLeft => "GrowLeft",
            Self::GrowHorizontal => "GrowHorizontal",
            Self::GrowVertical => "GrowVertical",
            Self::MoveUp => "MoveUp",
            Self::MoveDown => "MoveDown",
            Self::MoveRight => "MoveRight",
            Self::MoveLeft => "MoveLeft",
            Self::FocusUp => "FocusUp",
            Self::FocusDown => "FocusDown",
            Self::FocusRight => "FocusRight",
            Self::FocusLeft => "FocusLeft",
            Self::FocusNextInStack => "FocusNextInStack",
            Self::Stash => "Stash",
            Self::Unstash => "Unstash",
            Self::Custom => "Custom",
            Self::Cycle => "Cycle",
        }
    }

    /// Parses a raw storage value (exact, case-sensitive).
    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|d| d.raw() == raw)
    }

    /// The kebab-case key used by automation (`NoAction` becomes `"none"`).
    pub fn automation_key(self) -> String {
        if self == Self::NoAction {
            "none".to_string()
        } else {
            kebab_case(self.raw())
        }
    }

    /// Matches an action name ignoring case and hyphens (`left-half`, `lefthalf`,
    /// `LeftHalf` all match `LeftHalf`; `noaction` matches `NoAction`).
    pub fn matching(name: &str) -> Option<Self> {
        let compact: String = name
            .chars()
            .filter(|c| *c != '-')
            .collect::<String>()
            .to_ascii_lowercase();
        if compact == "noaction" {
            return Some(Self::NoAction);
        }
        Self::ALL
            .iter()
            .copied()
            .find(|d| d.automation_key().replace('-', "") == compact)
    }

    /// English display name (used for the v1 automation `name` field and UI).
    pub fn display_name(self) -> String {
        match self {
            Self::NoAction | Self::NoSelection => "No Action".to_string(),
            Self::Fullscreen => "Full Screen".to_string(),
            Self::MacOSCenter => "macOS Center".to_string(),
            Self::ScaleUp => "Larger (Proportional)".to_string(),
            Self::ScaleDown => "Smaller (Proportional)".to_string(),
            Self::Close => "Close Window".to_string(),
            Self::FocusNextInStack => "Focus Next in Stack".to_string(),
            Self::NextSpace => "Move Window to Next Desktop".to_string(),
            Self::PreviousSpace => "Move Window to Previous Desktop".to_string(),
            Self::SwitchToPreviousSpace => "Switch to Previous Desktop".to_string(),
            Self::SwitchToNextSpace => "Switch to Next Desktop".to_string(),
            Self::MoveToSpace2
            | Self::MoveToSpace3
            | Self::MoveToSpace4
            | Self::MoveToSpace5
            | Self::MoveToSpace6
            | Self::MoveToSpace7
            | Self::MoveToSpace8
            | Self::MoveToSpace9
            | Self::MoveToSpace10
            | Self::MoveToSpace11
            | Self::MoveToSpace12
            | Self::MoveToSpace13
            | Self::MoveToSpace14
            | Self::MoveToSpace15
            | Self::MoveToSpace16
            | Self::MoveToSpace1 => match self.space_destination() {
                Some(SpaceDestination::Desktop(n)) => format!("Move Window to Desktop {n}"),
                _ => String::new(),
            },
            Self::SwitchToSpace2
            | Self::SwitchToSpace3
            | Self::SwitchToSpace4
            | Self::SwitchToSpace5
            | Self::SwitchToSpace6
            | Self::SwitchToSpace7
            | Self::SwitchToSpace8
            | Self::SwitchToSpace9
            | Self::SwitchToSpace10
            | Self::SwitchToSpace11
            | Self::SwitchToSpace12
            | Self::SwitchToSpace13
            | Self::SwitchToSpace14
            | Self::SwitchToSpace15
            | Self::SwitchToSpace16
            | Self::SwitchToSpace1 => match self.space_destination() {
                Some(SpaceDestination::Desktop(n)) => format!("Switch to Desktop {n}"),
                _ => String::new(),
            },
            other => split_camel_words(other.raw()),
        }
    }

    fn is_move_to_space(self) -> bool {
        matches!(
            self,
            Self::MoveToSpace1
                | Self::MoveToSpace2
                | Self::MoveToSpace3
                | Self::MoveToSpace4
                | Self::MoveToSpace5
                | Self::MoveToSpace6
                | Self::MoveToSpace7
                | Self::MoveToSpace8
                | Self::MoveToSpace9
                | Self::MoveToSpace10
                | Self::MoveToSpace11
                | Self::MoveToSpace12
                | Self::MoveToSpace13
                | Self::MoveToSpace14
                | Self::MoveToSpace15
                | Self::MoveToSpace16
        )
    }

    fn is_switch_to_space(self) -> bool {
        matches!(
            self,
            Self::SwitchToSpace1
                | Self::SwitchToSpace2
                | Self::SwitchToSpace3
                | Self::SwitchToSpace4
                | Self::SwitchToSpace5
                | Self::SwitchToSpace6
                | Self::SwitchToSpace7
                | Self::SwitchToSpace8
                | Self::SwitchToSpace9
                | Self::SwitchToSpace10
                | Self::SwitchToSpace11
                | Self::SwitchToSpace12
                | Self::SwitchToSpace13
                | Self::SwitchToSpace14
                | Self::SwitchToSpace15
                | Self::SwitchToSpace16
        )
    }

    fn space_number(self) -> Option<u8> {
        match self {
            Self::MoveToSpace1 | Self::SwitchToSpace1 => Some(1),
            Self::MoveToSpace2 | Self::SwitchToSpace2 => Some(2),
            Self::MoveToSpace3 | Self::SwitchToSpace3 => Some(3),
            Self::MoveToSpace4 | Self::SwitchToSpace4 => Some(4),
            Self::MoveToSpace5 | Self::SwitchToSpace5 => Some(5),
            Self::MoveToSpace6 | Self::SwitchToSpace6 => Some(6),
            Self::MoveToSpace7 | Self::SwitchToSpace7 => Some(7),
            Self::MoveToSpace8 | Self::SwitchToSpace8 => Some(8),
            Self::MoveToSpace9 | Self::SwitchToSpace9 => Some(9),
            Self::MoveToSpace10 | Self::SwitchToSpace10 => Some(10),
            Self::MoveToSpace11 | Self::SwitchToSpace11 => Some(11),
            Self::MoveToSpace12 | Self::SwitchToSpace12 => Some(12),
            Self::MoveToSpace13 | Self::SwitchToSpace13 => Some(13),
            Self::MoveToSpace14 | Self::SwitchToSpace14 => Some(14),
            Self::MoveToSpace15 | Self::SwitchToSpace15 => Some(15),
            Self::MoveToSpace16 | Self::SwitchToSpace16 => Some(16),
            _ => None,
        }
    }

    /// Whether this is a no-op action (`NoAction` or `NoSelection`).
    pub fn is_no_op(self) -> bool {
        matches!(self, Self::NoAction | Self::NoSelection)
    }

    /// Whether the action switches the target screen.
    pub fn will_change_screen(self) -> bool {
        matches!(
            self,
            Self::NextScreen
                | Self::PreviousScreen
                | Self::LeftScreen
                | Self::RightScreen
                | Self::TopScreen
                | Self::BottomScreen
        )
    }

    /// Whether the action switches the virtual desktop (`SwitchTo*`).
    pub fn switches_desktop(self) -> bool {
        self.is_switch_to_space()
            || matches!(self, Self::SwitchToNextSpace | Self::SwitchToPreviousSpace)
    }

    /// Whether the action involves spaces/virtual desktops (moving or switching).
    pub fn will_change_space(self) -> bool {
        matches!(self, Self::NextSpace | Self::PreviousSpace)
            || self.is_move_to_space()
            || self.switches_desktop()
    }

    /// Whether this is `Larger`/`Smaller`/`ScaleUp`/`ScaleDown`.
    pub fn will_adjust_size(self) -> bool {
        matches!(
            self,
            Self::Larger | Self::Smaller | Self::ScaleUp | Self::ScaleDown
        )
    }

    /// Whether this is one of the `Shrink*` actions.
    pub fn will_shrink(self) -> bool {
        matches!(
            self,
            Self::ShrinkTop
                | Self::ShrinkBottom
                | Self::ShrinkRight
                | Self::ShrinkLeft
                | Self::ShrinkHorizontal
                | Self::ShrinkVertical
        )
    }

    /// Whether this is one of the `Grow*` actions.
    pub fn will_grow(self) -> bool {
        matches!(
            self,
            Self::GrowTop
                | Self::GrowBottom
                | Self::GrowRight
                | Self::GrowLeft
                | Self::GrowHorizontal
                | Self::GrowVertical
        )
    }

    /// Whether this is a `Move*` action.
    pub fn will_move(self) -> bool {
        matches!(
            self,
            Self::MoveUp | Self::MoveDown | Self::MoveRight | Self::MoveLeft
        )
    }

    /// Whether this is a focus navigation action.
    pub fn will_focus_window(self) -> bool {
        matches!(
            self,
            Self::FocusUp
                | Self::FocusDown
                | Self::FocusRight
                | Self::FocusLeft
                | Self::FocusNextInStack
        )
    }

    /// Whether the action requires a target window.
    pub fn needs_window(self) -> bool {
        !(self == Self::NoSelection
            || self.will_focus_window()
            || self.will_change_screen()
            || self.switches_desktop())
    }

    /// Whether this action centers the window.
    pub fn will_center(self) -> bool {
        matches!(
            self,
            Self::Center
                | Self::MacOSCenter
                | Self::VerticalCenterHalf
                | Self::HorizontalCenterHalf
        )
    }

    /// Whether this action has user-customizable parameters (`Custom`, `Stash`).
    pub fn is_customizable(self) -> bool {
        matches!(self, Self::Custom | Self::Stash)
    }

    /// The action that undoes a step of this one, if any.
    pub fn opposite(self) -> Option<Self> {
        match self {
            Self::Larger => Some(Self::Smaller),
            Self::Smaller => Some(Self::Larger),
            Self::ScaleUp => Some(Self::ScaleDown),
            Self::ScaleDown => Some(Self::ScaleUp),
            Self::ShrinkTop => Some(Self::GrowTop),
            Self::ShrinkBottom => Some(Self::GrowBottom),
            Self::ShrinkRight => Some(Self::GrowRight),
            Self::ShrinkLeft => Some(Self::GrowLeft),
            Self::ShrinkHorizontal => Some(Self::GrowHorizontal),
            Self::ShrinkVertical => Some(Self::GrowVertical),
            Self::GrowTop => Some(Self::ShrinkTop),
            Self::GrowBottom => Some(Self::ShrinkBottom),
            Self::GrowRight => Some(Self::ShrinkRight),
            Self::GrowLeft => Some(Self::ShrinkLeft),
            Self::GrowHorizontal => Some(Self::ShrinkHorizontal),
            Self::GrowVertical => Some(Self::ShrinkVertical),
            Self::MoveUp => Some(Self::MoveDown),
            Self::MoveDown => Some(Self::MoveUp),
            Self::MoveRight => Some(Self::MoveLeft),
            Self::MoveLeft => Some(Self::MoveRight),
            Self::FocusUp => Some(Self::FocusDown),
            Self::FocusDown => Some(Self::FocusUp),
            Self::FocusRight => Some(Self::FocusLeft),
            Self::FocusLeft => Some(Self::FocusRight),
            _ => None,
        }
    }

    /// Whether this action produces a concrete target frame.
    pub fn has_target_frame(self) -> bool {
        !(matches!(
            self,
            Self::NoAction
                | Self::NoSelection
                | Self::Cycle
                | Self::Minimize
                | Self::MinimizeOthers
                | Self::Hide
                | Self::Close
        ) || self.will_focus_window()
            || self.will_change_space()
            || self.will_change_screen())
    }

    /// Whether the radial menu shows a direction indicator for this action.
    pub fn has_radial_menu_angle(self) -> bool {
        !(matches!(
            self,
            Self::NoAction
                | Self::NoSelection
                | Self::Minimize
                | Self::MinimizeOthers
                | Self::Hide
                | Self::Close
                | Self::InitialFrame
                | Self::Undo
                | Self::Cycle
        ) || self.should_fill_radial_menu()
            || self.will_change_screen()
            || self.will_change_space()
            || self.will_adjust_size()
            || self.will_shrink()
            || self.will_grow()
            || self.will_move()
            || self.will_focus_window())
    }

    /// Whether the radial menu is drawn filled (no direction selection).
    pub fn should_fill_radial_menu(self) -> bool {
        matches!(
            self,
            Self::Fullscreen
                | Self::Maximize
                | Self::AlmostMaximize
                | Self::MaximizeHeight
                | Self::MaximizeWidth
                | Self::FillAvailableSpace
        ) || self.will_center()
    }

    /// Focus-navigation direction (None for non-focus actions and `FocusNextInStack`).
    pub fn focus_direction(self) -> Option<NavDirection> {
        match self {
            Self::FocusLeft => Some(NavDirection::Left),
            Self::FocusRight => Some(NavDirection::Right),
            Self::FocusUp => Some(NavDirection::Top),
            Self::FocusDown => Some(NavDirection::Bottom),
            _ => None,
        }
    }

    /// Space/virtual-desktop destination.
    pub fn space_destination(self) -> Option<SpaceDestination> {
        match self {
            Self::NextSpace | Self::SwitchToNextSpace => Some(SpaceDestination::NextSpace),
            Self::PreviousSpace | Self::SwitchToPreviousSpace => {
                Some(SpaceDestination::PreviousSpace)
            }
            _ => self.space_number().map(SpaceDestination::Desktop),
        }
    }

    /// Whether this action can run on its own (not no-op, not customizable, not cycle).
    pub fn is_runnable_on_its_own(self) -> bool {
        !self.is_no_op() && !self.is_customizable() && self != Self::Cycle
    }

    /// Stash edge for `Stash` (default anchor `TopLeft`); `None` for other actions.
    pub fn stash_edge(self) -> Option<StashEdge> {
        if self != Self::Stash {
            return None;
        }
        Self::stash_edge_for_anchor(Some(CustomWindowActionAnchor::TopLeft))
    }

    /// Stash edge for a given anchor (normalization per docs/03 §3).
    pub fn stash_edge_for_anchor(anchor: Option<CustomWindowActionAnchor>) -> Option<StashEdge> {
        use CustomWindowActionAnchor as A;
        match anchor {
            Some(A::Right) | Some(A::TopRight) | Some(A::BottomRight) => Some(StashEdge::Right),
            Some(A::Bottom) => Some(StashEdge::Bottom),
            Some(A::Left) | Some(A::TopLeft) | Some(A::BottomLeft) => Some(StashEdge::Left),
            // `none`, `top`, `center`, `macOSCenter` normalize to topLeft, but `top` and
            // the like have no stash edge per StashDirection; only the normalized
            // topLeft default applies when no anchor was provided.
            Some(A::None) | None => Some(StashEdge::Left),
            Some(A::Top) | Some(A::Center) | Some(A::MacOSCenter) => None,
        }
    }

    /// Normalized frame multipliers `(x, y, width, height)` in a 0..1 space.
    pub fn frame_multiply_values(self) -> Option<Rect> {
        let v = |x: f64, y: f64, w: f64, h: f64| Some(Rect::new(x, y, w, h));
        match self {
            Self::Maximize => v(0.0, 0.0, 1.0, 1.0),
            Self::AlmostMaximize => v(0.5 / 10.0, 0.5 / 10.0, 9.0 / 10.0, 9.0 / 10.0),
            Self::Fullscreen => v(0.0, 0.0, 1.0, 1.0),
            Self::TopHalf => v(0.0, 0.0, 1.0, 1.0 / 2.0),
            Self::RightHalf => v(1.0 / 2.0, 0.0, 1.0 / 2.0, 1.0),
            Self::BottomHalf => v(0.0, 1.0 / 2.0, 1.0, 1.0 / 2.0),
            Self::LeftHalf => v(0.0, 0.0, 1.0 / 2.0, 1.0),
            Self::HorizontalCenterHalf => v(1.0 / 4.0, 0.0, 1.0 / 2.0, 1.0),
            Self::VerticalCenterHalf => v(0.0, 1.0 / 4.0, 1.0, 1.0 / 2.0),
            Self::TopLeftQuarter => v(0.0, 0.0, 1.0 / 2.0, 1.0 / 2.0),
            Self::TopRightQuarter => v(1.0 / 2.0, 0.0, 1.0 / 2.0, 1.0 / 2.0),
            Self::BottomRightQuarter => v(1.0 / 2.0, 1.0 / 2.0, 1.0 / 2.0, 1.0 / 2.0),
            Self::BottomLeftQuarter => v(0.0, 1.0 / 2.0, 1.0 / 2.0, 1.0 / 2.0),
            Self::RightThird => v(2.0 / 3.0, 0.0, 1.0 / 3.0, 1.0),
            Self::RightTwoThirds => v(1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0),
            Self::HorizontalCenterThird => v(1.0 / 3.0, 0.0, 1.0 / 3.0, 1.0),
            Self::LeftThird => v(0.0, 0.0, 1.0 / 3.0, 1.0),
            Self::LeftTwoThirds => v(0.0, 0.0, 2.0 / 3.0, 1.0),
            Self::TopThird => v(0.0, 0.0, 1.0, 1.0 / 3.0),
            Self::TopTwoThirds => v(0.0, 0.0, 1.0, 2.0 / 3.0),
            Self::VerticalCenterThird => v(0.0, 1.0 / 3.0, 1.0, 1.0 / 3.0),
            Self::BottomThird => v(0.0, 2.0 / 3.0, 1.0, 1.0 / 3.0),
            Self::BottomTwoThirds => v(0.0, 1.0 / 3.0, 1.0, 2.0 / 3.0),
            Self::FirstFourth => v(0.0, 0.0, 1.0 / 4.0, 1.0),
            Self::SecondFourth => v(1.0 / 4.0, 0.0, 1.0 / 4.0, 1.0),
            Self::ThirdFourth => v(2.0 / 4.0, 0.0, 1.0 / 4.0, 1.0),
            Self::FourthFourth => v(3.0 / 4.0, 0.0, 1.0 / 4.0, 1.0),
            Self::LeftThreeFourths => v(0.0, 0.0, 3.0 / 4.0, 1.0),
            Self::RightThreeFourths => v(1.0 / 4.0, 0.0, 3.0 / 4.0, 1.0),
            _ => None,
        }
    }
}

impl fmt::Display for WindowDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.raw())
    }
}

impl FromStr for WindowDirection {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_raw(s).ok_or_else(|| format!("unknown WindowDirection: {s}"))
    }
}

impl Serialize for WindowDirection {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.raw())
    }
}

impl<'de> Deserialize<'de> for WindowDirection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::from_raw(&raw)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown WindowDirection: {raw}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_has_113_unique_variants() {
        assert_eq!(WindowDirection::ALL.len(), 113);
        let mut raws: Vec<&str> = WindowDirection::ALL.iter().map(|d| d.raw()).collect();
        raws.sort_unstable();
        raws.dedup();
        assert_eq!(raws.len(), 113);
    }

    #[test]
    fn raw_round_trip_and_serde() {
        for d in WindowDirection::ALL {
            assert_eq!(WindowDirection::from_raw(d.raw()), Some(d));
            let json = serde_json::to_string(&d).unwrap();
            assert_eq!(json, format!("\"{}\"", d.raw()));
            let back: WindowDirection = serde_json::from_str(&json).unwrap();
            assert_eq!(back, d);
        }
        assert!(serde_json::from_str::<WindowDirection>("\"Nope\"").is_err());
    }

    #[test]
    fn automation_keys() {
        assert_eq!(WindowDirection::NoAction.automation_key(), "none");
        assert_eq!(
            WindowDirection::NoSelection.automation_key(),
            "no-selection"
        );
        assert_eq!(WindowDirection::LeftHalf.automation_key(), "left-half");
        assert_eq!(
            WindowDirection::MacOSCenter.automation_key(),
            "macos-center"
        );
        assert_eq!(
            WindowDirection::RightTwoThirds.automation_key(),
            "right-two-thirds"
        );
        assert_eq!(
            WindowDirection::MoveToSpace12.automation_key(),
            "move-to-space-12"
        );
        assert_eq!(
            WindowDirection::SwitchToSpace16.automation_key(),
            "switch-to-space-16"
        );
        assert_eq!(
            WindowDirection::FocusNextInStack.automation_key(),
            "focus-next-in-stack"
        );
        assert_eq!(kebab_case("HTTPServer"), "http-server");
        // All automation keys unique.
        let mut keys: Vec<String> = WindowDirection::ALL
            .iter()
            .map(|d| d.automation_key())
            .collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 113);
    }

    #[test]
    fn matching_is_lenient() {
        assert_eq!(
            WindowDirection::matching("left-half"),
            Some(WindowDirection::LeftHalf)
        );
        assert_eq!(
            WindowDirection::matching("lefthalf"),
            Some(WindowDirection::LeftHalf)
        );
        assert_eq!(
            WindowDirection::matching("LeftHalf"),
            Some(WindowDirection::LeftHalf)
        );
        assert_eq!(
            WindowDirection::matching("noaction"),
            Some(WindowDirection::NoAction)
        );
        assert_eq!(
            WindowDirection::matching("macos-center"),
            Some(WindowDirection::MacOSCenter)
        );
        assert_eq!(WindowDirection::matching("bogus"), None);
    }

    #[test]
    fn display_names() {
        assert_eq!(WindowDirection::NoAction.display_name(), "No Action");
        assert_eq!(WindowDirection::NoSelection.display_name(), "No Action");
        assert_eq!(WindowDirection::Fullscreen.display_name(), "Full Screen");
        assert_eq!(WindowDirection::MacOSCenter.display_name(), "macOS Center");
        assert_eq!(
            WindowDirection::TopLeftQuarter.display_name(),
            "Top Left Quarter"
        );
        assert_eq!(
            WindowDirection::ScaleUp.display_name(),
            "Larger (Proportional)"
        );
        assert_eq!(
            WindowDirection::MoveToSpace3.display_name(),
            "Move Window to Desktop 3"
        );
        assert_eq!(
            WindowDirection::SwitchToSpace16.display_name(),
            "Switch to Desktop 16"
        );
        assert_eq!(
            WindowDirection::FocusNextInStack.display_name(),
            "Focus Next in Stack"
        );
    }

    #[test]
    fn frame_multiply_values_match_table() {
        let m = |d: WindowDirection| d.frame_multiply_values();
        assert_eq!(
            m(WindowDirection::Maximize),
            Some(Rect::new(0.0, 0.0, 1.0, 1.0))
        );
        assert_eq!(
            m(WindowDirection::AlmostMaximize),
            Some(Rect::new(0.05, 0.05, 0.9, 0.9))
        );
        assert_eq!(
            m(WindowDirection::TopHalf),
            Some(Rect::new(0.0, 0.0, 1.0, 0.5))
        );
        assert_eq!(
            m(WindowDirection::RightTwoThirds),
            Some(Rect::new(1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0))
        );
        assert_eq!(
            m(WindowDirection::ThirdFourth),
            Some(Rect::new(0.5, 0.0, 0.25, 1.0))
        );
        assert_eq!(
            m(WindowDirection::BottomTwoThirds),
            Some(Rect::new(0.0, 1.0 / 3.0, 1.0, 2.0 / 3.0))
        );
        assert_eq!(m(WindowDirection::Center), None);
        assert_eq!(m(WindowDirection::Custom), None);
        let count = WindowDirection::ALL
            .iter()
            .filter(|d| d.frame_multiply_values().is_some())
            .count();
        assert_eq!(count, 29);
    }

    #[test]
    fn property_group_sizes() {
        let count = |f: fn(WindowDirection) -> bool| {
            WindowDirection::ALL
                .iter()
                .copied()
                .filter(|d| f(*d))
                .count()
        };
        assert_eq!(count(|d| d.is_no_op()), 2);
        assert_eq!(count(|d| d.will_change_screen()), 6);
        assert_eq!(count(|d| d.switches_desktop()), 18);
        assert_eq!(count(|d| d.will_change_space()), 36);
        assert_eq!(count(|d| d.will_adjust_size()), 4);
        assert_eq!(count(|d| d.will_shrink()), 6);
        assert_eq!(count(|d| d.will_grow()), 6);
        assert_eq!(count(|d| d.will_move()), 4);
        assert_eq!(count(|d| d.will_focus_window()), 5);
        assert_eq!(count(|d| d.needs_window()), 83);
        assert_eq!(count(|d| d.will_center()), 4);
        assert_eq!(count(|d| d.is_customizable()), 2);
        assert_eq!(count(|d| d.opposite().is_some()), 24);
        assert_eq!(count(|d| d.has_target_frame()), 59);
        assert_eq!(count(|d| d.should_fill_radial_menu()), 10);
        assert_eq!(count(|d| d.has_radial_menu_angle()), 27);
        assert_eq!(count(|d| d.is_runnable_on_its_own()), 108);
        assert_eq!(count(|d| d.space_destination().is_some()), 36);
    }

    #[test]
    fn opposites_are_involutive() {
        for d in WindowDirection::ALL {
            if let Some(opp) = d.opposite() {
                assert_eq!(opp.opposite(), Some(d), "{d:?}");
            }
        }
    }

    #[test]
    fn focus_and_space_helpers() {
        assert_eq!(
            WindowDirection::FocusLeft.focus_direction(),
            Some(NavDirection::Left)
        );
        assert_eq!(WindowDirection::FocusNextInStack.focus_direction(), None);
        assert_eq!(
            WindowDirection::SwitchToSpace4.space_destination(),
            Some(SpaceDestination::Desktop(4))
        );
        assert_eq!(
            WindowDirection::NextSpace.space_destination(),
            Some(SpaceDestination::NextSpace)
        );
        assert_eq!(WindowDirection::Center.space_destination(), None);
        assert_eq!(WindowDirection::Stash.stash_edge(), Some(StashEdge::Left));
        assert_eq!(WindowDirection::Center.stash_edge(), None);
        assert_eq!(
            WindowDirection::stash_edge_for_anchor(Some(CustomWindowActionAnchor::BottomRight)),
            Some(StashEdge::Right)
        );
        assert_eq!(
            WindowDirection::stash_edge_for_anchor(Some(CustomWindowActionAnchor::Bottom)),
            Some(StashEdge::Bottom)
        );
        assert_eq!(
            WindowDirection::stash_edge_for_anchor(Some(CustomWindowActionAnchor::Top)),
            None
        );
    }

    #[test]
    fn radial_menu_flag_sets() {
        assert!(WindowDirection::TopHalf.has_radial_menu_angle());
        assert!(!WindowDirection::Maximize.has_radial_menu_angle());
        assert!(WindowDirection::Maximize.should_fill_radial_menu());
        assert!(WindowDirection::VerticalCenterHalf.should_fill_radial_menu());
        assert!(WindowDirection::Minimize.needs_window());
        assert!(!WindowDirection::NoSelection.needs_window());
        assert!(!WindowDirection::SwitchToSpace1.needs_window());
        assert!(!WindowDirection::NextScreen.needs_window());
    }
}
