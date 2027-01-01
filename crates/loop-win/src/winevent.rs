//! WinEvent hooks (`SetWinEventHook`) for window destroy / foreground / move-size events.
//!
//! Spec: `docs/02-architecture.md` §7.4, `docs/07-implementation-plan.md` M2-8.
//!
//! # Threading model
//!
//! * **Hook thread** (`loop-winevent-hook`): installs the four out-of-context hooks and
//!   runs its own `GetMessageW` pump (required for `WINEVENT_OUTOFCONTEXT` delivery). The
//!   `WinEventProc` callback only maps `(event, hwnd)` to [`WinEvent`] and `try_send`s it
//!   into a bounded channel (capacity [`CHANNEL_CAPACITY`]); it never blocks.
//! * **Handler thread** (`loop-winevent-handler`): drains the channel and calls the
//!   user-supplied handler.
//!
//! The hooks are installed with `WINEVENT_OUTOFCONTEXT` only (no `WINEVENT_SKIPOWNPROCESS`)
//! so the daemon also observes destruction of its own windows; consumers filter their own
//! windows (`loop_win::win::WinWindow::is_own_window`).
//!
//! # `windows` crate feature note
//!
//! `windows` 0.61 gates `SetWinEventHook`/`UnhookWinEvent` behind the
//! `Win32_UI_Accessibility` feature, which is not enabled for `loop-win`. Until that
//! feature is added to `crates/loop-win/Cargo.toml`, the two `user32` entry points are
//! declared directly below. Swapping to `windows::Win32::UI::Accessibility` later only
//! touches this FFI block.

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};

use anyhow::{Result, anyhow};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_OBJECT_DESTROY, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MOVESIZEEND,
    EVENT_SYSTEM_MOVESIZESTART, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    TranslateMessage, WINEVENT_OUTOFCONTEXT, WM_QUIT,
};

/// Capacity of the WinEvent callback → handler channel.
pub const CHANNEL_CAPACITY: usize = 1024;

/// `OBJID_WINDOW` / `CHILDID_SELF`: filters `EVENT_OBJECT_DESTROY` down to top-level windows.
const OBJID_WINDOW: i32 = 0;
const CHILDID_SELF: i32 = 0;

type WinEventProc = unsafe extern "system" fn(*mut c_void, u32, HWND, i32, i32, u32, u32);

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        eventmin: u32,
        eventmax: u32,
        hmodwineventproc: *mut c_void,
        pfnwineventproc: WinEventProc,
        idprocess: u32,
        idthread: u32,
        dwflags: u32,
    ) -> *mut c_void;
    fn UnhookWinEvent(hwineventhook: *mut c_void) -> i32;
}

/// A window event delivered by [`WinEventHook`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WinEvent {
    /// `EVENT_OBJECT_DESTROY` for a top-level window.
    Destroy {
        /// The window being destroyed (may already be invalid when handled).
        hwnd: HWND,
    },
    /// `EVENT_SYSTEM_FOREGROUND`: the foreground window changed.
    Foreground {
        /// The new foreground window.
        hwnd: HWND,
    },
    /// `EVENT_SYSTEM_MOVESIZESTART`: the user started moving/sizing a window.
    MoveSizeStart {
        /// The window being moved/sized.
        hwnd: HWND,
    },
    /// `EVENT_SYSTEM_MOVESIZEEND`: the user finished moving/sizing a window.
    MoveSizeEnd {
        /// The window that was moved/sized.
        hwnd: HWND,
    },
}

// SAFETY: `HWND` is an opaque, process-wide handle value; Win32 allows using a handle
// from any thread. `WinEvent` carries no owned resources.
unsafe impl Send for WinEvent {}

impl WinEvent {
    /// The window handle carried by the event.
    pub fn hwnd(self) -> HWND {
        match self {
            Self::Destroy { hwnd }
            | Self::Foreground { hwnd }
            | Self::MoveSizeStart { hwnd }
            | Self::MoveSizeEnd { hwnd } => hwnd,
        }
    }
}

/// Snapshot of the [`WinEventHook`] counters.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct WinEventStats {
    /// Events delivered to the handler thread.
    pub delivered: u64,
    /// Events dropped because the handler channel was full.
    pub dropped: u64,
}

#[derive(Default)]
struct Counters {
    delivered: AtomicU64,
    dropped: AtomicU64,
}

struct EventCtx {
    tx: SyncSender<WinEvent>,
    counters: Arc<Counters>,
}

thread_local! {
    static EVENT_CTX: RefCell<Option<Arc<EventCtx>>> = const { RefCell::new(None) };
}

fn current_ctx() -> Option<Arc<EventCtx>> {
    EVENT_CTX.with(|slot| slot.borrow().as_ref().cloned())
}

fn deliver(event: WinEvent) {
    let Some(ctx) = current_ctx() else {
        return;
    };
    ctx.counters.delivered.fetch_add(1, Ordering::Relaxed);
    match ctx.tx.try_send(event) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            let dropped = ctx.counters.dropped.fetch_add(1, Ordering::Relaxed) + 1;
            // Rate-limited logging so the callback stays cheap.
            if dropped.is_power_of_two() {
                tracing::warn!(dropped, "winevent channel full; event dropped");
            }
        }
        Err(TrySendError::Disconnected(_)) => {}
    }
}

/// Out-of-context `WinEventProc`: runs on the hook thread's message pump. Cheap and
/// non-blocking (maps the event and `try_send`s it).
unsafe extern "system" fn win_event_proc(
    _hook: *mut c_void,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if hwnd.0.is_null() {
        return;
    }
    let mapped = match event {
        EVENT_OBJECT_DESTROY => {
            if id_object != OBJID_WINDOW || id_child != CHILDID_SELF {
                return;
            }
            WinEvent::Destroy { hwnd }
        }
        EVENT_SYSTEM_FOREGROUND => WinEvent::Foreground { hwnd },
        EVENT_SYSTEM_MOVESIZESTART => WinEvent::MoveSizeStart { hwnd },
        EVENT_SYSTEM_MOVESIZEEND => WinEvent::MoveSizeEnd { hwnd },
        _ => return,
    };
    deliver(mapped);
}

const WANTED_EVENTS: [(u32, &str); 4] = [
    (EVENT_OBJECT_DESTROY, "EVENT_OBJECT_DESTROY"),
    (EVENT_SYSTEM_FOREGROUND, "EVENT_SYSTEM_FOREGROUND"),
    (EVENT_SYSTEM_MOVESIZESTART, "EVENT_SYSTEM_MOVESIZESTART"),
    (EVENT_SYSTEM_MOVESIZEEND, "EVENT_SYSTEM_MOVESIZEEND"),
];

fn install_hooks() -> std::result::Result<Vec<*mut c_void>, String> {
    let mut installed: Vec<*mut c_void> = Vec::with_capacity(WANTED_EVENTS.len());
    for (event, name) in WANTED_EVENTS {
        // SAFETY: out-of-context hook with a static callback; `None` = all processes,
        // `0` = all threads in those processes.
        let hook = unsafe {
            SetWinEventHook(
                event,
                event,
                std::ptr::null_mut(),
                win_event_proc,
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_null() {
            // SAFETY: unhook everything that was installed so far.
            for raw in &installed {
                unsafe {
                    UnhookWinEvent(*raw);
                }
            }
            return Err(format!("SetWinEventHook failed for {name}"));
        }
        installed.push(hook);
    }
    Ok(installed)
}

fn hook_thread_main(init_tx: SyncSender<std::result::Result<u32, String>>, ctx: Arc<EventCtx>) {
    EVENT_CTX.with(|slot| *slot.borrow_mut() = Some(Arc::clone(&ctx)));

    // Force creation of this thread's message queue before installing hooks so that
    // PostThreadMessageW(WM_QUIT) from WinEventHook::stop always succeeds.
    let mut msg = MSG::default();
    // SAFETY: valid MSG pointer; `None` = this thread's queue.
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }

    let hooks = match install_hooks() {
        Ok(hooks) => {
            // SAFETY: returns the id of the calling (hook) thread.
            let thread_id = unsafe { GetCurrentThreadId() };
            let _ = init_tx.send(Ok(thread_id));
            hooks
        }
        Err(message) => {
            let _ = init_tx.send(Err(message));
            EVENT_CTX.with(|slot| {
                slot.borrow_mut().take();
            });
            return;
        }
    };

    loop {
        // SAFETY: valid MSG pointer; pump required for out-of-context WinEvent delivery.
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
        if ret == 0 || ret == -1 {
            break;
        }
        // SAFETY: msg was filled in by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // SAFETY: hooks were installed by this thread.
    for raw in hooks {
        unsafe {
            UnhookWinEvent(raw);
        }
    }
    EVENT_CTX.with(|slot| {
        slot.borrow_mut().take();
    });
}

/// Handle to the out-of-context WinEvent hooks.
///
/// Dropping the handle (or calling [`WinEventHook::stop`]) posts `WM_QUIT` to the hook
/// thread, unregisters the hooks and joins both threads.
pub struct WinEventHook {
    thread_id: u32,
    hook_thread: Option<JoinHandle<()>>,
    worker: Option<JoinHandle<()>>,
    counters: Arc<Counters>,
}

impl WinEventHook {
    /// Installs the `DESTROY` / `FOREGROUND` / `MOVESIZESTART` / `MOVESIZEEND` hooks on a
    /// dedicated message-pump thread.
    ///
    /// `handler` runs on the `loop-winevent-handler` worker thread for every event and may
    /// block. The hook thread is fully started (hooks registered, message queue created)
    /// when this function returns.
    pub fn spawn(handler: impl Fn(WinEvent) + Send + 'static) -> Result<Self> {
        let (tx, rx) = sync_channel::<WinEvent>(CHANNEL_CAPACITY);
        let counters = Arc::new(Counters::default());
        let ctx = Arc::new(EventCtx {
            tx,
            counters: Arc::clone(&counters),
        });

        let worker = thread::Builder::new()
            .name("loop-winevent-handler".to_owned())
            .spawn(move || {
                for event in rx {
                    handler(event);
                }
            })?;

        let (init_tx, init_rx) = sync_channel::<std::result::Result<u32, String>>(1);
        let hook_thread = thread::Builder::new()
            .name("loop-winevent-hook".to_owned())
            .spawn(move || hook_thread_main(init_tx, ctx))?;

        let thread_id = match init_rx.recv() {
            Ok(Ok(thread_id)) => thread_id,
            Ok(Err(message)) => {
                let _ = hook_thread.join();
                return Err(anyhow!("failed to install WinEvent hooks: {message}"));
            }
            Err(_) => {
                let _ = hook_thread.join();
                return Err(anyhow!(
                    "WinEvent hook thread exited before installing hooks"
                ));
            }
        };

        Ok(Self {
            thread_id,
            hook_thread: Some(hook_thread),
            worker: Some(worker),
            counters,
        })
    }

    /// Win32 thread id of the hook/message-pump thread.
    pub fn thread_id(&self) -> u32 {
        self.thread_id
    }

    /// Current counters (delivered, dropped).
    pub fn stats(&self) -> WinEventStats {
        WinEventStats {
            delivered: self.counters.delivered.load(Ordering::Relaxed),
            dropped: self.counters.dropped.load(Ordering::Relaxed),
        }
    }

    /// Posts `WM_QUIT` to the hook thread, unregisters the hooks and joins both threads.
    ///
    /// Idempotent; also invoked by `Drop`.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(handle) = self.hook_thread.take() {
            // SAFETY: the hook thread created its message queue before spawn() returned.
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            let _ = handle.join();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for WinEventHook {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_hwnd_accessor() {
        let hwnd = HWND(std::ptr::null_mut());
        let event = WinEvent::Foreground { hwnd };
        assert_eq!(event.hwnd(), hwnd);
    }

    #[test]
    fn win_event_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<WinEvent>();
    }
}
