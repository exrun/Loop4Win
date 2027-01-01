//! Action picker data: the categorized [`WindowDirection`] list used by the
//! keybind, gesture and radial-menu editors (docs/05 §9.5 `ActionPickerView`).

use loop_core::action::{BindingLinkKind, BindingTarget, WindowAction};
use loop_core::direction::WindowDirection::{self, *};

/// Title of the picker's last section (`Custom`, and `Cycle` outside cycles).
pub const MORE_TITLE: &str = "More";

/// One picker row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerEntry {
    /// The direction picking this row selects.
    pub direction: WindowDirection,
    /// The name shown in the list.
    pub label: String,
    /// The kebab-case automation key (`left-half`), shown as a hint and used by
    /// the CLI.
    pub key: String,
}

/// The picker's direction sections, in display order
/// (`PickerSection.windowDirections`, docs/05 §9.5).
pub const CATEGORIES: &[(&str, &[WindowDirection])] = &[
    (
        "General",
        &[
            Fullscreen,
            Maximize,
            AlmostMaximize,
            MaximizeHeight,
            MaximizeWidth,
            FillAvailableSpace,
            Center,
            MacOSCenter,
            Minimize,
            MinimizeOthers,
            Hide,
            Close,
        ],
    ),
    (
        "Halves",
        &[
            TopHalf,
            VerticalCenterHalf,
            BottomHalf,
            LeftHalf,
            HorizontalCenterHalf,
            RightHalf,
        ],
    ),
    (
        "Quarters",
        &[
            TopLeftQuarter,
            TopRightQuarter,
            BottomLeftQuarter,
            BottomRightQuarter,
        ],
    ),
    (
        "Horizontal Thirds",
        &[
            RightThird,
            RightTwoThirds,
            HorizontalCenterThird,
            LeftTwoThirds,
            LeftThird,
        ],
    ),
    (
        "Vertical Thirds",
        &[
            TopThird,
            TopTwoThirds,
            VerticalCenterThird,
            BottomTwoThirds,
            BottomThird,
        ],
    ),
    (
        "Horizontal Fourths",
        &[
            FirstFourth,
            SecondFourth,
            ThirdFourth,
            FourthFourth,
            LeftThreeFourths,
            RightThreeFourths,
        ],
    ),
    (
        "Screen Switching",
        &[
            NextScreen,
            PreviousScreen,
            LeftScreen,
            RightScreen,
            TopScreen,
            BottomScreen,
        ],
    ),
    (
        "Move Window to Desktop",
        &[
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
        ],
    ),
    (
        "Switch Desktop",
        &[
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
        ],
    ),
    ("Size Adjustment", &[Larger, Smaller, ScaleUp, ScaleDown]),
    (
        "Shrink",
        &[
            ShrinkTop,
            ShrinkBottom,
            ShrinkRight,
            ShrinkLeft,
            ShrinkHorizontal,
            ShrinkVertical,
        ],
    ),
    (
        "Grow",
        &[
            GrowTop,
            GrowBottom,
            GrowRight,
            GrowLeft,
            GrowHorizontal,
            GrowVertical,
        ],
    ),
    ("Move", &[MoveUp, MoveDown, MoveRight, MoveLeft]),
    (
        "Focus",
        &[FocusUp, FocusDown, FocusRight, FocusLeft, FocusNextInStack],
    ),
    ("Stash", &[Stash, Unstash]),
    ("Go Back", &[InitialFrame, Undo]),
];

/// The picker row for a direction.
pub fn entry(direction: WindowDirection) -> PickerEntry {
    PickerEntry {
        direction,
        label: direction.display_name(),
        key: direction.automation_key(),
    }
}

/// The "More" section: `Custom`, plus `Cycle` outside cycle steps.
pub fn more_entries(in_cycle: bool) -> Vec<PickerEntry> {
    let mut directions = vec![Custom];
    if !in_cycle {
        directions.push(Cycle);
    }
    directions.into_iter().map(entry).collect()
}

/// Search score: 0 prefix, 1 substring, 2 subsequence, `None` no match.
pub fn fuzzy_score(text: &str, pattern: &str) -> Option<u8> {
    let text = text.to_ascii_lowercase();
    let pattern = pattern.trim().to_ascii_lowercase();
    if pattern.is_empty() {
        return Some(0);
    }
    if text.starts_with(&pattern) {
        return Some(0);
    }
    if text.contains(&pattern) {
        return Some(1);
    }
    let mut remaining = text.chars();
    pattern
        .chars()
        .all(|wanted| remaining.any(|candidate| candidate == wanted))
        .then_some(2)
}

/// A row's best score against `pattern`, from either its label or its key.
fn score_entry(entry: &PickerEntry, pattern: &str) -> Option<u8> {
    if pattern.is_empty() {
        return Some(0);
    }
    let label = fuzzy_score(&entry.label, pattern);
    let key = fuzzy_score(&entry.key, pattern);
    match (label, key) {
        (Some(by_label), Some(by_key)) => Some(by_label.min(by_key)),
        (by_label, by_key) => by_label.or(by_key),
    }
}

/// The sections to show for `search`; `More` always comes last and the rows of
/// each section are sorted by score.
pub fn sections(search: &str, in_cycle: bool) -> Vec<(&'static str, Vec<PickerEntry>)> {
    let pattern = search.trim().to_ascii_lowercase();
    let mut sections: Vec<(&'static str, Vec<PickerEntry>)> = Vec::new();
    for (title, directions) in CATEGORIES {
        let mut scored: Vec<(u8, PickerEntry)> = directions
            .iter()
            .copied()
            .filter_map(|direction| {
                let entry = entry(direction);
                score_entry(&entry, &pattern).map(|score| (score, entry))
            })
            .collect();
        scored.sort_by_key(|(score, _)| *score);
        if !scored.is_empty() {
            sections.push((title, scored.into_iter().map(|(_, e)| e).collect()));
        }
    }
    let more: Vec<PickerEntry> = more_entries(in_cycle)
        .into_iter()
        .filter(|entry| score_entry(entry, &pattern).is_some())
        .collect();
    if !more.is_empty() {
        sections.push((MORE_TITLE, more));
    }
    sections
}

/// The action's display name: custom name, cycle step names or direction name.
pub fn action_label(action: &WindowAction) -> String {
    action.get_name(&|_| None)
}

/// A binding target's label; links show what they point at.
pub fn target_label(target: &BindingTarget) -> String {
    match target {
        BindingTarget::Action { action } => action_label(action),
        BindingTarget::Link { link } => {
            format!("Linked {} '{}'", link_kind_name(link.kind), link.reference)
        }
    }
}

/// The kind name shown for a binding link.
pub fn link_kind_name(kind: BindingLinkKind) -> &'static str {
    match kind {
        BindingLinkKind::Keybind => "keybind",
        BindingLinkKind::Gesture => "gesture",
        BindingLinkKind::RadialMenu => "radial menu",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::action::BindingLink;

    #[test]
    fn categories_cover_every_pickable_direction_exactly_once() {
        let mut listed: Vec<WindowDirection> = CATEGORIES
            .iter()
            .flat_map(|(_, directions)| directions.iter().copied())
            .chain(more_entries(false).into_iter().map(|entry| entry.direction))
            .collect();
        listed.sort_by_key(|direction| direction.automation_key());

        let mut expected: Vec<WindowDirection> = WindowDirection::ALL
            .iter()
            .copied()
            .filter(|direction| {
                !matches!(
                    direction,
                    WindowDirection::NoAction | WindowDirection::NoSelection
                )
            })
            .collect();
        expected.sort_by_key(|direction| direction.automation_key());
        assert_eq!(listed, expected);
    }

    #[test]
    fn more_section_holds_custom_and_cycle_in_that_order() {
        let more: Vec<WindowDirection> = more_entries(false)
            .into_iter()
            .map(|entry| entry.direction)
            .collect();
        assert_eq!(more, vec![WindowDirection::Custom, WindowDirection::Cycle]);
        let in_cycle: Vec<WindowDirection> = more_entries(true)
            .into_iter()
            .map(|entry| entry.direction)
            .collect();
        assert_eq!(in_cycle, vec![WindowDirection::Custom]);
    }

    #[test]
    fn fuzzy_score_ranks_prefix_before_substring_before_subsequence() {
        assert_eq!(fuzzy_score("Left Half", "left"), Some(0));
        assert_eq!(fuzzy_score("Left Half", "half"), Some(1));
        assert_eq!(fuzzy_score("Left Half", "lh"), Some(2));
        assert_eq!(fuzzy_score("Left Half", "zz"), None);
        assert_eq!(fuzzy_score("Left Half", ""), Some(0));
    }

    #[test]
    fn search_filters_sections_and_keeps_more_last() {
        let all = sections("", false);
        assert_eq!(
            all.last().map(|(title, _)| *title),
            Some(MORE_TITLE),
            "More must be the last section"
        );
        assert_eq!(all.first().map(|(title, _)| *title), Some("General"));

        let maximize = sections("maximize", false);
        let labels: Vec<String> = maximize
            .iter()
            .flat_map(|(_, entries)| entries.iter().map(|entry| entry.label.clone()))
            .collect();
        assert!(labels.iter().any(|label| label == "Maximize"), "{labels:?}");
        assert!(
            maximize
                .iter()
                .position(|(title, _)| *title == MORE_TITLE)
                .is_none_or(|index| index + 1 == maximize.len()),
            "More is either hidden or the last section"
        );
        assert!(
            labels
                .iter()
                .all(|label| label.to_ascii_lowercase().contains("maxim"))
        );

        // "custom" only matches the More section, and Cycle is not offered in a cycle.
        let custom = sections("custom", false);
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].0, MORE_TITLE);
        assert_eq!(custom[0].1.len(), 1);
        assert_eq!(custom[0].1[0].direction, WindowDirection::Custom);

        let in_cycle = sections("cycle", true);
        assert!(
            in_cycle.iter().all(|(_, entries)| entries.is_empty()),
            "no direction matches 'cycle' and Cycle is hidden inside a cycle"
        );
    }
    #[test]
    fn labels_describe_actions_and_links() {
        let action = WindowAction::new(WindowDirection::LeftHalf);
        assert_eq!(action_label(&action), "Left Half");

        let mut named = WindowAction::new(WindowDirection::Custom);
        named.name = Some("Reading".to_string());
        assert_eq!(action_label(&named), "Reading");

        let target = BindingTarget::Link {
            link: BindingLink {
                kind: BindingLinkKind::Keybind,
                reference: "maximize".to_string(),
            },
        };
        assert_eq!(target_label(&target), "Linked keybind 'maximize'");
        assert_eq!(target_label(&BindingTarget::Action { action }), "Left Half");
    }
}
