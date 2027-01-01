//! Installation core for `Loop4WinSetup.exe`.
//!
//! [`install`] is what the GUI calls: it resolves the per-user default
//! location (`%LOCALAPPDATA%\Programs\Loop4Win`), validates it, and runs
//! [`install_with_payload`]. File copying is split out into [`install_files`]
//! and operating-system integration (process stop, integrity labels, Start
//! Menu shortcut, PATH, `loop://`, autostart migration, uninstall entry and
//! launch) is skipped when [`InstallEnv::system_commands`] is `false`, so unit
//! tests can exercise the file copy without touching the registry, PATH or
//! running processes.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use loop_win::registry;

/// `CREATE_NO_WINDOW`: child processes start without a console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// File name of the GUI executable inside the install directory.
pub const APP_EXE: &str = "Loop4Win.exe";
/// File name of the Start Menu shortcut.
pub const SHORTCUT_NAME: &str = "Loop4Win.lnk";
/// Registry key of the per-user "Apps & features" uninstall entry.
pub const UNINSTALL_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Loop4Win";
/// Message shown when the executable was built without an embedded payload.
pub const PAYLOAD_MISSING_MESSAGE: &str =
    "安装包负载缺失：请通过 scripts\\package.ps1 重新生成 Loop4WinSetup.exe";
/// Message shown when `LOCALAPPDATA` is not set.
pub const LOCAL_APPDATA_MISSING: &str = "LOCALAPPDATA 未设置";

/// PowerShell snippet that creates the Start Menu shortcut. Paths arrive via
/// environment variables so no value is interpolated into the script text.
const SHORTCUT_SCRIPT: &str = "$ErrorActionPreference = 'Stop'; \
$ws = New-Object -ComObject WScript.Shell; \
$s = $ws.CreateShortcut($env:LOOP_LNK); \
$s.TargetPath = $env:LOOP_TARGET; \
$s.Arguments = '--settings'; \
$s.WorkingDirectory = $env:LOOP_WORKDIR; \
$s.IconLocation = $env:LOOP_ICON; \
$s.Description = 'Loop4Win'; \
$s.Save()";

/// PowerShell snippet that appends `$env:LOOP_PATH_DIR` to the user `Path`
/// when it is not already present (case-insensitive, trailing `\` ignored).
const PATH_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$dir = $env:LOOP_PATH_DIR
function Get-Normalized([string]$value) { return $value.Trim().TrimEnd('\').ToLowerInvariant() }
$current = [Environment]::GetEnvironmentVariable('Path', 'User')
if ($null -eq $current) { $current = '' }
$target = Get-Normalized $dir
$found = $false
foreach ($part in ($current -split ';')) {
    if ($part.Trim() -and ((Get-Normalized $part) -eq $target)) { $found = $true; break }
}
if (-not $found) {
    $base = $current.Trim().TrimEnd(';')
    if ($base) { $new = "$base;$dir" } else { $new = $dir }
    [Environment]::SetEnvironmentVariable('Path', $new, 'User')
}"#;

/// The options the user chooses in the installer window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallOptions {
    /// Create `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Loop4Win Windows.lnk`.
    pub create_start_menu_shortcut: bool,
    /// Register the `loop://` URL protocol for the installed `Loop4Win.exe`.
    pub register_protocol: bool,
    /// Append the install directory to the user `Path` variable.
    pub add_to_user_path: bool,
    /// Start `Loop4Win.exe --settings` after a successful install.
    pub launch_after_install: bool,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            create_start_menu_shortcut: true,
            register_protocol: true,
            add_to_user_path: false,
            launch_after_install: true,
        }
    }
}

/// Result of a successful installation. Non-fatal integration problems are
/// collected in [`InstallReport::warnings`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallReport {
    /// Directory the program files were written to.
    pub install_dir: PathBuf,
    /// Non-fatal problems (integrity label, shortcut, PATH, protocol,
    /// autostart, uninstall entry, launch). The installation itself succeeded.
    pub warnings: Vec<String>,
    /// Whether `Loop4Win.exe` was started after installing.
    pub launched: bool,
}

/// Environment the installer runs against. [`InstallEnv::from_process`] reads
/// the real `%LOCALAPPDATA%` / `%APPDATA%`; tests build one with
/// `system_commands: false` and a temporary `app_data` directory.
#[derive(Clone, Debug, Default)]
pub struct InstallEnv {
    /// `%LOCALAPPDATA%`, or `None` when unset/empty.
    pub local_app_data: Option<PathBuf>,
    /// `%APPDATA%`, or `None` when unset/empty.
    pub app_data: Option<PathBuf>,
    /// Run OS integration commands (taskkill, icacls, shortcut, PATH,
    /// registry, launch). `false` limits the install to file copying and data
    /// directory creation.
    pub system_commands: bool,
}

impl InstallEnv {
    /// The environment of the current process. `system_commands` is `true`.
    pub fn from_process() -> Self {
        Self {
            local_app_data: non_empty_var("LOCALAPPDATA").map(PathBuf::from),
            app_data: non_empty_var("APPDATA").map(PathBuf::from),
            system_commands: true,
        }
    }
}

fn non_empty_var(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

// ---------------------------------------------------------------------------
// Locations
// ---------------------------------------------------------------------------

/// The default install directory for a given `LOCALAPPDATA` value:
/// `<LOCALAPPDATA>\Programs\Loop4Win`, or `None` when the value is missing/empty.
pub fn install_dir_in(local_app_data: Option<&OsStr>) -> Option<PathBuf> {
    let value = local_app_data?;
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(value).join("Programs").join("Loop4Win"))
}

/// The default install directory of the current user. The directory is
/// computed from the process environment; no user name is hardcoded.
pub fn default_install_dir() -> Result<PathBuf, String> {
    install_dir_in(std::env::var_os("LOCALAPPDATA").as_deref())
        .ok_or_else(|| LOCAL_APPDATA_MISSING.to_string())
}

/// The configuration and state directory (`%APPDATA%\Loop4Win`) of the current
/// user, or `None` when `APPDATA` is unset/empty.
pub fn default_data_root() -> Option<PathBuf> {
    non_empty_var("APPDATA").map(|value| PathBuf::from(value).join("Loop4Win"))
}

/// Whether `install_dir` is an absolute path without `..` components that
/// lies inside `<LOCALAPPDATA>\Programs` (compared case-insensitively, like
/// the Windows file system).
pub fn is_allowed_install_dir(install_dir: &Path, local_app_data: Option<&OsStr>) -> bool {
    let Some(value) = local_app_data.filter(|value| !value.is_empty()) else {
        return false;
    };
    if !install_dir.is_absolute()
        || install_dir
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return false;
    }
    let programs = normalize_path(&PathBuf::from(value).join("Programs"));
    let child = normalize_path(install_dir);
    child.len() > programs.len()
        && child.starts_with(&programs)
        && child.as_bytes().get(programs.len()) == Some(&b'\\')
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn normalize_exe(path: &str) -> String {
    path.trim()
        .trim_matches('"')
        .trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// Installs Loop4Win for the current user into the default location
/// (`%LOCALAPPDATA%\Programs\Loop4Win`). This is what the installer window calls
/// on a background thread.
pub fn install(
    payload: &[(&str, &[u8])],
    options: &InstallOptions,
) -> Result<InstallReport, String> {
    let env = InstallEnv::from_process();
    let local_app_data = env.local_app_data.as_deref().map(Path::as_os_str);
    let install_dir =
        install_dir_in(local_app_data).ok_or_else(|| LOCAL_APPDATA_MISSING.to_string())?;
    if !is_allowed_install_dir(&install_dir, local_app_data) {
        return Err(format!(
            "安装目录不在 %LOCALAPPDATA%\\Programs 下：{}",
            install_dir.display()
        ));
    }
    install_with_payload(payload, &install_dir, options)
}

/// Installs into an explicit `install_dir` with the current process
/// environment. The GUI always goes through [`install`]; this helper is for
/// callers that already resolved the directory.
pub fn install_with_payload(
    payload: &[(&str, &[u8])],
    install_dir: &Path,
    options: &InstallOptions,
) -> Result<InstallReport, String> {
    install_with_env(payload, install_dir, options, &InstallEnv::from_process())
}

/// Installs into `install_dir` against an explicit [`InstallEnv`].
///
/// Steps: stop running `Loop4Win.exe`, copy the payload files, ensure the data
/// directories, set Medium integrity labels, then (per `options` and `env`)
/// create the Start Menu shortcut, add the directory to the user PATH, register
/// or migrate `loop://`, migrate an existing autostart entry, register the
/// uninstall entry and launch `Loop4Win.exe --settings`. Only missing payloads
/// and file copy failures are fatal; everything else becomes a warning.
pub fn install_with_env(
    payload: &[(&str, &[u8])],
    install_dir: &Path,
    options: &InstallOptions,
    env: &InstallEnv,
) -> Result<InstallReport, String> {
    if payload.is_empty() {
        return Err(PAYLOAD_MISSING_MESSAGE.to_string());
    }
    let mut report = InstallReport {
        install_dir: install_dir.to_path_buf(),
        warnings: Vec::new(),
        launched: false,
    };

    if env.system_commands {
        stop_running_app();
    }
    install_files(payload, install_dir)?;

    // `%APPDATA%\Loop4Win` holds settings.json, logs and updates. Create the
    // directories if needed; never overwrite existing configuration.
    let data_root = env
        .app_data
        .as_deref()
        .map(|app_data| app_data.join("Loop4Win"));
    match data_root.as_deref() {
        Some(root) => {
            if let Err(error) = ensure_data_dirs(root) {
                report
                    .warnings
                    .push(format!("创建数据目录 {} 失败：{error}", root.display()));
            }
        }
        None => report
            .warnings
            .push("%APPDATA% 未设置，跳过数据目录创建".to_string()),
    }

    if !env.system_commands {
        return Ok(report);
    }

    integrate(install_dir, data_root.as_deref(), options, env, &mut report);
    Ok(report)
}

/// Runs the OS integration steps on `install_dir` (already populated).
fn integrate(
    install_dir: &Path,
    data_root: Option<&Path>,
    options: &InstallOptions,
    env: &InstallEnv,
    report: &mut InstallReport,
) {
    let app_exe = install_dir.join(APP_EXE);
    let icon = install_dir.join("assets").join("icon.ico");

    // Medium integrity labels so the executables can write `%APPDATA%\Loop4Win`
    // even when the installer ran from a Low-integrity folder.
    if let Err(error) = set_medium_integrity(install_dir) {
        report
            .warnings
            .push(format!("设置安装目录完整性级别失败：{error}"));
    }
    if let Some(root) = data_root.filter(|root| root.is_dir()) {
        if let Err(error) = set_medium_integrity(root) {
            report
                .warnings
                .push(format!("设置数据目录完整性级别失败：{error}"));
        }
    }

    if options.create_start_menu_shortcut {
        match env.app_data.as_deref() {
            Some(app_data) => {
                let link = start_menu_programs_dir(app_data).join(SHORTCUT_NAME);
                if let Err(error) = create_start_menu_shortcut(&link, &app_exe, install_dir, &icon)
                {
                    report
                        .warnings
                        .push(format!("创建开始菜单快捷方式失败：{error}"));
                }
            }
            None => report
                .warnings
                .push("APPDATA 未设置，跳过开始菜单快捷方式".to_string()),
        }
    }

    if options.add_to_user_path {
        if let Err(error) = add_to_user_path(install_dir) {
            report
                .warnings
                .push(format!("添加到用户 PATH 失败：{error}"));
        }
    }

    configure_protocol(
        &app_exe,
        options.register_protocol,
        env,
        &mut report.warnings,
    );
    migrate_autostart(&app_exe, env, &mut report.warnings);

    if let Err(error) = register_uninstall(install_dir) {
        report.warnings.push(format!("写入卸载信息失败：{error}"));
    }

    if options.launch_after_install {
        match launch_app(install_dir) {
            Ok(()) => report.launched = true,
            Err(error) => report.warnings.push(error),
        }
    }
}

// ---------------------------------------------------------------------------
// Payload files
// ---------------------------------------------------------------------------

/// Writes every payload file below `install_dir`, creating parent
/// directories (e.g. `assets`). Existing files are overwritten; unrelated
/// files in `install_dir` are left alone. Returns the number of files written.
pub fn install_files(payload: &[(&str, &[u8])], install_dir: &Path) -> Result<usize, String> {
    if payload.is_empty() {
        return Err(PAYLOAD_MISSING_MESSAGE.to_string());
    }
    std::fs::create_dir_all(install_dir)
        .map_err(|error| format!("创建安装目录 {} 失败：{error}", install_dir.display()))?;
    let mut written = 0;
    for (name, bytes) in payload {
        let relative =
            safe_relative_path(name).ok_or_else(|| format!("安装包中的文件名无效：{name}"))?;
        let target = install_dir.join(&relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建目录 {} 失败：{error}", parent.display()))?;
        }
        std::fs::write(&target, bytes).map_err(|error| {
            format!(
                "写入 {} 失败：{error}。请关闭正在运行的 Loop 后重试。",
                target.display()
            )
        })?;
        written += 1;
    }
    Ok(written)
}

/// Validates a payload entry name: relative, `/` or `\` separated, no empty,
/// `.` or `..` segment and no drive/stream colon.
pub fn safe_relative_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let mut path = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." || part.contains(':') {
            return None;
        }
        path.push(part);
    }
    if path.as_os_str().is_empty() {
        None
    } else {
        Some(path)
    }
}

/// Creates `data_root`, `data_root\logs` and `data_root\updates`. Existing
/// files (including `settings.json`) are never modified.
pub fn ensure_data_dirs(data_root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(data_root)?;
    std::fs::create_dir_all(data_root.join("logs"))?;
    std::fs::create_dir_all(data_root.join("updates"))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// System integration
// ---------------------------------------------------------------------------

fn hidden_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Asks a running `Loop4Win.exe` to exit so its executable can be replaced.
/// Failures (no process running, taskkill missing) are ignored.
fn stop_running_app() {
    let _ = hidden_command("taskkill")
        .args(["/F", "/IM", APP_EXE, "/T"])
        .output();
    // Pre-rename installations used LoopApp.exe; stop it as well so its daemon
    // cannot keep running from a legacy folder.
    let _ = hidden_command("taskkill")
        .args(["/F", "/IM", "LoopApp.exe", "/T"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    std::thread::sleep(Duration::from_millis(300));
}

/// Runs `icacls <dir> /setintegritylevel "(OI)(CI)M" /T /C`.
fn set_medium_integrity(dir: &Path) -> Result<(), String> {
    let output = hidden_command("icacls")
        .arg(dir)
        .arg("/setintegritylevel")
        .arg("(OI)(CI)M")
        .arg("/T")
        .arg("/C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("无法运行 icacls：{error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(failure_message("icacls", &output))
    }
}

fn failure_message(action: &str, output: &Output) -> String {
    let code = output
        .status
        .code()
        .map_or_else(|| "未知".to_string(), |code| code.to_string());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    if stderr.is_empty() {
        format!("{action} 失败（退出码 {code}）")
    } else {
        format!("{action} 失败（退出码 {code}）：{stderr}")
    }
}

/// `<APPDATA>\Microsoft\Windows\Start Menu\Programs`.
pub fn start_menu_programs_dir(app_data: &Path) -> PathBuf {
    app_data
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
}

/// Creates the Start Menu shortcut `link` pointing at `target` (`--settings`),
/// using a hidden PowerShell call with paths passed via environment variables.
pub fn create_start_menu_shortcut(
    link: &Path,
    target: &Path,
    working_dir: &Path,
    icon: &Path,
) -> Result<(), String> {
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建开始菜单目录 {} 失败：{error}", parent.display()))?;
    }
    let output = powershell(SHORTCUT_SCRIPT)
        .env("LOOP_LNK", link)
        .env("LOOP_TARGET", target)
        .env("LOOP_WORKDIR", working_dir)
        .env("LOOP_ICON", icon)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("无法运行 powershell.exe：{error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(failure_message("创建快捷方式", &output))
    }
}

/// Appends `dir` to the user `Path` value when it is not already listed.
fn add_to_user_path(dir: &Path) -> Result<(), String> {
    let output = powershell(PATH_SCRIPT)
        .env("LOOP_PATH_DIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("无法运行 powershell.exe：{error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(failure_message("更新用户 PATH", &output))
    }
}

fn powershell(script: &str) -> Command {
    let mut command = hidden_command("powershell.exe");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ]);
    command
}

/// Registers `loop://` for `app_exe` when `enabled`, otherwise rewrites an
/// existing registration that still points into an older Loop install dir.
fn configure_protocol(app_exe: &Path, enabled: bool, env: &InstallEnv, warnings: &mut Vec<String>) {
    if enabled {
        if let Err(error) = loop_win::register_loop_url_scheme(app_exe) {
            warnings.push(format!("注册 loop:// 协议失败：{error:#}"));
        }
        return;
    }
    let Some(command) = registry::loop_url_scheme_command() else {
        return;
    };
    if points_to_old_install(registry::command_executable(&command), app_exe, env) {
        if let Err(error) = loop_win::register_loop_url_scheme(app_exe) {
            warnings.push(format!("更新 loop:// 协议失败：{error:#}"));
        }
    }
}

/// Rewrites an existing autostart entry that points into an older Loop
/// install dir. Autostart is never enabled when it was not registered before.
fn migrate_autostart(app_exe: &Path, env: &InstallEnv, warnings: &mut Vec<String>) {
    let Some(command) = registry::autostart_registered_command() else {
        return;
    };
    if !points_to_old_install(registry::command_executable(&command), app_exe, env) {
        return;
    }
    let updated = registry::autostart_command(app_exe);
    if let Err(error) = registry::set_autostart_command(&updated) {
        warnings.push(format!("更新开机自启项失败：{error:#}"));
    }
}

/// Whether the executable token of a registered command points into an older
/// Loop install location instead of `current_exe`. Old locations:
/// `%APPDATA%\Loop`, `%APPDATA%\Loop\app`, `%LOCALAPPDATA%\Programs\LoopWindows`
/// and `%LOCALAPPDATA%\Programs\Loop`.
pub fn points_to_old_install(command_exe: &str, current_exe: &Path, env: &InstallEnv) -> bool {
    let candidate = normalize_exe(command_exe);
    if candidate.is_empty() || candidate == normalize_exe(&current_exe.to_string_lossy()) {
        return false;
    }
    let mut old_roots: Vec<PathBuf> = Vec::new();
    if let Some(app_data) = env.app_data.as_deref() {
        old_roots.push(app_data.join("Loop"));
        old_roots.push(app_data.join("Loop").join("app"));
    }
    if let Some(local) = env.local_app_data.as_deref() {
        old_roots.push(local.join("Programs").join("LoopWindows"));
        old_roots.push(local.join("Programs").join("Loop"));
    }
    old_roots.iter().any(|root| {
        let prefix = format!("{}\\", normalize_exe(&root.to_string_lossy()));
        candidate.starts_with(&prefix)
    })
}

/// Writes the per-user uninstall entry under
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Loop4Win`.
fn register_uninstall(install_dir: &Path) -> Result<(), String> {
    let install_location = install_dir.display().to_string();
    let display_icon = install_dir
        .join("assets")
        .join("icon.ico")
        .display()
        .to_string();
    let uninstall_string = format!(
        "powershell.exe -NoProfile -ExecutionPolicy Bypass -File \"{}\"",
        install_dir.join("uninstall.ps1").display()
    );
    let values: [(&str, &str, &str); 6] = [
        ("DisplayName", "REG_SZ", "Loop4Win"),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")),
        ("Publisher", "REG_SZ", "Loop4Win contributors"),
        ("InstallLocation", "REG_SZ", install_location.as_str()),
        ("DisplayIcon", "REG_SZ", display_icon.as_str()),
        ("UninstallString", "REG_SZ", uninstall_string.as_str()),
    ];
    let mut failures = Vec::new();
    for (name, kind, data) in values {
        if let Err(error) = reg_add(name, kind, data) {
            failures.push(format!("{name}（{error}）"));
        }
    }
    for name in ["NoModify", "NoRepair"] {
        if let Err(error) = reg_add(name, "REG_DWORD", "1") {
            failures.push(format!("{name}（{error}）"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("；"))
    }
}

fn reg_add(name: &str, kind: &str, data: &str) -> Result<(), String> {
    let output = hidden_command("reg")
        .args([
            "add",
            UNINSTALL_KEY,
            "/v",
            name,
            "/t",
            kind,
            "/d",
            data,
            "/f",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("无法运行 reg.exe：{error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(failure_message("reg add", &output))
    }
}

/// Starts `install_dir\Loop4Win.exe --settings` without waiting for it.
fn launch_app(install_dir: &Path) -> Result<(), String> {
    let exe = install_dir.join(APP_EXE);
    hidden_command(exe.as_os_str())
        .arg("--settings")
        .current_dir(install_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_child| ())
        .map_err(|error| format!("启动 {} 失败：{error}", exe.display()))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Temporary directory under `<workspace>/target/test-tmp`, removed on drop.
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos());
            let base = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("target")
                .join("test-tmp");
            let path = base.join(format!("loop-setup-{name}-{}-{nanos}", std::process::id()));
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn fake_payload() -> Vec<(&'static str, &'static [u8])> {
        vec![
            ("Loop4Win.exe", b"MZ fake app".as_slice()),
            ("loop.exe", b"MZ fake cli".as_slice()),
            ("assets/icon.ico", b"fake icon".as_slice()),
            ("README.txt", b"readme".as_slice()),
            ("LICENSE", b"gpl".as_slice()),
            ("install.ps1", b"# install".as_slice()),
            ("uninstall.ps1", b"# uninstall".as_slice()),
        ]
    }

    fn quiet_env(app_data: Option<PathBuf>) -> InstallEnv {
        InstallEnv {
            local_app_data: None,
            app_data,
            system_commands: false,
        }
    }

    #[test]
    fn default_install_dir_uses_local_app_data() {
        let local = OsStr::new(r"C:\Users\someone\AppData\Local");
        assert_eq!(
            install_dir_in(Some(local)),
            Some(PathBuf::from(
                r"C:\Users\someone\AppData\Local\Programs\Loop4Win"
            ))
        );
        assert_eq!(install_dir_in(None), None);
        assert_eq!(install_dir_in(Some(OsStr::new(""))), None);
        // No hardcoded user name: another user gets another path.
        let other = OsStr::new(r"D:\Profiles\other\AppData\Local");
        assert_eq!(
            install_dir_in(Some(other)),
            Some(PathBuf::from(
                r"D:\Profiles\other\AppData\Local\Programs\Loop4Win"
            ))
        );
    }

    #[test]
    fn allowed_install_dir_must_be_under_local_app_data_programs() {
        let local = OsStr::new(r"C:\Users\someone\AppData\Local");
        assert!(is_allowed_install_dir(
            Path::new(r"C:\Users\someone\AppData\Local\Programs\Loop4Win"),
            Some(local)
        ));
        assert!(is_allowed_install_dir(
            Path::new(r"c:\users\someone\appdata\local\programs\loop4win"),
            Some(local)
        ));
        assert!(!is_allowed_install_dir(
            Path::new(r"C:\Users\someone\AppData\Local\Programs"),
            Some(local)
        ));
        assert!(!is_allowed_install_dir(
            Path::new(r"C:\Users\someone\AppData\Local\Loop"),
            Some(local)
        ));
        assert!(!is_allowed_install_dir(
            Path::new(r"C:\Temp\Loop"),
            Some(local)
        ));
        assert!(!is_allowed_install_dir(
            Path::new(r"C:\Users\someone\AppData\Local\Programs\Loop4Win\..\..\evil"),
            Some(local)
        ));
        assert!(!is_allowed_install_dir(
            Path::new("Programs\\Loop"),
            Some(local)
        ));
        assert!(!is_allowed_install_dir(
            Path::new(r"C:\Users\someone\AppData\Local\Programs\Loop4Win"),
            None
        ));
    }

    #[test]
    fn default_options() {
        let options = InstallOptions::default();
        assert!(options.create_start_menu_shortcut);
        assert!(options.register_protocol);
        assert!(!options.add_to_user_path);
        assert!(options.launch_after_install);
    }

    #[test]
    fn safe_relative_path_rejects_traversal_and_absolute_names() {
        assert_eq!(
            safe_relative_path("assets/icon.ico"),
            Some(PathBuf::from("assets").join("icon.ico"))
        );
        assert_eq!(
            safe_relative_path("Loop4Win.exe"),
            Some(PathBuf::from("Loop4Win.exe"))
        );
        for bad in [
            "",
            "..",
            "../evil.exe",
            "assets/../../evil.exe",
            r"assets\..\evil.exe",
            r"C:\Windows\evil.exe",
            "/etc/passwd",
            "C:evil.exe",
            "assets//icon.ico",
        ] {
            assert_eq!(safe_relative_path(bad), None, "{bad:?} must be rejected");
        }
    }

    #[test]
    fn empty_payload_reports_missing_payload() {
        let temp = TempDir::new("empty");
        let error = install_with_env(
            &[],
            temp.path(),
            &InstallOptions::default(),
            &quiet_env(None),
        )
        .expect_err("empty payload must fail");
        assert_eq!(error, PAYLOAD_MISSING_MESSAGE);
        assert!(error.contains("package.ps1"));
        assert!(!temp.path().join(APP_EXE).exists());
    }

    #[test]
    fn placeholder_payload_flag_matches_files() {
        if !crate::PAYLOAD_AVAILABLE {
            assert!(crate::PAYLOAD_FILES.is_empty());
        }
    }

    #[test]
    fn install_files_writes_payload_and_preserves_unrelated_files() {
        let temp = TempDir::new("copy");
        let install_dir = temp.path().join("Programs").join("Loop");
        std::fs::create_dir_all(install_dir.join("assets")).expect("create install dir");
        std::fs::write(install_dir.join("Loop4Win.exe"), b"old app").expect("write old app");
        std::fs::write(install_dir.join("keep.txt"), b"unrelated").expect("write unrelated");
        let keep_mtime_before = std::fs::metadata(install_dir.join("keep.txt"))
            .and_then(|meta| meta.modified())
            .ok();

        let payload = fake_payload();
        let count = install_files(&payload, &install_dir).expect("install files");
        assert_eq!(count, payload.len());

        assert_eq!(
            std::fs::read(install_dir.join("Loop4Win.exe")).expect("read app"),
            b"MZ fake app"
        );
        assert_eq!(
            std::fs::read(install_dir.join("loop.exe")).expect("read cli"),
            b"MZ fake cli"
        );
        assert_eq!(
            std::fs::read(install_dir.join("assets").join("icon.ico")).expect("read icon"),
            b"fake icon"
        );
        assert_eq!(
            std::fs::read(install_dir.join("README.txt")).expect("read readme"),
            b"readme"
        );
        assert_eq!(
            std::fs::read(install_dir.join("LICENSE")).expect("read license"),
            b"gpl"
        );
        assert_eq!(
            std::fs::read(install_dir.join("install.ps1")).expect("read install script"),
            b"# install"
        );
        assert_eq!(
            std::fs::read(install_dir.join("uninstall.ps1")).expect("read uninstall script"),
            b"# uninstall"
        );
        // The pre-existing app was overwritten; unrelated files stay.
        assert_eq!(
            std::fs::read(install_dir.join("keep.txt")).expect("read unrelated"),
            b"unrelated"
        );
        let keep_mtime_after = std::fs::metadata(install_dir.join("keep.txt"))
            .and_then(|meta| meta.modified())
            .ok();
        assert_eq!(keep_mtime_before, keep_mtime_after);
        // 6 files at the top level (Loop4Win.exe overwritten, 5 new), keep.txt
        // and the assets directory.
        assert_eq!(
            std::fs::read_dir(&install_dir)
                .expect("list install dir")
                .count(),
            8
        );
    }

    #[test]
    fn install_preserves_settings_and_creates_data_dirs() {
        let temp = TempDir::new("data");
        let install_dir = temp.path().join("Programs").join("Loop");
        let app_data = temp.path().join("AppData").join("Roaming");
        let data_root = app_data.join("Loop4Win");
        std::fs::create_dir_all(&data_root).expect("create data root");
        std::fs::write(data_root.join("settings.json"), br#"{"version":1}"#)
            .expect("write settings");
        std::fs::write(data_root.join("ui-state.json"), b"{}").expect("write ui state");

        let payload = fake_payload();
        let env = quiet_env(Some(app_data.clone()));
        let report = install_with_env(&payload, &install_dir, &InstallOptions::default(), &env)
            .expect("install succeeds");
        assert_eq!(report.install_dir, install_dir);
        assert!(!report.launched);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        // Payload files and nested assets are present.
        assert_eq!(
            std::fs::read(install_dir.join(APP_EXE)).expect("read app"),
            b"MZ fake app"
        );
        assert!(install_dir.join("assets").join("icon.ico").is_file());

        // Data directories exist; existing configuration is untouched.
        assert!(data_root.join("logs").is_dir());
        assert!(data_root.join("updates").is_dir());
        assert_eq!(
            std::fs::read(data_root.join("settings.json")).expect("read settings"),
            br#"{"version":1}"#
        );
        assert_eq!(
            std::fs::read(data_root.join("ui-state.json")).expect("read ui state"),
            b"{}"
        );
    }

    #[test]
    fn missing_app_data_only_warns() {
        let temp = TempDir::new("no-appdata");
        let install_dir = temp.path().join("Loop");
        let report = install_with_env(
            &fake_payload(),
            &install_dir,
            &InstallOptions::default(),
            &quiet_env(None),
        )
        .expect("install succeeds without APPDATA");
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("APPDATA"))
        );
        assert!(install_dir.join(APP_EXE).is_file());
    }

    #[test]
    fn old_install_locations_are_detected() {
        let env = InstallEnv {
            local_app_data: Some(PathBuf::from(r"C:\Users\someone\AppData\Local")),
            app_data: Some(PathBuf::from(r"C:\Users\someone\AppData\Roaming")),
            system_commands: false,
        };
        let current = Path::new(r"C:\Users\someone\AppData\Local\Programs\Loop4Win\Loop4Win.exe");
        assert!(!points_to_old_install(
            r"C:\Users\someone\AppData\Local\Programs\Loop4Win\Loop4Win.exe",
            current,
            &env
        ));
        // Current directory spelled differently is still the current install.
        assert!(!points_to_old_install(
            r"c:\users\someone\appdata\local\programs\loop4win\loop4win.exe",
            current,
            &env
        ));
        // Legacy pre-Loop4Win locations and executable names.
        assert!(points_to_old_install(
            r"C:\Users\someone\AppData\Roaming\Loop\app\LoopApp.exe",
            current,
            &env
        ));
        assert!(points_to_old_install(
            r"C:\Users\someone\AppData\Local\Programs\LoopWindows\LoopApp.exe",
            current,
            &env
        ));
        assert!(points_to_old_install(
            r"C:\Users\someone\AppData\Local\Programs\Loop\LoopApp.exe",
            current,
            &env
        ));
        assert!(points_to_old_install(
            r"C:\Users\someone\AppData\Roaming\Loop\LoopApp.exe",
            current,
            &env
        ));
        assert!(!points_to_old_install(
            r"C:\Program Files\Other\Loop4Win.exe",
            current,
            &env
        ));
        assert!(!points_to_old_install("", current, &env));
    }

    #[test]
    fn start_menu_directory_layout() {
        let dir = start_menu_programs_dir(Path::new(r"C:\Users\someone\AppData\Roaming"));
        assert!(dir.ends_with("Programs"));
        assert!(dir.starts_with(r"C:\Users\someone\AppData\Roaming\Microsoft\Windows\Start Menu"));
    }
}
