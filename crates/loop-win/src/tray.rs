//! Tray icon (M2-9, M5-2): `Shell_NotifyIconW` icon on a hidden message window
//! with left click (= Open Settings) and the five item context menu
//! (docs/02 §6, docs/06 §10.6, docs/09 U-08/U-14).
//!
//! The tray icon, hidden window and message pump live on a dedicated
//! `loop-tray` thread. Callbacks run on that thread (the daemon relays to its
//! coordinator as needed). Dropping or shutting down [`TrayHandle`] removes the
//! icon with `NIM_DELETE`, destroys the hidden window and unregisters the
//! window class, leaving no residue in the notification area. The icon is
//! re-added when Explorer restarts (`TaskbarCreated` message) and can be hidden
//! and shown again at runtime (`hideMenuBarIcon`, [`TrayHandle::set_visible`]).
//!
//! One `NIF_INFO` balloon ([`FIRST_RUN_BALLOON_TITLE`]) is shown when the icon
//! is first added (docs/09 U-08: "Loop4Win is running", once per tray).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use anyhow::{Result, anyhow, bail};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, HICON, ICONINFO,
    IDI_APPLICATION, LoadIconW, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, UnregisterClassW, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP,
    WM_RBUTTONUP, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

/// Hidden window class of the tray host window.
pub const TRAY_CLASS_NAME: &str = "LoopTrayWindow";
/// Tooltip text shown for the tray icon.
pub const TRAY_TOOLTIP: &str = "Loop4Win";
/// Title of the first-run balloon (`docs/09` U-08, verbatim).
pub const FIRST_RUN_BALLOON_TITLE: &str = "Loop4Win is running";
/// Body of the first-run balloon (`docs/09` U-08, verbatim).
pub const FIRST_RUN_BALLOON_MESSAGE: &str =
    "Hold RAlt and drag to choose a window action. Right-click the tray icon for settings.";

const TRAY_ICON_ID: u32 = 1;
/// Pixel size of the generated brand tray icon (`HICON` is 32x32).
const TRAY_ICON_SIZE: u32 = 32;
/// Default brand accent (`#B65CEB`) used by the tray icon.
pub const TRAY_DEFAULT_ACCENT_ARGB: u32 = crate::brand::BRAND_ACCENT_ARGB;

/// Process-wide `HWND` of the visible tray icon (`0` while there is none), so
/// [`show_balloon`] can be called from any thread of the process (M4-9).
static ACTIVE_TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// `HWND` of the hidden tray window while the tray thread is alive (also while
/// the icon is hidden), so visibility changes can be posted to it.
static TRAY_WINDOW_HWND: AtomicIsize = AtomicIsize::new(0);
const TRAY_CALLBACK_MESSAGE: u32 = WM_APP + 1;
/// Posted to the hidden window to show (`wparam != 0`) or hide the icon.
const TRAY_VISIBILITY_MESSAGE: u32 = WM_APP + 2;
/// Posted to the hidden window to rebuild the tray icon from the accent in
/// [`TrayHandle::accent`](TrayHandle) and send `NIM_MODIFY` (`NIF_ICON`).
const TRAY_ACCENT_MESSAGE: u32 = WM_APP + 3;
const MENU_ID_SETTINGS: usize = 1;
const MENU_ID_PAUSE_RESUME: usize = 2;
const MENU_ID_RELOAD_CONFIG: usize = 3;
const MENU_ID_OPEN_CONFIG_FOLDER: usize = 4;
const MENU_ID_EXIT: usize = 5;

/// Events emitted by the tray icon and its context menu (`docs/09` U-08/U-14).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayMenuEvent {
    /// "Open Settings" — also emitted by a left click on the icon.
    Settings,
    /// "Pause": stop reacting to input until resumed (`docs/09` U-14).
    Pause,
    /// "Resume": undo a pause.
    Resume,
    /// "Reload Config": re-read `settings.json` immediately.
    ReloadConfig,
    /// "Open Config Folder": open `%APPDATA%\Loop4Win` in Explorer.
    OpenConfigFolder,
    /// "Quit Loop": restore the stashed windows, remove the icon and exit.
    Exit,
}

/// The five context menu labels in display order (`docs/09` U-08); the second
/// entry flips between "Pause" and "Resume" (`docs/09` U-14).
pub fn menu_labels(paused: bool) -> [&'static str; 5] {
    [
        "Open Settings",
        if paused { "Resume" } else { "Pause" },
        "Reload Config",
        "Open Config Folder",
        "Quit Loop",
    ]
}

/// The [`TrayMenuEvent`] a menu entry selects (`paused` resolves the
/// Pause/Resume toggle).
pub fn menu_event(id: usize, paused: bool) -> Option<TrayMenuEvent> {
    match id {
        MENU_ID_SETTINGS => Some(TrayMenuEvent::Settings),
        MENU_ID_PAUSE_RESUME => Some(if paused {
            TrayMenuEvent::Resume
        } else {
            TrayMenuEvent::Pause
        }),
        MENU_ID_RELOAD_CONFIG => Some(TrayMenuEvent::ReloadConfig),
        MENU_ID_OPEN_CONFIG_FOLDER => Some(TrayMenuEvent::OpenConfigFolder),
        MENU_ID_EXIT => Some(TrayMenuEvent::Exit),
        _ => None,
    }
}

struct TrayHost {
    hwnd: HWND,
    nid: NOTIFYICONDATAW,
    taskbar_created_message: u32,
    /// Whether the icon is currently registered with the shell.
    icon_visible: Cell<bool>,
    /// Whether `nid.hIcon` is a generated icon that must be destroyed by us
    /// (false for the shared `IDI_APPLICATION` fallback).
    icon_owned: Cell<bool>,
    /// Shared pause flag: decides the second menu label ("Pause"/"Resume").
    paused: Arc<AtomicBool>,
    /// Shared accent color the tray icon is rendered with (`0xAARRGGBB`).
    accent: Arc<AtomicU32>,
    on_left_click: Box<dyn Fn() + Send>,
    on_menu: Box<dyn Fn(TrayMenuEvent) + Send>,
}

thread_local! {
    static TRAY_HOST: RefCell<Option<TrayHost>> = const { RefCell::new(None) };
}

fn with_host_mut<R>(f: impl FnOnce(&mut TrayHost) -> R) -> Option<R> {
    TRAY_HOST.with(|cell| cell.borrow_mut().as_mut().map(f))
}

fn copy_wide(destination: &mut [u16], text: &str) {
    let mut units = text.encode_utf16();
    for slot in destination.iter_mut() {
        match units.next() {
            Some(unit) => *slot = unit,
            None => {
                *slot = 0;
            }
        }
    }
    if let Some(last) = destination.last_mut() {
        *last = 0;
    }
}

/// Handle to the tray icon thread.
pub struct TrayHandle {
    hwnd: isize,
    thread_id: u32,
    paused: Arc<AtomicBool>,
    accent: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl TrayHandle {
    /// Spawns the tray thread, creates the hidden window and adds the tray
    /// icon.
    ///
    /// `on_left_click` runs on a left click of the icon; `on_menu` runs with
    /// the selected context menu item. Both callbacks run on the tray thread;
    /// `Exit` also closes the tray (icon removed, thread exits).
    pub fn spawn(
        on_left_click: impl Fn() + Send + 'static,
        on_menu: impl Fn(TrayMenuEvent) + Send + 'static,
    ) -> Result<Self> {
        let paused = Arc::new(AtomicBool::new(false));
        let thread_paused = Arc::clone(&paused);
        let accent = Arc::new(AtomicU32::new(TRAY_DEFAULT_ACCENT_ARGB));
        let thread_accent = Arc::clone(&accent);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(isize, u32), String>>();
        let thread = std::thread::Builder::new()
            .name("loop-tray".to_owned())
            .spawn(move || {
                tray_thread_main(
                    on_left_click,
                    on_menu,
                    thread_paused,
                    thread_accent,
                    ready_tx,
                )
            })
            .map_err(|error| anyhow!("failed to spawn tray thread: {error}"))?;
        match ready_rx.recv() {
            Ok(Ok((hwnd, thread_id))) => Ok(Self {
                hwnd,
                thread_id,
                paused,
                accent,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(anyhow!("tray init failed: {error}"))
            }
            Err(_) => {
                let _ = thread.join();
                Err(anyhow!("tray thread exited before initialising"))
            }
        }
    }

    /// Raw `HWND` value of the hidden tray window.
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Sets the pause state the context menu reflects: the second entry reads
    /// "Pause" while running and "Resume" while paused (`docs/09` U-14).
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    /// Whether the menu currently offers "Resume" (the tray thread reads the
    /// same flag when the menu is opened).
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Updates the accent color of the generated brand tray icon at runtime.
    ///
    /// The accent is stored thread-safely (`0xAARRGGBB`) and a message is
    /// posted to the hidden tray window; the tray thread renders a new `HICON`,
    /// sends `NIM_MODIFY` with `NIF_ICON` and destroys the previous `HICON`.
    /// Calling this after shutdown only stores the accent.
    pub fn set_accent(&self, accent_argb: u32) {
        self.accent.store(accent_argb, Ordering::SeqCst);
        if self.hwnd == 0 {
            return;
        }
        let result = unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut c_void)),
                TRAY_ACCENT_MESSAGE,
                WPARAM(0),
                LPARAM(0),
            )
        };
        if let Err(error) = result {
            tracing::debug!("failed to post the tray accent change: {error}");
        }
    }
    /// Shows or hides the tray icon (`hideMenuBarIcon`, `docs/09` U-08).
    ///
    /// The hidden window and its message loop stay alive, so the icon can be
    /// shown again later; while hidden no balloons are delivered
    /// ([`show_balloon`] fails softly).
    pub fn set_visible(&self, visible: bool) -> Result<()> {
        if self.hwnd == 0 {
            bail!("the tray icon has been shut down");
        }
        let wparam = WPARAM(usize::from(visible));
        unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut c_void)),
                TRAY_VISIBILITY_MESSAGE,
                wparam,
                LPARAM(0),
            )
        }
        .map_err(|error| anyhow!("failed to post the tray visibility change: {error}"))
    }

    /// Shows a balloon (`NIF_INFO`, `NIIF_INFO`) on the tray icon (M4-9).
    pub fn notify(&self, title: &str, message: &str) -> Result<()> {
        if self.hwnd == 0 {
            bail!("the tray icon has been shut down");
        }
        show_balloon_on(HWND(self.hwnd as *mut c_void), title, message)
    }

    /// Removes the icon, closes the hidden window and joins the tray thread.
    pub fn shutdown(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        if self.hwnd != 0 {
            let hwnd = HWND(self.hwnd as *mut c_void);
            self.hwnd = 0;
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        if let Some(thread) = self.thread.take() {
            // Joining from inside a tray callback (the tray thread itself) would
            // deadlock; the posted WM_CLOSE already ends the message loop.
            if unsafe { GetCurrentThreadId() } != self.thread_id {
                let _ = thread.join();
            }
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

/// Owns the hidden window + class registration and performs cleanup on drop.
struct TrayRuntime {
    hwnd: HWND,
    hinstance: HINSTANCE,
    class_name: PCWSTR,
}

impl Drop for TrayRuntime {
    fn drop(&mut self) {
        TRAY_HOST.with(|cell| {
            if let Some(host) = cell.borrow().as_ref() {
                if host.icon_visible.get() {
                    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &host.nid) };
                }
                if host.icon_owned.get() && !host.nid.hIcon.0.is_null() {
                    let _ = unsafe { DestroyIcon(host.nid.hIcon) };
                }
            }
            cell.borrow_mut().take();
        });
        let active = self.hwnd.0 as isize;
        let _ = ACTIVE_TRAY_HWND.compare_exchange(active, 0, Ordering::SeqCst, Ordering::SeqCst);
        let _ = TRAY_WINDOW_HWND.compare_exchange(active, 0, Ordering::SeqCst, Ordering::SeqCst);
        let _ = unsafe { DestroyWindow(self.hwnd) };
        let _ = unsafe { UnregisterClassW(self.class_name, Some(self.hinstance)) };
    }
}

fn tray_thread_main(
    on_left_click: impl Fn() + Send + 'static,
    on_menu: impl Fn(TrayMenuEvent) + Send + 'static,
    paused: Arc<AtomicBool>,
    accent: Arc<AtomicU32>,
    ready: mpsc::Sender<Result<(isize, u32), String>>,
) {
    let thread_id = unsafe { GetCurrentThreadId() };
    let runtime = match create_tray_runtime(on_left_click, on_menu, paused, accent) {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(format!("{error:#}")));
            return;
        }
    };
    let _ = ready.send(Ok((runtime.hwnd.0 as isize, thread_id)));

    let mut msg = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // `runtime` drops here: icon removed, callbacks dropped, window destroyed.
}

fn create_tray_runtime(
    on_left_click: impl Fn() + Send + 'static,
    on_menu: impl Fn(TrayMenuEvent) + Send + 'static,
    paused: Arc<AtomicBool>,
    accent: Arc<AtomicU32>,
) -> Result<TrayRuntime> {
    let class_name = w!("LoopTrayWindow");
    let hinstance = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map(|module| HINSTANCE(module.0))
        .map_err(|error| anyhow!("GetModuleHandleW failed: {error}"))?;

    let window_class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(tray_wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name,
        ..Default::default()
    };
    let class_atom = unsafe { RegisterClassExW(&window_class) };
    if class_atom == 0 {
        bail!(
            "RegisterClassExW({TRAY_CLASS_NAME}) failed: {}",
            windows::core::Error::from_win32()
        );
    }

    let hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name,
            class_name,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance),
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(error) => {
            let _ = unsafe { UnregisterClassW(class_name, Some(hinstance)) };
            return Err(anyhow!(
                "CreateWindowExW({TRAY_CLASS_NAME}) failed: {error}"
            ));
        }
    };

    let accent_argb = accent.load(Ordering::SeqCst);
    let (icon, icon_owned) = match create_brand_hicon(TRAY_ICON_SIZE, accent_argb) {
        Some(icon) => (icon, true),
        None => {
            tracing::warn!("failed to render the Loop tray icon; falling back to IDI_APPLICATION");
            match unsafe { LoadIconW(None, IDI_APPLICATION) } {
                Ok(icon) => (icon, false),
                Err(error) => {
                    let _ = unsafe { DestroyWindow(hwnd) };
                    let _ = unsafe { UnregisterClassW(class_name, Some(hinstance)) };
                    return Err(anyhow!("LoadIconW(IDI_APPLICATION) failed: {error}"));
                }
            }
        }
    };

    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY_CALLBACK_MESSAGE,
        hIcon: icon,
        ..Default::default()
    };
    copy_wide(&mut nid.szTip, TRAY_TOOLTIP);

    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
    if !added.as_bool() {
        if icon_owned {
            let _ = unsafe { DestroyIcon(icon) };
        }
        let _ = unsafe { DestroyWindow(hwnd) };
        let _ = unsafe { UnregisterClassW(class_name, Some(hinstance)) };
        bail!("Shell_NotifyIconW(NIM_ADD) failed");
    }
    tracing::debug!("tray icon added");
    ACTIVE_TRAY_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
    TRAY_WINDOW_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
    // docs/09 U-08: one "Loop4Win is running" balloon when the icon first appears.
    if let Err(error) = show_balloon_on(hwnd, FIRST_RUN_BALLOON_TITLE, FIRST_RUN_BALLOON_MESSAGE) {
        tracing::debug!("first-run tray balloon unavailable: {error:#}");
    }

    let taskbar_created_message = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TRAY_HOST.with(|cell| {
        *cell.borrow_mut() = Some(TrayHost {
            hwnd,
            nid,
            taskbar_created_message,
            icon_visible: Cell::new(true),
            icon_owned: Cell::new(icon_owned),
            paused,
            accent,
            on_left_click: Box::new(on_left_click),
            on_menu: Box::new(on_menu),
        });
    });

    Ok(TrayRuntime {
        hwnd,
        hinstance,
        class_name,
    })
}

/// Builds the `NIF_INFO` payload for a balloon on the tray icon `hwnd`
/// (`szInfoTitle` holds 63 characters plus the NUL, `szInfo` 255 plus NUL).
fn balloon_notify_data(hwnd: HWND, title: &str, message: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    copy_wide(&mut nid.szInfoTitle, title);
    copy_wide(&mut nid.szInfo, message);
    nid
}

fn show_balloon_on(hwnd: HWND, title: &str, message: &str) -> Result<()> {
    let nid = balloon_notify_data(hwnd, title, message);
    if unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) }.as_bool() {
        tracing::debug!(title, "tray balloon shown");
        Ok(())
    } else {
        bail!("Shell_NotifyIconW(NIM_MODIFY, NIF_INFO) failed")
    }
}

/// Shows an informational tray balloon (`NIF_INFO`, `NIIF_INFO`) on the active
/// tray icon from any thread (docs/09 U-09, M4-9).
///
/// Fails when no tray icon is registered (no tray, `hideMenuBarIcon`, tray
/// thread gone); callers treat that as "no balloon" and keep going.
pub fn show_balloon(title: &str, message: &str) -> Result<()> {
    let hwnd = ACTIVE_TRAY_HWND.load(Ordering::SeqCst);
    if hwnd == 0 {
        bail!("no active tray icon");
    }
    show_balloon_on(HWND(hwnd as *mut c_void), title, message)
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            // Ends the message loop; `TrayRuntime::drop` removes the icon.
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ => {}
    }

    let handled = with_host_mut(|host| {
        if host.taskbar_created_message != 0 && msg == host.taskbar_created_message {
            // Explorer restarted: re-add the icon unless it is hidden.
            if host.icon_visible.get() {
                let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &host.nid) };
                ACTIVE_TRAY_HWND.store(host.hwnd.0 as isize, Ordering::SeqCst);
            }
            return true;
        }
        if msg == TRAY_VISIBILITY_MESSAGE {
            set_host_icon_visible(host, wparam.0 != 0);
            return true;
        }
        if msg == TRAY_ACCENT_MESSAGE {
            let accent_argb = host.accent.load(Ordering::SeqCst);
            set_host_icon_accent(host, accent_argb);
            return true;
        }
        if msg == TRAY_CALLBACK_MESSAGE {
            let mouse_message = (lparam.0 & 0xFFFF) as u32;
            match mouse_message {
                WM_LBUTTONUP => {
                    (host.on_left_click)();
                    return true;
                }
                WM_RBUTTONUP => {
                    show_context_menu(host);
                    return true;
                }
                _ => {}
            }
        }
        false
    });
    if handled == Some(true) {
        return LRESULT(0);
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Shows or hides the icon of `host` on the tray thread (`hideMenuBarIcon`).
///
/// `NIM_ADD` / `NIM_DELETE` toggle the icon in the notification area while the
/// hidden window and its callbacks stay alive; `ACTIVE_TRAY_HWND` follows the
/// icon so balloons are skipped while it is hidden.
fn set_host_icon_visible(host: &TrayHost, visible: bool) {
    if host.icon_visible.get() == visible {
        return;
    }
    let hwnd = host.hwnd.0 as isize;
    if visible {
        if unsafe { Shell_NotifyIconW(NIM_ADD, &host.nid) }.as_bool() {
            host.icon_visible.set(true);
            ACTIVE_TRAY_HWND.store(hwnd, Ordering::SeqCst);
            tracing::debug!("tray icon shown");
        } else {
            tracing::warn!("Shell_NotifyIconW(NIM_ADD) failed; the tray icon stays hidden");
        }
    } else {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &host.nid) };
        host.icon_visible.set(false);
        let _ = ACTIVE_TRAY_HWND.compare_exchange(hwnd, 0, Ordering::SeqCst, Ordering::SeqCst);
        tracing::debug!("tray icon hidden");
    }
}

/// Rebuilds the tray icon for `accent_argb` on the tray thread and sends
/// `NIM_MODIFY` with `NIF_ICON`; destroys the replaced owned `HICON`.
fn set_host_icon_accent(host: &mut TrayHost, accent_argb: u32) {
    let Some(new_icon) = create_brand_hicon(TRAY_ICON_SIZE, accent_argb) else {
        tracing::warn!("failed to render the Loop tray icon; keeping the current icon");
        return;
    };
    let old_icon = host.nid.hIcon;
    let old_owned = host.icon_owned.get();
    host.nid.hIcon = new_icon;
    host.icon_owned.set(true);
    if host.icon_visible.get() {
        let mut nid = host.nid;
        nid.uFlags = NIF_ICON;
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) }.as_bool() {
            if old_owned && !old_icon.0.is_null() {
                let _ = unsafe { DestroyIcon(old_icon) };
            }
            tracing::debug!("tray icon accent updated");
            return;
        }
        host.nid.hIcon = old_icon;
        host.icon_owned.set(old_owned);
        let _ = unsafe { DestroyIcon(new_icon) };
        tracing::warn!("Shell_NotifyIconW(NIM_MODIFY, NIF_ICON) failed");
        return;
    }
    if old_owned && !old_icon.0.is_null() {
        let _ = unsafe { DestroyIcon(old_icon) };
    }
}

/// Converts straight RGBA pixels into the BGRA byte order of a 32-bit DIB.
fn rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = vec![0u8; rgba.len()];
    for (src, dst) in rgba.chunks_exact(4).zip(bgra.chunks_exact_mut(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
    bgra
}

/// Renders the Loop brand mark into a square `HICON` with a 32-bit
/// straight-alpha color bitmap and an empty monochrome mask.
fn create_brand_hicon(size: u32, accent_argb: u32) -> Option<HICON> {
    if size == 0 {
        return None;
    }
    let rgba = crate::brand::loop_mark_rgba(size, accent_argb);
    let pixel_count = (size as usize).checked_mul(size as usize)?;
    let pixel_bytes = pixel_count.checked_mul(4)?;
    if rgba.len() != pixel_bytes {
        return None;
    }
    let bgra = rgba_to_bgra(&rgba);
    let memory_dc = unsafe { CreateCompatibleDC(None) };
    if memory_dc.0.is_null() {
        return None;
    }
    let bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let color_bitmap = match unsafe {
        CreateDIBSection(
            Some(memory_dc),
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )
    } {
        Ok(bitmap) if !bits.is_null() => bitmap,
        _ => {
            let _ = unsafe { DeleteDC(memory_dc) };
            return None;
        }
    };
    unsafe {
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), pixel_bytes);
    }
    // Monochrome AND mask: all zero bits; the 32-bit alpha channel carries the
    // rounded-tile transparency.
    let mask_stride = (size as usize).div_ceil(16) * 2;
    let mask_bits = vec![0u8; mask_stride * size as usize];
    let mask_bitmap = unsafe {
        CreateBitmap(
            size as i32,
            size as i32,
            1,
            1,
            Some(mask_bits.as_ptr().cast::<c_void>()),
        )
    };
    let mut icon = None;
    if !mask_bitmap.0.is_null() {
        let info = ICONINFO {
            fIcon: BOOL::from(true),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bitmap,
            hbmColor: color_bitmap,
        };
        icon = unsafe { CreateIconIndirect(&info) }.ok();
        let _ = unsafe { DeleteObject(HGDIOBJ(mask_bitmap.0)) };
    }
    unsafe {
        let _ = DeleteObject(HGDIOBJ(color_bitmap.0));
        let _ = DeleteDC(memory_dc);
    }
    icon
}

fn show_context_menu(host: &TrayHost) {
    let paused = host.paused.load(Ordering::SeqCst);
    let labels = menu_labels(paused);
    let ids = [
        MENU_ID_SETTINGS,
        MENU_ID_PAUSE_RESUME,
        MENU_ID_RELOAD_CONFIG,
        MENU_ID_OPEN_CONFIG_FOLDER,
        MENU_ID_EXIT,
    ];
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        for (id, label) in ids.into_iter().zip(labels) {
            let text = wide(label);
            let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR::from_raw(text.as_ptr()));
        }

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(host.hwnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            cursor.x,
            cursor.y,
            Some(0),
            host.hwnd,
            None,
        );
        let _ = DestroyMenu(menu);

        let Some(event) = menu_event(selected.0 as usize, paused) else {
            return;
        };
        (host.on_menu)(event);
        if event == TrayMenuEvent::Exit {
            let _ = PostMessageW(Some(host.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_events_are_distinct() {
        assert_ne!(TrayMenuEvent::Settings, TrayMenuEvent::Exit);
        assert_eq!(TrayMenuEvent::Exit, TrayMenuEvent::Exit);
    }

    #[test]
    fn copy_wide_nul_terminates_and_truncates() {
        let mut buffer = [1u16; 8];
        copy_wide(&mut buffer, "Loop");
        assert_eq!(
            &buffer[..5],
            &[b'L' as u16, b'o' as u16, b'o' as u16, b'p' as u16, 0]
        );
        assert_eq!(buffer[5..], [0, 0, 0]);
        let mut short = [1u16; 3];
        copy_wide(&mut short, "Loop4Win");
        assert_eq!(&short, &[b'L' as u16, b'o' as u16, 0]);
    }

    #[test]
    fn wide_strings_are_nul_terminated() {
        let units = wide("Exit");
        assert_eq!(
            units,
            vec![b'E' as u16, b'x' as u16, b'i' as u16, b't' as u16, 0]
        );
        assert_eq!(TRAY_CLASS_NAME, "LoopTrayWindow");
        assert_eq!(TRAY_TOOLTIP, "Loop4Win");
    }

    #[test]
    fn callback_message_is_in_wm_app_range() {
        const {
            assert!(TRAY_CALLBACK_MESSAGE >= WM_APP);
        }
        assert_ne!(MENU_ID_SETTINGS, MENU_ID_EXIT);
    }

    fn balloon_text(buffer: &[u16]) -> String {
        let end = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }

    #[test]
    fn balloon_payload_is_nif_info_with_info_icon() {
        let hwnd = HWND(0x1234 as *mut c_void);
        let nid = balloon_notify_data(hwnd, "Loop", "Hello balloon");
        assert_eq!(nid.cbSize, size_of::<NOTIFYICONDATAW>() as u32);
        assert_eq!(nid.hWnd, hwnd);
        assert_eq!(nid.uID, TRAY_ICON_ID);
        assert_eq!(nid.uFlags, NIF_INFO);
        assert_eq!(nid.dwInfoFlags, NIIF_INFO);
        assert_eq!(balloon_text(&nid.szInfoTitle), "Loop");
        assert_eq!(balloon_text(&nid.szInfo), "Hello balloon");
        // The message text is NUL terminated, not a bare prefix of the buffer.
        assert_eq!(nid.szInfo["Hello balloon".len()], 0);
        assert_eq!(nid.szInfoTitle[4], 0);
    }

    #[test]
    fn balloon_payload_truncates_to_the_buffer_size() {
        let long_title = "T".repeat(200);
        let long_message = "M".repeat(600);
        let hwnd = HWND(std::ptr::dangling_mut::<c_void>());
        let nid = balloon_notify_data(hwnd, &long_title, &long_message);
        assert_eq!(nid.szInfoTitle[62], b'T' as u16);
        assert_eq!(nid.szInfoTitle[63], 0);
        assert_eq!(nid.szInfo[254], b'M' as u16);
        assert_eq!(nid.szInfo[255], 0);
        assert_eq!(balloon_text(&nid.szInfoTitle).chars().count(), 63);
        assert_eq!(balloon_text(&nid.szInfo).chars().count(), 255);
    }

    #[test]
    fn show_balloon_without_a_tray_icon_is_an_error() {
        // Unit tests never add a tray icon; the helper must fail softly so the
        // daemon keeps running without a tray (`docs/09` U-09).
        assert_eq!(ACTIVE_TRAY_HWND.load(Ordering::SeqCst), 0);
        let error = show_balloon("Loop", "message").unwrap_err();
        assert!(error.to_string().contains("no active tray icon"), "{error}");
    }

    #[test]
    fn notify_on_a_destroyed_handle_is_an_error() {
        let handle = TrayHandle {
            hwnd: 0,
            thread_id: 0,
            paused: Arc::new(AtomicBool::new(false)),
            accent: Arc::new(AtomicU32::new(TRAY_DEFAULT_ACCENT_ARGB)),
            thread: None,
        };
        let error = handle.notify("Loop", "message").unwrap_err();
        assert!(error.to_string().contains("shut down"), "{error}");
        let error = handle.set_visible(true).unwrap_err();
        assert!(error.to_string().contains("shut down"), "{error}");
    }

    #[test]
    fn context_menu_has_the_five_documented_items() {
        // docs/09 U-08: Open Settings / Pause (Resume) / Reload Config /
        // Open Config Folder / Quit Loop.
        assert_eq!(
            menu_labels(false),
            [
                "Open Settings",
                "Pause",
                "Reload Config",
                "Open Config Folder",
                "Quit Loop",
            ]
        );
        assert_eq!(
            menu_labels(true),
            [
                "Open Settings",
                "Resume",
                "Reload Config",
                "Open Config Folder",
                "Quit Loop",
            ]
        );
    }

    #[test]
    fn menu_ids_map_to_distinct_events_and_toggle_pause() {
        let ids = [
            MENU_ID_SETTINGS,
            MENU_ID_PAUSE_RESUME,
            MENU_ID_RELOAD_CONFIG,
            MENU_ID_OPEN_CONFIG_FOLDER,
            MENU_ID_EXIT,
        ];
        let events: Vec<TrayMenuEvent> =
            ids.iter().filter_map(|id| menu_event(*id, false)).collect();
        assert_eq!(events.len(), 5);
        for (index, event) in events.iter().enumerate() {
            assert!(
                !events[index + 1..].contains(event),
                "duplicate menu event {event:?}"
            );
        }
        assert!(events.contains(&TrayMenuEvent::Pause));
        assert!(!events.contains(&TrayMenuEvent::Resume));
        assert_eq!(
            menu_event(MENU_ID_PAUSE_RESUME, true),
            Some(TrayMenuEvent::Resume)
        );
        assert_eq!(
            menu_event(MENU_ID_PAUSE_RESUME, false),
            Some(TrayMenuEvent::Pause)
        );
        assert_eq!(menu_event(0, false), None);
        assert_eq!(menu_event(99, true), None);
        // Every menu id is distinct and none is "no selection".
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        assert!(!ids.contains(&0));
    }

    #[test]
    fn visibility_message_is_in_wm_app_range() {
        const {
            assert!(TRAY_VISIBILITY_MESSAGE >= WM_APP);
        }
        assert_ne!(TRAY_VISIBILITY_MESSAGE, TRAY_CALLBACK_MESSAGE);
    }

    #[test]
    fn first_run_balloon_text_matches_the_document() {
        assert_eq!(FIRST_RUN_BALLOON_TITLE, "Loop4Win is running");
        assert_eq!(
            FIRST_RUN_BALLOON_MESSAGE,
            "Hold RAlt and drag to choose a window action. Right-click the tray icon for settings."
        );
        let hwnd = HWND(0x1234 as *mut c_void);
        let nid = balloon_notify_data(hwnd, FIRST_RUN_BALLOON_TITLE, FIRST_RUN_BALLOON_MESSAGE);
        assert_eq!(nid.uFlags, NIF_INFO);
        assert_eq!(nid.dwInfoFlags, NIIF_INFO);
        assert_eq!(balloon_text(&nid.szInfoTitle), FIRST_RUN_BALLOON_TITLE);
        assert_eq!(balloon_text(&nid.szInfo), FIRST_RUN_BALLOON_MESSAGE);
    }

    #[test]
    fn set_paused_flips_the_menu_state() {
        let handle = TrayHandle {
            hwnd: 0,
            thread_id: 0,
            paused: Arc::new(AtomicBool::new(false)),
            accent: Arc::new(AtomicU32::new(TRAY_DEFAULT_ACCENT_ARGB)),
            thread: None,
        };
        assert!(!handle.is_paused());
        handle.set_paused(true);
        assert!(handle.is_paused());
        handle.set_paused(false);
        assert!(!handle.is_paused());
    }

    #[test]
    fn accent_message_is_in_wm_app_range_and_distinct() {
        const {
            assert!(TRAY_ACCENT_MESSAGE >= WM_APP);
        }
        assert_ne!(TRAY_ACCENT_MESSAGE, TRAY_CALLBACK_MESSAGE);
        assert_ne!(TRAY_ACCENT_MESSAGE, TRAY_VISIBILITY_MESSAGE);
        assert_eq!(TRAY_DEFAULT_ACCENT_ARGB, 0xFFB6_5CEB);
        assert_eq!(TRAY_DEFAULT_ACCENT_ARGB, crate::brand::BRAND_ACCENT_ARGB);
    }

    #[test]
    fn set_accent_updates_the_shared_accent_and_tolerates_shutdown() {
        let accent = Arc::new(AtomicU32::new(TRAY_DEFAULT_ACCENT_ARGB));
        let handle = TrayHandle {
            hwnd: 0,
            thread_id: 0,
            paused: Arc::new(AtomicBool::new(false)),
            accent: Arc::clone(&accent),
            thread: None,
        };
        handle.set_accent(0xFF11_2233);
        assert_eq!(accent.load(Ordering::SeqCst), 0xFF11_2233);
    }

    #[test]
    fn rgba_to_bgra_swaps_red_and_blue_keeping_alpha() {
        let rgba = [0x10, 0x20, 0x30, 0x40, 0xAA, 0xBB, 0xCC, 0xFF];
        assert_eq!(
            rgba_to_bgra(&rgba),
            vec![0x30, 0x20, 0x10, 0x40, 0xCC, 0xBB, 0xAA, 0xFF]
        );
        assert!(rgba_to_bgra(&[]).is_empty());
    }

    #[test]
    fn brand_hicon_can_be_created_for_the_brand_accent() {
        // Pure Win32 GDI/USER call: works without a visible window station and
        // proves the generated 32x32 HICON path is valid.
        let Some(icon) = create_brand_hicon(TRAY_ICON_SIZE, TRAY_DEFAULT_ACCENT_ARGB) else {
            panic!("create_brand_hicon returned None");
        };
        assert!(!icon.0.is_null());
        let _ = unsafe { DestroyIcon(icon) };
        assert!(create_brand_hicon(0, TRAY_DEFAULT_ACCENT_ARGB).is_none());
    }
}
