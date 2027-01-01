//! Low-level keyboard/mouse hooks (`WH_KEYBOARD_LL` / `WH_MOUSE_LL`).
//!
//! Spec: `docs/02-architecture.md` §5.5 / §7.4, `docs/07-implementation-plan.md` M2-7,
//! `docs/09-windows-ux-adaptation.md` U-03, `docs/05-input-ui.md` §15 裁决 17.
//!
//! # Threading model
//!
//! * **Hook thread** (`loop-input-hook`): installs both low-level hooks and runs its own
//!   `GetMessageW` pump. The hook procedures only pack the Win32 structures into
//!   [`HookEvent`], consult the caller-provided `snapshot` predicate (a cheap, lock-free
//!   read of the published hook snapshot) and `try_send` the event into a bounded channel
//!   (capacity [`CHANNEL_CAPACITY`]); they never block and never touch coordinator state.
//! * **Handler thread** (`loop-input-handler`): drains the channel and calls the
//!   user-supplied handler. Because the handler is asynchronous, the synchronous
//!   swallow/pass decision cannot depend on the handler's return value: the hook
//!   procedure returns non-zero (swallow) whenever `snapshot()` reports `true`, exactly as
//!   `docs/02-architecture.md` §7.4 / `05 §15 裁决 17` require ("钩子回调基于
//!   `HookSnapshot` 同步决定吞/放行；协调器事后处理动作"). The handler's [`Decision`] is
//!   recorded (see [`HookStats::swallowed`]) for the caller's state machine.
//!
//! Injected events (`SendInput`, on-screen keyboard, …) are still delivered to the handler
//! with `injected = true`; filtering them is the consumer's job (the daemon ignores its own
//! injected hotkeys, see `docs/02-architecture.md` §8).

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};

use anyhow::{Result, anyhow};
use loop_core::geom::Point;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED,
    LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_XBUTTONDOWN,
    WM_XBUTTONUP,
};

/// Capacity of the hook → handler channel (`docs/02-architecture.md` §7.4).
///
/// When the channel is full the event is dropped (and counted in [`HookStats::dropped`]);
/// the hook procedure never blocks.
pub const CHANNEL_CAPACITY: usize = 1024;

/// `XBUTTON1` / `XBUTTON2` values carried in the high word of `MSLLHOOKSTRUCT.mouseData`.
const XBUTTON1: u16 = 0x0001;
const XBUTTON2: u16 = 0x0002;

/// Mouse button identifier for [`HookEvent::MouseButton`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

/// A low-level input event observed by [`InputHook`].
///
/// `Key` carries the physical scan code + extended flag (`docs/09` U-03) so keybinds can
/// match layout/IME-independently; `vk` is the fallback and display name.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum HookEvent {
    /// Keyboard event.
    Key {
        /// `true` for key-down, `false` for key-up.
        down: bool,
        /// Virtual-key code (`KBDLLHOOKSTRUCT.vkCode`).
        vk: u16,
        /// Hardware scan code (`KBDLLHOOKSTRUCT.scanCode`).
        scan: u16,
        /// `LLKHF_EXTENDED`: key is an extended key (arrows, right Ctrl/Alt, …).
        extended: bool,
        /// `LLKHF_INJECTED`: event was synthesized (`SendInput`, …).
        injected: bool,
        /// `true` when the same key was already down (auto-repeat, no key-up in between).
        repeat: bool,
    },
    /// Mouse movement (`WM_MOUSEMOVE`).
    MouseMove {
        /// Cursor position in physical screen pixels.
        pt: Point,
        /// `LLMHF_INJECTED`: event was synthesized.
        injected: bool,
    },
    /// Mouse button press/release.
    MouseButton {
        /// `true` for button-down, `false` for button-up.
        down: bool,
        /// Which button changed state.
        button: MouseButton,
        /// Cursor position in physical screen pixels.
        pt: Point,
        /// `LLMHF_INJECTED`: event was synthesized.
        injected: bool,
    },
}

impl HookEvent {
    /// Whether the event carries the `INJECTED` flag.
    pub fn injected(&self) -> bool {
        match self {
            Self::Key { injected, .. }
            | Self::MouseMove { injected, .. }
            | Self::MouseButton { injected, .. } => *injected,
        }
    }
}

/// Synchronous swallow/pass verdict.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Let the event reach the foreground application.
    Pass,
    /// Swallow the event (hook procedure returns non-zero).
    Swallow,
}

/// Snapshot of the hook thread counters.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct HookStats {
    /// Events observed by the hook procedures (watchdog heartbeat, `docs/02` §7.4).
    pub heartbeat: u64,
    /// Events dropped because the handler channel was full.
    pub dropped: u64,
    /// Events delivered to the handler thread.
    pub handled: u64,
    /// Events for which the handler returned [`Decision::Swallow`].
    pub swallowed: u64,
}

#[derive(Default)]
struct Counters {
    heartbeat: AtomicU64,
    dropped: AtomicU64,
    handled: AtomicU64,
    swallowed: AtomicU64,
}

/// Per-hook-thread state consulted by the low-level hook procedures.
///
/// Low-level hook procedures run on the thread that installed the hook, so a
/// thread-local keeps each [`InputHook`] instance isolated.
struct HookCtx {
    tx: SyncSender<HookEvent>,
    /// Cheap inline swallow predicate (`HookSnapshot` read published by the daemon).
    /// `true` = swallow the event currently being processed.
    swallow: Box<dyn Fn(&HookEvent) -> bool + Send + 'static>,
    counters: Arc<Counters>,
    /// Bitmask of virtual keys currently held down (vk 0..256), used for `repeat` detection.
    pressed: [AtomicU64; 4],
}

impl HookCtx {
    /// Records the key state and returns whether this key-down is an auto-repeat.
    fn note_key(&self, vk: u16, down: bool) -> bool {
        let index = usize::from(vk);
        if index >= 256 {
            return false;
        }
        let word = index / 64;
        let bit = 1u64 << (index % 64);
        if down {
            (self.pressed[word].fetch_or(bit, Ordering::Relaxed) & bit) != 0
        } else {
            self.pressed[word].fetch_and(!bit, Ordering::Relaxed);
            false
        }
    }
}

thread_local! {
    /// Owns the hook context on the hook thread; dropping it (thread exit or `take()`)
    /// closes the handler channel so the worker thread terminates.
    static HOOK_CTX: RefCell<Option<Box<HookCtx>>> = const { RefCell::new(None) };
}

/// Runs `f` with this thread's hook context; returns `false` when no hook is installed
/// on the calling thread.
fn with_ctx(f: impl FnOnce(&HookCtx) -> bool) -> bool {
    HOOK_CTX.with(|slot| {
        let slot = slot.borrow();
        match slot.as_deref() {
            Some(ctx) => f(ctx),
            None => false,
        }
    })
}

/// Sends `event` to the handler thread (never blocks) and returns the inline swallow verdict.
fn dispatch(ctx: &HookCtx, event: HookEvent) -> bool {
    let swallow = (ctx.swallow)(&event);
    ctx.counters.heartbeat.fetch_add(1, Ordering::Relaxed);
    match ctx.tx.try_send(event) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            let dropped = ctx.counters.dropped.fetch_add(1, Ordering::Relaxed) + 1;
            // Rate-limited logging: only powers of two so the hook procedure stays cheap.
            if dropped.is_power_of_two() {
                tracing::warn!(dropped, "input hook channel full; event dropped");
            }
        }
        Err(TrySendError::Disconnected(_)) => {}
    }
    swallow
}

fn call_next(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: forwarding the untouched arguments to the next hook in the chain.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// `WH_KEYBOARD_LL` hook procedure. Must stay cheap and non-blocking.
unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // HC_ACTION == 0; negative codes must be forwarded without processing.
    if code == 0
        && with_ctx(|ctx| {
            // SAFETY: for HC_ACTION the lParam is a KBDLLHOOKSTRUCT.
            let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let message = wparam.0 as u32;
            let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let vk = kb.vkCode as u16;
            let flags = kb.flags;
            let repeat = ctx.note_key(vk, down);
            let event = HookEvent::Key {
                down,
                vk,
                scan: kb.scanCode as u16,
                extended: flags.contains(LLKHF_EXTENDED),
                injected: flags.contains(LLKHF_INJECTED),
                repeat,
            };
            dispatch(ctx, event)
        })
    {
        return LRESULT(1);
    }
    call_next(code, wparam, lparam)
}

fn mouse_button_event(down: bool, button: MouseButton, pt: Point, injected: bool) -> HookEvent {
    HookEvent::MouseButton {
        down,
        button,
        pt,
        injected,
    }
}

/// `WH_MOUSE_LL` hook procedure. Must stay cheap and non-blocking.
unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == 0
        && with_ctx(|ctx| {
            // SAFETY: for HC_ACTION the lParam is an MSLLHOOKSTRUCT.
            let ms = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            let injected = (ms.flags & LLMHF_INJECTED) != 0;
            let pt = Point::new(f64::from(ms.pt.x), f64::from(ms.pt.y));
            let message = wparam.0 as u32;
            let event = match message {
                WM_MOUSEMOVE => Some(HookEvent::MouseMove { pt, injected }),
                WM_LBUTTONDOWN => Some(mouse_button_event(true, MouseButton::Left, pt, injected)),
                WM_LBUTTONUP => Some(mouse_button_event(false, MouseButton::Left, pt, injected)),
                WM_RBUTTONDOWN => Some(mouse_button_event(true, MouseButton::Right, pt, injected)),
                WM_RBUTTONUP => Some(mouse_button_event(false, MouseButton::Right, pt, injected)),
                WM_MBUTTONDOWN => Some(mouse_button_event(true, MouseButton::Middle, pt, injected)),
                WM_MBUTTONUP => Some(mouse_button_event(false, MouseButton::Middle, pt, injected)),
                WM_XBUTTONDOWN | WM_XBUTTONUP => {
                    let which = ((ms.mouseData >> 16) & 0xFFFF) as u16;
                    if which == XBUTTON1 {
                        Some(mouse_button_event(
                            message == WM_XBUTTONDOWN,
                            MouseButton::X1,
                            pt,
                            injected,
                        ))
                    } else if which == XBUTTON2 {
                        Some(mouse_button_event(
                            message == WM_XBUTTONDOWN,
                            MouseButton::X2,
                            pt,
                            injected,
                        ))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            event.is_some_and(|event| dispatch(ctx, event))
        })
    {
        return LRESULT(1);
    }
    call_next(code, wparam, lparam)
}

fn install_hooks() -> std::result::Result<(HHOOK, HHOOK), windows::core::Error> {
    // SAFETY: plain Win32 calls; the module handle is converted into the HINSTANCE
    // required by SetWindowsHookExW.
    unsafe {
        let hmodule = GetModuleHandleW(None)?;
        let hinstance: HINSTANCE = hmodule.into();
        // Force creation of this thread's message queue before hooks become visible so
        // that PostThreadMessageW(WM_QUIT) from InputHook::stop always succeeds.
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let keyboard =
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), Some(hinstance), 0)?;
        match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), Some(hinstance), 0) {
            Ok(mouse) => Ok((keyboard, mouse)),
            Err(err) => {
                let _ = UnhookWindowsHookEx(keyboard);
                Err(err)
            }
        }
    }
}

fn hook_thread_main(init_tx: SyncSender<std::result::Result<u32, String>>, ctx: HookCtx) {
    HOOK_CTX.with(|slot| *slot.borrow_mut() = Some(Box::new(ctx)));

    let (keyboard_hook, mouse_hook) = match install_hooks() {
        Ok(hooks) => {
            // SAFETY: returns the id of the calling (hook) thread.
            let thread_id = unsafe { GetCurrentThreadId() };
            let _ = init_tx.send(Ok(thread_id));
            hooks
        }
        Err(err) => {
            let _ = init_tx.send(Err(err.to_string()));
            HOOK_CTX.with(|slot| {
                slot.borrow_mut().take();
            });
            return;
        }
    };

    // Message pump: required for low-level hook callbacks to be delivered.
    let mut msg = MSG::default();
    loop {
        // SAFETY: valid MSG pointer; `None` = messages for any window on this thread.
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

    // SAFETY: both handles were installed on this thread.
    unsafe {
        let _ = UnhookWindowsHookEx(keyboard_hook);
        let _ = UnhookWindowsHookEx(mouse_hook);
    }
    HOOK_CTX.with(|slot| {
        slot.borrow_mut().take();
    });
}

/// Handle to the global low-level keyboard/mouse hooks.
///
/// Dropping the handle (or calling [`InputHook::stop`]) posts `WM_QUIT` to the hook thread,
/// uninstalls the hooks and joins both threads.
pub struct InputHook {
    thread_id: u32,
    hook_thread: Option<JoinHandle<()>>,
    worker: Option<JoinHandle<()>>,
    counters: Arc<Counters>,
}

impl InputHook {
    /// Installs `WH_KEYBOARD_LL` + `WH_MOUSE_LL` on a dedicated message-pump thread.
    ///
    /// * `handler` runs on the `loop-input-handler` worker thread for every event; its
    ///   [`Decision`] is recorded in [`HookStats::swallowed`]. It may block.
    /// * `snapshot` is evaluated inline on the hook thread for every event (it receives the
    ///   event, e.g. to swallow only the right-button release of an open right-drag gesture,
    ///   `M6-6`) and must be a cheap, lock-free read (e.g. an atomic or an
    ///   `RwLock<Arc<HookSnapshot>>` pointer swap). Returning `true` swallows the event
    ///   synchronously (hook returns 1).
    ///
    /// The hook thread is fully started (hooks installed, message queue created) when this
    /// function returns.
    pub fn spawn(
        handler: impl Fn(&HookEvent) -> Decision + Send + 'static,
        snapshot: impl Fn(&HookEvent) -> bool + Send + 'static,
    ) -> Result<Self> {
        let (tx, rx) = sync_channel::<HookEvent>(CHANNEL_CAPACITY);
        let counters = Arc::new(Counters::default());
        let ctx = HookCtx {
            tx,
            swallow: Box::new(snapshot),
            counters: Arc::clone(&counters),
            pressed: std::array::from_fn(|_| AtomicU64::new(0)),
        };

        let worker_counters = Arc::clone(&counters);
        let worker = thread::Builder::new()
            .name("loop-input-handler".to_owned())
            .spawn(move || {
                for event in rx {
                    let decision = handler(&event);
                    worker_counters.handled.fetch_add(1, Ordering::Relaxed);
                    if decision == Decision::Swallow {
                        worker_counters.swallowed.fetch_add(1, Ordering::Relaxed);
                    }
                }
            })?;

        let (init_tx, init_rx) = sync_channel::<std::result::Result<u32, String>>(1);
        let hook_thread = thread::Builder::new()
            .name("loop-input-hook".to_owned())
            .spawn(move || hook_thread_main(init_tx, ctx))?;

        let thread_id = match init_rx.recv() {
            Ok(Ok(thread_id)) => thread_id,
            Ok(Err(message)) => {
                let _ = hook_thread.join();
                return Err(anyhow!("failed to install input hooks: {message}"));
            }
            Err(_) => {
                let _ = hook_thread.join();
                return Err(anyhow!("input hook thread exited before installing hooks"));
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

    /// Current counters (heartbeat, dropped, handled, swallowed).
    pub fn stats(&self) -> HookStats {
        HookStats {
            heartbeat: self.counters.heartbeat.load(Ordering::Relaxed),
            dropped: self.counters.dropped.load(Ordering::Relaxed),
            handled: self.counters.handled.load(Ordering::Relaxed),
            swallowed: self.counters.swallowed.load(Ordering::Relaxed),
        }
    }

    /// Posts `WM_QUIT` to the hook thread, uninstalls the hooks and joins both threads.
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

impl Drop for InputHook {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_key_detects_repeat_and_release() {
        let (tx, _rx) = sync_channel(1);
        let ctx = HookCtx {
            tx,
            swallow: Box::new(|_| false),
            counters: Arc::new(Counters::default()),
            pressed: std::array::from_fn(|_| AtomicU64::new(0)),
        };
        assert!(!ctx.note_key(0x1E, true));
        assert!(ctx.note_key(0x1E, true));
        assert!(!ctx.note_key(0x1E, false));
        assert!(!ctx.note_key(0x1E, true));
        // Out-of-range virtual keys never repeat and never panic.
        assert!(!ctx.note_key(0xFFFF, true));
    }

    #[test]
    fn hook_event_injected_accessor() {
        let key = HookEvent::Key {
            down: true,
            vk: 0x41,
            scan: 0x1E,
            extended: false,
            injected: true,
            repeat: false,
        };
        assert!(key.injected());
        let mv = HookEvent::MouseMove {
            pt: Point::new(1.0, 2.0),
            injected: false,
        };
        assert!(!mv.injected());
    }
}
