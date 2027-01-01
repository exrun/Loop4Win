//! Action classification and dispatch (docs/07 M3-6, docs/04 §8).
//!
//! `dispatch` handles everything that does not need `WindowRecords`: no-ops,
//! cycle containers, focus navigation, virtual-desktop switching, the stash
//! placeholder and the quick actions (hide/close/minimize/fullscreen/
//! minimizeOthers). Resize-style actions are classified as
//! [`ActionEffect::Resize`] and the coordinator hands them to
//! [`crate::daemon::apply`].
//!
//! Nothing here sleeps, and no production code panics: every failure is returned
//! as a structured [`ActionResult`] with a message the coordinator can log.

use anyhow::Result;

use loop_core::WindowId;
use loop_core::action::{BindingLink, BindingLinkKind, BindingTarget, WindowAction};
use loop_core::bindings::BindingLinkResolver;
use loop_core::config::Settings;
use loop_core::direction::{SpaceDestination, WindowDirection};
use loop_win::vdesk::{self, VDeskError};
use loop_win::{WinWindow, focus_nav, list_top_level_windows};

/// The quick actions of docs/04 §8.4: they map straight onto `WinWindow`
/// methods and never go through frame resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuickAction {
    /// `hide` → minimize every top-level window of the same process (docs/02 W-01).
    Hide,
    /// `close` → `WM_CLOSE`.
    Close,
    /// `minimize` → toggle minimize/restore.
    Minimize,
    /// `minimizeOthers` → minimize every other top-level window.
    MinimizeOthers,
    /// `fullscreen` → toggle Loop's borderless fullscreen (docs/09 U-06).
    Fullscreen,
}

/// How an action is executed (docs/04 §8.3 dispatch order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionClass {
    /// `noAction` / `noSelection`: nothing to do.
    NoOp,
    /// `cycle` (or an action carrying cycle steps): the coordinator proposes the
    /// next step and re-dispatches the proposal.
    Cycle,
    /// Focus navigation (`focusLeft/Right/Up/Down/focusNextInStack`).
    Focus,
    /// Virtual-desktop switching (`switchToNextSpace` / `switchToPreviousSpace` /
    /// `switchToSpaceN`).
    SwitchDesktop,
    /// Moving the window to another virtual desktop (`nextSpace` / `previousSpace`
    /// / `moveToSpaceN`); not ported to Windows (docs/04 §8.6).
    MoveToDesktop,
    /// Screen switching (`nextScreen`, `leftScreen`, …); the coordinator picks the
    /// destination screen and re-dispatches the action that follows the switch.
    ChangeScreen,
    /// `stash` / `unstash`: the coordinator runs the stash manager (M4-1,
    /// `daemon::stash`), `dispatch` only classifies the action.
    Stash,
    /// One of the five quick actions.
    Quick(QuickAction),
    /// Every frame action; delegated to [`crate::daemon::apply`].
    Resize,
}

/// What the coordinator must do after [`dispatch`] returned.
#[derive(Clone, Debug, PartialEq)]
pub enum ActionEffect {
    /// Fully handled (no-op, quick action, unsupported move-to-desktop failure).
    NoOp,
    /// Run the cycle proposal for this action and dispatch the proposed step.
    Cycle,
    /// Switch the target window to the screen resolved from this direction.
    ChangeScreen(WindowDirection),
    /// Focus the given window (`None` when no candidate exists).
    FocusWindow(Option<WinWindow>),
    /// The virtual desktop switch was attempted; on success the coordinator
    /// records this action as `last_desktop_switch` (docs/04 §8.3 step 3).
    SwitchDesktop,
    /// `stash` / `unstash`: handled by the coordinator's stash manager (M4-1).
    Stash,
    /// Apply the action through [`crate::daemon::apply::apply_action`].
    Resize,
    /// The action failed; see [`ActionResult::message`].
    Failed,
}

/// Structured result of [`dispatch`] for coordinator logging and branching.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionResult {
    /// What the coordinator has to do next.
    pub effect: ActionEffect,
    /// Whether the action itself succeeded.
    pub success: bool,
    /// The resolved action that was dispatched.
    pub action: WindowAction,
    /// Target window the action ran against, when there was one.
    pub window: Option<WinWindow>,
    /// Human-readable reason on failure (or a note for placeholders).
    pub message: Option<String>,
}

impl ActionResult {
    /// A successful result.
    pub fn ok(effect: ActionEffect, action: WindowAction, window: Option<WinWindow>) -> Self {
        Self {
            effect,
            success: true,
            action,
            window,
            message: None,
        }
    }

    /// A failed result carrying a reason.
    pub fn failed(
        effect: ActionEffect,
        action: WindowAction,
        window: Option<WinWindow>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            effect,
            success: false,
            action,
            window,
            message: Some(message.into()),
        }
    }

    /// A successful result with an informational note.
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.message = Some(note.into());
        self
    }

    /// `true` when the action failed.
    pub fn is_failure(&self) -> bool {
        !self.success
    }
}

/// The quick action a direction maps to, if any (docs/04 §8.4).
pub fn quick_action_of(direction: WindowDirection) -> Option<QuickAction> {
    match direction {
        WindowDirection::Hide => Some(QuickAction::Hide),
        WindowDirection::Close => Some(QuickAction::Close),
        WindowDirection::Minimize => Some(QuickAction::Minimize),
        WindowDirection::MinimizeOthers => Some(QuickAction::MinimizeOthers),
        WindowDirection::Fullscreen => Some(QuickAction::Fullscreen),
        _ => None,
    }
}

/// Whether an action is a cycle container (direction `cycle`, or an action that
/// carries cycle steps).
pub fn is_cycle(action: &WindowAction) -> bool {
    action.direction == WindowDirection::Cycle
        || action.cycle.as_ref().is_some_and(|steps| !steps.is_empty())
}

/// Classifies an action in the docs/04 §8.3 dispatch order.
pub fn classify(action: &WindowAction) -> ActionClass {
    let direction = action.direction;
    if direction.is_no_op() {
        return ActionClass::NoOp;
    }
    if is_cycle(action) {
        return ActionClass::Cycle;
    }
    if direction.will_focus_window() {
        return ActionClass::Focus;
    }
    if direction.switches_desktop() {
        return ActionClass::SwitchDesktop;
    }
    if direction.will_change_space() {
        return ActionClass::MoveToDesktop;
    }
    if direction.will_change_screen() {
        return ActionClass::ChangeScreen;
    }
    if direction == WindowDirection::Stash {
        return ActionClass::Stash;
    }
    if let Some(quick) = quick_action_of(direction) {
        return ActionClass::Quick(quick);
    }
    ActionClass::Resize
}

/// Resolves the cycle links of `action` (`BindingLinkResolver.resolvingCycle`).
///
/// Direct actions are returned unchanged; cycle steps that link to another
/// binding are replaced by the linked action under the step's id.
pub fn resolve(resolver: &BindingLinkResolver, action: &WindowAction) -> WindowAction {
    resolver.resolving_cycle(action)
}

/// Resolves a binding target (direct action or link) to the action it runs.
pub fn resolve_target(
    resolver: &BindingLinkResolver,
    target: &BindingTarget,
) -> Option<WindowAction> {
    match target {
        BindingTarget::Action { action } => Some(resolver.resolving_cycle(action)),
        BindingTarget::Link { link } => resolver.resolved_action_for(link),
    }
}

/// Resolves a link to the action of the binding it points at (one hop).
pub fn resolve_link(resolver: &BindingLinkResolver, link: &BindingLink) -> Option<WindowAction> {
    resolver.resolved_action(link.kind, &link.reference)
}

/// Resolves a `configID` / UUID reference of the given binding kind to its action.
pub fn resolve_reference(
    resolver: &BindingLinkResolver,
    kind: BindingLinkKind,
    reference: &str,
) -> Option<WindowAction> {
    resolver.resolved_action(kind, reference)
}

/// Dispatches `action` against `target` (docs/07 M3-6, docs/04 §8.3).
///
/// Resize actions are not executed here: the effect is [`ActionEffect::Resize`]
/// and the coordinator calls [`crate::daemon::apply::apply_action`] with the
/// window records it owns.
pub fn dispatch(
    action: &WindowAction,
    target: Option<WinWindow>,
    settings: &Settings,
    resolver: &BindingLinkResolver,
) -> ActionResult {
    let resolved = resolve(resolver, action);
    // `WindowUtility.rejection(for:)` (docs/04 §10.1, docs/06 §6.2 step 6): an
    // app listed in `excludedApps` is never manipulated. Desktop switches act on
    // the desktop under the cursor, so they skip the check.
    if !resolved.direction.switches_desktop()
        && let Some(window) = target
        && let Some(message) = excluded_app_message(&window, settings)
    {
        tracing::warn!(
            hwnd = format_args!("{:#x}", window.hwnd.0 as usize),
            "{message}"
        );
        return ActionResult::failed(ActionEffect::Failed, resolved, target, message);
    }
    match classify(&resolved) {
        ActionClass::NoOp => ActionResult::ok(ActionEffect::NoOp, resolved, target),
        ActionClass::Cycle => ActionResult::ok(ActionEffect::Cycle, resolved, target),
        ActionClass::Focus => dispatch_focus(resolved, target),
        ActionClass::SwitchDesktop => dispatch_switch_desktop(resolved),
        ActionClass::MoveToDesktop => {
            let message = format!(
                "moving windows between virtual desktops ({}) is not ported to Windows (docs/04 §8.6)",
                resolved.direction.raw()
            );
            tracing::warn!("{message}");
            ActionResult::failed(ActionEffect::NoOp, resolved, target, message)
        }
        ActionClass::ChangeScreen => {
            let direction = resolved.direction;
            ActionResult::ok(ActionEffect::ChangeScreen(direction), resolved, target)
        }
        ActionClass::Stash => ActionResult::ok(ActionEffect::Stash, resolved, target),
        ActionClass::Quick(quick) => dispatch_quick(quick, resolved, target),
        ActionClass::Resize => {
            if target.is_none() && resolved.direction.needs_window() {
                let message = format!(
                    "cannot apply {} without a target window",
                    resolved.direction.raw()
                );
                tracing::warn!("{message}");
                ActionResult::failed(ActionEffect::Failed, resolved, None, message)
            } else {
                ActionResult::ok(ActionEffect::Resize, resolved, target)
            }
        }
    }
}

fn dispatch_focus(action: WindowAction, target: Option<WinWindow>) -> ActionResult {
    let direction = action.direction;
    let windows = list_top_level_windows();
    let candidate = if direction == WindowDirection::FocusNextInStack {
        focus_nav::next_stacked_window(target, &windows)
    } else if let Some(nav) = direction.focus_direction() {
        focus_nav::directional_window(target, nav, &windows)
    } else {
        None
    };
    let Some(candidate) = candidate else {
        let message = format!("no window to focus for {}", direction.raw());
        tracing::debug!("{message}");
        return ActionResult::failed(ActionEffect::FocusWindow(None), action, target, message);
    };
    match candidate.focus() {
        Ok(()) => ActionResult::ok(ActionEffect::FocusWindow(Some(candidate)), action, target),
        Err(error) => {
            log_window_error(&candidate, Some(&action), &error);
            ActionResult::failed(
                ActionEffect::FocusWindow(Some(candidate)),
                action,
                target,
                error.to_string(),
            )
        }
    }
}

fn dispatch_switch_desktop(action: WindowAction) -> ActionResult {
    let Some(destination) = action.direction.space_destination() else {
        let message = format!(
            "{} has no virtual-desktop destination",
            action.direction.raw()
        );
        tracing::warn!("{message}");
        return ActionResult::failed(ActionEffect::SwitchDesktop, action, None, message);
    };
    let result: std::result::Result<(), String> = match destination {
        SpaceDestination::NextSpace => {
            vdesk::switch_to_desktop_next().map_err(|error| error.to_string())
        }
        SpaceDestination::PreviousSpace => {
            vdesk::switch_to_desktop_prev().map_err(|error| error.to_string())
        }
        SpaceDestination::Desktop(index) => {
            // Windows has no public "switch to desktop n" API, so the numbered
            // desktops degrade to a logged failure (docs/09 U-07): the error
            // message is the documented enumeration text.
            vdesk::switch_to_desktop(u32::from(index)).map_err(|error| match error {
                VDeskError::Unsupported(message) => message,
                VDeskError::Failed(message) => format!("virtual desktop {index} failed: {message}"),
            })
        }
    };
    match result {
        Ok(()) => ActionResult::ok(ActionEffect::SwitchDesktop, action, None),
        Err(message) => {
            // Unsupported builds are logged gracefully (docs/02 §8, docs/09 U-07).
            tracing::warn!(
                action = action.direction.automation_key(),
                "virtual desktop switch failed: {message}"
            );
            ActionResult::failed(ActionEffect::SwitchDesktop, action, None, message)
        }
    }
}

/// Whether `window` belongs to an app listed in `excludedApps`
/// (docs/07 M4-5, docs/03 §6 decision 11: full exe path, file name or stem,
/// case-insensitive).
pub fn is_excluded_app(window: &WinWindow, excluded_apps: &[String]) -> bool {
    crate::daemon::runner::is_excluded(*window, excluded_apps)
}

/// The `WindowUtility.rejection` message of an excluded app (docs/04 §10.1,
/// docs/06 §6.2 step 6): `"<app> is excluded in Loop’s settings"`.
pub fn excluded_app_message(window: &WinWindow, settings: &Settings) -> Option<String> {
    if !is_excluded_app(window, &settings.excluded_apps) {
        return None;
    }
    let app = window
        .process_path()
        .and_then(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "This app".to_string());
    Some(format!("{app} is excluded in Loop’s settings"))
}

fn dispatch_quick(
    quick: QuickAction,
    action: WindowAction,
    target: Option<WinWindow>,
) -> ActionResult {
    let Some(window) = target else {
        let message = format!(
            "cannot apply quick action {} without a target window",
            action.direction.raw()
        );
        tracing::warn!("{message}");
        return ActionResult::failed(ActionEffect::Failed, action, None, message);
    };
    match run_quick_action(quick, window) {
        Ok(()) => ActionResult::ok(ActionEffect::NoOp, action, Some(window)),
        Err(error) => {
            log_window_error(&window, Some(&action), &error);
            ActionResult::failed(
                ActionEffect::Failed,
                action,
                Some(window),
                error.to_string(),
            )
        }
    }
}

/// Runs a quick action against a target window (docs/04 §8.4).
pub fn run_quick_action(quick: QuickAction, target: WinWindow) -> Result<()> {
    match quick {
        QuickAction::Hide => target.hide_minimize_all_siblings(),
        QuickAction::Close => target.close(),
        QuickAction::Minimize => {
            if target.is_minimized() {
                target.restore()
            } else {
                target.minimize()
            }
        }
        QuickAction::MinimizeOthers => minimize_others_except(target, &[]),
        QuickAction::Fullscreen => target.toggle_fullscreen_borderless(),
    }
}

/// Minimizes every other visible, non-minimized top-level window, keeping the
/// windows in `keep` (the stashed window ids once M4-1 provides them).
pub fn minimize_others_except(target: WinWindow, keep: &[WindowId]) -> Result<()> {
    let target_id = target.id();
    let mut minimized = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    for window in list_top_level_windows() {
        let id = window.id();
        if window.hwnd == target.hwnd || id == target_id {
            continue;
        }
        if keep.contains(&id)
            || window.is_minimized()
            || !window.is_visible()
            || window.is_own_window()
        {
            skipped += 1;
            continue;
        }
        match window.minimize() {
            Ok(()) => minimized += 1,
            Err(error) => {
                failed += 1;
                tracing::debug!(
                    hwnd = format_args!("{:#x}", window.hwnd.0 as usize),
                    "minimizeOthers: {error:#}"
                );
            }
        }
    }
    tracing::debug!(
        "minimizeOthers: minimized {minimized} window(s), skipped {skipped}, failed {failed}"
    );
    Ok(())
}

/// Returns `true` when `error` looks like a UIPI / elevation refusal
/// (`ERROR_ACCESS_DENIED`, `ERROR_ELEVATION_REQUIRED`, docs/09 U-09).
pub fn is_access_denied(error: &anyhow::Error) -> bool {
    let mut text = String::new();
    for cause in error.chain() {
        text.push_str(&cause.to_string().to_ascii_lowercase());
        text.push(' ');
    }
    const NEEDLES: [&str; 7] = [
        "access is denied",
        "access denied",
        "0x80070005",
        "0x800702e4",
        "requires elevation",
        "elevation",
        "拒绝访问",
    ];
    NEEDLES.iter().any(|needle| text.contains(needle))
}

/// Logs a window-operation error; UIPI refusals get the dedicated docs/09 U-09
/// warning including the `hwnd` and the executable path.
pub fn log_window_error(window: &WinWindow, action: Option<&WindowAction>, error: &anyhow::Error) {
    let hwnd = format!("{:#x}", window.hwnd.0 as usize);
    let exe = window
        .process_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "<unknown>".to_string());
    let action = action.map_or_else(
        || "-".to_string(),
        |action| action.direction.raw().to_string(),
    );
    if is_access_denied(error) {
        tracing::warn!(
            hwnd = %hwnd,
            exe = %exe,
            action = %action,
            "Loop cannot control windows running as administrator unless Loop is started as administrator (UIPI): {error:#}"
        );
    } else {
        tracing::warn!(
            hwnd = %hwnd,
            exe = %exe,
            action = %action,
            "window operation failed: {error:#}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::bindings::Keybind;

    use crate::daemon::runner;

    fn resolver_from_defaults() -> (Settings, BindingLinkResolver) {
        let settings = Settings::default();
        let resolver = settings.link_resolver();
        (settings, resolver)
    }

    fn default_keybind_action(settings: &Settings, config_id: &str) -> WindowAction {
        settings
            .keybinds
            .iter()
            .find(|keybind| keybind.config_id.as_deref() == Some(config_id))
            .and_then(|keybind| keybind.resolved_action(&settings.link_resolver()))
            .unwrap_or_else(|| panic!("default keybind {config_id} missing"))
    }

    #[test]
    fn classify_follows_dispatch_order() {
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::NoAction)),
            ActionClass::NoOp
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::NoSelection)),
            ActionClass::NoOp
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::Cycle)),
            ActionClass::Cycle
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::FocusLeft)),
            ActionClass::Focus
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::SwitchToNextSpace)),
            ActionClass::SwitchDesktop
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::NextSpace)),
            ActionClass::MoveToDesktop
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::NextScreen)),
            ActionClass::ChangeScreen
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::Stash)),
            ActionClass::Stash
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::Minimize)),
            ActionClass::Quick(QuickAction::Minimize)
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::MinimizeOthers)),
            ActionClass::Quick(QuickAction::MinimizeOthers)
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::Fullscreen)),
            ActionClass::Quick(QuickAction::Fullscreen)
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::LeftHalf)),
            ActionClass::Resize
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::Maximize)),
            ActionClass::Resize
        );
        assert_eq!(
            classify(&WindowAction::new(WindowDirection::Undo)),
            ActionClass::Resize
        );
    }

    #[test]
    fn cycle_action_with_steps_is_classified_as_cycle() {
        let settings = Settings::default();
        let top_cycle = default_keybind_action(&settings, "top-cycle");
        assert_eq!(top_cycle.direction, WindowDirection::Cycle);
        assert_eq!(classify(&top_cycle), ActionClass::Cycle);
        assert!(is_cycle(&top_cycle));

        let mut half = WindowAction::new(WindowDirection::LeftHalf);
        assert!(!is_cycle(&half));
        half.cycle = top_cycle.cycle.clone();
        assert!(is_cycle(&half));
        assert_eq!(classify(&half), ActionClass::Cycle);
    }

    #[test]
    fn resolve_link_reads_the_linked_keybind() {
        let settings = Settings::default();
        let resolver = settings.link_resolver();
        let max = resolve_reference(&resolver, BindingLinkKind::Keybind, "maximize");
        let max = max.unwrap_or_else(|| panic!("default maximize keybind missing"));
        assert_eq!(max.direction, WindowDirection::Maximize);

        let link = BindingLink {
            kind: BindingLinkKind::Keybind,
            reference: "top-cycle".to_string(),
        };
        let linked = resolve_link(&resolver, &link).unwrap_or_else(|| panic!("link unresolved"));
        assert_eq!(linked.direction, WindowDirection::Cycle);
        assert_eq!(linked.cycle_direct_actions().len(), 3);

        let target = BindingTarget::Link { link };
        let via_target = resolve_target(&resolver, &target).unwrap_or_else(|| panic!("unresolved"));
        assert_eq!(via_target.direction, WindowDirection::Cycle);

        // Unknown references resolve to nothing.
        assert!(resolve_reference(&resolver, BindingLinkKind::Keybind, "nope").is_none());
        // The resolver borrows the settings it was built from.
        assert_eq!(settings.keybinds.len(), 10);
    }

    #[test]
    fn resolve_rewrites_linked_cycle_steps() {
        let settings = Settings::default();
        let resolver = settings.link_resolver();
        let half = default_keybind_action(&settings, "top-right-quarter");
        let link = BindingLink {
            kind: BindingLinkKind::Keybind,
            reference: "bottom-left-quarter".to_string(),
        };
        let mut cycle = WindowAction::new(WindowDirection::Cycle);
        cycle.cycle = Some(vec![
            loop_core::action::CycleStep::from_action(half.clone()),
            loop_core::action::CycleStep {
                id: half.id,
                target: BindingTarget::Link { link },
            },
        ]);
        let resolved = resolve(&resolver, &cycle);
        let steps = resolved.cycle_direct_actions();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].direction, WindowDirection::TopRightQuarter);
        assert_eq!(steps[1].direction, WindowDirection::BottomLeftQuarter);
        assert_eq!(steps[1].id, half.id);
    }

    #[test]
    fn dispatch_noop_cycle_change_screen_and_stash() {
        let (settings, resolver) = resolver_from_defaults();

        let noop = WindowAction::new(WindowDirection::NoAction);
        let result = dispatch(&noop, None, &settings, &resolver);
        assert!(result.success);
        assert_eq!(result.effect, ActionEffect::NoOp);

        let cycle = default_keybind_action(&settings, "top-cycle");
        let result = dispatch(&cycle, None, &settings, &resolver);
        assert!(result.success);
        assert_eq!(result.effect, ActionEffect::Cycle);

        let next_screen = WindowAction::new(WindowDirection::NextScreen);
        let result = dispatch(&next_screen, None, &settings, &resolver);
        assert!(result.success);
        assert_eq!(
            result.effect,
            ActionEffect::ChangeScreen(WindowDirection::NextScreen)
        );

        // The stash manager runs in the coordinator (M4-1); `dispatch` reports
        // the effect without a window.
        let stash = WindowAction::new(WindowDirection::Stash);
        let result = dispatch(&stash, None, &settings, &resolver);
        assert!(result.success);
        assert_eq!(result.effect, ActionEffect::Stash);
        assert!(result.message.is_none());

        let resize = WindowAction::new(WindowDirection::LeftHalf);
        let result = dispatch(&resize, None, &settings, &resolver);
        // A resize without a target window is a structured failure.
        assert!(result.is_failure());
        assert_eq!(result.effect, ActionEffect::Failed);
    }

    #[test]
    fn numbered_desktop_switch_degrades_with_the_documented_message() {
        let (settings, resolver) = resolver_from_defaults();
        let action = WindowAction::new(WindowDirection::SwitchToSpace2);
        let result = dispatch(&action, None, &settings, &resolver);
        assert!(result.is_failure());
        assert_eq!(result.effect, ActionEffect::SwitchDesktop);
        assert_eq!(
            result.message.as_deref(),
            Some("Virtual desktop enumeration unavailable on this Windows build")
        );
    }

    #[test]
    fn excluded_app_patterns_match_paths_file_names_and_stems() {
        // docs/03 §6 decision 11 / docs/07 M4-5: full exe path, exe file name
        // or stem, case-insensitive.
        let full = "c:\\windows\\system32\\notepad.exe";
        let file_name = "notepad.exe";
        let stem = "notepad";
        for pattern in [
            "c:\\windows\\system32\\notepad.exe",
            "C:\\Windows\\System32\\Notepad.exe",
            "notepad.exe",
            "Notepad.EXE",
            "notepad",
            "  NOTEPAD  ",
        ] {
            assert!(
                runner::excluded_app_matches(&[pattern.to_string()], full, file_name, stem),
                "{pattern} should match"
            );
        }
        for pattern in ["", "notepad2.exe", "wordpad", "c:\\other\\notepad.exe"] {
            assert!(
                !runner::excluded_app_matches(&[pattern.to_string()], full, file_name, stem),
                "{pattern} should not match"
            );
        }
        assert!(!runner::excluded_app_matches(&[], full, file_name, stem));
        // An empty app list never excludes anything.
        let (settings, _resolver) = resolver_from_defaults();
        assert!(settings.excluded_apps.is_empty());
    }

    #[test]
    fn dispatch_move_to_desktop_fails_gracefully() {
        let (settings, resolver) = resolver_from_defaults();
        let move_space = WindowAction::new(WindowDirection::NextSpace);
        let result = dispatch(&move_space, None, &settings, &resolver);
        assert!(result.is_failure());
        assert_eq!(result.effect, ActionEffect::NoOp);
        assert!(result.message.unwrap_or_default().contains("not ported"));
    }

    #[test]
    fn quick_action_without_target_window_fails() {
        let (settings, resolver) = resolver_from_defaults();
        for direction in [
            WindowDirection::Hide,
            WindowDirection::Close,
            WindowDirection::Minimize,
            WindowDirection::Fullscreen,
            WindowDirection::MinimizeOthers,
        ] {
            let action = WindowAction::new(direction);
            let result = dispatch(&action, None, &settings, &resolver);
            assert!(result.is_failure(), "{direction:?} should need a window");
            assert_eq!(result.effect, ActionEffect::Failed);
            assert!(
                result
                    .message
                    .unwrap_or_default()
                    .contains("without a target window")
            );
        }
    }

    #[test]
    fn access_denied_detection() {
        let denied = anyhow::anyhow!("SetWindowPos failed: Access is denied. (0x80070005)");
        assert!(is_access_denied(&denied));
        let elevated =
            anyhow::anyhow!("failed: The requested operation requires elevation. (0x800702E4)");
        assert!(is_access_denied(&elevated));
        let denied_wrapped = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "外层",
        ))
        .context("Access is denied");
        assert!(is_access_denied(&denied_wrapped));
        let other = anyhow::anyhow!("window 0x1 no longer exists");
        assert!(!is_access_denied(&other));
    }

    #[test]
    fn resolver_resolves_default_keybind_actions() {
        let (settings, resolver) = resolver_from_defaults();
        let keybind: &Keybind = settings
            .keybinds
            .iter()
            .find(|keybind| keybind.config_id.as_deref() == Some("maximize"))
            .unwrap_or_else(|| panic!("default maximize keybind missing"));
        let resolved = keybind
            .resolved_action(&resolver)
            .unwrap_or_else(|| panic!("missing action"));
        assert_eq!(resolved.direction, WindowDirection::Maximize);
    }
}
