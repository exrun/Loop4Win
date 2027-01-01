//! Keyboard + mouse input for the daemon (batch B3, M3-3 and M3-4).
//!
//! Spec: `docs/05-input-ui.md` §1 (keyboard trigger state machine), §2 (hold
//! trigger / key-up / repeats), §3 (mouse radial selection), §4 (middle click),
//! §12 (adjudications 1, 2, 12, 13, 17, 21), `docs/09-windows-ux-adaptation.md`
//! U-03 (scan codes), U-04 (middle click off by default), U-15 (own-window
//! isolation) and `docs/02-architecture.md` §2 / §7.4 (`HookSnapshot`).
//!
//! Everything here is pure state + pure functions: no Win32 calls, no sleeping,
//! no globals. The coordinator (lane L1) owns the instances and feeds them
//! events; the hook thread only reads a published [`HookSnapshot`].
//!
//! # Coordinator contract
//!
//! ```text
//! config reload : let snapshot = HookSnapshot::from_settings(&settings);
//!                 handle.store(snapshot);                 // SnapshotHandle (Clone)
//! hook thread   : handle.should_swallow(down, vk, scan, extended, injected)
//!                 // or should_swallow_key(&snapshot, down, vk, scan, extended, injected)
//! open / close  : handle.store(handle.load().with_session_open(true));
//! own window    : handle.store(handle.load().with_own_window_focused(true));
//!                 handle.store(handle.load().with_enabled(false));  // pause
//! key event     : input.handle_key(&snapshot, KeyEvent::at(down, vk, scan,
//!                                         extended, injected, repeat, now_ms))
//!                 -> Vec<InputOutcome>, applied in order (see below)
//! timer         : input.next_deadline() -> Option<u64> (ms); schedule a
//!                 DaemonMsg::Delayed, then input.on_timer(&snapshot, now_ms)
//! mouse move    : radial.update_mouse(pt) -> Option<RadialSelection>
//!                 if sel.changed { change_action(sel.action) }
//! left click    : radial.activate_next_cycle(loop_open, can_select_next_cycle)
//! middle click  : middle.handle(&snapshot, down, button, injected,
//!                               session_open, at_ms) -> Vec<InputOutcome>
//! ```
//!
//! ## Applying [`InputOutcome`]
//!
//! * [`InputOutcome::Swallow`] / [`InputOutcome::Pass`] — advisory echo of the
//!   resolver's consume/forward decision. The hook has already decided the real
//!   swallow/pass from the snapshot ([`should_swallow_key`]); the coordinator
//!   does not need to act on these.
//! * [`InputOutcome::Ignore`] — the event was dropped without touching state
//!   (injected, disabled, or own-window focused, `09 U-15`). Nothing to do.
//! * [`InputOutcome::OpenLoop`] — `open_loop(action, source, reverse_cycle)`.
//!   `reverse_cycle` is `Selection.reverseCycleWithShift`; `bypassed` marks a
//!   `bypassTriggerKey` keybind. `keybind_index` indexes
//!   [`HookSnapshot::keybinds`] (`None` = plain trigger open, action is
//!   `noSelection`).
//! * [`InputOutcome::ChangeSelection`] — `change_action(action)` on an already
//!   open session (same fields as `OpenLoop`, without `source`).
//! * [`InputOutcome::CycleNext`] / [`InputOutcome::CyclePrevious`] — the same
//!   cycle keybind was pressed again: advance the active cycle (reverse when
//!   Shift is held). `CycleActionCoordinator` owns the actual step.
//! * [`InputOutcome::DelayedOpen`] — a delayed open (`triggerDelay > 0`) was
//!   scheduled/updated; schedule a `DaemonMsg::Delayed` for `at_ms` and call
//!   [`InputState::on_timer`] when it fires.
//! * [`InputOutcome::CancelDelayedOpen`] — cancel the pending delayed open.
//! * [`InputOutcome::CloseLoop`] — trigger released or `triggerKeyTimeout`
//!   fired: close the loop and apply the current selection.
//! * [`InputOutcome::CancelLoop`] — Escape: close without applying.
//!
//! # Keybind identity instead of `uuid::Uuid`
//!
//! `loop-app` does not depend on `uuid` directly, so outcomes carry
//! `keybind_index: Option<usize>` into [`HookSnapshot::keybinds`] instead of a
//! raw `Uuid`. [`HookSnapshot::keybind`] returns the `&Keybind`, whose `id`
//! field is the `Uuid` (`Keybind::id`), and every `WindowAction` in an outcome
//! already carries that same id (`Keybind::resolved_action` gives the action
//! the keybind's id).
//!
//! # Deviations from the macOS source (documented)
//!
//! * Key identity: scan code + extended first, VK fallback
//!   (`KeyCode::key_from_event`, `09 U-03`). Key-up of a *trigger* key closes
//!   the loop (Windows triggers are ordinary keys; the source only closed on
//!   `flagsChanged`/`modifierUp`).
//! * Trigger delay threshold is `triggerDelay > 0` (`05 §12-1`), not `> 0.1`.
//! * No 50 ms `KeybindOpenRequest` wait: the opening decision is synchronous
//!   (`05 §12-17`). `has_target_window` stands in for `checkIfLoopHasNoWindow`.
//! * Swallow/pass is decided by the hook from the snapshot; resolver outcomes
//!   echo it but are not authoritative.
//! * The `systemKeybindCache` force-close rule is not implemented (`05 §12-18`).
//! * The single-directional-slot early return is fixed (`05 §12-12`): one
//!   directional slot is selected directly in the outer ring.
//! * Radial angle uses `atan2(dy, dx)` in y-down screen coordinates `+ 90°`
//!   (`05 §12-21`), not `Point::angle_to` (which is `-atan2`, y-up convention).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

use loop_core::action::WindowAction;
use loop_core::bindings::Keybind;
use loop_core::config::Settings;
use loop_core::direction::WindowDirection;
use loop_core::geom::{Point, Rect};
use loop_core::keycode::{KeyCode, fold_sides};
use loop_win::hooks::MouseButton;

use crate::daemon::TriggerSource;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Maximum interval between the two taps of a double-click trigger
/// (`DoubleClickTimer.doubleClickInterval = min(system, 0.4 s)`).
pub const DOUBLE_CLICK_INTERVAL_MS: u64 = 400;

/// `0x100` bit marking an extended (`E0`) scan code in a physical key index.
pub const EXTENDED_SCAN_BIT: u32 = 0x100;

/// Base of the virtual-key fallback range (`KeyCode::Unknown(vk)`).
const VK_FALLBACK_BASE: u32 = 0x8000_0000;

/// `directionalActionDistance` (`05 §3.1`): distance at which directional slots
/// start, before thickness compensation.
pub const DIRECTIONAL_ACTION_DISTANCE: f64 = 50.0;

/// `noActionDistance` (`05 §3.1`): inside this distance nothing is selected.
pub const NO_ACTION_DISTANCE: f64 = 10.0;

/// Edge compensation threshold (`05 §3.4`, `edgeThreshold`).
pub const EDGE_THRESHOLD: f64 = 1.0;

/// How far the virtual cursor may move past a screen edge (`05 §3.4`).
pub const EDGE_MAX_OFFSET: f64 = 50.0;

/// Default `radialMenuThickness` (`05 §7.1`).
pub const DEFAULT_RADIAL_MENU_THICKNESS: f64 = 22.0;

// ---------------------------------------------------------------------------
// Physical key indices (09 U-03)
// ---------------------------------------------------------------------------

/// Index of a logical key in the snapshot's physical lookup tables: the US
/// scan code with the extended bit (`scan | 0x100`) for known keys, or the
/// virtual key in a separate fallback range for [`KeyCode::Unknown`].
///
/// The hook resolves a raw event to a [`KeyCode`] with
/// [`KeyCode::key_from_event`] (scan code first, VK fallback) and then looks
/// the key up by this index, which keeps matching layout and IME independent.
pub fn key_physical_index(key: KeyCode) -> u32 {
    let (scan, extended) = key.scan_code();
    if scan != 0 {
        u32::from(scan) | if extended { EXTENDED_SCAN_BIT } else { 0 }
    } else {
        VK_FALLBACK_BASE | u32::from(key.to_vk())
    }
}

/// Right-side partner of a left-side modifier, so both sides share one
/// physical index entry.
fn opposite_side(key: KeyCode) -> Option<KeyCode> {
    match key {
        KeyCode::LeftShift => Some(KeyCode::RightShift),
        KeyCode::LeftControl => Some(KeyCode::RightControl),
        KeyCode::LeftAlt => Some(KeyCode::RightAlt),
        KeyCode::LeftWin => Some(KeyCode::RightWin),
        KeyCode::RightShift => Some(KeyCode::LeftShift),
        KeyCode::RightControl => Some(KeyCode::LeftControl),
        KeyCode::RightAlt => Some(KeyCode::LeftAlt),
        KeyCode::RightWin => Some(KeyCode::LeftWin),
        _ => None,
    }
}

/// Every physical index `key` covers: its own and, for modifiers, the opposite
/// side (a folded `LeftShift` keybind must also cover `RightShift`).
fn key_indices(key: KeyCode) -> Vec<u32> {
    let mut indices = vec![key_physical_index(key)];
    if let Some(opposite) = opposite_side(key) {
        indices.push(key_physical_index(opposite));
    }
    indices
}

// ---------------------------------------------------------------------------
// HookSnapshot
// ---------------------------------------------------------------------------

/// A resolved keybind, ready to be matched by the input state machine.
#[derive(Clone, Debug, PartialEq)]
pub struct KeybindEntry {
    /// Index of the keybind in [`HookSnapshot::keybinds`].
    pub keybind_index: usize,
    /// Folded action keys used to look this entry up. For the Shift-reverse
    /// variant of a cycle keybind this includes `LeftShift`.
    pub action_keys: BTreeSet<KeyCode>,
    /// The resolved action. Its `id` equals the keybind's `id`.
    pub action: WindowAction,
    /// Whether the keybind bypasses the trigger key (`bypassTriggerKey`).
    pub bypass: bool,
}

/// Read-only snapshot of everything the hook thread and [`InputState`] need.
///
/// Built from [`Settings`] with [`HookSnapshot::from_settings`] (or
/// [`build_snapshot`]), published through a [`SnapshotHandle`]. Rebuild and
/// store it on config reload, session open/close, own-window focus changes and
/// pause/resume (`docs/02 §2`).
#[derive(Clone, Debug, PartialEq)]
pub struct HookSnapshot {
    /// Raw trigger keys from settings, in sorted order (`triggerKey`).
    pub trigger_keys: Vec<KeyCode>,
    /// Trigger keys with sides folded when `!is_side_dependent`.
    pub normalized_trigger_keys: BTreeSet<KeyCode>,
    /// `sideDependentTriggerKey`.
    pub is_side_dependent: bool,
    /// Active keybinds: assigned, matchable and not part of a conflict group
    /// (conflicting keybinds are all disabled). [`KeybindEntry::keybind_index`]
    /// indexes into this list.
    pub keybinds: Vec<Keybind>,
    /// `false` while input handling is paused (hook returns pass).
    pub enabled: bool,
    /// `true` while a `Loop4Win.exe` window is in the foreground (`09 U-15`).
    pub own_window_focused: bool,
    /// Whether a loop session is currently open. Used by the cheap hook-side
    /// swallow predicate (coordinator publishes it).
    pub session_open: bool,
    /// `middleClickTriggersLoop` (default `false`, `09 U-04`).
    pub middle_click_enabled: bool,
    /// `enableTriggerDelayOnMiddleClick && triggerDelay > 0`.
    pub middle_click_trigger_delay: bool,
    /// `rightDragGesture` (`docs/09` U-04, `M6-6`): the right button drives
    /// the radial gesture. Off (default): the right button is never hooked.
    pub right_drag_gesture: bool,
    /// `true` while a right-drag gesture has opened the radial menu: the hook
    /// swallows the right-button release (published by the coordinator).
    pub right_drag_active: bool,
    /// `doubleClickToTrigger`.
    pub double_click_to_trigger: bool,
    /// `triggerDelay` in milliseconds; `0` = disabled (`05 §12-1`).
    pub trigger_delay_ms: u64,
    /// `triggerKeyTimeout` in milliseconds; `0` = disabled.
    pub trigger_key_timeout_ms: u64,
    /// `!disableCursorInteraction`: the cursor selects radial actions while
    /// the loop is open (`docs/05` §3, `docs/07` M4-4).
    pub cursor_interaction_enabled: bool,
    /// `cycleBackwardsOnShiftPressed`.
    pub cycle_backwards_on_shift: bool,
    /// Normal keybind table, keyed by folded action keys (trigger excluded).
    pub actions_by_keybind: BTreeMap<BTreeSet<KeyCode>, KeybindEntry>,
    /// Bypass keybind table, keyed by folded keys (trigger excluded).
    pub bypassed_by_keybind: BTreeMap<BTreeSet<KeyCode>, KeybindEntry>,
    /// Action key sets that mean "reverse the cycle" (`keys ∪ {Shift}`).
    pub backward_cycle_keys: BTreeSet<BTreeSet<KeyCode>>,
    /// Physical indices of the trigger keys (swallow table).
    pub trigger_key_indices: BTreeSet<u32>,
    /// Physical indices of every key of every active keybind (swallow table).
    pub keybind_key_indices: BTreeSet<u32>,
    /// Physical indices of every key of every bypass keybind (swallow table).
    pub bypass_key_indices: BTreeSet<u32>,
}

impl Default for HookSnapshot {
    fn default() -> Self {
        Self {
            trigger_keys: Vec::new(),
            normalized_trigger_keys: BTreeSet::new(),
            is_side_dependent: true,
            keybinds: Vec::new(),
            enabled: true,
            own_window_focused: false,
            session_open: false,
            middle_click_enabled: false,
            middle_click_trigger_delay: false,
            right_drag_gesture: false,
            right_drag_active: false,
            double_click_to_trigger: false,
            trigger_delay_ms: 0,
            trigger_key_timeout_ms: 0,
            cursor_interaction_enabled: true,
            cycle_backwards_on_shift: false,
            actions_by_keybind: BTreeMap::new(),
            bypassed_by_keybind: BTreeMap::new(),
            backward_cycle_keys: BTreeSet::new(),
            trigger_key_indices: BTreeSet::new(),
            keybind_key_indices: BTreeSet::new(),
            bypass_key_indices: BTreeSet::new(),
        }
    }
}

/// `seconds` as whole milliseconds; non-positive or non-finite values disable
/// the timer (`05 §12-1`: `triggerDelay > 0` is the threshold).
fn delay_ms(seconds: f64) -> u64 {
    if seconds > 0.0 && seconds.is_finite() {
        (seconds * 1000.0).round() as u64
    } else {
        0
    }
}

impl HookSnapshot {
    /// Builds the snapshot for `settings` (`docs/02 §2`: trigger key,
    /// scan-code-indexed keybind tables, settings switches).
    pub fn from_settings(settings: &Settings) -> Arc<HookSnapshot> {
        Arc::new(Self::assemble(settings))
    }

    fn assemble(settings: &Settings) -> HookSnapshot {
        let trigger_keys: BTreeSet<KeyCode> = settings.trigger_key.clone();
        let is_side_dependent = settings.side_dependent_trigger_key;
        let normalized_trigger_keys = if is_side_dependent {
            trigger_keys.clone()
        } else {
            fold_sides(&trigger_keys)
        };

        // Keybinds sharing their keys (or a keybind that can never match) are
        // disabled; conflicting groups disable every member (`05 §1.5`).
        let conflicting =
            Keybind::all_conflicting_ids(&settings.keybinds, &trigger_keys, is_side_dependent);
        let resolver = settings.link_resolver();
        let mut keybinds: Vec<Keybind> = Vec::new();
        let mut actions_by_keybind: BTreeMap<BTreeSet<KeyCode>, KeybindEntry> = BTreeMap::new();
        let mut bypassed_by_keybind: BTreeMap<BTreeSet<KeyCode>, KeybindEntry> = BTreeMap::new();

        for keybind in &settings.keybinds {
            if conflicting.contains(&keybind.id) {
                continue;
            }
            if !keybind.is_matchable(&trigger_keys, is_side_dependent) {
                continue;
            }
            let Some(action) = keybind.resolved_action(&resolver) else {
                continue;
            };
            let action_keys = fold_sides(&keybind.keys);
            let table = if keybind.bypass_trigger_key {
                &mut bypassed_by_keybind
            } else {
                &mut actions_by_keybind
            };
            if table.contains_key(&action_keys) || keybinds.len() > usize::MAX - 1 {
                continue;
            }
            table.insert(
                action_keys.clone(),
                KeybindEntry {
                    keybind_index: keybinds.len(),
                    action_keys,
                    action,
                    bypass: keybind.bypass_trigger_key,
                },
            );
            keybinds.push(keybind.clone());
        }

        // Shift-reverse entries for cycle keybinds (`WindowActionCache`).
        let mut backward_cycle_keys: BTreeSet<BTreeSet<KeyCode>> = BTreeSet::new();
        let trigger_base_modifiers = fold_sides(&trigger_keys);
        if settings.cycle_backwards_on_shift_pressed
            && !trigger_base_modifiers.contains(&KeyCode::LeftShift)
        {
            let mut additions: Vec<(BTreeSet<KeyCode>, KeybindEntry)> = Vec::new();
            for (keys, entry) in &actions_by_keybind {
                if entry.action.direction != WindowDirection::Cycle
                    || keys.contains(&KeyCode::LeftShift)
                {
                    continue;
                }
                let mut reverse = keys.clone();
                reverse.insert(KeyCode::LeftShift);
                if actions_by_keybind.contains_key(&reverse)
                    || bypassed_by_keybind.contains_key(&reverse)
                {
                    continue;
                }
                let mut variant = entry.clone();
                variant.action_keys = reverse.clone();
                additions.push((reverse.clone(), variant));
                backward_cycle_keys.insert(reverse);
            }
            for (keys, entry) in additions {
                actions_by_keybind.insert(keys, entry);
            }
        }

        // Physical key tables for the cheap hook-side swallow predicate.
        let mut trigger_key_indices: BTreeSet<u32> = BTreeSet::new();
        for key in &normalized_trigger_keys {
            trigger_key_indices.extend(key_indices(*key));
        }
        let mut keybind_key_indices: BTreeSet<u32> = BTreeSet::new();
        for keys in actions_by_keybind.keys().chain(backward_cycle_keys.iter()) {
            for key in keys {
                keybind_key_indices.extend(key_indices(*key));
            }
        }
        let mut bypass_key_indices: BTreeSet<u32> = BTreeSet::new();
        for keys in bypassed_by_keybind.keys() {
            for key in keys {
                bypass_key_indices.extend(key_indices(*key));
            }
        }

        let trigger_delay_ms = delay_ms(settings.trigger_delay);
        HookSnapshot {
            trigger_keys: trigger_keys.into_iter().collect(),
            normalized_trigger_keys,
            is_side_dependent,
            keybinds,
            enabled: true,
            own_window_focused: false,
            session_open: false,
            middle_click_enabled: settings.middle_click_triggers_loop,
            middle_click_trigger_delay: settings.enable_trigger_delay_on_middle_click
                && trigger_delay_ms > 0,
            right_drag_gesture: settings.right_drag_gesture,
            right_drag_active: false,
            double_click_to_trigger: settings.double_click_to_trigger,
            trigger_delay_ms,
            trigger_key_timeout_ms: delay_ms(settings.trigger_key_timeout),
            cursor_interaction_enabled: cursor_selection_enabled(settings),
            cycle_backwards_on_shift: settings.cycle_backwards_on_shift_pressed,
            actions_by_keybind,
            bypassed_by_keybind,
            backward_cycle_keys,
            trigger_key_indices,
            keybind_key_indices,
            bypass_key_indices,
        }
    }

    fn rebuilt(&self, change: impl FnOnce(&mut HookSnapshot)) -> Arc<HookSnapshot> {
        let mut copy = self.clone();
        change(&mut copy);
        Arc::new(copy)
    }

    /// A copy with input handling enabled or paused.
    pub fn with_enabled(&self, enabled: bool) -> Arc<HookSnapshot> {
        self.rebuilt(|snapshot| snapshot.enabled = enabled)
    }

    /// A copy with the own-window flag set (`09 U-15`).
    pub fn with_own_window_focused(&self, focused: bool) -> Arc<HookSnapshot> {
        self.rebuilt(|snapshot| snapshot.own_window_focused = focused)
    }

    /// A copy with the session-open flag set (hook-side swallow table).
    pub fn with_session_open(&self, open: bool) -> Arc<HookSnapshot> {
        self.rebuilt(|snapshot| snapshot.session_open = open)
    }

    /// A copy with the right-drag swallow flag set (`M6-6`, `docs/09` U-04).
    pub fn with_right_drag_active(&self, active: bool) -> Arc<HookSnapshot> {
        self.rebuilt(|snapshot| snapshot.right_drag_active = active)
    }

    /// The keybind at `index` in [`Self::keybinds`], whose `id` field is the
    /// keybind's `Uuid`.
    pub fn keybind(&self, index: usize) -> Option<&Keybind> {
        self.keybinds.get(index)
    }
}

/// Builds the hook snapshot for `settings`; a free-function alias of
/// [`HookSnapshot::from_settings`].
pub fn build_snapshot(settings: &Settings) -> Arc<HookSnapshot> {
    HookSnapshot::from_settings(settings)
}

/// `!disableCursorInteraction` (`docs/05` §3: the mouse radial observer is
/// skipped entirely when cursor interaction is disabled, `docs/07` M4-4).
///
/// Coordinator contract: skip `MouseRadialState::update_mouse*` and the
/// left-click `activate_next_cycle` while this is `false`; the keyboard
/// trigger, keybinds and the middle click are unaffected.
pub fn cursor_selection_enabled(settings: &Settings) -> bool {
    !settings.disable_cursor_interaction
}

/// Cheap hook-side swallow predicate (`docs/02 §7.4`, `05 §12-17`).
///
/// Returns `true` when the key event should be swallowed (the hook procedure
/// returns non-zero), `false` to pass it through. It uses only the published
/// snapshot — no coordinator state — so it is safe to call on the hook thread:
///
/// * injected events, paused input and own-window focus never swallow;
/// * the trigger keys swallow on press and release;
/// * keys of a `bypassTriggerKey` keybind swallow (they trigger without the
///   trigger key);
/// * while `snapshot.session_open`, every key of every active keybind, the
///   trigger keys and Escape swallow (press *and* release, so a matched key
///   sequence never leaks into the foreground app);
/// * everything else passes, so ordinary typing is never swallowed.
pub fn should_swallow_key(
    snapshot: &HookSnapshot,
    down: bool,
    vk: u16,
    scan: u16,
    extended: bool,
    injected: bool,
) -> bool {
    // Presses and releases of a swallowed key are both swallowed.
    let _ = down;
    if injected || !snapshot.enabled || snapshot.own_window_focused {
        return false;
    }
    let Some(key) = KeyCode::key_from_event(scan, extended, vk) else {
        return false;
    };
    snapshot_swallows_key(snapshot, key, snapshot.session_open)
}

/// Shared swallow check for a resolved key.
fn snapshot_swallows_key(snapshot: &HookSnapshot, key: KeyCode, session_open: bool) -> bool {
    let index = key_physical_index(key);
    if snapshot.trigger_key_indices.contains(&index) {
        return true;
    }
    if snapshot.bypass_key_indices.contains(&index) {
        return true;
    }
    session_open && (key == KeyCode::Escape || snapshot.keybind_key_indices.contains(&index))
}

/// Hook-side swallow predicate for mouse buttons (`M6-6`, `docs/09` U-04).
///
/// Only the right-button *release* of an open right-drag gesture is
/// swallowed, so the app never sees a right click after the radial menu opened.
/// The press, a click below [`RIGHT_DRAG_THRESHOLD_PX`] and every event while
/// `rightDragGesture` is off pass through untouched.
pub fn should_swallow_mouse_button(
    snapshot: &HookSnapshot,
    down: bool,
    button: MouseButton,
    injected: bool,
) -> bool {
    if injected || !snapshot.enabled || snapshot.own_window_focused {
        return false;
    }
    match button {
        // While a loop session is open, left clicks belong to Loop (apply /
        // advance cycle) and must not reach the foreground application.
        MouseButton::Left => snapshot.session_open && snapshot.cursor_interaction_enabled,
        // Right-drag gesture (`M6-6`): only the release after the 16 px travel
        // is swallowed so the app never sees a right click.
        MouseButton::Right => !down && snapshot.right_drag_gesture && snapshot.right_drag_active,
        _ => false,
    }
}

/// Thread-safe handle to the published [`HookSnapshot`]: a pointer swap under
/// an `RwLock`, so the hook thread only ever clones an `Arc`.
#[derive(Clone, Debug)]
pub struct SnapshotHandle {
    inner: Arc<RwLock<Arc<HookSnapshot>>>,
}

impl SnapshotHandle {
    /// Creates a handle publishing `snapshot`.
    pub fn new(snapshot: Arc<HookSnapshot>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(snapshot)),
        }
    }

    /// The currently published snapshot.
    pub fn load(&self) -> Arc<HookSnapshot> {
        let guard = match self.inner.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        Arc::clone(&guard)
    }

    /// Publishes a new snapshot.
    pub fn store(&self, snapshot: Arc<HookSnapshot>) {
        match self.inner.write() {
            Ok(mut guard) => *guard = snapshot,
            Err(poisoned) => *poisoned.into_inner() = snapshot,
        }
    }

    /// Hook-side swallow verdict for the published snapshot; see
    /// [`should_swallow_key`].
    pub fn should_swallow(
        &self,
        down: bool,
        vk: u16,
        scan: u16,
        extended: bool,
        injected: bool,
    ) -> bool {
        should_swallow_key(&self.load(), down, vk, scan, extended, injected)
    }
}

// ---------------------------------------------------------------------------
// Keyboard events and outcomes
// ---------------------------------------------------------------------------

/// A low-level keyboard event (`HookEvent::Key` plus a timestamp).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// `true` for key-down, `false` for key-up.
    pub down: bool,
    /// Virtual-key code (fallback and display name).
    pub vk: u16,
    /// Hardware scan code (primary key, `09 U-03`).
    pub scan: u16,
    /// Extended (`E0`) key.
    pub extended: bool,
    /// Synthesized event (`LLKHF_INJECTED`); ignored by the state machine.
    pub injected: bool,
    /// The hook already saw this key down (auto-repeat).
    pub repeat: bool,
    /// Monotonic timestamp in milliseconds (timers, double-click).
    pub at_ms: u64,
}

impl KeyEvent {
    /// A key event at time `0`.
    pub fn new(
        down: bool,
        vk: u16,
        scan: u16,
        extended: bool,
        injected: bool,
        repeat: bool,
    ) -> Self {
        Self {
            down,
            vk,
            scan,
            extended,
            injected,
            repeat,
            at_ms: 0,
        }
    }

    /// A key event at `at_ms`.
    pub fn at(
        down: bool,
        vk: u16,
        scan: u16,
        extended: bool,
        injected: bool,
        repeat: bool,
        at_ms: u64,
    ) -> Self {
        Self {
            down,
            vk,
            scan,
            extended,
            injected,
            repeat,
            at_ms,
        }
    }

    /// A key event for a logical key (scan code + VK filled in).
    pub fn from_key(key: KeyCode, down: bool, at_ms: u64) -> Self {
        let (scan, extended) = key.scan_code();
        Self {
            down,
            vk: key.to_vk(),
            scan,
            extended,
            injected: false,
            repeat: false,
            at_ms,
        }
    }

    /// A copy marked as an auto-repeat.
    pub fn with_repeat(mut self, repeat: bool) -> Self {
        self.repeat = repeat;
        self
    }

    /// A copy at another timestamp.
    pub fn with_time(mut self, at_ms: u64) -> Self {
        self.at_ms = at_ms;
        self
    }
}

/// What the coordinator should do after an input event.
#[derive(Clone, Debug, PartialEq)]
pub enum InputOutcome {
    /// The event was consumed by the resolver (the hook swallows it).
    Swallow,
    /// The event was not consumed (the hook passes it through).
    Pass,
    /// The event was dropped without touching state: injected, input paused,
    /// or a `Loop4Win.exe` window is focused (`09 U-15`). Pass it through.
    Ignore,
    /// Open the loop with `action`. `keybind_index` is `None` for a plain
    /// trigger-key open (`action` is `noSelection`).
    OpenLoop {
        /// Index into [`HookSnapshot::keybinds`] (`None` = trigger open).
        keybind_index: Option<usize>,
        /// What opened the loop (`hideOnNoSelection` by source, `05 §12-5`).
        source: TriggerSource,
        /// The selected action (`WindowAction::id` is the keybind id).
        action: WindowAction,
        /// Reverse the cycle while Shift is held.
        reverse_cycle: bool,
        /// The keybind bypasses the trigger key.
        bypassed: bool,
    },
    /// The loop is already open: replace the selection (or re-apply it).
    ChangeSelection {
        /// Index into [`HookSnapshot::keybinds`] (`None` = `noSelection`).
        keybind_index: Option<usize>,
        /// The newly selected action.
        action: WindowAction,
        /// Reverse the cycle while Shift is held.
        reverse_cycle: bool,
        /// The keybind bypasses the trigger key.
        bypassed: bool,
    },
    /// The active cycle keybind was pressed again: advance one step.
    CycleNext,
    /// The active cycle keybind was pressed again with Shift: go back a step.
    CyclePrevious,
    /// A delayed open was scheduled or updated; fire it at `at_ms`.
    DelayedOpen {
        /// Index into [`HookSnapshot::keybinds`] (`None` = trigger open).
        keybind_index: Option<usize>,
        /// What opened the loop.
        source: TriggerSource,
        /// The action to select when the delay elapses.
        action: WindowAction,
        /// Reverse the cycle while Shift is held.
        reverse_cycle: bool,
        /// The keybind bypasses the trigger key.
        bypassed: bool,
        /// Deadline in milliseconds on the [`KeyEvent::at_ms`] clock.
        at_ms: u64,
    },
    /// The pending delayed open was cancelled.
    CancelDelayedOpen,
    /// Close the loop and apply the current selection (trigger released, or
    /// `triggerKeyTimeout` elapsed).
    CloseLoop,
    /// Close the loop without applying anything (Escape).
    CancelLoop,
}

// ---------------------------------------------------------------------------
// Delayed selection / double-click helpers
// ---------------------------------------------------------------------------

/// `Selection` + `DelayedSelection` (`05 §1.3`).
#[derive(Clone, Debug, PartialEq)]
struct DelayedSelection {
    keybind_index: Option<usize>,
    action: WindowAction,
    reverse_cycle: bool,
    /// `Some(all pressed base modifiers)` for a `bypassTriggerKey` keybind.
    bypassed_keys: Option<BTreeSet<KeyCode>>,
    /// Selection to fall back to when the bypass keys are released while the
    /// trigger is still held.
    normal_fallback: Option<Box<DelayedSelection>>,
}

impl DelayedSelection {
    /// The plain trigger-key selection (`noSelection`).
    fn trigger() -> Self {
        Self {
            keybind_index: None,
            action: WindowAction::no_selection(),
            reverse_cycle: false,
            bypassed_keys: None,
            normal_fallback: None,
        }
    }

    fn is_bypassed(&self) -> bool {
        self.bypassed_keys.is_some()
    }

    /// `DelayedSelection.replacing(with:)`: a non-bypassed selection replaces
    /// everything; a bypassed one keeps the previous normal selection as its
    /// fallback.
    fn replace_with(&mut self, new: DelayedSelection) {
        if !new.is_bypassed() {
            *self = new;
            return;
        }
        let fallback = if self.is_bypassed() {
            self.normal_fallback.take()
        } else {
            Some(Box::new(self.clone()))
        };
        let mut replacement = new;
        replacement.normal_fallback = fallback;
        *self = replacement;
    }

    /// `DelayedSelection.afterRelease(pressedKeys:triggerIsHeld:)`: when a
    /// bypass key was released, fall back to the normal selection if the
    /// trigger is still held, otherwise cancel the delayed open.
    fn after_release(
        &self,
        pressed_base_modifiers: &BTreeSet<KeyCode>,
        trigger_is_held: bool,
    ) -> Option<DelayedSelection> {
        if let Some(bypassed) = &self.bypassed_keys
            && !bypassed.is_subset(pressed_base_modifiers)
        {
            return if trigger_is_held {
                self.normal_fallback.as_deref().cloned()
            } else {
                None
            };
        }
        Some(self.clone())
    }
}

/// `DelayedSelection` plus its timer deadline.
#[derive(Clone, Debug, PartialEq)]
struct PendingOpen {
    selection: DelayedSelection,
    deadline_ms: u64,
}

fn delayed_open_outcome(selection: &DelayedSelection, at_ms: u64) -> InputOutcome {
    InputOutcome::DelayedOpen {
        keybind_index: selection.keybind_index,
        source: TriggerSource::Keybind,
        action: selection.action.clone(),
        reverse_cycle: selection.reverse_cycle,
        bypassed: selection.bypassed_keys.is_some(),
        at_ms,
    }
}

/// `DoubleClickTimer` (`05 §1.10`): two quick press/release pairs from the
/// same source within [`DOUBLE_CLICK_INTERVAL_MS`].
#[derive(Clone, Debug)]
struct DoubleClickTimer {
    interval_ms: u64,
    last_press: Option<(u64, Option<usize>)>,
    last_release: Option<(u64, Option<usize>)>,
}

impl Default for DoubleClickTimer {
    fn default() -> Self {
        Self {
            interval_ms: DOUBLE_CLICK_INTERVAL_MS,
            last_press: None,
            last_release: None,
        }
    }
}

impl DoubleClickTimer {
    /// Records a press; returns `true` when it completes a double click.
    fn handle_key_down(
        &mut self,
        keybind_index: Option<usize>,
        is_repeat: bool,
        now_ms: u64,
    ) -> bool {
        if is_repeat {
            return false;
        }
        self.last_press = Some((now_ms, keybind_index));
        if let Some((time, previous)) = self.last_release
            && previous == keybind_index
            && now_ms.saturating_sub(time) < self.interval_ms
        {
            self.last_release = None;
            return true;
        }
        false
    }

    /// Records a release; a slow press (>= interval) clears the sequence.
    fn handle_key_up(&mut self, now_ms: u64) {
        self.last_release = match self.last_press {
            Some((time, keybind_index)) if now_ms.saturating_sub(time) < self.interval_ms => {
                Some((now_ms, keybind_index))
            }
            _ => None,
        };
        self.last_press = None;
    }

    fn reset(&mut self) {
        self.last_press = None;
        self.last_release = None;
    }
}

// ---------------------------------------------------------------------------
// InputState
// ---------------------------------------------------------------------------

/// Keyboard input state machine (`05 §1`, `05 §2`).
///
/// Owns the pressed-key set, the session-open flag as seen by the resolver,
/// the pending delayed open, the double-click timer and the trigger-key
/// timeout. Feed it [`KeyEvent`]s with [`InputState::handle_key`] and timer
/// expiries with [`InputState::on_timer`].
#[derive(Clone, Debug, Default)]
pub struct InputState {
    pressed: BTreeSet<KeyCode>,
    consumed: BTreeSet<KeyCode>,
    session_open: bool,
    has_target_window: bool,
    active_keybind: Option<usize>,
    pending_open: Option<PendingOpen>,
    double_click: DoubleClickTimer,
    timeout_deadline_ms: Option<u64>,
}

impl InputState {
    /// A fresh state: nothing pressed, loop closed.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the loop session is open as far as the resolver is concerned.
    pub fn is_session_open(&self) -> bool {
        self.session_open
    }

    /// Synchronizes the session flag with the coordinator (for example after a
    /// close driven by something other than a key). Closing clears the active
    /// keybind, timers and any pending delayed open.
    pub fn set_session_open(&mut self, open: bool) {
        if open {
            self.session_open = true;
        } else {
            self.close_session(false);
        }
    }

    /// Whether the session has a target window (`checkIfLoopHasNoWindow`).
    pub fn set_has_target_window(&mut self, has: bool) {
        self.has_target_window = has;
    }

    /// The keys currently held (logical key codes).
    pub fn pressed_keys(&self) -> &BTreeSet<KeyCode> {
        &self.pressed
    }

    /// The keybind index of the active selection, if any.
    pub fn active_keybind(&self) -> Option<usize> {
        self.active_keybind
    }

    /// Earliest pending timer deadline in milliseconds, for scheduling a
    /// `DaemonMsg::Delayed` and calling [`InputState::on_timer`].
    pub fn next_deadline(&self) -> Option<u64> {
        let delay = self
            .pending_open
            .as_ref()
            .map(|pending| pending.deadline_ms);
        match (delay, self.timeout_deadline_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Clears all state (tap disabled / hook restart, `05 §1.7
    /// resetInputState`).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Handles one keyboard event and returns the outcomes to apply, in order.
    pub fn handle_key(&mut self, snapshot: &HookSnapshot, ev: KeyEvent) -> Vec<InputOutcome> {
        // Injected events (the daemon's own SendInput), paused input and
        // own-window input never touch the trigger logic (`02 §8`, `09 U-15`).
        if ev.injected || !snapshot.enabled || snapshot.own_window_focused {
            return vec![InputOutcome::Ignore];
        }
        let Some(key) = KeyCode::key_from_event(ev.scan, ev.extended, ev.vk) else {
            return vec![InputOutcome::Pass];
        };
        let now = ev.at_ms;
        let was_pressed = self.pressed.contains(&key);
        let is_repeat = ev.down && (ev.repeat || was_pressed);
        if ev.down {
            self.pressed.insert(key);
        } else {
            self.pressed.remove(&key);
            self.consumed.remove(&key);
        }

        let all_pressed: BTreeSet<KeyCode> = if snapshot.is_side_dependent {
            self.pressed.clone()
        } else {
            fold_sides(&self.pressed)
        };
        let contains_trigger = snapshot.normalized_trigger_keys.is_subset(&all_pressed);
        let all_pressed_folded = fold_sides(&all_pressed);
        let action_keys: BTreeSet<KeyCode> = fold_sides(
            &all_pressed
                .difference(&snapshot.normalized_trigger_keys)
                .copied()
                .collect(),
        );

        if !ev.down {
            return self.handle_key_up(
                snapshot,
                key,
                now,
                &all_pressed,
                &all_pressed_folded,
                contains_trigger,
            );
        }

        // Branch (1): Escape closes the loop without applying.
        if self.session_open && key == KeyCode::Escape {
            self.close_session(true);
            return vec![InputOutcome::Swallow, InputOutcome::CancelLoop];
        }
        // Branch (5): an action keybind while the trigger is held.
        if contains_trigger && let Some(entry) = snapshot.actions_by_keybind.get(&action_keys) {
            let entry = entry.clone();
            return self.action_hit(snapshot, &entry, key, &all_pressed_folded, is_repeat, now);
        }
        // Branch (6): a bypass keybind, matched without the trigger.
        if let Some(entry) = snapshot.bypassed_by_keybind.get(&all_pressed_folded) {
            let entry = entry.clone();
            return self.action_hit(snapshot, &entry, key, &all_pressed_folded, is_repeat, now);
        }
        // Branch (7): the trigger key alone opens the loop.
        if contains_trigger
            && !snapshot.normalized_trigger_keys.is_empty()
            && all_pressed == snapshot.normalized_trigger_keys
        {
            // Windows auto-repeats ordinary keys while held (macOS modifiers
            // do not). A repeated trigger down must only be swallowed: it must
            // never wipe the direction selected with the mouse (otherwise
            // holding RAlt long enough resets to NoSelection and releasing
            // does nothing, and the preview box blinks on every repeat).
            if is_repeat && self.session_open {
                return vec![InputOutcome::Swallow];
            }
            return self.trigger_hit(snapshot, is_repeat, now);
        }
        // Branch (8): anything else is forwarded untouched.
        vec![InputOutcome::Pass]
    }

    /// Key-up path: never matches actions, closes an open session when the
    /// trigger is no longer held (`05 §1.5` branches 3, 4, 7-else).
    fn handle_key_up(
        &mut self,
        snapshot: &HookSnapshot,
        key: KeyCode,
        now_ms: u64,
        all_pressed: &BTreeSet<KeyCode>,
        all_pressed_folded: &BTreeSet<KeyCode>,
        contains_trigger: bool,
    ) -> Vec<InputOutcome> {
        let mut outcomes: Vec<InputOutcome> = Vec::new();
        let was_open = self.session_open;
        let released_last = !was_open && all_pressed.is_empty();

        // §1.6 step 3: a release updates the starting action of a pending
        // delayed open (bypass keys released -> fall back or cancel).
        if self.pending_open.is_some() {
            let trigger_is_held = !snapshot.normalized_trigger_keys.is_empty()
                && snapshot.normalized_trigger_keys.is_subset(all_pressed);
            if let Some(pending) = self.pending_open.take() {
                match pending
                    .selection
                    .after_release(all_pressed_folded, trigger_is_held)
                {
                    Some(updated) => {
                        let changed = updated != pending.selection;
                        let outcome = delayed_open_outcome(&updated, pending.deadline_ms);
                        self.pending_open = Some(PendingOpen {
                            selection: updated,
                            deadline_ms: pending.deadline_ms,
                        });
                        if changed {
                            outcomes.push(outcome);
                        }
                    }
                    None => outcomes.push(InputOutcome::CancelDelayedOpen),
                }
            }
        }

        if was_open && !contains_trigger {
            self.close_session(false);
            let swallow = snapshot_swallows_key(snapshot, key, true);
            outcomes.insert(
                0,
                if swallow {
                    InputOutcome::Swallow
                } else {
                    InputOutcome::Pass
                },
            );
            outcomes.push(InputOutcome::CloseLoop);
            return outcomes;
        }
        if released_last {
            self.double_click.handle_key_up(now_ms);
        }
        let swallow = snapshot_swallows_key(snapshot, key, self.session_open);
        outcomes.insert(
            0,
            if swallow {
                InputOutcome::Swallow
            } else {
                InputOutcome::Pass
            },
        );
        outcomes
    }

    /// `actionDecision` (`05 §1.5`): a keybind matched.
    fn action_hit(
        &mut self,
        snapshot: &HookSnapshot,
        entry: &KeybindEntry,
        key: KeyCode,
        pressed_folded: &BTreeSet<KeyCode>,
        is_repeat: bool,
        now_ms: u64,
    ) -> Vec<InputOutcome> {
        let action = entry.action.clone();
        let reverse_cycle =
            !entry.bypass && snapshot.backward_cycle_keys.contains(&entry.action_keys);
        // Auto-repeat only activates rapid-repeat actions, never cycles.
        let should_activate = !is_repeat
            || (action.direction != WindowDirection::Cycle && action.allows_rapid_repeat());
        if !should_activate {
            return self.consume_if_loop_opens(key);
        }
        let selection = DelayedSelection {
            keybind_index: Some(entry.keybind_index),
            action: action.clone(),
            reverse_cycle,
            bypassed_keys: entry.bypass.then(|| pressed_folded.clone()),
            normal_fallback: None,
        };

        if self.session_open {
            let same_as_active = self.active_keybind == Some(entry.keybind_index);
            self.active_keybind = Some(entry.keybind_index);
            self.mark_consumed(key);
            let mut outcomes = vec![InputOutcome::Swallow];
            if action.direction == WindowDirection::Cycle && same_as_active {
                outcomes.push(if reverse_cycle {
                    InputOutcome::CyclePrevious
                } else {
                    InputOutcome::CycleNext
                });
            } else {
                outcomes.push(InputOutcome::ChangeSelection {
                    keybind_index: Some(entry.keybind_index),
                    action,
                    reverse_cycle,
                    bypassed: entry.bypass,
                });
            }
            return outcomes;
        }

        // `openLoop` (`05 §1.7`): double-click gate, then trigger delay, then
        // open. `overrideExistingTriggerDelayAction` is `true` for actions.
        if snapshot.double_click_to_trigger
            && self.pending_open.is_none()
            && !self
                .double_click
                .handle_key_down(Some(entry.keybind_index), is_repeat, now_ms)
        {
            // Not a completed double click yet; the key types normally.
            return vec![InputOutcome::Pass];
        }
        if snapshot.trigger_delay_ms > 0 {
            let outcome = self.begin_delay(selection, true, snapshot.trigger_delay_ms, now_ms);
            return vec![InputOutcome::Pass, outcome];
        }
        self.mark_consumed(key);
        let mut outcomes = self.open_now(snapshot, selection, TriggerSource::Keybind, now_ms);
        outcomes.insert(0, InputOutcome::Swallow);
        outcomes
    }

    /// Branch (7): the trigger key itself was pressed.
    fn trigger_hit(
        &mut self,
        snapshot: &HookSnapshot,
        is_repeat: bool,
        now_ms: u64,
    ) -> Vec<InputOutcome> {
        if self.session_open {
            // Held trigger auto-repeat re-selects `noSelection` (`05 §1.5`
            // branch 7); `overrideExistingTriggerDelayAction = !is_repeat`.
            self.active_keybind = None;
            return vec![
                InputOutcome::Swallow,
                InputOutcome::ChangeSelection {
                    keybind_index: None,
                    action: WindowAction::no_selection(),
                    reverse_cycle: false,
                    bypassed: false,
                },
            ];
        }
        let selection = DelayedSelection::trigger();
        if snapshot.double_click_to_trigger
            && self.pending_open.is_none()
            && !self.double_click.handle_key_down(None, is_repeat, now_ms)
        {
            return vec![InputOutcome::Swallow];
        }
        if snapshot.trigger_delay_ms > 0 {
            let outcome =
                self.begin_delay(selection, !is_repeat, snapshot.trigger_delay_ms, now_ms);
            return vec![InputOutcome::Swallow, outcome];
        }
        let mut outcomes = self.open_now(snapshot, selection, TriggerSource::Keybind, now_ms);
        outcomes.insert(0, InputOutcome::Swallow);
        outcomes
    }

    /// `.consumeIfLoopOpens` (`05 §1.5`): the key is swallowed when the loop is
    /// open with a target window; otherwise it is forwarded ("the key types
    /// normally until the loop opens").
    fn consume_if_loop_opens(&mut self, key: KeyCode) -> Vec<InputOutcome> {
        if self.consumed.contains(&key) {
            return vec![InputOutcome::Swallow];
        }
        if self.session_open && self.has_target_window {
            self.mark_consumed(key);
            vec![InputOutcome::Swallow]
        } else {
            vec![InputOutcome::Pass]
        }
    }

    /// Starts or updates the delayed open (`startTriggerDelayTimer`).
    fn begin_delay(
        &mut self,
        selection: DelayedSelection,
        override_existing: bool,
        delay_ms: u64,
        now_ms: u64,
    ) -> InputOutcome {
        if self.pending_open.is_none() {
            self.pending_open = Some(PendingOpen {
                selection,
                deadline_ms: now_ms.saturating_add(delay_ms),
            });
        } else if override_existing && let Some(pending) = &mut self.pending_open {
            pending.selection.replace_with(selection);
        }
        match &self.pending_open {
            Some(pending) => delayed_open_outcome(&pending.selection, pending.deadline_ms),
            None => InputOutcome::CancelDelayedOpen,
        }
    }

    /// Opens the session immediately and returns the `OpenLoop` outcome.
    fn open_now(
        &mut self,
        snapshot: &HookSnapshot,
        selection: DelayedSelection,
        source: TriggerSource,
        now_ms: u64,
    ) -> Vec<InputOutcome> {
        self.pending_open = None;
        self.session_open = true;
        self.active_keybind = selection.keybind_index;
        self.timeout_deadline_ms = if snapshot.trigger_key_timeout_ms > 0 {
            Some(now_ms.saturating_add(snapshot.trigger_key_timeout_ms))
        } else {
            None
        };
        vec![InputOutcome::OpenLoop {
            keybind_index: selection.keybind_index,
            source,
            action: selection.action.clone(),
            reverse_cycle: selection.reverse_cycle,
            bypassed: selection.bypassed_keys.is_some(),
        }]
    }

    /// Closes the session; `force` also resets the double-click timer (`05
    /// §1.7 closeLoop`).
    fn close_session(&mut self, force: bool) {
        self.session_open = false;
        self.active_keybind = None;
        self.timeout_deadline_ms = None;
        self.pending_open = None;
        if force {
            self.double_click.reset();
        }
    }

    fn mark_consumed(&mut self, key: KeyCode) {
        self.consumed.insert(key);
    }

    /// Fires due timers: a pending delayed open
    /// ([`InputOutcome::OpenLoop`] / [`InputOutcome::ChangeSelection`]) and the
    /// trigger-key timeout ([`InputOutcome::CloseLoop`]).
    pub fn on_timer(&mut self, snapshot: &HookSnapshot, now_ms: u64) -> Vec<InputOutcome> {
        let mut outcomes = Vec::new();
        let pending_due =
            matches!(&self.pending_open, Some(pending) if pending.deadline_ms <= now_ms);
        if pending_due && let Some(pending) = self.pending_open.take() {
            if self.session_open {
                self.active_keybind = pending.selection.keybind_index;
                outcomes.push(InputOutcome::ChangeSelection {
                    keybind_index: pending.selection.keybind_index,
                    action: pending.selection.action,
                    reverse_cycle: pending.selection.reverse_cycle,
                    bypassed: pending.selection.bypassed_keys.is_some(),
                });
            } else {
                outcomes.extend(self.open_now(
                    snapshot,
                    pending.selection,
                    TriggerSource::Keybind,
                    now_ms,
                ));
            }
        }
        if let Some(deadline) = self.timeout_deadline_ms
            && self.session_open
            && deadline <= now_ms
        {
            self.close_session(false);
            outcomes.push(InputOutcome::CloseLoop);
        }
        outcomes
    }
}

// ---------------------------------------------------------------------------
// Mouse radial selection (05 §3)
// ---------------------------------------------------------------------------

/// The result of one mouse-move update.
#[derive(Clone, Debug, PartialEq)]
pub struct RadialSelection {
    /// Selected slot index, `None` inside the dead zone.
    pub slot: Option<usize>,
    /// The selected action, or `noSelection` inside the dead zone.
    pub action: WindowAction,
    /// Angle from the centre in degrees, `[0, 360)`, 0 = up, clockwise.
    pub angle: f64,
    /// Distance from the centre.
    pub distance: f64,
    /// Whether the coordinator should call `changeAction` (rapid-repeat
    /// actions only change when the resolved action id changes).
    pub changed: bool,
    /// Whether the selected action allows rapid repeat.
    pub repeatable: bool,
}

/// What a left click does while the loop is open (`05 §3.5`).
#[derive(Clone, Debug, PartialEq)]
pub enum LeftClickOutcome {
    /// Let the click reach the foreground app.
    Forward,
    /// Swallow the click and apply this rapid-repeat action now.
    ApplyAction(WindowAction),
    /// Swallow the click and advance the active cycle selection.
    AdvanceCycle,
}

/// Angle of `pt` around `center`: degrees in `[0, 360)`, 0 = straight up,
/// clockwise. Windows screen coordinates are y-down, so this is
/// `atan2(dy, dx) + 90°` (`05 §12-21`).
pub fn mouse_angle_degrees(center: Point, pt: Point) -> f64 {
    let dx = pt.x - center.x;
    let dy = pt.y - center.y;
    (dy.atan2(dx).to_degrees() + 90.0).rem_euclid(360.0)
}

/// Slot index for a cursor at `distance` and `angle_degrees` (`05 §3.3`).
///
/// * `distance > 50 - thickness` -> the outer ring, a directional slot
///   (`0..action_count - 1`); a menu with one directional slot selects it
///   directly (`05 §12-12`).
/// * `10 < distance <= 50 - thickness` -> the centre slot (`action_count - 1`).
/// * `distance <= 10` -> no selection.
///
/// `actions` is the full slot list with the centre slot last.
pub fn radial_slot_for(
    distance: f64,
    angle_degrees: f64,
    action_count: usize,
    thickness: f64,
) -> Option<usize> {
    if action_count == 0 {
        return None;
    }
    let directional_count = action_count - 1;
    if directional_count == 0 {
        // Only a centre slot: behaves like a single direction slot.
        return if distance > NO_ACTION_DISTANCE {
            Some(0)
        } else {
            None
        };
    }
    if distance > DIRECTIONAL_ACTION_DISTANCE - thickness {
        if directional_count == 1 {
            return Some(0);
        }
        let span = 360.0 / directional_count as f64;
        let half_span = span / 2.0;
        let normalized = angle_degrees.rem_euclid(360.0);
        let slot = ((normalized + half_span) / span).floor() as usize;
        Some(slot % directional_count)
    } else if distance > NO_ACTION_DISTANCE {
        Some(action_count - 1)
    } else {
        None
    }
}

/// Edge compensation (`05 §3.4`): when the cursor is clamped against a screen
/// edge, keep the virtual position moving with the raw mouse delta, up to
/// [`EDGE_MAX_OFFSET`] past the edge.
pub fn compute_latest_mouse_position(
    latest: Point,
    current: Point,
    delta_x: f64,
    delta_y: f64,
    bounds: Rect,
    edge_threshold: f64,
) -> Point {
    let at_min_x = (current.x - bounds.min_x()).abs() < edge_threshold;
    let at_max_x = (current.x - bounds.max_x()).abs() < edge_threshold;
    let at_min_y = (current.y - bounds.min_y()).abs() < edge_threshold;
    let at_max_y = (current.y - bounds.max_y()).abs() < edge_threshold;
    let mut resolved = current;
    if at_min_x || at_max_x {
        resolved.x = (latest.x + delta_x).clamp(
            bounds.min_x() - EDGE_MAX_OFFSET,
            bounds.max_x() + EDGE_MAX_OFFSET,
        );
    } else if at_min_y || at_max_y {
        resolved.y = (latest.y + delta_y).clamp(
            bounds.min_y() - EDGE_MAX_OFFSET,
            bounds.max_y() + EDGE_MAX_OFFSET,
        );
    }
    resolved
}

/// Mouse radial selection state (`MouseInteractionObserver`, `05 §3`).
///
/// Created when the loop opens at the initial cursor position `center` with the
/// radial menu's actions (centre slot last) and the configured thickness.
/// [`MouseRadialState::update_mouse`] maps cursor positions to slots;
/// [`MouseRadialState::activate_next_cycle`] handles left clicks.
#[derive(Clone, Debug)]
pub struct MouseRadialState {
    center: Point,
    actions: Vec<WindowAction>,
    thickness: f64,
    screen_bounds: Option<Rect>,
    account_for_absolute_mouse_position: bool,
    latest_mouse_position: Point,
    previous_angle: f64,
    previous_distance: f64,
    pending_repeatable_action: Option<WindowAction>,
}

impl Default for MouseRadialState {
    fn default() -> Self {
        Self {
            center: Point::new(0.0, 0.0),
            actions: Vec::new(),
            thickness: DEFAULT_RADIAL_MENU_THICKNESS,
            screen_bounds: None,
            account_for_absolute_mouse_position: false,
            latest_mouse_position: Point::new(0.0, 0.0),
            previous_angle: 0.0,
            previous_distance: 0.0,
            pending_repeatable_action: None,
        }
    }
}

impl MouseRadialState {
    /// Creates the state for a loop opened at `center` with `actions` (the
    /// centre slot last) and the `radialMenuThickness` setting.
    pub fn new(center: Point, actions: &[WindowAction], thickness: f64) -> Self {
        Self {
            center,
            actions: actions.to_vec(),
            thickness,
            screen_bounds: None,
            account_for_absolute_mouse_position: false,
            latest_mouse_position: center,
            previous_angle: 0.0,
            previous_distance: 0.0,
            pending_repeatable_action: None,
        }
    }

    /// Attaches the screen bounds; enables edge compensation when `center` is
    /// within 50 px of a screen edge (`05 §3.2`).
    pub fn with_screen_bounds(mut self, bounds: Rect) -> Self {
        let horizontal = (self.center.x - bounds.min_x()).abs() < DIRECTIONAL_ACTION_DISTANCE
            || (self.center.x - bounds.max_x()).abs() < DIRECTIONAL_ACTION_DISTANCE;
        let vertical = (self.center.y - bounds.min_y()).abs() < DIRECTIONAL_ACTION_DISTANCE
            || (self.center.y - bounds.max_y()).abs() < DIRECTIONAL_ACTION_DISTANCE;
        self.account_for_absolute_mouse_position = horizontal || vertical;
        self.screen_bounds = Some(bounds);
        self
    }

    /// Whether edge compensation is active (`shouldAccountForAbsoluteMousePosition`).
    pub fn accounts_for_absolute_mouse_position(&self) -> bool {
        self.account_for_absolute_mouse_position
    }

    /// Clears the per-move selection state (`stop()`); the geometry stays.
    pub fn reset(&mut self) {
        self.latest_mouse_position = self.center;
        self.previous_angle = 0.0;
        self.previous_distance = 0.0;
        self.pending_repeatable_action = None;
    }

    /// Updates the selection for the cursor at `pt`. Returns `None` when the
    /// angle and distance are unchanged since the previous update, or when the
    /// menu has no actions.
    pub fn update_mouse(&mut self, pt: Point) -> Option<RadialSelection> {
        self.latest_mouse_position = pt;
        self.select_at(pt)
    }

    /// [`Self::update_mouse`] gated by the `disableCursorInteraction`
    /// behavior switch (`docs/05` §3, `docs/07` M4-4): returns `None` without
    /// touching the selection while cursor selection is disabled.
    pub fn update_mouse_checked(
        &mut self,
        snapshot: &HookSnapshot,
        pt: Point,
    ) -> Option<RadialSelection> {
        if !snapshot.cursor_interaction_enabled {
            return None;
        }
        self.update_mouse(pt)
    }

    /// Like [`Self::update_mouse`] but applies edge compensation using the raw
    /// mouse delta (`05 §3.4`). `WH_MOUSE_LL` only reports the clamped cursor
    /// position, so the coordinator must pass raw-input deltas here to use it.
    pub fn update_mouse_with_delta(
        &mut self,
        pt: Point,
        delta_x: f64,
        delta_y: f64,
    ) -> Option<RadialSelection> {
        let current = if self.account_for_absolute_mouse_position {
            match self.screen_bounds {
                Some(bounds) => compute_latest_mouse_position(
                    self.latest_mouse_position,
                    pt,
                    delta_x,
                    delta_y,
                    bounds,
                    EDGE_THRESHOLD,
                ),
                None => pt,
            }
        } else {
            pt
        };
        self.latest_mouse_position = current;
        self.select_at(current)
    }

    fn select_at(&mut self, current: Point) -> Option<RadialSelection> {
        if self.actions.is_empty() {
            return None;
        }
        let angle = mouse_angle_degrees(self.center, current);
        let distance = self.center.distance(current);
        if angle.to_bits() == self.previous_angle.to_bits()
            && distance.to_bits() == self.previous_distance.to_bits()
        {
            return None;
        }
        self.previous_angle = angle;
        self.previous_distance = distance;

        let slot = radial_slot_for(distance, angle, self.actions.len(), self.thickness);
        let action = match slot.and_then(|index| self.actions.get(index).cloned()) {
            Some(action) => action,
            None => WindowAction::no_selection(),
        };
        let repeatable = action.allows_rapid_repeat();
        let changed = if repeatable {
            // Rapid-repeat actions only re-apply when the resolved action id
            // changes, so tiny cursor movements do not replay them.
            let changed = self
                .pending_repeatable_action
                .as_ref()
                .map(|pending| pending.id)
                != Some(action.id);
            self.pending_repeatable_action = Some(action.clone());
            changed
        } else {
            self.pending_repeatable_action = None;
            true
        };
        Some(RadialSelection {
            slot,
            action,
            angle,
            distance,
            changed,
            repeatable,
        })
    }

    /// Left click while the loop is open (`05 §3.5`): applies the pending
    /// rapid-repeat action, otherwise advances the cycle when the coordinator
    /// says the current selection can advance, otherwise forwards the click.
    pub fn activate_next_cycle(
        &mut self,
        loop_open: bool,
        can_select_next_cycle: bool,
    ) -> LeftClickOutcome {
        if !loop_open {
            return LeftClickOutcome::Forward;
        }
        if let Some(action) = self.pending_repeatable_action.take() {
            return LeftClickOutcome::ApplyAction(action);
        }
        if !can_select_next_cycle {
            return LeftClickOutcome::Forward;
        }
        LeftClickOutcome::AdvanceCycle
    }
}

// ---------------------------------------------------------------------------
// Middle click (05 §4)
// ---------------------------------------------------------------------------

fn middle_click_open(snapshot: &HookSnapshot, at_ms: u64) -> InputOutcome {
    if snapshot.middle_click_trigger_delay && snapshot.trigger_delay_ms > 0 {
        InputOutcome::DelayedOpen {
            keybind_index: None,
            source: TriggerSource::MiddleClick,
            action: WindowAction::no_selection(),
            reverse_cycle: false,
            bypassed: false,
            at_ms: at_ms.saturating_add(snapshot.trigger_delay_ms),
        }
    } else {
        InputOutcome::OpenLoop {
            keybind_index: None,
            source: TriggerSource::MiddleClick,
            action: WindowAction::no_selection(),
            reverse_cycle: false,
            bypassed: false,
        }
    }
}

/// Pure middle-click decision (`05 §4`): `None` when the event is ignored
/// (middle click disabled — the default, `09 U-04` — injected, or another
/// button), otherwise an open/delayed-open/close outcome. Double-click gating
/// lives in [`MiddleClickState`].
pub fn middle_click_trigger(
    snapshot: &HookSnapshot,
    down: bool,
    button: MouseButton,
    injected: bool,
    at_ms: u64,
) -> Option<InputOutcome> {
    if injected || !snapshot.middle_click_enabled || button != MouseButton::Middle {
        return None;
    }
    if down {
        Some(middle_click_open(snapshot, at_ms))
    } else {
        Some(InputOutcome::CloseLoop)
    }
}

/// Middle-click trigger state: double-click gating and the optional trigger
/// delay (`05 §4`). The middle click always opens with `noSelection`, which the
/// radial mouse selection then fills in.
#[derive(Clone, Debug, Default)]
pub struct MiddleClickState {
    double_click: DoubleClickTimer,
    pending_deadline_ms: Option<u64>,
}

impl MiddleClickState {
    /// A fresh state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles a middle-button event. Returns an empty list when the event is
    /// ignored (disabled, injected, other button, or waiting for the second
    /// click of a double click).
    pub fn handle(
        &mut self,
        snapshot: &HookSnapshot,
        down: bool,
        button: MouseButton,
        injected: bool,
        session_open: bool,
        at_ms: u64,
    ) -> Vec<InputOutcome> {
        if injected || !snapshot.middle_click_enabled || button != MouseButton::Middle {
            return Vec::new();
        }
        if down {
            if snapshot.double_click_to_trigger
                && self.pending_deadline_ms.is_none()
                && !self.double_click.handle_key_down(None, false, at_ms)
            {
                return Vec::new();
            }
            let Some(outcome) = middle_click_trigger(snapshot, true, button, injected, at_ms)
            else {
                return Vec::new();
            };
            self.pending_deadline_ms = match &outcome {
                InputOutcome::DelayedOpen {
                    at_ms: deadline, ..
                } => Some(*deadline),
                _ => None,
            };
            return vec![outcome];
        }
        if !session_open {
            self.double_click.handle_key_up(at_ms);
        }
        self.pending_deadline_ms = None;
        vec![InputOutcome::CloseLoop]
    }

    /// Pending delayed-open deadline in milliseconds, if any.
    pub fn next_deadline_ms(&self) -> Option<u64> {
        self.pending_deadline_ms
    }

    /// Fires a due delayed middle-click open.
    pub fn on_timer(&mut self, now_ms: u64) -> Vec<InputOutcome> {
        if let Some(deadline) = self.pending_deadline_ms
            && deadline <= now_ms
        {
            self.pending_deadline_ms = None;
            return vec![InputOutcome::OpenLoop {
                keybind_index: None,
                source: TriggerSource::MiddleClick,
                action: WindowAction::no_selection(),
                reverse_cycle: false,
                bypassed: false,
            }];
        }
        Vec::new()
    }

    /// Clears all state.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// ---------------------------------------------------------------------------
// Right-drag radial gesture (docs/09 U-04, M6-6)
// ---------------------------------------------------------------------------

/// Minimum cursor travel (px) while the right button is held that turns the
/// gesture into a radial menu open (`docs/09` U-04: "≥ 16px"). Anything
/// shorter is an ordinary right click and passes through untouched.
pub const RIGHT_DRAG_THRESHOLD_PX: f64 = 16.0;

/// What the coordinator must do after a right-button event or a move.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum RightDragEvent {
    /// Not part of a right-drag gesture: pass the event through untouched.
    Pass,
    /// The right button went down and the gesture is armed. Nothing is shown
    /// yet and the press passes through to the foreground app.
    Armed {
        /// Where the button went down.
        origin: Point,
    },
    /// The cursor travelled [`RIGHT_DRAG_THRESHOLD_PX`]: open the radial menu
    /// centred on the cursor.
    Open {
        /// Where the button went down.
        origin: Point,
        /// Where the threshold was crossed (radial menu centre).
        at: Point,
    },
    /// The right button was released before the threshold: an ordinary right
    /// click that must reach the foreground app.
    Click {
        /// Where the button was released.
        at: Point,
    },
    /// The right button was released after the menu opened: close the loop,
    /// apply the selected action and swallow the release.
    Apply {
        /// Where the button was released.
        at: Point,
    },
}

/// Whether `pt` is at least [`RIGHT_DRAG_THRESHOLD_PX`] away from `origin`.
pub fn right_drag_threshold_reached(origin: Point, pt: Point) -> bool {
    origin.distance(pt) >= RIGHT_DRAG_THRESHOLD_PX
}

#[derive(Copy, Clone, Debug, Default, PartialEq)]
enum RightDragPhase {
    /// No right-drag gesture in progress.
    #[default]
    Idle,
    /// Right button down; the cursor has not travelled far enough yet.
    Pressed {
        /// Where the button went down.
        origin: Point,
    },
    /// Threshold crossed: the radial menu is open (Loop session open).
    Open {
        /// Where the button went down.
        origin: Point,
    },
}

/// State machine of the optional right-drag radial gesture (`rightDragGesture`,
/// default `false`, `docs/09` U-04, `M6-6`).
///
/// ```text
/// Idle --button_down--> Pressed --move >= 16 px--> Open --button_up--> Apply
///                          \--button_up (< 16 px)--> Click (pass through)
/// ```
///
/// The coordinator checks `rightDragGesture` before feeding events: with the
/// setting off the right button is never hooked.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct RightDragState {
    phase: RightDragPhase,
}

impl RightDragState {
    /// A fresh, idle state.
    pub fn new() -> Self {
        Self::default()
    }

    /// The right button is held and the gesture is armed or open.
    pub fn is_dragging(&self) -> bool {
        !matches!(self.phase, RightDragPhase::Idle)
    }

    /// The radial menu was opened by this gesture.
    pub fn is_open(&self) -> bool {
        matches!(self.phase, RightDragPhase::Open { .. })
    }

    /// Where the right button went down, while armed or open.
    pub fn origin(&self) -> Option<Point> {
        match self.phase {
            RightDragPhase::Idle => None,
            RightDragPhase::Pressed { origin } | RightDragPhase::Open { origin } => Some(origin),
        }
    }

    /// Whether the hook must swallow the right-button release: only the open
    /// gesture does, so a drag never leaks a right click into the foreground
    /// app while a click below the threshold passes through.
    pub fn swallows_release(&self) -> bool {
        self.is_open()
    }

    /// Returns to idle (gesture disabled, session closed, ...).
    pub fn reset(&mut self) {
        self.phase = RightDragPhase::Idle;
    }

    /// Right button pressed. `enabled` is `rightDragGesture`; `session_open`
    /// means a loop session is already active (the gesture then never starts).
    pub fn button_down(&mut self, enabled: bool, session_open: bool, pt: Point) -> RightDragEvent {
        if !enabled {
            self.phase = RightDragPhase::Idle;
            return RightDragEvent::Pass;
        }
        if session_open {
            return RightDragEvent::Pass;
        }
        self.phase = RightDragPhase::Pressed { origin: pt };
        RightDragEvent::Armed { origin: pt }
    }

    /// Cursor moved while the button is held. Opens the menu once the travel
    /// reaches [`RIGHT_DRAG_THRESHOLD_PX`]; every other move is a no-op.
    pub fn mouse_move(&mut self, pt: Point) -> RightDragEvent {
        match self.phase {
            RightDragPhase::Pressed { origin } if right_drag_threshold_reached(origin, pt) => {
                self.phase = RightDragPhase::Open { origin };
                RightDragEvent::Open { origin, at: pt }
            }
            _ => RightDragEvent::Pass,
        }
    }

    /// Right button released: [`RightDragEvent::Apply`] after the menu opened,
    /// [`RightDragEvent::Click`] for a click below the threshold, otherwise
    /// [`RightDragEvent::Pass`].
    pub fn button_up(&mut self, pt: Point) -> RightDragEvent {
        match self.phase {
            RightDragPhase::Idle => RightDragEvent::Pass,
            RightDragPhase::Pressed { .. } => {
                self.phase = RightDragPhase::Idle;
                RightDragEvent::Click { at: pt }
            }
            RightDragPhase::Open { .. } => {
                self.phase = RightDragPhase::Idle;
                RightDragEvent::Apply { at: pt }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use loop_core::action::BindingTarget;
    use loop_core::bindings::default_uuid;

    fn snapshot_from(settings: &Settings) -> Arc<HookSnapshot> {
        HookSnapshot::from_settings(settings)
    }

    fn default_state() -> InputState {
        let mut state = InputState::new();
        state.set_has_target_window(true);
        state
    }

    fn key_down(key: KeyCode, at_ms: u64) -> KeyEvent {
        KeyEvent::from_key(key, true, at_ms)
    }

    fn key_up(key: KeyCode, at_ms: u64) -> KeyEvent {
        KeyEvent::from_key(key, false, at_ms)
    }

    fn keys(list: &[KeyCode]) -> BTreeSet<KeyCode> {
        list.iter().copied().collect()
    }

    fn default_radial_actions() -> Vec<WindowAction> {
        let settings = Settings::default();
        let resolver = settings.link_resolver();
        settings
            .radial_menu_actions_display()
            .iter()
            .filter_map(|slot| slot.resolved_action(&resolver))
            .collect()
    }

    // ----- snapshot ------------------------------------------------------

    #[test]
    fn default_snapshot_matches_the_document() {
        let snapshot = snapshot_from(&Settings::default());
        assert_eq!(snapshot.trigger_keys, vec![KeyCode::RightAlt]);
        assert!(snapshot.is_side_dependent);
        assert_eq!(snapshot.normalized_trigger_keys, keys(&[KeyCode::RightAlt]));
        assert_eq!(snapshot.keybinds.len(), 10);
        assert!(snapshot.enabled);
        assert!(!snapshot.own_window_focused);
        assert!(!snapshot.session_open);
        assert!(!snapshot.middle_click_enabled);
        assert!(!snapshot.middle_click_trigger_delay);
        assert!(!snapshot.double_click_to_trigger);
        assert_eq!(snapshot.trigger_delay_ms, 0);
        assert_eq!(snapshot.trigger_key_timeout_ms, 0);
        assert!(snapshot.cycle_backwards_on_shift);
        // Ten keybinds (maximize, center, four cycles, four quarters) plus the
        // Shift-reverse variants of the four cycle keybinds.
        assert_eq!(snapshot.actions_by_keybind.len(), 14);
        assert!(snapshot.bypassed_by_keybind.is_empty());
        assert_eq!(snapshot.backward_cycle_keys.len(), 4);
        assert!(
            snapshot
                .backward_cycle_keys
                .contains(&keys(&[KeyCode::LeftShift, KeyCode::Up]))
        );

        let maximize = snapshot.keybind(0).unwrap();
        assert_eq!(maximize.config_id.as_deref(), Some("maximize"));
        let entry = snapshot
            .actions_by_keybind
            .get(&keys(&[KeyCode::Space]))
            .unwrap();
        assert_eq!(entry.keybind_index, 0);
        assert_eq!(entry.action.direction, WindowDirection::Maximize);
        assert_eq!(entry.action.id, maximize.id);
    }

    #[test]
    fn snapshot_reflects_settings_switches() {
        let settings = Settings {
            trigger_delay: 0.1,
            middle_click_triggers_loop: true,
            enable_trigger_delay_on_middle_click: true,
            double_click_to_trigger: true,
            trigger_key_timeout: 1.5,
            cycle_backwards_on_shift_pressed: false,
            ..Settings::default()
        };
        let snapshot = build_snapshot(&settings);
        assert_eq!(snapshot.trigger_delay_ms, 100);
        assert!(snapshot.middle_click_enabled);
        assert!(snapshot.middle_click_trigger_delay);
        assert!(snapshot.double_click_to_trigger);
        assert_eq!(snapshot.trigger_key_timeout_ms, 1500);
        assert!(snapshot.backward_cycle_keys.is_empty());
        // Without the Shift-reverse entries only the ten plain keybinds remain.
        assert_eq!(snapshot.actions_by_keybind.len(), 10);
    }

    #[test]
    fn conflicting_keybinds_are_disabled() {
        let mut settings = Settings::default();
        settings.keybinds.push(Keybind::from_keys(
            default_uuid(900),
            Some("conflict".to_string()),
            &[KeyCode::Space],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Center),
            },
        ));
        let snapshot = snapshot_from(&settings);
        // Both the default `maximize` keybind and the new one share Space and
        // are disabled.
        assert_eq!(snapshot.keybinds.len(), 9);
        assert!(
            !snapshot
                .keybinds
                .iter()
                .any(|keybind| keybind.config_id.as_deref() == Some("conflict"))
        );
        assert!(
            !snapshot
                .actions_by_keybind
                .contains_key(&keys(&[KeyCode::Space]))
        );

        let mut state = default_state();
        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Space, 10));
        assert_eq!(outcomes, vec![InputOutcome::Pass]);
    }

    #[test]
    fn folded_trigger_matches_either_side() {
        let settings = Settings {
            side_dependent_trigger_key: false,
            ..Settings::default()
        };
        let snapshot = snapshot_from(&settings);
        assert_eq!(snapshot.normalized_trigger_keys, keys(&[KeyCode::LeftAlt]));
        let mut state = default_state();
        // Left Alt alone opens the loop when sides are folded.
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::LeftAlt, 0));
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::Swallow, InputOutcome::OpenLoop { .. }]
        ));
        assert!(state.is_session_open());
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Space, 10));
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::Swallow, InputOutcome::ChangeSelection { action, .. }]
                if action.direction == WindowDirection::Maximize
        ));
        let outcomes = state.handle_key(&snapshot, key_up(KeyCode::LeftAlt, 20));
        assert_eq!(outcomes[0], InputOutcome::Swallow);
        assert!(outcomes.contains(&InputOutcome::CloseLoop));
        assert!(!state.is_session_open());
    }

    // ----- keyboard ------------------------------------------------------

    #[test]
    fn trigger_then_space_opens_maximize_and_release_closes() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();

        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        assert_eq!(outcomes[0], InputOutcome::Swallow);
        match &outcomes[1] {
            InputOutcome::OpenLoop {
                keybind_index,
                source,
                action,
                reverse_cycle,
                bypassed,
            } => {
                assert_eq!(*keybind_index, None);
                assert_eq!(*source, TriggerSource::Keybind);
                assert_eq!(action.direction, WindowDirection::NoSelection);
                assert!(!*reverse_cycle);
                assert!(!*bypassed);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
        assert!(state.is_session_open());

        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Space, 10));
        assert_eq!(outcomes[0], InputOutcome::Swallow);
        match &outcomes[1] {
            InputOutcome::ChangeSelection {
                keybind_index,
                action,
                reverse_cycle,
                bypassed,
            } => {
                assert_eq!(*keybind_index, Some(0));
                assert_eq!(action.direction, WindowDirection::Maximize);
                assert!(!*reverse_cycle);
                assert!(!*bypassed);
                assert_eq!(action.id, snapshot.keybind(0).unwrap().id);
            }
            other => panic!("unexpected outcome {other:?}"),
        }

        // Releasing Space while the trigger is held keeps the loop open.
        let outcomes = state.handle_key(&snapshot, key_up(KeyCode::Space, 20));
        assert_eq!(outcomes, vec![InputOutcome::Swallow]);
        assert!(state.is_session_open());

        // Releasing the trigger closes the loop and applies the selection.
        let outcomes = state.handle_key(&snapshot, key_up(KeyCode::RightAlt, 30));
        assert_eq!(outcomes[0], InputOutcome::Swallow);
        assert!(outcomes.contains(&InputOutcome::CloseLoop));
        assert!(!state.is_session_open());
    }

    #[test]
    fn ordinary_typing_passes_through() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();
        for key in [KeyCode::A, KeyCode::Space, KeyCode::Return, KeyCode::Digit1] {
            let outcomes = state.handle_key(&snapshot, key_down(key, 0));
            assert_eq!(outcomes, vec![InputOutcome::Pass], "{key:?} down");
            let outcomes = state.handle_key(&snapshot, key_up(key, 5));
            assert_eq!(outcomes, vec![InputOutcome::Pass], "{key:?} up");
        }
        assert!(!state.is_session_open());
        assert!(state.pressed_keys().is_empty());
    }

    #[test]
    fn side_dependent_trigger_rejects_the_other_side() {
        let snapshot = snapshot_from(&Settings::default());
        assert!(snapshot.is_side_dependent);
        let mut state = default_state();
        // Left Alt + Space is just typing: the trigger is Right Alt only.
        assert_eq!(
            state.handle_key(&snapshot, key_down(KeyCode::LeftAlt, 0)),
            vec![InputOutcome::Pass]
        );
        assert_eq!(
            state.handle_key(&snapshot, key_down(KeyCode::Space, 10)),
            vec![InputOutcome::Pass]
        );
        assert!(!state.is_session_open());
    }

    #[test]
    fn cycle_keybind_presses_advance_and_shift_reverses() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();
        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));

        // First press selects the top-cycle keybind (index 2).
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Up, 10));
        match &outcomes[1] {
            InputOutcome::ChangeSelection {
                keybind_index,
                action,
                reverse_cycle,
                ..
            } => {
                assert_eq!(*keybind_index, Some(2));
                assert_eq!(action.direction, WindowDirection::Cycle);
                assert!(!*reverse_cycle);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
        assert_eq!(
            state.handle_key(&snapshot, key_up(KeyCode::Up, 15)),
            vec![InputOutcome::Swallow]
        );

        // The second and third presses advance the cycle.
        for at_ms in [20, 40] {
            let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Up, at_ms));
            assert_eq!(
                outcomes,
                vec![InputOutcome::Swallow, InputOutcome::CycleNext]
            );
            assert_eq!(
                state.handle_key(&snapshot, key_up(KeyCode::Up, at_ms + 5)),
                vec![InputOutcome::Swallow]
            );
        }

        // Plain Shift is not a keybind; Shift + Up is the reverse cycle.
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::LeftShift, 60));
        assert_eq!(outcomes, vec![InputOutcome::Pass]);
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Up, 70));
        assert_eq!(
            outcomes,
            vec![InputOutcome::Swallow, InputOutcome::CyclePrevious]
        );
    }

    #[test]
    fn shift_reverses_the_first_cycle_selection() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();
        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        state.handle_key(&snapshot, key_down(KeyCode::LeftShift, 5));
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Up, 10));
        match &outcomes[1] {
            InputOutcome::ChangeSelection {
                keybind_index,
                action,
                reverse_cycle,
                ..
            } => {
                assert_eq!(*keybind_index, Some(2));
                assert_eq!(action.direction, WindowDirection::Cycle);
                assert!(*reverse_cycle);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
    }

    #[test]
    fn auto_repeat_does_not_advance_a_cycle() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();
        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Up, 10));
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::Swallow, InputOutcome::ChangeSelection { .. }]
        ));
        // Held key auto-repeat: cycle actions do not re-activate; the repeat is
        // swallowed because the loop is open with a window.
        let repeat = key_down(KeyCode::Up, 20).with_repeat(true);
        let outcomes = state.handle_key(&snapshot, repeat);
        assert_eq!(outcomes, vec![InputOutcome::Swallow]);
    }

    #[test]
    fn rapid_repeat_actions_reapply_on_auto_repeat() {
        let mut settings = Settings::default();
        settings.keybinds.push(Keybind::from_keys(
            default_uuid(901),
            Some("larger".to_string()),
            &[KeyCode::L],
            false,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Larger),
            },
        ));
        let snapshot = snapshot_from(&settings);
        let index = snapshot
            .keybinds
            .iter()
            .position(|keybind| keybind.config_id.as_deref() == Some("larger"))
            .unwrap();
        let mut state = default_state();
        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::L, 10));
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::Swallow, InputOutcome::ChangeSelection { keybind_index, action, .. }]
                if *keybind_index == Some(index) && action.direction == WindowDirection::Larger
        ));
        let repeat = key_down(KeyCode::L, 20).with_repeat(true);
        let outcomes = state.handle_key(&snapshot, repeat);
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::Swallow, InputOutcome::ChangeSelection { keybind_index, action, .. }]
                if *keybind_index == Some(index) && action.direction == WindowDirection::Larger
        ));
    }

    #[test]
    fn escape_cancels_and_passes_through_when_closed() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();
        assert_eq!(
            state.handle_key(&snapshot, key_down(KeyCode::Escape, 0)),
            vec![InputOutcome::Pass]
        );
        assert_eq!(
            state.handle_key(&snapshot, key_up(KeyCode::Escape, 5)),
            vec![InputOutcome::Pass]
        );

        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 10));
        state.handle_key(&snapshot, key_down(KeyCode::Space, 20));
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Escape, 30));
        assert_eq!(
            outcomes,
            vec![InputOutcome::Swallow, InputOutcome::CancelLoop]
        );
        assert!(!state.is_session_open());
    }

    #[test]
    fn keys_outside_the_keybind_table_pass_while_open() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();
        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::A, 10));
        assert_eq!(outcomes, vec![InputOutcome::Pass]);
    }

    #[test]
    fn bypass_trigger_key_runs_without_the_trigger() {
        let mut settings = Settings::default();
        settings.keybinds.push(Keybind::from_keys(
            default_uuid(902),
            Some("bypass".to_string()),
            &[KeyCode::LeftShift, KeyCode::F13],
            true,
            BindingTarget::Action {
                action: WindowAction::new(WindowDirection::Larger),
            },
        ));
        let snapshot = snapshot_from(&settings);
        let index = snapshot
            .keybinds
            .iter()
            .position(|keybind| keybind.config_id.as_deref() == Some("bypass"))
            .unwrap();
        assert!(
            snapshot
                .bypassed_by_keybind
                .contains_key(&keys(&[KeyCode::LeftShift, KeyCode::F13]))
        );

        let mut state = default_state();
        assert_eq!(
            state.handle_key(&snapshot, key_down(KeyCode::LeftShift, 0)),
            vec![InputOutcome::Pass]
        );
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::F13, 10));
        assert_eq!(outcomes[0], InputOutcome::Swallow);
        match &outcomes[1] {
            InputOutcome::OpenLoop {
                keybind_index,
                action,
                bypassed,
                reverse_cycle,
                ..
            } => {
                assert_eq!(*keybind_index, Some(index));
                assert_eq!(action.direction, WindowDirection::Larger);
                assert!(*bypassed);
                assert!(!*reverse_cycle);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
        assert!(state.is_session_open());
        // Releasing a bypass key with no trigger held closes the loop.
        let outcomes = state.handle_key(&snapshot, key_up(KeyCode::F13, 20));
        assert!(outcomes.contains(&InputOutcome::CloseLoop));
        assert!(!state.is_session_open());
    }

    #[test]
    fn delayed_selection_replaces_or_falls_back() {
        let normal = DelayedSelection {
            keybind_index: Some(1),
            action: WindowAction::new(WindowDirection::Maximize),
            reverse_cycle: false,
            bypassed_keys: None,
            normal_fallback: None,
        };
        let bypass_keys = keys(&[KeyCode::LeftShift, KeyCode::F13]);
        let bypass = DelayedSelection {
            keybind_index: Some(2),
            action: WindowAction::new(WindowDirection::Larger),
            reverse_cycle: false,
            bypassed_keys: Some(bypass_keys.clone()),
            normal_fallback: None,
        };

        // A bypass selection keeps the normal one as its fallback.
        let mut pending = normal.clone();
        pending.replace_with(bypass.clone());
        assert!(pending.is_bypassed());
        assert_eq!(
            pending.normal_fallback.as_deref().map(|s| s.keybind_index),
            Some(Some(1))
        );
        // While the bypass keys are held nothing changes.
        assert_eq!(
            pending
                .after_release(&bypass_keys, true)
                .map(|selection| selection.keybind_index),
            Some(Some(2))
        );
        // Releasing a bypass key with the trigger held falls back.
        let partial = keys(&[KeyCode::LeftShift]);
        assert_eq!(
            pending
                .after_release(&partial, true)
                .map(|selection| selection.keybind_index),
            Some(Some(1))
        );
        // Releasing it with no trigger held cancels the delayed open.
        assert!(pending.after_release(&partial, false).is_none());

        // A non-bypassed selection replaces a bypassed one entirely.
        pending.replace_with(normal.clone());
        assert!(!pending.is_bypassed());
        assert_eq!(pending.keybind_index, Some(1));
    }

    #[test]
    fn trigger_delay_schedules_and_updates_the_open() {
        let settings = Settings {
            trigger_delay: 0.1,
            ..Settings::default()
        };
        let snapshot = snapshot_from(&settings);
        assert_eq!(snapshot.trigger_delay_ms, 100);
        let mut state = default_state();

        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 1000));
        assert_eq!(outcomes[0], InputOutcome::Swallow);
        match &outcomes[1] {
            InputOutcome::DelayedOpen {
                keybind_index,
                action,
                at_ms,
                ..
            } => {
                assert_eq!(*keybind_index, None);
                assert_eq!(action.direction, WindowDirection::NoSelection);
                assert_eq!(*at_ms, 1100);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
        assert!(!state.is_session_open());
        assert_eq!(state.next_deadline(), Some(1100));

        // A keybind pressed before the deadline overrides the action but keeps
        // the timer (`overrideExistingTriggerDelayAction`).
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::Space, 1020));
        assert_eq!(outcomes[0], InputOutcome::Pass);
        match &outcomes[1] {
            InputOutcome::DelayedOpen {
                keybind_index,
                action,
                at_ms,
                ..
            } => {
                assert_eq!(*keybind_index, Some(0));
                assert_eq!(action.direction, WindowDirection::Maximize);
                assert_eq!(*at_ms, 1100);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
        assert_eq!(state.next_deadline(), Some(1100));

        // Nothing fires before the deadline.
        assert!(state.on_timer(&snapshot, 1099).is_empty());
        let outcomes = state.on_timer(&snapshot, 1100);
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::OpenLoop { keybind_index: Some(0), action, .. }]
                if action.direction == WindowDirection::Maximize
        ));
        assert!(state.is_session_open());
        assert_eq!(state.next_deadline(), None);

        // Releasing the trigger closes the loop.
        let outcomes = state.handle_key(&snapshot, key_up(KeyCode::RightAlt, 1200));
        assert!(outcomes.contains(&InputOutcome::CloseLoop));
        assert!(!state.is_session_open());
    }

    #[test]
    fn double_click_trigger_needs_two_quick_taps() {
        let settings = Settings {
            double_click_to_trigger: true,
            ..Settings::default()
        };
        let snapshot = snapshot_from(&settings);
        let mut state = default_state();

        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        assert_eq!(outcomes, vec![InputOutcome::Swallow]);
        assert!(!state.is_session_open());
        let outcomes = state.handle_key(&snapshot, key_up(KeyCode::RightAlt, 50));
        assert_eq!(outcomes, vec![InputOutcome::Swallow]);
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 100));
        assert_eq!(outcomes[0], InputOutcome::Swallow);
        assert!(matches!(
            outcomes.get(1),
            Some(InputOutcome::OpenLoop {
                keybind_index: None,
                ..
            })
        ));
        assert!(state.is_session_open());

        // A slow first tap clears the double-click sequence.
        let mut state = default_state();
        assert_eq!(
            state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0)),
            vec![InputOutcome::Swallow]
        );
        assert_eq!(
            state.handle_key(&snapshot, key_up(KeyCode::RightAlt, 500)),
            vec![InputOutcome::Swallow]
        );
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 600));
        assert_eq!(outcomes, vec![InputOutcome::Swallow]);
        assert!(!state.is_session_open());
        // The quick second tap now completes a new sequence.
        let outcomes = state.handle_key(&snapshot, key_up(KeyCode::RightAlt, 650));
        assert_eq!(outcomes, vec![InputOutcome::Swallow]);
        let outcomes = state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 700));
        assert!(matches!(
            outcomes.get(1),
            Some(InputOutcome::OpenLoop { .. })
        ));
        assert!(state.is_session_open());
    }

    #[test]
    fn trigger_key_timeout_closes_the_loop() {
        let settings = Settings {
            trigger_key_timeout: 0.5,
            ..Settings::default()
        };
        let snapshot = snapshot_from(&settings);
        assert_eq!(snapshot.trigger_key_timeout_ms, 500);
        let mut state = default_state();
        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        assert!(state.is_session_open());
        assert_eq!(state.next_deadline(), Some(500));
        assert!(state.on_timer(&snapshot, 499).is_empty());
        let outcomes = state.on_timer(&snapshot, 500);
        assert_eq!(outcomes, vec![InputOutcome::CloseLoop]);
        assert!(!state.is_session_open());
        assert_eq!(state.next_deadline(), None);
    }

    #[test]
    fn injected_and_own_window_events_are_ignored() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();

        let mut injected = key_down(KeyCode::RightAlt, 0);
        injected.injected = true;
        assert_eq!(
            state.handle_key(&snapshot, injected),
            vec![InputOutcome::Ignore]
        );
        assert!(!state.is_session_open());
        assert!(state.pressed_keys().is_empty());

        let own_window = snapshot.with_own_window_focused(true);
        assert_eq!(
            state.handle_key(&own_window, key_down(KeyCode::RightAlt, 0)),
            vec![InputOutcome::Ignore]
        );
        assert!(state.pressed_keys().is_empty());

        let paused = snapshot.with_enabled(false);
        assert_eq!(
            state.handle_key(&paused, key_down(KeyCode::Space, 0)),
            vec![InputOutcome::Ignore]
        );
    }

    #[test]
    fn set_session_open_and_reset_clear_state() {
        let snapshot = snapshot_from(&Settings::default());
        let mut state = default_state();
        state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
        assert!(state.is_session_open());
        state.set_session_open(true);
        assert!(state.is_session_open());
        assert_eq!(state.active_keybind(), None);
        state.set_session_open(false);
        assert!(!state.is_session_open());
        assert!(state.next_deadline().is_none());

        state.handle_key(&snapshot, key_down(KeyCode::A, 10));
        assert!(!state.pressed_keys().is_empty());
        state.reset();
        assert!(state.pressed_keys().is_empty());
        assert!(!state.is_session_open());
    }

    // ----- hook snapshot handle / swallow predicate ----------------------

    #[test]
    fn should_swallow_key_cases() {
        let settings = Settings::default();
        let snapshot = HookSnapshot::from_settings(&settings);
        let ralt_vk = KeyCode::RightAlt.to_vk();

        // The trigger key always swallows (press and release).
        assert!(should_swallow_key(
            &snapshot, true, ralt_vk, 0x38, true, false
        ));
        assert!(should_swallow_key(
            &snapshot, false, ralt_vk, 0x38, true, false
        ));
        // VK fallback when the scan code is missing (`09 U-03`).
        assert!(should_swallow_key(
            &snapshot, true, ralt_vk, 0, false, false
        ));
        // Space is only swallowed while the loop is open.
        assert!(!should_swallow_key(
            &snapshot, true, 0x20, 0x39, false, false
        ));
        assert!(!should_swallow_key(
            &snapshot, true, 0x41, 0x1E, false, false
        ));
        // Injected, paused and own-window never swallow.
        assert!(!should_swallow_key(
            &snapshot, true, ralt_vk, 0x38, true, true
        ));
        let paused = snapshot.with_enabled(false);
        assert!(!should_swallow_key(
            &paused, true, ralt_vk, 0x38, true, false
        ));
        let own_window = snapshot.with_own_window_focused(true);
        assert!(!should_swallow_key(
            &own_window,
            true,
            ralt_vk,
            0x38,
            true,
            false
        ));

        // With the loop open, keybind keys and Escape swallow; plain letters do not.
        let open = snapshot.with_session_open(true);
        assert!(should_swallow_key(&open, true, 0x20, 0x39, false, false));
        assert!(should_swallow_key(&open, false, 0x20, 0x39, false, false));
        assert!(should_swallow_key(&open, true, 0x1B, 0x01, false, false));
        assert!(should_swallow_key(&open, true, 0x26, 0x48, true, false)); // Up
        assert!(!should_swallow_key(&open, true, 0x41, 0x1E, false, false));
    }

    #[test]
    fn snapshot_handle_publishes_and_reads() {
        let settings = Settings::default();
        let handle = SnapshotHandle::new(HookSnapshot::from_settings(&settings));
        assert_eq!(handle.load().keybinds.len(), 10);
        assert!(handle.should_swallow(true, KeyCode::RightAlt.to_vk(), 0x38, true, false));
        assert!(!handle.should_swallow(true, 0x20, 0x39, false, false));

        handle.store(handle.load().with_session_open(true));
        assert!(handle.load().session_open);
        assert!(handle.should_swallow(true, 0x20, 0x39, false, false));

        handle.store(handle.load().with_enabled(false));
        assert!(!handle.load().enabled);
        assert!(!handle.should_swallow(true, 0x20, 0x39, false, false));

        // Clones share the same published pointer.
        let clone = handle.clone();
        clone.store(HookSnapshot::from_settings(&settings));
        assert_eq!(handle.load().keybinds.len(), 10);
        assert!(handle.load().enabled);
        assert!(!handle.load().session_open);
    }

    // ----- mouse radial --------------------------------------------------

    #[test]
    fn radial_four_directions_map_to_the_documented_slots() {
        let actions = default_radial_actions();
        assert_eq!(actions.len(), 9);
        let center = Point::new(500.0, 500.0);
        let mut state = MouseRadialState::new(center, &actions, DEFAULT_RADIAL_MENU_THICKNESS);

        // Right -> slot 2 (right-cycle), 90 degrees.
        let right = state.update_mouse(Point::new(600.0, 500.0)).unwrap();
        assert_eq!(right.slot, Some(2));
        assert_eq!(right.angle, 90.0);
        assert_eq!(right.distance, 100.0);
        assert_eq!(right.action.name.as_deref(), Some("Right Cycle"));
        assert_eq!(right.action.direction, WindowDirection::Cycle);

        // Up -> slot 0 (top-cycle), 0 degrees.
        let up = state.update_mouse(Point::new(500.0, 400.0)).unwrap();
        assert_eq!(up.slot, Some(0));
        assert_eq!(up.angle, 0.0);
        assert_eq!(up.action.name.as_deref(), Some("Top Cycle"));

        // Left -> slot 6 (left-cycle), 270 degrees.
        let left = state.update_mouse(Point::new(400.0, 500.0)).unwrap();
        assert_eq!(left.slot, Some(6));
        assert_eq!(left.angle, 270.0);
        assert_eq!(left.action.name.as_deref(), Some("Left Cycle"));

        // Down -> slot 4 (bottom-cycle), 180 degrees.
        let down = state.update_mouse(Point::new(500.0, 600.0)).unwrap();
        assert_eq!(down.slot, Some(4));
        assert_eq!(down.angle, 180.0);
        assert_eq!(down.action.name.as_deref(), Some("Bottom Cycle"));

        // Diagonals land in the corner slots (1 = top-right, 5 = bottom-left).
        let top_right = state.update_mouse(Point::new(600.0, 400.0)).unwrap();
        assert_eq!(top_right.slot, Some(1));
        let bottom_left = state.update_mouse(Point::new(400.0, 600.0)).unwrap();
        assert_eq!(bottom_left.slot, Some(5));
    }

    #[test]
    fn radial_thresholds_select_rings() {
        let actions = default_radial_actions();
        let center = Point::new(500.0, 500.0);
        let mut state = MouseRadialState::new(center, &actions, DEFAULT_RADIAL_MENU_THICKNESS);

        // (10, 50 - thickness]: centre slot (8).
        let inner = state.update_mouse(Point::new(520.0, 500.0)).unwrap();
        assert_eq!(inner.slot, Some(8));
        assert_eq!(
            inner.action.name.as_deref(),
            Some("Maximize + macOS Center")
        );

        // <= 10: no selection.
        let dead = state.update_mouse(Point::new(510.0, 500.0)).unwrap();
        assert_eq!(dead.slot, None);
        assert_eq!(dead.action.direction, WindowDirection::NoSelection);

        // Exactly 50 - thickness (28) is still the centre slot.
        let boundary = state.update_mouse(Point::new(527.0, 500.0)).unwrap();
        assert_eq!(boundary.slot, Some(8));

        // Just past 28 is the outer ring: right -> slot 2.
        let outer = state.update_mouse(Point::new(529.0, 500.0)).unwrap();
        assert_eq!(outer.slot, Some(2));
    }

    #[test]
    fn radial_thickness_moves_the_ring_boundary() {
        let actions = default_radial_actions();
        let center = Point::new(500.0, 500.0);
        let mut state = MouseRadialState::new(center, &actions, 35.0);
        // 50 - 35 = 15: 16 is already the outer ring.
        assert_eq!(
            state.update_mouse(Point::new(516.0, 500.0)).unwrap().slot,
            Some(2)
        );
        assert_eq!(
            state.update_mouse(Point::new(512.0, 500.0)).unwrap().slot,
            Some(8)
        );
        assert_eq!(
            state.update_mouse(Point::new(505.0, 500.0)).unwrap().slot,
            None
        );
    }

    #[test]
    fn radial_single_directional_slot_is_fixed() {
        // `05 §12-12`: a single directional slot is selected directly in the
        // outer ring instead of returning early without a selection.
        let actions = vec![
            WindowAction::new(WindowDirection::TopHalf),
            WindowAction::new(WindowDirection::Maximize),
        ];
        let center = Point::new(500.0, 500.0);
        let mut state = MouseRadialState::new(center, &actions, DEFAULT_RADIAL_MENU_THICKNESS);
        let outer = state.update_mouse(Point::new(540.0, 500.0)).unwrap();
        assert_eq!(outer.slot, Some(0));
        assert_eq!(outer.action.direction, WindowDirection::TopHalf);
        let inner = state.update_mouse(Point::new(520.0, 500.0)).unwrap();
        assert_eq!(inner.slot, Some(1));
        assert_eq!(inner.action.direction, WindowDirection::Maximize);
        assert_eq!(
            state.update_mouse(Point::new(505.0, 500.0)).unwrap().slot,
            None
        );

        // A menu with only a centre slot selects it past the dead zone.
        let single = vec![WindowAction::new(WindowDirection::TopHalf)];
        let mut state = MouseRadialState::new(center, &single, DEFAULT_RADIAL_MENU_THICKNESS);
        assert_eq!(
            state.update_mouse(Point::new(540.0, 500.0)).unwrap().slot,
            Some(0)
        );
        assert_eq!(
            state.update_mouse(Point::new(505.0, 500.0)).unwrap().slot,
            None
        );
    }

    #[test]
    fn radial_rapid_repeat_is_debounced_and_feeds_left_click() {
        let larger = WindowAction::new(WindowDirection::Larger);
        let maximize = WindowAction::new(WindowDirection::Maximize);
        let center_action = WindowAction::new(WindowDirection::Center);
        let actions = vec![larger.clone(), maximize.clone(), center_action.clone()];
        let center = Point::new(500.0, 500.0);
        let mut state = MouseRadialState::new(center, &actions, DEFAULT_RADIAL_MENU_THICKNESS);

        let first = state.update_mouse(Point::new(500.0, 400.0)).unwrap();
        assert_eq!(first.slot, Some(0));
        assert!(first.repeatable);
        assert!(first.changed);

        // Same slot and same action: a rapid-repeat action is debounced.
        let second = state.update_mouse(Point::new(505.0, 400.0)).unwrap();
        assert_eq!(second.slot, Some(0));
        assert_eq!(second.action.direction, WindowDirection::Larger);
        assert!(!second.changed);

        // Moving to a non-rapid action always changes.
        let third = state.update_mouse(Point::new(600.0, 500.0)).unwrap();
        assert_eq!(third.slot, Some(1));
        assert!(!third.repeatable);
        assert!(third.changed);
        assert_eq!(third.action.direction, WindowDirection::Maximize);

        // Back on the rapid action it changes again (the pending action was
        // cleared by the non-rapid selection).
        let fourth = state.update_mouse(Point::new(500.0, 400.0)).unwrap();
        assert!(fourth.changed);

        // Left click applies the hovered rapid action.
        assert_eq!(
            state.activate_next_cycle(true, false),
            LeftClickOutcome::ApplyAction(larger)
        );
        // Nothing pending: a click advances the cycle when possible.
        assert_eq!(
            state.activate_next_cycle(true, true),
            LeftClickOutcome::AdvanceCycle
        );
        assert_eq!(
            state.activate_next_cycle(true, false),
            LeftClickOutcome::Forward
        );
        assert_eq!(
            state.activate_next_cycle(false, true),
            LeftClickOutcome::Forward
        );
    }

    #[test]
    fn radial_unchanged_position_is_ignored() {
        let actions = default_radial_actions();
        let center = Point::new(500.0, 500.0);
        let mut state = MouseRadialState::new(center, &actions, DEFAULT_RADIAL_MENU_THICKNESS);
        assert!(state.update_mouse(Point::new(600.0, 500.0)).is_some());
        assert!(state.update_mouse(Point::new(600.0, 500.0)).is_none());
        state.reset();
        assert!(state.update_mouse(Point::new(600.0, 500.0)).is_some());
    }

    #[test]
    fn edge_compensation_accumulates_virtual_movement() {
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);

        // Clamped at the left edge: virtual x keeps moving left.
        let resolved = compute_latest_mouse_position(
            Point::new(0.0, 500.0),
            Point::new(0.0, 500.0),
            -20.0,
            0.0,
            bounds,
            EDGE_THRESHOLD,
        );
        assert_eq!(resolved, Point::new(-20.0, 500.0));

        // Clamped at 50 px past the screen.
        let resolved = compute_latest_mouse_position(
            Point::new(-40.0, 500.0),
            Point::new(0.0, 500.0),
            -30.0,
            0.0,
            bounds,
            EDGE_THRESHOLD,
        );
        assert_eq!(resolved.x, -50.0);

        // Right edge.
        let resolved = compute_latest_mouse_position(
            Point::new(1920.0, 500.0),
            Point::new(1920.0, 500.0),
            20.0,
            0.0,
            bounds,
            EDGE_THRESHOLD,
        );
        assert_eq!(resolved.x, 1940.0);

        // Top and bottom edges use the y delta.
        let resolved = compute_latest_mouse_position(
            Point::new(300.0, 0.0),
            Point::new(300.0, 0.0),
            0.0,
            -15.0,
            bounds,
            EDGE_THRESHOLD,
        );
        assert_eq!(resolved.y, -15.0);
        let resolved = compute_latest_mouse_position(
            Point::new(300.0, 1080.0),
            Point::new(300.0, 1080.0),
            0.0,
            10.0,
            bounds,
            EDGE_THRESHOLD,
        );
        assert_eq!(resolved.y, 1090.0);

        // Away from the edges the cursor position is used as is.
        let interior = compute_latest_mouse_position(
            Point::new(300.0, 300.0),
            Point::new(700.0, 500.0),
            10.0,
            10.0,
            bounds,
            EDGE_THRESHOLD,
        );
        assert_eq!(interior, Point::new(700.0, 500.0));
    }

    #[test]
    fn radial_state_uses_edge_compensation_when_near_a_screen_edge() {
        let actions = default_radial_actions();
        // The loop opens 10 px from the left edge of the screen.
        let center = Point::new(10.0, 500.0);
        let mut state = MouseRadialState::new(center, &actions, DEFAULT_RADIAL_MENU_THICKNESS)
            .with_screen_bounds(Rect::new(0.0, 0.0, 1920.0, 1080.0));
        assert!(state.accounts_for_absolute_mouse_position());

        // The cursor is clamped at x = 0; the -100 delta builds a virtual
        // position 50 px past the edge, which is to the left of the centre.
        let selection = state
            .update_mouse_with_delta(Point::new(0.0, 500.0), -100.0, 0.0)
            .unwrap();
        assert_eq!(selection.slot, Some(6));
        assert_eq!(selection.angle, 270.0);
        assert_eq!(selection.action.name.as_deref(), Some("Left Cycle"));
    }

    // ----- middle click --------------------------------------------------

    #[test]
    fn middle_click_is_off_by_default() {
        let snapshot = snapshot_from(&Settings::default());
        assert!(!snapshot.middle_click_enabled);
        assert_eq!(
            middle_click_trigger(&snapshot, true, MouseButton::Middle, false, 0),
            None
        );
        let mut state = MiddleClickState::new();
        assert!(
            state
                .handle(&snapshot, true, MouseButton::Middle, false, false, 0)
                .is_empty()
        );
        assert!(state.next_deadline_ms().is_none());
    }

    #[test]
    fn middle_click_opens_and_closes_when_enabled() {
        let settings = Settings {
            middle_click_triggers_loop: true,
            ..Settings::default()
        };
        let snapshot = snapshot_from(&settings);
        assert!(snapshot.middle_click_enabled);
        assert!(!snapshot.middle_click_trigger_delay);

        match middle_click_trigger(&snapshot, true, MouseButton::Middle, false, 0) {
            Some(InputOutcome::OpenLoop {
                keybind_index,
                source,
                action,
                reverse_cycle,
                bypassed,
            }) => {
                assert_eq!(keybind_index, None);
                assert_eq!(source, TriggerSource::MiddleClick);
                assert_eq!(action.direction, WindowDirection::NoSelection);
                assert!(!reverse_cycle);
                assert!(!bypassed);
            }
            other => panic!("unexpected outcome {other:?}"),
        }
        assert_eq!(
            middle_click_trigger(&snapshot, false, MouseButton::Middle, false, 0),
            Some(InputOutcome::CloseLoop)
        );
        // Other buttons and injected events never trigger.
        assert_eq!(
            middle_click_trigger(&snapshot, true, MouseButton::Left, false, 0),
            None
        );
        assert_eq!(
            middle_click_trigger(&snapshot, true, MouseButton::Middle, true, 0),
            None
        );

        let mut state = MiddleClickState::new();
        let outcomes = state.handle(&snapshot, true, MouseButton::Middle, false, false, 10);
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::OpenLoop {
                source: TriggerSource::MiddleClick,
                ..
            }]
        ));
        let outcomes = state.handle(&snapshot, false, MouseButton::Middle, false, true, 20);
        assert_eq!(outcomes, vec![InputOutcome::CloseLoop]);
    }

    #[test]
    fn middle_click_trigger_delay_and_double_click() {
        let settings = Settings {
            middle_click_triggers_loop: true,
            enable_trigger_delay_on_middle_click: true,
            trigger_delay: 0.2,
            ..Settings::default()
        };
        let snapshot = snapshot_from(&settings);
        assert!(snapshot.middle_click_trigger_delay);
        assert_eq!(snapshot.trigger_delay_ms, 200);

        let mut state = MiddleClickState::new();
        let outcomes = state.handle(&snapshot, true, MouseButton::Middle, false, false, 500);
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::DelayedOpen {
                source: TriggerSource::MiddleClick,
                at_ms: 700,
                ..
            }]
        ));
        assert_eq!(state.next_deadline_ms(), Some(700));
        assert!(state.on_timer(699).is_empty());
        let outcomes = state.on_timer(700);
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::OpenLoop {
                source: TriggerSource::MiddleClick,
                ..
            }]
        ));

        // Double-click mode needs two quick middle clicks.
        let settings = Settings {
            middle_click_triggers_loop: true,
            double_click_to_trigger: true,
            ..Settings::default()
        };
        let snapshot = snapshot_from(&settings);
        let mut state = MiddleClickState::new();
        assert!(
            state
                .handle(&snapshot, true, MouseButton::Middle, false, false, 0)
                .is_empty()
        );
        let outcomes = state.handle(&snapshot, false, MouseButton::Middle, false, false, 50);
        assert_eq!(outcomes, vec![InputOutcome::CloseLoop]);
        let outcomes = state.handle(&snapshot, true, MouseButton::Middle, false, false, 100);
        assert!(matches!(
            outcomes.as_slice(),
            [InputOutcome::OpenLoop { .. }]
        ));
    }

    // ----- behavior switch matrix (M4-4) ---------------------------------

    /// Every switch that reaches the hook snapshot (`docs/07` M4-4). The
    /// remaining switches live in the coordinator/applier:
    /// `ignoreFullscreen` (`Win32TargetProvider::target_window`),
    /// `resizeWindowUnderCursor` (same), `focusWindowOnResize` (`apply.rs`),
    /// `cycleModeRestartEnabled` (`change_action`) and
    /// `hideOnNoSelectionForKeybinds` (`TriggerSource::hide_on_no_selection`).
    #[test]
    fn behavior_switch_matrix_reaches_the_snapshot() {
        let defaults = snapshot_from(&Settings::default());
        assert!(defaults.trigger_delay_ms == 0);
        assert!(defaults.trigger_key_timeout_ms == 0);
        assert!(!defaults.double_click_to_trigger);
        assert!(!defaults.middle_click_enabled);
        assert!(defaults.cycle_backwards_on_shift);
        assert!(defaults.cursor_interaction_enabled);

        let flipped = Settings {
            trigger_delay: 0.25,
            double_click_to_trigger: true,
            middle_click_triggers_loop: true,
            enable_trigger_delay_on_middle_click: true,
            trigger_key_timeout: 2.0,
            cycle_backwards_on_shift_pressed: false,
            disable_cursor_interaction: true,
            ignore_fullscreen: true,
            resize_window_under_cursor: true,
            focus_window_on_resize: false,
            hide_on_no_selection_for_keybinds: true,
            cycle_mode_restart_enabled: true,
            enable_gestures: true,
            ..Settings::default()
        };
        let snapshot = snapshot_from(&flipped);
        // `triggerDelay > 0` is the threshold (`05 §12-1`): 250 ms here.
        assert_eq!(snapshot.trigger_delay_ms, 250);
        assert_eq!(snapshot.trigger_key_timeout_ms, 2000);
        assert!(snapshot.double_click_to_trigger);
        assert!(snapshot.middle_click_enabled);
        assert!(snapshot.middle_click_trigger_delay);
        assert!(!snapshot.cycle_backwards_on_shift);
        assert!(snapshot.backward_cycle_keys.is_empty());
        assert!(!snapshot.cursor_interaction_enabled);
        assert!(!cursor_selection_enabled(&flipped));
        assert!(cursor_selection_enabled(&Settings::default()));

        // `triggerDelay <= 0` (and non-finite values) disable the timers.
        for delay in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let snapshot = snapshot_from(&Settings {
                trigger_delay: delay,
                trigger_key_timeout: delay,
                enable_trigger_delay_on_middle_click: true,
                middle_click_triggers_loop: true,
                ..Settings::default()
            });
            assert_eq!(snapshot.trigger_delay_ms, 0, "triggerDelay {delay}");
            assert_eq!(
                snapshot.trigger_key_timeout_ms, 0,
                "triggerKeyTimeout {delay}"
            );
            assert!(!snapshot.middle_click_trigger_delay, "triggerDelay {delay}");
            // No timeout means the open session never closes on its own.
            let mut state = default_state();
            state.handle_key(&snapshot, key_down(KeyCode::RightAlt, 0));
            assert!(state.is_session_open());
            assert_eq!(state.next_deadline(), None);
            assert!(state.on_timer(&snapshot, u64::MAX / 2).is_empty());
        }
    }

    #[test]
    fn hide_on_no_selection_honors_the_keybind_switch() {
        let default = Settings::default();
        assert!(!TriggerSource::Keybind.hide_on_no_selection(&default));
        assert!(!TriggerSource::Mouse.hide_on_no_selection(&default));
        assert!(!TriggerSource::MiddleClick.hide_on_no_selection(&default));
        assert!(TriggerSource::Gesture.hide_on_no_selection(&default));

        let hidden = Settings {
            hide_on_no_selection_for_keybinds: true,
            hide_on_no_selection_for_gestures: false,
            ..Settings::default()
        };
        assert!(TriggerSource::Keybind.hide_on_no_selection(&hidden));
        assert!(TriggerSource::Mouse.hide_on_no_selection(&hidden));
        assert!(TriggerSource::MiddleClick.hide_on_no_selection(&hidden));
        assert!(!TriggerSource::Gesture.hide_on_no_selection(&hidden));
    }

    #[test]
    fn disable_cursor_interaction_skips_mouse_selection() {
        let actions = default_radial_actions();
        let center = Point::new(500.0, 500.0);
        let enabled = snapshot_from(&Settings::default());
        let disabled = snapshot_from(&Settings {
            disable_cursor_interaction: true,
            ..Settings::default()
        });

        let mut state = MouseRadialState::new(center, &actions, DEFAULT_RADIAL_MENU_THICKNESS);
        // Disabled: the cursor never selects, and the position is not recorded
        // as a previous selection.
        assert!(
            state
                .update_mouse_checked(&disabled, Point::new(600.0, 500.0))
                .is_none()
        );
        // Enabled again: the same position still selects the right slot.
        let selection = state
            .update_mouse_checked(&enabled, Point::new(600.0, 500.0))
            .expect("selection with cursor interaction enabled");
        assert_eq!(selection.slot, Some(2));
        assert_eq!(selection.action.direction, WindowDirection::Cycle);
    }

    #[test]
    fn right_drag_opens_at_sixteen_pixels_and_applies_on_release() {
        let mut drag = RightDragState::new();
        assert!(!drag.is_dragging());
        let origin = Point::new(100.0, 100.0);
        assert_eq!(
            drag.button_down(true, false, origin),
            RightDragEvent::Armed { origin }
        );
        assert!(drag.is_dragging());
        assert_eq!(drag.origin(), Some(origin));
        // Armed but not open: the release would still be a click.
        assert!(!drag.swallows_release());

        // The threshold is 16 px of travel.
        assert!(!right_drag_threshold_reached(
            origin,
            Point::new(115.0, 100.0)
        ));
        assert!(right_drag_threshold_reached(
            origin,
            Point::new(116.0, 100.0)
        ));
        assert_eq!(
            drag.mouse_move(Point::new(115.0, 100.0)),
            RightDragEvent::Pass
        );
        assert!(!drag.is_open());

        // Exactly 16 px opens the radial menu at the cursor.
        let at = Point::new(116.0, 100.0);
        assert_eq!(drag.mouse_move(at), RightDragEvent::Open { origin, at });
        assert!(drag.is_open());
        assert!(drag.swallows_release());
        // Further moves keep the menu open; the coordinator feeds them to the
        // radial selection.
        assert_eq!(
            drag.mouse_move(Point::new(200.0, 100.0)),
            RightDragEvent::Pass
        );
        assert!(drag.is_open());

        // Releasing applies the selection.
        let release = Point::new(180.0, 100.0);
        assert_eq!(
            drag.button_up(release),
            RightDragEvent::Apply { at: release }
        );
        assert!(!drag.is_dragging());
        assert!(!drag.swallows_release());
        // A second release is no gesture at all.
        assert_eq!(drag.button_up(release), RightDragEvent::Pass);
    }

    #[test]
    fn right_drag_short_click_passes_through() {
        let mut drag = RightDragState::new();
        let origin = Point::new(300.0, 200.0);
        drag.button_down(true, false, origin);
        // Diagonal travel of ~15.6 px is still an ordinary right click.
        let near = Point::new(311.0, 211.0);
        assert_eq!(drag.mouse_move(near), RightDragEvent::Pass);
        assert!(!drag.is_open());
        assert_eq!(drag.button_up(near), RightDragEvent::Click { at: near });
        assert!(!drag.is_dragging());
        // Moves after the release never open the menu.
        assert_eq!(
            drag.mouse_move(Point::new(600.0, 600.0)),
            RightDragEvent::Pass
        );
    }

    #[test]
    fn right_drag_disabled_passes_everything() {
        let mut drag = RightDragState::new();
        let origin = Point::new(50.0, 50.0);
        assert_eq!(drag.button_down(false, false, origin), RightDragEvent::Pass);
        assert!(!drag.is_dragging());
        assert_eq!(
            drag.mouse_move(Point::new(300.0, 300.0)),
            RightDragEvent::Pass
        );
        assert!(!drag.is_open());
        assert_eq!(
            drag.button_up(Point::new(300.0, 300.0)),
            RightDragEvent::Pass
        );
    }

    #[test]
    fn right_drag_never_starts_during_an_open_session() {
        let mut drag = RightDragState::new();
        assert_eq!(
            drag.button_down(true, true, Point::new(10.0, 10.0)),
            RightDragEvent::Pass
        );
        assert!(!drag.is_dragging());
        // reset() (Escape, destroyed target) returns to idle.
        drag.button_down(true, false, Point::new(10.0, 10.0));
        drag.reset();
        assert!(!drag.is_dragging());
        assert_eq!(drag.origin(), None);
    }

    #[test]
    fn right_drag_swallow_predicate_only_swallows_the_open_release() {
        let off = snapshot_from(&Settings::default());
        assert!(!off.right_drag_gesture);
        assert!(!should_swallow_mouse_button(
            &off,
            false,
            MouseButton::Right,
            false
        ));

        let on = snapshot_from(&Settings {
            right_drag_gesture: true,
            ..Settings::default()
        });
        assert!(on.right_drag_gesture);
        // Armed but not open: nothing is swallowed yet.
        assert!(!should_swallow_mouse_button(
            &on,
            true,
            MouseButton::Right,
            false
        ));
        assert!(!should_swallow_mouse_button(
            &on,
            false,
            MouseButton::Right,
            false
        ));

        let open = on.with_right_drag_active(true);
        // Only the right-button release of the open menu is swallowed; the
        // press, other buttons and injected events pass through.
        assert!(should_swallow_mouse_button(
            &open,
            false,
            MouseButton::Right,
            false
        ));
        assert!(!should_swallow_mouse_button(
            &open,
            true,
            MouseButton::Right,
            false
        ));
        assert!(!should_swallow_mouse_button(
            &open,
            false,
            MouseButton::Left,
            false
        ));
        assert!(!should_swallow_mouse_button(
            &open,
            false,
            MouseButton::Middle,
            false
        ));
        assert!(!should_swallow_mouse_button(
            &open,
            false,
            MouseButton::Right,
            true
        ));

        // The gesture setting off wins over a stale active flag: right-button
        // events are never hooked while disabled.
        let disabled = off.with_right_drag_active(true);
        assert!(!should_swallow_mouse_button(
            &disabled,
            false,
            MouseButton::Right,
            false
        ));
    }
}
