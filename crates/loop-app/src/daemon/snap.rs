//! Drag snapping: dragging a window to a screen edge snaps it (`docs/05` §6,
//! `docs/07` M5-3, `docs/09` M5-3).
//!
//! # Scope
//!
//! * [`SnapState`] is the Win32-free state machine of `WindowDragManager`
//!   (`docs/05` §6.1): `MoveSizeStart` starts a drag, every mouse move during
//!   the drag feeds [`SnapState::on_drag`] and `MoveSizeEnd` commits through
//!   [`SnapState::end_drag`];
//! * [`next_snap_direction`] is `processSnapAction` around
//!   `loop_core::snap::get_snap_direction` (the `ignoredFrame` construction and
//!   the "inside the ignored frame → no action" rule);
//! * [`preview_frame`] resolves the padded target frame of the selected action
//!   for the preview (`docs/05` §8.3);
//! * [`restore_initial_size_frame`] is `restoreInitialWindowSize`
//!   (`restoreWindowFrameOnDrag`, `docs/05` §6.1).
//!
//! # Windows specifics
//!
//! * `topInset = snapThreshold` (`docs/05` §12 decision 14): Windows has no
//!   menu bar, so the top edge keeps only the snap threshold inset and its
//!   central 20–80 % still produces `Maximize` ([`process_top_snap`] of
//!   `loop_core::snap`).
//! * Coordinates are desktop physical pixels with the origin at the top-left
//!   and `y` growing downward (`docs/05` §12 decision 16); multi-monitor
//!   negative coordinates take part in the comparisons unchanged.
//! * `snapThreshold` is used as a physical pixel count, without DPI scaling
//!   (`docs/05` §12 decision 15).
//!
//! # Testability
//!
//! Nothing here calls Win32: the coordinator writes the frames and sends the
//! overlay messages for the returned [`SnapEffect`]s, so the whole state
//! machine is unit-tested without real windows.

use loop_core::action::WindowAction;
use loop_core::config::Settings;
use loop_core::direction::WindowDirection;
use loop_core::frame::ResizeContext;
use loop_core::geom::{Point, Rect};
use loop_core::padding::PaddingConfiguration;
use loop_core::records::ResolvedRecord;
use loop_core::snap::get_snap_direction;
use loop_core::{ResolvedProps, ScreenId, WindowId};
use loop_win::WinWindow;

/// `snapThreshold` default (`docs/05` §6.1): 2 physical pixels.
pub const DEFAULT_SNAP_THRESHOLD: f64 = 2.0;
/// Tolerance of the `approximatelyEqual` corner comparisons of
/// `hasWindowResized` / `hasWindowMoved`.
pub const FRAME_EPSILON: f64 = 0.5;

/// The settings that drive drag snapping (`docs/05` §6.1).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SnapConfig {
    /// `windowSnapping`: dragging a window to a screen edge snaps it.
    pub window_snapping: bool,
    /// `restoreWindowFrameOnDrag`: a resized window gets its initial size back
    /// while it is dragged.
    pub restore_window_frame_on_drag: bool,
    /// `snapThreshold` in physical pixels.
    pub snap_threshold: f64,
    /// `!Defaults.stashManagerStashedWindows.isEmpty`: the drag monitor also
    /// runs for the stash hover triggers of `docs/04` §11.7.
    pub has_stashed_windows: bool,
}

impl SnapConfig {
    /// Builds the configuration.
    pub fn new(
        window_snapping: bool,
        restore_window_frame_on_drag: bool,
        snap_threshold: f64,
        has_stashed_windows: bool,
    ) -> Self {
        Self {
            window_snapping,
            restore_window_frame_on_drag,
            snap_threshold,
            has_stashed_windows,
        }
    }

    /// Reads the configuration from `settings`.
    pub fn from_settings(settings: &Settings, has_stashed_windows: bool) -> Self {
        Self::new(
            settings.window_snapping,
            settings.restore_window_frame_on_drag,
            settings.snap_threshold,
            has_stashed_windows,
        )
    }

    /// `shouldMonitorDragActions` (`docs/05` §6.1): the drag listeners are only
    /// installed when snapping, the initial size restore or a stashed window
    /// needs them. With every switch off the whole feature is a no-op.
    pub fn should_monitor(&self) -> bool {
        self.window_snapping || self.restore_window_frame_on_drag || self.has_stashed_windows
    }

    /// `snapThreshold` clamped to a usable value (a non-finite or negative
    /// setting falls back to [`DEFAULT_SNAP_THRESHOLD`]).
    pub fn inset(&self) -> f64 {
        if self.snap_threshold.is_finite() {
            self.snap_threshold.max(0.0)
        } else {
            DEFAULT_SNAP_THRESHOLD
        }
    }
}

/// The screen geometry the snap math needs (`NSScreen` of `docs/05` §6.1).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SnapScreen {
    /// `HMONITOR` value used as `loop_core::ScreenId`.
    pub id: ScreenId,
    /// Full monitor rectangle (`screen.frame` in the y-down space).
    pub frame: Rect,
    /// Work area excluding the taskbar (`ResizeContext::bounds`).
    pub work_area: Rect,
}

/// The corners of `frame` in the order used by `hasWindowResized` /
/// `hasWindowMoved`.
fn corners(frame: Rect) -> [Point; 4] {
    [
        Point::new(frame.min_x(), frame.min_y()),
        Point::new(frame.max_x(), frame.min_y()),
        Point::new(frame.min_x(), frame.max_y()),
        Point::new(frame.max_x(), frame.max_y()),
    ]
}

fn close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= FRAME_EPSILON && (a.y - b.y).abs() <= FRAME_EPSILON
}

/// `hasWindowResized` (`docs/05` §6.1): at least one corner changed.
pub fn has_window_resized(current: Rect, initial: Rect) -> bool {
    corners(current)
        .iter()
        .zip(corners(initial).iter())
        .any(|(a, b)| !close(*a, *b))
}

/// `hasWindowMoved` (`docs/05` §6.1): all four corners changed, i.e. the window
/// was translated without changing its size. Only a moved window snaps.
pub fn has_window_moved(current: Rect, initial: Rect) -> bool {
    corners(current)
        .iter()
        .zip(corners(initial).iter())
        .all(|(a, b)| !close(*a, *b))
}

/// `topInset` for Windows (`docs/05` §12 decision 14): there is no menu bar, so
/// the top inset is the snap threshold itself.
pub fn snap_top_inset(inset: f64) -> f64 {
    inset.max(0.0)
}

/// The `ignoredFrame` of `processSnapAction` (`docs/05` §6.1): `screen_frame`
/// inset by `inset` on the left, right and bottom and by `top_inset` on top.
pub fn ignored_frame(screen_frame: Rect, inset: f64, top_inset: f64) -> Rect {
    Rect::new(
        screen_frame.origin.x + inset,
        screen_frame.origin.y + top_inset,
        (screen_frame.size.width - inset * 2.0).max(0.0),
        (screen_frame.size.height - inset - top_inset).max(0.0),
    )
}

/// `processSnapAction` (`docs/05` §6.1): the snap direction for `mouse` on
/// `screen_frame`, given the direction selected so far.
///
/// Inside the `ignoredFrame` the selection is cleared ([`WindowDirection::NoAction`]);
/// outside it the zones come from `loop_core::snap::get_snap_direction`, which
/// needs `current` to step through the centre zones (`half → two thirds →
/// centre third`).
pub fn next_snap_direction(
    config: &SnapConfig,
    mouse: Point,
    current: WindowDirection,
    screen_frame: Rect,
) -> WindowDirection {
    let inset = config.inset();
    let ignored = ignored_frame(screen_frame, inset, snap_top_inset(inset));
    if ignored.contains(mouse) {
        return WindowDirection::NoAction;
    }
    get_snap_direction(mouse, current, screen_frame, ignored)
}

/// `restoreInitialWindowSize` (`docs/05` §6.1, `restoreWindowFrameOnDrag`):
/// the frame a resized window gets back while it is dragged.
///
/// 1. restore the initial size, keeping the current origin;
/// 2. push the window back inside the screen;
/// 3. keep the cursor inside the window: first hold the right edge (`maxX`),
///    then centre the window horizontally on the cursor.
///
/// Returns `None` when the window already has that frame (=nothing to write).
pub fn restore_initial_size_frame(
    current: Rect,
    initial: Rect,
    screen_frame: Rect,
    mouse: Point,
) -> Option<Rect> {
    // (1) restore the initial size.
    let mut frame = Rect::new(
        current.origin.x,
        current.origin.y,
        initial.size.width,
        initial.size.height,
    );
    // (2) push back inside the screen.
    frame = frame.push_inside(screen_frame);
    // (3) keep the cursor inside the window.
    if !frame.contains(mouse) {
        let mut adjusted = frame;
        adjusted.origin.x = current.max_x() - frame.size.width;
        frame = adjusted;
        if !frame.contains(mouse) {
            frame.origin.x = mouse.x - frame.size.width / 2.0;
        }
    }
    if close(frame.origin, current.origin)
        && (frame.size.width - current.size.width).abs() <= FRAME_EPSILON
        && (frame.size.height - current.size.height).abs() <= FRAME_EPSILON
    {
        None
    } else {
        Some(frame)
    }
}

/// One thing the coordinator has to do after a drag step.
#[derive(Clone, Debug, PartialEq)]
pub enum SnapEffect {
    /// `restoreInitialWindowSize`: write `frame` to the dragged window.
    RestoreSize {
        /// The dragged window.
        window: WinWindow,
        /// Frame to write.
        frame: Rect,
    },
    /// Show the snap preview (`previewController.open(context:)`,
    /// `docs/05` §6.1). The coordinator resolves the preview frame with
    /// [`preview_frame`] and sends `OverlayMsg::ShowPreview`.
    Preview {
        /// The dragged window.
        window: WinWindow,
        /// Screen the preview is computed on.
        screen: SnapScreen,
        /// The snapped action.
        action: WindowAction,
        /// Its direction.
        direction: WindowDirection,
    },
    /// Hide the snap preview (`previewController.close()`).
    ClosePreview,
    /// The drag manipulated the window: its records are erased and it leaves
    /// the stash (`StashManager.onWindowManipulated`, `docs/04` §11.9).
    Manipulated {
        /// The manipulated window.
        window: WindowId,
    },
}

/// The snapped action to apply when the drag ends.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapCommit {
    /// The dragged window.
    pub window: WinWindow,
    /// Screen the snap applies on (the monitor under the mouse, `docs/05`
    /// §6.1 `screenWithMouse`).
    pub screen: SnapScreen,
    /// The spaced action (`WindowAction::new(direction)`).
    pub action: WindowAction,
    /// Its direction.
    pub direction: WindowDirection,
}

/// The result of [`SnapState::end_drag`].
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SnapEnd {
    /// The snapped action to apply: `None` when snapping is off, the drag
    /// never left the ignored frame, or the window did not move.
    pub commit: Option<SnapCommit>,
    /// A preview was showing and must be hidden.
    pub close_preview: bool,
    /// `hasWindowMoved`: whether the window really moved during the drag.
    pub moved: bool,
}

/// One drag being monitored (`WindowDragManager.resizeContext`).
#[derive(Clone, Debug)]
struct Drag {
    window: WinWindow,
    initial_frame: Rect,
    direction: WindowDirection,
    action: Option<WindowAction>,
    screen: Option<SnapScreen>,
    previewing: bool,
    moved: bool,
}

/// The drag-snap state machine (Win32-free).
#[derive(Clone, Debug, Default)]
pub struct SnapState {
    drag: Option<Drag>,
}

impl SnapState {
    /// Creates an idle state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a `MoveSizeStart` drag is being monitored.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The window being dragged.
    pub fn window(&self) -> Option<WinWindow> {
        self.drag.as_ref().map(|drag| drag.window)
    }

    /// The initial frame captured at `MoveSizeStart`.
    pub fn initial_frame(&self) -> Option<Rect> {
        self.drag.as_ref().map(|drag| drag.initial_frame)
    }

    /// The snap direction selected so far (`NoAction` when none).
    pub fn direction(&self) -> WindowDirection {
        self.drag
            .as_ref()
            .map_or(WindowDirection::NoAction, |drag| drag.direction)
    }

    /// The action of the selected direction, when a preview is showing.
    pub fn action(&self) -> Option<&WindowAction> {
        self.drag.as_ref().and_then(|drag| drag.action.as_ref())
    }

    /// Whether a preview is showing.
    pub fn is_previewing(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.previewing)
    }

    /// `MoveSizeStart`: starts monitoring `window`, whose frame before the drag
    /// is `initial_frame`.
    ///
    /// Returns `false` — and monitors nothing — when every drag feature is off
    /// (`shouldMonitorDragActions`), which keeps the disabled switch a no-op.
    pub fn begin_drag(
        &mut self,
        config: &SnapConfig,
        window: WinWindow,
        initial_frame: Rect,
    ) -> bool {
        self.drag = None;
        if !config.should_monitor() {
            return false;
        }
        self.drag = Some(Drag {
            window,
            initial_frame,
            direction: WindowDirection::NoAction,
            action: None,
            screen: None,
            previewing: false,
            moved: false,
        });
        true
    }

    /// `leftMouseDragged` (`docs/05` §6.1): one drag frame.
    ///
    /// `current_frame` is the window's live frame and `screen` the monitor
    /// under the mouse. Only a moved window snaps: a window that was only
    /// resized never shows a preview, and with `restoreWindowFrameOnDrag` a
    /// resized-then-moved window gets its initial size back.
    ///
    /// Every resize/drag step also reports [`SnapEffect::Manipulated`] so the
    /// caller erases the window records and drops it from the stash
    /// (`docs/05` §6.1 step 3, `docs/04` §11.9 `onWindowManipulated`).
    pub fn on_drag(
        &mut self,
        config: &SnapConfig,
        mouse: Point,
        current_frame: Option<Rect>,
        screen: Option<SnapScreen>,
    ) -> Vec<SnapEffect> {
        let mut effects = Vec::new();
        let Some(drag) = self.drag.as_mut() else {
            return effects;
        };
        if !config.should_monitor() {
            return effects;
        }
        let Some(current) = current_frame else {
            return effects;
        };
        // Only an actual frame change is a drag: without it the source does
        // nothing at all (not even the records/stash cleanup).
        if !has_window_resized(current, drag.initial_frame) {
            return effects;
        }
        effects.push(SnapEffect::Manipulated {
            window: drag.window.id(),
        });
        if !has_window_moved(current, drag.initial_frame) {
            // Resizing only: never snapped (`docs/05` §6.1).
            return effects;
        }
        drag.moved = true;

        if config.restore_window_frame_on_drag
            && let Some(screen) = screen
            && let Some(frame) =
                restore_initial_size_frame(current, drag.initial_frame, screen.frame, mouse)
        {
            effects.push(SnapEffect::RestoreSize {
                window: drag.window,
                frame,
            });
        }

        if config.window_snapping
            && let Some(screen) = screen
        {
            let new_direction = next_snap_direction(config, mouse, drag.direction, screen.frame);
            if new_direction != drag.direction {
                drag.direction = new_direction;
                drag.screen = Some(screen);
                if new_direction.is_no_op() {
                    drag.action = None;
                    if std::mem::take(&mut drag.previewing) {
                        effects.push(SnapEffect::ClosePreview);
                    }
                } else {
                    let action = WindowAction::new(new_direction);
                    drag.action = Some(action.clone());
                    drag.previewing = true;
                    effects.push(SnapEffect::Preview {
                        window: drag.window,
                        screen,
                        action,
                        direction: new_direction,
                    });
                }
            }
        }
        effects
    }

    /// `leftMouseUp` / `MoveSizeEnd` (`docs/05` §6.1): closes the preview and
    /// returns the snapped action to apply.
    ///
    /// The commit requires `hasWindowMoved`: the window has to have really been
    /// dragged, either seen by [`SnapState::on_drag`] or by `final_frame`, the
    /// frame read at the end of the drag.
    pub fn end_drag(&mut self, config: &SnapConfig, final_frame: Option<Rect>) -> SnapEnd {
        let Some(drag) = self.drag.take() else {
            return SnapEnd::default();
        };
        let close_preview = drag.previewing;
        let moved = drag.moved
            || final_frame.is_some_and(|frame| has_window_moved(frame, drag.initial_frame));
        if !config.window_snapping || !moved || drag.direction.is_no_op() {
            return SnapEnd {
                commit: None,
                close_preview,
                moved,
            };
        }
        let commit = match (drag.screen, drag.action) {
            (Some(screen), Some(action)) => Some(SnapCommit {
                window: drag.window,
                screen,
                action,
                direction: drag.direction,
            }),
            _ => None,
        };
        SnapEnd {
            commit,
            close_preview,
            moved,
        }
    }

    /// Drops the drag state without committing (the window was destroyed, the
    /// hooks were restarted, or snapping was switched off mid-drag).
    /// Returns whether a preview has to be hidden.
    pub fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some_and(|drag| drag.previewing)
    }
}

/// Inputs of [`preview_frame`].
pub struct PreviewRequest<'a> {
    /// The dragged window.
    pub window: WindowId,
    /// Current window properties (`docs/05` §8.3 uses the window frame).
    pub props: ResolvedProps,
    /// Window record (`initial_frame` / `last_action`).
    pub record: ResolvedRecord,
    /// Screen the preview is computed on.
    pub screen_id: ScreenId,
    /// Work area of that screen (`ResizeContext::bounds`).
    pub screen_bounds: Rect,
    /// Padding configured for that screen.
    pub padding: PaddingConfiguration,
    /// The snapped action.
    pub action: &'a WindowAction,
    /// `sizeIncrement`.
    pub size_increment: f64,
    /// `previewPadding`.
    pub preview_padding: f64,
    /// Frame of the main screen (pixels preview path).
    pub main_screen_frame: Rect,
}

/// The padded target frame of the snapped action — the frame the preview shows
/// (`docs/05` §8.3: the preview draws `getTargetFrame().padded`).
pub fn preview_frame(request: &PreviewRequest<'_>) -> Rect {
    let mut action = request.action.clone();
    action.fill_defaults();
    let mut ctx = ResizeContext::new(
        Some(request.window),
        Some(request.props.frame),
        request.screen_bounds,
        request.padding,
        action,
        None,
        Point::default(),
    );
    ctx.set_screen(
        Some(request.screen_id),
        request.screen_bounds,
        request.padding,
    );
    ctx.size_increment = request.size_increment;
    ctx.preview_padding = request.preview_padding;
    ctx.set_main_screen_frame(request.main_screen_frame);
    ctx.refresh(Some(request.props), Some(request.record.clone()));
    ctx.get_target_frame().padded
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::action::CustomWindowActionAnchor;

    const WINDOW: u64 = 0x2000;

    /// SAFETY: tests never hand these handles to Win32; the value only has to
    /// be distinct per logical window.
    #[allow(clippy::missing_transmute_annotations)]
    fn fake_window(id: u64) -> WinWindow {
        // SAFETY: `WinWindow` wraps one pointer-sized `HWND`.
        WinWindow::new(unsafe { std::mem::transmute::<usize, _>(id as usize) })
    }

    fn screen() -> SnapScreen {
        SnapScreen {
            id: 1,
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            work_area: Rect::new(0.0, 0.0, 1920.0, 1040.0),
        }
    }

    fn snapping() -> SnapConfig {
        SnapConfig::new(true, false, 2.0, false)
    }

    fn drag_rect(x: f64, y: f64) -> Rect {
        Rect::new(x, y, 400.0, 300.0)
    }

    #[test]
    fn disabled_switch_is_a_no_op() {
        let mut state = SnapState::new();
        let off = SnapConfig::new(false, false, 2.0, false);
        assert!(!off.should_monitor());
        assert!(!state.begin_drag(&off, fake_window(WINDOW), drag_rect(100.0, 100.0)));
        assert!(!state.is_dragging());
        // Drag frames and the release do nothing at all.
        assert!(
            state
                .on_drag(
                    &off,
                    Point::new(1.0, 500.0),
                    Some(drag_rect(200.0, 100.0)),
                    Some(screen())
                )
                .is_empty()
        );
        assert_eq!(
            state.end_drag(&off, Some(drag_rect(200.0, 100.0))),
            SnapEnd::default()
        );
    }

    #[test]
    fn ignored_frame_uses_the_snap_threshold_on_every_side() {
        let frame = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let inset = 2.0;
        // docs/05 §12 decision 14: topInset = inset.
        let ignored = ignored_frame(frame, inset, snap_top_inset(inset));
        assert_eq!(ignored, Rect::new(2.0, 2.0, 1916.0, 1076.0));
        // A larger threshold leaves a larger dead zone on the left/bottom.
        let wide = ignored_frame(frame, 8.0, snap_top_inset(8.0));
        assert_eq!(wide, Rect::new(8.0, 8.0, 1904.0, 1064.0));
    }

    #[test]
    fn next_direction_selects_edges_and_clears_inside_the_ignored_frame() {
        let config = snapping();
        let frame = screen().frame;
        // Far left, middle: LeftHalf on a 16:9 screen (simple vertical axis).
        assert_eq!(
            next_snap_direction(
                &config,
                Point::new(1.0, 540.0),
                WindowDirection::NoAction,
                frame
            ),
            WindowDirection::LeftHalf
        );
        // Top-left corner.
        assert_eq!(
            next_snap_direction(
                &config,
                Point::new(1.0, 1.0),
                WindowDirection::NoAction,
                frame
            ),
            WindowDirection::TopLeftQuarter
        );
        // Top edge centre: maximize.
        assert_eq!(
            next_snap_direction(
                &config,
                Point::new(960.0, 1.0),
                WindowDirection::NoAction,
                frame
            ),
            WindowDirection::Maximize
        );
        // Right edge.
        assert_eq!(
            next_snap_direction(
                &config,
                Point::new(1919.0, 540.0),
                WindowDirection::NoAction,
                frame
            ),
            WindowDirection::RightHalf
        );
        // Bottom edge.
        assert_eq!(
            next_snap_direction(
                &config,
                Point::new(960.0, 1079.0),
                WindowDirection::NoAction,
                frame
            ),
            WindowDirection::BottomHalf
        );
        // Inside the ignored frame the selection is cleared.
        assert_eq!(
            next_snap_direction(
                &config,
                Point::new(960.0, 540.0),
                WindowDirection::LeftHalf,
                frame
            ),
            WindowDirection::NoAction
        );
    }

    #[test]
    fn window_move_and_resize_detection() {
        let initial = drag_rect(100.0, 100.0);
        // Same frame: neither moved nor resized.
        assert!(!has_window_resized(initial, initial));
        assert!(!has_window_moved(initial, initial));
        // Pure translation: moved and "resized" (a corner changed).
        let moved = drag_rect(300.0, 100.0);
        assert!(has_window_resized(moved, initial));
        assert!(has_window_moved(moved, initial));
        // Pure resize: resized but not moved, so it never snaps.
        let resized = Rect::new(100.0, 100.0, 500.0, 300.0);
        assert!(has_window_resized(resized, initial));
        assert!(!has_window_moved(resized, initial));
    }

    #[test]
    fn dragging_to_the_left_edge_previews_and_commits_on_release() {
        let config = snapping();
        let mut state = SnapState::new();
        let window = fake_window(WINDOW);
        let initial = drag_rect(600.0, 400.0);
        assert!(state.begin_drag(&config, window, initial));
        assert!(state.is_dragging());

        // First drag frame: inside the ignored frame, only the manipulation.
        let effects = state.on_drag(
            &config,
            Point::new(960.0, 540.0),
            Some(drag_rect(590.0, 400.0)),
            Some(screen()),
        );
        assert_eq!(effects, vec![SnapEffect::Manipulated { window: WINDOW }]);
        assert!(!state.is_previewing());

        // Dragged to the left edge: the preview opens.
        let effects = state.on_drag(
            &config,
            Point::new(1.0, 540.0),
            Some(drag_rect(120.0, 400.0)),
            Some(screen()),
        );
        assert_eq!(effects.len(), 2);
        assert_eq!(effects[0], SnapEffect::Manipulated { window: WINDOW });
        match &effects[1] {
            SnapEffect::Preview {
                direction,
                action,
                screen: preview_screen,
                window: preview_window,
            } => {
                assert_eq!(*direction, WindowDirection::LeftHalf);
                assert_eq!(action.direction, WindowDirection::LeftHalf);
                assert_eq!(*preview_screen, screen());
                assert_eq!(*preview_window, window);
            }
            other => panic!("expected a preview, got {other:?}"),
        }
        assert!(state.is_previewing());
        assert_eq!(state.direction(), WindowDirection::LeftHalf);

        // The same direction again: no new preview.
        let effects = state.on_drag(
            &config,
            Point::new(1.0, 545.0),
            Some(drag_rect(110.0, 400.0)),
            Some(screen()),
        );
        assert_eq!(effects, vec![SnapEffect::Manipulated { window: WINDOW }]);

        // Release: the snapped action is committed.
        let end = state.end_drag(&config, Some(drag_rect(110.0, 400.0)));
        assert!(end.moved);
        assert!(end.close_preview);
        let commit = end.commit.unwrap_or_else(|| panic!("commit"));
        assert_eq!(commit.window, window);
        assert_eq!(commit.direction, WindowDirection::LeftHalf);
        assert_eq!(commit.action.direction, WindowDirection::LeftHalf);
        assert_eq!(commit.screen, screen());
        assert!(!state.is_dragging());
    }

    #[test]
    fn leaving_the_edge_hides_the_preview_again() {
        let config = snapping();
        let mut state = SnapState::new();
        assert!(state.begin_drag(&config, fake_window(WINDOW), drag_rect(600.0, 400.0)));
        state.on_drag(
            &config,
            Point::new(1.0, 540.0),
            Some(drag_rect(120.0, 400.0)),
            Some(screen()),
        );
        assert!(state.is_previewing());
        // Back to the middle of the screen (a distinct frame, so the drag loop
        // still sees a moved window): the preview closes.
        let effects = state.on_drag(
            &config,
            Point::new(960.0, 540.0),
            Some(drag_rect(620.0, 400.0)),
            Some(screen()),
        );
        assert!(effects.contains(&SnapEffect::ClosePreview));
        assert!(!state.is_previewing());
        assert_eq!(state.direction(), WindowDirection::NoAction);
        // Releasing without a direction commits nothing, although the window
        // did move during the drag.
        let end = state.end_drag(&config, None);
        assert!(end.commit.is_none());
        assert!(!end.close_preview);
        assert!(end.moved);
    }

    #[test]
    fn a_window_that_only_resized_is_never_snapped() {
        let config = snapping();
        let mut state = SnapState::new();
        assert!(state.begin_drag(&config, fake_window(WINDOW), drag_rect(600.0, 400.0)));
        // Resized (wider) with the mouse at the left edge.
        let effects = state.on_drag(
            &config,
            Point::new(1.0, 540.0),
            Some(Rect::new(600.0, 400.0, 500.0, 320.0)),
            Some(screen()),
        );
        assert_eq!(effects, vec![SnapEffect::Manipulated { window: WINDOW }]);
        assert!(!state.is_previewing());
        let end = state.end_drag(&config, None);
        assert!(end.commit.is_none());
        assert!(!end.moved);
    }

    #[test]
    fn release_without_a_moved_window_commits_nothing() {
        let config = snapping();
        let mut state = SnapState::new();
        let initial = drag_rect(600.0, 400.0);
        assert!(state.begin_drag(&config, fake_window(WINDOW), initial));
        // The window was dragged to the edge...
        state.on_drag(
            &config,
            Point::new(1.0, 540.0),
            Some(drag_rect(120.0, 400.0)),
            Some(screen()),
        );
        // ... and then put back where it started before the release.
        let end = state.end_drag(&config, Some(initial));
        assert!(end.commit.is_some(), "the drag loop saw the move");

        // Now the same without any drag frame at all.
        assert!(state.begin_drag(&config, fake_window(WINDOW), initial));
        let end = state.end_drag(&config, Some(initial));
        assert!(end.commit.is_none());
        assert!(!end.moved);
    }

    #[test]
    fn restore_window_frame_on_drag_gives_the_initial_size_back() {
        let config = SnapConfig::new(false, true, 2.0, false);
        let mut state = SnapState::new();
        let initial = drag_rect(600.0, 400.0);
        assert!(state.begin_drag(&config, fake_window(WINDOW), initial));
        // The window was resized (wider) and moved; snapThreshold off.
        let current = Rect::new(500.0, 420.0, 700.0, 380.0);
        let effects = state.on_drag(
            &config,
            Point::new(900.0, 500.0),
            Some(current),
            Some(screen()),
        );
        assert_eq!(effects.len(), 2, "manipulated + restored size: {effects:?}");
        assert_eq!(effects[0], SnapEffect::Manipulated { window: WINDOW });
        match &effects[1] {
            SnapEffect::RestoreSize { window, frame } => {
                assert_eq!(*window, fake_window(WINDOW));
                // Initial size restored, inside the screen (no clamping here).
                assert_eq!(frame.size, initial.size);
            }
            other => panic!("expected a size restore, got {other:?}"),
        }
        // Snapping is off, so nothing is ever previewed or committed.
        assert!(!state.is_previewing());
        let end = state.end_drag(&config, None);
        assert!(end.commit.is_none());
        assert!(end.moved);
    }

    #[test]
    fn restore_initial_size_keeps_the_cursor_inside_the_window() {
        let screen_frame = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let initial = drag_rect(100.0, 100.0);
        // The window is still resized (wider) while the cursor sits at its
        // right side: the right edge (maxX) is kept.
        let current = Rect::new(600.0, 400.0, 900.0, 300.0);
        let mouse = Point::new(1400.0, 500.0);
        let frame = restore_initial_size_frame(current, initial, screen_frame, mouse)
            .unwrap_or_else(|| panic!("frame"));
        assert_eq!(frame.size, initial.size);
        assert_eq!(frame.max_x(), current.max_x());
        assert!(frame.contains(mouse));

        // A cursor that is still far outside the window centres the window on
        // it horizontally.
        let frame = restore_initial_size_frame(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            initial,
            screen_frame,
            Point::new(1500.0, 50.0),
        )
        .unwrap_or_else(|| panic!("frame"));
        assert!((frame.mid_x() - 1500.0).abs() < 1e-9);

        // A window that already has the initial size needs no write.
        assert_eq!(
            restore_initial_size_frame(initial, initial, screen_frame, Point::new(150.0, 150.0)),
            None
        );
    }

    #[test]
    fn preview_frame_resolves_the_padded_target_frame() {
        let action = WindowAction::new(WindowDirection::LeftHalf);
        let props = ResolvedProps {
            frame: drag_rect(600.0, 400.0),
            is_resizable: true,
            is_fullscreen: false,
        };
        let request = PreviewRequest {
            window: WINDOW,
            props,
            record: ResolvedRecord::default(),
            screen_id: 1,
            screen_bounds: screen().work_area,
            padding: PaddingConfiguration::ZERO,
            action: &action,
            size_increment: 20.0,
            preview_padding: 10.0,
            main_screen_frame: screen().work_area,
        };
        assert_eq!(preview_frame(&request), Rect::new(0.0, 0.0, 960.0, 1040.0));
        // Padding shrinks the padded target frame.
        let padded = PaddingConfiguration {
            window: 0.0,
            external_bar: 0.0,
            top: 10.0,
            bottom: 10.0,
            left: 10.0,
            right: 10.0,
            configure_screen_padding: false,
        };
        let request = PreviewRequest {
            padding: padded,
            ..request
        };
        assert_eq!(
            preview_frame(&request),
            Rect::new(10.0, 10.0, 950.0, 1020.0)
        );
    }

    #[test]
    fn cancel_drag_hides_a_showing_preview_without_committing() {
        let config = snapping();
        let mut state = SnapState::new();
        assert!(state.begin_drag(&config, fake_window(WINDOW), drag_rect(600.0, 400.0)));
        state.on_drag(
            &config,
            Point::new(1.0, 540.0),
            Some(drag_rect(120.0, 400.0)),
            Some(screen()),
        );
        assert!(state.is_previewing());
        assert!(state.cancel_drag());
        assert!(!state.is_dragging());
        assert!(!state.cancel_drag());
        assert_eq!(state.end_drag(&config, None), SnapEnd::default());
    }

    #[test]
    fn a_stash_only_drag_monitors_without_snapping() {
        let config = SnapConfig::new(false, false, 2.0, true);
        assert!(config.should_monitor());
        let mut state = SnapState::new();
        assert!(state.begin_drag(&config, fake_window(WINDOW), drag_rect(600.0, 400.0)));
        let effects = state.on_drag(
            &config,
            Point::new(1.0, 540.0),
            Some(drag_rect(120.0, 400.0)),
            Some(screen()),
        );
        // Only the manipulation report: snapping is off.
        assert_eq!(effects, vec![SnapEffect::Manipulated { window: WINDOW }]);
        assert!(state.end_drag(&config, None).commit.is_none());
    }

    #[test]
    fn stash_actions_reach_the_snap_config() {
        // `SnapConfig::from_settings` reads the three drag switches.
        let settings = Settings {
            window_snapping: true,
            restore_window_frame_on_drag: true,
            snap_threshold: 6.0,
            ..Settings::default()
        };
        let config = SnapConfig::from_settings(&settings, false);
        assert!(config.window_snapping);
        assert!(config.restore_window_frame_on_drag);
        assert_eq!(config.inset(), 6.0);
        assert!(config.should_monitor());
        // A non-finite threshold falls back to the default.
        let config = SnapConfig::new(true, false, f64::NAN, false);
        assert_eq!(config.inset(), DEFAULT_SNAP_THRESHOLD);
        // A stash action is not a snap direction (`docs/04` §11.3 A owns it
        // through the stash manager), so it never reaches this module.
        let mut stash = WindowAction::new(WindowDirection::Stash);
        stash.anchor = Some(CustomWindowActionAnchor::Right);
        assert_eq!(
            loop_core::stash::stash_edge_of(&stash),
            Some(loop_core::direction::StashEdge::Right)
        );
    }
}
