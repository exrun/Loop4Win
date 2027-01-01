//! Precision Touchpad Raw Input (`RegisterRawInputDevices` + `WM_INPUT`).
//!
//! Spec: `docs/05-input-ui.md` §5.11, `docs/07` M6-1.
//!
//! # Threading model
//!
//! * **Raw input thread** (`loop-raw-input`): creates a hidden window, registers
//!   the HID top-level collection usage page `0x0D` / usage `0x05`
//!   (Touch Pad) with `RIDEV_INPUTSINK` so reports arrive while another app is
//!   in the foreground, and runs its own `GetMessageW` pump. `WM_INPUT` is
//!   handled inline in the loop (the window procedure is never called), so the
//!   thread owns every piece of state: the user handler, the device names and
//!   the HID report descriptors.
//! * The handler runs on that thread and must not block; the daemon only
//!   decodes the report and `send`s a `DaemonMsg`.
//!
//! # HID report descriptor
//!
//! `GetRawInputData` only yields the raw input report; the field layout comes
//! from the HID report descriptor. It is read from the device's registry key
//! (`SYSTEM\CurrentControlSet\Enum\HID\<instance>\Device Parameters`,
//! `Report Descriptor`), the documented location Windows keeps it in, and
//! handed to the handler once per device. Without a descriptor no report can be
//! decoded (`raw_input` in `loop-app` logs and ignores the device).

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use anyhow::{Result, anyhow, bail};
use windows::Win32::Foundation::{ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetMessageW, MSG, PostMessageW,
    RegisterClassExW, UnregisterClassW, WM_CLOSE, WM_INPUT, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};

/// HID usage page of digitizers (`0x0D`).
pub const HID_USAGE_PAGE_DIGITIZER: u16 = 0x0D;
/// HID usage of a touch pad inside the digitizer page (`0x05`).
pub const HID_USAGE_TOUCHPAD: u16 = 0x05;
/// Class name of the hidden raw input window.
pub const RAW_INPUT_CLASS: &str = "LoopRawInputWindow";

/// `RIDEV_INPUTSINK`: receive input even when this process is in the background.
const RIDEV_INPUTSINK: u32 = 0x0000_0100;
/// `RIM_TYPEHID`: the raw input handle carries a `RAWHID` report.
const RIM_TYPEHID: u32 = 2;
/// `RID_INPUT`.
const RID_INPUT: u32 = 0x1000_0003;
/// `RIDI_DEVICENAME`.
const RIDI_DEVICENAME: u32 = 0x2000_0007;
/// `RAWINPUTHEADER`: `dwType(4) + dwSize(4) + hDevice(ptr) + wParam(usize)`.
const RAWINPUT_HEADER_SIZE: usize = 8 + 2 * std::mem::size_of::<usize>();
/// Offset of `RAWINPUTHEADER::hDevice`.
const RAWINPUT_DEVICE_OFFSET: usize = 8;
/// `UINT(-1)`: `GetRawInputData` / `GetRawInputDeviceInfoW` failure.
const RAW_INPUT_ERROR: u32 = u32::MAX;

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct RawInputDevice {
    usage_page: u16,
    usage: u16,
    flags: u32,
    target: HWND,
}

// The `windows` crate gates raw input behind the `Win32_UI_Input` feature,
// which is not enabled for `loop-win`; the three `user32` entry points are
// declared directly (same approach as `winevent.rs`).
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterRawInputDevices(devices: *const RawInputDevice, count: u32, size: u32) -> i32;
    fn GetRawInputData(
        raw: *mut c_void,
        command: u32,
        data: *mut c_void,
        size: *mut u32,
        header_size: u32,
    ) -> u32;
    fn GetRawInputDeviceInfoW(
        device: *mut c_void,
        command: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> u32;
}

/// One raw HID input report (or the first chunk of one) from a touchpad.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawInputReport {
    /// Device interface path (`RIDI_DEVICENAME`), e.g.
    /// `\\?\HID#VID_XXXX&PID_YYYY&Col01#...`.
    pub device: String,
    /// The `RAWHID` bytes: the input report, prefixed by its report ID when the
    /// device declares report IDs.
    pub data: Vec<u8>,
    /// The device's HID report descriptor, set on the first report of a device
    /// when it could be read from the registry.
    pub descriptor: Option<Vec<u8>>,
}

/// Class name of the hidden raw input window as a wide string.
const RAW_INPUT_CLASS_W: PCWSTR = w!("LoopRawInputWindow");
/// Splits a `GetRawInputData(RID_INPUT)` buffer into the device handle and its
/// `RAWHID` reports (`dwCount` chunks of `dwSizeHid` bytes). `None` when the
/// buffer is not a HID input or is truncated.
pub fn split_raw_input(buffer: &[u8]) -> Option<(isize, Vec<&[u8]>)> {
    let device = buffer.get(RAWINPUT_DEVICE_OFFSET..RAWINPUT_DEVICE_OFFSET + size_of::<isize>())?;
    let kind = u32::from_le_bytes(buffer.get(0..4)?.try_into().ok()?);
    if kind != RIM_TYPEHID {
        return None;
    }
    let device = isize::from_le_bytes(device.try_into().ok()?);
    let hid = buffer.get(RAWINPUT_HEADER_SIZE..)?;
    let size_hid = u32::from_le_bytes(hid.get(0..4)?.try_into().ok()?) as usize;
    let count = u32::from_le_bytes(hid.get(4..8)?.try_into().ok()?) as usize;
    if size_hid == 0 || count == 0 {
        return None;
    }
    let data = hid.get(8..)?;
    let needed = size_hid.checked_mul(count)?;
    if data.len() < needed {
        return None;
    }
    Some((device, data[..needed].chunks_exact(size_hid).collect()))
}

/// Registry key that holds the report descriptor of a raw input HID device:
/// `\\?\HID#VID_..&PID_..&Col01#<instance>#{guid}` maps to
/// `SYSTEM\CurrentControlSet\Enum\HID\VID_..&PID_..&Col01\<instance>\Device Parameters`.
pub fn descriptor_key_path(device_name: &str) -> Option<String> {
    let trimmed = device_name.strip_prefix(r"\\?\").unwrap_or(device_name);
    let mut parts: Vec<&str> = trimmed.split('#').filter(|part| !part.is_empty()).collect();
    if parts.last().is_some_and(|part| part.starts_with('{')) {
        parts.pop();
    }
    if parts.len() != 3 {
        return None;
    }
    Some(format!(
        "SYSTEM\\CurrentControlSet\\Enum\\{}\\{}\\{}\\Device Parameters",
        parts[0], parts[1], parts[2]
    ))
}

fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads the `Report Descriptor` (REG_BINARY) of a HID device from the registry.
fn report_descriptor(device_name: &str) -> Option<Vec<u8>> {
    let path = descriptor_key_path(device_name)?;
    let subkey = to_wide(&path);
    let mut key = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_READ,
            &mut key,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let name = to_wide("Report Descriptor");
    let mut value_type = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut value_type),
            None,
            Some(&mut size),
        )
    };
    let descriptor = if status == ERROR_SUCCESS && value_type == REG_BINARY && size > 0 {
        let mut buffer = vec![0u8; size as usize];
        let status = unsafe {
            RegQueryValueExW(
                key,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut value_type),
                Some(buffer.as_mut_ptr()),
                Some(&mut size),
            )
        };
        if status == ERROR_SUCCESS && value_type == REG_BINARY {
            buffer.truncate((size as usize).min(buffer.len()));
            Some(buffer)
        } else {
            None
        }
    } else {
        None
    };
    let _ = unsafe { RegCloseKey(key) };
    descriptor
}

/// One device the thread has seen.
struct DeviceEntry {
    name: String,
    descriptor_sent: bool,
}

struct ThreadState<H: FnMut(RawInputReport)> {
    handler: H,
    devices: HashMap<isize, DeviceEntry>,
}

impl<H: FnMut(RawInputReport)> ThreadState<H> {
    fn handle_message(&mut self, lparam: LPARAM) {
        let raw = lparam.0 as *mut c_void;
        let mut size = 0u32;
        let status = unsafe {
            GetRawInputData(
                raw,
                RID_INPUT,
                std::ptr::null_mut(),
                &mut size,
                RAWINPUT_HEADER_SIZE as u32,
            )
        };
        if status == RAW_INPUT_ERROR || size == 0 {
            return;
        }
        let mut buffer = vec![0u8; size as usize];
        let status = unsafe {
            GetRawInputData(
                raw,
                RID_INPUT,
                buffer.as_mut_ptr().cast(),
                &mut size,
                RAWINPUT_HEADER_SIZE as u32,
            )
        };
        if status == RAW_INPUT_ERROR {
            return;
        }
        buffer.truncate((size as usize).min(buffer.len()));
        let Some((device, reports)) = split_raw_input(&buffer) else {
            return;
        };
        for (index, report) in reports.into_iter().enumerate() {
            let entry = self.devices.entry(device).or_insert_with(|| DeviceEntry {
                name: device_name(device).unwrap_or_default(),
                descriptor_sent: false,
            });
            let descriptor = if entry.descriptor_sent {
                None
            } else {
                entry.descriptor_sent = true;
                if entry.name.is_empty() {
                    entry.name = device_name(device).unwrap_or_default();
                }
                report_descriptor(&entry.name)
            };
            let device = entry.name.clone();
            let first = index == 0;
            (self.handler)(RawInputReport {
                device,
                data: report.to_vec(),
                descriptor: first.then_some(descriptor).flatten(),
            });
        }
    }
}

fn device_name(device: isize) -> Option<String> {
    let handle = device as *mut c_void;
    let mut size = 0u32;
    let status =
        unsafe { GetRawInputDeviceInfoW(handle, RIDI_DEVICENAME, std::ptr::null_mut(), &mut size) };
    if status == RAW_INPUT_ERROR || size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize];
    let status = unsafe {
        GetRawInputDeviceInfoW(
            handle,
            RIDI_DEVICENAME,
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status == RAW_INPUT_ERROR {
        return None;
    }
    while buffer.last() == Some(&0) {
        buffer.pop();
    }
    Some(String::from_utf16_lossy(&buffer))
}

/// Handle of the raw input thread. Dropping it closes the hidden window and
/// joins the thread.
pub struct RawInputTouchpad {
    hwnd: isize,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: the handle is a plain `HWND` value; posting `WM_CLOSE` to it from
// another thread is allowed by Win32.
unsafe impl Send for RawInputTouchpad {}

impl RawInputTouchpad {
    /// Registers the touchpad usage on a dedicated thread and delivers every
    /// report to `handler` (called on that thread, never blocking the daemon).
    pub fn spawn<H: FnMut(RawInputReport) + Send + 'static>(handler: H) -> Result<Self> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, String>>();
        let thread = thread::Builder::new()
            .name("loop-raw-input".to_owned())
            .spawn(move || raw_input_thread_main(handler, &ready_tx))
            .map_err(|error| anyhow!("failed to spawn the raw input thread: {error}"))?;
        match ready_rx.recv() {
            Ok(Ok(hwnd)) => Ok(Self {
                hwnd,
                thread_id: unsafe { GetCurrentThreadId() },
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                bail!("{error}");
            }
            Err(error) => {
                let _ = thread.join();
                Err(anyhow!(
                    "the raw input thread ended before it was ready: {error}"
                ))
            }
        }
    }

    /// Raw `HWND` value of the hidden window.
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Closes the hidden window and joins the thread.
    pub fn shutdown(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        if self.hwnd != 0 {
            let hwnd = HWND(self.hwnd as *mut c_void);
            self.hwnd = 0;
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        if let Some(thread) = self.thread.take()
            && unsafe { GetCurrentThreadId() } != self.thread_id
        {
            let _ = thread.join();
        }
    }
}

impl Drop for RawInputTouchpad {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

struct RawInputRuntime {
    hwnd: HWND,
    hinstance: HINSTANCE,
    class_name: PCWSTR,
}

impl Drop for RawInputRuntime {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
        let _ = unsafe { UnregisterClassW(self.class_name, Some(self.hinstance)) };
    }
}

/// Window procedure of the hidden window: `WM_INPUT` is handled in the message
/// loop, so every other message goes to `DefWindowProcW`.
unsafe extern "system" fn raw_input_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_window() -> Result<RawInputRuntime> {
    let class_name = RAW_INPUT_CLASS_W;
    let hinstance = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map(|module| HINSTANCE(module.0))
        .map_err(|error| anyhow!("GetModuleHandleW failed: {error}"))?;
    let window_class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(raw_input_wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name,
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&window_class) } == 0 {
        return Err(anyhow!(
            "RegisterClassExW({RAW_INPUT_CLASS}) failed: {}",
            windows::core::Error::from_win32()
        ));
    }
    match unsafe {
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
        Ok(hwnd) => Ok(RawInputRuntime {
            hwnd,
            hinstance,
            class_name,
        }),
        Err(error) => {
            let _ = unsafe { UnregisterClassW(class_name, Some(hinstance)) };
            Err(anyhow!(
                "CreateWindowExW({RAW_INPUT_CLASS}) failed: {error}"
            ))
        }
    }
}

fn register_touchpad(hwnd: HWND) -> Result<()> {
    let device = RawInputDevice {
        usage_page: HID_USAGE_PAGE_DIGITIZER,
        usage: HID_USAGE_TOUCHPAD,
        flags: RIDEV_INPUTSINK,
        target: hwnd,
    };
    let registered =
        unsafe { RegisterRawInputDevices(&device, 1, size_of::<RawInputDevice>() as u32) };
    if registered == 0 {
        bail!(
            "RegisterRawInputDevices(touchpad 0x0D/0x05) failed: {}",
            windows::core::Error::from_win32()
        );
    }
    Ok(())
}

fn raw_input_thread_main<H: FnMut(RawInputReport)>(
    handler: H,
    ready: &mpsc::Sender<Result<isize, String>>,
) {
    let runtime = match create_window() {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(format!("{error:#}")));
            return;
        }
    };
    if let Err(error) = register_touchpad(runtime.hwnd) {
        let _ = ready.send(Err(format!("{error:#}")));
        return;
    }
    let _ = ready.send(Ok(runtime.hwnd.0 as isize));

    let mut state = ThreadState {
        handler,
        devices: HashMap::new(),
    };
    let mut msg = MSG::default();
    loop {
        let status = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if status.0 <= 0 {
            break;
        }
        if msg.message == WM_INPUT {
            state.handle_message(msg.lParam);
            // `DefWindowProc` releases the raw input handle.
            let _ = unsafe { DefWindowProcW(msg.hwnd, msg.message, msg.wParam, msg.lParam) };
        } else if msg.message == WM_CLOSE {
            break;
        }
    }
    // `runtime` drops here: window destroyed, class unregistered.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_path_is_the_enum_key_without_the_interface_guid() {
        let name = r"\\?\HID#VID_06CB&PID_CE44&Col01#7&2f1a3b&0&0000#{4d1e55b2-f16f-11cf-89ab-00aa006b6d5f}";
        assert_eq!(
            descriptor_key_path(name).as_deref(),
            Some(
                r"SYSTEM\CurrentControlSet\Enum\HID\VID_06CB&PID_CE44&Col01\7&2f1a3b&0&0000\Device Parameters"
            )
        );
        assert!(descriptor_key_path("not-a-device").is_none());
    }

    #[test]
    fn raw_input_buffer_splits_into_hid_reports() {
        // RAWINPUTHEADER (type = RIM_TYPEHID, device handle 0x42) followed by
        // RAWHID { dwSizeHid = 3, dwCount = 2, bRawData = [...] }.
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&RIM_TYPEHID.to_le_bytes());
        buffer.extend_from_slice(&0u32.to_le_bytes());
        buffer.extend_from_slice(&(0x42isize).to_le_bytes());
        buffer.extend_from_slice(&0usize.to_le_bytes());
        assert_eq!(
            buffer.len(),
            RAWINPUT_HEADER_SIZE,
            "the header size must match the device offset layout"
        );
        buffer.extend_from_slice(&3u32.to_le_bytes());
        buffer.extend_from_slice(&2u32.to_le_bytes());
        buffer.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        let (device, reports) = split_raw_input(&buffer).expect("a HID buffer");
        assert_eq!(device, 0x42);
        assert_eq!(reports, vec![&[1u8, 2, 3][..], &[4u8, 5, 6][..]]);

        // A mouse report (RIM_TYPEMOUSE = 0) is ignored.
        let mut mouse = buffer.clone();
        mouse[0..4].copy_from_slice(&0u32.to_le_bytes());
        assert!(split_raw_input(&mouse).is_none());
        // A truncated buffer is ignored.
        assert!(split_raw_input(&buffer[..RAWINPUT_HEADER_SIZE + 6]).is_none());
    }
}
