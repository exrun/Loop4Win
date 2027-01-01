#![allow(dead_code)]

//! Daemon module layout for Loop4Win (batch B3).
//!
//! Threads:
//! - coordinator thread (main daemon thread) owns all mutable state
//! - hook thread (`loop-win::hooks`)
//! - winevent thread (`loop-win::winevent`)
//! - overlay thread (`loop-win::overlay`)
//! - IPC server (named pipe `\\.\pipe\loop4win`)
//! - config watcher (500 ms poll)
//!
//! Only the coordinator thread mutates state; other threads send `DaemonMsg`.

pub mod actions;
pub mod animation;
pub mod apply;
pub mod coordinator;
pub mod gestures;
pub mod input;
pub mod ipc;
pub mod overlay_bridge;
pub mod raw_input;
pub mod runner;
pub mod snap;
pub mod stash;
pub mod ux_notify;

use std::time::Instant;

use loop_core::config::Settings;
use loop_core::geom::Point;
use loop_core::keycode::KeyCode;
use loop_win::WinEvent;
use loop_win::hooks::MouseButton;
use loop_win::tray::TrayMenuEvent;

/// Where a loop session was opened from (drives `hideOnNoSelection`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TriggerSource {
    Keybind,
    Mouse,
    MiddleClick,
    Gesture,
}

impl TriggerSource {
    /// `hideOnNoSelection` for this trigger (`docs/05` §12 裁决 5): keybinds use
    /// `hideOnNoSelectionForKeybinds` (default `false`), gestures use
    /// `hideOnNoSelectionForGestures` (default `true`), mouse and middle click
    /// follow the keybind value.
    pub fn hide_on_no_selection(self, settings: &Settings) -> bool {
        match self {
            Self::Gesture => settings.hide_on_no_selection_for_gestures,
            Self::Keybind | Self::Mouse | Self::MiddleClick => {
                settings.hide_on_no_selection_for_keybinds
            }
        }
    }
}

/// Messages delivered to the coordinator thread.
pub enum DaemonMsg {
    /// Keyboard event from the low-level hook (never blocks the hook callback).
    Key {
        down: bool,
        vk: u16,
        scan: u16,
        extended: bool,
        injected: bool,
        repeat: bool,
    },
    /// Mouse move from the low-level hook.
    MouseMove { pt: Point, injected: bool },
    /// Mouse button event from the low-level hook.
    MouseButton {
        down: bool,
        button: MouseButton,
        pt: Point,
        injected: bool,
    },
    /// Window event from `SetWinEventHook`.
    WinEvent(WinEvent),
    /// `settings.json` changed on disk (config watcher).
    ConfigReloaded,
    /// Automation request on the named pipe; reply is written back to the client.
    Ipc {
        request: String,
        reply: std::sync::mpsc::SyncSender<String>,
    },
    /// Tray menu selection.
    TrayMenu(TrayMenuEvent),
    /// Deferred message (never sleep in the coordinator thread).
    Delayed { at: Instant, msg: Box<DaemonMsg> },
    /// An input timer elapsed (`input::InputState::next_deadline`:
    /// `triggerDelay`, `triggerKeyTimeout`, double click, middle-click delay).
    /// The coordinator calls `input::InputState::on_timer` with the current
    /// input clock.
    InputTimer,
    /// One frame of a running `animateWindowResizes` tween (`M6-2`); the
    /// coordinator calls `animation::ResizeAnimator::step` and schedules the
    /// next tick with `DaemonMsg::Delayed` (never sleeps).
    AnimationTick,
    /// One decoded touchpad frame (`M6-1`, `docs/05` §5.11); the coordinator
    /// feeds it to `gestures::GestureSession`.
    Gesture(crate::daemon::gestures::TouchFrame),
    /// Startup update check (`M6-3`): scheduled once per daemon start,
    /// `UPDATE_CHECK_DELAY` after the startup setup finished.
    UpdateCheck,
    /// Result of the background startup update flow (`crate::update_flow`).
    UpdateFlowFinished(crate::update_flow::UpdateFlowEvent),
    /// Hook-thread watchdog tick (heartbeat unchanged for too long → restart hooks).
    Watchdog,
    /// Restart the hook thread (watchdog).
    RestartHooks,
    /// Request coordinator shutdown.
    Quit,
}

impl DaemonMsg {
    /// Helper to queue a delayed message on the daemon channel.
    pub fn delayed(tx: &std::sync::mpsc::Sender<DaemonMsg>, at: Instant, msg: DaemonMsg) {
        let _ = tx.send(DaemonMsg::Delayed {
            at,
            msg: Box::new(msg),
        });
    }
}

/// Placeholder for the key type used by input matching (owned by lane L2).
pub type TriggerKey = KeyCode;
