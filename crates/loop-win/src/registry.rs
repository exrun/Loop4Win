//! Registry integration (M2-10): autostart Run entry, `loop://` URL protocol
//! registration and system integration queries (accent color, light theme, AltGr
//! layout detection).
//!
//! All writes go to `HKCU` so no elevation is required. See
//! `docs/06-automation-cli.md` §15 decision 17 (autostart value is `Loop` =
//! `"<exe>" --daemon --start-hidden` and "enabled" means the stored executable
//! path equals the current one ignoring case) and `docs/09-windows-ux-adaptation.md`
//! U-11 (accent color / theme) and U-01 (AltGr layout detection).

use std::path::Path;

use anyhow::bail;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::Graphics::Gdi::{COLOR_HIGHLIGHT, GetSysColor};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_SAM_FLAGS, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyW, RegDeleteKeyW, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, PCWSTR};

/// `HKCU\...\Run` key that stores the login item.
pub const AUTOSTART_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Value name used in the `Run` key (see `06 §15` decision 17).
pub const AUTOSTART_VALUE_NAME: &str = "Loop4Win";
/// Arguments appended to the quoted executable for autostart.
pub const AUTOSTART_ARGS: &str = "--daemon --start-hidden";

/// `HKCU\Software\Classes\loop` protocol root.
pub const URL_PROTOCOL_ROOT: &str = r"Software\Classes\loop";
/// Protocol description written to the default value of the protocol root.
pub const URL_PROTOCOL_DESCRIPTION: &str = "URL:Loop Protocol";

/// `HKCU\Software\Microsoft\Windows\DWM` (stores `AccentColor` as `0xAABBGGRR`).
pub const DWM_KEY: &str = r"Software\Microsoft\Windows\DWM";
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`.
pub const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
/// `HKCU\Keyboard Layout\Preload` (current keyboard layout list).
pub const KEYBOARD_PRELOAD_KEY: &str = r"Keyboard Layout\Preload";

/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`
/// (system WinINET proxy configuration).
pub const INTERNET_SETTINGS_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

/// Fallback accent color (Windows default blue `#0078D7`, ARGB).
pub const DEFAULT_ACCENT_ARGB: u32 = 0xFF00_78D7;

/// Language ids whose layouts commonly use `AltGr` (docs/09 U-01 approximation
/// table: Polish, German, Swiss German, Czech, Greek, Hungarian, Croatian,
/// Romanian, Slovak, Slovenian, Serbian, Turkish, Lithuanian, Spanish variant,
/// Estonian, Latvian, Uzbek, Ukrainian, Belarusian, Russian, Macedonian).
pub const ALTGR_LANG_IDS: [u16; 22] = [
    0x0405, 0x0407, 0x0408, 0x040e, 0x040f, 0x0415, 0x041a, 0x041b, 0x041e, 0x041f, 0x0422, 0x0424,
    0x0426, 0x0427, 0x0429, 0x042a, 0x042b, 0x042c, 0x042d, 0x0439, 0x043f, 0x0440,
];

/// RAII wrapper around an opened registry key.
struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn pcwstr(buf: &[u16]) -> PCWSTR {
    PCWSTR::from_raw(buf.as_ptr())
}

fn utf16_bytes(value: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((value.len() + 1) * 2);
    for unit in value.encode_utf16().chain(std::iter::once(0)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn open_key(subkey: &str, access: REG_SAM_FLAGS) -> anyhow::Result<RegKey> {
    let subkey_w = to_wide(subkey);
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            pcwstr(&subkey_w),
            None,
            access,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        bail!("RegOpenKeyExW(HKCU\\{subkey}) failed: {}", status.0);
    }
    Ok(RegKey(hkey))
}

/// Creates (or opens) `HKCU\<path>`, creating intermediate keys as needed.
///
/// Uses `RegCreateKeyW` because `RegCreateKeyExW` is gated behind the
/// `Win32_Security` feature which this crate does not enable.
fn create_subkey(path: &str) -> anyhow::Result<RegKey> {
    let mut current: Option<RegKey> = None;
    for segment in path.split('\\').filter(|segment| !segment.is_empty()) {
        let parent = current.as_ref().map_or(HKEY_CURRENT_USER, |key| key.0);
        let segment_w = to_wide(segment);
        let mut next = HKEY::default();
        let status = unsafe { RegCreateKeyW(parent, pcwstr(&segment_w), &mut next) };
        if status != ERROR_SUCCESS {
            bail!(
                "RegCreateKeyW(HKCU\\{path}) failed at `{segment}`: {}",
                status.0
            );
        }
        current = Some(RegKey(next));
    }
    current.ok_or_else(|| anyhow::anyhow!("empty registry path"))
}

fn set_string_value(key: HKEY, name: &str, value: &str) -> anyhow::Result<()> {
    let name_w = to_wide(name);
    let bytes = utf16_bytes(value);
    let status = unsafe { RegSetValueExW(key, pcwstr(&name_w), None, REG_SZ, Some(&bytes)) };
    if status != ERROR_SUCCESS {
        bail!("RegSetValueExW({name}) failed: {}", status.0);
    }
    Ok(())
}

fn delete_value(key: HKEY, name: &str) -> anyhow::Result<()> {
    let name_w = to_wide(name);
    let status = unsafe { RegDeleteValueW(key, pcwstr(&name_w)) };
    if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        bail!("RegDeleteValueW({name}) failed: {}", status.0);
    }
}

fn query_dword(key: HKEY, name: &str) -> Option<u32> {
    let name_w = to_wide(name);
    let mut value = 0u32;
    let mut size = u32::try_from(size_of::<u32>()).ok()?;
    let mut value_type = REG_VALUE_TYPE::default();
    let status = unsafe {
        RegQueryValueExW(
            key,
            pcwstr(&name_w),
            None,
            Some(&mut value_type),
            Some(std::ptr::from_mut(&mut value).cast::<u8>()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || value_type != REG_DWORD || size < 4 {
        return None;
    }
    Some(value)
}

fn query_string(key: HKEY, name: &str) -> Option<String> {
    let name_w = to_wide(name);
    let mut value_type = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            key,
            pcwstr(&name_w),
            None,
            Some(&mut value_type),
            None,
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || value_type != REG_SZ || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    let status = unsafe {
        RegQueryValueExW(
            key,
            pcwstr(&name_w),
            None,
            Some(&mut value_type),
            Some(buffer.as_mut_ptr()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || value_type != REG_SZ {
        return None;
    }
    let usable = (size as usize).min(buffer.len()) / 2 * 2;
    let mut units: Vec<u16> = buffer[..usable]
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    String::from_utf16(&units).ok()
}

// ---------------------------------------------------------------------------
// Autostart (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`)
// ---------------------------------------------------------------------------

/// The Run value data for `exe`: `"<exe>" --daemon --start-hidden`.
pub fn autostart_command(exe: &Path) -> String {
    format!("\"{}\" {AUTOSTART_ARGS}", exe.display())
}

/// Writes a raw Run command (low-level; prefer [`set_autostart`]).
pub fn set_autostart_command(command: &str) -> anyhow::Result<()> {
    let key = open_key(AUTOSTART_RUN_KEY, KEY_SET_VALUE | KEY_QUERY_VALUE)?;
    set_string_value(key.0, AUTOSTART_VALUE_NAME, command)
}

/// Removes the Run value (no error when it does not exist).
pub fn clear_autostart() -> anyhow::Result<()> {
    let key = open_key(AUTOSTART_RUN_KEY, KEY_SET_VALUE | KEY_QUERY_VALUE)?;
    delete_value(key.0, AUTOSTART_VALUE_NAME)
}

/// Enables or disables login autostart (docs/02 §6, docs/06 §15 decision 17).
pub fn set_autostart(enabled: bool, exe: &Path) -> anyhow::Result<()> {
    if enabled {
        let command = autostart_command(exe);
        set_autostart_command(&command)?;
        tracing::debug!("autostart enabled: {command}");
        Ok(())
    } else {
        clear_autostart()?;
        tracing::debug!("autostart disabled");
        Ok(())
    }
}

/// The raw Run value data currently stored, if any.
pub fn autostart_registered_command() -> Option<String> {
    let key = open_key(AUTOSTART_RUN_KEY, KEY_QUERY_VALUE).ok()?;
    query_string(key.0, AUTOSTART_VALUE_NAME)
}

/// Extracts the executable token from a Run command line (quoted or first
/// whitespace-delimited token).
pub fn command_executable(command: &str) -> &str {
    let trimmed = command.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        match rest.find('"') {
            Some(end) => &rest[..end],
            None => rest,
        }
    } else {
        trimmed.split_whitespace().next().unwrap_or(trimmed)
    }
}

fn paths_eq_ignore_case(a: &str, b: &Path) -> bool {
    let b = b.as_os_str().to_string_lossy();
    a.to_lowercase() == b.to_lowercase()
}

/// Whether autostart is enabled *for `exe`*: the Run value exists and its
/// executable path equals `exe` ignoring case (docs/06 §15 decision 17).
pub fn is_autostart_enabled(exe: &Path) -> bool {
    let Some(command) = autostart_registered_command() else {
        return false;
    };
    paths_eq_ignore_case(command_executable(&command), exe)
}

/// What [`sync_autostart`] has to do to reconcile the `Run` value with a
/// `launchAtLogin` setting (`docs/06` §10.4 `setLaunchAtLogin`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AutostartAction {
    /// Enabled for this executable, nothing to write.
    None,
    /// Write (or rewrite) the `Run` value for this executable.
    Enable,
    /// Delete the `Run` value.
    Disable,
}

/// The reconciliation decision for `enabled` and `exe` (`docs/06` §15
/// decision 17):
///
/// * `enabled` and the `Run` value already points at `exe` → [`AutostartAction::None`];
/// * `enabled` and the value is missing or points at another executable (an
///   older install) → [`AutostartAction::Enable`], which rewrites it;
/// * `!enabled` and any value is stored (whatever executable it names) →
///   [`AutostartAction::Disable`];
/// * `!enabled` and no value → [`AutostartAction::None`].
pub fn autostart_action(enabled: bool, exe: &Path) -> AutostartAction {
    if enabled {
        if is_autostart_enabled(exe) {
            AutostartAction::None
        } else {
            AutostartAction::Enable
        }
    } else if autostart_registered_command().is_some() {
        AutostartAction::Disable
    } else {
        AutostartAction::None
    }
}

/// Applies [`autostart_action`]: writes or deletes the `Run` value only when
/// the stored state differs from `enabled` (idempotent, `docs/06` §10.4).
///
/// The settings page (right after the toggle) and the daemon (startup and
/// after a `settings.json` reload, `DaemonState::sync_autostart`) both call
/// this, so the registry always matches the setting.
pub fn sync_autostart(enabled: bool, exe: &Path) -> anyhow::Result<AutostartAction> {
    let action = autostart_action(enabled, exe);
    match action {
        AutostartAction::None => {}
        AutostartAction::Enable => set_autostart(true, exe)?,
        AutostartAction::Disable => set_autostart(false, exe)?,
    }
    Ok(action)
}

/// Restores a previous `Run` state captured with [`autostart_registered_command`]
/// (tests and uninstallers).
pub fn restore_autostart(previous: Option<&str>) -> anyhow::Result<()> {
    match previous {
        Some(command) => set_autostart_command(command),
        None => clear_autostart(),
    }
}

// ---------------------------------------------------------------------------
// `loop://` URL protocol (`HKCU\Software\Classes\loop`)
// ---------------------------------------------------------------------------

fn write_loop_url_scheme(command: &str) -> anyhow::Result<()> {
    let root = create_subkey(URL_PROTOCOL_ROOT)?;
    set_string_value(root.0, "", URL_PROTOCOL_DESCRIPTION)?;
    set_string_value(root.0, "URL Protocol", "")?;
    drop(root);
    let command_key = create_subkey(&format!("{URL_PROTOCOL_ROOT}\\shell\\open\\command"))?;
    set_string_value(command_key.0, "", command)?;
    tracing::debug!("loop:// command = {command}");
    Ok(())
}

/// Registers `loop://` for `exe`: `"<exe>" "%1"` under
/// `HKCU\Software\Classes\loop\shell\open\command` (docs/02 §6, docs/06 §8).
pub fn register_loop_url_scheme(exe: &Path) -> anyhow::Result<()> {
    write_loop_url_scheme(&format!("\"{}\" \"%1\"", exe.display()))
}

/// The registered `loop://` command, if the protocol is registered.
pub fn loop_url_scheme_command() -> Option<String> {
    let key = open_key(
        &format!("{URL_PROTOCOL_ROOT}\\shell\\open\\command"),
        KEY_QUERY_VALUE,
    )
    .ok()?;
    query_string(key.0, "")
}

/// Whether `HKCU\Software\Classes\loop` exists.
pub fn loop_url_scheme_registered() -> bool {
    open_key(URL_PROTOCOL_ROOT, KEY_QUERY_VALUE).is_ok()
}

/// Removes the `loop://` registration (children first, `RegDeleteKeyW` needs an
/// empty key).
pub fn unregister_loop_url_scheme() -> anyhow::Result<()> {
    let subkeys = [
        r"Software\Classes\loop\shell\open\command",
        r"Software\Classes\loop\shell\open",
        r"Software\Classes\loop\shell",
        r"Software\Classes\loop",
    ];
    for subkey in subkeys {
        let subkey_w = to_wide(subkey);
        let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, pcwstr(&subkey_w)) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            bail!("RegDeleteKeyW(HKCU\\{subkey}) failed: {}", status.0);
        }
    }
    Ok(())
}

/// Restores a previous `loop://` state captured with [`loop_url_scheme_command`].
pub fn restore_loop_url_scheme(previous_command: Option<&str>) -> anyhow::Result<()> {
    match previous_command {
        Some(command) => write_loop_url_scheme(command),
        None => unregister_loop_url_scheme(),
    }
}

// ---------------------------------------------------------------------------
// System proxy (`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`)
// ---------------------------------------------------------------------------

/// Whether a WinINET `ProxyServer` value is a per-scheme entry list
/// (`http=host:port;https=host:port`) rather than a single endpoint.
///
/// An entry counts when its key is a plain ASCII scheme token; this keeps a
/// URL with a query string (`http://host:port/?a=b`) out of the entry-list
/// branch.
fn is_proxy_entry_list(value: &str) -> bool {
    value.split(';').any(|entry| {
        entry.split_once('=').is_some_and(|(key, _)| {
            let key = key.trim();
            !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric())
        })
    })
}

/// Normalizes a single proxy endpoint to `host:port`.
///
/// Strips a leading `http://` / `https://` scheme and any trailing path,
/// rejects `socks*` schemes, userinfo (`@`), whitespace, an empty host and a
/// missing/out-of-range port. IPv6 hosts keep their bracket form
/// (`[::1]:7890`).
fn normalize_proxy_endpoint(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("socks") {
        return None;
    }
    let rest = if lower.starts_with("https://") {
        &trimmed["https://".len()..]
    } else if lower.starts_with("http://") {
        &trimmed["http://".len()..]
    } else {
        trimmed
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port_text) = authority.rsplit_once(':')?;
    if host.is_empty() {
        return None;
    }
    let host_valid = match host.strip_prefix('[') {
        Some(inner) => inner
            .strip_suffix(']')
            .is_some_and(|inner| !inner.is_empty() && !inner.contains(['[', ']'])),
        None => !host.contains(['[', ']', ':']),
    };
    if !host_valid {
        return None;
    }
    let port: u16 = port_text.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some(format!("{host}:{port}"))
}

/// Parses the WinINET `ProxyServer` value into a usable HTTP(S) proxy
/// `host:port`.
///
/// Accepts a bare `host:port`, a URL form (`http://host:port/`) and the
/// per-scheme entry list WinINET stores (`http=host:port;https=host:port`,
/// `https` preferred, `socks*` entries ignored). Returns `None` when no
/// HTTP(S) proxy can be derived.
pub fn parse_proxy_server_setting(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_proxy_entry_list(trimmed) {
        let mut https = None;
        let mut http = None;
        for entry in trimmed.split(';') {
            let Some((key, val)) = entry.split_once('=') else {
                continue;
            };
            let normalized = normalize_proxy_endpoint(val);
            match key.trim().to_ascii_lowercase().as_str() {
                "https" => https = https.or(normalized),
                "http" => http = http.or(normalized),
                _ => {}
            }
        }
        return https.or(http);
    }
    normalize_proxy_endpoint(trimmed)
}

/// The system (WinINET) proxy as a normalized `host:port`, when `ProxyEnable`
/// is non-zero and `ProxyServer` names a usable HTTP(S) proxy.
///
/// Reads `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`
/// best effort: a missing value or a registry error yields `None`.
pub fn system_proxy_server() -> Option<String> {
    let key = open_key(INTERNET_SETTINGS_KEY, KEY_QUERY_VALUE).ok()?;
    let enabled = query_dword(key.0, "ProxyEnable")?;
    if enabled == 0 {
        return None;
    }
    let server = query_string(key.0, "ProxyServer")?;
    parse_proxy_server_setting(&server)
}

// ---------------------------------------------------------------------------
// System integration queries
// ---------------------------------------------------------------------------

/// Converts DWM registry `AccentColor` (`0xAABBGGRR`) to ARGB (`0xAARRGGBB`).
pub const fn abgr_to_argb(value: u32) -> u32 {
    let a = (value >> 24) & 0xFF;
    let b = (value >> 16) & 0xFF;
    let g = (value >> 8) & 0xFF;
    let r = value & 0xFF;
    (a << 24) | (r << 16) | (g << 8) | b
}

/// System accent color as ARGB `0xAARRGGBB`.
///
/// Order: `HKCU\...\DWM\AccentColor` (`09 U-11` backup), then
/// `DwmGetColorizationColor` (primary per `09 U-11`), then
/// `GetSysColor(COLOR_HIGHLIGHT)`, then [`DEFAULT_ACCENT_ARGB`]. The returned
/// alpha is always opaque.
pub fn accent_color_argb() -> u32 {
    if let Ok(key) = open_key(DWM_KEY, KEY_QUERY_VALUE)
        && let Some(raw) = query_dword(key.0, "AccentColor")
        && raw != 0
    {
        let argb = abgr_to_argb(raw);
        if argb & 0x00FF_FFFF != 0 {
            return 0xFF00_0000 | (argb & 0x00FF_FFFF);
        }
    }

    let mut colorization = 0u32;
    let mut opaque_blend = BOOL(0);
    let dwm = unsafe { DwmGetColorizationColor(&mut colorization, &mut opaque_blend) };
    if dwm.is_ok() && colorization & 0x00FF_FFFF != 0 {
        return 0xFF00_0000 | (colorization & 0x00FF_FFFF);
    }

    let highlight = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
    if highlight & 0x00FF_FFFF != 0 {
        let r = highlight & 0xFF;
        let g = (highlight >> 8) & 0xFF;
        let b = (highlight >> 16) & 0xFF;
        return 0xFF00_0000 | (r << 16) | (g << 8) | b;
    }

    DEFAULT_ACCENT_ARGB
}

/// Whether apps use the light theme (`AppsUseLightTheme` != 0). Defaults to
/// `true` (the Windows default appearance) when the value is missing.
pub fn apps_use_light_theme() -> bool {
    open_key(PERSONALIZE_KEY, KEY_QUERY_VALUE)
        .ok()
        .and_then(|key| query_dword(key.0, "AppsUseLightTheme"))
        .is_none_or(|value| value != 0)
}

/// Interprets the `SPI_GETCLIENTAREAANIMATION` output: non-zero means the
/// "Show animations in Windows" accessibility setting is on (`docs/09` U-11).
pub const fn client_area_animation_flag(value: i32) -> bool {
    value != 0
}

/// Whether the system "Show animations in Windows" setting is on
/// (`SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)`, `docs/09` U-11).
///
/// Disables window resize animations (`animateWindowResizes`, `M6-2`) when the
/// user turned system animations off. A failed query reports `true`: animations
/// are the Windows default.
pub fn client_area_animations_enabled() -> bool {
    let mut enabled = BOOL(1);
    // SAFETY: `enabled` is a valid BOOL that the API writes the flag into.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    match result {
        Ok(()) => client_area_animation_flag(i32::from(enabled.as_bool())),
        Err(_) => true,
    }
}

/// Whether `lang_id` is in the documented AltGr approximation table.
pub fn is_altgr_lang_id(lang_id: u16) -> bool {
    ALTGR_LANG_IDS.contains(&lang_id)
}

/// Extracts the `LangID` (low 16 bits) from a keyboard layout value (`HKL` or
/// `KLID` hex string parsed as `u32`).
pub fn klid_lang_id(klid: u32) -> u16 {
    (klid & 0xFFFF) as u16
}

fn current_layout_is_altgr() -> bool {
    let hkl = unsafe { GetKeyboardLayout(0) };
    let raw = hkl.0 as usize as u32;
    is_altgr_lang_id(klid_lang_id(raw))
}

fn preload_layouts_use_altgr() -> bool {
    let Ok(key) = open_key(KEYBOARD_PRELOAD_KEY, KEY_QUERY_VALUE) else {
        return false;
    };
    for index in 1..=32 {
        let name = index.to_string();
        let Some(value) = query_string(key.0, &name) else {
            break;
        };
        let trimmed = value.trim();
        let parsed = u32::from_str_radix(trimmed, 16).ok();
        if parsed.is_some_and(|klid| is_altgr_lang_id(klid_lang_id(klid))) {
            return true;
        }
    }
    false
}

/// Whether the current keyboard layout (or the `HKCU\Keyboard Layout\Preload`
/// list) uses `AltGr` on `RightAlt` (`09 U-01`).
pub fn keyboard_is_altgr_layout() -> bool {
    current_layout_is_altgr() || preload_layouts_use_altgr()
}

// ---------------------------------------------------------------------------
// User UI language (multi-language settings)
// ---------------------------------------------------------------------------

/// The Windows UI language id of the current user
/// (`GetUserDefaultUILanguage`); `0` when Windows reports none.
pub fn user_default_ui_lang_id() -> u16 {
    // SAFETY: `GetUserDefaultUILanguage` takes no arguments and never fails
    // in a way that can corrupt memory.
    unsafe { GetUserDefaultUILanguage() }
}

/// Maps a Windows `LANGID` to the Loop language code used in `settings.json`
/// (`language`). Unknown languages fall back to `"en"`.
///
/// The primary language id (low 10 bits) picks the language; Chinese is split
/// into Simplified (`0x0804` / `0x1004`) and Traditional (`0x0404` / `0x0c04` /
/// `0x1404`), Dutch maps to the Flemish table (`nl-BE`) and Portuguese to
/// Brazilian (`pt-BR`), matching the translation tables Loop ships.
pub fn language_code_for_lang_id(lang_id: u16) -> &'static str {
    match lang_id & 0x03FF {
        0x01 => "ar",
        0x07 => "de",
        0x0A => "es",
        0x0C => "fr",
        0x10 => "it",
        0x11 => "ja",
        0x12 => "ko",
        0x13 => "nl-BE",
        0x15 => "pl",
        0x16 => "pt-BR",
        0x19 => "ru",
        0x04 => match lang_id {
            0x0804 | 0x1004 => "zh-Hans",
            0x0404 | 0x0C04 | 0x1404 => "zh-Hant",
            _ => "en",
        },
        _ => "en",
    }
}

/// The user's Windows UI language as a Loop language code, or `None` when
/// Windows reports no language at all.
pub fn ui_language_tag() -> Option<String> {
    let lang_id = user_default_ui_lang_id();
    (lang_id != 0).then(|| language_code_for_lang_id(lang_id).to_string())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abgr_to_argb_matches_windows_blue() {
        // Registry stores Windows default blue #0078D7 as 0xFFD77800 (0xAABBGGRR).
        assert_eq!(abgr_to_argb(0xFFD7_7800), 0xFF00_78D7);
        assert_eq!(abgr_to_argb(0xFFFF_0000), 0xFF00_00FF);
        assert_eq!(abgr_to_argb(0x0000_0000), 0x0000_0000);
    }

    #[test]
    fn client_area_animation_flag_reads_non_zero_as_enabled() {
        assert!(client_area_animation_flag(1));
        assert!(client_area_animation_flag(-1));
        assert!(!client_area_animation_flag(0));
        // The live query is read-only and must never panic on any machine.
        let _ = client_area_animations_enabled();
    }

    #[test]
    fn command_executable_handles_quotes_and_spaces() {
        assert_eq!(
            command_executable("\"C:\\Program Files\\Loop\\Loop4Win.exe\" --daemon --start-hidden"),
            "C:\\Program Files\\Loop\\Loop4Win.exe"
        );
        assert_eq!(
            command_executable("C:\\Loop\\Loop4Win.exe --daemon"),
            "C:\\Loop\\Loop4Win.exe"
        );
        assert_eq!(command_executable("  \"unterminated"), "unterminated");
        assert_eq!(command_executable(""), "");
    }

    #[test]
    fn autostart_command_quotes_exe() {
        let exe = Path::new(r"C:\Program Files\Loop\Loop4Win.exe");
        assert_eq!(
            autostart_command(exe),
            "\"C:\\Program Files\\Loop\\Loop4Win.exe\" --daemon --start-hidden"
        );
    }

    #[test]
    fn paths_eq_ignores_case() {
        assert!(paths_eq_ignore_case(
            r"C:\Loop\Loop4Win.exe",
            Path::new(r"c:\loop\loop4win.exe")
        ));
        assert!(!paths_eq_ignore_case(
            r"C:\Loop\Loop4Win.exe",
            Path::new(r"C:\Other\Loop4Win.exe")
        ));
    }

    #[test]
    fn altgr_table_matches_docs() {
        assert!(is_altgr_lang_id(0x0407)); // German
        assert!(is_altgr_lang_id(0x0405)); // Czech
        assert!(is_altgr_lang_id(0x0415)); // Polish
        assert!(!is_altgr_lang_id(0x0409)); // en-US
        assert_eq!(klid_lang_id(0x0000_0407), 0x0407);
        assert_eq!(klid_lang_id(0x0001_0407), 0x0407);
        assert_eq!(klid_lang_id(0xF001_0409), 0x0409);
    }

    #[test]
    fn accent_is_opaque() {
        assert_eq!(accent_color_argb() >> 24, 0xFF);
    }

    /// Serializes tests that mutate the real HKCU keys, so one test's
    /// restore-on-drop cannot race another test's assertions.
    static REGISTRY_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Restores the `Run` value (and the `loop://` command) captured at
    /// creation, so the registry round-trip tests leave no residue even when
    /// an assertion fails.
    struct RegistryGuard<'a> {
        _lock: std::sync::MutexGuard<'a, ()>,
        autostart: Option<String>,
        url_scheme: Option<String>,
    }

    impl RegistryGuard<'_> {
        fn capture() -> Self {
            let _lock = REGISTRY_TEST_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Self {
                _lock,
                autostart: autostart_registered_command(),
                url_scheme: loop_url_scheme_command(),
            }
        }
    }

    impl Drop for RegistryGuard<'_> {
        fn drop(&mut self) {
            let _ = restore_autostart(self.autostart.as_deref());
            let _ = restore_loop_url_scheme(self.url_scheme.as_deref());
        }
    }

    /// Whether this process may write `HKCU\...\Run` at all. Sandboxes and
    /// restricted tokens only grant `ReadKey`, and the round-trip tests are
    /// skipped there instead of failing on an environment they cannot change.
    fn registry_writable(subkey: &str) -> bool {
        open_key(subkey, KEY_SET_VALUE | KEY_QUERY_VALUE).is_ok()
    }

    #[test]
    fn sync_autostart_writes_and_deletes_the_run_value() {
        let guard = RegistryGuard::capture();
        let exe = Path::new(r"C:\LoopRegistryTest\Loop4Win.exe");
        if !registry_writable(AUTOSTART_RUN_KEY) {
            eprintln!(
                "skipping sync_autostart_writes_and_deletes_the_run_value: \
                 this environment denies write access to HKCU\\{AUTOSTART_RUN_KEY}"
            );
            return;
        }
        // Start from a clean `Run` value.
        clear_autostart().unwrap_or_else(|error| panic!("clear_autostart: {error:#}"));
        assert!(!is_autostart_enabled(exe));
        assert_eq!(autostart_action(false, exe), AutostartAction::None);

        // Enabling writes `"<exe>" --daemon --start-hidden` (docs/06 §15-17).
        assert_eq!(
            sync_autostart(true, exe).ok(),
            Some(AutostartAction::Enable)
        );
        assert_eq!(
            autostart_registered_command().as_deref(),
            Some(r#""C:\LoopRegistryTest\Loop4Win.exe" --daemon --start-hidden"#)
        );
        assert!(is_autostart_enabled(exe));
        // The path comparison ignores case (docs/06 §15 decision 17).
        assert!(is_autostart_enabled(Path::new(
            r"c:\loopregistrytest\loop4win.exe"
        )));
        // Idempotent: the second call writes nothing.
        assert_eq!(sync_autostart(true, exe).ok(), Some(AutostartAction::None));
        // A different executable counts as disabled and is rewritten.
        let other = Path::new(r"C:\Program Files\Loop\Loop4Win.exe");
        assert!(!is_autostart_enabled(other));
        assert_eq!(autostart_action(true, other), AutostartAction::Enable);
        assert_eq!(
            sync_autostart(true, other).ok(),
            Some(AutostartAction::Enable)
        );
        assert_eq!(
            autostart_registered_command().as_deref(),
            Some(r#""C:\Program Files\Loop\Loop4Win.exe" --daemon --start-hidden"#)
        );
        // Disabling deletes the value, whatever executable it named.
        assert_eq!(autostart_action(false, other), AutostartAction::Disable);
        assert_eq!(
            sync_autostart(false, other).ok(),
            Some(AutostartAction::Disable)
        );
        assert!(autostart_registered_command().is_none());
        assert_eq!(
            sync_autostart(false, other).ok(),
            Some(AutostartAction::None)
        );
        drop(guard);
    }

    #[test]
    fn loop_url_scheme_round_trips() {
        let guard = RegistryGuard::capture();
        let exe = Path::new(r"C:\LoopRegistryTest\Loop4Win.exe");
        if !registry_writable(r"Software\Classes") {
            eprintln!(
                "skipping loop_url_scheme_round_trips: \
                 this environment denies write access to HKCU\\Software\\Classes"
            );
            return;
        }
        assert!(register_loop_url_scheme(exe).is_ok());
        assert!(loop_url_scheme_registered());
        assert_eq!(
            loop_url_scheme_command().as_deref(),
            Some(r#""C:\LoopRegistryTest\Loop4Win.exe" "%1""#)
        );
        // The `URL Protocol` marker is required for Windows to route `loop://`.
        let root = open_key(URL_PROTOCOL_ROOT, KEY_QUERY_VALUE);
        assert!(root.is_ok(), "HKCU\\{URL_PROTOCOL_ROOT} must exist");
        assert_eq!(
            reg_value_kind(URL_PROTOCOL_ROOT, "URL Protocol"),
            Some(REG_SZ)
        );
        assert!(unregister_loop_url_scheme().is_ok());
        assert!(!loop_url_scheme_registered());
        assert_eq!(loop_url_scheme_command(), None);
        drop(guard);
    }

    /// The registry value type of `name` under `HKCU\subkey`, if it exists.
    fn reg_value_kind(subkey: &str, name: &str) -> Option<REG_VALUE_TYPE> {
        let key = open_key(subkey, KEY_QUERY_VALUE).ok()?;
        let name_w = to_wide(name);
        let mut value_type = REG_VALUE_TYPE::default();
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                pcwstr(&name_w),
                None,
                Some(&mut value_type),
                None,
                None,
            )
        };
        (status == ERROR_SUCCESS).then_some(value_type)
    }

    /// Read-path check against a `Run` value seeded **outside** the test
    /// process: sandboxes and restricted tokens only grant `ReadKey` on
    /// `HKCU\...\Run`, so the write half cannot run there.
    ///
    /// ```text
    /// reg add HKCU\Software\Microsoft\Windows\CurrentVersion\Run /v Loop ^
    ///     /d "\"C:\LoopRegistryTest\Loop4Win.exe\" --daemon --start-hidden" /f
    /// cargo test -p loop-win -- --ignored reads_a_seeded_autostart_value
    /// ```
    #[test]
    #[ignore = "needs a seeded HKCU\\...\\Run\\Loop value; see the doc comment"]
    fn reads_a_seeded_autostart_value() {
        let exe = Path::new(r"C:\LoopRegistryTest\Loop4Win.exe");
        assert_eq!(
            autostart_registered_command().as_deref(),
            Some(r#""C:\LoopRegistryTest\Loop4Win.exe" --daemon --start-hidden"#)
        );
        assert!(is_autostart_enabled(exe));
        assert!(is_autostart_enabled(Path::new(
            r"c:\loopregistrytest\loop4win.exe"
        )));
        assert!(!is_autostart_enabled(Path::new(r"C:\Other\Loop4Win.exe")));
        assert_eq!(autostart_action(true, exe), AutostartAction::None);
        assert_eq!(
            autostart_action(true, Path::new(r"C:\Other\Loop4Win.exe")),
            AutostartAction::Enable
        );
        assert_eq!(autostart_action(false, exe), AutostartAction::Disable);
    }

    #[test]
    fn lang_ids_map_to_the_loop_language_codes() {
        // Primary language ids.
        assert_eq!(language_code_for_lang_id(0x0401), "ar");
        assert_eq!(language_code_for_lang_id(0x0407), "de");
        assert_eq!(language_code_for_lang_id(0x040A), "es");
        assert_eq!(language_code_for_lang_id(0x040C), "fr");
        assert_eq!(language_code_for_lang_id(0x0410), "it");
        assert_eq!(language_code_for_lang_id(0x0411), "ja");
        assert_eq!(language_code_for_lang_id(0x0412), "ko");
        assert_eq!(language_code_for_lang_id(0x0413), "nl-BE");
        assert_eq!(language_code_for_lang_id(0x0415), "pl");
        assert_eq!(language_code_for_lang_id(0x0416), "pt-BR");
        assert_eq!(language_code_for_lang_id(0x0419), "ru");
        // Chinese is split into Simplified and Traditional.
        assert_eq!(language_code_for_lang_id(0x0804), "zh-Hans");
        assert_eq!(language_code_for_lang_id(0x1004), "zh-Hans");
        assert_eq!(language_code_for_lang_id(0x0404), "zh-Hant");
        assert_eq!(language_code_for_lang_id(0x0C04), "zh-Hant");
        assert_eq!(language_code_for_lang_id(0x1404), "zh-Hant");
        // Sub-language ids keep their primary language.
        assert_eq!(language_code_for_lang_id(0x0C07), "de");
        assert_eq!(language_code_for_lang_id(0x0809), "en");
        assert_eq!(language_code_for_lang_id(0x0C0C), "fr");
        // Unknown languages and `0` fall back to English.
        assert_eq!(language_code_for_lang_id(0), "en");
        assert_eq!(language_code_for_lang_id(0x045A), "en");
    }

    #[test]
    fn live_ui_language_is_a_known_code_or_none() {
        // Read-only query; must never panic on any machine.
        if let Some(tag) = ui_language_tag() {
            assert!(!tag.is_empty());
            assert!(LANGUAGE_CODES_FOR_TESTS.contains(&tag.as_str()), "{tag}");
        }
    }

    /// The codes [`language_code_for_lang_id`] can return (loop-core's
    /// `LANGUAGE_CODES` without the `"system"` sentinel).
    const LANGUAGE_CODES_FOR_TESTS: [&str; 14] = [
        "ar", "de", "en", "es", "fr", "it", "ja", "ko", "nl-BE", "pl", "pt-BR", "ru", "zh-Hans",
        "zh-Hant",
    ];

    #[test]
    fn proxy_server_setting_yields_a_normalized_host_port() {
        assert_eq!(
            parse_proxy_server_setting("127.0.0.1:7897").as_deref(),
            Some("127.0.0.1:7897")
        );
        // WinINET per-scheme entry list: `https` wins, then `http`.
        assert_eq!(
            parse_proxy_server_setting("http=127.0.0.1:7890;https=127.0.0.1:7897").as_deref(),
            Some("127.0.0.1:7897")
        );
        assert_eq!(
            parse_proxy_server_setting("socks=127.0.0.1:1080;http=127.0.0.1:7890").as_deref(),
            Some("127.0.0.1:7890")
        );
        assert_eq!(parse_proxy_server_setting("socks=127.0.0.1:1080"), None);
        assert_eq!(parse_proxy_server_setting(""), None);
        assert_eq!(parse_proxy_server_setting("   "), None);
        // URL form: scheme, trailing slash and surrounding whitespace dropped.
        assert_eq!(
            parse_proxy_server_setting("  http://127.0.0.1:8080/  ").as_deref(),
            Some("127.0.0.1:8080")
        );
        assert_eq!(
            parse_proxy_server_setting("127.0.0.1:7897/").as_deref(),
            Some("127.0.0.1:7897")
        );
        // Unusable values.
        assert_eq!(parse_proxy_server_setting("socks5://127.0.0.1:1080"), None);
        assert_eq!(parse_proxy_server_setting("127.0.0.1"), None);
        assert_eq!(parse_proxy_server_setting("127.0.0.1:0"), None);
    }

    #[test]
    fn live_system_proxy_query_never_panics() {
        // Read-only query; returns whatever the machine has configured.
        if let Some(proxy) = system_proxy_server() {
            assert!(proxy.contains(':'), "{proxy}");
        }
    }
}
