//! Coordinator thread: session state machine (`M3-2`), screen switching
//! (`M3-5`), destroy cleanup (`M3-8`) and the daemon event loop.
//!
//! # Threading rules (`docs/02` §2)
//!
//! * Only the coordinator thread mutates state: **no `Arc<Mutex<State>>`**.
//! * Hook / winevent / tray / IPC / config-watcher threads only send
//!   [`DaemonMsg`] values; the coordinator reacts to them.
//! * The coordinator loop never sleeps. Deferred work goes through
//!   [`DaemonState::schedule`] (a min-heap drained with
//!   `recv_timeout(next_deadline)`).
//!
//! # Lane seams
//!
//! Batch B3 is built by four lanes. This file (L1) owns the state machine and
//! calls into the other lanes through small seams so it stays compilable while
//! they land:
//!
//! * [`TargetProvider`] — window/screen lookups (real impl: [`Win32TargetProvider`]).
//! * [`ActionApplier`] — applies an action to the window. The production
//!   implementation [`WindowApplier`] calls lane L3's `daemon::actions::dispatch`
//!   and `daemon::apply::apply_action`; [`PendingApplier`] only logs.
//! * Keyboard and mouse input — lane L2's `daemon::input` (`InputState`,
//!   `HookSnapshot` + `SnapshotHandle`, `MouseRadialState`, `MiddleClickState`).
//! * Overlay messages — [`DaemonState::update_indicators`] asks lane L3's
//!   `daemon::overlay_bridge` for the `OverlayMsg`s of a session update.
//! * IPC — [`DaemonState::handle_ipc`] calls lane L4's
//!   `daemon::runner::handle_request` through the [`CoordinatorHost`] adapter.

use std::cmp::Reverse;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, BinaryHeap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use loop_core::action::WindowAction;
use loop_core::automation::{
    LoopAutomationError, LoopAutomationErrorCode, LoopBoundAction, LoopRunResult,
};
use loop_core::bindings::{BindingLinkResolver, GestureAction, GestureBinding};
use loop_core::config::{ScreenOrder, Settings};
use loop_core::cycle::{CycleMode, Direction as CycleDirection};
use loop_core::direction::{NavDirection, StashEdge, WindowDirection};
use loop_core::frame::ResizeContext;
use loop_core::geom::{Point, Rect};
use loop_core::keycode::{KeyCode, fold_sides};
use loop_core::padding::{PaddingConfiguration, configured_padding};
use loop_core::records::WindowRecords;
use loop_core::screen_order::{self, ScreenEntry};
use loop_core::stash::StashedWindowInfo;
use loop_core::{ResolvedProps, ScreenId, WindowId};
use loop_win::hooks::HookEvent;
use loop_win::overlay::OverlayMsg;
use loop_win::overlay::StyleSnapshot;
use loop_win::tray::{TrayHandle, TrayMenuEvent};
use loop_win::win_ops::utils::window_registry::WindowRegistry;
use loop_win::{Decision, InputHook, MouseButton, WinEvent, WinEventHook, WinWindow};

use crate::daemon::actions::ActionEffect;
use crate::daemon::gestures::{GestureOutcome, GestureSession, StrokeContext, TouchFrame};
use crate::daemon::input::{
    HookSnapshot, InputOutcome, InputState, KeyEvent, LeftClickOutcome, MiddleClickState,
    MouseRadialState, RightDragEvent, RightDragState, SnapshotHandle,
};
use crate::daemon::runner::{self, RunnerHost};
use crate::daemon::ux_notify::{RELOAD_RETRY_MS, ReloadPlan, ReloadTracker, UxNotifier};
use crate::daemon::{
    DaemonMsg, TriggerSource, actions, animation, apply, gestures, input, ipc, overlay_bridge,
    raw_input, snap, stash,
};
use crate::update_flow::UpdateFlowEvent;
use crate::updater::{self, CurrentVersion, InstallLayout, UpdatePolicy};

/// `settings.json` poll interval of the config watcher (`docs/02` §2).
const CONFIG_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// Watchdog tick period (`docs/02` §7.4).
const WATCHDOG_INTERVAL: Duration = Duration::from_secs(5);
/// How long the hook heartbeat may stay unchanged before hooks are restarted.
const WATCHDOG_STALL: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// Target/screen resolution (loop-win seam)
// ---------------------------------------------------------------------------

/// One display as the coordinator needs it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScreenInfo {
    /// `HMONITOR` value used as `loop_core::ScreenId`.
    pub id: ScreenId,
    /// Full monitor rectangle (screen ordering, `docs/03` §7.2.2).
    pub frame: Rect,
    /// Usable area excluding the taskbar (`ResizeContext::bounds`,
    /// `docs/04` §3.1 `cgSafeScreenFrame`).
    pub work_area: Rect,
    /// Diagonal in inches, used by `paddingMinimumScreenSize`.
    pub diagonal_inches: Option<f64>,
}

/// The window a session targets.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct WindowTarget {
    /// Handle wrapper of the target window.
    pub window: WinWindow,
    /// Resolved window properties (frame, resizable, fullscreen).
    pub props: ResolvedProps,
    /// Monitor the window is on, when known.
    pub screen: Option<ScreenId>,
}

/// Window and screen lookups performed for the coordinator.
///
/// The production implementation is [`Win32TargetProvider`]; unit tests inject
/// a fake so the state machine runs without Win32.
pub trait TargetProvider {
    /// All screens in enumeration order.
    fn screens(&self) -> Vec<ScreenInfo>;
    /// The window a new session should target (foreground or under the cursor).
    fn target_window(&self, settings: &Settings, cursor: Point) -> Option<WindowTarget>;
    /// Frames of the other top-level windows (`fillAvailableSpace` obstacles).
    fn other_window_frames(&self, exclude: Option<WindowId>) -> Vec<Rect> {
        let _ = exclude;
        Vec::new()
    }
    /// The screen a window currently sits on (stash manager, docs/04 §11).
    fn screen_of_window(&self, window: WinWindow) -> Option<ScreenId> {
        loop_win::monitor_from_window(window.hwnd).map(|monitor| monitor.id)
    }
}

/// [`TargetProvider`] backed by `loop-win`.
#[derive(Copy, Clone, Debug, Default)]
pub struct Win32TargetProvider;

impl TargetProvider for Win32TargetProvider {
    fn screens(&self) -> Vec<ScreenInfo> {
        loop_win::list_monitors()
            .into_iter()
            .map(|monitor| {
                let diagonal_inches = (monitor.dpi > 0).then(|| {
                    let dpi = f64::from(monitor.dpi);
                    monitor.frame.size.width.hypot(monitor.frame.size.height) / dpi
                });
                ScreenInfo {
                    id: monitor.id,
                    frame: monitor.frame,
                    work_area: monitor.work_area,
                    diagonal_inches,
                }
            })
            .collect()
    }

    fn target_window(&self, settings: &Settings, cursor: Point) -> Option<WindowTarget> {
        let window = if settings.resize_window_under_cursor {
            loop_win::window_at_point(cursor)
        } else {
            loop_win::foreground_window()
        }?;
        if !window.is_valid() || window.is_own_window() {
            return None;
        }
        // Desktop / shell windows (Progman, WorkerW, …) and other non-listable
        // windows are not valid targets; without this check an action would be
        // "applied" to the desktop and appear to do nothing.
        if !loop_win::window_list::is_listable(window.hwnd) {
            return None;
        }
        if settings.ignore_fullscreen && window.is_fullscreen() {
            return None;
        }
        let screen = loop_win::monitor_from_window(window.hwnd)
            .or_else(|| loop_win::monitor_from_point(cursor))
            .map(|monitor| monitor.id);
        Some(WindowTarget {
            window,
            props: window.props(),
            screen,
        })
    }

    fn other_window_frames(&self, exclude: Option<WindowId>) -> Vec<Rect> {
        loop_win::list_top_level_windows()
            .into_iter()
            .filter(|window| window.is_valid() && !window.is_own_window() && window.is_visible())
            .filter(|window| Some(window.id()) != exclude)
            .filter_map(|window| loop_win::visible_frame(window.hwnd).ok())
            .collect()
    }

    fn screen_of_window(&self, window: WinWindow) -> Option<ScreenId> {
        loop_win::monitor_from_window(window.hwnd).map(|monitor| monitor.id)
    }
}

// ---------------------------------------------------------------------------
// Action application (lane L3 seam)
// ---------------------------------------------------------------------------

/// Result of running the session's current action.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Nothing to do (`noOp`, `cycle`, desktop switch).
    NoOp,
    /// The action was handed to the window engine.
    Resized,
    /// The action could not be applied.
    Failed,
    /// The window refused the action with a UIPI / elevation error
    /// (`docs/09` U-09): like [`Self::Failed`], plus the one-time balloon.
    AccessDenied,
}

/// Everything lane L3 needs to apply one action.
pub struct ApplyRequest<'a> {
    /// Current settings.
    pub settings: &'a Settings,
    /// Link resolver of the current settings.
    pub resolver: &'a BindingLinkResolver,
    /// Window records (undo/initial frame bookkeeping, `docs/04` §7).
    pub records: &'a mut WindowRecords,
    /// The target window, when the session has one.
    pub window: Option<WinWindow>,
    /// Session context (target frame, `lastAppliedFrame`, `sidesToAdjust`).
    pub context: &'a mut ResizeContext,
    /// The action to run (never `noSelection`/`cycle`).
    pub action: WindowAction,
    /// Frame tween state for `animateWindowResizes` (`M6-2`, `docs/09` U-11).
    pub animator: &'a mut animation::ResizeAnimator,
}

/// Applies a window action (lane L3).
pub trait ActionApplier {
    /// Runs `request.action` against `request.window`.
    fn apply(&mut self, request: &mut ApplyRequest<'_>) -> ApplyOutcome;
}

/// No-op applier: logs the action and reports [`ApplyOutcome::NoOp`]. Used when
/// no window manipulation is wanted (tests, diagnostics); `run_daemon` uses
/// [`WindowApplier`].
#[derive(Copy, Clone, Debug, Default)]
pub struct PendingApplier;

impl ActionApplier for PendingApplier {
    fn apply(&mut self, request: &mut ApplyRequest<'_>) -> ApplyOutcome {
        tracing::debug!(
            action = ?request.action.direction,
            window = request.window.is_some(),
            "action application is not wired yet (lane L3)"
        );
        ApplyOutcome::NoOp
    }
}

// ---------------------------------------------------------------------------
// Session state (M3-2)
// ---------------------------------------------------------------------------

/// How the currently selected action was chosen.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ActionSource {
    /// The trigger key or middle click alone.
    Trigger,
    /// A keyboard selection.
    Keybind,
    /// A radial mouse selection.
    Mouse,
    /// A gesture selection (P2).
    Gesture,
    /// An automation request.
    Automation,
    /// An internal/debug request.
    Internal,
}

impl From<TriggerSource> for ActionSource {
    fn from(source: TriggerSource) -> Self {
        match source {
            TriggerSource::Keybind => Self::Keybind,
            TriggerSource::Mouse => Self::Mouse,
            TriggerSource::MiddleClick => Self::Trigger,
            TriggerSource::Gesture => Self::Gesture,
        }
    }
}

/// The keybind driving the current selection (`docs/05` §1.6 `Selection`).
#[derive(Clone, Debug, PartialEq)]
pub struct CurrentKeybind {
    /// Keys pressed on top of the trigger (base modifiers, folded).
    pub keys: BTreeSet<KeyCode>,
    /// The action the keybind selects (before cycle resolution).
    pub action: WindowAction,
    /// Whether the keybind runs without the trigger key (`bypassTriggerKey`).
    pub bypassed_trigger_key: bool,
}

/// A selection handed to [`DaemonState::open_loop`] / [`DaemonState::change_action`].
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    /// The selected action (may be a `cycle` action).
    pub action: WindowAction,
    /// Keys of the selection, recorded on the session for cycle bookkeeping.
    pub keys: BTreeSet<KeyCode>,
    /// `reverseCycleWithShift` (`docs/05` §2-6).
    pub reverse_cycle_with_shift: bool,
    /// Whether the selection came from a `bypassTriggerKey` keybind.
    pub bypassed_trigger_key: bool,
}

impl Selection {
    /// A selection without keys (mouse, gestures, automation).
    pub fn new(action: WindowAction) -> Self {
        Self {
            action,
            keys: BTreeSet::new(),
            reverse_cycle_with_shift: false,
            bypassed_trigger_key: false,
        }
    }

    /// The selection of a bare trigger press (`noSelection`, `docs/05` §2-1).
    pub fn trigger_only() -> Self {
        Self::new(WindowAction::no_selection())
    }
}

/// State of the loop session.
///
/// The `checkIf*` callbacks of `docs/05` §12 裁决 6 map to:
/// `checkIfLoopOpen` = [`Session::is_open`], `checkIfLoopHasNoWindow` =
/// [`Session::has_no_window`], `checkIfOpeningFromKeybind` =
/// [`Session::opening_from_keybind`].
pub struct Session {
    /// `isLoopOpen`: the trigger is held and the session accepts selections.
    pub is_active: bool,
    /// The opening was accepted and no selection has been made yet.
    pub opening: bool,
    /// What opened the session; drives `hideOnNoSelection` (`docs/05` §12-5).
    pub triggered_by: TriggerSource,
    /// Where the current selection came from.
    pub source: ActionSource,
    /// The keybind driving the current selection, if any.
    pub current_keybind: Option<CurrentKeybind>,
    /// Mouse position when the session opened (radial menu anchor).
    pub initial_mouse: Point,
    /// Target window of the session (`None` = `checkIfLoopHasNoWindow`).
    pub window: Option<WinWindow>,
    /// Geometry/action context (`docs/04` §3). Kept across sessions so cycle
    /// progress survives them, like the source's `CycleProgressStore` singleton.
    pub context: ResizeContext,
    /// Session serial (diagnostics; `input::InputState` owns `triggerKeyTimeout`).
    pub serial: u64,
}

impl Session {
    fn new() -> Self {
        Self {
            is_active: false,
            opening: false,
            triggered_by: TriggerSource::Keybind,
            source: ActionSource::Internal,
            current_keybind: None,
            initial_mouse: Point::new(0.0, 0.0),
            window: None,
            context: ResizeContext::new(
                None,
                None,
                Rect::ZERO,
                PaddingConfiguration::ZERO,
                WindowAction::no_selection(),
                None,
                Point::new(0.0, 0.0),
            ),
            serial: 0,
        }
    }

    /// `checkIfLoopOpen`.
    pub fn is_open(&self) -> bool {
        self.is_active
    }

    /// `checkIfLoopHasNoWindow`.
    pub fn has_no_window(&self) -> bool {
        self.window.is_none()
    }

    /// `checkIfOpeningFromKeybind`.
    pub fn opening_from_keybind(&self) -> bool {
        self.is_active && self.opening
    }

    /// The currently selected action.
    pub fn current_action(&self) -> &WindowAction {
        &self.context.action
    }
}

/// Settings-watcher bookkeeping.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct WatcherState {
    /// A reload was requested and not yet processed.
    pub dirty: bool,
    /// Number of completed reloads.
    pub reloads: u32,
}

/// A queued delayed message; ordered by `(at, seq)` and popped through
/// `Reverse` so the earliest deadline comes first.
struct Scheduled {
    at: Instant,
    seq: u64,
    msg: DaemonMsg,
}

impl Scheduled {
    fn key(&self) -> (Instant, u64) {
        (self.at, self.seq)
    }
}

impl PartialEq for Scheduled {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Scheduled {}

impl PartialOrd for Scheduled {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Scheduled {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

/// The 500 ms `settings.json` watcher thread.
struct Watcher {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

// ---------------------------------------------------------------------------
// DaemonState
// ---------------------------------------------------------------------------

/// All mutable daemon state; owned by the coordinator thread alone.
pub struct DaemonState {
    /// Current settings.
    pub settings: Settings,
    /// Path of `settings.json` (config reload).
    pub settings_path: PathBuf,
    /// Link resolver of the current settings.
    pub link_resolver: BindingLinkResolver,
    /// Window records (`docs/04` §7).
    pub records: WindowRecords,
    /// Stash manager (M4-1, `docs/04` §11).
    pub stash: stash::StashManager,
    /// Protocol window id ↔ HWND mapping (`docs/06` §15 裁决 10).
    pub registry: WindowRegistry,
    /// Session state machine.
    pub session: Session,
    /// Overlay thread sender.
    pub overlay_tx: Sender<OverlayMsg>,
    /// Sender of this coordinator's own channel (delayed messages).
    pub tx: Sender<DaemonMsg>,
    /// Hook thread handle (restartable).
    pub hooks: Option<InputHook>,
    /// WinEvent thread handle.
    pub winevent: Option<WinEventHook>,
    /// Tray icon handle.
    pub tray: Option<TrayHandle>,
    /// Last known cursor position (radial anchor, screen with cursor).
    pub cursor: Point,
    /// The last action handed to the applier (diagnostics/tests).
    pub last_applied_action: Option<WindowAction>,
    /// Settings watcher state.
    pub watcher_state: WatcherState,
    /// UX notifications: one-time UIPI tray balloon, P2 gesture notice
    /// (M4-4, M4-9).
    pub ux: UxNotifier,
    /// Tray `Pause` state (`docs/09` U-14): while paused the published hook
    /// snapshot carries `enabled = false`, so the input hooks pass every event
    /// through and the coordinator ignores it. Never written to
    /// `settings.json`: restarting the daemon resumes.
    pub paused: bool,
    /// Drag snapping state (`M5-3`, `docs/05` §6).
    pub snap: snap::SnapState,
    /// Touchpad gesture stroke state (`M6-1`, `docs/05` §5.11).
    pub gestures: GestureSession,
    /// Whether the coordinator reconciles the `HKCU\...\Run` value with
    /// `launchAtLogin` (`M5-6`, `docs/06` §10.4). `run_daemon` turns it on;
    /// unit tests keep it off so they never write to the registry.
    pub autostart_sync: bool,
    /// Hot-reload retry bookkeeping (`docs/02` §9, M4-6).
    pub reload: ReloadTracker,
    delayed: BinaryHeap<Reverse<Scheduled>>,
    seq: u64,
    watcher: Option<Watcher>,
    /// Whether a delayed startup/manual update check is already queued.
    update_check_scheduled: bool,
    /// Whether the background startup update check is running
    /// (`DaemonMsg::UpdateCheck` … `DaemonMsg::UpdateFlowFinished`).
    update_check_running: bool,
    /// Handle of the background update flow thread, joined when it finishes or
    /// (if already finished) during shutdown.
    update_thread: Option<JoinHandle<()>>,
    running: bool,
    screens: Vec<ScreenInfo>,
    key_lookup: Vec<(WindowAction, HashSet<KeyCode>)>,
    provider: Box<dyn TargetProvider>,
    applier: Box<dyn ActionApplier>,
    /// Keyboard input state machine (`daemon::input`, lane L2).
    input: InputState,
    /// Mouse radial selection state (`daemon::input`, lane L2).
    mouse: MouseRadialState,
    /// Slot index selected by the last mouse radial update, used to keep the
    /// highlight in sync for cycle slots whose action id changes to a step id.
    radial_slot: Option<usize>,
    /// Action id applied by the previous left click in this session; a second
    /// click on the same cycle step advances the cycle instead of re-applying.
    left_click_applied: Option<String>,
    /// Middle-click trigger state (`daemon::input`, lane L2).
    middle_click: MiddleClickState,
    /// Window resize tween (`M6-2`, `animateWindowResizes`); it holds the
    /// system `SPI_GETCLIENTAREAANIMATION` flag and publishes nothing itself.
    animation: animation::ResizeAnimator,
    /// Right-drag radial gesture state (`M6-6`, `docs/09` U-04).
    right_drag: RightDragState,
    /// Next `DaemonMsg::AnimationTick` already queued (dedupe).
    animation_deadline: Option<Instant>,
    /// Touchpad raw input thread (`M6-1`); `Some` only while `enableGestures`.
    raw_input: Option<raw_input::Touchpad>,
    /// Hook snapshot published to the hook thread (`docs/02` §2).
    snapshot: SnapshotHandle,
    /// Snapshot rebuilt from `settings`; the published copy adds the flags that
    /// depend on the session (`session_open`).
    snapshot_base: Arc<HookSnapshot>,
    /// Earliest pending input timer deadline in milliseconds (dedupe).
    input_deadline_ms: Option<u64>,
    /// Monotonic clock origin for `KeyEvent::at_ms`.
    start: Instant,
    last_heartbeat: u64,
    last_heartbeat_changed: Instant,
}

impl DaemonState {
    /// Creates the state. `run_daemon` uses [`Win32TargetProvider`] +
    /// [`WindowApplier`]; tests inject their own.
    pub fn new(
        settings: Settings,
        settings_path: PathBuf,
        tx: Sender<DaemonMsg>,
        overlay_tx: Sender<OverlayMsg>,
        provider: Box<dyn TargetProvider>,
        applier: Box<dyn ActionApplier>,
    ) -> Self {
        let link_resolver = settings.link_resolver();
        let snapshot_base = HookSnapshot::from_settings(&settings);
        let snapshot = SnapshotHandle::new(snapshot_base.clone());
        let stash_state = stash_state_path(&settings_path);
        let mut state = Self {
            settings,
            settings_path,
            link_resolver,
            records: WindowRecords::new(),
            stash: stash::StashManager::new(stash_state),
            registry: WindowRegistry::new(),
            session: Session::new(),
            overlay_tx,
            tx,
            hooks: None,
            winevent: None,
            tray: None,
            cursor: Point::new(0.0, 0.0),
            last_applied_action: None,
            watcher_state: WatcherState::default(),
            ux: UxNotifier::new(),
            paused: false,
            snap: snap::SnapState::new(),
            gestures: GestureSession::new(),
            autostart_sync: false,
            reload: ReloadTracker::new(),
            delayed: BinaryHeap::new(),
            seq: 0,
            watcher: None,
            update_check_running: false,
            update_check_scheduled: false,
            update_thread: None,
            running: false,
            screens: Vec::new(),
            key_lookup: Vec::new(),
            provider,
            applier,
            input: InputState::new(),
            mouse: MouseRadialState::default(),
            radial_slot: None,
            left_click_applied: None,
            middle_click: MiddleClickState::new(),
            // M6-2: the resize tween starts from the system "show animations"
            // flag (`SPI_GETCLIENTAREAANIMATION`, docs/09 U-11).
            animation: animation::ResizeAnimator::new(
                loop_win::registry::client_area_animations_enabled(),
            ),
            // M6-6: right-drag radial gesture (`rightDragGesture`, default off).
            right_drag: RightDragState::new(),
            animation_deadline: None,
            raw_input: None,
            snapshot,
            snapshot_base,
            input_deadline_ms: None,
            start: Instant::now(),
            last_heartbeat: 0,
            last_heartbeat_changed: Instant::now(),
        };
        state.rebuild_key_lookup();
        state.publish_snapshot();
        state.ux.note_gestures(&state.settings);
        state
    }

    // -- session state machine ---------------------------------------------

    /// Opens a loop session (`openLoop`, `docs/05` §1.7 / `docs/01` §2).
    ///
    /// Returns `true` when the session accepted the selection.
    pub fn open_loop(&mut self, source: TriggerSource, selection: Selection) -> bool {
        if self.session.is_active {
            return self.change_action(selection, ActionSource::from(source));
        }
        self.refresh_screens();
        let target = self.provider.target_window(&self.settings, self.cursor);
        let window = target.map(|target| target.window);
        let props = target.map(|target| target.props);
        let base_frame = props.map(|props| props.frame);
        // `docs/03` §7.2.4: the window's own screen, else the screen with the
        // cursor, else the first screen.
        let screen_id = target
            .and_then(|target| target.screen)
            .or_else(|| screen_at(&self.screens, self.cursor))
            .or_else(|| self.screens.first().map(|screen| screen.id));
        let Some(screen) = screen_id.and_then(|id| self.screen_info(id)) else {
            tracing::warn!("loop: no screen available; cannot open loop");
            return false;
        };
        let padding = self.padding_for(&screen);
        let record = window.map(|window| self.records.resolved(window.id()));
        let other_frames = self.provider.other_window_frames(window.map(|w| w.id()));

        let ctx = &mut self.session.context;
        ctx.initial_mouse = self.cursor;
        ctx.size_increment = self.settings.size_increment;
        ctx.preview_padding = self.settings.preview_padding;
        ctx.set_main_screen_frame(screen.frame);
        ctx.set_other_window_frames(other_frames);
        ctx.commit_window_target(window.map(|w| w.id()), props, record, base_frame);
        ctx.set_screen(Some(screen.id), screen.work_area, padding);
        ctx.set_action(WindowAction::no_selection(), None);
        ctx.last_applied_frame = None;

        self.session.window = window;
        self.session.triggered_by = source;
        self.session.source = ActionSource::from(source);
        self.session.current_keybind = None;
        self.session.initial_mouse = self.cursor;
        self.session.opening = true;
        self.session.is_active = true;
        self.session.serial = self.session.serial.wrapping_add(1);
        // Lane L2 input state: the session flag, the target-window flag and the
        // radial mouse geometry (`docs/05` §3.2).
        self.input.set_session_open(true);
        self.input.set_has_target_window(window.is_some());
        self.middle_click.reset();
        let radial = self.radial_actions();
        self.mouse =
            MouseRadialState::new(self.cursor, &radial, self.settings.radial_menu_thickness)
                .with_screen_bounds(screen.work_area);
        self.radial_slot = None;
        self.left_click_applied = None;
        self.publish_snapshot();

        // The initial selection goes through the regular change path; with no
        // selection the indicators still open.
        if !self.change_action(selection, ActionSource::from(source)) {
            self.update_indicators();
            if !self.settings.preview_visibility {
                self.apply_current_action();
            }
        }
        tracing::debug!(?source, has_window = window.is_some(), "loop opened");
        true
    }

    /// Changes the selected action (`changeAction`, `docs/01` §2).
    ///
    /// Resolves cycle steps, performs screen switching and refreshes the
    /// indicators. Returns `false` when the selection was ignored.
    pub fn change_action(&mut self, selection: Selection, source: ActionSource) -> bool {
        if !self.session.is_active {
            return false;
        }
        let requested = selection.action.clone();
        // `docs/01` §2: `if newAction != context.action || newAction.allowsRepeatedSelection`.
        if requested.id == self.session.context.action.id && !requested.allows_repeated_selection()
        {
            return false;
        }

        let (mut action, mut parent) = if requested.direction == WindowDirection::Cycle {
            // `docs/04` §9.5: keyboard repeats advance the cycle, the radial menu
            // selects the step that is current for this session.
            let mode = match source {
                ActionSource::Mouse | ActionSource::Gesture => CycleMode::SelectCurrent,
                _ => CycleMode::Advance(if selection.reverse_cycle_with_shift {
                    CycleDirection::Backward
                } else {
                    CycleDirection::Forward
                }),
            };
            let restart = self.settings.cycle_mode_restart_enabled;
            let Some(proposal) = self
                .session
                .context
                .propose_cycle_action(&requested, restart, mode)
            else {
                return false;
            };
            let Some(accepted) = self
                .session
                .context
                .commit_cycle_action(proposal, &requested)
            else {
                return false;
            };
            (accepted, Some(requested.clone()))
        } else {
            (requested.clone(), None)
        };

        // M3-5: screen switching moves the window's proportional frame.
        if action.direction.will_change_screen() {
            match self.switch_screen(action.direction) {
                Some(switched) => {
                    action = switched;
                    parent = None;
                }
                None => {
                    tracing::debug!(
                        direction = ?action.direction,
                        "loop: no target screen available"
                    );
                    return false;
                }
            }
        }

        debug_assert!(!action.direction.will_change_screen());
        self.session.context.set_action(action, parent);
        self.session.source = source;
        self.session.opening = false;
        self.session.current_keybind = if matches!(source, ActionSource::Keybind) {
            Some(CurrentKeybind {
                keys: selection.keys.clone(),
                action: requested,
                bypassed_trigger_key: selection.bypassed_trigger_key,
            })
        } else {
            None
        };
        self.update_indicators();
        // `docs/01` §2: without the preview the action runs as soon as it is selected.
        if !self.settings.preview_visibility {
            self.apply_current_action();
        }
        true
    }

    /// Closes the session (`closeLoop`). Without `force` the selected action is
    /// applied when the preview is enabled; a forced close (Escape, destroyed
    /// target, interrupted input) only closes.
    pub fn close_loop(&mut self, force: bool) {
        if !self.session.is_active {
            return;
        }
        let action = self.session.context.action.clone();
        let no_selection = action.direction == WindowDirection::NoSelection;
        // `docs/01` §2: with the preview on, the action applies when Loop closes.
        if !force && !no_selection && self.settings.preview_visibility {
            self.apply_current_action();
        }
        self.session.is_active = false;
        self.session.opening = false;
        self.session.current_keybind = None;
        self.session.window = None;
        self.session
            .context
            .set_action(WindowAction::no_selection(), None);
        // Keep lane L2's input state in sync when the coordinator closes the
        // session for a non-key reason (destroyed target, shutdown).
        self.input.set_session_open(false);
        self.input.set_has_target_window(false);
        self.mouse.reset();
        // M6-6: a right-drag gesture cannot outlive the session it opened.
        self.right_drag.reset();
        self.hide_indicators();
        self.publish_snapshot();
        tracing::debug!(
            direction = ?action.direction,
            force,
            "loop closed"
        );
    }

    /// `hideOnNoSelection` for the trigger that opened the session
    /// (`docs/05` §12 裁决 5).
    pub fn hide_on_no_selection(&self) -> bool {
        self.session
            .triggered_by
            .hide_on_no_selection(&self.settings)
    }

    /// Runs the session's current action (lane L3 seam).
    pub fn apply_current_action(&mut self) -> ApplyOutcome {
        let action = self.session.context.action.clone();
        if action.direction.is_no_op() || action.direction == WindowDirection::Cycle {
            return ApplyOutcome::NoOp;
        }
        self.last_applied_action = Some(action.clone());
        // M4-1: `stash` / `unstash` are owned by the stash manager (`docs/04`
        // §11.3 A/B), not by the frame engine.
        if is_stash_direction(action.direction) {
            let props = self.session.context.resolved_props;
            if let Some(outcome) = self.apply_stash_action(&action, self.session.window, props) {
                return outcome;
            }
        }
        let outcome = {
            let mut request = ApplyRequest {
                settings: &self.settings,
                resolver: &self.link_resolver,
                records: &mut self.records,
                window: self.session.window,
                context: &mut self.session.context,
                action: action.clone(),
                animator: &mut self.animation,
            };
            self.applier.apply(&mut request)
        };
        // M6-2: an animated resize (`animateWindowResizes`) is stepped by
        // delayed `DaemonMsg::AnimationTick` messages; the coordinator never
        // sleeps. Instant resizes leave the animator idle, so this is a no-op.
        self.schedule_animation_tick();
        // M4-9 (`docs/09` U-09): a UIPI refusal logs hwnd/exe and shows the
        // "run Loop as administrator" tray balloon at most once per daemon.
        if outcome == ApplyOutcome::AccessDenied {
            let window = self.session.window;
            let hwnd = window.map(|window| window.hwnd.0 as usize as u64);
            let exe = window
                .and_then(|window| window.process_path())
                .map(|path| path.display().to_string());
            self.ux.report_uipi_refusal(hwnd, exe.as_deref());
        }
        if !matches!(outcome, ApplyOutcome::Failed | ApplyOutcome::AccessDenied) {
            if let Some(window) = self.session.window {
                let record = self.records.resolved(window.id());
                let props = self.session.context.resolved_props;
                self.session.context.refresh(props, Some(record));
                // M5-4: `StashManager.onWindowResized` (docs/04 §11.3) follows
                // every action the frame engine applied.
                let screen_id = self.session.context.screen_id;
                self.on_window_resized(&action, window, screen_id);
            }
        }
        outcome
    }

    // -- stash manager (M4-1, docs/04 §11) --------------------------------

    /// Runs a `stash` / `unstash` action through the stash manager.
    ///
    /// `props` overrides the window properties the revealed frame is computed
    /// from (the session's resolved props); `None` reads them from the window.
    /// Returns `None` when the action is not a stash action or the window is not
    /// stashed (the caller then runs the frame engine, e.g. `unstash` of a window
    /// that was never stashed moves it to its initial frame).
    pub fn apply_stash_action(
        &mut self,
        action: &WindowAction,
        window: Option<WinWindow>,
        props: Option<ResolvedProps>,
    ) -> Option<ApplyOutcome> {
        if !is_stash_direction(action.direction) {
            return None;
        }
        let Some(window) = window else {
            tracing::warn!(action = action.direction.raw(), "stash: no target window");
            return Some(ApplyOutcome::Failed);
        };
        let hwnd = format!("{:#x}", window.hwnd.0 as usize);
        // Excluded apps are never manipulated (M4-5).
        if let Some(message) = actions::excluded_app_message(&window, &self.settings) {
            tracing::warn!(hwnd = %hwnd, "{message}");
            return Some(ApplyOutcome::Failed);
        }
        if action.direction == WindowDirection::Unstash {
            let (outcome, writes) = self.stash.unstash(window.id(), true)?;
            tracing::info!(hwnd = %hwnd, outcome = outcome.label(), "stash: unstash");
            let ok = self.run_stash_writes(&writes, Some(action));
            return Some(if ok {
                ApplyOutcome::Resized
            } else {
                ApplyOutcome::Failed
            });
        }
        if self.screens.is_empty() {
            self.refresh_screens();
        }
        let now_secs = self.start.elapsed().as_secs_f64();
        if let Some(screen) = self.stash_screen_for_action(window, action) {
            // Triggering the same stash action again toggles reveal/hide
            // (`toggleStashedWindow`, docs/04 §11.9).
            let (outcome, writes) = self.stash.toggle_stashed(action, screen.id, now_secs);
            if !matches!(outcome, stash::StashOutcome::NotFound) {
                tracing::info!(
                    hwnd = %hwnd,
                    outcome = outcome.label(),
                    screen = screen.id,
                    "stash: toggle"
                );
                let ok = self.run_stash_writes(&writes, Some(action));
                // `shiftFocusWhenStashed` (docs/04 §11.6): a revealed window
                // takes the focus, a hidden one hands it to another window of
                // its screen (`unfocus`).
                if self.settings.shift_focus_when_stashed {
                    match outcome {
                        stash::StashOutcome::Revealed { window: id } => {
                            if let Some(window) = self.stash.window(id)
                                && let Err(error) = window.focus()
                            {
                                actions::log_window_error(&window, Some(action), &error);
                            }
                        }
                        stash::StashOutcome::Hidden { window: id } => {
                            if let Some(window) = self.stash.window(id) {
                                self.focus_other_window(window);
                            }
                        }
                        _ => {}
                    }
                }
                return Some(match outcome {
                    stash::StashOutcome::Throttled { .. } => ApplyOutcome::NoOp,
                    _ if ok => ApplyOutcome::Resized,
                    _ => ApplyOutcome::Failed,
                });
            }
        }
        // Not stashed yet: register the window and hide it at its stash edge
        // (docs/04 §11.4).
        let Some(info) = self.stash_info_for(window, action, props) else {
            tracing::warn!(hwnd = %hwnd, "stash: no screen available");
            return Some(ApplyOutcome::Failed);
        };
        let edge = loop_core::stash::stash_edge_of(&info.action);
        let peek = self.settings.stashed_window_visible_padding;
        let (outcome, writes) = self.stash.stash(info, window);
        tracing::info!(
            hwnd = %hwnd,
            outcome = outcome.label(),
            ?edge,
            peek,
            "stash: stashed the window"
        );
        let ok = self.run_stash_writes(&writes, Some(action));
        Some(if ok {
            ApplyOutcome::Resized
        } else {
            ApplyOutcome::Failed
        })
    }

    /// The screen a window is stashed on: its monitor, else the session screen,
    /// else the screen with the cursor, else the first screen.
    fn stash_screen(&self, window: WinWindow) -> Option<ScreenInfo> {
        let session_screen = (self.session.window == Some(window))
            .then_some(self.session.context.screen_id)
            .flatten();
        let id = self
            .provider
            .screen_of_window(window)
            .or(session_screen)
            .or_else(|| screen_at(&self.screens, self.cursor))
            .or_else(|| self.screens.first().map(|screen| screen.id))?;
        self.screen_info(id)
            .or_else(|| self.screens.first().copied())
    }

    /// Builds the stash entry of `window` (`StashedWindowInfo.create`, docs/04
    /// §11.1): the restore frame is the recorded initial frame (else the current
    /// frame), the revealed frame is the padded target frame of the stash action
    /// and the stashed frame comes from `getStashedFrame` with
    /// `stashedWindowVisiblePadding`.
    fn stash_info_for(
        &self,
        window: WinWindow,
        action: &WindowAction,
        props: Option<ResolvedProps>,
    ) -> Option<StashedWindowInfo> {
        let id = window.id();
        // `docs/04` §11.3 A: the entry is built on the screen of the stash edge
        // (left → leftmost of the row, right → rightmost, bottom → bottommost).
        let screen = self.stash_screen_for_action(window, action)?;
        let props = props.unwrap_or_else(|| window.props());
        let record = self.records.resolved(id);
        let restore_frame = self.records.get_initial_frame(id).unwrap_or(props.frame);
        let request = stash::RevealRequest {
            window: id,
            props,
            record,
            screen_id: screen.id,
            screen_bounds: screen.work_area,
            padding: self.padding_for(&screen),
            action,
            size_increment: self.settings.size_increment,
            preview_padding: self.settings.preview_padding,
            main_screen_frame: self
                .screens
                .first()
                .map_or(screen.work_area, |main| main.work_area),
        };
        Some(stash::stash_info(
            &request,
            restore_frame,
            self.settings.stashed_window_visible_padding,
        ))
    }

    /// Writes the frames the stash manager asked for; failures are logged and
    /// reported as `false`.
    fn run_stash_writes(
        &self,
        writes: &[stash::StashWrite],
        action: Option<&WindowAction>,
    ) -> bool {
        let mut ok = true;
        for write in writes {
            if let Err(error) = write.window.set_frame(write.frame) {
                actions::log_window_error(&write.window, action, &error);
                ok = false;
            }
        }
        ok
    }

    /// `StashedWindowStore.restore` (docs/04 §11.9 `start`): re-stashes the
    /// persisted windows of `stash-state.json` that still exist. Called once when
    /// the daemon starts.
    ///
    /// The revealed frame doubles as the restore frame of a restored entry: at
    /// startup the pre-stash frame of the previous session is no longer known, so
    /// exiting the daemon brings the window back on screen instead of leaving it
    /// at its hidden edge.
    pub fn restore_stashed_windows(&mut self) {
        let pending = self.stash.load_persisted();
        if pending.is_empty() {
            return;
        }
        self.refresh_screens();
        let windows = loop_win::list_top_level_windows();
        let mut entries = Vec::new();
        for (id, action) in pending {
            let Some(window) = windows
                .iter()
                .copied()
                .find(|window| window.id() == id && window.is_valid())
            else {
                tracing::info!(
                    window = id,
                    "stash restore: the window is gone; dropping the entry"
                );
                continue;
            };
            let Some(mut info) = self.stash_info_for(window, &action, None) else {
                continue;
            };
            info.restore_frame = info.revealed_frame;
            entries.push((info, window));
        }
        let writes = self.stash.restore_entries(entries);
        let restored = self.stash.len();
        if restored == 0 {
            return;
        }
        let ok = self.run_stash_writes(&writes, None);
        tracing::info!(
            windows = restored,
            ok,
            "stash restore: re-stashed the persisted windows"
        );
    }

    /// `restoreAllStashedWindows` (docs/04 §11.5): every stashed window gets its
    /// recorded frame back before the daemon exits.
    fn restore_all_stashed(&mut self) {
        let writes = self.stash.restore_all();
        if writes.is_empty() {
            return;
        }
        let ok = self.run_stash_writes(&writes, None);
        tracing::info!(
            windows = writes.len(),
            ok,
            "stash: restored the stashed windows on exit"
        );
    }

    // -- stash reveal triggers (M5-4, docs/04 §11.7) ----------------------

    /// The screen a stash action applies on: the screen at its stash edge
    /// (`getScreenForEdge`, docs/04 §11.3 A), else the window's own screen.
    fn stash_screen_for_action(
        &self,
        window: WinWindow,
        action: &WindowAction,
    ) -> Option<ScreenInfo> {
        let base = self.stash_screen(window)?;
        Some(
            loop_core::stash::stash_edge_of(action)
                .and_then(|edge| self.screen_for_edge(&base, edge))
                .unwrap_or(base),
        )
    }

    /// `getScreenForEdge(currentScreen:edge:)` (docs/04 §11.3 A +
    /// §1.10, threshold 100): the multi-monitor desktops are one virtual space,
    /// so `left` goes to the leftmost screen of the row, `right` to the
    /// rightmost one and `bottom` to the bottommost of the column. A single
    /// screen (or no screen of that row/column) yields `current` itself; the
    /// selection is a single pass, so the source's recursion (docs/04 §14 B-11)
    /// cannot loop here.
    fn screen_for_edge(&self, current: &ScreenInfo, edge: StashEdge) -> Option<ScreenInfo> {
        const THRESHOLD: f64 = 100.0;
        let vertical_overlap = |screen: &ScreenInfo| {
            (screen.frame.max_y().min(current.frame.max_y())
                - screen.frame.min_y().max(current.frame.min_y()))
            .max(0.0)
        };
        let horizontal_overlap = |screen: &ScreenInfo| {
            (screen.frame.max_x().min(current.frame.max_x())
                - screen.frame.min_x().max(current.frame.min_x()))
            .max(0.0)
        };
        // `(score, tie break, candidate)` per screen: the source sorts by the
        // largest overlap and then by the extreme edge coordinate.
        let mut best: Option<(f64, f64, ScreenInfo)> = None;
        for screen in &self.screens {
            if screen.id == current.id {
                continue;
            }
            let (overlap, tie_break, on_the_edge_side) = match edge {
                // Leftmost of the same row: smallest `minX`.
                StashEdge::Left => (
                    vertical_overlap(screen),
                    -screen.frame.min_x(),
                    screen.frame.max_x() <= current.frame.min_x(),
                ),
                // Rightmost of the same row: largest `maxX`.
                StashEdge::Right => (
                    vertical_overlap(screen),
                    screen.frame.max_x(),
                    screen.frame.min_x() >= current.frame.max_x(),
                ),
                // Bottommost of the same column: largest `maxY`.
                StashEdge::Bottom => (
                    horizontal_overlap(screen),
                    screen.frame.max_y(),
                    screen.frame.min_y() >= current.frame.max_y(),
                ),
            };
            // Same row (left/right) or same column (bottom) at all?
            if !on_the_edge_side || overlap < THRESHOLD {
                continue;
            }
            let is_better = match &best {
                None => true,
                Some((best_overlap, best_tie, _)) => {
                    (overlap, tie_break) > (*best_overlap, *best_tie)
                }
            };
            if is_better {
                best = Some((overlap, tie_break, *screen));
            }
        }
        Some(best.map_or(*current, |(_, _, screen)| screen))
    }

    /// Rebuilds the stash entry of a stashed window from its current frame
    /// (`StashedWindowInfo.updatingFrames(screen:peekSize:)`, docs/04 §11.1).
    fn updated_stash_info(
        &self,
        window: WinWindow,
        screen: &ScreenInfo,
    ) -> Option<StashedWindowInfo> {
        let id = window.id();
        let existing = self.stash.info(id)?.clone();
        let props = window.props();
        let record = self.records.resolved(id);
        let request = stash::RevealRequest {
            window: id,
            props,
            record,
            screen_id: screen.id,
            screen_bounds: screen.work_area,
            padding: self.padding_for(screen),
            action: &existing.action,
            size_increment: self.settings.size_increment,
            preview_padding: self.settings.preview_padding,
            main_screen_frame: self
                .screens
                .first()
                .map_or(screen.work_area, |main| main.work_area),
        };
        Some(stash::stash_info(
            &request,
            existing.restore_frame,
            self.settings.stashed_window_visible_padding,
        ))
    }

    /// `StashManager.onWindowResized` (docs/04 §11.3) for an action the
    /// coordinator just applied to `window` on `screen_id`.
    ///
    /// `stash` / `unstash` run through [`Self::apply_stash_action`] and return
    /// before the frame engine, so only the other branches arrive here; the
    /// `stash` branch is still handled because an `undo` can bring a stash
    /// action back (branch C).
    pub fn on_window_resized(
        &mut self,
        action: &WindowAction,
        window: WinWindow,
        screen_id: Option<ScreenId>,
    ) {
        use loop_core::stash::StashResizeEffect;
        let id = window.id();
        match loop_core::stash::resize_effect(action) {
            StashResizeEffect::Stash => {
                // A (`docs/04` §11.3 A): `undo` popped a stash action.
                let _ = self.apply_stash_action(action, Some(window), None);
            }
            StashResizeEffect::Unstash => {
                // B: the action already moved the window to the stash position.
                if self.stash.on_window_unstashed(id) {
                    tracing::debug!(window = id, "stash: unstash action unmanaged the window");
                }
            }
            StashResizeEffect::Undo => {
                // C: follow the action the undo brought back.
                if let Some(previous) = self.records.get_current_action(id)
                    && previous.direction != WindowDirection::Undo
                {
                    self.on_window_resized(&previous, window, screen_id);
                }
            }
            StashResizeEffect::UpdateFrames => {
                // D: the window is stashed and was grown/shrunk/adjusted.
                if self.stash.is_empty() {
                    return;
                }
                if self.screens.is_empty() {
                    self.refresh_screens();
                }
                let screen = screen_id
                    .and_then(|id| self.screen_info(id))
                    .or_else(|| self.stash_screen(window))
                    .or_else(|| self.screens.first().copied());
                let Some(screen) = screen else {
                    return;
                };
                let Some(updated) = self.updated_stash_info(window, &screen) else {
                    return;
                };
                let current = window.props().frame;
                if self
                    .stash
                    .on_window_resized(updated, current, screen.frame)
                    .is_some()
                {
                    tracing::debug!(window = id, "stash: refreshed the stashed frames");
                }
            }
            // E: a move is temporary; the frames are recomputed on show/dismiss.
            StashResizeEffect::IgnoreMove => {}
            StashResizeEffect::Unmanage => {
                // F: any other action drops the window from the stash.
                if self.stash.unmanage(id) {
                    tracing::debug!(
                        window = id,
                        "stash: unmanaged a window resized by another action"
                    );
                }
            }
        }
    }

    /// `onConfigurationChanged` (docs/04 §11.9): after `settings.json` was
    /// reloaded the peek size may have changed, so every stashed window gets
    /// its frames recomputed; a hidden window is written back to its new stash
    /// edge (without an animation, the source's `setFrame(stashedFrame)`).
    pub fn on_stash_configuration_changed(&mut self) {
        if self.stash.is_empty() {
            return;
        }
        if self.screens.is_empty() {
            self.refresh_screens();
        }
        let mut writes = Vec::new();
        for id in self.stash.window_ids() {
            let Some(window) = self.stash.window(id) else {
                continue;
            };
            let Some(screen) = self.stash_screen(window) else {
                continue;
            };
            let Some(updated) = self.updated_stash_info(window, &screen) else {
                continue;
            };
            if let Some(write) = self.stash.on_configuration_changed(updated) {
                writes.push(write);
            }
        }
        if writes.is_empty() {
            return;
        }
        let ok = self.run_stash_writes(&writes, None);
        tracing::info!(
            windows = writes.len(),
            ok,
            "stash: refreshed the stashed frames after a settings change"
        );
    }

    /// `processMouseMovement` (docs/04 §11.7): the hover reveal/hide step for
    /// one mouse move. Skipped while paused (`docs/09` U-14) and gated by
    /// [`StashManager::wants_mouse_step`] so an idle mouse never enumerates
    /// windows.
    fn on_stash_mouse_move(&mut self, pt: Point) {
        if self.paused || self.stash.is_empty() || !self.stash.wants_mouse_step(pt) {
            return;
        }
        let now_secs = self.start.elapsed().as_secs_f64();
        // The z-order decides which of overlapping peeks reveals; it is only
        // needed while nothing is revealed (a revealed window is checked on
        // every move anyway).
        let z_order = if self.stash.any_revealed() {
            Vec::new()
        } else {
            stash_z_order()
        };
        let outcome = self.stash.on_mouse_moved(pt, now_secs, &z_order);
        self.apply_hover_outcome(outcome, "hover");
    }

    /// `didActivateApplicationNotification` (docs/04 §11.7): a stashed window
    /// activated through alt-tab / the taskbar / `SetForegroundWindow` is
    /// revealed.
    fn on_stash_foreground(&mut self, foreground: WindowId) {
        if self.paused || self.stash.is_empty() {
            return;
        }
        let now_secs = self.start.elapsed().as_secs_f64();
        let z_order = stash_z_order();
        let outcome = self
            .stash
            .on_foreground(foreground, self.cursor, now_secs, &z_order);
        self.apply_hover_outcome(outcome, "foreground");
    }

    /// Applies a hover / foreground step: the frames first, then the
    /// `shiftFocusWhenStashed` focus changes (docs/04 §11.6 steps 4–6).
    fn apply_hover_outcome(&mut self, outcome: stash::HoverOutcome, trigger: &str) {
        if outcome.is_empty() {
            return;
        }
        let ok = self.run_stash_writes(&outcome.writes, None);
        for entry in &outcome.outcomes {
            tracing::debug!(trigger, outcome = entry.label(), "stash: reveal step");
        }
        if !ok {
            tracing::warn!(trigger, "stash: a reveal frame write failed");
        }
        if !self.settings.shift_focus_when_stashed {
            return;
        }
        for window in &outcome.unfocused {
            self.focus_other_window(*window);
        }
        if let Some(window) = outcome.focus
            && let Err(error) = window.focus()
        {
            actions::log_window_error(&window, None, &error);
        }
    }

    /// `unfocus(windowID)` (docs/04 §11.6): the focus of a hidden revealed
    /// window goes to the front-most window of the same screen that is not
    /// stashed, not itself, visible and not minimized.
    fn focus_other_window(&mut self, stashed: WinWindow) {
        let Some(screen) = self.stash_screen(stashed) else {
            return;
        };
        for window in loop_win::list_top_level_windows() {
            if window == stashed
                || self.stash.contains(window.id())
                || window.is_own_window()
                || !window.is_visible()
                || window.is_cloaked()
                || window.is_minimized()
            {
                continue;
            }
            if self.provider.screen_of_window(window) != Some(screen.id) {
                continue;
            }
            if let Err(error) = window.focus() {
                tracing::debug!(error = %error, "stash: could not focus the next window");
            }
            return;
        }
    }

    // -- drag snapping (M5-3, docs/05 §6) ---------------------------------

    /// The drag-snap configuration of the current settings (`docs/05` §6.1).
    pub fn snap_config(&self) -> snap::SnapConfig {
        snap::SnapConfig::from_settings(&self.settings, !self.stash.is_empty())
    }

    /// `MoveSizeStart` (`docs/05` §6.1): starts monitoring the drag of
    /// `window`, whose frame before the drag is `initial_frame`.
    ///
    /// Returns `false` — and monitors nothing — when snapping, the initial
    /// size restore and the stash are all off, so the disabled switch is a
    /// complete no-op.
    pub fn on_move_size_start(&mut self, window: WinWindow, initial_frame: Rect) -> bool {
        if self.paused || window.is_own_window() {
            return false;
        }
        let config = self.snap_config();
        let started = self.snap.begin_drag(&config, window, initial_frame);
        if started {
            tracing::debug!(
                hwnd = %format!("{:#x}", window.hwnd.0 as usize),
                ?initial_frame,
                snapping = config.window_snapping,
                "snap: drag started"
            );
        }
        started
    }

    /// One mouse move during a drag (`leftMouseDragged`, `docs/05` §6.1).
    fn on_drag_mouse_move(&mut self, pt: Point) {
        if !self.snap.is_dragging() {
            return;
        }
        if self.paused {
            if self.snap.cancel_drag() {
                let _ = self.overlay_tx.send(overlay_bridge::hide_preview());
            }
            return;
        }
        let config = self.snap_config();
        if !config.should_monitor() {
            // Every drag feature was switched off (config reload).
            if self.snap.cancel_drag() {
                let _ = self.overlay_tx.send(overlay_bridge::hide_preview());
            }
            return;
        }
        let Some(window) = self.snap.window() else {
            return;
        };
        let current = loop_win::visible_frame(window.hwnd).ok();
        let screen = self.screen_at_point(pt);
        let effects = self.snap.on_drag(&config, pt, current, screen);
        for effect in effects {
            match effect {
                snap::SnapEffect::Manipulated { window: id } => {
                    // docs/05 §6.1 step 3: dragging a window erases its records
                    // and drops it from the stash.
                    self.records.erase(id);
                    if self.stash.unmanage(id) {
                        tracing::debug!(window = id, "stash: unmanaged a dragged window");
                    }
                }
                snap::SnapEffect::RestoreSize { window, frame } => {
                    if let Err(error) = window.set_frame(frame) {
                        actions::log_window_error(&window, None, &error);
                    }
                }
                snap::SnapEffect::Preview {
                    window,
                    screen,
                    action,
                    direction,
                } => self.show_snap_preview(&window, &screen, &action, direction),
                snap::SnapEffect::ClosePreview => {
                    let _ = self.overlay_tx.send(overlay_bridge::hide_preview());
                }
            }
        }
    }

    /// `MoveSizeEnd` / `leftMouseUp` (`docs/05` §6.1): hides the preview and
    /// applies the snapped action when the window really moved.
    pub fn on_move_size_end(&mut self, window: WinWindow) {
        let config = self.snap_config();
        let final_frame = loop_win::visible_frame(window.hwnd).ok();
        let end = self.snap.end_drag(&config, final_frame);
        if end.close_preview {
            let _ = self.overlay_tx.send(overlay_bridge::hide_preview());
        }
        let Some(commit) = end.commit else {
            return;
        };
        let direction = commit.direction;
        let screen = commit.screen.id;
        let outcome = self.apply_snap_action(commit.window, &commit.action, Some(screen));
        tracing::info!(
            hwnd = %format!("{:#x}", commit.window.hwnd.0 as usize),
            ?direction,
            screen,
            ?outcome,
            "snap: applied the snapped action"
        );
    }

    /// Shows the snap preview of `action` on `screen` (`docs/05` §8.3).
    fn show_snap_preview(
        &mut self,
        window: &WinWindow,
        screen: &snap::SnapScreen,
        action: &WindowAction,
        direction: WindowDirection,
    ) {
        let screen_info = self.screen_info(screen.id).unwrap_or(ScreenInfo {
            id: screen.id,
            frame: screen.frame,
            work_area: screen.work_area,
            diagonal_inches: None,
        });
        let padding = self.padding_for(&screen_info);
        let id = window.id();
        let request = snap::PreviewRequest {
            window: id,
            props: window.props(),
            record: self.records.resolved(id),
            screen_id: screen.id,
            screen_bounds: screen.work_area,
            padding,
            action,
            size_increment: self.settings.size_increment,
            preview_padding: self.settings.preview_padding,
            main_screen_frame: self
                .screens
                .first()
                .map_or(screen.work_area, |main| main.work_area),
        };
        let frame = snap::preview_frame(&request);
        match overlay_bridge::show_preview(frame, action, &self.settings) {
            Some(message) => {
                let _ = self.overlay_tx.send(overlay_bridge::set_style(
                    &self.settings,
                    StyleSnapshot::from_system().high_contrast,
                ));
                let _ = self.overlay_tx.send(message);
                tracing::debug!(?direction, ?frame, "snap: preview");
            }
            None => {
                let _ = self.overlay_tx.send(overlay_bridge::hide_preview());
            }
        }
    }

    /// Applies a snapped action to `window` on `screen_id`: the same path as a
    /// session action (excluded apps, UIPI reporting, `onWindowResized`), with
    /// a fresh resize context for the dragged window.
    pub fn apply_snap_action(
        &mut self,
        window: WinWindow,
        action: &WindowAction,
        screen_id: Option<ScreenId>,
    ) -> ApplyOutcome {
        if self.session.is_active {
            // A loop session owns the resize context; do not disturb it.
            tracing::debug!("snap: a loop session is open; skipping the snap action");
            return ApplyOutcome::NoOp;
        }
        if let Some(message) = actions::excluded_app_message(&window, &self.settings) {
            tracing::warn!(
                hwnd = %format!("{:#x}", window.hwnd.0 as usize),
                "{message}"
            );
            return ApplyOutcome::Failed;
        }
        if self.screens.is_empty() {
            self.refresh_screens();
        }
        let screen = screen_id
            .and_then(|id| self.screen_info(id))
            .or_else(|| self.stash_screen(window))
            .or_else(|| self.screens.first().copied());
        let Some(screen) = screen else {
            return ApplyOutcome::Failed;
        };
        let id = window.id();
        let props = window.props();
        let record = self.records.resolved(id);
        let padding = self.padding_for(&screen);
        {
            let ctx = &mut self.session.context;
            ctx.size_increment = self.settings.size_increment;
            ctx.preview_padding = self.settings.preview_padding;
            ctx.set_main_screen_frame(screen.frame);
            ctx.set_other_window_frames(Vec::new());
            ctx.commit_window_target(Some(id), Some(props), Some(record), Some(props.frame));
            ctx.set_screen(Some(screen.id), screen.work_area, padding);
            ctx.set_action(action.clone(), None);
            ctx.last_applied_frame = None;
        }
        self.last_applied_action = Some(action.clone());
        let outcome = {
            let mut request = ApplyRequest {
                settings: &self.settings,
                resolver: &self.link_resolver,
                records: &mut self.records,
                window: Some(window),
                context: &mut self.session.context,
                action: action.clone(),
                animator: &mut self.animation,
            };
            self.applier.apply(&mut request)
        };
        // M6-2: an animated snap resize is stepped like any other resize.
        self.schedule_animation_tick();
        if outcome == ApplyOutcome::AccessDenied {
            let hwnd = Some(window.hwnd.0 as usize as u64);
            let exe = window.process_path().map(|path| path.display().to_string());
            self.ux.report_uipi_refusal(hwnd, exe.as_deref());
        }
        if !matches!(outcome, ApplyOutcome::Failed | ApplyOutcome::AccessDenied) {
            let record = self.records.resolved(id);
            self.session.context.refresh(Some(props), Some(record));
            self.on_window_resized(action, window, Some(screen.id));
        }
        outcome
    }

    /// The screen under `pt`, refreshing the cached screen list when needed.
    fn screen_at_point(&mut self, pt: Point) -> Option<snap::SnapScreen> {
        if self.screens.is_empty() {
            self.refresh_screens();
        }
        screen_at(&self.screens, pt)
            .and_then(|id| self.screen_info(id))
            .map(|screen| snap::SnapScreen {
                id: screen.id,
                frame: screen.frame,
                work_area: screen.work_area,
            })
    }

    // -- autostart (M5-6, docs/06 §10.4) ----------------------------------

    /// `LaunchAtLoginManager.start()` (`docs/06` §10.4, §15 decision 17):
    /// reconciles `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Loop`
    /// with `launchAtLogin` for the running executable.
    ///
    /// Idempotent: `loop_win::registry::sync_autostart` only writes or deletes
    /// the value when the stored state differs (a `Run` entry pointing at
    /// another `Loop4Win.exe` counts as disabled and is rewritten). Called on
    /// startup and after every `settings.json` reload; it does nothing while
    /// [`Self::autostart_sync`] is off (unit tests).
    pub fn sync_autostart(&mut self) -> Option<loop_win::registry::AutostartAction> {
        if !self.autostart_sync {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        self.sync_autostart_for(&exe)
    }

    /// [`Self::sync_autostart`] for an explicit executable path: the settings
    /// page can call `loop_win::registry::sync_autostart` directly to apply the
    /// toggle before the daemon reloads.
    pub fn sync_autostart_for(
        &mut self,
        exe: &Path,
    ) -> Option<loop_win::registry::AutostartAction> {
        match loop_win::registry::sync_autostart(self.settings.launch_at_login, exe) {
            Ok(action) => {
                if action != loop_win::registry::AutostartAction::None {
                    tracing::info!(
                        ?action,
                        enabled = self.settings.launch_at_login,
                        exe = %exe.display(),
                        "autostart: reconciled the Run value"
                    );
                }
                Some(action)
            }
            Err(error) => {
                tracing::warn!(exe = %exe.display(), "autostart: {error:#}");
                None
            }
        }
    }

    /// Switches the session to another screen (`M3-5`).
    ///
    /// Uses `screen_order` with `targetScreen` semantics (`docs/03` §7.2.2-7.2.3)
    /// and rebuilds the action with `action_after_screen_switch` (§7.2.6) so the
    /// window keeps its proportional frame on the new screen.
    fn switch_screen(&mut self, direction: WindowDirection) -> Option<WindowAction> {
        if self.screens.len() < 2 {
            self.refresh_screens();
        }
        let entries: Vec<ScreenEntry> = self
            .screens
            .iter()
            .map(|screen| (screen.id, screen.frame))
            .collect();
        if entries.len() < 2 {
            return None;
        }
        let window_frame = self
            .session
            .context
            .last_applied_frame
            .or_else(|| self.session.context.resolved_props.map(|props| props.frame))
            .unwrap_or(Rect::ZERO);
        let current = self
            .session
            .context
            .screen_id
            .filter(|id| entries.iter().any(|(screen, _)| screen == id))
            .or_else(|| screen_order::screen_containing(&entries, window_frame))?;
        let clockwise = matches!(self.settings.screen_order, ScreenOrder::Clockwise);
        let ordered = screen_order::ordered(&entries, clockwise);
        // `canRestartCycle` is true by default (`docs/03` §7.2.2, §7.2.5).
        let target = match direction {
            WindowDirection::NextScreen => screen_order::next_screen(&ordered, current, true),
            WindowDirection::PreviousScreen => {
                screen_order::previous_screen(&ordered, current, true)
            }
            WindowDirection::LeftScreen => {
                screen_order::directional_screen(&entries, current, NavDirection::Left, true)
            }
            WindowDirection::RightScreen => {
                screen_order::directional_screen(&entries, current, NavDirection::Right, true)
            }
            WindowDirection::TopScreen => {
                screen_order::directional_screen(&entries, current, NavDirection::Top, true)
            }
            WindowDirection::BottomScreen => {
                screen_order::directional_screen(&entries, current, NavDirection::Bottom, true)
            }
            _ => None,
        }?;
        if target == current {
            return None;
        }
        let target_screen = self.screen_info(target)?;
        let recorded = self
            .session
            .window
            .and_then(|window| self.records.get_current_action(window.id()));
        let old_bounds = self.session.context.bounds;
        let old_padding = self.session.context.padding;
        let action = screen_order::action_after_screen_switch(
            recorded.as_ref(),
            window_frame,
            old_bounds,
            &old_padding,
        );
        let padding = self.padding_for(&target_screen);
        self.session
            .context
            .set_screen(Some(target_screen.id), target_screen.work_area, padding);
        Some(action)
    }

    // -- indicators (lane L3 seam) -----------------------------------------

    /// Pushes the radial menu / preview state for the current selection through
    /// lane L3's `daemon::overlay_bridge`
    /// (`WindowActionIndicatorService.openAndUpdate`, `docs/05` §7.6).
    fn update_indicators(&mut self) {
        let action = self.session.context.action.clone();
        if self.hide_on_no_selection() && action.direction == WindowDirection::NoSelection {
            self.hide_indicators();
            return;
        }
        let slots = self.radial_actions();
        let parent_id = self
            .session
            .context
            .parent_action
            .as_ref()
            .map(|action| action.id);
        let selected = self
            .radial_slot
            .filter(|index| *index < slots.len())
            .or_else(|| {
                slots
                    .iter()
                    .position(|slot| slot.id == action.id || Some(slot.id) == parent_id)
            });
        tracing::debug!(
            direction = ?action.direction,
            action_id = %action.id,
            parent_id = ?parent_id,
            selected,
            "radial indicator update"
        );
        let center = self.radial_center();
        let target_frame = if action.direction.has_target_frame() {
            Some(self.session.context.get_target_frame().padded).filter(|frame| frame.area() > 0.0)
        } else {
            None
        };
        let session = overlay_bridge::OverlaySession {
            settings: &self.settings,
            high_contrast: StyleSnapshot::from_system().high_contrast,
            center,
            radial_actions: &slots,
            selected,
            action: &action,
            target_frame,
        };
        for message in overlay_bridge::overlay_messages_for_session(&session) {
            self.send_overlay(message);
        }
    }

    fn hide_indicators(&self) {
        self.send_overlay(OverlayMsg::HideAll);
    }

    fn send_overlay(&self, message: OverlayMsg) {
        if self.overlay_tx.send(message).is_err() {
            tracing::debug!("overlay thread is gone; message dropped");
        }
    }

    /// Radial menu slots in display order (last slot = centre, `docs/05` §7.3).
    fn radial_actions(&self) -> Vec<WindowAction> {
        self.link_resolver
            .radial_menu_actions
            .iter()
            .filter_map(|slot| slot.resolved_action(&self.link_resolver))
            .collect()
    }

    fn radial_center(&self) -> Point {
        if self.settings.lock_radial_menu_to_center {
            self.session.context.bounds.center()
        } else {
            self.session.initial_mouse
        }
    }

    // -- input: keyboard and mouse (`daemon::input`, lane L2) --------------

    /// Feeds one low-level keyboard event through `input::InputState`
    /// (`docs/05` §1-§2) and applies the returned outcomes.
    pub fn on_key(&mut self, event: KeyEvent) {
        self.publish_snapshot();
        let snapshot = self.snapshot.load();
        let outcomes = self.input.handle_key(&snapshot, event);
        self.apply_input_outcomes(&outcomes);
    }

    /// Fires the input timers (`triggerDelay`, `triggerKeyTimeout`,
    /// double-click) and the middle-click timer.
    pub fn on_input_timer(&mut self) {
        let snapshot = self.snapshot.load();
        let now_ms = self.now_ms();
        let mut outcomes = self.input.on_timer(&snapshot, now_ms);
        outcomes.extend(self.middle_click.on_timer(now_ms));
        self.input_deadline_ms = None;
        self.apply_input_outcomes(&outcomes);
    }

    /// Milliseconds on the input clock (`KeyEvent::at_ms`).
    fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Queues the next `DaemonMsg::InputTimer` for the earliest pending input
    /// deadline, so the coordinator loop never sleeps.
    fn schedule_input_timer(&mut self) {
        let next = match (
            self.input.next_deadline(),
            self.middle_click.next_deadline_ms(),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let Some(deadline) = next else {
            self.input_deadline_ms = None;
            return;
        };
        if self.input_deadline_ms == Some(deadline) {
            return;
        }
        self.input_deadline_ms = Some(deadline);
        let delay = Duration::from_millis(deadline.saturating_sub(self.now_ms()).max(1));
        self.schedule(Instant::now() + delay, DaemonMsg::InputTimer);
    }

    /// Queues the next `DaemonMsg::AnimationTick` for a running
    /// `animateWindowResizes` tween (`M6-2`), so the coordinator loop never
    /// sleeps while the frame animates.
    fn schedule_animation_tick(&mut self) {
        let deadline = self.animation.pending_deadline();
        if deadline.is_none() {
            self.animation_deadline = None;
            return;
        }
        if deadline == self.animation_deadline {
            return;
        }
        self.animation_deadline = deadline;
        if let Some(at) = deadline {
            self.schedule(at, DaemonMsg::AnimationTick);
        }
    }

    /// One frame of a running resize tween (`DaemonMsg::AnimationTick`, M6-2).
    fn on_animation_tick(&mut self) {
        self.animation_deadline = None;
        match self.animation.step(Instant::now()) {
            animation::AnimationStep::Advanced { .. } => self.schedule_animation_tick(),
            animation::AnimationStep::Finished { .. } | animation::AnimationStep::Idle => {}
        }
    }

    /// Applies the outcomes lane L2 returned (`docs/05` §1.6 `performKeybind`).
    fn apply_input_outcomes(&mut self, outcomes: &[InputOutcome]) {
        let snapshot = self.snapshot.load();
        for outcome in outcomes {
            match outcome {
                // Swallowing happens inline on the hook thread; nothing to do.
                InputOutcome::Swallow | InputOutcome::Pass | InputOutcome::Ignore => {}
                // The pending deadline is picked up by `schedule_input_timer`.
                InputOutcome::DelayedOpen { .. } | InputOutcome::CancelDelayedOpen => {}
                InputOutcome::OpenLoop {
                    keybind_index,
                    source,
                    action,
                    reverse_cycle,
                    bypassed,
                } => {
                    let selection = selection_from_keybind(
                        snapshot.as_ref(),
                        *keybind_index,
                        action.clone(),
                        *reverse_cycle,
                        *bypassed,
                    );
                    self.open_loop(*source, selection);
                }
                InputOutcome::ChangeSelection {
                    keybind_index,
                    action,
                    reverse_cycle,
                    bypassed,
                } => {
                    let selection = selection_from_keybind(
                        snapshot.as_ref(),
                        *keybind_index,
                        action.clone(),
                        *reverse_cycle,
                        *bypassed,
                    );
                    self.change_action(selection, ActionSource::Keybind);
                }
                InputOutcome::CycleNext => self.advance_active_cycle(snapshot.as_ref(), false),
                InputOutcome::CyclePrevious => self.advance_active_cycle(snapshot.as_ref(), true),
                InputOutcome::CloseLoop => self.close_loop(false),
                InputOutcome::CancelLoop => self.close_loop(true),
            }
        }
        self.schedule_input_timer();
    }

    /// `CycleNext` / `CyclePrevious`: re-runs the active cycle keybind so the
    /// cycle coordinator proposes the next step (`docs/05` §2-5).
    fn advance_active_cycle(&mut self, snapshot: &HookSnapshot, reverse: bool) {
        let Some(index) = self.input.active_keybind() else {
            return;
        };
        let Some(keybind) = snapshot.keybind(index) else {
            return;
        };
        let Some(action) = keybind.resolved_action(&self.link_resolver) else {
            return;
        };
        let mut selection = Selection::new(action);
        selection.keys = fold_sides(&keybind.keys);
        selection.reverse_cycle_with_shift = reverse;
        selection.bypassed_trigger_key = keybind.bypass_trigger_key;
        self.change_action(selection, ActionSource::Keybind);
    }

    /// Handles a mouse move: drag snapping (`M5-3`, `docs/05` §6), the stash
    /// hover reveal (`M5-4`, `docs/04` §11.7), the right-drag radial gesture
    /// (`M6-6`, `docs/09` U-04) and radial selection while a session is open
    /// (`docs/05` §3.3, `input::MouseRadialState`).
    pub fn on_mouse_move(&mut self, pt: Point, injected: bool) {
        self.cursor = pt;
        if injected {
            return;
        }
        // M5-3: every move during a `MoveSizeStart` drag feeds the snap state
        // machine (`leftMouseDragged`, docs/05 §6.1).
        self.on_drag_mouse_move(pt);
        if !self.session.is_active {
            // M6-6: with the right button held, the gesture opens the radial
            // menu once the travel reaches 16 px (`RightDragState`).
            match self.right_drag.mouse_move(pt) {
                RightDragEvent::Open { .. } => {
                    // `open_loop` publishes the snapshot, which arms the
                    // right-button release swallow (`right_drag_active`).
                    self.open_loop(TriggerSource::Mouse, Selection::trigger_only());
                    return;
                }
                // Armed but still below the threshold: not a stash hover.
                _ if self.right_drag.is_dragging() => return,
                _ => {}
            }
            // M5-4: the stash hover triggers (docs/04 §11.7). They are not
            // armed while a loop session is open.
            self.on_stash_mouse_move(pt);
            return;
        }
        // `disableCursorInteraction` off: the cursor never selects (M4-4).
        let snapshot = self.snapshot.load();
        let Some(selection) = self.mouse.update_mouse_checked(&snapshot, pt) else {
            return;
        };
        if let Some(slot) = selection.slot {
            self.radial_slot = Some(slot);
        } else {
            self.radial_slot = None;
        }
        if !selection.changed {
            return;
        }
        self.left_click_applied = None;
        self.change_action(Selection::new(selection.action), ActionSource::Mouse);
    }

    /// Handles a mouse button event: the middle-click trigger (`docs/05` §4),
    /// the left-click advance (`docs/05` §3.5) and the right-drag radial
    /// gesture (`M6-6`, `docs/09` U-04).
    pub fn on_mouse_button(&mut self, down: bool, button: MouseButton, pt: Point, injected: bool) {
        self.cursor = pt;
        if injected {
            return;
        }
        self.publish_snapshot();
        match button {
            MouseButton::Middle => {
                let snapshot = self.snapshot.load();
                let session_open = self.session.is_active;
                let outcomes = self.middle_click.handle(
                    snapshot.as_ref(),
                    down,
                    button,
                    injected,
                    session_open,
                    self.now_ms(),
                );
                // A middle release only closes a session it opened itself.
                let owned = down
                    || (session_open && self.session.triggered_by == TriggerSource::MiddleClick);
                if owned {
                    self.apply_input_outcomes(&outcomes);
                } else {
                    self.schedule_input_timer();
                }
            }
            MouseButton::Left if down => self.on_left_click(),
            MouseButton::Right => self.on_right_button(down, pt),
            _ => {}
        }
    }

    /// Right button (`M6-6`, `docs/09` U-04). With `rightDragGesture` off
    /// (default) the right button is never hooked: nothing is tracked and the
    /// events reach the foreground app untouched. With it on, a press arms the
    /// gesture, a move of at least 16 px opens the radial menu
    /// ([`Self::on_mouse_move`]) and the release applies the selected action
    /// through [`Self::close_loop`]; a shorter press is an ordinary right click.
    fn on_right_button(&mut self, down: bool, pt: Point) {
        if !self.settings.right_drag_gesture {
            self.right_drag.reset();
            return;
        }
        if down {
            self.right_drag
                .button_down(true, self.session.is_active, pt);
            return;
        }
        if let RightDragEvent::Apply { .. } = self.right_drag.button_up(pt) {
            // `closeLoop` (`docs/05` §1.7): applies the selection when the
            // preview is on, otherwise just closes.
            self.close_loop(false);
        }
        // The release swallow follows the gesture state (`right_drag_active`).
        self.publish_snapshot();
    }

    /// `activateNextCycleAction` (`docs/05` §3.5): a hovered repeatable action
    /// is applied, a cycle step advances, everything else falls through.
    ///
    /// While the loop is open a left click also applies the selected action
    /// immediately (so clicking in a direction visibly snaps the window there,
    /// matching the user-facing Loop workflow); the trigger release still
    /// applies the final selection as usual.
    fn on_left_click(&mut self) {
        if !self.session.is_active || !self.snapshot.load().cursor_interaction_enabled {
            return;
        }
        let action = self.session.context.action.clone();
        let applies_immediately = !action.direction.is_no_op()
            && action.direction != WindowDirection::NoSelection
            && action.direction != WindowDirection::Cycle;
        let cycle_parent = self
            .session
            .context
            .parent_action
            .clone()
            .filter(|parent| parent.direction == WindowDirection::Cycle);
        // `canSelectNextCycleitem`: the selection is a step of an open cycle.
        let can_select_next = cycle_parent.is_some();
        match self
            .mouse
            .activate_next_cycle(self.session.is_active, can_select_next)
        {
            LeftClickOutcome::Forward => {
                if applies_immediately {
                    self.apply_current_action();
                    self.left_click_applied = Some(self.session.context.action.id.to_string());
                }
            }
            LeftClickOutcome::ApplyAction(_) => {
                self.apply_current_action();
                self.left_click_applied = Some(self.session.context.action.id.to_string());
            }
            LeftClickOutcome::AdvanceCycle => {
                if let Some(cycle) = cycle_parent {
                    let step_id = self.session.context.action.id.to_string();
                    if self.left_click_applied.as_deref() == Some(step_id.as_str()) {
                        // Second click on the same cycle step: advance the cycle
                        // and apply the next step.
                        self.change_action(Selection::new(cycle), ActionSource::Keybind);
                        self.apply_current_action();
                        self.left_click_applied = Some(self.session.context.action.id.to_string());
                    } else {
                        // First click applies the action currently shown by the
                        // preview (the selected direction), so the window moves
                        // where the user pointed instead of skipping a step.
                        self.apply_current_action();
                        self.left_click_applied = Some(step_id);
                    }
                } else if applies_immediately {
                    self.apply_current_action();
                    self.left_click_applied = Some(self.session.context.action.id.to_string());
                }
            }
        }
    }

    // -- touchpad gestures (M6-1, docs/05 §5.11) ---------------------------

    /// Registers the touchpad raw input (`enableGestures`). While the setting
    /// is off nothing is registered at all (`docs/09` U-12 §5).
    pub fn spawn_raw_input(&mut self) -> anyhow::Result<()> {
        if !self.settings.enable_gestures {
            tracing::debug!("enableGestures is off: touchpad raw input is not registered");
            return Ok(());
        }
        if self.raw_input.is_some() {
            return Ok(());
        }
        let touchpad = raw_input::Touchpad::spawn(self.tx.clone())?;
        self.raw_input = Some(touchpad);
        tracing::info!(
            gestures = self.settings.gestures.len(),
            "touchpad raw input registered (enableGestures)"
        );
        Ok(())
    }

    /// Follows an `enableGestures` change on a settings reload (`M6-1`).
    fn sync_raw_input(&mut self) {
        if self.settings.enable_gestures {
            if self.raw_input.is_none()
                && let Err(error) = self.spawn_raw_input()
            {
                tracing::warn!("touchpad raw input unavailable: {error:#}");
            }
            return;
        }
        if let Some(mut touchpad) = self.raw_input.take() {
            touchpad.shutdown();
            tracing::info!("enableGestures is off: touchpad raw input released");
        }
        self.gestures.reset();
    }

    /// Feeds one decoded touchpad frame to the gesture state machine
    /// (`docs/05` §5.10, §5.11).
    pub fn on_gesture_frame(&mut self, frame: &TouchFrame) {
        if self.paused || !self.settings.enable_gestures {
            self.gestures.reset();
            return;
        }
        let context = self.gesture_stroke_context();
        let outcome = self
            .gestures
            .process_frame(frame, &context, &self.settings.gestures);
        match outcome {
            GestureOutcome::None => {}
            GestureOutcome::Fire {
                binding,
                reverse,
                repeat,
            } => self.on_gesture_fire(&binding, reverse, repeat),
            GestureOutcome::End {
                finger_count_increased,
            } => {
                if self.session.is_active && self.session.triggered_by == TriggerSource::Gesture {
                    // `endStroke` (`docs/05` §5.10): more fingers force-close Loop.
                    self.close_loop(finger_count_increased);
                }
            }
        }
    }

    /// The stroke context of a gesture starting now (`docs/05` §5.7): the
    /// cursor at the stroke start decides the title bar activation zone and
    /// whether the window belongs to an excluded app.
    fn gesture_stroke_context(&self) -> StrokeContext {
        let cursor = self.cursor;
        let target = self.provider.target_window(&self.settings, cursor);
        let started_in_titlebar = target.is_some_and(|target| {
            gestures::cursor_in_titlebar(
                cursor,
                target.props.frame,
                self.settings.gesture_titlebar_height,
            )
        });
        let started_over_excluded_app = target.is_some_and(|target| {
            actions::is_excluded_app(&target.window, &self.settings.excluded_apps)
        });
        StrokeContext {
            started_in_titlebar,
            started_over_excluded_app,
            has_target_window: target.is_some(),
            loop_already_open: self.session.is_active,
        }
    }

    /// Runs a fired gesture binding: the radial menu gesture opens Loop, every
    /// other gesture applies its resolved action (`docs/05` §5.5, §5.6).
    fn on_gesture_fire(&mut self, binding: &GestureBinding, reverse: bool, repeat: bool) {
        let selection = match &binding.action {
            GestureAction::RadialMenuActions => Selection::trigger_only(),
            GestureAction::SingleAction { .. } => {
                match binding.resolved_action(&self.link_resolver) {
                    Some(action) => Selection {
                        reverse_cycle_with_shift: reverse,
                        ..Selection::new(action)
                    },
                    None => {
                        tracing::warn!(
                            gesture = %binding.display_name(),
                            "gesture binding has no resolvable action"
                        );
                        return;
                    }
                }
            }
        };
        let opened = self.open_loop(TriggerSource::Gesture, selection);
        tracing::debug!(
            gesture = %binding.display_name(),
            reverse,
            repeat,
            opened,
            "touchpad gesture fired"
        );
    }
    // -- window events (M3-8) ----------------------------------------------
    /// Handles a `SetWinEventHook` event.
    ///
    /// `EVENT_SYSTEM_MOVESIZESTART/END` drive drag snapping (`M5-3`,
    /// `docs/05` §6.1) and `EVENT_SYSTEM_FOREGROUND` drives the stash reveal on
    /// activation (`M5-4`, `docs/04` §11.7).
    pub fn on_win_event(&mut self, event: WinEvent) {
        match event {
            WinEvent::Destroy { hwnd } => {
                let window = WinWindow::new(hwnd);
                let id = window.id();
                let window = (!hwnd.is_invalid()).then_some(window);
                self.on_window_destroyed(id, window);
            }
            WinEvent::Foreground { hwnd } => {
                let window = WinWindow::new(hwnd);
                if window.is_valid() && !window.is_own_window() {
                    self.on_stash_foreground(window.id());
                }
                // Own-window input isolation (docs/09 U-15): keep the published
                // snapshot's `own_window_focused` in sync with the real foreground.
                self.publish_snapshot();
            }
            WinEvent::MoveSizeStart { hwnd } => {
                let window = WinWindow::new(hwnd);
                if window.is_valid() {
                    // The frame before the drag: the visible frame, else the
                    // window rect snapshot (`docs/05` §6.1 `initialWindowFrame`).
                    let frame = loop_win::visible_frame(window.hwnd)
                        .unwrap_or_else(|_| window.props().frame);
                    self.on_move_size_start(window, frame);
                }
            }
            WinEvent::MoveSizeEnd { hwnd } => {
                let window = WinWindow::new(hwnd);
                if window.is_valid() {
                    self.on_move_size_end(window);
                }
            }
        }
    }

    /// `EVENT_OBJECT_DESTROY` cleanup (`M3-8`, `docs/02` §7.4).
    ///
    /// Clears the window's records, cycle progress, fullscreen state and
    /// `WindowRegistry` mapping, and closes the session when the destroyed
    /// window was its target.
    pub fn on_window_destroyed(&mut self, id: WindowId, window: Option<WinWindow>) {
        self.records.erase(id);
        if let Some(window) = window {
            loop_win::win_ops::clear_fullscreen_state(window.hwnd);
            self.registry.on_destroyed(window.hwnd);
        }
        self.session.context.cycle_coordinator.remove_window(id);
        // docs/04 §11.2: a destroyed window leaves the stash.
        if self.stash.unmanage(id) {
            tracing::debug!("stash: unmanaged a destroyed window");
        }
        if self.session.window.is_some_and(|target| target.id() == id) {
            tracing::debug!("loop: target window destroyed; closing session");
            self.close_loop(true);
        }
        if self.session.context.window == Some(id) {
            self.session.context.window = None;
        }
        // M5-3: a destroyed window cannot be dragged any more; drop the drag
        // state and hide a preview that is still showing.
        if self.snap.window().is_some_and(|dragged| dragged.id() == id) && self.snap.cancel_drag() {
            let _ = self.overlay_tx.send(overlay_bridge::hide_preview());
        }
    }

    // -- settings ----------------------------------------------------------

    /// Reloads `settings.json` (`DaemonMsg::ConfigReloaded`, M4-6).
    ///
    /// Unlike the startup `load_settings`, a file that cannot be read or
    /// parsed is never backed up and never falls back to the defaults: it is
    /// retried once after [`RELOAD_RETRY_MS`] and then the previous valid
    /// settings are kept (`ux_notify::plan_reload`). A removed file is the
    /// "Reset to defaults" path and applies the default settings.
    pub fn reload_settings(&mut self) {
        let settings = match self.reload.plan(&self.settings_path) {
            ReloadPlan::Apply { settings, .. } => *settings,
            ReloadPlan::Retry => {
                let delay = Duration::from_millis(RELOAD_RETRY_MS);
                self.schedule(Instant::now() + delay, DaemonMsg::ConfigReloaded);
                return;
            }
            // The reason was already logged by `plan_reload`.
            ReloadPlan::KeepPrevious => return,
        };
        tracing::info!(
            path = %self.settings_path.display(),
            keybinds = settings.keybinds.len(),
            gestures = settings.gestures.len(),
            radial = settings.radial_menu_actions.len(),
            "settings reloaded"
        );
        self.settings = settings;
        self.link_resolver = self.settings.link_resolver();
        self.snapshot_base = HookSnapshot::from_settings(&self.settings);
        // M6-2: re-read `SPI_GETCLIENTAREAANIMATION`; turning it off cancels a
        // running resize tween and falls back to the instant frame write.
        self.animation
            .set_system_animations(loop_win::registry::client_area_animations_enabled());
        self.rebuild_key_lookup();
        self.publish_snapshot();
        self.ux.note_gestures(&self.settings);
        // M6-1: `enableGestures` registers or releases the touchpad raw input.
        self.sync_raw_input();
        self.watcher_state.dirty = false;
        self.watcher_state.reloads = self.watcher_state.reloads.saturating_add(1);
        if self.session.is_active {
            self.update_indicators();
        }
        // `hideMenuBarIcon` follows the reloaded settings (`docs/09` U-08).
        self.apply_tray_visibility();
        // Keep the tray brand mark tinted with the configured accent (`docs/09` U-22).
        self.sync_tray_accent();
        // M5-4: `onConfigurationChanged` (docs/04 §11.9) — the peek size may
        // have changed, so every stashed window gets its frames recomputed.
        self.on_stash_configuration_changed();
        // M5-6: `launchAtLogin` writes/deletes the `Run` value (`docs/06` §10.4).
        self.sync_autostart();
    }

    /// Rebuilds the `action → keybind keys` lookup the cycle coordinator uses
    /// (`docs/04` §9.6).
    fn rebuild_key_lookup(&mut self) {
        let mut lookup = Vec::new();
        for keybind in &self.settings.keybinds {
            let Some(action) = keybind.resolved_action(&self.link_resolver) else {
                continue;
            };
            let keys: HashSet<KeyCode> = fold_sides(&keybind.keys).into_iter().collect();
            lookup.push((action, keys));
        }
        self.key_lookup = lookup;
        let table = self.key_lookup.clone();
        self.session.context.set_cycle_keys(move |action| {
            table
                .iter()
                .find(|(candidate, _)| candidate.id == action.id)
                .map(|(_, keys)| keys.clone())
                .unwrap_or_default()
        });
    }

    /// Publishes the hook snapshot the hook thread reads (`docs/02` §2).
    ///
    /// The base snapshot is rebuilt from `settings` on load and reload; the
    /// published copy carries the session flag (`session_open`) and the tray
    /// pause flag (`enabled` is `false` while paused, `docs/09` U-14).
    fn publish_snapshot(&mut self) {
        let own_window_focused = loop_win::window_list::raw_foreground_window()
            .is_some_and(|window| window.is_own_window());
        let snapshot = self
            .snapshot_base
            .clone()
            .with_session_open(self.session.is_active)
            .with_enabled(!self.paused)
            .with_own_window_focused(own_window_focused)
            // M6-6: the hook swallows the right-button release only while a
            // right-drag gesture has the radial menu open (`docs/09` U-04).
            .with_right_drag_active(self.right_drag.swallows_release());
        self.snapshot.store(snapshot);
    }

    fn refresh_screens(&mut self) {
        let screens = self.provider.screens();
        if !screens.is_empty() {
            self.screens = screens;
        }
    }

    fn screen_info(&self, id: ScreenId) -> Option<ScreenInfo> {
        self.screens.iter().find(|screen| screen.id == id).copied()
    }

    fn padding_for(&self, screen: &ScreenInfo) -> PaddingConfiguration {
        configured_padding(
            self.settings.enable_padding,
            self.settings.padding,
            screen.diagonal_inches,
            self.settings.padding_minimum_screen_size,
        )
    }

    // -- event loop --------------------------------------------------------

    /// Queues `msg` for delivery at `at` (never sleeps the coordinator thread).
    pub fn schedule(&mut self, at: Instant, msg: DaemonMsg) {
        self.seq = self.seq.wrapping_add(1);
        self.delayed.push(Reverse(Scheduled {
            at,
            seq: self.seq,
            msg,
        }));
    }

    /// Schedules the startup update check (`DaemonMsg::UpdateCheck`)
    /// [`crate::update_flow::UPDATE_CHECK_DELAY`] from now.
    ///
    /// Pending/running checks are deduplicated: the daemon startup schedule and
    /// a concurrent manual launch (IPC `internal/update-check`) result in one
    /// check. After a check finished, the next manual launch can schedule a new
    /// one, so Cancel is asked again on the next trigger.
    pub fn schedule_update_check(&mut self) {
        self.schedule_update_check_at(Instant::now() + crate::update_flow::UPDATE_CHECK_DELAY);
    }

    /// Schedules the update check at an explicit deadline (also used by
    /// [`run_daemon`] so the 10 seconds count from process startup).
    pub fn schedule_update_check_at(&mut self, at: Instant) {
        if self.update_check_scheduled || self.update_check_running {
            return;
        }
        self.update_check_scheduled = true;
        self.schedule(at, DaemonMsg::UpdateCheck);
    }

    /// Starts the background startup update flow (`M6-3`): the check, the
    /// prompt and the install all run on their own thread so the coordinator
    /// never blocks or sleeps; the result comes back as
    /// `DaemonMsg::UpdateFlowFinished`.
    fn on_update_check(&mut self) {
        self.update_check_scheduled = false;
        if self.update_check_running {
            tracing::debug!("update check already running; skipping");
            return;
        }
        if !self.settings.updates_enabled || updater::skip_update_check() {
            tracing::debug!("update check disabled; skipping");
            return;
        }
        self.update_check_running = true;
        let policy = UpdatePolicy::from(&self.settings);
        let language = self.settings.language.clone();
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new()
            .name("loop4win-update".into())
            .spawn(move || {
                let event = crate::update_flow::run_startup_update(
                    policy,
                    &language,
                    CurrentVersion::current(),
                    InstallLayout::default_layout(),
                );
                let _ = tx.send(DaemonMsg::UpdateFlowFinished(event));
            });
        match spawned {
            Ok(handle) => self.update_thread = Some(handle),
            Err(error) => {
                tracing::warn!("cannot start the update check thread: {error}");
                self.update_check_running = false;
            }
        }
    }

    /// Handles the result of the background startup update flow.
    ///
    /// Only `Installed` restarts the daemon, and only when the replacement
    /// process could be spawned: if the spawn fails this daemon keeps running.
    /// Every other result is logged and ignored (no dialog, no state change).
    fn on_update_flow_finished(&mut self, event: UpdateFlowEvent) {
        self.update_check_running = false;
        if let Some(handle) = self.update_thread.take() {
            let _ = handle.join();
        }
        let restart = update_flow_should_restart(&event);
        match event {
            UpdateFlowEvent::Disabled => {
                tracing::debug!("update check disabled; nothing to do");
            }
            UpdateFlowEvent::UpToDate { latest } => {
                tracing::info!(%latest, "update check: Loop4Win is up to date");
            }
            UpdateFlowEvent::NoAsset { version } => {
                tracing::info!(%version, "update check: no installer asset for this platform");
            }
            UpdateFlowEvent::Declined { version } => {
                tracing::info!(%version, "update check: the update was declined");
            }
            UpdateFlowEvent::Failed { message } => {
                tracing::warn!("update flow failed: {message}");
            }
            UpdateFlowEvent::Installed {
                version,
                install_dir,
            } => {
                tracing::info!(
                    %version,
                    dir = %install_dir.display(),
                    "update installed; restarting the daemon"
                );
                if restart {
                    self.restart_after_update(&install_dir);
                }
            }
        }
    }

    /// Spawns the freshly installed daemon and stops this one. When the
    /// replacement cannot be started this daemon keeps running (the update is
    /// picked up on the next manual restart).
    fn restart_after_update(&mut self, install_dir: &Path) {
        match spawn_restarted_daemon(install_dir) {
            Ok(()) => {
                tracing::info!("restarted daemon launched; stopping this daemon");
                self.running = false;
            }
            Err(error) => {
                tracing::warn!(
                    "cannot restart the updated daemon: {error:#}; keeping this one running"
                );
            }
        }
    }

    /// Handles one message (public so tests can drive the state machine).
    pub fn handle_message(&mut self, message: DaemonMsg) {
        match message {
            DaemonMsg::Key {
                down,
                vk,
                scan,
                extended,
                injected,
                repeat,
            } => {
                let injected = injected && !accept_injected_for_tests();
                let event = KeyEvent::new(down, vk, scan, extended, injected, repeat)
                    .with_time(self.now_ms());
                self.on_key(event);
            }
            DaemonMsg::MouseMove { pt, injected } => {
                self.on_mouse_move(pt, injected && !accept_injected_for_tests());
            }
            DaemonMsg::MouseButton {
                down,
                button,
                pt,
                injected,
            } => self.on_mouse_button(down, button, pt, injected && !accept_injected_for_tests()),
            DaemonMsg::Gesture(frame) => self.on_gesture_frame(&frame),
            DaemonMsg::WinEvent(event) => self.on_win_event(event),
            DaemonMsg::ConfigReloaded => {
                self.watcher_state.dirty = true;
                self.reload_settings();
            }
            DaemonMsg::Ipc { request, reply } => {
                let response = self.handle_ipc(&request);
                if reply.send(response).is_err() {
                    tracing::debug!("ipc client went away before the reply was written");
                }
            }
            DaemonMsg::TrayMenu(event) => self.on_tray_menu(event),
            DaemonMsg::Delayed { at, msg } => self.schedule(at, *msg),
            DaemonMsg::InputTimer => self.on_input_timer(),
            // M6-2: one frame of a running `animateWindowResizes` tween.
            DaemonMsg::AnimationTick => self.on_animation_tick(),
            // M6-3: startup update check → background flow → result.
            DaemonMsg::UpdateCheck => self.on_update_check(),
            DaemonMsg::UpdateFlowFinished(event) => self.on_update_flow_finished(event),
            DaemonMsg::Watchdog => self.watchdog_tick(),
            DaemonMsg::RestartHooks => self.restart_hooks(),
            DaemonMsg::Quit => {
                tracing::info!("coordinator received Quit");
                self.running = false;
            }
        }
    }

    /// Handles one automation request (`docs/06` §15) through lane L4's runner.
    ///
    /// `internal/reload` is handled here (reload the settings, then answer with
    /// the runner's reload envelope) because it changes coordinator state.
    fn handle_ipc(&mut self, request: &str) -> String {
        let trimmed = request.trim();
        if runner::is_internal_reload(trimmed) {
            self.watcher_state.dirty = true;
            self.reload_settings();
            return runner::encode_response(&runner::reload_response());
        }
        // A manual launch (plain / `--settings`) asks the resident daemon to
        // run the same delayed check as a fresh startup. Cancel is not stored,
        // so the next manual launch schedules the prompt again.
        if trimmed == "internal/update-check"
            || trimmed.eq_ignore_ascii_case("loop://internal/update-check")
        {
            self.schedule_update_check();
            return runner::encode_response(&runner::reload_response());
        }
        let mut host = CoordinatorHost { state: self };
        runner::handle_request(trimmed, &mut host)
    }

    /// Handles a tray icon / context menu event (`docs/09` U-08/U-14).
    fn on_tray_menu(&mut self, event: TrayMenuEvent) {
        match event {
            TrayMenuEvent::Settings => {
                tracing::info!("tray: Open Settings selected");
                self.open_settings_ui();
            }
            TrayMenuEvent::Pause => self.set_paused(true),
            TrayMenuEvent::Resume => self.set_paused(false),
            TrayMenuEvent::ReloadConfig => {
                tracing::info!("tray: Reload Config selected");
                self.watcher_state.dirty = true;
                self.reload_settings();
            }
            TrayMenuEvent::OpenConfigFolder => {
                tracing::info!("tray: Open Config Folder selected");
                open_config_folder(&self.settings_path);
            }
            TrayMenuEvent::Exit => {
                tracing::info!("tray: Quit Loop selected");
                self.running = false;
            }
        }
    }

    /// `Pause` / `Resume` (`docs/09` U-14): while paused the published hook
    /// snapshot has `enabled = false`, so `HookSnapshot` / `InputState` pass
    /// every event through (`daemon::input`); an open session is force-closed
    /// (which also hides the indicators). The state lives on the daemon only:
    /// `settings.json` never records it, so a restart resumes.
    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if paused {
            self.close_loop(true);
        }
        self.publish_snapshot();
        if let Some(tray) = &self.tray {
            tray.set_paused(paused);
        }
        tracing::info!(paused, "tray: input paused state changed");
    }

    /// Whether input handling is paused from the tray (`docs/09` U-14).
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Opens the settings UI (tray left click / `Open Settings`).
    ///
    /// The UI runs as its own process (`Loop4Win.exe --settings`), so it keeps
    /// its own message loop while the daemon keeps handling input.
    fn open_settings_ui(&self) {
        if let Err(error) = spawn_settings_ui() {
            tracing::warn!("failed to open the settings window: {error:#}");
        }
    }

    /// `hideMenuBarIcon` (`docs/09` U-08): hides or shows the tray icon and
    /// creates the tray the first time the setting allows it.
    fn apply_tray_visibility(&mut self) {
        let hidden = self.settings.hide_menu_bar_icon;
        if let Some(tray) = &self.tray {
            if let Err(error) = tray.set_visible(!hidden) {
                tracing::warn!("failed to change the tray icon visibility: {error:#}");
            }
            return;
        }
        if !hidden && let Err(error) = self.spawn_tray() {
            tracing::warn!("tray icon unavailable: {error:#}");
        }
    }

    /// Drains every delayed message whose deadline has passed.
    fn dispatch_due(&mut self) {
        let now = Instant::now();
        while let Some(Reverse(next)) = self.delayed.peek() {
            if next.at > now {
                break;
            }
            let Some(Reverse(scheduled)) = self.delayed.pop() else {
                break;
            };
            self.handle_message(scheduled.msg);
            if !self.running {
                break;
            }
        }
    }

    /// Runs the coordinator loop until `Quit`, a tray exit or channel close.
    ///
    /// Delayed messages are delivered by `recv_timeout(next_deadline)`; the
    /// thread never sleeps.
    pub fn run_event_loop(&mut self, rx: &Receiver<DaemonMsg>) -> anyhow::Result<()> {
        self.running = true;
        while self.running {
            self.dispatch_due();
            if !self.running {
                break;
            }
            let next_deadline = self.delayed.peek().map(|Reverse(next)| next.at);
            let message = match next_deadline {
                Some(at) => {
                    let now = Instant::now();
                    if at <= now {
                        continue;
                    }
                    match rx.recv_timeout(at - now) {
                        Ok(message) => Some(message),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match rx.recv() {
                    Ok(message) => Some(message),
                    Err(_) => break,
                },
            };
            if let Some(message) = message {
                self.handle_message(message);
            }
        }
        Ok(())
    }

    // -- threads -----------------------------------------------------------

    /// Spawns the low-level input hooks (restartable).
    pub fn spawn_hooks(&mut self) -> anyhow::Result<()> {
        let tx = self.tx.clone();
        let snapshot = self.snapshot.clone();
        let hook = InputHook::spawn(
            move |event| {
                let message = match *event {
                    HookEvent::Key {
                        down,
                        vk,
                        scan,
                        extended,
                        injected,
                        repeat,
                    } => DaemonMsg::Key {
                        down,
                        vk,
                        scan,
                        extended,
                        injected,
                        repeat,
                    },
                    HookEvent::MouseMove { pt, injected } => DaemonMsg::MouseMove { pt, injected },
                    HookEvent::MouseButton {
                        down,
                        button,
                        pt,
                        injected,
                    } => DaemonMsg::MouseButton {
                        down,
                        button,
                        pt,
                        injected,
                    },
                };
                let _ = tx.send(message);
                // Swallowing is decided inline by the hook snapshot; the
                // handler's verdict is only recorded (`docs/02` §7.4).
                Decision::Pass
            },
            move |event| {
                let snapshot = snapshot.load();
                match *event {
                    HookEvent::Key {
                        down,
                        vk,
                        scan,
                        extended,
                        injected,
                        ..
                    } => input::should_swallow_key(&snapshot, down, vk, scan, extended, injected),
                    HookEvent::MouseButton {
                        down,
                        button,
                        injected,
                        ..
                    } => input::should_swallow_mouse_button(&snapshot, down, button, injected),
                    HookEvent::MouseMove { .. } => false,
                }
            },
        )?;
        self.hooks = Some(hook);
        Ok(())
    }

    /// Spawns the `SetWinEventHook` thread.
    pub fn spawn_winevent(&mut self) -> anyhow::Result<()> {
        let tx = self.tx.clone();
        let hook = WinEventHook::spawn(move |event| {
            let _ = tx.send(DaemonMsg::WinEvent(event));
        })?;
        self.winevent = Some(hook);
        Ok(())
    }

    /// Spawns the tray icon thread (`docs/09` U-08).
    ///
    /// A left click opens the settings window (relayed as
    /// `DaemonMsg::TrayMenu(Settings)` so the coordinator stays the only thread
    /// that opens windows); the context menu has five entries. With
    /// `hideMenuBarIcon` no tray is created at all until the setting is turned
    /// off ([`Self::apply_tray_visibility`]).
    pub fn spawn_tray(&mut self) -> anyhow::Result<()> {
        if self.settings.hide_menu_bar_icon {
            tracing::info!("tray icon hidden by hideMenuBarIcon");
            return Ok(());
        }
        if self.tray.is_some() {
            return Ok(());
        }
        let left_click_tx = self.tx.clone();
        let menu_tx = self.tx.clone();
        let tray = TrayHandle::spawn(
            move || {
                let _ = left_click_tx.send(DaemonMsg::TrayMenu(TrayMenuEvent::Settings));
            },
            move |event| {
                let _ = menu_tx.send(DaemonMsg::TrayMenu(event));
            },
        )?;
        tray.set_paused(self.paused);
        let accent = self.effective_accent_argb();
        tray.set_accent(accent);
        self.tray = Some(tray);
        Ok(())
    }

    /// The accent colour the UI/overlay/tray should use for the current
    /// settings and Windows light/dark mode (`docs/09` U-22).
    pub(crate) fn effective_accent_argb(&self) -> u32 {
        let dark = !loop_win::apps_use_light_theme();
        crate::settings::theme::accent_argb_for_settings(&self.settings, dark)
    }

    /// Updates the tray icon tint after a settings reload (`docs/09` U-22).
    fn sync_tray_accent(&self) {
        if let Some(tray) = &self.tray {
            tray.set_accent(self.effective_accent_argb());
        }
    }

    /// Spawns the 500 ms `settings.json` watcher thread.
    pub fn spawn_watcher(&mut self) {
        let path = self.settings_path.clone();
        let tx = self.tx.clone();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("loop-config-watcher".to_owned())
            .spawn(move || watch_settings_file(&path, &tx, &stop_rx));
        match thread {
            Ok(thread) => {
                self.watcher = Some(Watcher {
                    stop: stop_tx,
                    thread: Some(thread),
                });
            }
            Err(error) => tracing::warn!("failed to spawn the config watcher: {error}"),
        }
    }

    fn watchdog_tick(&mut self) {
        self.schedule(Instant::now() + WATCHDOG_INTERVAL, DaemonMsg::Watchdog);
        let Some(hooks) = &self.hooks else {
            return;
        };
        let heartbeat = hooks.stats().heartbeat;
        if heartbeat != self.last_heartbeat {
            self.last_heartbeat = heartbeat;
            self.last_heartbeat_changed = Instant::now();
            return;
        }
        if self.last_heartbeat_changed.elapsed() >= WATCHDOG_STALL {
            tracing::warn!("hook thread heartbeat stalled; restarting hooks");
            self.last_heartbeat_changed = Instant::now();
            self.restart_hooks();
        }
    }

    /// Drops and respawns the hook thread (watchdog, `docs/02` §7.4).
    pub fn restart_hooks(&mut self) {
        self.hooks = None;
        if let Err(error) = self.spawn_hooks() {
            tracing::warn!("failed to restart the input hooks: {error:#}");
        }
    }

    /// Releases every thread and window the daemon owns.
    pub fn shutdown(&mut self) {
        self.close_loop(true);
        // M4-1: exiting the daemon restores every stashed window (docs/04 §11.5).
        self.restore_all_stashed();
        let _ = self.overlay_tx.send(OverlayMsg::HideAll);
        self.hooks = None;
        self.winevent = None;
        if let Some(mut touchpad) = self.raw_input.take() {
            touchpad.shutdown();
        }
        self.gestures.reset();
        if let Some(tray) = self.tray.take() {
            tray.shutdown();
        }
        if let Some(mut watcher) = self.watcher.take() {
            let _ = watcher.stop.send(());
            if let Some(thread) = watcher.thread.take() {
                let _ = thread.join();
            }
        }
        if let Some(handle) = self.update_thread.take() {
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                // Never block daemon exit on a modal update prompt; if the
                // process ends in the middle of a file swap, startup recovery
                // (`cleanup_stale_backups`) promotes `.new` or restores `.old`.
                tracing::warn!(
                    "update thread still running at shutdown; startup recovery will repair the install"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Lane L3 integration: the window applier
// ---------------------------------------------------------------------------

/// [`ActionApplier`] backed by lane L3: `daemon::actions::dispatch` classifies
/// and runs every non-resize action (`docs/04` §8.3) and
/// `daemon::apply::apply_action` writes the frame for resize actions.
#[derive(Copy, Clone, Debug, Default)]
pub struct WindowApplier;

impl ActionApplier for WindowApplier {
    fn apply(&mut self, request: &mut ApplyRequest<'_>) -> ApplyOutcome {
        let dispatched = actions::dispatch(
            &request.action,
            request.window,
            request.settings,
            request.resolver,
        );
        if !dispatched.success {
            if let Some(message) = &dispatched.message {
                tracing::debug!(action = ?request.action.direction, %message, "action failed");
            }
            return ApplyOutcome::Failed;
        }
        match dispatched.effect {
            // `cycle` and screen switching are resolved by the coordinator before
            // an action reaches the applier (`change_action`).
            ActionEffect::Cycle | ActionEffect::ChangeScreen(_) => ApplyOutcome::NoOp,
            ActionEffect::NoOp
            | ActionEffect::FocusWindow(_)
            | ActionEffect::SwitchDesktop
            | ActionEffect::Stash => ApplyOutcome::NoOp,
            ActionEffect::Failed => ApplyOutcome::Failed,
            ActionEffect::Resize => {
                let Some(window) = request.window else {
                    return ApplyOutcome::Failed;
                };
                match apply::apply_action_animated(
                    window,
                    &request.action,
                    request.records,
                    request.resolver,
                    request.settings,
                    request.animator,
                ) {
                    Ok(_report) => ApplyOutcome::Resized,
                    Err(error) => {
                        actions::log_window_error(&window, Some(&request.action), &error);
                        if actions::is_access_denied(&error) {
                            ApplyOutcome::AccessDenied
                        } else {
                            ApplyOutcome::Failed
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Lane L4 integration: the automation runner host
// ---------------------------------------------------------------------------

/// [`RunnerHost`] adapter that lets `daemon::runner` query the coordinator.
struct CoordinatorHost<'a> {
    state: &'a mut DaemonState,
}

impl RunnerHost for CoordinatorHost<'_> {
    fn settings(&self) -> &Settings {
        &self.state.settings
    }

    fn windows(&self) -> Vec<WinWindow> {
        loop_win::list_top_level_windows()
    }

    fn registry_id(&self, hwnd: WinWindow) -> Option<u32> {
        let id = self.state.registry.id_of(hwnd.hwnd);
        (id != 0).then_some(id)
    }

    fn hwnd_by_id(&self, id: u32) -> Option<WinWindow> {
        self.state.registry.hwnd_of(id).map(WinWindow::new)
    }

    fn screen_frame(&self, screen_id: Option<u32>) -> Option<(u32, Rect)> {
        let screens = self.state.provider.screens();
        match screen_id {
            Some(id) => screens
                .iter()
                .find(|screen| screen.id == id)
                .map(|screen| (screen.id, screen.frame)),
            None => {
                let cursor = self.state.cursor;
                screens
                    .iter()
                    .find(|screen| screen.frame.contains(cursor))
                    .or_else(|| screens.first())
                    .map(|screen| (screen.id, screen.frame))
            }
        }
    }

    fn execute_action(
        &mut self,
        action: &WindowAction,
        window: Option<WinWindow>,
        screen: Option<u32>,
    ) -> Result<LoopRunResult, LoopAutomationError> {
        // M4-1: `stash` / `unstash` run through the coordinator's stash manager.
        if is_stash_direction(action.direction) {
            let Some(window) = window else {
                return Err(LoopAutomationError::new(
                    LoopAutomationErrorCode::NoWindow,
                    "No window to act on",
                ));
            };
            if let Some(message) = actions::excluded_app_message(&window, &self.state.settings) {
                return Err(LoopAutomationError::new(
                    LoopAutomationErrorCode::ExcludedApp,
                    message,
                ));
            }
            return match self.state.apply_stash_action(action, Some(window), None) {
                Some(ApplyOutcome::Resized) => Ok(empty_run_result()),
                _ => Err(LoopAutomationError::new(
                    LoopAutomationErrorCode::Failed,
                    format!("Couldn’t run {}", action.direction.automation_key()),
                )),
            };
        }
        // M4-5: an excluded app is rejected with the dedicated error code.
        if !action.direction.switches_desktop()
            && let Some(window) = window
            && let Some(message) = actions::excluded_app_message(&window, &self.state.settings)
        {
            return Err(LoopAutomationError::new(
                LoopAutomationErrorCode::ExcludedApp,
                message,
            ));
        }
        let dispatched = actions::dispatch(
            action,
            window,
            &self.state.settings,
            &self.state.link_resolver,
        );
        if !dispatched.success {
            let message = dispatched
                .message
                .unwrap_or_else(|| "the action failed".to_owned());
            return Err(LoopAutomationError::new(
                LoopAutomationErrorCode::Failed,
                message,
            ));
        }
        if matches!(dispatched.effect, ActionEffect::Resize) {
            let Some(window) = window else {
                return Err(LoopAutomationError::new(
                    LoopAutomationErrorCode::NoWindow,
                    "No window to act on",
                ));
            };
            let monitor = screen.and_then(|id| {
                loop_win::list_monitors()
                    .into_iter()
                    .find(|monitor| monitor.id == id)
            });
            let applied = match monitor {
                Some(monitor) => apply::apply_action_on_screen(
                    window,
                    action,
                    apply::ApplyScreen::from_monitor(&monitor),
                    &mut self.state.records,
                    &self.state.link_resolver,
                    &self.state.settings,
                ),
                None => apply::apply_action(
                    window,
                    action,
                    &mut self.state.records,
                    &self.state.link_resolver,
                    &self.state.settings,
                ),
            };
            if let Err(error) = applied {
                actions::log_window_error(&window, Some(action), &error);
                if actions::is_access_denied(&error) {
                    let hwnd = Some(window.hwnd.0 as usize as u64);
                    let exe = window.process_path().map(|path| path.display().to_string());
                    self.state.ux.report_uipi_refusal(hwnd, exe.as_deref());
                }
                return Err(LoopAutomationError::new(
                    LoopAutomationErrorCode::Failed,
                    error.to_string(),
                ));
            }
            // M5-4: an automation action also runs `StashManager.onWindowResized`
            // (`docs/04` §11.3) for the window it resized.
            self.state.on_window_resized(action, window, screen);
        }
        // The runner overwrites `target` and `action` (`docs/06` §6.8).
        Ok(LoopRunResult {
            target: String::new(),
            action: LoopBoundAction {
                key: String::new(),
                name: String::new(),
            },
            window: None,
        })
    }

    fn resolve_cycle(
        &mut self,
        action: &WindowAction,
        window: Option<WinWindow>,
    ) -> Option<WindowAction> {
        if action.direction != WindowDirection::Cycle {
            return Some(action.clone());
        }
        // `docs/06` §6.6: every command is its own session, so the proposal is
        // taken against the target window with `cycleModeRestartEnabled`.
        let window = window?;
        let restart = self.state.settings.cycle_mode_restart_enabled;
        let record = self.state.records.resolved(window.id());
        let context = &mut self.state.session.context;
        let previous_window = context.window.replace(window.id());
        let props = context.resolved_props;
        context.refresh(props, Some(record));
        let resolved = context
            .propose_cycle_action(action, restart, CycleMode::Advance(CycleDirection::Forward))
            .and_then(|proposal| context.commit_cycle_action(proposal, action));
        context.window = previous_window;
        resolved
    }
}

// ---------------------------------------------------------------------------
// Free helpers
// ---------------------------------------------------------------------------

fn screen_at(screens: &[ScreenInfo], point: Point) -> Option<ScreenId> {
    screens
        .iter()
        .find(|screen| screen.frame.contains(point))
        .map(|screen| screen.id)
}

/// The z-ordered window list (`loop_win::list_top_level_windows` enumerates in
/// z-order) as ids, front to back: the stash reveal uses it to pick the
/// front-most of overlapping peeks (`docs/04` §11.7 `getZSortedStashedWindows`).
fn stash_z_order() -> Vec<WindowId> {
    loop_win::list_top_level_windows()
        .into_iter()
        .map(|window| window.id())
        .collect()
}

/// Whether `direction` is run by the stash manager (`docs/04` §11).
fn is_stash_direction(direction: WindowDirection) -> bool {
    matches!(direction, WindowDirection::Stash | WindowDirection::Unstash)
}

/// Companion stash state file next to `settings.json` (`daemon::stash`).
///
/// `None` when the settings path has no directory (tests), so unit tests never
/// write a state file into the working directory.
fn stash_state_path(settings_path: &Path) -> Option<PathBuf> {
    let parent = settings_path.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    Some(parent.join(stash::STASH_STATE_FILE))
}

/// Empty run result: the runner fills `target`, `action` and `window`
/// (`docs/06` §6.8).
fn empty_run_result() -> LoopRunResult {
    LoopRunResult {
        target: String::new(),
        action: LoopBoundAction {
            key: String::new(),
            name: String::new(),
        },
        window: None,
    }
}

/// Opens the config folder (`%APPDATA%\Loop4Win`) in Explorer for the tray
/// `Open Config Folder` entry (`docs/09` U-08). Failures are logged only: the
/// daemon keeps running.
fn open_config_folder(settings_path: &Path) {
    let Some(folder) = settings_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        tracing::warn!(
            path = %settings_path.display(),
            "tray: the settings path has no folder to open"
        );
        return;
    };
    if let Err(error) = std::fs::create_dir_all(folder) {
        tracing::warn!(
            path = %folder.display(),
            "tray: cannot create the config folder: {error}"
        );
        return;
    }
    match std::process::Command::new("explorer.exe")
        .arg(folder)
        .spawn()
    {
        Ok(_) => tracing::info!(path = %folder.display(), "tray: opened the config folder"),
        Err(error) => tracing::warn!(
            path = %folder.display(),
            "tray: cannot open the config folder: {error}"
        ),
    }
}

/// Launches the settings UI as `Loop4Win.exe --settings` (its own process and
/// message loop; the settings window activates the running instance itself).
fn spawn_settings_ui() -> anyhow::Result<()> {
    let exe =
        std::env::current_exe().map_err(|error| anyhow::anyhow!("current_exe failed: {error}"))?;
    std::process::Command::new(&exe)
        .arg("--settings")
        .spawn()
        .map(|_| ())
        .map_err(|error| anyhow::anyhow!("cannot start {} --settings: {error}", exe.display()))
}

/// Whether an update flow result restarts the daemon: only an installed
/// update does (`M6-3`); every other outcome keeps this daemon running.
fn update_flow_should_restart(event: &UpdateFlowEvent) -> bool {
    matches!(event, UpdateFlowEvent::Installed { .. })
}

/// Launches the freshly installed `Loop4Win.exe` from `install_dir` as the new
/// daemon: `--daemon --start-hidden --wait-pid <this pid>`.
///
/// The replacement waits for this process to exit before acquiring the
/// single-instance mutex (`main.rs`), so the restart never races itself. No
/// console window is created (`docs/06` §7.8, same pattern as `launch_daemon`).
fn spawn_restarted_daemon(install_dir: &Path) -> anyhow::Result<()> {
    let exe = install_dir.join(updater::LOOP_APP_EXE);
    let wait_pid = std::process::id().to_string();
    let mut command = std::process::Command::new(&exe);
    command
        .args([
            "--daemon",
            "--start-hidden",
            "--wait-pid",
            wait_pid.as_str(),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// Don't flash a console window for the background daemon (`docs/06` §7.8).
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| anyhow::anyhow!("cannot start {} --daemon: {error}", exe.display()))
}

/// The selection described by an input outcome (`daemon::input`,
/// `docs/05` §1.6): `keybind_index == None` is the bare trigger selection.
fn selection_from_keybind(
    snapshot: &HookSnapshot,
    keybind_index: Option<usize>,
    action: WindowAction,
    reverse_cycle: bool,
    bypassed: bool,
) -> Selection {
    let keys = keybind_index
        .and_then(|index| snapshot.keybind(index))
        .map(|keybind| fold_sides(&keybind.keys))
        .unwrap_or_default();
    Selection {
        action,
        keys,
        reverse_cycle_with_shift: reverse_cycle,
        bypassed_trigger_key: bypassed,
    }
}

/// Identity of the settings file: `(modified, len, content hash)`.
fn file_fingerprint(path: &Path) -> Option<(SystemTime, u64, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let len = metadata.len();
    let bytes = std::fs::read(path).ok()?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    Some((modified, len, hasher.finish()))
}

/// Polls `settings.json` every 500 ms and sends `DaemonMsg::ConfigReloaded` on
/// change. Runs on its own thread (a sleep here never blocks the coordinator).
fn watch_settings_file(path: &Path, tx: &Sender<DaemonMsg>, stop: &Receiver<()>) {
    let mut last = file_fingerprint(path);
    loop {
        match stop.recv_timeout(CONFIG_POLL_INTERVAL) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let current = file_fingerprint(path);
        if current != last {
            last = current;
            if tx.send(DaemonMsg::ConfigReloaded).is_err() {
                break;
            }
        }
    }
}

/// Runs the daemon coordinator until `DaemonMsg::Quit` or channel close.
/// Test-only seam: with `LOOP_ACCEPT_INJECTED_INPUT=1` synthetic input is
/// treated like real input so automated QA can exercise the hook → coordinator
/// → overlay path with SendInput. Real launches keep ignoring injected input.
fn accept_injected_for_tests() -> bool {
    std::env::var_os("LOOP_ACCEPT_INJECTED_INPUT").is_some()
}

pub fn run_daemon(settings_path: PathBuf) -> anyhow::Result<()> {
    let startup_started = Instant::now();
    let layout = InstallLayout::default_layout();
    let recovered = updater::cleanup_stale_backups(&layout.install_dir);
    if recovered > 0 {
        tracing::info!(
            count = recovered,
            dir = %layout.install_dir.display(),
            "cleaned or recovered stale update files"
        );
    }
    let settings = loop_core::config::load_or_init(&settings_path);
    tracing::info!(
        "daemon coordinator started; settings={} keybinds={} gestures={} radial={}",
        settings_path.display(),
        settings.keybinds.len(),
        settings.gestures.len(),
        settings.radial_menu_actions.len()
    );

    let (tx, rx) = mpsc::channel::<DaemonMsg>();
    let (overlay_tx, overlay_rx) = mpsc::channel::<OverlayMsg>();
    let overlay_thread = loop_win::spawn_overlay_thread(overlay_rx);

    let mut state = DaemonState::new(
        settings,
        settings_path,
        tx,
        overlay_tx,
        Box::new(Win32TargetProvider),
        Box::new(WindowApplier),
    );
    // M5-6: `launchAtLogin` is reconciled with the `Run` key on startup
    // (`LaunchAtLoginManager.start()`, docs/06 §10.4).
    state.autostart_sync = true;
    state.sync_autostart();
    // M4-1: re-stash the windows of the previous session (`stash-state.json`).
    state.restore_stashed_windows();
    if let Err(error) = state.spawn_hooks() {
        tracing::warn!("input hooks unavailable: {error:#}");
    }
    if let Err(error) = state.spawn_winevent() {
        tracing::warn!("window events unavailable: {error:#}");
    }
    // M6-1: touchpad gestures (`enableGestures`); off → no registration.
    if let Err(error) = state.spawn_raw_input() {
        tracing::warn!("touchpad raw input unavailable: {error:#}");
    }
    if let Err(error) = state.spawn_tray() {
        tracing::warn!("tray icon unavailable: {error:#}");
    }
    state.spawn_watcher();
    // Lane L4: the named-pipe server (`\\.\pipe\loop4win`) sends every
    // request to this channel and writes the reply back.
    if let Err(error) = ipc::spawn_ipc_server(state.tx.clone()) {
        tracing::warn!("ipc server unavailable: {error:#}");
    }
    state.schedule(Instant::now() + WATCHDOG_INTERVAL, DaemonMsg::Watchdog);
    // M6-3: the one-time startup update check, `UPDATE_CHECK_DELAY` after the
    // daemon process began. Manual launches (including when the daemon is
    // already resident) send `internal/update-check` and use the same scheduler.
    state.schedule_update_check_at(startup_started + crate::update_flow::UPDATE_CHECK_DELAY);

    let result = state.run_event_loop(&rx);
    state.shutdown();
    drop(state);
    let _ = overlay_thread.join();
    tracing::info!("daemon coordinator stopped");
    result
}

// ---------------------------------------------------------------------------
// Tests (pure state machine, no Win32)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    use loop_core::action::{BindingTarget, CycleStep};
    use loop_core::bindings::{Keybind, default_uuid, key_set};

    const WINDOW_ID: WindowId = 0x1234;

    fn fake_window(handle: usize) -> WinWindow {
        // SAFETY: unit tests never dereference the handle; it only has to
        // round-trip through `WinWindow::id()`.
        let hwnd = unsafe { std::mem::transmute_copy::<usize, _>(&handle) };
        WinWindow::new(hwnd)
    }

    fn single_screen() -> ScreenInfo {
        ScreenInfo {
            id: 1,
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            work_area: Rect::new(0.0, 0.0, 1920.0, 1040.0),
            diagonal_inches: Some(24.0),
        }
    }

    fn two_screens() -> Vec<ScreenInfo> {
        vec![
            single_screen(),
            ScreenInfo {
                id: 2,
                frame: Rect::new(1920.0, 0.0, 1920.0, 1080.0),
                work_area: Rect::new(1920.0, 0.0, 1920.0, 1040.0),
                diagonal_inches: Some(24.0),
            },
        ]
    }

    struct FakeProvider {
        screens: Vec<ScreenInfo>,
        target: Option<WindowTarget>,
    }

    impl FakeProvider {
        fn with_window(screens: Vec<ScreenInfo>) -> Self {
            let window = fake_window(WINDOW_ID as usize);
            let frame = Rect::new(100.0, 100.0, 800.0, 600.0);
            Self {
                screens,
                target: Some(WindowTarget {
                    window,
                    props: ResolvedProps {
                        frame,
                        is_resizable: true,
                        is_fullscreen: false,
                    },
                    screen: Some(1),
                }),
            }
        }

        fn without_window(screens: Vec<ScreenInfo>) -> Self {
            Self {
                screens,
                target: None,
            }
        }
    }

    impl TargetProvider for FakeProvider {
        fn screens(&self) -> Vec<ScreenInfo> {
            self.screens.clone()
        }

        fn target_window(&self, _settings: &Settings, _cursor: Point) -> Option<WindowTarget> {
            self.target
        }
    }

    #[derive(Clone, Default)]
    struct RecordingApplier {
        applied: Rc<RefCell<Vec<WindowAction>>>,
    }

    impl ActionApplier for RecordingApplier {
        fn apply(&mut self, request: &mut ApplyRequest<'_>) -> ApplyOutcome {
            self.applied.borrow_mut().push(request.action.clone());
            ApplyOutcome::Resized
        }
    }

    struct Harness {
        state: DaemonState,
        overlay: Receiver<OverlayMsg>,
        applied: Rc<RefCell<Vec<WindowAction>>>,
    }

    impl Harness {
        fn new(settings: Settings, provider: FakeProvider) -> Self {
            let (tx, _rx) = mpsc::channel();
            let (overlay_tx, overlay) = mpsc::channel();
            let applier = RecordingApplier::default();
            let applied = Rc::clone(&applier.applied);
            let mut state = DaemonState::new(
                settings,
                PathBuf::from("settings.json"),
                tx,
                overlay_tx,
                Box::new(provider),
                Box::new(applier),
            );
            state.cursor = Point::new(100.0, 100.0);
            Self {
                state,
                overlay,
                applied,
            }
        }

        fn overlays(&self) -> Vec<OverlayMsg> {
            self.overlay.try_iter().collect()
        }

        fn applied_actions(&self) -> Vec<WindowAction> {
            self.applied.borrow().clone()
        }
    }

    fn maximize() -> WindowAction {
        WindowAction::new(WindowDirection::Maximize)
    }

    fn key_event(down: bool, code: KeyCode) -> KeyEvent {
        KeyEvent::from_key(code, down, 0)
    }

    /// Settings with the default `RAlt` trigger and one `Space → maximize` bind.
    fn keybind_settings() -> Settings {
        Settings {
            trigger_key: key_set([KeyCode::RightAlt]),
            keybinds: vec![Keybind::from_keys(
                default_uuid(1),
                Some("maximize".to_owned()),
                &[KeyCode::Space],
                false,
                BindingTarget::Action { action: maximize() },
            )],
            ..Settings::default()
        }
    }

    fn cycle_action() -> WindowAction {
        let first = WindowAction::new(WindowDirection::LeftHalf);
        let second = WindowAction::new(WindowDirection::RightHalf);
        let mut cycle = WindowAction::new(WindowDirection::Cycle);
        cycle.cycle = Some(vec![
            CycleStep::from_action(first.clone()),
            CycleStep::from_action(second.clone()),
        ]);
        cycle
    }

    #[test]
    fn open_and_close_without_selection() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::trigger_only())
        );
        assert!(h.state.session.is_active);
        assert!(h.state.session.opening_from_keybind());
        assert!(h.state.session.current_action().direction == WindowDirection::NoSelection);
        assert!(!h.state.session.has_no_window());
        // Opening publishes a snapshot and shows the radial menu.
        assert!(
            h.overlays()
                .iter()
                .any(|message| matches!(message, OverlayMsg::ShowRadial(_)))
        );

        h.state.close_loop(false);
        assert!(!h.state.session.is_active);
        assert!(!h.state.session.opening_from_keybind());
        assert!(h.state.session.has_no_window());
        assert!(h.state.session.current_action().direction == WindowDirection::NoSelection);
        assert!(matches!(h.overlays().last(), Some(OverlayMsg::HideAll)));
        // Nothing was selected, so nothing was applied.
        assert!(h.applied_actions().is_empty());
    }

    #[test]
    fn trigger_opens_and_keybind_selects_maximize_then_release_applies() {
        let mut h = Harness::new(
            keybind_settings(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        // Hold RAlt → open with noSelection.
        h.state.on_key(key_event(true, KeyCode::RightAlt));
        assert!(h.state.session.is_active);
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::NoSelection
        );
        // RAlt+Space → charges maximize (preview on, nothing applied yet).
        h.state.on_key(key_event(true, KeyCode::Space));
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::Maximize
        );
        assert!(!h.state.session.opening_from_keybind());
        assert!(h.applied_actions().is_empty());
        // Release the trigger → close and apply.
        h.state.on_key(key_event(false, KeyCode::RightAlt));
        assert!(!h.state.session.is_active);
        let applied = h.applied_actions();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].direction, WindowDirection::Maximize);
        assert_eq!(
            h.state.last_applied_action.as_ref().map(|a| a.direction),
            Some(WindowDirection::Maximize)
        );
    }

    #[test]
    fn escape_cancels_without_applying() {
        let mut h = Harness::new(
            keybind_settings(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state.on_key(key_event(true, KeyCode::RightAlt));
        h.state.on_key(key_event(true, KeyCode::Space));
        h.state.on_key(key_event(true, KeyCode::Escape));
        assert!(!h.state.session.is_active);
        assert!(h.applied_actions().is_empty());
    }

    #[test]
    fn hide_on_no_selection_follows_the_trigger_source() {
        // Defaults: keybinds/mouse = false, gestures = true (`docs/05` §12-5).
        for (source, hides) in [
            (TriggerSource::Keybind, false),
            (TriggerSource::Mouse, false),
            (TriggerSource::MiddleClick, false),
            (TriggerSource::Gesture, true),
        ] {
            let mut h = Harness::new(
                Settings::default(),
                FakeProvider::without_window(vec![single_screen()]),
            );
            h.state.open_loop(source, Selection::trigger_only());
            let messages = h.overlays();
            if hides {
                assert!(
                    matches!(messages.last(), Some(OverlayMsg::HideAll)),
                    "{source:?} should hide on no selection"
                );
            } else {
                assert!(
                    messages
                        .iter()
                        .any(|message| matches!(message, OverlayMsg::ShowRadial(_))),
                    "{source:?} should keep the radial menu"
                );
                assert!(
                    !messages.iter().any(|m| matches!(m, OverlayMsg::HideAll)),
                    "{source:?} must not hide everything"
                );
            }
        }

        // Enabling the keybind flag hides for keybinds, mouse and middle click.
        let settings = Settings {
            hide_on_no_selection_for_keybinds: true,
            hide_on_no_selection_for_gestures: false,
            ..Settings::default()
        };
        let mut h = Harness::new(
            settings.clone(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());
        assert!(matches!(h.overlays().last(), Some(OverlayMsg::HideAll)));
        h.state.close_loop(true);

        let mut h = Harness::new(
            settings,
            FakeProvider::without_window(vec![single_screen()]),
        );
        h.state
            .open_loop(TriggerSource::Gesture, Selection::trigger_only());
        assert!(
            h.overlays()
                .iter()
                .any(|message| matches!(message, OverlayMsg::ShowRadial(_)))
        );
    }

    #[test]
    fn middle_click_needs_the_setting() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        assert!(!h.state.settings.middle_click_triggers_loop);
        h.state
            .on_mouse_button(true, MouseButton::Middle, Point::new(10.0, 10.0), false);
        assert!(!h.state.session.is_active);

        let settings = Settings {
            middle_click_triggers_loop: true,
            ..Settings::default()
        };
        let mut h = Harness::new(
            settings,
            FakeProvider::without_window(vec![single_screen()]),
        );
        h.state
            .on_mouse_button(true, MouseButton::Middle, Point::new(10.0, 10.0), false);
        assert!(h.state.session.is_active);
        assert_eq!(h.state.session.triggered_by, TriggerSource::MiddleClick);
        h.state
            .on_mouse_button(false, MouseButton::Middle, Point::new(10.0, 10.0), false);
        assert!(!h.state.session.is_active);
    }

    #[test]
    fn repeated_selection_is_gated_by_the_action() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());

        let larger = WindowAction::new(WindowDirection::Larger);
        assert!(
            h.state
                .change_action(Selection::new(larger.clone()), ActionSource::Mouse)
        );
        assert!(
            h.state
                .change_action(Selection::new(larger), ActionSource::Mouse)
        );

        let half = WindowAction::new(WindowDirection::LeftHalf);
        assert!(
            h.state
                .change_action(Selection::new(half.clone()), ActionSource::Mouse)
        );
        assert!(
            !h.state
                .change_action(Selection::new(half), ActionSource::Mouse)
        );
    }

    #[test]
    fn cycle_proposes_and_commits_steps() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        let cycle = cycle_action();
        let first_id = cycle
            .cycle_direct_actions()
            .first()
            .map(|action| action.id)
            .expect("cycle has children");
        let second_id = cycle
            .cycle_direct_actions()
            .get(1)
            .map(|action| action.id)
            .expect("cycle has two children");

        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(cycle.clone()))
        );
        assert_eq!(h.state.session.current_action().id, first_id);
        assert_eq!(
            h.state.session.context.parent_action.as_ref().map(|a| a.id),
            Some(cycle.id)
        );

        // Pressing the cycle keybind again advances to the next step.
        assert!(
            h.state
                .change_action(Selection::new(cycle.clone()), ActionSource::Keybind)
        );
        assert_eq!(h.state.session.current_action().id, second_id);
        // And wraps back to the first step.
        assert!(
            h.state
                .change_action(Selection::new(cycle), ActionSource::Keybind)
        );
        assert_eq!(h.state.session.current_action().id, first_id);
    }

    #[test]
    fn screen_switch_migrates_a_proportional_frame() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(two_screens()),
        );
        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());
        assert_eq!(h.state.session.context.screen_id, Some(1));

        let next_screen = WindowAction::new(WindowDirection::NextScreen);
        assert!(
            h.state
                .change_action(Selection::new(next_screen), ActionSource::Keybind)
        );
        // The context follows the window to the other screen.
        assert_eq!(h.state.session.context.screen_id, Some(2));
        let action = h.state.session.current_action();
        // No record yet → a proportional custom action measured on screen 1.
        assert_eq!(action.direction, WindowDirection::Custom);
        let name = action.get_name(&|_| None);
        assert_eq!(
            name,
            loop_core::screen_order::SCREEN_SWITCHING_CUSTOM_ACTION_NAME
        );
        // The window sits at (100,100) 800x600 on a 1920x1040 work area.
        let width = action.width.unwrap_or_default();
        let height = action.height.unwrap_or_default();
        assert!((width - 800.0 / 1920.0 * 100.0).abs() < 0.01);
        assert!((height - 600.0 / 1040.0 * 100.0).abs() < 0.01);
    }

    #[test]
    fn screen_switch_reuses_the_recorded_action() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(two_screens()),
        );
        let window = fake_window(WINDOW_ID as usize);
        let frame = Rect::new(100.0, 100.0, 800.0, 600.0);
        let maximize = maximize();
        h.state.records.record(
            window.id(),
            frame,
            &maximize,
            Rect::new(0.0, 0.0, 1920.0, 1040.0),
            &PaddingConfiguration::ZERO,
        );

        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());
        let next_screen = WindowAction::new(WindowDirection::NextScreen);
        assert!(
            h.state
                .change_action(Selection::new(next_screen), ActionSource::Keybind)
        );
        assert_eq!(h.state.session.context.screen_id, Some(2));
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::Maximize
        );
    }

    #[test]
    fn screen_switch_without_another_screen_is_ignored() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());
        let next_screen = WindowAction::new(WindowDirection::NextScreen);
        assert!(
            !h.state
                .change_action(Selection::new(next_screen), ActionSource::Keybind)
        );
        assert_eq!(h.state.session.context.screen_id, Some(1));
    }

    #[test]
    fn destroy_cleans_records_cycle_progress_and_session() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        let window = fake_window(WINDOW_ID as usize);
        let cycle = cycle_action();
        let first_id = cycle
            .cycle_direct_actions()
            .first()
            .map(|action| action.id)
            .expect("cycle has children");
        let second_id = cycle
            .cycle_direct_actions()
            .get(1)
            .map(|action| action.id)
            .expect("cycle has two children");

        h.state
            .open_loop(TriggerSource::Keybind, Selection::new(cycle.clone()));
        assert!(
            h.state
                .change_action(Selection::new(cycle.clone()), ActionSource::Keybind)
        );
        assert_eq!(h.state.session.current_action().id, second_id);
        // The applier (lane L3) owns recording; seed one to prove it is erased.
        h.state
            .records
            .record_first_if_needed(window.id(), Rect::new(0.0, 0.0, 10.0, 10.0));
        assert!(h.state.records.get_initial_frame(window.id()).is_some());

        h.state.on_window_destroyed(window.id(), Some(window));

        // Records, session and the cycle cursor are gone.
        assert!(h.state.records.window_ids().is_empty());
        assert!(h.state.records.get_initial_frame(window.id()).is_none());
        assert!(!h.state.session.is_active);
        assert!(h.state.session.window.is_none());
        assert!(h.state.session.context.window.is_none());

        // A fresh session starts the cycle from its first step again.
        h.state
            .open_loop(TriggerSource::Keybind, Selection::new(cycle));
        assert_eq!(h.state.session.current_action().id, first_id);
    }

    #[test]
    fn destroyed_window_of_a_closed_session_keeps_the_session_untouched() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());
        h.state.on_window_destroyed(0x9999, None);
        assert!(h.state.session.is_active);
    }

    #[test]
    fn mouse_move_selects_each_direction() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state.cursor = Point::new(500.0, 500.0);
        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());
        // Default menu: 8 directional slots + centre slot (`docs/05` §12-21).
        let slots = h.state.radial_actions();
        assert_eq!(slots.len(), 9);

        // Up → slot 0, right → slot 2, down → slot 4, left → slot 6; each of
        // those default slots is a cycle, so the selection is its first step.
        for (dx, dy, expected) in [
            (0.0, -80.0, WindowDirection::TopHalf),
            (80.0, 0.0, WindowDirection::RightHalf),
            (0.0, 80.0, WindowDirection::BottomHalf),
            (-80.0, 0.0, WindowDirection::LeftHalf),
        ] {
            h.state
                .on_mouse_move(Point::new(500.0 + dx, 500.0 + dy), false);
            assert_eq!(
                h.state.session.current_action().direction,
                expected,
                "dx={dx} dy={dy}"
            );
            // Back into the dead zone so the next direction selects from scratch.
            h.state.on_mouse_move(Point::new(501.0, 501.0), false);
            assert_eq!(
                h.state.session.current_action().direction,
                WindowDirection::NoSelection
            );
        }
        // Inner ring → the centre slot (`maximize + macOSCenter`, first step).
        h.state.on_mouse_move(Point::new(520.0, 500.0), false);
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::Maximize
        );
    }

    #[test]
    fn mouse_move_selects_a_radial_slot() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state.cursor = Point::new(500.0, 500.0);
        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());
        let slots = h.state.radial_actions();
        h.state.on_mouse_move(Point::new(500.0, 420.0), false);
        // The default top slot is the `top-cycle` action, so the selection is its
        // first step (`docs/04` §9.5: the radial menu selects the current step).
        assert_eq!(
            h.state.session.context.parent_action.as_ref().map(|a| a.id),
            Some(slots[0].id)
        );
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::TopHalf
        );
        assert_eq!(h.state.session.source, ActionSource::Mouse);
        // Moving back into the dead zone returns to noSelection.
        h.state.on_mouse_move(Point::new(502.0, 500.0), false);
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::NoSelection
        );
    }

    #[test]
    fn disable_cursor_interaction_keeps_the_mouse_from_selecting() {
        // M4-4: `disableCursorInteraction` switches the radial mouse selection
        // off (`docs/05` §3) while the keyboard trigger still opens the loop.
        let settings = Settings {
            disable_cursor_interaction: true,
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        h.state.cursor = Point::new(500.0, 500.0);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::trigger_only())
        );
        h.state.on_mouse_move(Point::new(500.0, 420.0), false);
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::NoSelection
        );
        assert!(h.state.session.context.parent_action.is_none());
    }

    #[test]
    fn bad_settings_json_keeps_the_previous_settings_and_retries_once() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "loop-coordinator-reload-{}-{unique}",
                std::process::id()
            ));
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let path = dir.join("settings.json");
        let initial = Settings {
            size_increment: 33.0,
            ..Settings::default()
        };
        let mut h = Harness::new(initial, FakeProvider::without_window(vec![single_screen()]));
        h.state.settings_path = path.clone();

        // A half-written file: the first reload only schedules the 200 ms retry.
        assert!(std::fs::write(&path, "{ \"sizeIncrement\": 4").is_ok());
        h.state.reload_settings();
        assert_eq!(h.state.settings.size_increment, 33.0);
        assert_eq!(h.state.reload.attempt(), 1);
        assert_eq!(h.state.watcher_state.reloads, 0);

        // The retry keeps the previous valid settings and leaves the file alone.
        h.state.reload_settings();
        assert_eq!(h.state.settings.size_increment, 33.0);
        assert_eq!(h.state.reload.attempt(), 0);
        assert_eq!(h.state.watcher_state.reloads, 0);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap_or_default(),
            "{ \"sizeIncrement\": 4"
        );
        assert_eq!(std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0), 1);

        // The fixed file is applied on the next poll (`sizeIncrement=40`).
        assert!(std::fs::write(&path, r#"{"sizeIncrement": 40}"#).is_ok());
        h.state.reload_settings();
        assert_eq!(h.state.settings.size_increment, 40.0);
        assert_eq!(h.state.reload.attempt(), 0);
        assert_eq!(h.state.watcher_state.reloads, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_preview_the_action_applies_immediately() {
        let settings = Settings {
            preview_visibility: false,
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        h.state
            .open_loop(TriggerSource::Keybind, Selection::trigger_only());
        assert!(
            h.state
                .change_action(Selection::new(maximize()), ActionSource::Keybind)
        );
        assert_eq!(h.applied_actions().len(), 1);
        // Closing applies nothing a second time.
        h.state.close_loop(false);
        assert_eq!(h.applied_actions().len(), 1);
    }

    #[test]
    fn delayed_messages_are_ordered_by_deadline() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        let now = Instant::now();
        h.state
            .schedule(now + Duration::from_secs(2), DaemonMsg::Watchdog);
        h.state
            .schedule(now + Duration::from_secs(1), DaemonMsg::Quit);
        let first = h.state.delayed.peek().map(|Reverse(next)| next.at);
        assert_eq!(first, Some(now + Duration::from_secs(1)));
        h.state.dispatch_due();
        // Nothing is due yet, so both remain queued.
        assert_eq!(h.state.delayed.len(), 2);
    }

    #[test]
    fn schedule_update_check_queues_the_check_ten_seconds_ahead() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        let before = Instant::now();
        h.state.schedule_update_check();
        let after = Instant::now();
        assert_eq!(h.state.delayed.len(), 1);
        let Reverse(next) = h.state.delayed.peek().expect("the update check is queued");
        assert!(matches!(next.msg, DaemonMsg::UpdateCheck));
        let delay = crate::update_flow::UPDATE_CHECK_DELAY;
        assert_eq!(delay, Duration::from_secs(10));
        assert!(next.at >= before + delay);
        assert!(next.at <= after + delay);
    }

    #[test]
    fn only_an_installed_update_restarts_the_daemon() {
        assert!(update_flow_should_restart(&UpdateFlowEvent::Installed {
            version: "1.2.3".to_owned(),
            install_dir: PathBuf::from("C:/Loop4Win"),
        }));
        assert!(!update_flow_should_restart(&UpdateFlowEvent::Disabled));
        assert!(!update_flow_should_restart(&UpdateFlowEvent::UpToDate {
            latest: "1.2.3".to_owned(),
        }));
        assert!(!update_flow_should_restart(&UpdateFlowEvent::NoAsset {
            version: "1.2.3".to_owned(),
        }));
        assert!(!update_flow_should_restart(&UpdateFlowEvent::Declined {
            version: "1.2.3".to_owned(),
        }));
        assert!(!update_flow_should_restart(&UpdateFlowEvent::Failed {
            message: "network down".to_owned(),
        }));
    }

    #[test]
    fn update_flow_finished_without_an_install_keeps_the_daemon_running() {
        for event in [
            UpdateFlowEvent::Disabled,
            UpdateFlowEvent::UpToDate {
                latest: "9.9.9".to_owned(),
            },
            UpdateFlowEvent::NoAsset {
                version: "9.9.9".to_owned(),
            },
            UpdateFlowEvent::Declined {
                version: "9.9.9".to_owned(),
            },
            UpdateFlowEvent::Failed {
                message: "network down".to_owned(),
            },
        ] {
            let mut h = Harness::new(
                Settings::default(),
                FakeProvider::without_window(vec![single_screen()]),
            );
            h.state.running = true;
            h.state.update_check_running = true;
            h.state.handle_message(DaemonMsg::UpdateFlowFinished(event));
            assert!(!h.state.update_check_running);
            assert!(h.state.running);
        }
    }

    #[test]
    fn a_disabled_update_check_never_spawns_the_flow() {
        let settings = Settings {
            updates_enabled: false,
            ..Settings::default()
        };
        let mut h = Harness::new(
            settings,
            FakeProvider::without_window(vec![single_screen()]),
        );
        h.state.handle_message(DaemonMsg::UpdateCheck);
        assert!(!h.state.update_check_running);
        // The delayed heap stays empty: nothing was scheduled as a side effect.
        assert!(h.state.delayed.is_empty());
    }

    #[test]
    fn schedule_update_check_deduplicates_pending_and_running_checks() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        h.state.schedule_update_check();
        h.state.schedule_update_check();
        assert_eq!(h.state.delayed.len(), 1);
        assert!(h.state.update_check_scheduled);
        // Drain the queued message, then verify a running check also blocks a
        // new schedule until it reports back.
        let _ = h.state.delayed.pop().expect("queued check");
        h.state.update_check_scheduled = false;
        h.state.update_check_running = true;
        h.state.schedule_update_check();
        assert!(h.state.delayed.is_empty());
    }

    #[test]
    fn manual_update_check_ipc_schedules_the_delayed_check() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        let first = h.state.handle_ipc("internal/update-check");
        let second = h.state.handle_ipc("loop://internal/update-check");
        assert!(first.contains("\"success\":true"), "{first}");
        assert!(second.contains("\"success\":true"), "{second}");
        assert_eq!(h.state.delayed.len(), 1);
        let Reverse(next) = h.state.delayed.peek().expect("queued check");
        assert!(matches!(next.msg, DaemonMsg::UpdateCheck));
        assert!(h.state.update_check_scheduled);
    }

    #[test]
    fn trigger_key_timeout_closes_the_session() {
        // `triggerKeyTimeout` (`docs/05` §1.9) lives in `input::InputState`; the
        // coordinator only feeds it `InputTimer` messages.
        let mut settings = keybind_settings();
        settings.trigger_key_timeout = 0.01;
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        // Opening through the input state arms the timeout.
        h.state.on_key(key_event(true, KeyCode::RightAlt));
        assert!(h.state.session.is_active);
        assert!(h.state.input.next_deadline().is_some());
        // Nothing is due yet.
        h.state.on_input_timer();
        assert!(h.state.session.is_active);
        std::thread::sleep(Duration::from_millis(20));
        h.state.handle_message(DaemonMsg::InputTimer);
        assert!(!h.state.session.is_active);
    }

    #[test]
    fn config_reload_rebuilds_settings_and_resolver() {
        let mut settings = Settings::default();
        settings.keybinds.clear();
        let json = serde_json::to_string_pretty(&settings).unwrap_or_default();
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "loop-coordinator-test-{}-{unique}",
            std::process::id()
        ));
        let path = dir.join("settings.json");
        let written = std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&path, json).is_ok();

        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        if written {
            h.state.settings_path = path.clone();
        } else {
            // Fall back to a missing file: `load_settings` then yields the defaults.
            h.state.settings_path = dir.join("missing-settings.json");
            h.state.settings.keybinds.clear();
        }
        assert!(!h.state.settings.keybinds.is_empty() || !written);

        h.state.reload_settings();
        if written {
            assert!(h.state.settings.keybinds.is_empty());
            assert!(h.state.link_resolver.keybinds.is_empty());
        } else {
            assert_eq!(
                h.state.settings.keybinds.len(),
                Settings::default().keybinds.len()
            );
        }
        assert_eq!(h.state.watcher_state.reloads, 1);
        assert!(!h.state.watcher_state.dirty);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ipc_reload_request_reloads_settings() {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        h.state.handle_message(DaemonMsg::Ipc {
            request: "loop://internal/reload".to_owned(),
            reply: reply_tx,
        });
        let response = reply_rx.try_recv().unwrap_or_default();
        assert!(response.contains("\"success\":true"));
        assert_eq!(h.state.watcher_state.reloads, 1);
    }

    #[test]
    fn quit_stops_the_event_loop() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        let (tx, rx) = mpsc::channel();
        tx.send(DaemonMsg::Quit).expect("channel accepts Quit");
        let result = h.state.run_event_loop(&rx);
        assert!(result.is_ok());
        assert!(!h.state.session.is_active);
    }

    fn stash_action(anchor: loop_core::action::CustomWindowActionAnchor) -> WindowAction {
        let mut action = WindowAction::new(WindowDirection::Stash);
        action.anchor = Some(anchor);
        action
    }

    #[test]
    fn stash_action_stashes_the_window_and_a_second_trigger_reveals_it() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        let action = stash_action(loop_core::action::CustomWindowActionAnchor::Right);

        // First trigger: stash and hide at the right edge (20 px peek).
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action.clone()))
        );
        h.state.close_loop(false);
        let id = WINDOW_ID;
        assert!(h.state.stash.contains(id), "window must be stashed");
        assert!(!h.state.stash.is_revealed(id));
        let info = h
            .state
            .stash
            .info(id)
            .cloned()
            .unwrap_or_else(|| panic!("entry"));
        // 80 % x 80 % anchored right on the 1920x1040 work area.
        assert_eq!(info.revealed_frame, Rect::new(384.0, 104.0, 1536.0, 832.0));
        assert_eq!(info.stashed_frame, Rect::new(1900.0, 104.0, 1536.0, 832.0));
        assert_eq!(info.restore_frame, Rect::new(100.0, 100.0, 800.0, 600.0));
        // The stash manager owns the action, the recording applier saw nothing.
        assert!(h.applied_actions().is_empty());

        // Second trigger: the same action reveals the stashed window.
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action.clone()))
        );
        h.state.close_loop(false);
        assert!(h.state.stash.is_revealed(id));
        assert!(h.applied_actions().is_empty());

        // Third trigger after the throttle window hides it again.
        h.state.start = Instant::now() - Duration::from_secs(1);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action))
        );
        h.state.close_loop(false);
        assert!(!h.state.stash.is_revealed(id));
    }

    #[test]
    fn unstash_and_destroy_remove_the_window_from_the_stash() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        let action = stash_action(loop_core::action::CustomWindowActionAnchor::Bottom);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action))
        );
        h.state.close_loop(false);
        let id = WINDOW_ID;
        assert!(h.state.stash.contains(id));

        // `unstash` drops the window from the stash (the frame write is logged,
        // the fake window cannot be moved).
        let unstash = WindowAction::new(WindowDirection::Unstash);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(unstash))
        );
        h.state.close_loop(false);
        assert!(!h.state.stash.contains(id));

        // A destroyed window leaves the stash as well.
        let action = stash_action(loop_core::action::CustomWindowActionAnchor::Left);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action))
        );
        h.state.close_loop(false);
        assert!(h.state.stash.contains(id));
        h.state.on_window_destroyed(id, None);
        assert!(!h.state.stash.contains(id));
    }

    #[test]
    fn padding_insets_a_left_half_target_by_12_and_6() {
        let padding = PaddingConfiguration {
            window: 12.0,
            external_bar: 0.0,
            top: 12.0,
            bottom: 12.0,
            right: 12.0,
            left: 12.0,
            configure_screen_padding: true,
        };
        let settings = Settings {
            enable_padding: true,
            padding,
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        let left_half = WindowAction::new(WindowDirection::LeftHalf);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(left_half))
        );
        let target = h.state.session.context.get_target_frame().padded;
        // outer padding 12 on every side, inner (window) padding 12 → the inner
        // edge of the half loses 6; `configureScreenPadding` is ignored.
        assert_eq!(target, Rect::new(12.0, 12.0, 942.0, 1016.0));
    }

    #[test]
    fn tray_pause_disables_input_and_resume_restores_it() {
        let mut h = Harness::new(
            keybind_settings(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        assert!(h.state.snapshot.load().enabled);
        h.state
            .handle_message(DaemonMsg::TrayMenu(TrayMenuEvent::Pause));
        assert!(h.state.is_paused());
        assert!(!h.state.snapshot.load().enabled);
        // While paused the trigger key does nothing.
        h.state.on_key(key_event(true, KeyCode::RightAlt));
        assert!(!h.state.session.is_active);

        h.state
            .handle_message(DaemonMsg::TrayMenu(TrayMenuEvent::Resume));
        assert!(!h.state.is_paused());
        assert!(h.state.snapshot.load().enabled);
        h.state.on_key(key_event(true, KeyCode::RightAlt));
        assert!(h.state.session.is_active);
    }

    #[test]
    fn pausing_closes_the_open_session_and_hides_the_overlay() {
        let mut h = Harness::new(
            keybind_settings(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state.on_key(key_event(true, KeyCode::RightAlt));
        assert!(h.state.session.is_active);
        let _ = h.overlays();
        h.state
            .handle_message(DaemonMsg::TrayMenu(TrayMenuEvent::Pause));
        assert!(!h.state.session.is_active);
        assert!(matches!(h.overlays().last(), Some(OverlayMsg::HideAll)));
        // Pausing twice (or resuming while running) is a no-op.
        h.state.set_paused(true);
        h.state.set_paused(false);
        h.state.set_paused(false);
        assert!(h.state.snapshot.load().enabled);
    }

    #[test]
    fn tray_reload_config_rereads_settings_json_immediately() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "loop-coordinator-tray-reload-{}-{unique}",
                std::process::id()
            ));
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let path = dir.join("settings.json");
        assert!(std::fs::write(&path, r#"{"sizeIncrement": 42}"#).is_ok());

        let mut h = Harness::new(
            Settings {
                size_increment: 33.0,
                ..Settings::default()
            },
            FakeProvider::without_window(vec![single_screen()]),
        );
        h.state.settings_path = path;
        h.state
            .handle_message(DaemonMsg::TrayMenu(TrayMenuEvent::ReloadConfig));
        assert_eq!(h.state.settings.size_increment, 42.0);
        assert_eq!(h.state.watcher_state.reloads, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hide_menu_bar_icon_skips_the_tray_and_quit_stops_the_loop() {
        let settings = Settings {
            hide_menu_bar_icon: true,
            ..Settings::default()
        };
        let mut h = Harness::new(
            settings,
            FakeProvider::without_window(vec![single_screen()]),
        );
        assert!(h.state.spawn_tray().is_ok());
        assert!(h.state.tray.is_none(), "no tray icon when hideMenuBarIcon");

        h.state
            .handle_message(DaemonMsg::TrayMenu(TrayMenuEvent::Exit));
        assert!(!h.state.running);
    }

    // -- M5-4 / M5-3 / M5-6 (lane L3) --------------------------------------

    fn snap_screen() -> snap::SnapScreen {
        snap::SnapScreen {
            id: 1,
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            work_area: Rect::new(0.0, 0.0, 1920.0, 1040.0),
        }
    }

    #[test]
    fn window_snapping_off_is_a_no_op() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        let window = fake_window(WINDOW_ID as usize);
        assert!(
            !h.state
                .on_move_size_start(window, Rect::new(600.0, 400.0, 400.0, 300.0))
        );
        assert!(!h.state.snap.is_dragging());
        // Mouse moves and the release do nothing: no preview, no action.
        h.state.on_mouse_move(Point::new(1.0, 540.0), false);
        h.state.on_move_size_end(window);
        assert!(h.applied_actions().is_empty());
        assert!(
            !h.overlays()
                .iter()
                .any(|message| matches!(message, OverlayMsg::ShowPreview(_)))
        );
    }

    #[test]
    fn a_snapped_drag_previews_and_applies_the_action_on_release() {
        let settings = Settings {
            window_snapping: true,
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        let window = fake_window(WINDOW_ID as usize);
        let initial = Rect::new(600.0, 400.0, 400.0, 300.0);
        assert!(h.state.on_move_size_start(window, initial));
        assert!(h.state.snap.is_dragging());

        // One drag frame at the left edge. The live frame comes from Win32 in
        // production (`visible_frame`); the state machine is fed directly here.
        let config = h.state.snap_config();
        let dragged = Rect::new(120.0, 400.0, 400.0, 300.0);
        let effects = h.state.snap.on_drag(
            &config,
            Point::new(1.0, 540.0),
            Some(dragged),
            Some(snap_screen()),
        );
        // The records of the dragged window are erased and it leaves the stash.
        assert!(effects.contains(&snap::SnapEffect::Manipulated { window: WINDOW_ID }));
        match effects.last() {
            Some(snap::SnapEffect::Preview {
                direction, action, ..
            }) => {
                assert_eq!(*direction, WindowDirection::LeftHalf);
                assert_eq!(action.direction, WindowDirection::LeftHalf);
            }
            other => panic!("expected a preview, got {other:?}"),
        }

        // Release: the snapped action runs through the applier.
        h.state.on_move_size_end(window);
        assert!(!h.state.snap.is_dragging());
        let applied = h.applied_actions();
        assert_eq!(applied.len(), 1, "one snapped action: {applied:?}");
        assert_eq!(applied[0].direction, WindowDirection::LeftHalf);
    }

    #[test]
    fn a_stashed_window_is_revealed_by_hovering_its_peek_edge() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        let action = stash_action(loop_core::action::CustomWindowActionAnchor::Right);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action))
        );
        h.state.close_loop(false);
        let id = WINDOW_ID;
        assert!(h.state.stash.contains(id));
        assert!(!h.state.stash.is_revealed(id));

        // The mouse rests on the 20 px peek at the right edge (docs/04 §11.7).
        h.state.on_mouse_move(Point::new(1905.0, 500.0), false);
        assert!(
            h.state.stash.is_revealed(id),
            "the hover reveal must reveal the stashed window"
        );
        // Moving the mouse away hides it again (after the 0.1 s throttle).
        std::thread::sleep(Duration::from_millis(120));
        h.state.on_mouse_move(Point::new(100.0, 500.0), false);
        assert!(!h.state.stash.is_revealed(id));
    }

    #[test]
    fn a_resize_action_on_a_stashed_window_runs_on_window_resized() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        let window = fake_window(WINDOW_ID as usize);
        let action = stash_action(loop_core::action::CustomWindowActionAnchor::Right);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action))
        );
        h.state.close_loop(false);
        assert!(h.state.stash.contains(WINDOW_ID));

        // Branch B: an `unstash` action already moved the window, so the entry
        // is dropped without a frame write (docs/04 §11.3).
        h.state.on_window_resized(
            &WindowAction::new(WindowDirection::Unstash),
            window,
            Some(1),
        );
        assert!(!h.state.stash.contains(WINDOW_ID));

        // Branch F: any other action drops the window from the stash as well.
        assert!(h.state.open_loop(
            TriggerSource::Keybind,
            Selection::new(stash_action(
                loop_core::action::CustomWindowActionAnchor::Right
            ))
        ));
        h.state.close_loop(false);
        assert!(h.state.stash.contains(WINDOW_ID));
        h.state.on_window_resized(&maximize(), window, Some(1));
        assert!(!h.state.stash.contains(WINDOW_ID));
    }

    #[test]
    fn peek_size_change_refreshes_the_stashed_windows_on_reload() {
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        let action = stash_action(loop_core::action::CustomWindowActionAnchor::Right);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action))
        );
        h.state.close_loop(false);
        let before = h
            .state
            .stash
            .info(WINDOW_ID)
            .cloned()
            .unwrap_or_else(|| panic!("entry"));
        assert_eq!(before.stashed_frame.origin.x, 1900.0);

        // A larger peek recomputes the entry of every stashed window. The
        // frames come from the window's live props (`WinWindow::props`), which
        // a fake handle cannot provide — the unit test of the frame math is
        // `stash::tests::on_window_configuration_changed`; here the entry must
        // simply have been refreshed and the window stay stashed.
        h.state.settings.stashed_window_visible_padding = 40.0;
        h.state.on_stash_configuration_changed();
        let after = h
            .state
            .stash
            .info(WINDOW_ID)
            .cloned()
            .unwrap_or_else(|| panic!("entry"));
        assert!(h.state.stash.contains(WINDOW_ID));
        assert_ne!(after.stashed_frame, before.stashed_frame);
        assert_ne!(after.revealed_frame, before.revealed_frame);
    }

    #[test]
    fn autostart_sync_is_off_in_unit_tests() {
        // `autostart_sync` stays off outside `run_daemon`, so a test never
        // writes to `HKCU\...\Run`; `sync_autostart_for` is the explicit entry.
        let before = loop_win::registry::autostart_registered_command();
        let mut h = Harness::new(
            Settings {
                launch_at_login: true,
                ..Settings::default()
            },
            FakeProvider::without_window(vec![single_screen()]),
        );
        assert!(!h.state.autostart_sync);
        assert!(h.state.sync_autostart().is_none());
        assert_eq!(
            loop_win::registry::autostart_registered_command(),
            before,
            "the registry must not change"
        );
    }

    #[test]
    fn a_stash_action_lands_on_the_screen_of_its_edge() {
        // `getScreenForEdge` (docs/04 §11.3 A): left → the leftmost screen of
        // the row, right → the rightmost, bottom → the bottommost of the
        // column; a single screen keeps itself.
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(two_screens()),
        );
        h.state.refresh_screens();
        let left = h.state.screen_info(1).unwrap_or_else(|| panic!("screen 1"));
        let right = h.state.screen_info(2).unwrap_or_else(|| panic!("screen 2"));
        let edge_screen = |state: &DaemonState, current: &ScreenInfo, edge: StashEdge| {
            state.screen_for_edge(current, edge).map(|screen| screen.id)
        };
        assert_eq!(edge_screen(&h.state, &left, StashEdge::Right), Some(2));
        assert_eq!(edge_screen(&h.state, &right, StashEdge::Left), Some(1));
        // The extreme screens keep their own screen.
        assert_eq!(edge_screen(&h.state, &left, StashEdge::Left), Some(1));
        assert_eq!(edge_screen(&h.state, &right, StashEdge::Right), Some(2));
        // No screen below the row: the current screen stays.
        assert_eq!(edge_screen(&h.state, &left, StashEdge::Bottom), Some(1));
    }

    #[test]
    fn a_stash_action_on_the_second_screen_reveals_there() {
        // The window sits on the first screen; a right stash still lands on the
        // rightmost screen of the row (docs/04 §11.3 A) and the same action
        // toggles it again on that screen.
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(two_screens()),
        );
        let action = stash_action(loop_core::action::CustomWindowActionAnchor::Right);
        assert!(
            h.state
                .open_loop(TriggerSource::Keybind, Selection::new(action.clone()))
        );
        h.state.close_loop(false);
        let info = h
            .state
            .stash
            .info(WINDOW_ID)
            .cloned()
            .unwrap_or_else(|| panic!("entry"));
        assert_eq!(info.screen_id, 2, "the right edge is on the right screen");
        // The same action toggles the window it stashed on screen 2: it is
        // revealed again (the frame write itself fails on a fake handle, so
        // only the state change is asserted).
        assert!(
            h.state
                .apply_stash_action(&action, Some(fake_window(WINDOW_ID as usize)), None)
                .is_some()
        );
        assert!(h.state.stash.is_revealed(WINDOW_ID));
    }

    #[test]
    fn right_drag_gesture_opens_after_sixteen_pixels_and_applies_on_release() {
        let settings = Settings {
            right_drag_gesture: true,
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        let origin = Point::new(500.0, 500.0);
        h.state
            .on_mouse_button(true, MouseButton::Right, origin, false);
        assert!(!h.state.session.is_active);
        assert!(h.state.right_drag.is_dragging());

        // Below the 16 px threshold nothing opens.
        h.state.on_mouse_move(Point::new(510.0, 500.0), false);
        assert!(!h.state.session.is_active);

        // 16 px opens the radial menu, triggered by the mouse.
        h.state.on_mouse_move(Point::new(516.0, 500.0), false);
        assert!(h.state.session.is_active);
        assert_eq!(h.state.session.triggered_by, TriggerSource::Mouse);
        assert_eq!(h.state.session.source, ActionSource::Mouse);
        assert!(h.state.right_drag.is_open());
        // While the gesture is open the hook swallows the right-button release.
        assert!(h.state.snapshot.load().right_drag_active);

        // Moving right of the centre selects the right slot (`rightHalf`).
        h.state.on_mouse_move(Point::new(596.0, 500.0), false);
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::RightHalf
        );

        // Releasing closes the loop and applies the selection.
        h.state
            .on_mouse_button(false, MouseButton::Right, Point::new(596.0, 500.0), false);
        assert!(!h.state.session.is_active);
        assert_eq!(
            h.applied_actions()
                .iter()
                .map(|action| action.direction)
                .collect::<Vec<_>>(),
            vec![WindowDirection::RightHalf]
        );
        assert!(!h.state.right_drag.is_dragging());
        assert!(!h.state.snapshot.load().right_drag_active);
    }

    #[test]
    fn right_drag_short_click_never_opens_the_loop() {
        let settings = Settings {
            right_drag_gesture: true,
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        assert!(h.state.snapshot.load().right_drag_gesture);
        h.state
            .on_mouse_button(true, MouseButton::Right, Point::new(500.0, 500.0), false);
        // ~14 px of diagonal travel: still an ordinary right click.
        h.state.on_mouse_move(Point::new(510.0, 510.0), false);
        assert!(!h.state.session.is_active);
        h.state
            .on_mouse_button(false, MouseButton::Right, Point::new(510.0, 510.0), false);
        assert!(!h.state.session.is_active);
        assert!(h.applied_actions().is_empty());
        assert!(!h.state.right_drag.is_dragging());
        // The release of a plain click is never swallowed.
        assert!(!h.state.snapshot.load().right_drag_active);
        // A move after the release cannot open the menu either.
        h.state.on_mouse_move(Point::new(900.0, 500.0), false);
        assert!(!h.state.session.is_active);
    }

    #[test]
    fn right_drag_disabled_ignores_the_right_button() {
        // `rightDragGesture` defaults to `false`: the right button is never
        // hooked and the snapshot tells the hook to pass everything (`09 U-04`).
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        assert!(!h.state.settings.right_drag_gesture);
        let snapshot = h.state.snapshot.load();
        assert!(!snapshot.right_drag_gesture);
        assert!(!snapshot.right_drag_active);

        h.state
            .on_mouse_button(true, MouseButton::Right, Point::new(500.0, 500.0), false);
        assert!(!h.state.right_drag.is_dragging());
        h.state.on_mouse_move(Point::new(800.0, 500.0), false);
        assert!(!h.state.session.is_active);
        h.state
            .on_mouse_button(false, MouseButton::Right, Point::new(800.0, 500.0), false);
        assert!(!h.state.session.is_active);
        assert!(h.applied_actions().is_empty());
        assert!(!h.state.snapshot.load().right_drag_active);
    }

    #[test]
    fn animation_ticks_use_delayed_messages() {
        // M6-2: a running tween queues `DaemonMsg::AnimationTick` through the
        // delayed-message heap (the coordinator never sleeps). With no tween
        // running nothing is queued and a stray tick is a no-op.
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::without_window(vec![single_screen()]),
        );
        h.state.animation.set_system_animations(true);
        assert!(!h.state.animation.is_animating());
        h.state.schedule_animation_tick();
        assert!(h.state.delayed.is_empty());
        assert_eq!(h.state.animation_deadline, None);

        h.state.handle_message(DaemonMsg::AnimationTick);
        assert!(!h.state.animation.is_animating());
        assert!(h.state.delayed.is_empty());
    }

    #[test]
    fn animation_tick_survives_a_failed_frame_write() {
        // A tween whose first `SetWindowPos` fails (the fake window handle)
        // finishes on that step and queues no further tick, so a dead window
        // never keeps the animator alive.
        let mut h = Harness::new(
            Settings::default(),
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state.animation.set_system_animations(true);
        let window = fake_window(WINDOW_ID as usize);
        let now = Instant::now();
        let tween = animation::FrameTween::new(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Rect::new(400.0, 0.0, 100.0, 100.0),
            now,
        );
        assert!(tween.duration() >= animation::MIN_DURATION);
        let next = h.state.animation.start(window, tween, now);
        assert_eq!(next, None, "the failed write ends the tween");
        assert!(!h.state.animation.is_animating());
        h.state.schedule_animation_tick();
        assert!(h.state.delayed.is_empty());
    }

    #[test]
    fn system_animations_flag_gates_the_resize_tween() {
        // `animateWindowResizes` on, but `SPI_GETCLIENTAREAANIMATION` false:
        // the frame engine falls back to the instantaneous write (`09 U-11`).
        let settings = Settings {
            animate_window_resizes: true,
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        h.state.animation.set_system_animations(false);
        assert!(!animation::should_animate_window_resizes(
            &h.state.settings,
            h.state.animation.system_animations()
        ));
        h.state.animation.set_system_animations(true);
        assert!(animation::should_animate_window_resizes(
            &h.state.settings,
            h.state.animation.system_animations()
        ));
    }

    // -- touchpad gestures (M6-1) ------------------------------------------

    /// Three fingers around `(x, y)` in pad millimetres.
    fn touch_frame(x: f64, y: f64) -> crate::daemon::gestures::TouchFrame {
        use crate::daemon::gestures::{TouchFrame, TouchPoint};
        TouchFrame::new([
            TouchPoint {
                id: 1,
                x,
                y: y - 5.0,
            },
            TouchPoint {
                id: 2,
                x: x - 5.0,
                y: y + 5.0,
            },
            TouchPoint {
                id: 3,
                x: x + 5.0,
                y: y + 5.0,
            },
        ])
    }

    #[test]
    fn a_three_finger_swipe_applies_its_gesture_binding() {
        use loop_core::bindings::{ActivationZone, GestureAction, GestureBinding, GestureKind};

        let settings = Settings {
            enable_gestures: true,
            preview_visibility: false,
            gestures: vec![GestureBinding::new(
                default_uuid(40),
                None,
                3,
                GestureKind::SwipeLeft,
                GestureAction::SingleAction {
                    target: BindingTarget::Action {
                        action: WindowAction::new(WindowDirection::LeftHalf),
                    },
                },
                ActivationZone::Anywhere,
            )],
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        // Anywhere on the pad: the cursor is inside the fake window.
        h.state.cursor = Point::new(300.0, 300.0);
        h.state
            .handle_message(DaemonMsg::Gesture(touch_frame(50.0, 30.0)));
        assert!(h.state.gestures.is_active());
        h.state
            .handle_message(DaemonMsg::Gesture(touch_frame(35.0, 30.0)));
        assert_eq!(h.state.session.triggered_by, TriggerSource::Gesture);
        assert!(
            h.applied_actions()
                .iter()
                .any(|action| action.direction == WindowDirection::LeftHalf)
        );
        // Lifting every finger ends the stroke and closes the session.
        h.state.handle_message(DaemonMsg::Gesture(
            crate::daemon::gestures::TouchFrame::default(),
        ));
        assert!(!h.state.gestures.is_active());
        assert!(!h.state.session.is_active);
    }

    #[test]
    fn a_two_finger_swipe_opens_the_radial_menu_in_the_titlebar() {
        let settings = Settings {
            enable_gestures: true,
            ..Settings::default()
        };
        let mut h = Harness::new(settings, FakeProvider::with_window(vec![single_screen()]));
        // Cursor inside the title bar band of the window at (100, 100).
        h.state.cursor = Point::new(300.0, 120.0);
        let two_fingers = |y: f64| {
            use crate::daemon::gestures::{TouchFrame, TouchPoint};
            TouchFrame::new([
                TouchPoint { id: 1, x: 45.0, y },
                TouchPoint { id: 2, x: 55.0, y },
            ])
        };
        h.state
            .handle_message(DaemonMsg::Gesture(two_fingers(25.0)));
        h.state
            .handle_message(DaemonMsg::Gesture(two_fingers(14.0)));
        assert!(h.state.session.is_active);
        assert_eq!(h.state.session.triggered_by, TriggerSource::Gesture);
        assert_eq!(
            h.state.session.current_action().direction,
            WindowDirection::NoSelection
        );
        // A third finger landing force-closes the gesture session.
        h.state
            .handle_message(DaemonMsg::Gesture(touch_frame(50.0, 20.0)));
        assert!(!h.state.session.is_active);
    }

    #[test]
    fn gestures_stay_off_while_disabled_or_paused() {
        use loop_core::bindings::{ActivationZone, GestureAction, GestureBinding, GestureKind};

        let gesture = GestureBinding::new(
            default_uuid(41),
            None,
            3,
            GestureKind::SwipeLeft,
            GestureAction::SingleAction {
                target: BindingTarget::Action {
                    action: WindowAction::new(WindowDirection::LeftHalf),
                },
            },
            ActivationZone::Anywhere,
        );
        // `enableGestures` off: frames are ignored even with a matching binding.
        let mut h = Harness::new(
            Settings {
                enable_gestures: false,
                gestures: vec![gesture.clone()],
                ..Settings::default()
            },
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state
            .handle_message(DaemonMsg::Gesture(touch_frame(50.0, 30.0)));
        h.state
            .handle_message(DaemonMsg::Gesture(touch_frame(35.0, 30.0)));
        assert!(!h.state.session.is_active);
        assert!(!h.state.gestures.is_active());
        assert!(h.applied_actions().is_empty());
        // `spawn_raw_input` registers nothing while the setting is off.
        assert!(h.state.spawn_raw_input().is_ok());

        // Paused from the tray: frames are ignored too.
        let mut h = Harness::new(
            Settings {
                enable_gestures: true,
                gestures: vec![gesture],
                ..Settings::default()
            },
            FakeProvider::with_window(vec![single_screen()]),
        );
        h.state.set_paused(true);
        h.state
            .handle_message(DaemonMsg::Gesture(touch_frame(50.0, 30.0)));
        h.state
            .handle_message(DaemonMsg::Gesture(touch_frame(35.0, 30.0)));
        assert!(!h.state.session.is_active);
        assert!(!h.state.gestures.is_active());
    }
}
