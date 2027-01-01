//! Apply engine: window frame resolution and frame writes (docs/07 M3-6,
//! docs/02 §7.3, docs/04 §6).
//!
//! Flow per docs/04 §6.11:
//!
//! 1. quick actions / no-frame actions are handled directly;
//! 2. borderless fullscreen is left, maximized/minimized windows are restored;
//! 3. the target frame is computed (`compute_frame(...).padded`);
//! 4. records are updated (`recordFirstIfNeeded`, pre- or post-record);
//! 5. the frame is written size-first or move-first, then read back and verified
//!    within [`VERIFY_TOLERANCE_PX`] (at most [`MAX_VERIFY_ATTEMPTS`] attempts);
//! 6. a size-constrained app gets the [`anchored_frame`] position compensation;
//! 7. a cross-screen mismatch is reported as [`ApplyReport::retry_after`] (25 ms)
//!    instead of sleeping in the coordinator thread;
//! 8. undo consumes the record stack, final-frame actions record the final frame,
//!    and the stash notification is a placeholder until M4-1.
//!
//! The pure helpers ([`compute_padded_target_frame`], [`plan_frame_write`],
//! [`constrained_frame`], [`should_use_native_maximize`], [`cycle_step_actions`])
//! are unit-tested without real windows.

use std::time::{Duration, Instant};

use anyhow::{Result, bail};

use loop_core::action::WindowAction;
use loop_core::bindings::BindingLinkResolver;
use loop_core::config::Settings;
use loop_core::direction::WindowDirection;
use loop_core::frame::{ResizeContext, anchored_frame, should_size_first};
use loop_core::geom::{Point, Rect, Size};
use loop_core::padding::{PaddingConfiguration, configured_padding};
use loop_core::records::{ResolvedRecord, WindowRecords};
use loop_core::{ResolvedProps, ScreenId, WindowId};
use loop_win::monitor::{MonitorInfo, monitor_from_window, primary_monitor};
use loop_win::win_ops::{clear_fullscreen_state, is_borderless_fullscreen};
use loop_win::{WinWindow, list_top_level_windows, visible_frame};

use crate::daemon::actions;
use crate::daemon::animation;

/// Read-back verification tolerance in pixels (docs/02 §7.3, docs/04 §6.8).
pub const VERIFY_TOLERANCE_PX: f64 = 2.0;
/// Tolerance used by the cross-screen retry check (docs/04 §6.10 default 10).
pub const CROSS_SCREEN_TOLERANCE_PX: f64 = 10.0;
/// Delay the coordinator must wait before re-dispatching a cross-screen retry
/// (docs/04 §6.10: `sleep(25 ms)`; this module never sleeps).
pub const CROSS_SCREEN_RETRY: Duration = Duration::from_millis(25);
/// Maximum number of writes of the target frame before compensating (docs/02 §7.3).
pub const MAX_VERIFY_ATTEMPTS: u8 = 2;

/// The screen an action is computed against (`rcWork` is the padding base,
/// docs/04 §13 item 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApplyScreen {
    /// Monitor id (`HMONITOR as u32`).
    pub id: ScreenId,
    /// Full monitor rectangle (`rcMonitor`), physical pixels.
    pub frame: Rect,
    /// Usable work area (`rcWork`) — the `bounds` of `ResizeContext`.
    pub work_area: Rect,
    /// Estimated diagonal size in inches, when it can be derived.
    pub diagonal_inches: Option<f64>,
}

impl ApplyScreen {
    /// Builds the screen descriptor from a monitor.
    pub fn from_monitor(monitor: &MonitorInfo) -> Self {
        Self {
            id: monitor.id,
            frame: monitor.frame,
            work_area: monitor.work_area,
            diagonal_inches: screen_diagonal_inches(monitor),
        }
    }

    /// The screen the window currently lives on (falls back to the primary monitor).
    pub fn for_window(window: &WinWindow) -> Self {
        let monitor = monitor_from_window(window.hwnd).unwrap_or_else(primary_monitor);
        Self::from_monitor(&monitor)
    }
}

/// Estimates a monitor's diagonal size in inches (`sqrt(w² + h²) / dpi`,
/// 96 DPI fallback). loop-win exposes no physical-size API (docs/06 §…, §13).
pub fn screen_diagonal_inches(monitor: &MonitorInfo) -> Option<f64> {
    let dpi = if monitor.dpi == 0 {
        96.0
    } else {
        f64::from(monitor.dpi)
    };
    let diagonal_px = (monitor.frame.size.width.powi(2) + monitor.frame.size.height.powi(2)).sqrt();
    if !diagonal_px.is_finite() || diagonal_px <= 0.0 {
        return None;
    }
    Some(diagonal_px / dpi)
}

/// The padding configured for `screen` (`PaddingConfiguration.getConfiguredPadding`,
/// docs/04 §2.4). `enable_padding == false` yields [`PaddingConfiguration::ZERO`].
pub fn configured_padding_for(settings: &Settings, screen: &ApplyScreen) -> PaddingConfiguration {
    configured_padding(
        settings.enable_padding,
        settings.padding,
        screen.diagonal_inches,
        settings.padding_minimum_screen_size,
    )
}

/// Which code path produced an [`ApplyReport`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyPath {
    /// Nothing to apply (no target frame / focus / desktop switch handled elsewhere).
    NoOp,
    /// Quick action delegated to `WinWindow`.
    QuickAction,
    /// `Maximize` with all-zero padding → `ShowWindow(SW_MAXIMIZE)` (docs/09 U-05).
    NativeMaximize,
    /// Frame resolution and write.
    Resize,
    /// `Undo`: replays the record below the top and pops the stack.
    Undo,
}

/// Outcome of one [`apply_action`] call.
#[derive(Clone, Debug, PartialEq)]
pub struct ApplyReport {
    /// Window id the action ran against.
    pub window_id: Option<WindowId>,
    /// Direction that was applied.
    pub direction: WindowDirection,
    /// Which path ran.
    pub path: ApplyPath,
    /// `compute_frame(...).padded` target frame, when the action has one.
    pub target_frame: Option<Rect>,
    /// Visible frame read back after the operation.
    pub final_frame: Option<Rect>,
    /// Target-frame writes used (`0..=MAX_VERIFY_ATTEMPTS`).
    pub attempts: u8,
    /// `true` when the app refused the target size and the frame was anchored.
    pub size_constrained: bool,
    /// Whether the final frame matched the target within [`VERIFY_TOLERANCE_PX`].
    pub matched_target: bool,
    /// When set, the coordinator must re-dispatch the action after this delay
    /// (cross-screen 25 ms retry, docs/04 §6.10).
    pub retry_after: Option<Duration>,
}

impl ApplyReport {
    /// `true` when the coordinator must re-dispatch after [`Self::retry_after`].
    pub fn needs_retry(&self) -> bool {
        self.retry_after.is_some()
    }
}

/// Pure inputs of [`compute_padded_target_frame`] (kept separate so the frame
/// resolution can be unit-tested without a real window).
#[derive(Clone, Debug)]
pub struct TargetFrameInput<'a> {
    pub window: Option<WindowId>,
    pub props: ResolvedProps,
    pub record: ResolvedRecord,
    pub screen: ApplyScreen,
    pub padding: PaddingConfiguration,
    pub action: &'a WindowAction,
    pub parent: Option<&'a WindowAction>,
    pub size_increment: f64,
    pub preview_padding: f64,
    pub main_screen_frame: Rect,
    pub other_window_frames: Vec<Rect>,
}

/// Computes `ResizeContext.getTargetFrame().padded` for one action (docs/04 §3,
/// §4) and rejects empty frames (docs/04 §15 B-1).
pub fn compute_padded_target_frame(input: &TargetFrameInput<'_>) -> Result<Rect> {
    let bounds = input.screen.work_area;
    let mut ctx = ResizeContext::new(
        input.window,
        Some(input.props.frame),
        bounds,
        input.padding,
        input.action.clone(),
        input.parent.cloned(),
        Point::default(),
    );
    ctx.set_screen(Some(input.screen.id), bounds, input.padding);
    ctx.size_increment = input.size_increment;
    ctx.preview_padding = input.preview_padding;
    ctx.set_main_screen_frame(input.main_screen_frame);
    ctx.set_other_window_frames(input.other_window_frames.clone());
    ctx.refresh(Some(input.props), Some(input.record.clone()));
    let target = ctx.get_target_frame().padded;
    if !target.is_finite() || target.size.width <= 0.0 || target.size.height <= 0.0 {
        bail!(
            "empty target frame for {} on screen {} (frame {:.1}x{:.1} at {:.1},{:.1})",
            input.action.direction.raw(),
            input.screen.id,
            target.size.width,
            target.size.height,
            target.origin.x,
            target.origin.y
        );
    }
    Ok(target)
}

/// `Maximize` uses `ShowWindow(SW_MAXIMIZE)` when the configured padding is all
/// zero (docs/09 U-05, docs/04 §16.1).
pub fn should_use_native_maximize(action: &WindowAction, padding: &PaddingConfiguration) -> bool {
    action.direction == WindowDirection::Maximize && padding.is_zero()
}

/// The frames one resize writes (docs/04 §6.4–§6.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramePlan {
    /// Frame read before the resize.
    pub current: Rect,
    /// Whether the size is written before the position (`shouldSizeFirst`).
    pub size_first: bool,
    /// Intermediate frame (size-first or move-first), when it differs from both
    /// the current frame and the target.
    pub intermediate: Option<Rect>,
    /// The frame written last (and verified).
    pub target: Rect,
    /// Nothing needs to be written (current frame already equals the target).
    pub unchanged: bool,
}

/// Plans the writes for one resize: size-first vs move-first (docs/04 §6.5) and
/// the non-resizable position-only branch (docs/04 §6.4).
pub fn plan_frame_write(
    current: Rect,
    target: Rect,
    bounds: Rect,
    will_change_screens: bool,
    is_resizable: bool,
) -> FramePlan {
    let size_first = should_size_first(current, target, bounds, will_change_screens);
    if current.approx_eq(&target, 1.0) {
        return FramePlan {
            current,
            size_first,
            intermediate: None,
            target,
            unchanged: true,
        };
    }
    if !is_resizable {
        // Non-resizable windows only move: `apply_to_window` already centered
        // their current size inside the target frame (docs/04 §6.4).
        let target = Rect::new(
            target.origin.x,
            target.origin.y,
            current.size.width,
            current.size.height,
        );
        return FramePlan {
            current,
            size_first,
            intermediate: None,
            unchanged: current.approx_eq(&target, 1.0),
            target,
        };
    }
    let intermediate = if size_first {
        Rect::new(
            current.origin.x,
            current.origin.y,
            target.size.width,
            target.size.height,
        )
    } else {
        Rect::new(
            target.origin.x,
            target.origin.y,
            current.size.width,
            current.size.height,
        )
    };
    let intermediate =
        if intermediate.approx_eq(&current, 1.0) || intermediate.approx_eq(&target, 1.0) {
            None
        } else {
            Some(intermediate)
        };
    FramePlan {
        current,
        size_first,
        intermediate,
        target,
        unchanged: false,
    }
}

/// Whether `actual` matches `target` within [`VERIFY_TOLERANCE_PX`].
pub fn match_target(actual: Rect, target: Rect) -> bool {
    actual.approx_eq(&target, VERIFY_TOLERANCE_PX)
}

/// `handleSizeConstrainedWindow` (docs/04 §6.8): keeps the size the app accepted
/// and anchors it to the target frame edges that touch `bounds`.
pub fn constrained_frame(actual: Rect, target: Rect, bounds: Rect) -> Rect {
    anchored_frame(actual.size, target, target.edges_touching(bounds), bounds)
}

fn size_matches(a: Size, b: Size, tol: f64) -> bool {
    (a.width - b.width).abs() <= tol && (a.height - b.height).abs() <= tol
}

fn origin_matches(a: Point, b: Point, tol: f64) -> bool {
    (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol
}

/// Result of [`write_frame_plan`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameWriteOutcome {
    /// Visible frame read back after the last write.
    pub final_frame: Rect,
    /// Number of target-frame writes (verification attempts).
    pub attempts: u8,
    /// `true` when the position was re-anchored after a constrained size.
    pub size_constrained: bool,
    /// Whether the final frame matched the target within tolerance.
    pub matched_target: bool,
    /// Cross-screen retry signal (never sleeps, docs/04 §6.10).
    pub retry_after: Option<Duration>,
}

/// Writes `plan` to `target` and verifies the read-back visible frame.
///
/// * at most [`MAX_VERIFY_ATTEMPTS`] writes of the target frame;
/// * on a size mismatch the position is corrected with [`constrained_frame`]
///   (one position-only write using the accepted size);
/// * a cross-screen mismatch within [`CROSS_SCREEN_TOLERANCE_PX`] is not an
///   error: the caller retries after [`CROSS_SCREEN_RETRY`].
pub fn write_frame_plan(
    target: &WinWindow,
    plan: &FramePlan,
    constraint_bounds: Rect,
    will_change_screens: bool,
) -> Result<FrameWriteOutcome> {
    if plan.unchanged {
        return Ok(FrameWriteOutcome {
            final_frame: plan.current,
            attempts: 0,
            size_constrained: false,
            matched_target: match_target(plan.current, plan.target),
            retry_after: None,
        });
    }
    if let Some(intermediate) = plan.intermediate {
        // The intermediate frame only moves the window towards the target; its
        // read-back is not used (docs/04 §6.4).
        let _ = target.set_frame(intermediate)?;
    }
    let mut attempts = 1u8;
    let mut actual = target.set_frame(plan.target)?;
    if !match_target(actual, plan.target) && attempts < MAX_VERIFY_ATTEMPTS {
        attempts += 1;
        actual = target.set_frame(plan.target)?;
    }
    let mut size_constrained = false;
    let mut final_frame = actual;
    if !match_target(final_frame, plan.target)
        && !size_matches(final_frame.size, plan.target.size, VERIFY_TOLERANCE_PX)
    {
        let corrected = constrained_frame(final_frame, plan.target, constraint_bounds);
        if !origin_matches(final_frame.origin, corrected.origin, 1.0) {
            final_frame = target.set_frame(corrected)?;
            size_constrained = true;
        }
    }
    let matched_target = match_target(final_frame, plan.target);
    let retry_after =
        if will_change_screens && !final_frame.approx_eq(&plan.target, CROSS_SCREEN_TOLERANCE_PX) {
            Some(CROSS_SCREEN_RETRY)
        } else {
            None
        };
    Ok(FrameWriteOutcome {
        final_frame,
        attempts,
        size_constrained,
        matched_target,
        retry_after,
    })
}

/// Decides whether `plan` runs as a frame tween (`M6-2`).
///
/// `animate` is [`animation::should_animate_window_resizes`] for the current
/// settings and the system "show animations" flag. A plan that changes nothing
/// (or by less than a pixel) never animates: the caller writes it instantly.
pub fn plan_resize_animation(
    plan: &FramePlan,
    animate: bool,
    now: Instant,
) -> Option<animation::FrameTween> {
    if !animate || plan.unchanged || plan.current.approx_eq(&plan.target, 1.0) {
        return None;
    }
    Some(animation::FrameTween::new(plan.current, plan.target, now))
}

/// Writes `plan` with or without an animator (`M6-2`).
///
/// * no animator, `animateWindowResizes` off or system animations off → the
///   instantaneous [`write_frame_plan`] (and any stale tween is cancelled);
/// * otherwise the tween starts on `animator` and the report carries the
///   target frame: the coordinator steps the remaining frames and the last
///   step writes the exact target, so the read-back verification of the
///   instant path has nothing to check while the tween runs.
fn write_plan(
    target: &WinWindow,
    plan: &FramePlan,
    constraint_bounds: Rect,
    will_change_screens: bool,
    animator: Option<&mut animation::ResizeAnimator>,
    settings: &Settings,
) -> Result<FrameWriteOutcome> {
    let Some(animator) = animator else {
        return write_frame_plan(target, plan, constraint_bounds, will_change_screens);
    };
    let animate = animation::should_animate_window_resizes(settings, animator.system_animations());
    let now = Instant::now();
    if let Some(tween) = plan_resize_animation(plan, animate, now) {
        animator.start(*target, tween, now);
        tracing::debug!(
            "resize animation: window {:#x} tween {:.0}ms ({} frames)",
            target.hwnd.0 as usize,
            tween.duration().as_secs_f64() * 1000.0,
            tween.duration().as_nanos() / animation::FRAME_INTERVAL.as_nanos()
        );
        return Ok(FrameWriteOutcome {
            final_frame: plan.target,
            attempts: 0,
            size_constrained: false,
            matched_target: true,
            retry_after: None,
        });
    }
    // Instant path: a tween still running for this window would overwrite the
    // frame just written, so it is dropped first.
    animator.cancel();
    write_frame_plan(target, plan, constraint_bounds, will_change_screens)
}

/// The actions a cycle container steps through, in declaration order.
pub fn cycle_step_actions(action: &WindowAction) -> Vec<WindowAction> {
    action.cycle_direct_actions().into_iter().cloned().collect()
}

/// [`cycle_step_actions`] with linked steps resolved through `resolver`.
pub fn cycle_step_actions_resolved(
    resolver: &BindingLinkResolver,
    action: &WindowAction,
) -> Vec<WindowAction> {
    let resolved = resolver.resolving_cycle(action);
    cycle_step_actions(&resolved)
}

/// State for applying actions: the window records, the link resolver and the
/// current settings (docs/07 M3-6).
pub struct ApplyContext<'a> {
    pub records: &'a mut WindowRecords,
    pub resolver: &'a BindingLinkResolver,
    pub settings: &'a Settings,
    /// Destination screen; `None` means the monitor under the target window.
    pub screen: Option<ApplyScreen>,
    /// Frame tween for `animateWindowResizes` (`M6-2`); `None` writes the
    /// planned frames instantly.
    pub animator: Option<&'a mut animation::ResizeAnimator>,
}

impl<'a> ApplyContext<'a> {
    /// Creates a context targeting the window's current monitor.
    pub fn new(
        records: &'a mut WindowRecords,
        resolver: &'a BindingLinkResolver,
        settings: &'a Settings,
    ) -> Self {
        Self {
            records,
            resolver,
            settings,
            screen: None,
            animator: None,
        }
    }

    /// Sets the destination screen (chainable).
    pub fn with_screen(mut self, screen: ApplyScreen) -> Self {
        self.screen = Some(screen);
        self
    }

    /// Attaches the frame animator (`animateWindowResizes`, `M6-2`); without
    /// one every resize is written instantly.
    pub fn with_animator(mut self, animator: &'a mut animation::ResizeAnimator) -> Self {
        self.animator = Some(animator);
        self
    }

    /// Applies `action` to `target` without a parent cycle action.
    pub fn apply(&mut self, target: WinWindow, action: &WindowAction) -> Result<ApplyReport> {
        self.apply_with_parent(target, action, None)
    }

    /// Applies `action` to `target`; `parent` is the cycle action the step belongs
    /// to (docs/04 §3.7).
    pub fn apply_with_parent(
        &mut self,
        target: WinWindow,
        action: &WindowAction,
        parent: Option<&WindowAction>,
    ) -> Result<ApplyReport> {
        let action = self.resolver.resolving_cycle(action);
        let direction = action.direction;
        let id = target.id();

        if let Some(quick) = actions::quick_action_of(direction) {
            return self.apply_quick_action(target, &action, quick);
        }
        if !direction.has_target_frame() {
            let frame = visible_frame(target.hwnd).ok();
            tracing::debug!(
                "apply: {} has no target frame; nothing to resize (window {:#x})",
                direction.raw(),
                target.hwnd.0 as usize
            );
            return Ok(simple_report(
                id,
                direction,
                ApplyPath::NoOp,
                None,
                frame,
                0,
            ));
        }

        let screen = self
            .screen
            .unwrap_or_else(|| ApplyScreen::for_window(&target));
        let bounds = screen.work_area;
        let padding = configured_padding_for(self.settings, &screen);

        // docs/04 §6.11 step 12 + §13 item 3: leave fullscreen and restore
        // maximized/minimized windows before reading the frame.
        restore_for_resize(&target, &action)?;
        let props = target.props();

        if should_use_native_maximize(&action, &padding) {
            return self.apply_native_maximize(target, &action, props, bounds, padding);
        }

        let record = self.records.resolved(id);
        let target_frame = self.target_frame_for(
            &target, id, props, record, &screen, padding, &action, parent,
        )?;

        // docs/04 §6.11 steps 6-8: record the initial frame, then the action
        // before the resize when it is replayable (or after, for final-frame actions).
        self.records.record_first_if_needed(id, props.frame);
        let store_as_final = WindowRecords::should_store_as_final_frame(&action);
        if !store_as_final {
            self.records
                .record(id, props.frame, &action, bounds, &padding);
        }

        // docs/04 §6.11 step 10: focusWindowOnResize.
        if self.settings.focus_window_on_resize
            && let Err(error) = target.focus()
        {
            actions::log_window_error(&target, Some(&action), &error);
        }

        // `moveCursorWithWindow` (docs/04 §6.11 step 11) is not available:
        // loop-win exposes no cursor warp API.

        let padded_bounds = padding.apply_to_bounds(bounds);
        let will_change_screens = monitor_from_window(target.hwnd)
            .map(|monitor| monitor.id)
            .is_some_and(|current| current != screen.id);

        let plan = plan_frame_write(
            props.frame,
            target_frame,
            padded_bounds,
            will_change_screens,
            props.is_resizable,
        );
        // M6-2: with `animateWindowResizes` (and system animations) the plan
        // runs as a tween stepped by the coordinator; without an animator, or
        // with the switch off, the frames are written instantly.
        let outcome = match write_plan(
            &target,
            &plan,
            padded_bounds,
            will_change_screens,
            self.animator.take(),
            self.settings,
        ) {
            Ok(outcome) => outcome,
            Err(error) => {
                actions::log_window_error(&target, Some(&action), &error);
                return Err(error);
            }
        };
        let final_frame = outcome.final_frame;

        // docs/04 §6.11 steps 14-15: undo pops the stack; final-frame actions
        // store the frame they actually produced.
        if direction == WindowDirection::Undo {
            self.records.remove_last(id);
        } else if store_as_final {
            self.records
                .record(id, final_frame, &action, bounds, &padding);
        }
        // The local ResizeContext is rebuilt for the next action, so
        // `ctx.last_applied_frame` / `ctx.resolved_props` need no carry-over;
        // the resolved record is re-read on demand by the next apply.

        // docs/04 §6.11 step 16: StashManager.onWindowResized — placeholder until M4-1.
        tracing::debug!(
            target: "loop_app::stash",
            "on_window_resized placeholder (M4-1): action={} window={:#x} screen={} frame=({:.0},{:.0},{:.0},{:.0})",
            direction.raw(),
            target.hwnd.0 as usize,
            screen.id,
            final_frame.origin.x,
            final_frame.origin.y,
            final_frame.size.width,
            final_frame.size.height
        );

        Ok(ApplyReport {
            window_id: Some(id),
            direction,
            path: if direction == WindowDirection::Undo {
                ApplyPath::Undo
            } else {
                ApplyPath::Resize
            },
            target_frame: Some(target_frame),
            final_frame: Some(final_frame),
            attempts: outcome.attempts,
            size_constrained: outcome.size_constrained,
            matched_target: outcome.matched_target,
            retry_after: outcome.retry_after,
        })
    }

    /// Applies `action` against an explicit destination screen.
    pub fn apply_on_screen(
        &mut self,
        target: WinWindow,
        action: &WindowAction,
        screen: ApplyScreen,
    ) -> Result<ApplyReport> {
        let previous = self.screen.replace(screen);
        let result = self.apply_with_parent(target, action, None);
        self.screen = previous;
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn target_frame_for(
        &self,
        target: &WinWindow,
        id: WindowId,
        props: ResolvedProps,
        record: ResolvedRecord,
        screen: &ApplyScreen,
        padding: PaddingConfiguration,
        action: &WindowAction,
        parent: Option<&WindowAction>,
    ) -> Result<Rect> {
        let other_window_frames = if action.direction == WindowDirection::FillAvailableSpace {
            other_window_frames(target)
        } else {
            Vec::new()
        };
        compute_padded_target_frame(&TargetFrameInput {
            window: Some(id),
            props,
            record,
            screen: *screen,
            padding,
            action,
            parent,
            size_increment: self.settings.size_increment,
            preview_padding: self.settings.preview_padding,
            main_screen_frame: primary_monitor().work_area,
            other_window_frames,
        })
    }

    fn apply_native_maximize(
        &mut self,
        target: WinWindow,
        action: &WindowAction,
        props: ResolvedProps,
        bounds: Rect,
        padding: PaddingConfiguration,
    ) -> Result<ApplyReport> {
        let id = target.id();
        // An animated tween from an earlier resize must not overwrite the
        // native maximize (`M6-2`).
        if let Some(animator) = self.animator.take() {
            animator.cancel();
        }
        self.records.record_first_if_needed(id, props.frame);
        let store_as_final = WindowRecords::should_store_as_final_frame(action);
        if !store_as_final {
            self.records
                .record(id, props.frame, action, bounds, &padding);
        }
        if let Err(error) = target.maximize() {
            actions::log_window_error(&target, Some(action), &error);
            return Err(error);
        }
        let final_frame = visible_frame(target.hwnd).unwrap_or(props.frame);
        if store_as_final {
            self.records
                .record(id, final_frame, action, bounds, &padding);
        }
        tracing::debug!(
            "maximize: native SW_MAXIMIZE for window {:#x} (padding all zero, docs/09 U-05)",
            target.hwnd.0 as usize
        );
        Ok(ApplyReport {
            window_id: Some(id),
            direction: action.direction,
            path: ApplyPath::NativeMaximize,
            target_frame: Some(padding.apply_to_bounds(bounds)),
            final_frame: Some(final_frame),
            attempts: 1,
            size_constrained: false,
            matched_target: true,
            retry_after: None,
        })
    }

    fn apply_quick_action(
        &mut self,
        target: WinWindow,
        action: &WindowAction,
        quick: actions::QuickAction,
    ) -> Result<ApplyReport> {
        let id = target.id();
        let before = visible_frame(target.hwnd).ok();
        if let Err(error) = actions::run_quick_action(quick, target) {
            actions::log_window_error(&target, Some(action), &error);
            return Err(error);
        }
        let after = visible_frame(target.hwnd).ok().or(before);
        Ok(simple_report(
            id,
            action.direction,
            ApplyPath::QuickAction,
            None,
            after,
            0,
        ))
    }
}

/// Free-function entry: applies `action` to `target` against the window's
/// current monitor (docs/07 M3-6).
pub fn apply_action(
    target: WinWindow,
    action: &WindowAction,
    records: &mut WindowRecords,
    resolver: &BindingLinkResolver,
    settings: &Settings,
) -> Result<ApplyReport> {
    let mut context = ApplyContext::new(records, resolver, settings);
    context.apply(target, action)
}

/// [`apply_action`] with a frame animator (`animateWindowResizes`, `M6-2`).
///
/// When [`animation::should_animate_window_resizes`] is true the resize runs
/// as a tween started on `animator`: the first frame is written here and the
/// coordinator steps the rest with `DaemonMsg::AnimationTick`. Otherwise the
/// frames are written instantly, exactly like [`apply_action`].
pub fn apply_action_animated(
    target: WinWindow,
    action: &WindowAction,
    records: &mut WindowRecords,
    resolver: &BindingLinkResolver,
    settings: &Settings,
    animator: &mut animation::ResizeAnimator,
) -> Result<ApplyReport> {
    let mut context = ApplyContext::new(records, resolver, settings).with_animator(animator);
    context.apply(target, action)
}

/// Free-function entry against an explicit destination screen (used by the
/// coordinator after resolving a screen-switch action).
pub fn apply_action_on_screen(
    target: WinWindow,
    action: &WindowAction,
    screen: ApplyScreen,
    records: &mut WindowRecords,
    resolver: &BindingLinkResolver,
    settings: &Settings,
) -> Result<ApplyReport> {
    let mut context = ApplyContext::new(records, resolver, settings);
    context.apply_on_screen(target, action, screen)
}

fn simple_report(
    window_id: WindowId,
    direction: WindowDirection,
    path: ApplyPath,
    target_frame: Option<Rect>,
    final_frame: Option<Rect>,
    attempts: u8,
) -> ApplyReport {
    ApplyReport {
        window_id: Some(window_id),
        direction,
        path,
        target_frame,
        final_frame,
        attempts,
        size_constrained: false,
        matched_target: true,
        retry_after: None,
    }
}

/// Leaves Loop's borderless fullscreen and restores maximized/minimized windows
/// before a resize (docs/04 §13 item 3, §6.11 step 12, docs/09 U-06).
fn restore_for_resize(target: &WinWindow, action: &WindowAction) -> Result<()> {
    if is_borderless_fullscreen(target.hwnd) {
        if let Err(error) = target.toggle_fullscreen_borderless() {
            actions::log_window_error(target, Some(action), &error);
            if clear_fullscreen_state(target.hwnd) {
                tracing::warn!(
                    hwnd = format_args!("{:#x}", target.hwnd.0 as usize),
                    "fullscreen: dropped stale borderless state after a failed restore"
                );
            }
        } else {
            tracing::debug!(
                "fullscreen: left borderless fullscreen before resizing {:#x}",
                target.hwnd.0 as usize
            );
        }
    }
    if target.is_maximized() || target.is_minimized() {
        if let Err(error) = target.restore() {
            actions::log_window_error(target, Some(action), &error);
            return Err(error);
        }
        tracing::debug!(
            "restored maximized/minimized window {:#x} before resizing",
            target.hwnd.0 as usize
        );
    }
    Ok(())
}

/// Visible frames of the other top-level windows (`fillAvailableSpace` obstacles,
/// docs/04 §4.14).
fn other_window_frames(target: &WinWindow) -> Vec<Rect> {
    list_top_level_windows()
        .into_iter()
        .filter(|window| window.hwnd != target.hwnd)
        .filter(|window| !window.is_own_window() && window.is_visible() && !window.is_minimized())
        .filter_map(|window| visible_frame(window.hwnd).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::action::CycleStep;
    use loop_core::direction::WindowDirection;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn screen() -> ApplyScreen {
        ApplyScreen {
            id: 1,
            frame: rect(0.0, 0.0, 1920.0, 1080.0),
            work_area: rect(0.0, 0.0, 1920.0, 1080.0),
            diagonal_inches: None,
        }
    }

    fn resizable(frame: Rect) -> ResolvedProps {
        ResolvedProps {
            frame,
            is_resizable: true,
            is_fullscreen: false,
        }
    }

    fn input<'a>(
        action: &'a WindowAction,
        props: ResolvedProps,
        padding: PaddingConfiguration,
    ) -> TargetFrameInput<'a> {
        TargetFrameInput {
            window: Some(7),
            props,
            record: ResolvedRecord::default(),
            screen: screen(),
            padding,
            action,
            parent: None,
            size_increment: 20.0,
            preview_padding: 10.0,
            main_screen_frame: screen().work_area,
            other_window_frames: Vec::new(),
        }
    }

    fn target_for(action: WindowDirection, frame: Rect, padding: PaddingConfiguration) -> Rect {
        let action = WindowAction::new(action);
        let input = input(&action, resizable(frame), padding);
        compute_padded_target_frame(&input).expect("target frame")
    }

    fn padded_padding() -> PaddingConfiguration {
        PaddingConfiguration {
            window: 10.0,
            external_bar: 0.0,
            top: 8.0,
            bottom: 8.0,
            right: 8.0,
            left: 8.0,
            configure_screen_padding: false,
        }
    }

    #[test]
    fn native_maximize_needs_zero_padding() {
        let maximize = WindowAction::new(WindowDirection::Maximize);
        assert!(should_use_native_maximize(
            &maximize,
            &PaddingConfiguration::ZERO
        ));
        assert!(!should_use_native_maximize(&maximize, &padded_padding()));

        // `enablePadding == false` yields zero padding even with a configured value.
        let disabled = Settings {
            enable_padding: false,
            padding: padded_padding(),
            ..Settings::default()
        };
        let padding = configured_padding_for(&disabled, &screen());
        assert!(padding.is_zero());
        assert!(should_use_native_maximize(&maximize, &padding));

        let enabled = Settings {
            enable_padding: true,
            padding: padded_padding(),
            ..Settings::default()
        };
        let padding = configured_padding_for(&enabled, &screen());
        assert!(!padding.is_zero());
        assert!(!should_use_native_maximize(&maximize, &padding));

        // Other directions never take the native-maximize path.
        for direction in [
            WindowDirection::Fullscreen,
            WindowDirection::AlmostMaximize,
            WindowDirection::MaximizeHeight,
            WindowDirection::LeftHalf,
            WindowDirection::FillAvailableSpace,
        ] {
            let action = WindowAction::new(direction);
            assert!(!should_use_native_maximize(
                &action,
                &PaddingConfiguration::ZERO
            ));
        }
    }

    #[test]
    fn target_frame_half_and_quarters() {
        let current = rect(100.0, 100.0, 400.0, 300.0);
        let zero = PaddingConfiguration::ZERO;
        assert_eq!(
            target_for(WindowDirection::LeftHalf, current, zero),
            rect(0.0, 0.0, 960.0, 1080.0)
        );
        assert_eq!(
            target_for(WindowDirection::RightHalf, current, zero),
            rect(960.0, 0.0, 960.0, 1080.0)
        );
        assert_eq!(
            target_for(WindowDirection::TopHalf, current, zero),
            rect(0.0, 0.0, 1920.0, 540.0)
        );
        assert_eq!(
            target_for(WindowDirection::BottomHalf, current, zero),
            rect(0.0, 540.0, 1920.0, 540.0)
        );
        assert_eq!(
            target_for(WindowDirection::TopLeftQuarter, current, zero),
            rect(0.0, 0.0, 960.0, 540.0)
        );
        assert_eq!(
            target_for(WindowDirection::TopRightQuarter, current, zero),
            rect(960.0, 0.0, 960.0, 540.0)
        );
        assert_eq!(
            target_for(WindowDirection::BottomRightQuarter, current, zero),
            rect(960.0, 540.0, 960.0, 540.0)
        );
        assert_eq!(
            target_for(WindowDirection::BottomLeftQuarter, current, zero),
            rect(0.0, 540.0, 960.0, 540.0)
        );
        assert_eq!(
            target_for(WindowDirection::Maximize, current, zero),
            rect(0.0, 0.0, 1920.0, 1080.0)
        );
    }

    #[test]
    fn target_frame_applies_outer_and_inner_padding() {
        let current = rect(100.0, 100.0, 400.0, 300.0);
        let padding = padded_padding();
        // padded bounds = (8, 8, 1904, 1064); LeftHalf raw = (8, 8, 952, 1064);
        // the trailing edge does not touch the bounds -> inner padding keeps 5px.
        assert_eq!(
            target_for(WindowDirection::LeftHalf, current, padding),
            rect(8.0, 8.0, 947.0, 1064.0)
        );
        // Maximize fills the padded bounds; every edge touches the bounds, so
        // no inner window padding applies.
        assert_eq!(
            target_for(WindowDirection::Maximize, current, padding),
            rect(8.0, 8.0, 1904.0, 1064.0)
        );
    }

    #[test]
    fn center_keeps_the_window_size() {
        let current = rect(100.0, 100.0, 400.0, 300.0);
        assert_eq!(
            target_for(WindowDirection::Center, current, PaddingConfiguration::ZERO),
            rect(760.0, 390.0, 400.0, 300.0)
        );
    }

    #[test]
    fn undo_without_a_record_keeps_the_current_frame() {
        let current = rect(120.0, 140.0, 500.0, 400.0);
        assert_eq!(
            target_for(WindowDirection::Undo, current, PaddingConfiguration::ZERO),
            current
        );
    }

    #[test]
    fn empty_target_frame_is_rejected() {
        let undo = WindowAction::new(WindowDirection::Undo);
        let input = input(&undo, resizable(Rect::ZERO), PaddingConfiguration::ZERO);
        let error = compute_padded_target_frame(&input).expect_err("empty frame must fail");
        assert!(error.to_string().contains("empty target frame"));
    }

    #[test]
    fn initial_frame_replays_the_recorded_initial_frame() {
        let current = rect(300.0, 200.0, 400.0, 300.0);
        let initial = rect(50.0, 60.0, 700.0, 500.0);
        let action = WindowAction::new(WindowDirection::InitialFrame);
        let mut input = input(&action, resizable(current), PaddingConfiguration::ZERO);
        input.record = ResolvedRecord {
            initial_frame: Some(initial),
            last_action: None,
            current_action: None,
        };
        let target = compute_padded_target_frame(&input).expect("initial frame");
        assert_eq!(target, initial);
    }

    #[test]
    fn size_first_plan_vectors() {
        let bounds = rect(0.0, 0.0, 1000.0, 1000.0);
        // Size differs and both orders overflow the bounds equally -> size first.
        let current = rect(0.0, 0.0, 400.0, 300.0);
        let target = rect(500.0, 0.0, 500.0, 1000.0);
        let plan = plan_frame_write(current, target, bounds, false, true);
        assert!(plan.size_first);
        assert_eq!(plan.intermediate, Some(rect(0.0, 0.0, 500.0, 1000.0)));
        assert_eq!(plan.target, target);
        assert!(!plan.unchanged);

        // Same size -> move first; the intermediate equals the target -> one write.
        let current = rect(100.0, 100.0, 400.0, 300.0);
        let target = rect(760.0, 390.0, 400.0, 300.0);
        let plan = plan_frame_write(current, target, rect(0.0, 0.0, 1920.0, 1080.0), false, true);
        assert!(!plan.size_first);
        assert_eq!(plan.intermediate, None);
        assert_eq!(plan.target, target);

        // Cross-screen always sizes first.
        let plan = plan_frame_write(current, target, rect(0.0, 0.0, 1920.0, 1080.0), true, true);
        assert!(plan.size_first);

        // Current frame already equals the target -> nothing to write.
        let plan = plan_frame_write(target, target, bounds, false, true);
        assert!(plan.unchanged);
        assert_eq!(plan.intermediate, None);
    }

    #[test]
    fn non_resizable_windows_only_move() {
        let bounds = rect(0.0, 0.0, 1000.0, 1000.0);
        let current = rect(100.0, 100.0, 400.0, 300.0);
        let target = rect(500.0, 200.0, 400.0, 300.0);
        let plan = plan_frame_write(current, target, bounds, false, false);
        assert_eq!(plan.intermediate, None);
        assert_eq!(plan.target, target);
        assert!(!plan.unchanged);
    }

    #[test]
    fn constrained_frame_anchors_the_accepted_size() {
        let bounds = rect(0.0, 0.0, 1920.0, 1080.0);
        // Right half target: edges touching the bounds are RIGHT, TOP and BOTTOM.
        let target = rect(960.0, 0.0, 960.0, 1080.0);
        let actual = rect(960.0, 0.0, 700.0, 1000.0);
        let corrected = constrained_frame(actual, target, bounds);
        // Anchored to the right edge and vertically centered (TOP & BOTTOM).
        assert_eq!(corrected, rect(1220.0, 40.0, 700.0, 1000.0));
        assert!(!match_target(actual, target));
        // A frame within 2px counts as matching.
        assert!(match_target(rect(961.0, 1.0, 959.0, 1079.0), target));
    }

    #[test]
    fn cycle_steps_are_exposed() {
        let mut cycle = WindowAction::new(WindowDirection::Cycle);
        cycle.cycle = Some(vec![
            CycleStep::from_action(WindowAction::new(WindowDirection::TopHalf)),
            CycleStep::from_action(WindowAction::new(WindowDirection::TopThird)),
            CycleStep::from_action(WindowAction::new(WindowDirection::TopTwoThirds)),
        ]);
        let steps = cycle_step_actions(&cycle);
        let directions: Vec<WindowDirection> = steps.iter().map(|step| step.direction).collect();
        assert_eq!(
            directions,
            vec![
                WindowDirection::TopHalf,
                WindowDirection::TopThird,
                WindowDirection::TopTwoThirds
            ]
        );
        // Non-cycle actions have no steps.
        assert!(cycle_step_actions(&WindowAction::new(WindowDirection::LeftHalf)).is_empty());
    }

    #[test]
    fn cycle_steps_resolve_linked_steps() {
        let settings = Settings::default();
        let resolver = settings.link_resolver();
        let cycle_action = settings
            .keybinds
            .iter()
            .find(|keybind| keybind.config_id.as_deref() == Some("top-cycle"))
            .and_then(|keybind| keybind.resolved_action(&resolver))
            .expect("top-cycle keybind");
        let steps = cycle_step_actions_resolved(&resolver, &cycle_action);
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].direction, WindowDirection::TopHalf);
    }

    #[test]
    fn screen_diagonal_inches_uses_the_effective_dpi() {
        let monitor = MonitorInfo {
            id: 1,
            name: "\\\\.\\DISPLAY1".to_string(),
            frame: rect(0.0, 0.0, 1920.0, 1080.0),
            work_area: rect(0.0, 0.0, 1920.0, 1040.0),
            is_main: true,
            dpi: 96,
        };
        let diagonal = screen_diagonal_inches(&monitor).expect("diagonal");
        assert!((diagonal - 22.947).abs() < 0.01, "diagonal was {diagonal}");
        let apply_screen = ApplyScreen::from_monitor(&monitor);
        assert_eq!(apply_screen.work_area, monitor.work_area);
        assert_eq!(apply_screen.id, monitor.id);
    }

    #[test]
    fn padding_threshold_respects_the_minimum_screen_size() {
        let settings = Settings {
            enable_padding: true,
            padding: padded_padding(),
            padding_minimum_screen_size: 30.0,
            ..Settings::default()
        };
        let mut apply_screen = screen();
        apply_screen.diagonal_inches = Some(22.95);
        assert!(configured_padding_for(&settings, &apply_screen).is_zero());
        apply_screen.diagonal_inches = Some(31.0);
        assert_eq!(
            configured_padding_for(&settings, &apply_screen),
            padded_padding()
        );
        // Unknown diagonal skips the threshold (source: `screen == nil`).
        apply_screen.diagonal_inches = None;
        assert_eq!(
            configured_padding_for(&settings, &apply_screen),
            padded_padding()
        );
    }

    #[test]
    fn resize_animation_plan_needs_the_switch_and_a_frame_change() {
        let bounds = rect(0.0, 0.0, 1920.0, 1080.0);
        let current = rect(100.0, 100.0, 800.0, 600.0);
        let target = rect(0.0, 0.0, 960.0, 1080.0);
        let plan = plan_frame_write(current, target, bounds, false, true);
        let now = Instant::now();

        // Switch on: the plan becomes a tween from the current to the target
        // frame (`M6-2`).
        let tween = plan_resize_animation(&plan, true, now).expect("tween");
        assert_eq!(tween.from(), current);
        assert_eq!(tween.to(), target);
        assert_eq!(tween.start(), now);
        assert_eq!(tween.duration(), animation::tween_duration(current, target));
        assert!(tween.duration() >= animation::MIN_DURATION);
        assert!(tween.duration() <= animation::MAX_DURATION);

        // `animateWindowResizes` off (or system animations off): instant write.
        assert!(plan_resize_animation(&plan, false, now).is_none());

        // Nothing to animate when the frame does not change.
        let unchanged = plan_frame_write(current, current, bounds, false, true);
        assert!(unchanged.unchanged);
        assert!(plan_resize_animation(&unchanged, true, now).is_none());

        // Non-resizable windows only move: the tween still interpolates.
        let moved = plan_frame_write(
            current,
            rect(760.0, 390.0, 800.0, 600.0),
            bounds,
            false,
            false,
        );
        let tween = plan_resize_animation(&moved, true, now).expect("tween");
        assert_eq!(tween.to().size, current.size);
    }

    #[test]
    fn resize_animation_follows_the_settings_and_system_switch() {
        // The animator carries the `SPI_GETCLIENTAREAANIMATION` flag; the frame
        // engine only animates when both switches are on.
        let animator_on = animation::ResizeAnimator::new(true);
        let animator_off = animation::ResizeAnimator::new(false);
        let settings_off = Settings::default();
        let settings_on = Settings {
            animate_window_resizes: true,
            ..Settings::default()
        };
        assert!(!animation::should_animate_window_resizes(
            &settings_off,
            animator_on.system_animations()
        ));
        assert!(animation::should_animate_window_resizes(
            &settings_on,
            animator_on.system_animations()
        ));
        assert!(!animation::should_animate_window_resizes(
            &settings_on,
            animator_off.system_animations()
        ));
    }
}
