//! Automation runner and catalog (docs/06 §5, §6; tasks M3-9 and M3-10).
//!
//! This module decides *what* to list, *what* to run and *what* to report. Everything
//! platform specific — the window list, the window id registry, monitors and the
//! actual window action engine — is asked from a [`RunnerHost`], which the coordinator
//! thread implements. That keeps the whole protocol testable without Win32.
//!
//! Entry point: [`handle_request`] takes the raw request text read from the pipe and
//! returns the JSON envelope of docs/06 §3.

use std::collections::{BTreeSet, HashMap};

use loop_core::action::{BindingLink, BindingLinkKind, BindingTarget, WindowAction};
use loop_core::automation::{
    LegacyNameScope, LoopActionSummary, LoopAutomationError, LoopAutomationErrorCode,
    LoopAutomationResponse, LoopAutomationResult, LoopBindingKind, LoopBindingSummary,
    LoopBoundAction, LoopListSubject, LoopRect, LoopRoute, LoopRunResult, LoopScreenSummary,
    LoopTarget, LoopTargetOptions, LoopWindowSummary, parse_legacy_named_action,
};
use loop_core::bindings::{BindingIdentity, BindingLinkResolver, GestureBinding, Keybind};
use loop_core::config::Settings;
use loop_core::direction::WindowDirection;
use loop_core::geom::Rect;
use loop_core::keycode::KeyCode;
use loop_win::monitor::MonitorInfo;
use loop_win::{WinWindow, visible_frame, window_rect};

/// Fallback used when a response cannot be serialized (docs/06 §3.5 item 6).
const CANNOT_ENCODE: &str = r#"{"error":{"availableRoutes":null,"code":"failed","message":"Couldn’t encode the response","replacementRoute":null},"result":null,"success":false,"version":1}"#;

/// Route list name for `list actions`.
const ACTIONS_ROUTE: &str = "loop://list/actions";
/// Route list name for `list windows`.
const WINDOWS_ROUTE: &str = "loop://list/windows";
/// Route list name for `list screens`.
const SCREENS_ROUTE: &str = "loop://list/screens";
/// Route list name for `list keybinds`.
const KEYBINDS_ROUTE: &str = "loop://list/keybinds";

// ---------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------

/// Everything the runner needs from the daemon.
///
/// Only the first six methods are required; the rest have working defaults that use
/// `loop-win` directly, so a coordinator can override them when it has better data
/// (and tests can replace them entirely).
pub trait RunnerHost {
    /// The live settings snapshot.
    fn settings(&self) -> &Settings;
    /// Listable top-level windows in Z order (`list_top_level_windows`).
    fn windows(&self) -> Vec<WinWindow>;
    /// The protocol id of a window (`WindowRegistry::id_of`).
    fn registry_id(&self, hwnd: WinWindow) -> Option<u32>;
    /// The window behind a protocol id (`WindowRegistry::hwnd_of`).
    fn hwnd_by_id(&self, id: u32) -> Option<WinWindow>;
    /// The resolved screen as `(id, frame)`; `None` asks for the default screen of a
    /// `run` (the screen under the cursor or of the target window).
    fn screen_frame(&self, screen_id: Option<u32>) -> Option<(u32, Rect)>;
    /// Runs `action` on `window`/`screen` and reports what happened.
    ///
    /// The runner fills in `target` and `action` afterwards, so the host may leave
    /// them empty; `window` may be `None` and is then filled from the resolved window.
    fn execute_action(
        &mut self,
        action: &WindowAction,
        window: Option<WinWindow>,
        screen: Option<u32>,
    ) -> Result<LoopRunResult, LoopAutomationError>;

    /// All monitors, in system order (`list screens`, docs/06 §6.1).
    fn screens(&self) -> Vec<MonitorInfo> {
        loop_win::list_monitors()
    }

    /// The target window when the request names neither `windowID` nor `bundleID`.
    fn foreground(&self) -> Option<WinWindow> {
        loop_win::foreground_window()
    }

    /// Resolves a `cycle` action for `window` (docs/06 §6.6).
    ///
    /// The coordinator wires this to its cycle state; the default leaves every
    /// non-cycle action untouched and reports that a cycle has nothing to run.
    fn resolve_cycle(
        &mut self,
        action: &WindowAction,
        _window: Option<WinWindow>,
    ) -> Option<WindowAction> {
        if action.direction == WindowDirection::Cycle {
            None
        } else {
            Some(action.clone())
        }
    }

    /// Finds the topmost window of the app named by `bundleID` (an exe path or file
    /// name, docs/06 §15 decision 9).
    fn window_by_bundle(&self, bundle_id: &str) -> Option<WinWindow> {
        let needle = bundle_id.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return None;
        }
        self.windows()
            .into_iter()
            .find(|window| window_matches_bundle(*window, &needle))
    }

    /// Whether `list windows` should include `window` (docs/06 §6.1 hides minimized
    /// windows).
    fn includes_in_window_list(&self, window: WinWindow) -> bool {
        !window.is_minimized()
    }

    /// The `LoopWindowSummary` for a window (docs/06 §6.1).
    fn window_summary(&self, window: WinWindow) -> LoopWindowSummary {
        summary_for_window(self.registry_id(window), window)
    }
}

/// Builds the protocol summary of a real window; used by the default
/// [`RunnerHost::window_summary`].
fn summary_for_window(id: Option<u32>, window: WinWindow) -> LoopWindowSummary {
    let path = window.process_path();
    let bundle_id = path
        .as_ref()
        .map(|path| path.to_string_lossy().to_lowercase())
        .filter(|value| !value.is_empty());
    let app_name = path
        .as_ref()
        .and_then(|path| path.file_stem())
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty());
    let frame = visible_frame(window.hwnd)
        .or_else(|_| window_rect(window.hwnd))
        .unwrap_or(Rect::ZERO);
    let title = window.title();
    LoopWindowSummary {
        id: id.unwrap_or(0),
        bundle_id,
        app_name,
        title: (!title.trim().is_empty()).then_some(title),
        frame: LoopRect::from(frame),
    }
}

/// Whether `window`'s executable matches `needle` (already lowercased): the full exe
/// path, its file name or its stem (docs/06 §15 decision 9).
fn window_matches_bundle(window: WinWindow, needle: &str) -> bool {
    let Some(path) = window.process_path() else {
        return false;
    };
    let full = path.to_string_lossy().to_ascii_lowercase();
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    exe_pattern_matches(needle, &full, &file_name, &stem)
}

/// The shared exe matching rule of `bundleID` (`docs/06 §15 decision 9`) and
/// `excludedApps` (`docs/07 M4-5`): the pattern equals the full exe path, the exe file
/// name (with or without `.exe`) or its stem, ignoring case.
fn exe_pattern_matches(pattern: &str, full_path: &str, file_name: &str, stem: &str) -> bool {
    !pattern.is_empty()
        && (pattern == full_path || pattern == file_name || (!stem.is_empty() && pattern == stem))
}

// ---------------------------------------------------------------------------
// Built-in action catalog
// ---------------------------------------------------------------------------

/// The action picker sections of docs/06 §5.1, in order, with the directions each
/// section lists.
const ACTION_SECTIONS: &[(&str, &[WindowDirection])] = &[
    (
        "General",
        &[
            WindowDirection::Fullscreen,
            WindowDirection::Maximize,
            WindowDirection::AlmostMaximize,
            WindowDirection::MaximizeHeight,
            WindowDirection::MaximizeWidth,
            WindowDirection::FillAvailableSpace,
            WindowDirection::Center,
            WindowDirection::MacOSCenter,
            WindowDirection::Minimize,
            WindowDirection::MinimizeOthers,
            WindowDirection::Hide,
            WindowDirection::Close,
        ],
    ),
    (
        "Halves",
        &[
            WindowDirection::TopHalf,
            WindowDirection::VerticalCenterHalf,
            WindowDirection::BottomHalf,
            WindowDirection::LeftHalf,
            WindowDirection::HorizontalCenterHalf,
            WindowDirection::RightHalf,
        ],
    ),
    (
        "Quarters",
        &[
            WindowDirection::TopLeftQuarter,
            WindowDirection::TopRightQuarter,
            WindowDirection::BottomLeftQuarter,
            WindowDirection::BottomRightQuarter,
        ],
    ),
    (
        "Horizontal Thirds",
        &[
            WindowDirection::RightThird,
            WindowDirection::RightTwoThirds,
            WindowDirection::HorizontalCenterThird,
            WindowDirection::LeftTwoThirds,
            WindowDirection::LeftThird,
        ],
    ),
    (
        "Vertical Thirds",
        &[
            WindowDirection::TopThird,
            WindowDirection::TopTwoThirds,
            WindowDirection::VerticalCenterThird,
            WindowDirection::BottomTwoThirds,
            WindowDirection::BottomThird,
        ],
    ),
    (
        "Horizontal Fourths",
        &[
            WindowDirection::FirstFourth,
            WindowDirection::SecondFourth,
            WindowDirection::ThirdFourth,
            WindowDirection::FourthFourth,
            WindowDirection::LeftThreeFourths,
            WindowDirection::RightThreeFourths,
        ],
    ),
    (
        "Screen Switching",
        &[
            WindowDirection::NextScreen,
            WindowDirection::PreviousScreen,
            WindowDirection::LeftScreen,
            WindowDirection::RightScreen,
            WindowDirection::TopScreen,
            WindowDirection::BottomScreen,
        ],
    ),
    ("Move Window to Desktop", DESKTOP_MOVES),
    ("Switch Desktop", DESKTOP_SWITCHES),
    (
        "Size Adjustment",
        &[
            WindowDirection::Larger,
            WindowDirection::Smaller,
            WindowDirection::ScaleUp,
            WindowDirection::ScaleDown,
        ],
    ),
    ("Shrink", SHRINK),
    ("Grow", GROW),
    (
        "Move",
        &[
            WindowDirection::MoveUp,
            WindowDirection::MoveDown,
            WindowDirection::MoveRight,
            WindowDirection::MoveLeft,
        ],
    ),
    (
        "Focus",
        &[
            WindowDirection::FocusUp,
            WindowDirection::FocusDown,
            WindowDirection::FocusRight,
            WindowDirection::FocusLeft,
            WindowDirection::FocusNextInStack,
        ],
    ),
    ("Stash", &[WindowDirection::Stash, WindowDirection::Unstash]),
    (
        "Go Back",
        &[WindowDirection::InitialFrame, WindowDirection::Undo],
    ),
];

/// `WindowDirection.desktopMoves` (docs/03 §1.3).
const DESKTOP_MOVES: &[WindowDirection] = &[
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
];

/// `WindowDirection.desktopSwitches` (docs/03 §1.3).
const DESKTOP_SWITCHES: &[WindowDirection] = &[
    WindowDirection::SwitchToNextSpace,
    WindowDirection::SwitchToPreviousSpace,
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
];

/// `WindowDirection.shrink`.
const SHRINK: &[WindowDirection] = &[
    WindowDirection::ShrinkTop,
    WindowDirection::ShrinkBottom,
    WindowDirection::ShrinkRight,
    WindowDirection::ShrinkLeft,
    WindowDirection::ShrinkHorizontal,
    WindowDirection::ShrinkVertical,
];

/// `WindowDirection.grow`.
const GROW: &[WindowDirection] = &[
    WindowDirection::GrowTop,
    WindowDirection::GrowBottom,
    WindowDirection::GrowRight,
    WindowDirection::GrowLeft,
    WindowDirection::GrowHorizontal,
    WindowDirection::GrowVertical,
];

/// `LoopAutomationCatalog.builtInActions()`: every section item that runs on its own
/// (docs/06 §5.1).
fn built_in_actions() -> Vec<LoopActionSummary> {
    ACTION_SECTIONS
        .iter()
        .flat_map(|(category, directions)| {
            directions
                .iter()
                .copied()
                .filter(|direction| direction.is_runnable_on_its_own())
                .map(move |direction| LoopActionSummary {
                    key: direction.automation_key(),
                    name: direction.display_name(),
                    category: (*category).to_string(),
                })
        })
        .collect()
}

/// `LoopAutomationCatalog.builtInAction(named:)` (docs/06 §5.2).
fn built_in_action(name: &str) -> Option<WindowDirection> {
    WindowDirection::matching(name).filter(|direction| direction.is_runnable_on_its_own())
}

/// `LoopAutomationCatalog.boundAction(_:)` (docs/06 §5.2).
fn bound_action(action: &WindowAction) -> LoopBoundAction {
    LoopBoundAction {
        key: action.direction.automation_key(),
        name: action.get_name(&|_| None),
    }
}

// ---------------------------------------------------------------------------
// Catalog: bindings of one settings snapshot
// ---------------------------------------------------------------------------

/// A binding row: what `list` shows plus the action `run` needs.
struct BindingRow {
    summary: LoopBindingSummary,
    action: Option<WindowAction>,
}

/// The automation catalog for one settings snapshot (docs/06 §5).
struct Catalog {
    resolver: BindingLinkResolver,
    /// `LoopAutomationIdentity.cliIDs`: every binding's CLI id, in binding order.
    ids: HashMap<LoopBindingKind, Vec<(BindingIdentity, String)>>,
    conflicting_keybinds: Vec<BindingIdentity>,
    active_gestures: Vec<BindingIdentity>,
}

impl Catalog {
    /// Builds the catalog from a settings snapshot.
    fn new(settings: &Settings) -> Self {
        let resolver = settings.link_resolver();
        let conflicting_keybinds = Keybind::all_conflicting_ids(
            &resolver.keybinds,
            &settings.trigger_key,
            settings.side_dependent_trigger_key,
        )
        .into_iter()
        .map(|id| BindingIdentity::new(BindingLinkKind::Keybind, id))
        .collect();
        let active_gestures = GestureBinding::active_gestures(&resolver.gestures)
            .into_iter()
            .map(|gesture| BindingIdentity::new(BindingLinkKind::Gesture, gesture.id))
            .collect();
        let ids = [
            LoopBindingKind::Keybind,
            LoopBindingKind::Gesture,
            LoopBindingKind::RadialMenu,
        ]
        .into_iter()
        .map(|kind| (kind, cli_ids(&resolver, kind)))
        .collect();
        Self {
            resolver,
            ids,
            conflicting_keybinds,
            active_gestures,
        }
    }

    /// The CLI id of a binding (`LoopAutomationIdentity.cliIDs`).
    fn id_of(&self, identity: BindingIdentity) -> Option<&str> {
        let kind = to_binding_kind(identity.kind);
        self.ids
            .get(&kind)?
            .iter()
            .find(|(candidate, _)| *candidate == identity)
            .map(|(_, id)| id.as_str())
    }

    /// All rows of one binding kind, in settings order.
    fn rows(&self, kind: LoopBindingKind) -> Vec<BindingRow> {
        match kind {
            LoopBindingKind::Keybind => self.keybind_rows(),
            LoopBindingKind::Gesture => self.gesture_rows(),
            LoopBindingKind::RadialMenu => self.radial_menu_rows(),
        }
    }

    /// `LoopAutomationCatalog.keybindRows` (docs/06 §5.3).
    fn keybind_rows(&self) -> Vec<BindingRow> {
        self.resolver
            .keybinds
            .iter()
            .map(|keybind| {
                let identity = BindingIdentity::new(BindingLinkKind::Keybind, keybind.id);
                let id = self.id_of(identity);
                let action = keybind.resolved_action(&self.resolver);
                let link = target_link(&keybind.target);
                let linked_target = self.linked_target(link);
                let is_assigned = keybind.is_assigned();
                let has_conflict = self.conflicting_keybinds.contains(&identity);
                let trigger = is_assigned.then(|| keybind_description(keybind));
                let note = self
                    .missing_link_note(link)
                    .or_else(|| (!is_assigned).then(|| "No keys".to_string()))
                    .or_else(|| has_conflict.then(|| "Conflicts with another keybind".to_string()));
                BindingRow {
                    summary: binding_summary(
                        LoopBindingKind::Keybind,
                        id,
                        &action,
                        linked_target,
                        trigger,
                        is_assigned && !has_conflict,
                        note,
                    ),
                    action,
                }
            })
            .collect()
    }

    /// `LoopAutomationCatalog.radialMenuRows` (docs/06 §5.4).
    fn radial_menu_rows(&self) -> Vec<BindingRow> {
        let count = self.resolver.radial_menu_actions.len();
        self.resolver
            .radial_menu_actions
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                let identity = BindingIdentity::new(BindingLinkKind::RadialMenu, slot.id);
                let id = self.id_of(identity);
                let action = slot.resolved_action(&self.resolver);
                let link = target_link(&slot.target);
                let linked_target = self.linked_target(link);
                let trigger = if index + 1 == count {
                    "Center".to_string()
                } else {
                    format!("Slot {}", index + 1)
                };
                let note = self.missing_link_note(link);
                BindingRow {
                    summary: binding_summary(
                        LoopBindingKind::RadialMenu,
                        id,
                        &action,
                        linked_target,
                        Some(trigger),
                        true,
                        note,
                    ),
                    action,
                }
            })
            .collect()
    }

    /// `LoopAutomationCatalog.gestureRows` (docs/06 §5.5).
    fn gesture_rows(&self) -> Vec<BindingRow> {
        self.resolver
            .gestures
            .iter()
            .map(|gesture| {
                let identity = BindingIdentity::new(BindingLinkKind::Gesture, gesture.id);
                let binding_target = gesture.binding_target();
                let id = self.id_of(identity);
                let action = gesture.resolved_action(&self.resolver);
                let link = binding_target.and_then(target_link);
                let linked_target = self.linked_target(link);
                let trigger = Some(format!(
                    "{}, {}",
                    gesture.display_name(),
                    gesture.effective_activation_zone().display_name()
                ));
                let is_active = self.active_gestures.contains(&identity);
                let note = if binding_target.is_none() {
                    Some("Can’t be run".to_string())
                } else if let Some(note) = self.missing_link_note(link) {
                    Some(note)
                } else if !gesture.is_assigned() {
                    Some("No gesture".to_string())
                } else if !is_active {
                    Some("Conflicts with another gesture".to_string())
                } else {
                    None
                };
                BindingRow {
                    summary: binding_summary(
                        LoopBindingKind::Gesture,
                        id,
                        &action,
                        linked_target,
                        trigger,
                        is_active,
                        note,
                    ),
                    action,
                }
            })
            .collect()
    }

    /// `LoopAutomationCatalog.binding(of:id:)`: the first row whose id matches,
    /// ignoring case (docs/06 §5.7).
    fn binding_of<'a>(&self, rows: &'a [BindingRow], id: &str) -> Option<&'a BindingRow> {
        let needle = id.to_lowercase();
        rows.iter().find(|row| {
            row.summary
                .id
                .as_deref()
                .is_some_and(|candidate| candidate.to_lowercase() == needle)
        })
    }

    /// `LoopAutomationCatalog.legacyKeybind(named:scope:)` (docs/06 §5.7).
    ///
    /// Matches the name the keybind itself stores (not a linked action), ignoring case;
    /// `CustomOrBuiltIn` only accepts customizable actions (`custom`, `stash`).
    fn legacy_keybind<'a>(
        &self,
        rows: &'a [BindingRow],
        name: &str,
        scope: LegacyNameScope,
    ) -> Option<&'a BindingRow> {
        let needle = name.to_lowercase();
        let index = self.resolver.keybinds.iter().position(|keybind| {
            let Some(action) = keybind.target.direct_action() else {
                return false;
            };
            let Some(action_name) = action.name.as_deref() else {
                return false;
            };
            action_name.to_lowercase() == needle
                && (scope == LegacyNameScope::Keybinds || action.direction.is_customizable())
        })?;
        rows.get(index)
    }

    /// `LoopAutomationCatalog.missingLinkNote(_:)` (docs/06 §5.6).
    fn missing_link_note(&self, link: Option<&BindingLink>) -> Option<String> {
        let link = link?;
        if self.resolver.resolved_action_for(link).is_some() {
            return None;
        }
        if let Some(identity) = self.resolver.identity_of(link.kind, &link.reference) {
            return Some(
                if self.resolver.target_of(identity).is_some() {
                    "Links to something that doesn’t run an action"
                } else {
                    "Links to a gesture that opens the radial menu"
                }
                .to_string(),
            );
        }
        Some(
            match link.kind {
                BindingLinkKind::Keybind => "Links to a keybind that was removed",
                BindingLinkKind::Gesture => "Links to a gesture that was removed",
                BindingLinkKind::RadialMenu => "Links to a radial menu action that was removed",
            }
            .to_string(),
        )
    }

    /// `LoopAutomationCatalog.linkedTarget(_:)` (docs/06 §5.6).
    fn linked_target(&self, link: Option<&BindingLink>) -> Option<LoopTarget> {
        let link = link?;
        let identity = self.resolver.identity_of(link.kind, &link.reference)?;
        let identity = if identity.kind == BindingLinkKind::RadialMenu {
            self.active_radial_menu_slot(identity)?
        } else {
            identity
        };
        let id = self.id_of(identity)?;
        Some(LoopTarget::Binding {
            kind: to_binding_kind(identity.kind),
            id: id.to_string(),
        })
    }

    /// `LoopAutomationCatalog.activeRadialMenuSlot(for:)` (docs/06 §5.6).
    fn active_radial_menu_slot(&self, identity: BindingIdentity) -> Option<BindingIdentity> {
        let saved = self
            .resolver
            .saved_radial_menu_actions
            .iter()
            .find(|slot| slot.id == identity.id)?;
        if let Some(active) = self
            .resolver
            .radial_menu_actions
            .iter()
            .find(|slot| *slot == saved)
        {
            return Some(BindingIdentity::new(BindingLinkKind::RadialMenu, active.id));
        }
        // Customization off: the same slot may have a different runtime UUID, so it is
        // recognized by its `configID` and action.
        let config_id = saved.config_id.as_deref()?;
        let saved_key = semantic_key(saved.target.direct_action()?);
        self.resolver
            .radial_menu_actions
            .iter()
            .find(|slot| {
                slot.config_id.as_deref() == Some(config_id)
                    && slot
                        .target
                        .direct_action()
                        .is_some_and(|action| semantic_key(action) == saved_key)
            })
            .map(|slot| BindingIdentity::new(BindingLinkKind::RadialMenu, slot.id))
    }
}

/// Builds the protocol summary of a binding row.
fn binding_summary(
    kind: LoopBindingKind,
    id: Option<&str>,
    action: &Option<WindowAction>,
    linked_target: Option<LoopTarget>,
    trigger: Option<String>,
    is_active: bool,
    note: Option<String>,
) -> LoopBindingSummary {
    let target = id.map(|id| {
        LoopTarget::Binding {
            kind,
            id: id.to_string(),
        }
        .display_string()
    });
    LoopBindingSummary {
        kind,
        id: id.map(str::to_string),
        target,
        action: action.as_ref().map(bound_action),
        linked_target: linked_target.map(|target| target.display_string()),
        trigger,
        is_active,
        note,
    }
}

/// The link a target holds, if it links to another binding.
fn target_link(target: &BindingTarget) -> Option<&BindingLink> {
    match target {
        BindingTarget::Link { link } => Some(link),
        BindingTarget::Action { .. } => None,
    }
}

/// Maps a protocol binding kind to the link kind used by `loop-core`.
fn to_link_kind(kind: LoopBindingKind) -> BindingLinkKind {
    match kind {
        LoopBindingKind::Keybind => BindingLinkKind::Keybind,
        LoopBindingKind::Gesture => BindingLinkKind::Gesture,
        LoopBindingKind::RadialMenu => BindingLinkKind::RadialMenu,
    }
}

/// Maps a link kind to the protocol binding kind.
fn to_binding_kind(kind: BindingLinkKind) -> LoopBindingKind {
    match kind {
        BindingLinkKind::Keybind => LoopBindingKind::Keybind,
        BindingLinkKind::Gesture => LoopBindingKind::Gesture,
        BindingLinkKind::RadialMenu => LoopBindingKind::RadialMenu,
    }
}

/// `LoopAutomationIdentity.cliIDs(of:in:)` (docs/06 §4.5): the CLI ids of every binding
/// of `kind`, in binding order.
fn cli_ids(
    resolver: &BindingLinkResolver,
    kind: LoopBindingKind,
) -> Vec<(BindingIdentity, String)> {
    let link_kind = to_link_kind(kind);
    // References used by links are reserved, and so is every explicit `configID`.
    let mut taken: BTreeSet<String> = resolver.link_references(link_kind);
    let entries: Vec<(BindingIdentity, Option<&str>, String)> = match kind {
        LoopBindingKind::Keybind => resolver
            .keybinds
            .iter()
            .map(|keybind| {
                (
                    BindingIdentity::new(link_kind, keybind.id),
                    keybind.config_id.as_deref(),
                    target_id_stem(Some(&keybind.target)),
                )
            })
            .collect(),
        LoopBindingKind::Gesture => resolver
            .gestures
            .iter()
            .filter_map(|gesture| {
                let target = gesture.binding_target()?;
                Some((
                    BindingIdentity::new(link_kind, gesture.id),
                    gesture.config_id.as_deref(),
                    target_id_stem(Some(target)),
                ))
            })
            .collect(),
        LoopBindingKind::RadialMenu => resolver
            .radial_menu_actions
            .iter()
            .map(|slot| {
                (
                    BindingIdentity::new(link_kind, slot.id),
                    slot.config_id.as_deref(),
                    target_id_stem(Some(&slot.target)),
                )
            })
            .collect(),
    };
    for (_, config_id, _) in &entries {
        if let Some(config_id) = config_id {
            taken.insert((*config_id).to_string());
        }
    }
    entries
        .into_iter()
        .map(|(identity, config_id, stem)| {
            let id = match config_id {
                Some(config_id) => config_id.to_string(),
                None => {
                    let id = next_free_id(&stem, &taken);
                    taken.insert(id.clone());
                    id
                }
            };
            (identity, id)
        })
        .collect()
}

/// `LoopAutomationIdentity.idStem(_:)` (docs/06 §4.5).
fn target_id_stem(target: Option<&BindingTarget>) -> String {
    let Some(action) = target.and_then(BindingTarget::direct_action) else {
        return "link".to_string();
    };
    if matches!(
        action.direction,
        WindowDirection::Custom | WindowDirection::Stash | WindowDirection::Cycle
    ) {
        if let Some(name) = action.name.as_deref() {
            let stem = loop_core::automation::kebab_case(name);
            if !stem.is_empty() {
                return stem;
            }
        }
    }
    action.direction.automation_key()
}

/// `LoopAutomationIdentity.nextFreeID(_:taken:)` (docs/06 §4.5).
fn next_free_id(stem: &str, taken: &BTreeSet<String>) -> String {
    let stem = if stem.is_empty() { "link" } else { stem };
    if !taken.contains(stem) {
        return stem.to_string();
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{stem}-{suffix}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

/// Compares two actions ignoring ids, used to recognize a radial menu slot whose UUID
/// changed while customization was off (docs/06 §5.6).
fn semantic_key(action: &WindowAction) -> String {
    let mut key = String::new();
    key.push_str(&action.direction.automation_key());
    key.push('|');
    key.push_str(action.name.as_deref().unwrap_or(""));
    key.push('|');
    key.push_str(&format!(
        "{:?}/{:?}/{:?}/{:?}/{:?}/{:?}/{:?}/{:?}",
        action.unit,
        action.anchor,
        action.size_mode,
        action.width,
        action.height,
        action.position_mode,
        action.x_point,
        action.y_point
    ));
    if let Some(cycle) = &action.cycle {
        key.push('|');
        for step in cycle {
            match &step.target {
                BindingTarget::Action { action } => key.push_str(&semantic_key(action)),
                BindingTarget::Link { link } => {
                    key.push_str(&format!("link:{:?}:{}", link.kind, link.reference));
                }
            }
            key.push(';');
        }
    }
    key
}

/// The key combination of a keybind in a Windows-friendly form, e.g. `Ctrl+Shift+S`.
fn key_combination_description(keys: &BTreeSet<KeyCode>) -> String {
    // Modifiers in the order Windows shows them (`Ctrl+Alt+Shift+Win`), sides folded.
    let modifiers = [
        (KeyCode::LeftControl, "Ctrl"),
        (KeyCode::LeftAlt, "Alt"),
        (KeyCode::LeftShift, "Shift"),
        (KeyCode::LeftWin, "Win"),
    ];
    let mut parts: Vec<String> = modifiers
        .iter()
        .filter(|(modifier, _)| {
            keys.iter()
                .any(|key| key.is_modifier() && key.base_modifier() == *modifier)
        })
        .map(|(_, name)| (*name).to_string())
        .collect();
    for key in keys {
        if !key.is_modifier() {
            parts.push(key_display_name(*key));
        }
    }
    parts.join("+")
}

/// The label of a single key in a key combination.
fn key_display_name(key: KeyCode) -> String {
    match key {
        KeyCode::Return => "Enter".to_string(),
        KeyCode::Escape => "Esc".to_string(),
        KeyCode::Backspace => "Backspace".to_string(),
        KeyCode::Space => "Space".to_string(),
        KeyCode::Tab => "Tab".to_string(),
        KeyCode::Delete => "Del".to_string(),
        KeyCode::Insert => "Ins".to_string(),
        KeyCode::PageUp => "PgUp".to_string(),
        KeyCode::PageDown => "PgDn".to_string(),
        KeyCode::Up => "↑".to_string(),
        KeyCode::Down => "↓".to_string(),
        KeyCode::Left => "←".to_string(),
        KeyCode::Right => "→".to_string(),
        KeyCode::Digit0 => "0".to_string(),
        KeyCode::Digit1 => "1".to_string(),
        KeyCode::Digit2 => "2".to_string(),
        KeyCode::Digit3 => "3".to_string(),
        KeyCode::Digit4 => "4".to_string(),
        KeyCode::Digit5 => "5".to_string(),
        KeyCode::Digit6 => "6".to_string(),
        KeyCode::Digit7 => "7".to_string(),
        KeyCode::Digit8 => "8".to_string(),
        KeyCode::Digit9 => "9".to_string(),
        other => other.name(),
    }
}

/// `Keybind.description`: the combination, prefixed with the trigger unless the keybind
/// bypasses it (docs/06 §5.3).
fn keybind_description(keybind: &Keybind) -> String {
    let combination = key_combination_description(&keybind.keys);
    if keybind.bypass_trigger_key {
        combination
    } else {
        format!("Trigger + {combination}")
    }
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// Handles one raw request text from the pipe and returns the JSON envelope.
pub fn handle_request(request: &str, host: &mut dyn RunnerHost) -> String {
    let trimmed = request.trim();
    if trimmed.is_empty() {
        return encode_response(&LoopAutomationResponse::error(
            LoopAutomationErrorCode::InvalidRequest,
            "Empty request",
        ));
    }
    if is_internal_reload(trimmed) {
        return encode_response(&reload_response());
    }
    let response = match handle_route(trimmed, host) {
        Ok(result) => LoopAutomationResponse::success(result),
        Err(error) => LoopAutomationResponse::from_error(error),
    };
    encode_response(&response)
}

/// Serializes a response envelope as compact JSON with every key present (docs/06 §3.1,
/// §15 decision 6).
pub fn encode_response(response: &LoopAutomationResponse) -> String {
    serde_json::to_string(response).unwrap_or_else(|_| CANNOT_ENCODE.to_string())
}

/// The envelope of `internal/reload`: success without a payload (docs/06 §15.1).
pub fn reload_response() -> LoopAutomationResponse {
    LoopAutomationResponse {
        version: LoopAutomationResponse::VERSION,
        success: true,
        result: None,
        error: None,
    }
}

/// Whether the request is the whitelisted `internal/reload` command (docs/06 §15.1).
pub fn is_internal_reload(request: &str) -> bool {
    let trimmed = request.trim();
    let without_scheme = trimmed
        .strip_prefix("loop://")
        .or_else(|| trimmed.strip_prefix("LOOP://"))
        .unwrap_or(trimmed);
    without_scheme.eq_ignore_ascii_case("internal/reload")
}

/// Parses and dispatches a request that is not an internal command.
fn handle_route(
    request: &str,
    host: &mut dyn RunnerHost,
) -> Result<LoopAutomationResult, LoopAutomationError> {
    match LoopRoute::parse_with_options(request) {
        Ok((LoopRoute::List(subject), _options)) => list_response(subject, host),
        Ok((LoopRoute::Run(target), options)) => run_response(&target, &options, host),
        Err(error) => {
            // Older named-action URLs (`loop://action/<name>`, `loop://keybind/<name>`)
            // match bindings by name rather than by id (docs/06 §8.2).
            let Some((name, scope)) = parse_legacy_named_action(request) else {
                return Err(error);
            };
            let options = legacy_options(request)?;
            run_legacy_named(&name, scope, &options, host)
        }
    }
}

/// The query of a legacy named-action URL (docs/06 §1.4).
fn legacy_options(request: &str) -> Result<LoopTargetOptions, LoopAutomationError> {
    let trimmed = request.trim();
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let query = without_fragment
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    LoopTargetOptions::parse_query(query)
}

// ---------------------------------------------------------------------------
// list
// ---------------------------------------------------------------------------

/// `AutomationRunner.listResponse(_:)` (docs/06 §6.1).
fn list_response(
    subject: LoopListSubject,
    host: &mut dyn RunnerHost,
) -> Result<LoopAutomationResult, LoopAutomationError> {
    match subject {
        LoopListSubject::Windows => Ok(LoopAutomationResult::WindowList {
            windows: host
                .windows()
                .into_iter()
                .filter(|window| host.includes_in_window_list(*window))
                .map(|window| host.window_summary(window))
                .collect(),
        }),
        LoopListSubject::Screens => Ok(LoopAutomationResult::ScreenList {
            screens: host
                .screens()
                .iter()
                .map(|monitor| LoopScreenSummary {
                    id: monitor.id,
                    name: monitor.name.clone(),
                    frame: LoopRect::from(monitor.frame),
                    is_main: monitor.is_main,
                })
                .collect(),
        }),
        LoopListSubject::Actions => Ok(LoopAutomationResult::ActionList {
            actions: built_in_actions(),
        }),
        LoopListSubject::Keybinds => binding_list(LoopBindingKind::Keybind, host),
        LoopListSubject::Gestures => binding_list(LoopBindingKind::Gesture, host),
        LoopListSubject::RadialMenu => binding_list(LoopBindingKind::RadialMenu, host),
    }
}

/// `list keybinds|gestures|radial-menu` (docs/06 §5.3-§5.5).
fn binding_list(
    kind: LoopBindingKind,
    host: &mut dyn RunnerHost,
) -> Result<LoopAutomationResult, LoopAutomationError> {
    let catalog = Catalog::new(host.settings());
    let bindings = catalog
        .rows(kind)
        .into_iter()
        .map(|row| row.summary)
        .collect();
    Ok(LoopAutomationResult::BindingList {
        binding_kind: kind,
        bindings,
    })
}

// ---------------------------------------------------------------------------
// run
// ---------------------------------------------------------------------------

/// `AutomationRunner.run(_:options:)` entry branch (docs/06 §6.2).
fn run_response(
    target: &LoopTarget,
    options: &LoopTargetOptions,
    host: &mut dyn RunnerHost,
) -> Result<LoopAutomationResult, LoopAutomationError> {
    options.validate()?;
    match target {
        LoopTarget::Action(key) => {
            let direction = built_in_action(key).ok_or_else(|| {
                LoopAutomationError::new(
                    LoopAutomationErrorCode::NotFound,
                    format!("Unknown action: {key}"),
                )
                .with_replacement_route(ACTIONS_ROUTE)
            })?;
            let target_string = direction.automation_key();
            run_action(WindowAction::new(direction), target_string, options, host)
        }
        LoopTarget::Binding { kind, id } => {
            let catalog = Catalog::new(host.settings());
            let rows = catalog.rows(*kind);
            let missing = || {
                LoopAutomationError::new(
                    LoopAutomationErrorCode::NotFound,
                    format!("Unknown {}: {id}", kind.noun()),
                )
                .with_replacement_route(LoopRoute::List(kind.list_subject()).display_string())
            };
            let row = catalog.binding_of(&rows, id).ok_or_else(missing)?;
            let target_string = target.display_string();
            let action = row
                .action
                .clone()
                .filter(|action| !action.direction.is_no_op())
                .ok_or_else(|| {
                    LoopAutomationError::new(
                        LoopAutomationErrorCode::Failed,
                        format!("{target_string} doesn’t run an action"),
                    )
                })?;
            run_action(action, target_string, options, host)
        }
    }
}

/// `AutomationRunner.run(action:target:options:)` (docs/06 §6.2).
fn run_action(
    action: WindowAction,
    target: String,
    options: &LoopTargetOptions,
    host: &mut dyn RunnerHost,
) -> Result<LoopAutomationResult, LoopAutomationError> {
    // Live settings the run has to respect, copied out so `host` stays free to mutate.
    let excluded_apps = host.settings().excluded_apps.clone();
    let ignore_fullscreen = host.settings().ignore_fullscreen;

    let direction = action.direction;
    if direction.switches_desktop() && targets_window_or_app(options) {
        return Err(desktop_target_error(direction));
    }

    // Desktop switches work on the desktop under the cursor, never on a window.
    let window = if direction.switches_desktop() {
        None
    } else {
        resolve_window(options, host)?
    };

    // A cycle proposes its next step for the resolved window.
    let resolved = host
        .resolve_cycle(&action, window)
        .filter(|resolved| !resolved.direction.is_no_op())
        .ok_or_else(|| {
            LoopAutomationError::new(
                LoopAutomationErrorCode::Failed,
                format!("{target} has nothing to run"),
            )
        })?;

    if resolved.direction.switches_desktop() && targets_window_or_app(options) {
        return Err(desktop_target_error(resolved.direction));
    }
    if !resolved.direction.switches_desktop() {
        if let Some(window) = window {
            if let Some(error) = rejection(window, &excluded_apps, ignore_fullscreen) {
                return Err(error);
            }
        }
    }
    if window.is_none() && resolved.direction.needs_window() {
        return Err(LoopAutomationError::new(
            LoopAutomationErrorCode::NoWindow,
            "No window to act on",
        ));
    }

    let screen = resolve_screen(resolved.direction, options, window, host)?;
    let applied = applied_action(&resolved, &action, window);

    let mut result =
        host.execute_action(&applied, window, screen)
            .map_err(|error| match error.code {
                LoopAutomationErrorCode::Failed => LoopAutomationError::new(
                    LoopAutomationErrorCode::Failed,
                    format!("Couldn’t run {target}: {}", error.message),
                ),
                _ => error,
            })?;

    // docs/06 §6.8: the result always describes the requested target and the original
    // action, and desktop switches act on no window.
    result.target = target;
    result.action = bound_action(&action);
    if applied.direction.switches_desktop() {
        result.window = None;
    } else if result.window.is_none() {
        result.window = window.map(|acted_on| host.window_summary(acted_on));
    }
    Ok(LoopAutomationResult::Run {
        target: result.target,
        action: result.action,
        window: result.window,
    })
}

/// Whether the request names a window or an app.
fn targets_window_or_app(options: &LoopTargetOptions) -> bool {
    options.window_id.is_some() || options.bundle_id.is_some()
}

/// The error for a desktop switch combined with a window or app target.
fn desktop_target_error(direction: WindowDirection) -> LoopAutomationError {
    LoopAutomationError::invalid_request(format!(
        "{} switches the desktop under the cursor, so it can’t target a window or app",
        direction.automation_key()
    ))
}

/// `AutomationRunner.resolveWindow` (docs/06 §6.3).
fn resolve_window(
    options: &LoopTargetOptions,
    host: &dyn RunnerHost,
) -> Result<Option<WinWindow>, LoopAutomationError> {
    if let Some(id) = options.window_id {
        return host.hwnd_by_id(id).map(Some).ok_or_else(|| {
            LoopAutomationError::new(
                LoopAutomationErrorCode::NotFound,
                format!("No window found with ID {id}"),
            )
            .with_replacement_route(WINDOWS_ROUTE)
        });
    }
    if let Some(bundle_id) = &options.bundle_id {
        return host.window_by_bundle(bundle_id).map(Some).ok_or_else(|| {
            LoopAutomationError::new(
                LoopAutomationErrorCode::NotFound,
                format!("No app found with bundle ID {bundle_id}"),
            )
            .with_replacement_route(WINDOWS_ROUTE)
        });
    }
    Ok(host.foreground())
}

/// `AutomationRunner.resolveScreen` (docs/06 §6.4).
///
/// `Ok(None)` means the action picks its own screen (screen and desktop switches).
fn resolve_screen(
    direction: WindowDirection,
    options: &LoopTargetOptions,
    window: Option<WinWindow>,
    host: &dyn RunnerHost,
) -> Result<Option<u32>, LoopAutomationError> {
    if direction.will_change_screen() {
        if options.screen_id.is_some() {
            return Err(LoopAutomationError::invalid_request(format!(
                "{} picks its own screen, so it can’t be combined with a screen ID",
                direction.automation_key()
            )));
        }
        if window.is_none() || host.screens().len() < 2 {
            return Err(LoopAutomationError::new(
                LoopAutomationErrorCode::Failed,
                "No other screen to move to",
            ));
        }
        return Ok(None);
    }
    if direction.switches_desktop() {
        if options.screen_id.is_some() {
            return Err(LoopAutomationError::invalid_request(format!(
                "{} switches the desktop under the cursor, so it can’t be combined with a screen ID",
                direction.automation_key()
            )));
        }
        return Ok(None);
    }
    if let Some(screen_id) = options.screen_id {
        return match host.screen_frame(Some(screen_id)) {
            Some((id, _frame)) => Ok(Some(id)),
            None => Err(LoopAutomationError::new(
                LoopAutomationErrorCode::NotFound,
                format!("No screen found with ID {screen_id}"),
            )
            .with_replacement_route(SCREENS_ROUTE)),
        };
    }
    match host.screen_frame(None) {
        Some((id, _frame)) => Ok(Some(id)),
        None => Err(LoopAutomationError::new(
            LoopAutomationErrorCode::Failed,
            "No screen found",
        )),
    }
}

/// `WindowUtility.rejection(for:)`: an app excluded in settings, or a full screen
/// window Loop is told to ignore (docs/06 §6.2 step 6).
fn rejection(
    window: WinWindow,
    excluded_apps: &[String],
    ignore_fullscreen: bool,
) -> Option<LoopAutomationError> {
    if is_excluded(window, excluded_apps) {
        let app = window
            .process_path()
            .and_then(|path| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "This app".to_string());
        return Some(LoopAutomationError::new(
            LoopAutomationErrorCode::ExcludedApp,
            format!("{app} is excluded in Loop’s settings"),
        ));
    }
    if ignore_fullscreen && window.is_fullscreen() {
        return Some(LoopAutomationError::new(
            LoopAutomationErrorCode::FullscreenWindow,
            "The window is in full screen, and Loop is set to ignore those",
        ));
    }
    None
}

/// Whether the app owning `window` is listed in `excludedApps` (docs/07 M4-5;
/// shared with the interactive path through `daemon::actions`).
pub(crate) fn is_excluded(window: WinWindow, excluded_apps: &[String]) -> bool {
    let Some(path) = window.process_path() else {
        return false;
    };
    let full = path.to_string_lossy().to_ascii_lowercase();
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    excluded_app_matches(excluded_apps, &full, &file_name, &stem)
}

/// Pure rule of [`is_excluded`]: an entry matches the full exe path, its file
/// name (with or without `.exe`) or its stem, ignoring case and surrounding
/// whitespace (docs/03 §6 decision 11).
pub(crate) fn excluded_app_matches(
    excluded_apps: &[String],
    full_path: &str,
    file_name: &str,
    stem: &str,
) -> bool {
    excluded_apps.iter().any(|pattern| {
        exe_pattern_matches(
            pattern.trim().to_ascii_lowercase().as_str(),
            full_path,
            file_name,
            stem,
        )
    })
}

/// `AutomationRunner.cycleAction(after:in:)` (docs/06 §6.6): the next cycle step after
/// `action`, unless that step changes the screen or does nothing.
fn cycle_action_after(action: &WindowAction, cycle: &WindowAction) -> Option<WindowAction> {
    if cycle.direction != WindowDirection::Cycle {
        return None;
    }
    let steps = cycle.cycle.as_ref()?;
    if steps.is_empty() {
        return None;
    }
    let index = steps.iter().position(|step| step.id == action.id)?;
    let next = steps.get((index + 1) % steps.len())?;
    let next_action = next.target.direct_action()?;
    if next_action.direction.will_change_screen() || next_action.direction.is_no_op() {
        return None;
    }
    Some(next_action.clone())
}

/// The action the engine is asked to apply (docs/06 §6.5).
///
/// Screen switches have no frames of their own, so when a window is involved the cycle
/// step after the switch runs instead. Windows has no equivalent of macOS' "action
/// after the screen switch", so without a following cycle step the switch itself is
/// handed to the host.
fn applied_action(
    resolved: &WindowAction,
    original: &WindowAction,
    window: Option<WinWindow>,
) -> WindowAction {
    if resolved.direction.will_change_screen() && window.is_some() {
        if let Some(next) = cycle_action_after(resolved, original) {
            return next;
        }
    }
    resolved.clone()
}

/// `AutomationRunner.runKeybind(named:scope:options:)` for legacy named routes
/// (docs/06 §6.7).
fn run_legacy_named(
    name: &str,
    scope: LegacyNameScope,
    options: &LoopTargetOptions,
    host: &mut dyn RunnerHost,
) -> Result<LoopAutomationResult, LoopAutomationError> {
    options.validate()?;
    let catalog = Catalog::new(host.settings());
    let rows = catalog.keybind_rows();
    if let Some(row) = catalog.legacy_keybind(&rows, name, scope) {
        let target_string = row
            .summary
            .target
            .clone()
            .unwrap_or_else(|| format!("keybind:{name}"));
        let action = row
            .action
            .clone()
            .filter(|action| !action.direction.is_no_op())
            .ok_or_else(|| {
                LoopAutomationError::new(
                    LoopAutomationErrorCode::Failed,
                    format!("{target_string} doesn’t run an action"),
                )
            })?;
        return run_action(action, target_string, options, host);
    }
    if scope == LegacyNameScope::CustomOrBuiltIn {
        if let Some(direction) = built_in_action(name) {
            let target_string = direction.automation_key();
            return run_action(WindowAction::new(direction), target_string, options, host);
        }
    }
    Err(LoopAutomationError::new(
        LoopAutomationErrorCode::NotFound,
        format!("Unknown keybind: {name}"),
    )
    .with_replacement_route(KEYBINDS_ROUTE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::action::CycleStep;
    use loop_core::bindings::{
        ActivationZone, GestureAction, GestureKind, RadialMenuBinding, default_uuid,
        user_configured_radial_menu,
    };
    use loop_core::config::Settings;
    use std::collections::HashMap;

    // ---- fake host -------------------------------------------------------

    /// A synthetic window handle. `FakeHost` overrides every method that would query
    /// Win32, so the value only has to be distinct per logical window.
    ///
    /// The handle type is `HWND`, which `loop-app` deliberately does not name (it does
    /// not depend on the `windows` crate), hence the inferred transmute target.
    #[allow(clippy::missing_transmute_annotations)]
    fn fake_window(address: usize) -> WinWindow {
        // SAFETY: `WinWindow` wraps a single pointer-sized `HWND`. The fake host never
        // hands these values to Win32.
        WinWindow::new(unsafe { std::mem::transmute::<usize, _>(address) })
    }

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect::new(x, y, width, height)
    }

    struct FakeWindow {
        id: u32,
        window: WinWindow,
        summary: LoopWindowSummary,
    }

    struct FakeHost {
        settings: Settings,
        windows: Vec<FakeWindow>,
        monitors: Vec<MonitorInfo>,
        bundles: HashMap<String, u32>,
        foreground_id: Option<u32>,
        executed: Vec<(String, Option<u32>, Option<u32>)>,
        cycle: Option<WindowAction>,
        failure: Option<LoopAutomationError>,
        result_window_id: Option<u32>,
        default_screen: Option<u32>,
    }

    impl FakeHost {
        fn new(settings: Settings) -> Self {
            Self {
                settings,
                windows: Vec::new(),
                monitors: vec![MonitorInfo {
                    id: 11,
                    name: r"\\.\DISPLAY1".to_string(),
                    frame: rect(0.0, 0.0, 1920.0, 1080.0),
                    work_area: rect(0.0, 0.0, 1920.0, 1040.0),
                    is_main: true,
                    dpi: 96,
                }],
                bundles: HashMap::new(),
                foreground_id: None,
                executed: Vec::new(),
                cycle: None,
                failure: None,
                result_window_id: None,
                default_screen: Some(11),
            }
        }

        fn with_window(mut self, id: u32, app: &str, title: &str) -> Self {
            let window = fake_window(0x1000 + id as usize);
            self.windows.push(FakeWindow {
                id,
                window,
                summary: LoopWindowSummary {
                    id,
                    bundle_id: Some(format!(r"c:\apps\{app}.exe")),
                    app_name: Some(app.to_string()),
                    title: Some(title.to_string()),
                    frame: LoopRect {
                        x: 10.0,
                        y: 20.0,
                        width: 800.0,
                        height: 600.0,
                    },
                },
            });
            self
        }

        fn with_bundle(mut self, bundle: &str, id: u32) -> Self {
            self.bundles.insert(bundle.to_ascii_lowercase(), id);
            self
        }

        fn with_second_monitor(mut self) -> Self {
            self.monitors.push(MonitorInfo {
                id: 22,
                name: r"\\.\DISPLAY2".to_string(),
                frame: rect(1920.0, 0.0, 1920.0, 1080.0),
                work_area: rect(1920.0, 0.0, 1920.0, 1040.0),
                is_main: false,
                dpi: 96,
            });
            self
        }

        fn screen(&self, id: u32) -> Option<Rect> {
            self.monitors
                .iter()
                .find(|monitor| monitor.id == id)
                .map(|monitor| monitor.frame)
        }
    }

    impl RunnerHost for FakeHost {
        fn settings(&self) -> &Settings {
            &self.settings
        }

        fn windows(&self) -> Vec<WinWindow> {
            self.windows.iter().map(|entry| entry.window).collect()
        }

        fn registry_id(&self, hwnd: WinWindow) -> Option<u32> {
            self.windows
                .iter()
                .find(|entry| entry.window == hwnd)
                .map(|entry| entry.id)
        }

        fn hwnd_by_id(&self, id: u32) -> Option<WinWindow> {
            self.windows
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| entry.window)
        }

        fn screen_frame(&self, screen_id: Option<u32>) -> Option<(u32, Rect)> {
            match screen_id {
                Some(id) => self.screen(id).map(|frame| (id, frame)),
                None => {
                    let id = self
                        .default_screen
                        .or_else(|| self.monitors.first().map(|monitor| monitor.id))?;
                    self.screen(id).map(|frame| (id, frame))
                }
            }
        }

        fn execute_action(
            &mut self,
            action: &WindowAction,
            window: Option<WinWindow>,
            screen: Option<u32>,
        ) -> Result<LoopRunResult, LoopAutomationError> {
            if let Some(failure) = &self.failure {
                return Err(failure.clone());
            }
            let window_id = window.and_then(|window| self.registry_id(window));
            self.executed
                .push((action.direction.automation_key(), window_id, screen));
            let acted_on = self
                .result_window_id
                .and_then(|id| self.windows.iter().find(|entry| entry.id == id))
                .map(|entry| entry.summary.clone());
            Ok(LoopRunResult {
                target: String::new(),
                action: LoopBoundAction {
                    key: String::new(),
                    name: String::new(),
                },
                window: acted_on,
            })
        }

        fn screens(&self) -> Vec<MonitorInfo> {
            self.monitors.clone()
        }

        fn foreground(&self) -> Option<WinWindow> {
            self.foreground_id.and_then(|id| self.hwnd_by_id(id))
        }

        fn resolve_cycle(
            &mut self,
            action: &WindowAction,
            _window: Option<WinWindow>,
        ) -> Option<WindowAction> {
            if let Some(cycle) = &self.cycle {
                return Some(cycle.clone());
            }
            if action.direction == WindowDirection::Cycle {
                None
            } else {
                Some(action.clone())
            }
        }

        fn window_by_bundle(&self, bundle_id: &str) -> Option<WinWindow> {
            let id = self.bundles.get(&bundle_id.to_ascii_lowercase())?;
            self.hwnd_by_id(*id)
        }

        fn includes_in_window_list(&self, _window: WinWindow) -> bool {
            true
        }

        fn window_summary(&self, window: WinWindow) -> LoopWindowSummary {
            self.windows
                .iter()
                .find(|entry| entry.window == window)
                .map(|entry| entry.summary.clone())
                .unwrap_or(LoopWindowSummary {
                    id: 0,
                    bundle_id: None,
                    app_name: None,
                    title: None,
                    frame: LoopRect::default(),
                })
        }
    }

    /// Runs a request through the runner and returns the decoded envelope.
    fn request(host: &mut FakeHost, text: &str) -> serde_json::Value {
        let raw = handle_request(text, host);
        serde_json::from_str(&raw).unwrap_or_else(|error| panic!("invalid JSON: {error}: {raw}"))
    }

    fn settings_with_keybinds() -> Settings {
        let mut settings = Settings {
            enable_radial_menu_customization: true,
            trigger_key: BTreeSet::from([KeyCode::LeftAlt]),
            ..Settings::default()
        };
        let mut maximize = WindowAction::new(WindowDirection::Maximize);
        maximize.id = default_uuid(10);
        let mut portrait = WindowAction::new(WindowDirection::Custom);
        portrait.id = default_uuid(11);
        portrait.name = Some("Portrait".to_string());
        let mut halves = WindowAction::new(WindowDirection::Cycle);
        halves.id = default_uuid(12);
        halves.name = Some("Halves".to_string());
        halves.cycle = Some(Vec::new());
        settings.keybinds = vec![
            Keybind::from_keys(
                default_uuid(1),
                Some("maximize".to_string()),
                &[KeyCode::Return],
                false,
                BindingTarget::Action { action: maximize },
            ),
            Keybind::from_keys(
                default_uuid(2),
                Some("halves".to_string()),
                &[],
                false,
                BindingTarget::Action { action: halves },
            ),
            Keybind::from_keys(
                default_uuid(3),
                None,
                &[KeyCode::P],
                false,
                BindingTarget::Action { action: portrait },
            ),
        ];
        settings.gestures = Vec::new();
        settings.radial_menu_actions = user_configured_radial_menu(
            true,
            Some(vec![
                RadialMenuBinding::new(
                    default_uuid(21),
                    Some("maximize".to_string()),
                    BindingTarget::Action {
                        action: WindowAction::new(WindowDirection::Maximize)
                            .with_id(default_uuid(31)),
                    },
                ),
                RadialMenuBinding::new(
                    default_uuid(22),
                    None,
                    BindingTarget::Link {
                        link: BindingLink {
                            kind: BindingLinkKind::Keybind,
                            reference: "maximize".to_string(),
                        },
                    },
                ),
            ]),
        );
        settings
    }

    fn error_code(value: &serde_json::Value) -> String {
        value["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    // ---- list actions ----------------------------------------------------

    #[test]
    fn list_actions_returns_the_built_in_catalog() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://list/actions");
        assert_eq!(value["success"], true);
        assert_eq!(value["version"], 1);
        assert_eq!(value["result"]["kind"], "actionList");
        let actions = value["result"]["actions"]
            .as_array()
            .expect("actions array");
        assert_eq!(actions.len(), 108);
        assert_eq!(
            actions[0],
            serde_json::json!({"key": "fullscreen", "name": "Full Screen", "category": "General"})
        );
        assert_eq!(
            actions[1],
            serde_json::json!({"key": "maximize", "name": "Maximize", "category": "General"})
        );
        let keys: Vec<&str> = actions
            .iter()
            .filter_map(|action| action["key"].as_str())
            .collect();
        assert!(keys.contains(&"right-half"));
        assert!(keys.contains(&"top-left-quarter"));
        assert!(keys.contains(&"macos-center"));
        assert!(keys.contains(&"move-to-space-12"));
        assert!(keys.contains(&"switch-to-space-16"));
        assert!(keys.contains(&"unstash"));
        assert!(!keys.contains(&"stash"));
        assert!(!keys.contains(&"custom"));
        assert!(!keys.contains(&"cycle"));
        assert!(!keys.contains(&"none"));
        let unstash = actions
            .iter()
            .find(|action| action["key"] == "unstash")
            .expect("unstash");
        assert_eq!(unstash["category"], "Stash");
        let categories: BTreeSet<&str> = actions
            .iter()
            .filter_map(|action| action["category"].as_str())
            .collect();
        assert!(categories.contains("Move Window to Desktop"));
        assert!(categories.contains("Switch Desktop"));
        assert!(categories.contains("Go Back"));
    }

    // ---- list windows / screens -----------------------------------------

    #[test]
    fn list_windows_has_every_protocol_key() {
        let mut host =
            FakeHost::new(settings_with_keybinds()).with_window(7, "notepad", "Untitled - Notepad");
        let value = request(&mut host, "loop://list/windows");
        assert_eq!(value["result"]["kind"], "windowList");
        let windows = value["result"]["windows"]
            .as_array()
            .expect("windows array");
        assert_eq!(windows.len(), 1);
        let window = &windows[0];
        assert_eq!(window["id"], 7);
        assert_eq!(window["bundleID"], r"c:\apps\notepad.exe");
        assert_eq!(window["appName"], "notepad");
        assert_eq!(window["title"], "Untitled - Notepad");
        assert_eq!(window["frame"]["width"], 800);
        let keys: BTreeSet<&str> = window
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            BTreeSet::from(["id", "bundleID", "appName", "title", "frame"])
        );
    }

    #[test]
    fn list_screens_reports_monitors() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_second_monitor();
        let value = request(&mut host, "loop://list/screens");
        assert_eq!(value["result"]["kind"], "screenList");
        let screens = value["result"]["screens"]
            .as_array()
            .expect("screens array");
        assert_eq!(screens.len(), 2);
        assert_eq!(screens[0]["id"], 11);
        assert_eq!(screens[0]["isMain"], true);
        assert_eq!(screens[1]["id"], 22);
        assert_eq!(screens[1]["isMain"], false);
        assert_eq!(screens[0]["frame"]["width"], 1920);
    }

    // ---- list bindings ---------------------------------------------------

    #[test]
    fn list_keybinds_reports_ids_triggers_and_notes() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://list/keybinds");
        assert_eq!(value["result"]["kind"], "bindingList");
        assert_eq!(value["result"]["bindingKind"], "keybind");
        let bindings = value["result"]["bindings"]
            .as_array()
            .expect("bindings array");
        assert_eq!(bindings.len(), 3);

        assert_eq!(bindings[0]["kind"], "keybind");
        assert_eq!(bindings[0]["id"], "maximize");
        assert_eq!(bindings[0]["target"], "keybind:maximize");
        assert_eq!(
            bindings[0]["action"],
            serde_json::json!({"key": "maximize", "name": "Maximize"})
        );
        assert_eq!(bindings[0]["trigger"], "Trigger + Enter");
        assert_eq!(bindings[0]["isActive"], true);
        assert_eq!(bindings[0]["note"], serde_json::Value::Null);
        assert_eq!(bindings[0]["linkedTarget"], serde_json::Value::Null);

        assert_eq!(bindings[1]["id"], "halves");
        assert_eq!(bindings[1]["trigger"], serde_json::Value::Null);
        assert_eq!(bindings[1]["isActive"], false);
        assert_eq!(bindings[1]["note"], "No keys");

        // No `configID`: derived from the custom action name, with the shared `p` key.
        assert_eq!(bindings[2]["id"], "portrait");
        assert_eq!(bindings[2]["action"]["key"], "custom");
        assert_eq!(bindings[2]["action"]["name"], "Portrait");
        assert_eq!(bindings[2]["trigger"], "Trigger + P");
    }

    #[test]
    fn list_radial_menu_marks_the_center_slot_and_links() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://list/radial-menu");
        assert_eq!(value["result"]["bindingKind"], "radial-menu");
        let bindings = value["result"]["bindings"]
            .as_array()
            .expect("bindings array");
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0]["trigger"], "Slot 1");
        assert_eq!(bindings[0]["target"], "radial-menu:maximize");
        assert_eq!(bindings[0]["isActive"], true);
        assert_eq!(bindings[1]["trigger"], "Center");
        assert_eq!(bindings[1]["id"], "link");
        assert_eq!(bindings[1]["linkedTarget"], "keybind:maximize");
        assert_eq!(bindings[1]["action"]["key"], "maximize");
        assert_eq!(bindings[1]["note"], serde_json::Value::Null);
    }

    #[test]
    fn gesture_opening_the_radial_menu_cannot_be_run() {
        let mut settings = settings_with_keybinds();
        settings.gestures = vec![GestureBinding::new(
            default_uuid(41),
            None,
            2,
            GestureKind::RadialMenu,
            GestureAction::RadialMenuActions,
            ActivationZone::Titlebar,
        )];
        let mut host = FakeHost::new(settings);
        let value = request(&mut host, "loop://list/gestures");
        assert_eq!(value["result"]["bindingKind"], "gesture");
        let bindings = value["result"]["bindings"]
            .as_array()
            .expect("bindings array");
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0]["id"], serde_json::Value::Null);
        assert_eq!(bindings[0]["target"], serde_json::Value::Null);
        assert_eq!(bindings[0]["action"], serde_json::Value::Null);
        assert_eq!(bindings[0]["isActive"], true);
        assert_eq!(bindings[0]["note"], "Can’t be run");
        assert_eq!(
            bindings[0]["trigger"],
            "2-finger Swipe or Magnify, Title Bar Only"
        );
    }

    #[test]
    fn broken_link_note_names_the_removed_binding() {
        let mut settings = settings_with_keybinds();
        settings.radial_menu_actions = user_configured_radial_menu(
            true,
            Some(vec![RadialMenuBinding::new(
                default_uuid(50),
                None,
                BindingTarget::Link {
                    link: BindingLink {
                        kind: BindingLinkKind::Gesture,
                        reference: "gone".to_string(),
                    },
                },
            )]),
        );
        let mut host = FakeHost::new(settings);
        let value = request(&mut host, "loop://list/radial-menu");
        let bindings = value["result"]["bindings"]
            .as_array()
            .expect("bindings array");
        assert_eq!(bindings[0]["action"], serde_json::Value::Null);
        assert_eq!(bindings[0]["linkedTarget"], serde_json::Value::Null);
        assert_eq!(bindings[0]["note"], "Links to a gesture that was removed");
        assert_eq!(bindings[0]["trigger"], "Center");
    }

    // ---- run -------------------------------------------------------------

    #[test]
    fn run_action_uses_the_foreground_window_and_default_screen() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(7, "notepad", "Notes");
        host.foreground_id = Some(7);
        let value = request(&mut host, "loop://run/right-half");
        assert_eq!(value["success"], true);
        assert_eq!(value["result"]["kind"], "run");
        assert_eq!(value["result"]["target"], "right-half");
        assert_eq!(
            value["result"]["action"],
            serde_json::json!({"key": "right-half", "name": "Right Half"})
        );
        assert_eq!(value["result"]["window"]["id"], 7);
        assert_eq!(value["result"]["window"]["appName"], "notepad");
        assert_eq!(
            host.executed,
            vec![("right-half".to_string(), Some(7), Some(11))]
        );
    }

    #[test]
    fn run_action_accepts_window_and_screen_ids() {
        let mut host = FakeHost::new(settings_with_keybinds())
            .with_window(3, "notepad", "Notes")
            .with_window(9, "calc", "Calculator")
            .with_second_monitor();
        let value = request(
            &mut host,
            "loop://run/top-left-quarter?windowID=9&screenID=22",
        );
        assert_eq!(value["success"], true);
        assert_eq!(value["result"]["action"]["key"], "top-left-quarter");
        assert_eq!(value["result"]["window"]["id"], 9);
        assert_eq!(
            host.executed,
            vec![("top-left-quarter".to_string(), Some(9), Some(22))]
        );
    }

    #[test]
    fn run_action_can_target_an_app_by_bundle_id() {
        let mut host = FakeHost::new(settings_with_keybinds())
            .with_window(4, "notepad", "Notes")
            .with_bundle("notepad.exe", 4);
        let value = request(&mut host, "loop://run/maximize?bundleID=notepad.exe");
        assert_eq!(value["success"], true);
        assert_eq!(
            host.executed,
            vec![("maximize".to_string(), Some(4), Some(11))]
        );
    }

    #[test]
    fn run_normalizes_the_target_key_of_an_action() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        host.foreground_id = Some(1);
        let value = request(&mut host, "loop://run/RightHalf");
        assert_eq!(value["success"], true);
        assert_eq!(value["result"]["target"], "right-half");
        assert_eq!(value["result"]["action"]["key"], "right-half");
    }

    #[test]
    fn run_keybind_runs_the_bindings_action() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(5, "app", "Window");
        host.foreground_id = Some(5);
        let value = request(&mut host, "loop://run/keybind:portrait");
        assert_eq!(value["success"], true);
        assert_eq!(value["result"]["target"], "keybind:portrait");
        assert_eq!(
            value["result"]["action"],
            serde_json::json!({"key": "custom", "name": "Portrait"})
        );
        assert_eq!(
            host.executed,
            vec![("custom".to_string(), Some(5), Some(11))]
        );
    }

    #[test]
    fn run_unknown_binding_is_not_found() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://run/keybind:nope");
        assert_eq!(value["success"], false);
        assert_eq!(error_code(&value), "notFound");
        assert_eq!(value["error"]["message"], "Unknown keybind: nope");
        assert_eq!(value["error"]["replacementRoute"], "loop://list/keybinds");
        assert_eq!(value["error"]["availableRoutes"], serde_json::Value::Null);
        assert_eq!(value["result"], serde_json::Value::Null);
    }

    #[test]
    fn run_unknown_action_is_not_found() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://run/sideways");
        assert_eq!(error_code(&value), "notFound");
        assert_eq!(value["error"]["message"], "Unknown action: sideways");
        assert_eq!(value["error"]["replacementRoute"], "loop://list/actions");
    }

    #[test]
    fn run_customizable_action_cannot_be_run_directly() {
        let mut host = FakeHost::new(settings_with_keybinds());
        for key in ["custom", "cycle", "stash", "none"] {
            let value = request(&mut host, &format!("loop://run/{key}"));
            assert_eq!(error_code(&value), "notFound", "{key}");
        }
    }

    #[test]
    fn run_without_a_window_reports_no_window() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://run/right-half");
        assert_eq!(error_code(&value), "noWindow");
        assert_eq!(value["error"]["message"], "No window to act on");
        assert!(host.executed.is_empty());
    }

    #[test]
    fn run_window_id_that_does_not_exist_is_not_found() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        let value = request(&mut host, "loop://run/right-half?windowID=99");
        assert_eq!(error_code(&value), "notFound");
        assert_eq!(value["error"]["message"], "No window found with ID 99");
        assert_eq!(value["error"]["replacementRoute"], "loop://list/windows");
    }

    #[test]
    fn run_bundle_id_that_does_not_exist_is_not_found() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://run/right-half?bundleID=missing.exe");
        assert_eq!(error_code(&value), "notFound");
        assert_eq!(
            value["error"]["message"],
            "No app found with bundle ID missing.exe"
        );
    }

    #[test]
    fn run_screen_id_that_does_not_exist_is_not_found() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        host.foreground_id = Some(1);
        let value = request(&mut host, "loop://run/right-half?screenID=77");
        assert_eq!(error_code(&value), "notFound");
        assert_eq!(value["error"]["message"], "No screen found with ID 77");
        assert_eq!(value["error"]["replacementRoute"], "loop://list/screens");
    }

    #[test]
    fn run_screen_switch_needs_a_second_screen_and_no_screen_id() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        host.foreground_id = Some(1);
        let value = request(&mut host, "loop://run/next-screen");
        assert_eq!(error_code(&value), "failed");
        assert_eq!(value["error"]["message"], "No other screen to move to");

        let value = request(&mut host, "loop://run/next-screen?screenID=11");
        assert_eq!(error_code(&value), "invalidRequest");
        assert_eq!(
            value["error"]["message"],
            "next-screen picks its own screen, so it can’t be combined with a screen ID"
        );

        let mut host = FakeHost::new(settings_with_keybinds())
            .with_window(1, "app", "Window")
            .with_second_monitor();
        host.foreground_id = Some(1);
        let value = request(&mut host, "loop://run/next-screen");
        assert_eq!(value["success"], true);
        assert_eq!(
            host.executed,
            vec![("next-screen".to_string(), Some(1), None)]
        );
    }

    #[test]
    fn run_desktop_switch_rejects_window_and_screen_targets() {
        let mut host = FakeHost::new(settings_with_keybinds())
            .with_window(1, "app", "Window")
            .with_second_monitor();
        let value = request(&mut host, "loop://run/switch-to-next-space?windowID=1");
        assert_eq!(error_code(&value), "invalidRequest");
        assert_eq!(
            value["error"]["message"],
            "switch-to-next-space switches the desktop under the cursor, so it can’t target a window or app"
        );

        let value = request(&mut host, "loop://run/switch-to-next-space?screenID=11");
        assert_eq!(error_code(&value), "invalidRequest");
        assert_eq!(
            value["error"]["message"],
            "switch-to-next-space switches the desktop under the cursor, so it can’t be combined with a screen ID"
        );

        let value = request(&mut host, "loop://run/switch-to-next-space");
        assert_eq!(value["success"], true);
        assert_eq!(value["result"]["window"], serde_json::Value::Null);
        assert_eq!(
            host.executed,
            vec![("switch-to-next-space".to_string(), None, None)]
        );
    }

    #[test]
    fn run_cycle_without_a_proposal_reports_nothing_to_run() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        host.foreground_id = Some(1);
        let value = request(&mut host, "loop://run/keybind:halves");
        assert_eq!(error_code(&value), "failed");
        assert_eq!(
            value["error"]["message"],
            "keybind:halves has nothing to run"
        );
    }

    #[test]
    fn run_cycle_uses_the_hosts_proposal() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        host.foreground_id = Some(1);
        let mut proposed = WindowAction::new(WindowDirection::LeftHalf);
        proposed.id = default_uuid(12);
        host.cycle = Some(proposed);
        let value = request(&mut host, "loop://run/keybind:halves");
        assert_eq!(value["success"], true);
        // docs/06 §6.8: the result reports the original (cycle) action.
        assert_eq!(
            value["result"]["action"],
            serde_json::json!({"key": "cycle", "name": "Halves"})
        );
        assert_eq!(
            host.executed,
            vec![("left-half".to_string(), Some(1), Some(11))]
        );
    }

    #[test]
    fn run_failure_from_the_host_is_reported_against_the_target() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        host.foreground_id = Some(1);
        host.failure = Some(LoopAutomationError::new(
            LoopAutomationErrorCode::Failed,
            "window is busy",
        ));
        let value = request(&mut host, "loop://run/right-half");
        assert_eq!(error_code(&value), "failed");
        assert_eq!(
            value["error"]["message"],
            "Couldn’t run right-half: window is busy"
        );
    }

    // ---- options and malformed requests ---------------------------------

    #[test]
    fn window_id_and_bundle_id_cannot_be_combined() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://run/maximize?windowID=1&bundleID=app.exe");
        assert_eq!(error_code(&value), "invalidRequest");
        assert_eq!(
            value["error"]["message"],
            "windowID and bundleID can’t be used together"
        );
    }

    #[test]
    fn empty_bundle_id_is_rejected() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://run/maximize?bundleID=");
        assert_eq!(error_code(&value), "invalidRequest");
        assert_eq!(value["error"]["message"], "Empty bundle ID");
    }

    #[test]
    fn unknown_query_parameter_is_rejected() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://run/maximize?appID=1");
        assert_eq!(error_code(&value), "invalidRequest");
        assert_eq!(value["error"]["message"], "Unknown parameter: appID");
    }

    #[test]
    fn list_routes_refuse_target_options() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "loop://list/windows?windowID=1");
        assert_eq!(error_code(&value), "invalidRequest");
        assert_eq!(
            value["error"]["message"],
            "list doesn’t take windowID, bundleID or screenID"
        );
    }

    #[test]
    fn invalid_request_exits_with_64() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let raw = handle_request("loop://nope/x", &mut host);
        let response: LoopAutomationResponse = serde_json::from_str(&raw).expect("valid envelope");
        assert!(!response.is_success());
        assert_eq!(response.exit_code(), 64);
        let value: serde_json::Value = serde_json::from_str(&raw).expect("json");
        assert_eq!(value["error"]["code"], "invalidRequest");
        assert_eq!(value["error"]["message"], "Unknown command: nope");
        assert!(value["error"]["availableRoutes"].is_array());
    }

    #[test]
    fn empty_request_is_invalid() {
        let mut host = FakeHost::new(settings_with_keybinds());
        let value = request(&mut host, "   ");
        assert_eq!(error_code(&value), "invalidRequest");
        assert_eq!(value["error"]["message"], "Empty request");
    }

    #[test]
    fn internal_reload_is_accepted_and_other_internal_commands_are_not() {
        let mut host = FakeHost::new(settings_with_keybinds());
        for text in ["loop://internal/reload", "internal/reload"] {
            let value = request(&mut host, text);
            assert_eq!(value["success"], true, "{text}");
            assert_eq!(value["result"], serde_json::Value::Null);
            assert_eq!(value["error"], serde_json::Value::Null);
        }
        let value = request(&mut host, "loop://internal/other");
        assert_eq!(error_code(&value), "invalidRequest");
    }

    // ---- legacy routes ---------------------------------------------------

    #[test]
    fn legacy_named_action_runs_a_matching_keybind() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        host.foreground_id = Some(1);
        let value = request(&mut host, "loop://action/Portrait");
        assert_eq!(value["success"], true);
        assert_eq!(value["result"]["target"], "keybind:portrait");
        assert_eq!(value["result"]["action"]["key"], "custom");

        let value = request(&mut host, "loop://keybind/portrait?windowID=1");
        assert_eq!(value["success"], true);
        assert_eq!(value["result"]["target"], "keybind:portrait");
    }

    #[test]
    fn legacy_named_action_falls_back_to_built_in_actions() {
        let mut host = FakeHost::new(settings_with_keybinds()).with_window(1, "app", "Window");
        host.foreground_id = Some(1);
        let value = request(&mut host, "loop://action/RightHalf");
        assert_eq!(value["success"], true);
        assert_eq!(value["result"]["target"], "right-half");
        assert_eq!(value["result"]["action"]["key"], "right-half");

        let value = request(&mut host, "loop://keybind/Maximize");
        assert_eq!(value["success"], false);
        assert_eq!(error_code(&value), "notFound");
        assert_eq!(value["error"]["message"], "Unknown keybind: Maximize");
        assert_eq!(value["error"]["replacementRoute"], "loop://list/keybinds");
    }

    // ---- pure helpers ----------------------------------------------------

    #[test]
    fn cycle_action_after_returns_the_next_step() {
        let mut cycle = WindowAction::new(WindowDirection::Cycle);
        cycle.id = default_uuid(60);
        let first = WindowAction::new(WindowDirection::LeftHalf).with_id(default_uuid(61));
        let second = WindowAction::new(WindowDirection::RightHalf).with_id(default_uuid(62));
        cycle.cycle = Some(vec![
            CycleStep::from_action(first.clone()),
            CycleStep::from_action(second.clone()),
        ]);
        let next = cycle_action_after(&first, &cycle).expect("next step");
        assert_eq!(next.direction, WindowDirection::RightHalf);
        let wrapped = cycle_action_after(&second, &cycle).expect("wraps around");
        assert_eq!(wrapped.direction, WindowDirection::LeftHalf);

        // A screen switch or a missing step stops the chain.
        let switch = WindowAction::new(WindowDirection::NextScreen).with_id(default_uuid(63));
        let mut screen_cycle = cycle.clone();
        screen_cycle.cycle = Some(vec![
            CycleStep::from_action(first.clone()),
            CycleStep::from_action(switch),
        ]);
        assert!(cycle_action_after(&first, &screen_cycle).is_none());
        let unknown = WindowAction::new(WindowDirection::TopHalf).with_id(default_uuid(64));
        assert!(cycle_action_after(&unknown, &cycle).is_none());
        assert!(cycle_action_after(&first, &first).is_none());
    }

    #[test]
    fn exe_patterns_match_paths_and_file_names() {
        let full = r"c:\windows\system32\notepad.exe";
        let file_name = "notepad.exe";
        let stem = "notepad";
        assert!(exe_pattern_matches(full, full, file_name, stem));
        assert!(exe_pattern_matches("notepad.exe", full, file_name, stem));
        assert!(exe_pattern_matches("notepad", full, file_name, stem));
        assert!(!exe_pattern_matches("calc.exe", full, file_name, stem));
        assert!(!exe_pattern_matches("", full, file_name, stem));
    }

    #[test]
    fn keybind_descriptions_use_windows_names() {
        let keys = BTreeSet::from([KeyCode::LeftControl, KeyCode::LeftShift, KeyCode::S]);
        assert_eq!(key_combination_description(&keys), "Ctrl+Shift+S");
        let keys = BTreeSet::from([KeyCode::Return]);
        assert_eq!(key_combination_description(&keys), "Enter");
        let keybind = Keybind::from_keys(
            default_uuid(70),
            None,
            &[KeyCode::LeftAlt, KeyCode::Return],
            true,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Maximize),
            },
        );
        assert_eq!(keybind_description(&keybind), "Alt+Enter");
    }

    #[test]
    fn ids_avoid_reserved_references_and_explicit_config_ids() {
        let mut taken = BTreeSet::from(["left-half".to_string(), "maximize".to_string()]);
        assert_eq!(next_free_id("left-half", &taken), "left-half-2");
        assert_eq!(next_free_id("maximize", &taken), "maximize-2");
        assert_eq!(next_free_id("portrait", &taken), "portrait");
        let id = next_free_id("maximize", &taken);
        taken.insert(id);
        assert_eq!(next_free_id("maximize", &taken), "maximize-3");
        assert_eq!(next_free_id("", &BTreeSet::new()), "link");
    }

    #[test]
    fn stems_fall_back_to_the_action_key_for_non_latin_names() {
        let mut action = WindowAction::new(WindowDirection::Cycle);
        action.name = Some("上側サイクル".to_string());
        assert_eq!(
            target_id_stem(Some(&BindingTarget::Action { action })),
            "cycle"
        );
        assert_eq!(target_id_stem(None), "link");
    }
}
