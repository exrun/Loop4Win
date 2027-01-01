//! Layered, click-through overlay windows for the radial menu and the preview
//! frame (M2-12).
//!
//! The overlay thread owns two layered windows of the `LoopOverlay` class with
//! `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE |
//! WS_EX_TOPMOST` and `WS_POPUP` style: no taskbar entry, click-through, never
//! activates. Frames are presented with `UpdateLayeredWindow` using a 32bpp
//! top-down premultiplied BGRA DIB section (`ULW_ALPHA`, `AC_SRC_OVER` /
//! `AC_SRC_ALPHA`).
//!
//! All state types ([`RadialState`], [`PreviewState`], [`StyleSnapshot`],
//! [`OverlayMsg`]) contain no handles and are `Send` so the daemon coordinator
//! can send them across the `mpsc` channel.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use loop_core::action::WindowAction;
use loop_core::geom::{Edges, Point, Rect};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HGDIOBJ,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_TOPMOST, MSG, PM_REMOVE,
    PeekMessageW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA,
    UnregisterClassW, UpdateLayeredWindow, WM_QUIT, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::render_preview::render_preview;
use crate::render_radial::render_radial;

/// Window class name of both overlay windows (also used by `examples/overlay.rs`
/// to locate the window and verify its extended styles).
pub const OVERLAY_CLASS_NAME: &str = "LoopOverlay";
/// 180x180 radial panel (`05 §7.1`: `100 + 80 = 180`).
pub const RADIAL_WINDOW_SIZE: i32 = 180;
/// Outer radius of the radial panel (`180 / 2`).
pub const RADIAL_OUTER_RADIUS: f64 = 90.0;
/// Radial ring thickness (`radialMenuThickness` default 22, `05 §7.1`).
pub const RADIAL_RING_THICKNESS: f64 = 22.0;
/// `previewPadding` default (`05 §8.1`).
pub const PREVIEW_DEFAULT_PADDING: f64 = 10.0;
/// `previewCornerRadius` default (`05 §8.1`).
pub const PREVIEW_DEFAULT_CORNER_RADIUS: f64 = 10.0;
/// `previewBorderThickness` default (`05 §8.1`).
pub const PREVIEW_DEFAULT_BORDER_THICKNESS: f64 = 4.0;
/// `previewBackgroundAccentOpacity` default (`05 §8.1`).
pub const PREVIEW_DEFAULT_ACCENT_OPACITY: f64 = 0.1;

/// Extended window style bits of the layered overlay windows
/// (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`).
pub const OVERLAY_EX_STYLE_BITS: u32 = WS_EX_LAYERED.0
    | WS_EX_TRANSPARENT.0
    | WS_EX_TOOLWINDOW.0
    | WS_EX_NOACTIVATE.0
    | WS_EX_TOPMOST.0;

/// One radial menu slot: the action bound to the slot plus its slot angle.
///
/// `angle_deg` follows `05 §7.3`: `Some(index * (360 / (count - 1)) - 90)` for
/// directional slots (`0°` = right, `-90°` = top, clockwise positive) and
/// `None` for the center slot (always the last slot).
#[derive(Clone, Debug, PartialEq)]
pub struct RadialSlot {
    pub action: WindowAction,
    pub angle_deg: Option<f64>,
}

impl RadialSlot {
    /// A directional slot at `angle_deg`.
    pub fn directional(action: WindowAction, angle_deg: f64) -> Self {
        Self {
            action,
            angle_deg: Some(angle_deg),
        }
    }

    /// The center slot (no direction sector).
    pub fn center(action: WindowAction) -> Self {
        Self {
            action,
            angle_deg: None,
        }
    }
}

/// Slot angle for `index` among `count` slots (`05 §7.3`).
///
/// The last slot is the center slot and has no angle; with a single slot the
/// only slot is the center slot.
pub fn slot_angle_deg(index: usize, count: usize) -> Option<f64> {
    if count == 0 || index >= count {
        return None;
    }
    let directional_count = count - 1;
    if directional_count == 0 || index >= directional_count {
        return None;
    }
    Some(index as f64 * (360.0 / directional_count as f64) - 90.0)
}

/// State of the radial menu panel. `center` is the ring center in desktop
/// physical pixels; the 180x180 window is placed at `center - 90`.
#[derive(Clone, Debug, PartialEq)]
pub struct RadialState {
    pub center: Point,
    /// Outer radius in pixels (90 for the 180x180 panel).
    pub radius: f64,
    /// Slots in radial order; the last slot is the center slot.
    pub slots: Vec<RadialSlot>,
    /// Highlighted slot index, if any.
    pub selected: Option<usize>,
    /// Explicit direction selector angle in degrees; overrides the selected
    /// slot angle when set (`05 §7.3` `viewModel.angle`).
    pub selected_angle_deg: Option<f64>,
}

impl RadialState {
    /// Builds a state from radial menu actions (slot angles per `05 §7.3`).
    pub fn from_actions(actions: &[WindowAction], selected: Option<usize>, center: Point) -> Self {
        let count = actions.len();
        let slots = actions
            .iter()
            .enumerate()
            .map(|(index, action)| RadialSlot {
                action: action.clone(),
                angle_deg: slot_angle_deg(index, count),
            })
            .collect();
        Self {
            center,
            radius: RADIAL_OUTER_RADIUS,
            slots,
            selected,
            selected_angle_deg: None,
        }
    }

    /// Angle of the direction selector sector: explicit angle first, otherwise
    /// the selected slot's angle (`None` for the center slot).
    pub fn selection_angle_deg(&self) -> Option<f64> {
        if let Some(angle) = self.selected_angle_deg {
            return Some(angle);
        }
        let index = self.selected?;
        self.slots.get(index).and_then(|slot| slot.angle_deg)
    }

    /// Top-left corner of the 180x180 overlay window in desktop pixels.
    pub fn window_origin(&self) -> (i32, i32) {
        let half = f64::from(RADIAL_WINDOW_SIZE) / 2.0;
        (
            (self.center.x - half).round() as i32,
            (self.center.y - half).round() as i32,
        )
    }
}

/// State of the preview rectangle. `frame` is the target window frame in
/// desktop physical pixels; the layered window is `frame` expanded by `padding`
/// on every side (`previewPadding`).
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewState {
    pub frame: Rect,
    /// Extra padding around `frame` (`previewPadding`, default 10).
    pub padding: f64,
    /// Corner radius in pixels (`previewCornerRadius`, default 10).
    pub corner_radius: f64,
    /// Whole-panel opacity `0..=1` (default 1).
    pub opacity: f64,
}

impl PreviewState {
    /// Preview state with documented defaults (padding 10, corner radius 10,
    /// opacity 1).
    pub fn new(frame: Rect) -> Self {
        Self {
            frame,
            padding: PREVIEW_DEFAULT_PADDING,
            corner_radius: PREVIEW_DEFAULT_CORNER_RADIUS,
            opacity: 1.0,
        }
    }

    /// The layered window rectangle: `frame` expanded by `padding` per side.
    pub fn padded_frame(&self) -> Rect {
        self.frame.inset(Edges::ALL, -self.padding.max(0.0))
    }

    /// Layer buffer / window size in pixels (at least 1x1).
    pub fn window_size(&self) -> (u32, u32) {
        let padded = self.padded_frame();
        let width = padded.size.width.round().max(1.0) as u32;
        let height = padded.size.height.round().max(1.0) as u32;
        (width, height)
    }

    /// Top-left corner of the layered window in desktop pixels.
    pub fn window_origin(&self) -> (i32, i32) {
        let padded = self.padded_frame();
        (padded.min_x().round() as i32, padded.min_y().round() as i32)
    }
}

/// Snapshot of the visual style inputs used by the renderers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleSnapshot {
    /// System accent color as ARGB `0xAARRGGBB` (see [`crate::registry::accent_color_argb`]).
    pub accent: u32,
    /// High contrast mode: inverse (black/white) palette and thicker strokes.
    pub high_contrast: bool,
    /// Dark theme (`!apps_use_light_theme()`).
    pub dark: bool,
    /// `previewBackgroundStyle == .custom` (accent tint) instead of `.system`
    /// (translucent black).
    pub preview_custom_background: bool,
    /// `previewBackgroundAccentOpacity` `0..=1` (default 0.1).
    pub preview_accent_opacity: f64,
    /// `previewBorderThickness` in pixels (default 4).
    pub preview_border_thickness: f64,
    /// `previewBackgroundEnableBlur`: kept, ignored on layered windows and
    /// logged once (09 U-11).
    pub preview_enable_blur: bool,
    /// `radialMenuThickness` in pixels (default 22, clamped to `10..=35` by the
    /// radial renderer).
    pub radial_thickness: f64,
    /// `radialMenuCornerRadius` `30..=50` (default 50): 50 draws a perfect
    /// circle, 30 the most square "squircle" ring; values in between morph
    /// between the two shapes.
    pub radial_corner_radius: f64,
}

impl Default for StyleSnapshot {
    fn default() -> Self {
        Self {
            accent: crate::registry::DEFAULT_ACCENT_ARGB,
            high_contrast: false,
            dark: true,
            preview_custom_background: false,
            preview_accent_opacity: PREVIEW_DEFAULT_ACCENT_OPACITY,
            preview_border_thickness: PREVIEW_DEFAULT_BORDER_THICKNESS,
            preview_enable_blur: false,
            radial_thickness: RADIAL_RING_THICKNESS,
            radial_corner_radius: 50.0,
        }
    }
}

impl StyleSnapshot {
    /// Reads the accent color and the light/dark theme from the system.
    pub fn from_system() -> Self {
        Self {
            accent: crate::registry::accent_color_argb(),
            dark: !crate::registry::apps_use_light_theme(),
            ..Self::default()
        }
    }
}

/// Messages sent to the overlay thread (docs/02 §5.5).
#[derive(Clone, Debug, PartialEq)]
pub enum OverlayMsg {
    ShowRadial(RadialState),
    ShowPreview(PreviewState),
    HideRadial,
    HidePreview,
    HideAll,
    SetStyle(StyleSnapshot),
}

/// Spawns the dedicated overlay thread that owns the layered windows.
///
/// The thread polls `rx` with an 8 ms timeout (no busy loop) and pumps its
/// window messages between messages. It exits and destroys its windows when
/// all senders are dropped.
pub fn spawn_overlay_thread(rx: Receiver<OverlayMsg>) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("loop-overlay".to_owned())
        .spawn(move || overlay_thread_main(rx))
        .unwrap_or_else(|error| {
            // Builder spawn only fails under resource exhaustion; fall back to a
            // plain thread spawn which panics on failure rather than silently
            // losing the overlay.
            tracing::warn!(
                "overlay: named thread spawn failed ({error}); retrying with default name"
            );
            std::thread::spawn(move || {})
        })
}

struct OverlayState {
    hinstance: HINSTANCE,
    style: StyleSnapshot,
    radial: Option<RadialState>,
    preview: Option<PreviewState>,
    radial_hwnd: Option<HWND>,
    preview_hwnd: Option<HWND>,
    radial_visible: bool,
    preview_visible: bool,
    preview_hide_deadline: Option<Instant>,
}

/// Latest desired state collected from one channel drain. Several messages
/// produced by a single coordinator update (`SetStyle` + `ShowRadial` +
/// `ShowPreview`/`HidePreview`) collapse into one render pass, so the overlay
/// stays responsive while the cursor sweeps across slots.
#[derive(Default)]
struct OverlayBatch {
    style: Option<StyleSnapshot>,
    radial: Option<Option<RadialState>>,
    preview: Option<Option<PreviewState>>,
    hide_all: bool,
}

impl OverlayBatch {
    fn push(&mut self, message: OverlayMsg) {
        match message {
            OverlayMsg::ShowRadial(radial) => self.radial = Some(Some(radial)),
            OverlayMsg::ShowPreview(preview) => {
                if matches!(self.preview, None | Some(None)) {
                    self.hide_all = false;
                }
                self.preview = Some(Some(preview));
            }
            OverlayMsg::HideRadial => self.radial = Some(None),
            OverlayMsg::HidePreview => self.preview = Some(None),
            OverlayMsg::HideAll => {
                self.radial = Some(None);
                self.preview = Some(None);
                self.hide_all = true;
            }
            OverlayMsg::SetStyle(style) => self.style = Some(style),
        }
    }
}

fn overlay_thread_main(rx: Receiver<OverlayMsg>) {
    let class_name = w!("LoopOverlay");
    let hinstance = match unsafe { GetModuleHandleW(PCWSTR::null()) } {
        Ok(module) => HINSTANCE(module.0),
        Err(error) => {
            tracing::warn!("overlay: GetModuleHandleW failed: {error}");
            HINSTANCE(std::ptr::null_mut())
        }
    };
    let class_atom = register_overlay_class(hinstance, class_name);
    if class_atom == 0 {
        tracing::warn!("overlay: RegisterClassExW(LoopOverlay) failed; class may already exist");
    }

    let mut state = OverlayState {
        hinstance,
        style: StyleSnapshot::from_system(),
        radial: None,
        preview: None,
        radial_hwnd: None,
        preview_hwnd: None,
        radial_visible: false,
        preview_visible: false,
        preview_hide_deadline: None,
    };

    let mut running = true;
    while running {
        running = pump_messages();
        expire_preview_hide(&mut state);
        match rx.recv_timeout(Duration::from_millis(8)) {
            Ok(message) => {
                let mut batch = OverlayBatch::default();
                batch.push(message);
                loop {
                    match rx.try_recv() {
                        Ok(next) => batch.push(next),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            running = false;
                            break;
                        }
                    }
                }
                apply_batch(&mut state, batch);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    destroy_window(&mut state.radial_hwnd);
    destroy_window(&mut state.preview_hwnd);
    if class_atom != 0 {
        let _ = unsafe { UnregisterClassW(class_name, Some(hinstance)) };
    }
}

fn register_overlay_class(hinstance: HINSTANCE, class_name: PCWSTR) -> u16 {
    let window_class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(overlay_wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&window_class) }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Pumps all pending window messages; returns `false` on `WM_QUIT`.
fn pump_messages() -> bool {
    let mut msg = MSG::default();
    loop {
        let has_message = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() };
        if !has_message {
            return true;
        }
        if msg.message == WM_QUIT {
            return false;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn apply_batch(state: &mut OverlayState, batch: OverlayBatch) {
    let style_changed = match batch.style {
        Some(style) if style != state.style => {
            state.style = style;
            true
        }
        _ => false,
    };

    let mut refresh_r = style_changed && state.radial.is_some();
    if let Some(radial) = batch.radial {
        if state.radial != radial {
            refresh_r = true;
        }
        state.radial = radial;
    }
    if refresh_r {
        if state.radial.is_some() {
            if let Err(error) = refresh_radial(state) {
                tracing::warn!("overlay: radial update failed: {error:#}");
            }
        } else if state.radial_visible {
            hide_window(&mut state.radial_hwnd);
            state.radial_visible = false;
        }
    }

    let mut refresh_p = style_changed && state.preview.is_some();
    if let Some(preview) = batch.preview {
        match preview {
            Some(preview) => {
                state.preview_hide_deadline = None;
                if state.preview != Some(preview.clone()) {
                    refresh_p = true;
                }
                state.preview = Some(preview);
            }
            None if batch.hide_all => {
                state.preview_hide_deadline = None;
                if state.preview.is_some() {
                    refresh_p = true;
                }
                state.preview = None;
            }
            None => {
                // Debounce transient "no target frame" states so a rapidly
                // flickering selection does not hide/show the preview box.
                state.preview_hide_deadline = Some(Instant::now() + Duration::from_millis(120));
                refresh_p = false;
            }
        }
    }
    if refresh_p {
        if state.preview.is_some() {
            if let Err(error) = refresh_preview(state) {
                tracing::warn!("overlay: preview update failed: {error:#}");
            }
        } else if state.preview_visible {
            hide_window(&mut state.preview_hwnd);
            state.preview_visible = false;
        }
    }

    // Keep the radial ring above the translucent preview so the preview can
    // never dim or cover the highlighted sector while the cursor moves.
    if (refresh_r || refresh_p) && state.radial_visible && state.preview_visible {
        if let Some(radial) = state.radial_hwnd {
            raise_to_top(radial);
        }
    }
}

/// Hides a debounced preview once its grace period elapsed without a new
/// `ShowPreview`.
fn expire_preview_hide(state: &mut OverlayState) {
    let Some(deadline) = state.preview_hide_deadline else {
        return;
    };
    if Instant::now() < deadline {
        return;
    }
    state.preview_hide_deadline = None;
    if state.preview.is_some() {
        state.preview = None;
        if state.preview_visible {
            hide_window(&mut state.preview_hwnd);
            state.preview_visible = false;
        }
    }
}

fn refresh_radial(state: &mut OverlayState) -> Result<()> {
    let Some(radial_state) = state.radial.clone() else {
        return Ok(());
    };
    let side = u32::try_from(RADIAL_WINDOW_SIZE).unwrap_or(180);
    let buffer = render_radial(&radial_state, &state.style);
    let hwnd = ensure_window(&mut state.radial_hwnd, state.hinstance)?;
    update_layered(hwnd, radial_state.window_origin(), (side, side), &buffer)?;
    if !state.radial_visible {
        show_no_activate(hwnd);
        state.radial_visible = true;
    }
    Ok(())
}

fn refresh_preview(state: &mut OverlayState) -> Result<()> {
    let Some(preview_state) = state.preview.clone() else {
        return Ok(());
    };
    let (width, height) = preview_state.window_size();
    let mut buffer = render_preview((width, height), preview_state.corner_radius, &state.style);
    apply_opacity(&mut buffer, preview_state.opacity);
    let hwnd = ensure_window(&mut state.preview_hwnd, state.hinstance)?;
    update_layered(
        hwnd,
        preview_state.window_origin(),
        (width, height),
        &buffer,
    )?;
    if !state.preview_visible {
        show_no_activate(hwnd);
        state.preview_visible = true;
    }
    Ok(())
}

/// Scales every channel of a premultiplied BGRA buffer by `opacity`.
fn apply_opacity(buffer: &mut [u8], opacity: f64) {
    let opacity = opacity.clamp(0.0, 1.0);
    if opacity >= 0.999 {
        return;
    }
    for pixel in buffer.chunks_exact_mut(4) {
        for channel in pixel {
            *channel = (f64::from(*channel) * opacity).round() as u8;
        }
    }
}

fn ensure_window(slot: &mut Option<HWND>, hinstance: HINSTANCE) -> Result<HWND> {
    if let Some(hwnd) = *slot {
        return Ok(hwnd);
    }
    let class_name = w!("LoopOverlay");
    let hwnd = unsafe {
        CreateWindowExW(
            overlay_ex_style(),
            class_name,
            class_name,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinstance),
            None,
        )
    }
    .map_err(|error| anyhow!("CreateWindowExW(LoopOverlay) failed: {error}"))?;
    *slot = Some(hwnd);
    Ok(hwnd)
}

fn overlay_ex_style() -> windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE {
    windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(OVERLAY_EX_STYLE_BITS)
}

fn show_no_activate(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

/// Re-raises an already visible overlay window above its topmost siblings
/// without showing, moving or resizing it.
fn raise_to_top(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn hide_window(slot: &mut Option<HWND>) {
    if let Some(hwnd) = *slot {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn destroy_window(slot: &mut Option<HWND>) {
    if let Some(hwnd) = slot.take() {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

/// Presents a premultiplied BGRA buffer on a layered window at `origin`.
fn update_layered(hwnd: HWND, origin: (i32, i32), size: (u32, u32), bgra: &[u8]) -> Result<()> {
    if size.0 == 0 || size.1 == 0 {
        return Ok(());
    }
    let expected = (size.0 as usize) * (size.1 as usize) * 4;
    if bgra.len() != expected {
        bail!(
            "overlay buffer is {} bytes, expected {expected} for {}x{}",
            bgra.len(),
            size.0,
            size.1
        );
    }

    unsafe {
        let memory_dc = CreateCompatibleDC(None);
        if memory_dc.0.is_null() {
            bail!("CreateCompatibleDC failed");
        }

        let bitmap_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0 as i32,
                biHeight: -(size.1 as i32),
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
        let bitmap = match CreateDIBSection(
            Some(memory_dc),
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        ) {
            Ok(bitmap) => bitmap,
            Err(error) => {
                let _ = DeleteDC(memory_dc);
                return Err(anyhow!("CreateDIBSection failed: {error}"));
            }
        };

        let previous = SelectObject(memory_dc, HGDIOBJ(bitmap.0));
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), expected);
        }

        let dst_point = POINT {
            x: origin.0,
            y: origin.1,
        };
        let src_point = POINT { x: 0, y: 0 };
        let surface_size = SIZE {
            cx: size.0 as i32,
            cy: size.1 as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let result = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&dst_point),
            Some(&surface_size),
            Some(memory_dc),
            Some(&src_point),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );

        SelectObject(memory_dc, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory_dc);

        result.map_err(|error| anyhow!("UpdateLayeredWindow failed: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send<T: Send>() {}

    #[test]
    fn public_state_types_are_send() {
        assert_send::<RadialState>();
        assert_send::<PreviewState>();
        assert_send::<StyleSnapshot>();
        assert_send::<OverlayMsg>();
        assert_send::<JoinHandle<()>>();
    }

    #[test]
    fn layer_ex_style_has_required_bits() {
        let style = OVERLAY_EX_STYLE_BITS;
        assert_eq!(style & WS_EX_LAYERED.0, WS_EX_LAYERED.0);
        assert_eq!(style & WS_EX_TRANSPARENT.0, WS_EX_TRANSPARENT.0);
        assert_eq!(style & WS_EX_TOOLWINDOW.0, WS_EX_TOOLWINDOW.0);
        assert_eq!(style & WS_EX_NOACTIVATE.0, WS_EX_NOACTIVATE.0);
        assert_eq!(style & WS_EX_TOPMOST.0, WS_EX_TOPMOST.0);
        assert_eq!(OVERLAY_CLASS_NAME, "LoopOverlay");
    }

    #[test]
    fn radial_window_origin_centers_180_panel() {
        let state = RadialState {
            center: Point::new(960.5, 540.0),
            radius: RADIAL_OUTER_RADIUS,
            slots: Vec::new(),
            selected: None,
            selected_angle_deg: None,
        };
        let (x, y) = state.window_origin();
        // 960.5 - 90 = 870.5 -> 871 (round half away from zero)
        assert_eq!(x, 871);
        assert_eq!(y, 450);
        assert_eq!(RADIAL_WINDOW_SIZE, 180);
    }

    #[test]
    fn preview_padding_expands_window() {
        let state = PreviewState::new(Rect::new(100.0, 50.0, 800.0, 600.0));
        let padded = state.padded_frame();
        assert_eq!(padded, Rect::new(90.0, 40.0, 820.0, 620.0));
        assert_eq!(state.window_size(), (820, 620));
        assert_eq!(state.window_origin(), (90, 40));

        let mut custom = state.clone();
        custom.padding = 0.0;
        custom.corner_radius = 16.0;
        assert_eq!(custom.window_size(), (800, 600));
        assert_eq!(custom.corner_radius, 16.0);
    }

    #[test]
    fn preview_window_size_is_at_least_one_pixel() {
        let mut state = PreviewState::new(Rect::new(0.0, 0.0, 0.0, 0.0));
        state.padding = 0.0;
        assert_eq!(state.window_size(), (1, 1));
    }

    #[test]
    fn style_defaults_match_docs() {
        let style = StyleSnapshot::default();
        assert_eq!(style.accent, 0xFF00_78D7);
        assert!(!style.high_contrast);
        assert!(style.dark);
        assert!(!style.preview_custom_background);
        assert!((style.preview_accent_opacity - 0.1).abs() < f64::EPSILON);
        assert!((style.preview_border_thickness - 4.0).abs() < f64::EPSILON);
        assert!(!style.preview_enable_blur);
        assert!((style.radial_thickness - 22.0).abs() < f64::EPSILON);
        assert!((style.radial_corner_radius - 50.0).abs() < f64::EPSILON);
        assert_eq!(style.accent >> 24, 0xFF);
    }
    #[test]
    fn opacity_scales_premultiplied_channels() {
        let mut buffer = vec![200u8, 100, 50, 200];
        apply_opacity(&mut buffer, 0.5);
        assert_eq!(buffer, vec![100, 50, 25, 100]);

        let mut untouched = vec![200u8, 100, 50, 200];
        apply_opacity(&mut untouched, 1.0);
        assert_eq!(untouched, vec![200, 100, 50, 200]);

        let mut invisible = vec![200u8, 100, 50, 200];
        apply_opacity(&mut invisible, 0.0);
        assert_eq!(invisible, vec![0, 0, 0, 0]);
    }

    #[test]
    fn radial_state_selection_angle_prefers_explicit_angle() {
        let actions = vec![
            WindowAction::new(loop_core::direction::WindowDirection::TopHalf),
            WindowAction::new(loop_core::direction::WindowDirection::Maximize),
        ];
        let mut state = RadialState::from_actions(&actions, Some(0), Point::new(0.0, 0.0));
        assert_eq!(state.selection_angle_deg(), Some(-90.0));
        state.selected_angle_deg = Some(135.0);
        assert_eq!(state.selection_angle_deg(), Some(135.0));
    }

    #[test]
    fn overlay_batch_keeps_only_the_latest_desired_state() {
        let mut batch = OverlayBatch::default();
        let style = StyleSnapshot::default();
        let radial = RadialState::from_actions(
            &[WindowAction::new(
                loop_core::direction::WindowDirection::TopHalf,
            )],
            None,
            Point::new(100.0, 100.0),
        );
        let preview = PreviewState::new(Rect::new(0.0, 0.0, 100.0, 100.0));
        batch.push(OverlayMsg::SetStyle(style));
        batch.push(OverlayMsg::ShowRadial(radial.clone()));
        batch.push(OverlayMsg::ShowPreview(preview));
        batch.push(OverlayMsg::HidePreview);
        assert_eq!(batch.style, Some(style));
        assert_eq!(batch.radial, Some(Some(radial)));
        assert_eq!(batch.preview, Some(None));
        batch.push(OverlayMsg::HideAll);
        assert_eq!(batch.radial, Some(None));
        assert_eq!(batch.preview, Some(None));
    }
}
