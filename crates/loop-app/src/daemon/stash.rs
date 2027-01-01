//! Stash manager: hiding windows against a screen edge (`docs/07` M4-1,
//! `docs/04` §11).
//!
//! # Scope
//!
//! The subset of `Loop/Stashing/StashManager.swift` that Windows v1 needs
//! (`docs/07` M4-1 + M5-4):
//!
//! * [`StashManager::stash`] (docs/04 §11.4): overlapping stashed windows are
//!   unstashed first, the window is registered and hidden at its stash edge
//!   (`getStashedFrame`, peek edge included, docs/04 §4.15);
//! * [`StashManager::toggle_stashed`] (docs/04 §11.9 `toggleStashedWindow`):
//!   triggering the same stash action again reveals the window
//!   (`revealed_frame`) or hides it again;
//! * the reveal triggers of docs/04 §11.7: [`StashManager::on_mouse_moved`]
//!   (`processMouseMovement`, hover over the peek edge + hide when the mouse
//!   leaves the revealed frame) and [`StashManager::on_foreground`]
//!   (`didActivateApplicationNotification`); both keep the "one revealed
//!   window per screen" rule and the 0.1 s throttle of `shouldThrottle`;
//! * the `onWindowResized` branches of docs/04 §11.3:
//!   [`StashManager::on_window_unstashed`] (B, `resetFrame: false`) and
//!   [`StashManager::on_window_resized`] (D, grow/shrink/adjust size), plus
//!   [`StashManager::unmanage`] for branch F and
//!   `loop_core::stash::resize_effect` for the classification of E/F;
//! * [`StashManager::unstash`] / [`StashManager::unmanage`] (docs/04 §11.2,
//!   §11.5) and [`StashManager::restore_all`] (`restoreAllStashedWindows`, used
//!   when the daemon exits);
//! * the `stashManagerStashed` map (window id → stash action) with
//!   [`StashManager::load_persisted`] / [`StashManager::restore_entries`] for
//!   the startup restore (docs/04 §11.9 `start`).
//!
//! # Remaining gaps (P2, honest list)
//!
//! * `animateStashedWindows` frames are written without an animation: loop-win
//!   has no animated `SetWindowPos` (`docs/07` M6-2 owns window animations), so
//!   every reveal/hide is instantaneous;
//! * a failed frame write does not roll the `revealed` flag back
//!   (`cancelTransition`) — the coordinator only logs the write error;
//! * `listening` is not started/stopped with the stash contents
//!   (`startListeningToRevealTriggers` / `stopListeningToRevealTriggers`): the
//!   coordinator always forwards mouse moves and foreground changes, and both
//!   steps return immediately when nothing is stashed;
//! * `onConfigurationChanged` (docs/04 §11.9: recompute the stashed frames when
//!   `stashedWindowVisiblePadding` changes) is implemented in the coordinator
//!   (`DaemonState::on_stash_configuration_changed`), not here;
//! * virtual desktops: macOS `StashSpaceMatcher` only reveals windows on the
//!   current Space. The Windows stash keys windows by screen only (`docs/09`);
//!   a window that is stashed while on another virtual desktop is still
//!   revealed by a hover on its screen;
//! * `failedToRestore` retries (cross-space windows) are stored in
//!   `loop_core::stash::StashStore` but not retried: a window that is gone at
//!   startup is dropped from the persisted map.
//!
//! # Persistence
//!
//! macOS keeps `stashManagerStashed` in `UserDefaults` next to the settings; it
//! is runtime state and *not* part of the settings document (`docs/03` §9.3
//! "不进配置"). Windows keeps `settings.json` byte-for-byte as documented, so
//! the map lives in a companion file [`STASH_STATE_FILE`] next to
//! `settings.json`, using the same key name:
//!
//! ```json
//! { "stashManagerStashed": { "197640": { "direction": "Stash" } } }
//! ```
//!
//! # Testability
//!
//! This module never calls Win32: every operation returns the frames the caller
//! must write ([`StashWrite`]), so the whole state machine is unit-tested
//! without real windows.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use loop_core::action::WindowAction;
use loop_core::direction::StashEdge;
use loop_core::frame::ResizeContext;
use loop_core::geom::{Point, Rect};
use loop_core::padding::PaddingConfiguration;
use loop_core::records::ResolvedRecord;
use loop_core::stash::{StashStore, StashedWindowInfo, stash_edge_of, stashed_window_info};
use loop_core::{ResolvedProps, ScreenId, WindowId};
use loop_win::WinWindow;
use serde::{Deserialize, Serialize};

/// Companion state file next to `settings.json` (see the module docs).
pub const STASH_STATE_FILE: &str = "stash-state.json";
/// JSON key of the persisted map (the macOS `Defaults` key name).
pub const STASH_STATE_KEY: &str = "stashManagerStashed";

/// The persisted `stashManagerStashed` map: window id → stash action.
pub type PersistedStashes = BTreeMap<WindowId, WindowAction>;

/// One frame the caller has to write; this module never touches Win32.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StashWrite {
    /// Window to move.
    pub window: WinWindow,
    /// Frame to write.
    pub frame: Rect,
}

/// What one stash operation did (for logging and automation reporting).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StashOutcome {
    /// A window entered the stash and was hidden at its edge.
    Stashed {
        /// Window that was stashed.
        window: WindowId,
        /// Edge the window hides against.
        edge: StashEdge,
    },
    /// A revealed stashed window was shown (`revealed_frame`).
    Revealed {
        /// Window that was revealed.
        window: WindowId,
    },
    /// A revealed stashed window was hidden again (`stashed_frame`).
    Hidden {
        /// Window that was hidden.
        window: WindowId,
    },
    /// A stashed window was unmanaged (`resetFrame` applied when requested).
    Unstashed {
        /// Window that left the stash.
        window: WindowId,
    },
    /// The reveal/hide was skipped by the 0.1 s throttle (docs/04 §11.6).
    Throttled {
        /// Window whose reveal/hide was throttled.
        window: WindowId,
    },
    /// Nothing was managed for this action / window.
    NotFound,
}

impl StashOutcome {
    /// Short label for logs.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Stashed { .. } => "stashed",
            Self::Revealed { .. } => "revealed",
            Self::Hidden { .. } => "hidden",
            Self::Unstashed { .. } => "unstashed",
            Self::Throttled { .. } => "throttled",
            Self::NotFound => "notFound",
        }
    }
}

/// Result of one hover / focus driven reveal or hide (`docs/04` §11.7).
///
/// `writes` must be applied before `focus` / `unfocused` are acted on: the
/// frames decide whether the window really appeared at its peek edge.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct HoverOutcome {
    /// Frames to write, in order.
    pub writes: Vec<StashWrite>,
    /// Every outcome in order of occurrence (logging/diagnostics).
    pub outcomes: Vec<StashOutcome>,
    /// The window a reveal gives the focus to (`shiftFocusWhenStashed`,
    /// `docs/04` §11.6 step 6); the coordinator applies it when that setting is
    /// on.
    pub focus: Option<WinWindow>,
    /// Windows that were hidden and should hand the focus to another window on
    /// their screen (`docs/04` §11.6 `unfocus`). Windows hidden *because*
    /// another window was revealed are not listed: the revealed window is
    /// about to take the focus.
    pub unfocused: Vec<WinWindow>,
}

impl HoverOutcome {
    /// Whether the step changed anything.
    pub fn is_empty(&self) -> bool {
        self.writes.is_empty()
            && self.outcomes.is_empty()
            && self.focus.is_none()
            && self.unfocused.is_empty()
    }
}

/// Pure inputs of the revealed-frame resolution.
///
/// `revealed_frame` is `WindowFrameResolver.getRevealedFrame` = the padded
/// target frame of the stash action (docs/04 §11.1), i.e. the same computation
/// as [`crate::daemon::apply::compute_padded_target_frame`].
#[derive(Clone, Debug)]
pub struct RevealRequest<'a> {
    /// Window the stash applies to.
    pub window: WindowId,
    /// Current window properties (frame, resizable, fullscreen).
    pub props: ResolvedProps,
    /// Window record (`initial_frame` / `last_action`).
    pub record: ResolvedRecord,
    /// Screen the window is stashed on.
    pub screen_id: ScreenId,
    /// Work area of that screen (`rcWork`, `ResizeContext::bounds`).
    pub screen_bounds: Rect,
    /// Padding configured for that screen (`configured_padding`).
    pub padding: PaddingConfiguration,
    /// The stash action (its anchor selects the stash edge).
    pub action: &'a WindowAction,
    /// `sizeIncrement`.
    pub size_increment: f64,
    /// `previewPadding` (participates in the minimum window size).
    pub preview_padding: f64,
    /// Frame of the main screen (pixels preview path).
    pub main_screen_frame: Rect,
}

/// `WindowFrameResolver.getRevealedFrame`: the padded target frame of a stash
/// action. The action's `fillDefaults()` values (`width`/`height` 80 %,
/// `anchor` topLeft) are applied first, exactly like the source does when the
/// stash action is created (docs/03 §2.2).
pub fn revealed_frame(request: &RevealRequest<'_>) -> Rect {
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
/// Builds a stash entry (`StashedWindowInfo.create`, docs/04 §11.1): the
/// revealed frame is the padded target frame, the stashed frame comes from
/// `getStashedFrame` with `peek_size` (`stashedWindowVisiblePadding`).
pub fn stash_info(
    request: &RevealRequest<'_>,
    restore_frame: Rect,
    peek_size: f64,
) -> StashedWindowInfo {
    let mut action = request.action.clone();
    action.fill_defaults();
    let revealed = revealed_frame(request);
    stashed_window_info(
        request.window,
        request.screen_id,
        action,
        restore_frame,
        revealed,
        request.screen_bounds,
        peek_size,
    )
}

/// On-disk shape of the companion state file.
#[derive(Debug, Default, Serialize, Deserialize)]
struct StashStateFile {
    #[serde(rename = "stashManagerStashed", default)]
    stashed: BTreeMap<String, WindowAction>,
}

/// Reads `stashManagerStashed` from `path`; a missing or unreadable file yields
/// an empty map (a stale runtime state must never block the daemon).
pub fn load_persisted_from(path: &Path) -> PersistedStashes {
    let Ok(text) = std::fs::read_to_string(path) else {
        return PersistedStashes::new();
    };
    let Ok(file) = serde_json::from_str::<StashStateFile>(&text) else {
        tracing::warn!(
            path = %path.display(),
            "stash state is not valid JSON; starting with no stashed windows"
        );
        return PersistedStashes::new();
    };
    file.stashed
        .into_iter()
        .filter_map(|(key, action)| key.trim().parse::<WindowId>().ok().map(|id| (id, action)))
        .collect()
}

/// Writes `stashManagerStashed` to `path` (atomic replace, parent created).
pub fn save_persisted_to(path: &Path, stashed: &PersistedStashes) -> std::io::Result<()> {
    let file = StashStateFile {
        stashed: stashed
            .iter()
            .map(|(id, action)| (id.to_string(), action.clone()))
            .collect(),
    };
    let text = serde_json::to_string_pretty(&file).map_err(std::io::Error::other)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, path)
}

/// In-memory stash state plus its persistence (`loop_core::stash::StashStore`
/// holds the pure rules).
#[derive(Debug, Default)]
pub struct StashManager {
    store: StashStore,
    windows: HashMap<WindowId, WinWindow>,
    persisted: PersistedStashes,
    state_path: Option<PathBuf>,
}

impl StashManager {
    /// Creates an empty manager; `state_path` enables persistence (tests pass
    /// `None`).
    pub fn new(state_path: Option<PathBuf>) -> Self {
        Self {
            state_path,
            ..Self::default()
        }
    }

    /// Path of the companion state file, when persistence is enabled.
    pub fn state_path(&self) -> Option<&Path> {
        self.state_path.as_deref()
    }

    /// Replaces the companion state file path (tests, configuration changes).
    pub fn set_state_path(&mut self, path: Option<PathBuf>) {
        self.state_path = path;
    }

    /// The pure stash store (`docs/04` §11.1).
    pub fn store(&self) -> &StashStore {
        &self.store
    }

    /// Number of managed (stashed) windows.
    pub fn len(&self) -> usize {
        self.store.len()
    }

    /// Whether no window is stashed.
    pub fn is_empty(&self) -> bool {
        self.store.is_empty()
    }

    /// Whether `window` is stashed (revealed or hidden).
    pub fn contains(&self, window: WindowId) -> bool {
        self.store.get(window).is_some()
    }

    /// Whether `window` is currently revealed (shown at its revealed frame).
    pub fn is_revealed(&self, window: WindowId) -> bool {
        self.store.is_revealed(window)
    }

    /// The window handle of a stashed window.
    pub fn window(&self, window: WindowId) -> Option<WinWindow> {
        self.windows.get(&window).copied()
    }

    /// Whether any stashed window is currently revealed.
    pub fn any_revealed(&self) -> bool {
        self.store
            .window_ids()
            .into_iter()
            .any(|id| self.store.is_revealed(id))
    }

    /// Cheap gate before a hover step: `true` when `mouse` is on the peek frame
    /// of a hidden stashed window, or when any stashed window is revealed and
    /// therefore has to be checked on every move (`processMouseMovement` is
    /// debounced by 50 ms in the source; the coordinator instead skips the
    /// step — and the z-order enumeration — while the mouse is nowhere near a
    /// stash).
    pub fn wants_mouse_step(&self, mouse: Point) -> bool {
        self.store.window_ids().into_iter().any(|id| {
            if self.store.is_revealed(id) {
                return true;
            }
            self.store
                .get(id)
                .is_some_and(|info| info.stashed_frame.contains(mouse))
        })
    }
    /// The stash entry of a window.
    pub fn info(&self, window: WindowId) -> Option<&StashedWindowInfo> {
        self.store.get(window)
    }

    /// Managed window ids (sorted, for `minimizeOthers` and diagnostics).
    pub fn window_ids(&self) -> Vec<WindowId> {
        self.store.window_ids()
    }

    /// The persisted `stashManagerStashed` map.
    pub fn persisted(&self) -> &PersistedStashes {
        &self.persisted
    }

    /// `toggleStashedWindow(for:on:)` (docs/04 §11.9): a stashed window with the
    /// same `stashID` on `screen` is revealed when hidden and hidden when
    /// revealed. Returns [`StashOutcome::NotFound`] when no such window is
    /// managed, so the caller can stash the window instead.
    ///
    /// Both directions share the 0.1 s throttle of `shouldThrottle` (docs/04
    /// §11.6); `now_secs` is the daemon monotonic clock in seconds.
    pub fn toggle_stashed(
        &mut self,
        action: &WindowAction,
        screen: ScreenId,
        now_secs: f64,
    ) -> (StashOutcome, Vec<StashWrite>) {
        let Some(info) = self.store.find_stashed(action, screen).cloned() else {
            return (StashOutcome::NotFound, Vec::new());
        };
        let id = info.window;
        if !self.windows.contains_key(&id) {
            return (StashOutcome::NotFound, Vec::new());
        }
        let mut outcome = HoverOutcome::default();
        let primary = if self.store.is_revealed(id) {
            self.hide_window(id, now_secs, true, true, &mut outcome)
        } else {
            self.reveal_window(id, now_secs, &mut outcome)
        };
        (primary, outcome.writes)
    }

    /// `processMouseMovement` (docs/04 §11.7): the hover reveal/hide step for
    /// `mouse` (`now_secs` is the daemon monotonic clock in seconds).
    ///
    /// The stashed windows are visited front-to-back (`z_order` is the z-ordered
    /// window list, `loop_win::list_top_level_windows`; stashed windows missing
    /// from it follow in id order) and:
    ///
    /// * a revealed window is hidden again when the mouse left its revealed
    ///   frame (15 px tolerance) and its stashed frame (`should_hide_for_mouse`);
    /// * the first hidden window whose stashed peek frame contains the mouse is
    ///   revealed — at most one window reveals per step, so overlapping stashes
    ///   reveal the front-most one.
    pub fn on_mouse_moved(
        &mut self,
        mouse: Point,
        now_secs: f64,
        z_order: &[WindowId],
    ) -> HoverOutcome {
        let mut outcome = HoverOutcome::default();
        let mut has_revealed = false;
        for id in self.ordered_window_ids(z_order) {
            let Some(info) = self.store.get(id).cloned() else {
                continue;
            };
            if self.store.is_revealed(id) {
                if loop_core::stash::should_hide_for_mouse(&info, mouse) {
                    let primary = self.hide_window(id, now_secs, true, true, &mut outcome);
                    if matches!(primary, StashOutcome::Hidden { .. }) {
                        outcome.outcomes.push(primary);
                        continue;
                    }
                    // Throttled: it is still revealed.
                    has_revealed = true;
                } else {
                    has_revealed = true;
                }
            } else if !has_revealed && loop_core::stash::is_mouse_over_stashed(&info, mouse) {
                let primary = self.reveal_window(id, now_secs, &mut outcome);
                if !matches!(primary, StashOutcome::NotFound) {
                    outcome.outcomes.push(primary);
                }
                has_revealed = true;
            }
        }
        outcome
    }

    /// `didActivateApplicationNotification` (docs/04 §11.7): a stashed window
    /// that was brought to the front (`foreground` is the activated window's id)
    /// is revealed, and a revealed window loses the reveal when another window
    /// is activated while the mouse is not on its peek frame.
    pub fn on_foreground(
        &mut self,
        foreground: WindowId,
        mouse: Point,
        now_secs: f64,
        z_order: &[WindowId],
    ) -> HoverOutcome {
        let mut outcome = HoverOutcome::default();
        let mut has_revealed = false;
        for id in self.ordered_window_ids(z_order) {
            let Some(info) = self.store.get(id).cloned() else {
                continue;
            };
            if self.store.is_revealed(id) {
                if foreground != id && !loop_core::stash::is_mouse_over_stashed(&info, mouse) {
                    // `hideWindow(w, shouldUnfocus: false)`: the newly activated
                    // window keeps the focus.
                    let primary = self.hide_window(id, now_secs, false, true, &mut outcome);
                    if matches!(primary, StashOutcome::Hidden { .. }) {
                        outcome.outcomes.push(primary);
                        continue;
                    }
                    has_revealed = true;
                } else {
                    has_revealed = true;
                }
            } else if !has_revealed && foreground == id {
                let primary = self.reveal_window(id, now_secs, &mut outcome);
                if matches!(primary, StashOutcome::Revealed { .. }) {
                    outcome.outcomes.push(primary);
                    has_revealed = true;
                }
            }
        }
        outcome
    }

    /// `revealWindow(info)` (docs/04 §11.6) without the frame write.
    ///
    /// Steps 1–7 of the source: the window must still be managed and hidden,
    /// the 0.1 s throttle applies, every other revealed window on the same
    /// screen is hidden again (one revealed window per screen / desktop, step
    /// 4) and the revealed flag is set before the frame write (step 5).
    fn reveal_window(
        &mut self,
        id: WindowId,
        now_secs: f64,
        outcome: &mut HoverOutcome,
    ) -> StashOutcome {
        let Some(info) = self.store.get(id).cloned() else {
            return StashOutcome::NotFound;
        };
        let Some(window) = self.windows.get(&id).copied() else {
            return StashOutcome::NotFound;
        };
        if self.store.is_revealed(id) {
            return StashOutcome::NotFound;
        }
        if self.store.should_throttle(id, now_secs) {
            return StashOutcome::Throttled { window: id };
        }
        // Only one revealed window per screen (docs/04 §11.6 step 4). The
        // other window is hidden without unfocusing: we focus this one next.
        for other in self.store.revealed_on_screen(info.screen_id, id) {
            let Some(other_info) = self.store.get(other).cloned() else {
                continue;
            };
            let Some(other_window) = self.windows.get(&other).copied() else {
                continue;
            };
            self.store.mark_hidden(other);
            outcome.writes.push(StashWrite {
                window: other_window,
                frame: other_info.stashed_frame,
            });
            outcome
                .outcomes
                .push(StashOutcome::Hidden { window: other });
        }
        self.store.mark_revealed(id);
        outcome.writes.push(StashWrite {
            window,
            frame: info.revealed_frame,
        });
        outcome.focus = Some(window);
        StashOutcome::Revealed { window: id }
    }

    /// `hideWindow(info, shouldUnfocus:allowUnrevealed:shouldThrottle:)`
    /// (docs/04 §11.6) without the frame write.
    fn hide_window(
        &mut self,
        id: WindowId,
        now_secs: f64,
        should_unfocus: bool,
        throttle: bool,
        outcome: &mut HoverOutcome,
    ) -> StashOutcome {
        let Some(info) = self.store.get(id).cloned() else {
            return StashOutcome::NotFound;
        };
        let Some(window) = self.windows.get(&id).copied() else {
            return StashOutcome::NotFound;
        };
        if !self.store.is_revealed(id) {
            return StashOutcome::NotFound;
        }
        if throttle && self.store.should_throttle(id, now_secs) {
            return StashOutcome::Throttled { window: id };
        }
        self.store.mark_hidden(id);
        outcome.writes.push(StashWrite {
            window,
            frame: info.stashed_frame,
        });
        if should_unfocus {
            outcome.unfocused.push(window);
        }
        StashOutcome::Hidden { window: id }
    }

    /// The stashed windows in `z_order` (front-to-back), followed by those
    /// missing from that list in id order.
    fn ordered_window_ids(&self, z_order: &[WindowId]) -> Vec<WindowId> {
        let mut ids: Vec<WindowId> = Vec::new();
        for id in z_order {
            if self.store.get(*id).is_some() && !ids.contains(id) {
                ids.push(*id);
            }
        }
        for id in self.store.window_ids() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    /// `StashManager.stash(_:)` (docs/04 §11.4): unstashes overlapping windows
    /// (docs/04 §11.8) and hides `info`'s window at its stash edge.
    pub fn stash(
        &mut self,
        info: StashedWindowInfo,
        window: WinWindow,
    ) -> (StashOutcome, Vec<StashWrite>) {
        let id = info.window;
        let edge = stash_edge_of(&info.action).unwrap_or(StashEdge::Left);
        let action = info.action.clone();
        let frame = info.stashed_frame;
        let mut writes = Vec::new();
        for overlapping in self.store.overlapping_windows_to_unstash(&info) {
            if let Some((_, mut unstashed)) = self.unstash(overlapping, true) {
                writes.append(&mut unstashed);
            }
        }
        self.store.set(info);
        self.store.mark_hidden(id);
        self.windows.insert(id, window);
        self.persisted.insert(id, action);
        self.save();
        writes.push(StashWrite { window, frame });
        (StashOutcome::Stashed { window: id, edge }, writes)
    }

    /// `unstash(windowID, resetFrame:)` (docs/04 §11.5). Returns `None` when the
    /// window is not stashed (the caller falls back to the frame engine).
    pub fn unstash(
        &mut self,
        window: WindowId,
        reset_frame: bool,
    ) -> Option<(StashOutcome, Vec<StashWrite>)> {
        let info = self.store.get(window).cloned()?;
        let handle = self.windows.get(&window).copied();
        self.forget(window);
        let mut writes = Vec::new();
        if reset_frame && let Some(handle) = handle {
            writes.push(StashWrite {
                window: handle,
                frame: info.restore_frame,
            });
        }
        Some((StashOutcome::Unstashed { window }, writes))
    }

    /// `onWindowResized` branch B (docs/04 §11.3): an `unstash` action already
    /// moved the window to the stash position, so the entry is dropped without
    /// a frame write (`unstash(id, resetFrame: false)`).
    pub fn on_window_unstashed(&mut self, window: WindowId) -> bool {
        self.unstash(window, false).is_some()
    }

    /// `onWindowResized` branch D (docs/04 §11.3): the window is stashed and
    /// was resized by another action (`willGrow` / `willShrink` /
    /// `willAdjustSize`), so its entry is recomputed.
    ///
    /// `updated` is built by the caller with [`stash_info`] from the window's
    /// new frame, its current screen and `stashedWindowVisiblePadding`. The
    /// entry is only replaced while the window is still managed (the source's
    /// `guard store.stashed[id] == info`), and the window is marked revealed
    /// when it ended up fully inside `screen_frame`: the action rewrote its
    /// frame without a reveal transition, so the flag has to be padded back in.
    ///
    /// Returns the stored entry, or `None` when the window is no longer
    /// stashed.
    pub fn on_window_resized(
        &mut self,
        updated: StashedWindowInfo,
        current_frame: Rect,
        screen_frame: Rect,
    ) -> Option<StashedWindowInfo> {
        let id = updated.window;
        self.store.get(id)?;
        self.store.set(updated.clone());
        if !self.store.is_revealed(id) && screen_frame.contains_rect(current_frame) {
            self.store.mark_revealed(id);
        }
        Some(updated)
    }

    /// `onConfigurationChanged` (docs/04 §11.9): stores the recomputed entry of
    /// a stashed window after `stashedWindowVisiblePadding` changed.
    ///
    /// Returns the frame the caller has to write when the window is currently
    /// hidden (it has to move to its new peek edge without an animation);
    /// `None` when the window is not stashed or is revealed, in which case its
    /// frame is already the new one.
    pub fn on_configuration_changed(&mut self, updated: StashedWindowInfo) -> Option<StashWrite> {
        let id = updated.window;
        self.store.get(id)?;
        let window = *self.windows.get(&id)?;
        let hidden = !self.store.is_revealed(id);
        let frame = updated.stashed_frame;
        self.store.set(updated);
        hidden.then_some(StashWrite { window, frame })
    }

    /// `unmanage(windowID)` (docs/04 §11.2): forget a window (destroyed,
    /// minimised, or used by another action). Returns `true` when the manager
    /// changed.
    pub fn unmanage(&mut self, window: WindowId) -> bool {
        let changed = self.store.get(window).is_some()
            || self.windows.contains_key(&window)
            || self.persisted.contains_key(&window);
        if changed {
            self.forget(window);
        }
        changed
    }

    /// `restoreAllStashedWindows()` (docs/04 §11.5): every stashed window gets
    /// its recorded restore frame back and leaves the stash (daemon exit).
    pub fn restore_all(&mut self) -> Vec<StashWrite> {
        let mut writes = Vec::new();
        for id in self.store.window_ids() {
            if let Some((_, mut unstashed)) = self.unstash(id, true) {
                writes.append(&mut unstashed);
            }
        }
        self.store = StashStore::new();
        self.windows.clear();
        self.persisted.clear();
        self.save();
        writes
    }

    /// Reads the companion state file and returns its entries so the caller can
    /// rebuild them (`StashedWindowStore.restore`, docs/04 §11.9 `start`).
    pub fn load_persisted(&mut self) -> Vec<(WindowId, WindowAction)> {
        let Some(path) = self.state_path.clone() else {
            return Vec::new();
        };
        self.persisted = load_persisted_from(&path);
        self.persisted
            .iter()
            .map(|(id, action)| (*id, action.clone()))
            .collect()
    }

    /// Re-registers the stash entries of a startup restore: the store is
    /// rebuilt from `entries` and every window is hidden at its stash edge
    /// again. Entries whose window is gone are dropped from the persisted map.
    pub fn restore_entries(
        &mut self,
        entries: Vec<(StashedWindowInfo, WinWindow)>,
    ) -> Vec<StashWrite> {
        let keep: Vec<WindowId> = entries.iter().map(|(info, _)| info.window).collect();
        self.store = StashStore::new();
        self.windows.clear();
        self.persisted.retain(|id, _| keep.contains(id));
        let mut writes = Vec::new();
        for (info, window) in entries {
            let (_, mut stashed) = self.stash(info, window);
            writes.append(&mut stashed);
        }
        self.save();
        writes
    }

    /// Removes every trace of `window` and persists the change.
    fn forget(&mut self, window: WindowId) {
        self.store.unmanage(window);
        self.windows.remove(&window);
        self.persisted.remove(&window);
        self.save();
    }

    /// Persists the `stashManagerStashed` map; failures are logged, never fatal.
    fn save(&self) {
        let Some(path) = &self.state_path else {
            return;
        };
        if let Err(error) = save_persisted_to(path, &self.persisted) {
            tracing::warn!(
                path = %path.display(),
                "failed to persist the stashed windows: {error}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::action::CustomWindowActionAnchor;
    use loop_core::direction::WindowDirection;

    const SCREEN: ScreenId = 1;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn work_area() -> Rect {
        rect(0.0, 0.0, 1920.0, 1040.0)
    }

    /// SAFETY: tests never hand these handles to Win32; the value only has to
    /// be distinct per logical window.
    #[allow(clippy::missing_transmute_annotations)]
    fn fake_window(id: u64) -> WinWindow {
        // SAFETY: `WinWindow` wraps one pointer-sized `HWND`.
        WinWindow::new(unsafe { std::mem::transmute::<usize, _>(id as usize) })
    }

    fn stash_action(anchor: CustomWindowActionAnchor) -> WindowAction {
        let mut action = WindowAction::new(WindowDirection::Stash);
        action.anchor = Some(anchor);
        action
    }

    fn props(frame: Rect) -> ResolvedProps {
        ResolvedProps {
            frame,
            is_resizable: true,
            is_fullscreen: false,
        }
    }

    fn request<'a>(action: &'a WindowAction, frame: Rect) -> RevealRequest<'a> {
        RevealRequest {
            window: 10,
            props: props(frame),
            record: ResolvedRecord::default(),
            screen_id: SCREEN,
            screen_bounds: work_area(),
            padding: PaddingConfiguration::ZERO,
            action,
            size_increment: 20.0,
            preview_padding: 10.0,
            main_screen_frame: work_area(),
        }
    }

    /// A 80 % x 80 % action anchored right on a 1920x1040 work area:
    /// revealed = (384, 104, 1536, 832); stashed = x 1900 (20 px peek).
    fn right_action_info() -> StashedWindowInfo {
        let action = stash_action(CustomWindowActionAnchor::Right);
        let request = request(&action, rect(100.0, 100.0, 800.0, 600.0));
        stash_info(&request, rect(100.0, 100.0, 800.0, 600.0), 20.0)
    }

    #[test]
    fn revealed_frame_uses_the_stash_anchor_and_size() {
        let action = stash_action(CustomWindowActionAnchor::Right);
        let revealed = revealed_frame(&request(&action, rect(100.0, 100.0, 800.0, 600.0)));
        assert_eq!(revealed, rect(384.0, 104.0, 1536.0, 832.0));

        let left = stash_action(CustomWindowActionAnchor::Left);
        assert_eq!(
            revealed_frame(&request(&left, rect(100.0, 100.0, 800.0, 600.0))),
            rect(0.0, 104.0, 1536.0, 832.0)
        );

        let bottom = stash_action(CustomWindowActionAnchor::Bottom);
        assert_eq!(
            revealed_frame(&request(&bottom, rect(100.0, 100.0, 800.0, 600.0))),
            rect(192.0, 208.0, 1536.0, 832.0)
        );
    }

    #[test]
    fn revealed_frame_respects_padding() {
        let action = stash_action(CustomWindowActionAnchor::Right);
        let mut request = request(&action, rect(100.0, 100.0, 800.0, 600.0));
        request.padding = PaddingConfiguration {
            window: 0.0,
            external_bar: 0.0,
            top: 12.0,
            bottom: 12.0,
            left: 12.0,
            right: 12.0,
            configure_screen_padding: false,
        };
        // padded bounds = (12, 12, 1896, 1016); 80 % = 1516.8 x 812.8, anchored right.
        let revealed = revealed_frame(&request);
        assert!((revealed.origin.x - (12.0 + 1896.0 - 1516.8)).abs() < 1e-6);
        assert!((revealed.origin.y - (12.0 + (1016.0 - 812.8) / 2.0)).abs() < 1e-6);
        assert!((revealed.size.width - 1516.8).abs() < 1e-9);
        assert!((revealed.size.height - 812.8).abs() < 1e-9);
    }

    #[test]
    fn stash_info_keeps_a_20px_peek_at_the_right_edge() {
        let info = right_action_info();
        assert_eq!(info.window, 10);
        assert_eq!(info.screen_id, SCREEN);
        assert_eq!(info.restore_frame, rect(100.0, 100.0, 800.0, 600.0));
        assert_eq!(info.revealed_frame, rect(384.0, 104.0, 1536.0, 832.0));
        // Peek edge: 20 px visible at the right border of the screen.
        assert_eq!(info.stashed_frame, rect(1900.0, 104.0, 1536.0, 832.0));
        // Left edge: peek at the left border; bottom edge: peek above the taskbar.
        let left = stash_info(
            &request(
                &stash_action(CustomWindowActionAnchor::Left),
                rect(0.0, 0.0, 800.0, 600.0),
            ),
            rect(0.0, 0.0, 800.0, 600.0),
            20.0,
        );
        assert_eq!(left.stashed_frame.origin.x, -1536.0 + 20.0);
        let bottom = stash_info(
            &request(
                &stash_action(CustomWindowActionAnchor::Bottom),
                rect(0.0, 0.0, 800.0, 600.0),
            ),
            rect(0.0, 0.0, 800.0, 600.0),
            20.0,
        );
        assert_eq!(bottom.stashed_frame.origin.y, 1040.0 - 20.0);
    }

    #[test]
    fn stash_hides_the_window_and_toggle_reveals_and_hides_again() {
        let mut manager = StashManager::new(None);
        let action = stash_action(CustomWindowActionAnchor::Right);
        let info = stash_info(
            &request(&action, rect(100.0, 100.0, 800.0, 600.0)),
            rect(100.0, 100.0, 800.0, 600.0),
            20.0,
        );
        let window = fake_window(10);

        let (outcome, writes) = manager.stash(info.clone(), window);
        assert_eq!(
            outcome,
            StashOutcome::Stashed {
                window: 10,
                edge: StashEdge::Right
            }
        );
        assert_eq!(
            writes,
            vec![StashWrite {
                window,
                frame: info.stashed_frame
            }]
        );
        assert_eq!(manager.len(), 1);
        assert!(!manager.is_revealed(10));

        // First re-trigger reveals the window (`stash` itself does not use the
        // throttle, docs/04 §11.4).
        let (outcome, writes) = manager.toggle_stashed(&action, SCREEN, 0.05);
        assert_eq!(outcome, StashOutcome::Revealed { window: 10 });
        assert_eq!(
            writes,
            vec![StashWrite {
                window,
                frame: info.revealed_frame
            }]
        );
        assert!(manager.is_revealed(10));

        // A second trigger inside the 0.1 s throttle window is skipped.
        let (throttled, writes) = manager.toggle_stashed(&action, SCREEN, 0.1);
        assert_eq!(throttled, StashOutcome::Throttled { window: 10 });
        assert!(writes.is_empty());
        assert!(manager.is_revealed(10));

        // After the throttle window the window is hidden again.
        let (outcome, writes) = manager.toggle_stashed(&action, SCREEN, 1.0);
        assert_eq!(outcome, StashOutcome::Hidden { window: 10 });
        assert_eq!(
            writes,
            vec![StashWrite {
                window,
                frame: info.stashed_frame
            }]
        );
        assert!(!manager.is_revealed(10));

        // A fourth trigger reveals it again.
        let (outcome, _) = manager.toggle_stashed(&action, SCREEN, 2.0);
        assert_eq!(outcome, StashOutcome::Revealed { window: 10 });
        assert!(manager.is_revealed(10));

        // Another action never matches the stashed window.
        let other = stash_action(CustomWindowActionAnchor::Right);
        let (outcome, writes) = manager.toggle_stashed(&other, SCREEN, 3.0);
        assert_eq!(outcome, StashOutcome::NotFound);
        assert!(writes.is_empty());
        // Same stash action on another screen does not match either.
        let (outcome, _) = manager.toggle_stashed(&action, 2, 3.0);
        assert_eq!(outcome, StashOutcome::NotFound);
    }

    #[test]
    fn revealing_one_window_hides_the_other_revealed_window() {
        let mut manager = StashManager::new(None);
        let action_a = stash_action(CustomWindowActionAnchor::Right);
        let action_b = stash_action(CustomWindowActionAnchor::Right);
        // Two different stash actions (different `stashID`) whose y ranges are
        // more than 100 px apart, so they do not unstash each other (docs/04 §11.8).
        let info_a = StashedWindowInfo {
            window: 10,
            screen_id: SCREEN,
            action: action_a.clone(),
            restore_frame: rect(0.0, 0.0, 400.0, 300.0),
            revealed_frame: rect(384.0, 104.0, 1536.0, 832.0),
            stashed_frame: rect(1900.0, 104.0, 1536.0, 832.0),
        };
        let info_b = StashedWindowInfo {
            window: 11,
            screen_id: SCREEN,
            action: action_b.clone(),
            restore_frame: rect(0.0, 0.0, 400.0, 300.0),
            revealed_frame: rect(384.0, 1000.0, 1536.0, 40.0),
            stashed_frame: rect(1900.0, 1000.0, 1536.0, 40.0),
        };
        manager.stash(info_a.clone(), fake_window(10));
        let (_, writes) = manager.stash(info_b.clone(), fake_window(11));
        assert_eq!(writes.len(), 1, "the two stashes must not overlap");
        assert_eq!(manager.len(), 2);

        let (outcome, writes) = manager.toggle_stashed(&action_a, SCREEN, 1.0);
        assert_eq!(outcome, StashOutcome::Revealed { window: 10 });
        assert_eq!(writes.len(), 1);
        assert!(manager.is_revealed(10));

        // Revealing the second window hides the first one again.
        let (outcome, writes) = manager.toggle_stashed(&action_b, SCREEN, 2.0);
        assert_eq!(outcome, StashOutcome::Revealed { window: 11 });
        assert_eq!(writes.len(), 2);
        assert_eq!(
            writes[0],
            StashWrite {
                window: fake_window(10),
                frame: info_a.stashed_frame
            }
        );
        assert_eq!(
            writes[1],
            StashWrite {
                window: fake_window(11),
                frame: info_b.revealed_frame
            }
        );
        assert!(!manager.is_revealed(10));
        assert!(manager.is_revealed(11));
    }
    #[test]
    fn overlapping_windows_are_unstashed_with_their_restore_frame() {
        let mut manager = StashManager::new(None);
        let first = right_action_info();
        let window_a = fake_window(10);
        manager.stash(first.clone(), window_a);
        // A second window on the same edge overlaps the first one.
        let second = StashedWindowInfo {
            window: 11,
            restore_frame: rect(50.0, 50.0, 400.0, 300.0),
            ..first.clone()
        };
        let (outcome, writes) = manager.stash(second.clone(), fake_window(11));
        assert!(matches!(outcome, StashOutcome::Stashed { window: 11, .. }));
        assert_eq!(writes.len(), 2);
        assert_eq!(
            writes[0],
            StashWrite {
                window: window_a,
                frame: first.restore_frame
            }
        );
        assert_eq!(writes[1].window, fake_window(11));
        assert!(!manager.contains(10));
        assert!(manager.contains(11));
    }

    #[test]
    fn restore_all_restores_every_window_and_clears_the_store() {
        let mut manager = StashManager::new(None);
        let info = right_action_info();
        let window = fake_window(10);
        manager.stash(info.clone(), window);
        let writes = manager.restore_all();
        assert_eq!(
            writes,
            vec![StashWrite {
                window,
                frame: info.restore_frame
            }]
        );
        assert!(manager.is_empty());
        assert!(manager.window_ids().is_empty());
    }

    #[test]
    fn unstash_and_unmanage_report_whether_anything_changed() {
        let mut manager = StashManager::new(None);
        assert!(manager.unstash(10, true).is_none());
        assert!(!manager.unmanage(10));
        let info = right_action_info();
        manager.stash(info.clone(), fake_window(10));
        assert_eq!(manager.window_ids(), vec![10]);
        let (outcome, writes) = manager
            .unstash(10, false)
            .unwrap_or_else(|| panic!("managed"));
        assert_eq!(outcome, StashOutcome::Unstashed { window: 10 });
        assert!(writes.is_empty());
        assert!(manager.is_empty());
        manager.stash(info, fake_window(10));
        assert!(manager.unmanage(10));
        assert!(manager.is_empty());
        assert!(!manager.unmanage(10));
    }

    #[test]
    fn persisted_map_round_trips_through_the_companion_file() {
        let dir = temp_dir("round-trip");
        let path = dir.join(STASH_STATE_FILE);
        let mut manager = StashManager::new(Some(path.clone()));
        let info = right_action_info();
        manager.stash(info, fake_window(10));
        assert!(path.exists());

        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(text.contains(STASH_STATE_KEY));
        let loaded = load_persisted_from(&path);
        assert_eq!(loaded.len(), 1);
        let (id, stored_action) = loaded.iter().next().unwrap_or_else(|| panic!("entry"));
        assert_eq!(*id, 10);
        assert_eq!(stored_action.direction, WindowDirection::Stash);
        assert_eq!(stored_action.anchor, Some(CustomWindowActionAnchor::Right));

        // `load_persisted` returns the raw entries for the startup restore.
        let mut fresh = StashManager::new(Some(path.clone()));
        let pending = fresh.load_persisted();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].0, 10);

        // Restoring re-stashes the window and drops entries that are gone.
        let restored_action = pending[0].1.clone();
        let mut restored_request = request(&restored_action, rect(0.0, 0.0, 400.0, 300.0));
        restored_request.window = 10;
        let restored_info = stash_info(&restored_request, rect(0.0, 0.0, 400.0, 300.0), 20.0);
        let writes = fresh.restore_entries(vec![(restored_info.clone(), fake_window(10))]);
        assert_eq!(
            writes,
            vec![StashWrite {
                window: fake_window(10),
                frame: restored_info.stashed_frame
            }]
        );
        assert_eq!(fresh.window_ids(), vec![10]);
        assert_eq!(fresh.persisted().len(), 1);

        // A window that no longer exists is dropped from the persisted map.
        let writes = fresh.restore_entries(Vec::new());
        assert!(writes.is_empty());
        assert!(fresh.is_empty());
        assert!(fresh.persisted().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two stashed windows on the same screen whose reveals/peeks do not
    /// overlap (window 10 at y 104..936, window 11 at y 1000..1040).
    fn two_stashes() -> (StashManager, StashedWindowInfo, StashedWindowInfo) {
        let mut manager = StashManager::new(None);
        let action_a = stash_action(CustomWindowActionAnchor::Right);
        let action_b = stash_action(CustomWindowActionAnchor::Right);
        let info_a = StashedWindowInfo {
            window: 10,
            screen_id: SCREEN,
            action: action_a,
            restore_frame: rect(0.0, 0.0, 400.0, 300.0),
            revealed_frame: rect(384.0, 104.0, 1536.0, 832.0),
            stashed_frame: rect(1900.0, 104.0, 1536.0, 832.0),
        };
        let info_b = StashedWindowInfo {
            window: 11,
            screen_id: SCREEN,
            action: action_b,
            restore_frame: rect(0.0, 0.0, 400.0, 300.0),
            revealed_frame: rect(384.0, 1000.0, 1536.0, 40.0),
            stashed_frame: rect(1900.0, 1000.0, 1536.0, 40.0),
        };
        manager.stash(info_a.clone(), fake_window(10));
        let (_, writes) = manager.stash(info_b.clone(), fake_window(11));
        assert_eq!(writes.len(), 1, "the two stashes must not overlap");
        (manager, info_a, info_b)
    }

    #[test]
    fn hovering_the_peek_edge_reveals_and_leaving_hides_it_again() {
        let (mut manager, info, _) = two_stashes();
        // The mouse rests on the 20 px peek of the first window.
        let outcome = manager.on_mouse_moved(Point::new(1905.0, 500.0), 1.0, &[]);
        assert_eq!(
            outcome.outcomes,
            vec![StashOutcome::Revealed { window: 10 }]
        );
        assert_eq!(
            outcome.writes,
            vec![StashWrite {
                window: fake_window(10),
                frame: info.revealed_frame
            }]
        );
        // `shiftFocusWhenStashed` focuses the revealed window (docs/04 §11.6
        // step 6); nothing is unfocused.
        assert_eq!(outcome.focus, Some(fake_window(10)));
        assert!(outcome.unfocused.is_empty());
        assert!(manager.is_revealed(10));

        // A move inside the revealed frame keeps the window open.
        let outcome = manager.on_mouse_moved(Point::new(600.0, 400.0), 2.0, &[]);
        assert!(outcome.is_empty(), "{outcome:?}");
        assert!(manager.is_revealed(10));

        // Leaving the revealed frame (and its 15 px tolerance) hides it again.
        let outcome = manager.on_mouse_moved(Point::new(100.0, 500.0), 3.0, &[]);
        assert_eq!(outcome.outcomes, vec![StashOutcome::Hidden { window: 10 }]);
        assert_eq!(
            outcome.writes,
            vec![StashWrite {
                window: fake_window(10),
                frame: info.stashed_frame
            }]
        );
        // `hideWindow(shouldUnfocus: true)` → the coordinator hands the focus
        // to another window of the screen.
        assert_eq!(outcome.unfocused, vec![fake_window(10)]);
        assert!(outcome.focus.is_none());
        assert!(!manager.is_revealed(10));

        // The 15 px tolerance around the revealed frame still keeps it open.
        manager.on_mouse_moved(Point::new(1905.0, 500.0), 4.0, &[]);
        assert!(manager.is_revealed(10));
        let outcome = manager.on_mouse_moved(Point::new(370.0, 500.0), 5.0, &[]);
        assert!(
            outcome.is_empty(),
            "370 is inside revealed.min_x - 15: {outcome:?}"
        );
        assert!(manager.is_revealed(10));
    }

    #[test]
    fn hover_shares_the_throttle_and_reveals_one_window_at_a_time() {
        let (mut manager, info_a, info_b) = two_stashes();
        // Hover the peek of window 10: revealed.
        manager.on_mouse_moved(Point::new(1905.0, 500.0), 1.0, &[]);
        assert!(manager.is_revealed(10));

        // 50 ms later the hide is skipped by the 0.1 s throttle.
        let outcome = manager.on_mouse_moved(Point::new(100.0, 500.0), 1.05, &[]);
        assert!(outcome.is_empty(), "{outcome:?}");
        assert!(manager.is_revealed(10));

        // Hovering the peek of window 11 hides window 10 and reveals window 11:
        // still one revealed window on the screen.
        let outcome = manager.on_mouse_moved(Point::new(1905.0, 1020.0), 2.0, &[]);
        assert_eq!(
            outcome.outcomes,
            vec![
                StashOutcome::Hidden { window: 10 },
                StashOutcome::Revealed { window: 11 }
            ]
        );
        assert_eq!(
            outcome.writes,
            vec![
                StashWrite {
                    window: fake_window(10),
                    frame: info_a.stashed_frame
                },
                StashWrite {
                    window: fake_window(11),
                    frame: info_b.revealed_frame
                }
            ]
        );
        assert_eq!(outcome.focus, Some(fake_window(11)));
        // Window 10 was hidden because the mouse left it (`shouldUnfocus:
        // true`), so it hands the focus over; window 11 takes it right after.
        assert_eq!(outcome.unfocused, vec![fake_window(10)]);
        assert!(!manager.is_revealed(10));
        assert!(manager.is_revealed(11));
    }

    #[test]
    fn hovering_overlapping_peeks_reveals_the_front_most_window() {
        let mut manager = StashManager::new(None);
        let info_a = right_action_info();
        // The second window peeks exactly where the first one does.
        let info_b = StashedWindowInfo {
            window: 11,
            ..info_a.clone()
        };
        // `stash` unstashes overlapping windows, so put both in by hand.
        manager.store.set(info_a.clone());
        manager.store.mark_hidden(10);
        manager.windows.insert(10, fake_window(10));
        manager.store.set(info_b.clone());
        manager.store.mark_hidden(11);
        manager.windows.insert(11, fake_window(11));

        // The z-order decides which one reveals (11 is in front).
        let outcome = manager.on_mouse_moved(Point::new(1905.0, 500.0), 1.0, &[11, 10]);
        assert_eq!(
            outcome.outcomes,
            vec![StashOutcome::Revealed { window: 11 }]
        );
        assert_eq!(
            outcome.writes,
            vec![StashWrite {
                window: fake_window(11),
                frame: info_b.revealed_frame
            }]
        );
        assert!(manager.is_revealed(11));
        assert!(!manager.is_revealed(10));
    }

    #[test]
    fn activating_a_stashed_window_reveals_it() {
        let (mut manager, info, _) = two_stashes();
        // Alt-tab / taskbar activation of the stashed window (10).
        let outcome = manager.on_foreground(10, Point::new(100.0, 500.0), 1.0, &[]);
        assert_eq!(
            outcome.outcomes,
            vec![StashOutcome::Revealed { window: 10 }]
        );
        assert_eq!(
            outcome.writes,
            vec![StashWrite {
                window: fake_window(10),
                frame: info.revealed_frame
            }]
        );
        assert_eq!(outcome.focus, Some(fake_window(10)));
        assert!(manager.is_revealed(10));

        // Another window is activated while the mouse is not on the peek:
        // the reveal ends, but the newly activated window keeps the focus
        // (`hideWindow(shouldUnfocus: false)`).
        let outcome = manager.on_foreground(99, Point::new(100.0, 500.0), 2.0, &[]);
        assert_eq!(outcome.outcomes, vec![StashOutcome::Hidden { window: 10 }]);
        assert!(outcome.unfocused.is_empty());
        assert!(outcome.focus.is_none());
        assert!(!manager.is_revealed(10));

        // With the mouse resting on the peek frame the reveal survives a
        // foreground change.
        manager.on_foreground(10, Point::new(1905.0, 500.0), 3.0, &[]);
        assert!(manager.is_revealed(10));
        let outcome = manager.on_foreground(99, Point::new(1905.0, 500.0), 4.0, &[]);
        assert!(outcome.is_empty(), "{outcome:?}");
        assert!(manager.is_revealed(10));
    }

    #[test]
    fn on_window_resized_branch_d_updates_the_frames() {
        let mut manager = StashManager::new(None);
        let info = right_action_info();
        manager.stash(info.clone(), fake_window(10));
        let screen_frame = rect(0.0, 0.0, 1920.0, 1080.0);

        // A window that is not stashed is ignored.
        let unknown = StashedWindowInfo {
            window: 42,
            ..info.clone()
        };
        assert!(
            manager
                .on_window_resized(unknown, rect(0.0, 0.0, 100.0, 100.0), screen_frame)
                .is_none()
        );

        // The window was resized by another action: the entry is recomputed
        // and the window ended up inside the screen → revealed.
        let updated = StashedWindowInfo {
            revealed_frame: rect(0.0, 104.0, 1920.0, 832.0),
            stashed_frame: rect(1900.0, 104.0, 1920.0, 832.0),
            ..info.clone()
        };
        let stored = manager
            .on_window_resized(
                updated.clone(),
                rect(0.0, 104.0, 1920.0, 832.0),
                screen_frame,
            )
            .unwrap_or_else(|| panic!("stored entry"));
        assert_eq!(stored, updated);
        assert_eq!(manager.info(10).cloned(), Some(updated));
        assert!(manager.is_revealed(10));

        // A frame sticking out of the screen leaves the revealed flag alone.
        let mut other = StashManager::new(None);
        other.stash(info.clone(), fake_window(10));
        let updated = StashedWindowInfo {
            revealed_frame: rect(1500.0, 100.0, 800.0, 600.0),
            ..info.clone()
        };
        other
            .on_window_resized(updated, rect(1500.0, 100.0, 800.0, 600.0), screen_frame)
            .unwrap_or_else(|| panic!("stored entry"));
        assert!(!other.is_revealed(10));
    }

    #[test]
    fn on_window_resized_branch_b_drops_the_entry_without_a_frame_write() {
        let (mut manager, _, _) = two_stashes();
        assert!(manager.contains(10));
        assert!(manager.on_window_unstashed(10));
        assert!(!manager.contains(10));
        assert!(manager.contains(11), "only the unstashed window leaves");
        assert!(!manager.on_window_unstashed(10));
    }

    #[test]
    fn peek_size_change_recomputes_the_stashed_frames() {
        let mut manager = StashManager::new(None);
        let info = right_action_info();
        let window = fake_window(10);
        manager.stash(info.clone(), window);

        // `stashedWindowVisiblePadding` grows from 20 px to 40 px: only the
        // stashed frame moves (docs/04 §11.1 `updatingStashedFrame`).
        let updated = info.with_updated_peek(work_area(), 40.0);
        assert_ne!(updated.stashed_frame, info.stashed_frame);
        assert_eq!(updated.revealed_frame, info.revealed_frame);
        let write = manager
            .on_configuration_changed(updated.clone())
            .unwrap_or_else(|| panic!("hidden window must move to its new peek edge"));
        assert_eq!(
            write,
            StashWrite {
                window,
                frame: updated.stashed_frame
            }
        );
        assert_eq!(manager.info(10).cloned(), Some(updated.clone()));
        // A revealed window is already at its revealed frame: nothing to write.
        let revealed = manager.on_mouse_moved(Point::new(1905.0, 500.0), 1.0, &[]);
        assert_eq!(
            revealed.outcomes,
            vec![StashOutcome::Revealed { window: 10 }]
        );
        assert!(manager.on_configuration_changed(updated).is_none());
        // A window that is not stashed is ignored.
        assert!(
            manager
                .on_configuration_changed(StashedWindowInfo {
                    window: 42,
                    ..info.clone()
                })
                .is_none()
        );
    }

    #[test]
    fn the_mouse_step_is_skipped_away_from_every_stash() {
        let (mut manager, info, _) = two_stashes();
        // Nowhere near a peek frame and nothing revealed: skip the step.
        assert!(!manager.wants_mouse_step(Point::new(960.0, 500.0)));
        assert!(!manager.any_revealed());
        // On the 20 px peek of window 10: run it.
        assert!(manager.wants_mouse_step(Point::new(1905.0, 500.0)));
        // While a window is revealed every move is checked (it has to close
        // again when the mouse leaves).
        manager.on_mouse_moved(Point::new(1905.0, 500.0), 1.0, &[]);
        assert!(manager.any_revealed());
        assert!(manager.wants_mouse_step(Point::new(960.0, 500.0)));
        assert_eq!(manager.window(10), Some(fake_window(10)));
        assert_eq!(manager.window(99), None);
        let _ = info;
    }

    /// A unique directory under the workspace target directory (the test sandbox
    /// may block writes elsewhere).
    fn temp_dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "loop-app-stash-{name}-{}-{nanos}",
                std::process::id()
            ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn invalid_persisted_state_is_ignored() {
        let dir = temp_dir("invalid");
        let path = dir.join(STASH_STATE_FILE);
        std::fs::write(&path, "not json").unwrap_or_default();
        assert!(load_persisted_from(&path).is_empty());
        assert!(load_persisted_from(&dir.join("missing.json")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
