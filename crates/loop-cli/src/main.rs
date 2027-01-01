//! `loop.exe`: the Loop command line (docs/06 §7).
//!
//! The CLI talks to the daemon over the named pipe `\\.\pipe\loop4win`: it writes
//! the `loop://…` request text plus a newline and reads the JSON envelope until the
//! daemon closes the pipe (docs/06 §1, §2.6). `loop-cli` intentionally does not depend
//! on `loop-win`, so the few lines of pipe I/O are implemented here with `std` only;
//! they mirror `loop-win::ipc` and must stay in sync with it (same pipe name, framing,
//! limits and timeouts).

use std::fs::File;
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use clap::error::ErrorKind;
use clap::{Parser, Subcommand};
use loop_core::automation::{
    LoopAutomationError, LoopAutomationErrorCode, LoopAutomationResponse, LoopAutomationResult,
    LoopBindingKind, LoopBindingSummary, LoopListSubject, LoopRect, LoopRoute, LoopTarget,
    LoopTargetOptions,
};

/// Pipe the daemon listens on (docs/06 §2.6, §15.1); mirrors `loop_win::ipc::PIPE_NAME`.
const PIPE_NAME: &str = r"\\.\pipe\loop4win";
/// Largest response the CLI reads (docs/06 §1.6: 16 MiB).
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
/// How long the CLI waits for the daemon's response (docs/06 §1.6: 15 s).
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the CLI waits for an auto-started daemon (docs/06 §1.6, §7.6).
const AUTO_START_DEADLINE: Duration = Duration::from_secs(10);
/// Poll interval while waiting for the daemon (docs/06 §1.6).
const RETRY_INTERVAL: Duration = Duration::from_millis(100);
/// `EX_USAGE`: bad arguments (docs/06 §7.5).
const EX_USAGE: i32 = 64;
/// `EX_UNAVAILABLE`: Loop is not running (docs/06 §7.5).
const MESSAGE_UNREACHABLE: &str =
    "Couldn’t reach Loop. Run 'loop launch' to open it, and make sure it’s up to date.";
/// Message for a response that cannot be decoded (docs/06 §7.7).
const MESSAGE_UNREADABLE_RESPONSE: &str =
    "Loop’s response couldn’t be read. Make sure Loop is up to date, then try again.";

/// Spacing between table columns (docs/06 §7.3).
const COLUMN_GAP: &str = "   ";
/// Smallest width a flexible column is squeezed to (docs/06 §7.3).
const MIN_FLEXIBLE_WIDTH: usize = 12;

// ---------------------------------------------------------------------------
// Command line
// ---------------------------------------------------------------------------

/// `loop`: window management from the command line.
#[derive(Parser)]
#[command(
    name = "loop",
    version,
    about = "Window management made elegant.",
    after_help = "Run 'loop launch' to open Loop.\n\nEXAMPLES:\n  loop list windows\n  loop list keybinds --json\n  loop run right-half\n  loop run keybind:portrait --window-id 1234",
    disable_help_subcommand = true
)]
struct Cli {
    #[command(subcommand)]
    command: CliCommand,
}

#[derive(Subcommand)]
enum CliCommand {
    /// List windows, screens, actions or bindings
    List {
        /// What to list: windows, screens, actions, keybinds, gestures or radial-menu
        #[arg(value_name = "subject", value_parser = parse_subject)]
        subject: LoopListSubject,
        /// Print JSON instead of human-readable text
        #[arg(long)]
        json: bool,
        /// Fail if Loop is not listening instead of starting it automatically
        #[arg(long)]
        no_launch: bool,
    },
    /// Run an action or a binding
    Run {
        /// An action key (`right-half`) or a binding (`keybind:portrait`)
        #[arg(value_name = "target", value_parser = LoopTarget::parse)]
        target: LoopTarget,
        /// Act on this window (see `loop list windows`)
        #[arg(long, value_name = "id")]
        window_id: Option<u32>,
        /// Act on this app: an exe path or file name (also accepted as `--app`)
        #[arg(long = "bundle-id", alias = "app", value_name = "bundle-id")]
        bundle_id: Option<String>,
        /// Act on this screen (see `loop list screens`)
        #[arg(long, value_name = "id")]
        screen_id: Option<u32>,
        /// Print JSON instead of human-readable text
        #[arg(long)]
        json: bool,
        /// Fail if Loop is not listening instead of starting it automatically
        #[arg(long)]
        no_launch: bool,
    },
    /// Open Loop (reloads its settings when it is already running)
    Launch,
}

/// `list` accepts exactly the six protocol subjects, case-sensitively (docs/06 §15
/// decision 4).
fn parse_subject(raw: &str) -> Result<LoopListSubject, String> {
    LoopListSubject::from_raw(raw).ok_or_else(|| {
        format!(
            "unknown list type '{raw}' (expected one of: windows, screens, actions, keybinds, gestures, radial-menu)"
        )
    })
}

fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = match error.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => 0,
                _ => EX_USAGE,
            };
            let _ = error.print();
            std::process::exit(code);
        }
    };
    let code = run(cli);
    std::process::exit(code);
}

fn run(cli: Cli) -> i32 {
    match cli.command {
        CliCommand::List {
            subject,
            json,
            no_launch,
        } => execute(
            &LoopRoute::List(subject),
            &LoopTargetOptions::default(),
            json,
            !no_launch,
        ),
        CliCommand::Run {
            target,
            window_id,
            bundle_id,
            screen_id,
            json,
            no_launch,
        } => {
            // docs/06 §7.2: these are usage errors, always on stderr with exit code 64.
            if window_id.is_some() && bundle_id.is_some() {
                eprintln!("Error: --window-id and --bundle-id can’t be used together");
                return EX_USAGE;
            }
            if let Some(bundle_id) = &bundle_id {
                if bundle_id.trim().is_empty() {
                    eprintln!("Error: --bundle-id can’t be empty");
                    return EX_USAGE;
                }
            }
            let options = LoopTargetOptions {
                window_id,
                bundle_id,
                screen_id,
            };
            execute(&LoopRoute::Run(target), &options, json, !no_launch)
        }
        CliCommand::Launch => launch(),
    }
}

// ---------------------------------------------------------------------------
// Running one request
// ---------------------------------------------------------------------------

/// Sends one route and renders its response; returns the process exit code.
fn execute(route: &LoopRoute, options: &LoopTargetOptions, json: bool, auto_launch: bool) -> i32 {
    let request = match route.url(options) {
        Ok(request) => request,
        Err(error) => return report_automation_error(&error, json),
    };
    let raw = match send_request(&request, auto_launch) {
        Ok(raw) => raw,
        Err(error) => return report_client_error(&error, json),
    };
    let response: LoopAutomationResponse = match serde_json::from_str(&raw) {
        Ok(response) => response,
        Err(_) => {
            return report_client_error(
                &ClientError::Unavailable(MESSAGE_UNREADABLE_RESPONSE.to_string()),
                json,
            );
        }
    };
    if json {
        // docs/06 §7.3: `--json` prints the daemon's answer verbatim, errors included.
        println!("{}", raw.trim());
        return response.exit_code();
    }
    if !response.is_success() {
        match response.error.as_ref() {
            Some(error) => print_error_lines(&automation_error_lines(error)),
            None => eprintln!("Error: Command failed"),
        }
        return response.exit_code();
    }
    if let Some(result) = response.result.as_ref() {
        if let Some(text) = render_result(result) {
            println!("{text}");
        }
    }
    0
}

/// `loop launch`: wake a running daemon, or open Loop (docs/06 §15 decision 2).
fn launch() -> i32 {
    // A running daemon reloads its settings and answers; nothing else is needed here.
    if send_request("loop://internal/reload", false).is_ok() {
        return 0;
    }
    match spawn_daemon(&["--settings"]) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Error: {}", error.message());
            1
        }
    }
}

/// Reports an error produced by the CLI itself (route/option validation).
fn report_automation_error(error: &LoopAutomationError, json: bool) -> i32 {
    if json {
        let envelope = LoopAutomationResponse::from_error(error.clone());
        if let Ok(text) = serde_json::to_string(&envelope) {
            println!("{text}");
        }
    } else {
        print_error_lines(&automation_error_lines(error));
    }
    error.exit_code()
}

/// Reports a local failure: connection, timeout or an unreadable response.
fn report_client_error(error: &ClientError, json: bool) -> i32 {
    let automation_error = LoopAutomationError::new(error.code(), error.message());
    if json {
        let envelope = LoopAutomationResponse::from_error(automation_error);
        if let Ok(text) = serde_json::to_string(&envelope) {
            println!("{text}");
        }
    } else {
        eprintln!("Error: {}", error.message());
    }
    error.code().exit_code()
}

/// The `Error: …` / `Try: …` / `Available commands: …` lines of a failure
/// (docs/06 §7.3).
fn automation_error_lines(error: &LoopAutomationError) -> Vec<String> {
    let message = if error.message.is_empty() {
        "Command failed".to_string()
    } else {
        error.message.clone()
    };
    let mut lines = vec![format!("Error: {message}")];
    if let Some(route) = &error.replacement_route {
        if !route.is_empty() {
            lines.push(format!("Try: {}", cli_invocation(route)));
        }
    }
    if let Some(routes) = &error.available_routes {
        if !routes.is_empty() {
            let invocations: Vec<String> =
                routes.iter().map(|route| cli_invocation(route)).collect();
            lines.push(format!("Available commands: {}", invocations.join(", ")));
        }
    }
    lines
}

/// Renders a `loop://` route as the CLI command that runs it (docs/06 §7.3).
fn cli_invocation(route: &str) -> String {
    match LoopRoute::parse(route) {
        Ok(parsed) => parsed.command_line_invocation("loop"),
        Err(_) => route.to_string(),
    }
}

fn print_error_lines(lines: &[String]) {
    for line in lines {
        eprintln!("{line}");
    }
}

// ---------------------------------------------------------------------------
// Pipe client
// ---------------------------------------------------------------------------

/// Why the CLI could not get a response.
enum ClientError {
    Unavailable(String),
    Timeout(String),
}

impl ClientError {
    fn code(&self) -> LoopAutomationErrorCode {
        match self {
            Self::Unavailable(_) => LoopAutomationErrorCode::Unavailable,
            Self::Timeout(_) => LoopAutomationErrorCode::Timeout,
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::Unavailable(message) | Self::Timeout(message) => message,
        }
    }
}

fn open_pipe() -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(PIPE_NAME)
}

/// Whether `error` means "the daemon is not listening", which auto-start may fix.
fn is_pipe_missing(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
        || matches!(error.raw_os_error(), Some(2) | Some(231))
}

/// Whether `error` means "the daemon closed the pipe", which ends a response.
fn is_pipe_closed(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::UnexpectedEof
            | std::io::ErrorKind::NotConnected
    ) || matches!(error.raw_os_error(), Some(109) | Some(232) | Some(233))
}

/// Writes `request` plus the newline framing marker and reads the response.
fn send_request(request: &str, auto_launch: bool) -> Result<String, ClientError> {
    let mut file = connect(auto_launch)?;
    let payload = format!("{request}\n");
    if let Err(error) = file
        .write_all(payload.as_bytes())
        .and_then(|()| file.flush())
    {
        return Err(ClientError::Unavailable(format!(
            "Couldn’t send the command to Loop: {error}"
        )));
    }
    read_response(file)
}

/// Connects to the daemon, starting it when allowed and necessary (docs/06 §7.6).
fn connect(auto_launch: bool) -> Result<File, ClientError> {
    let error = match open_pipe() {
        Ok(file) => return Ok(file),
        Err(error) => error,
    };
    if !is_pipe_missing(&error) {
        return Err(ClientError::Unavailable(format!(
            "Couldn’t connect to Loop at {PIPE_NAME}: {error}"
        )));
    }
    if !auto_launch {
        return Err(ClientError::Unavailable(MESSAGE_UNREACHABLE.to_string()));
    }

    spawn_daemon(&["--daemon", "--start-hidden"])?;
    let deadline = Instant::now() + AUTO_START_DEADLINE;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ClientError::Timeout(
                "Loop didn’t start in time".to_string(),
            ));
        }
        std::thread::sleep(RETRY_INTERVAL.min(remaining));
        match open_pipe() {
            Ok(file) => return Ok(file),
            Err(error) if is_pipe_missing(&error) => {}
            Err(error) => {
                return Err(ClientError::Unavailable(format!(
                    "Couldn’t connect to Loop at {PIPE_NAME}: {error}"
                )));
            }
        }
    }
}

/// Reads the response on a helper thread so the 15 s deadline also covers a hung
/// daemon (docs/06 §7.7).
fn read_response(mut file: File) -> Result<String, ClientError> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut data: Vec<u8> = Vec::new();
        let mut buffer = [0u8; 8192];
        let result = loop {
            match file.read(&mut buffer) {
                Ok(0) => break Ok(data),
                Ok(count) => {
                    data.extend_from_slice(&buffer[..count]);
                    if data.len() > MAX_RESPONSE_BYTES {
                        break Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "the response is too large",
                        ));
                    }
                }
                Err(error) if is_pipe_closed(&error) => break Ok(data),
                Err(error) => break Err(error),
            }
        };
        let _ = tx.send(result);
    });

    match rx.recv_timeout(RESPONSE_TIMEOUT) {
        Ok(Ok(data)) => match String::from_utf8(data) {
            Ok(text) if !text.trim().is_empty() => Ok(text),
            Ok(_) => Err(ClientError::Unavailable(
                "Loop closed the connection without responding".to_string(),
            )),
            Err(_) => Err(ClientError::Unavailable(
                MESSAGE_UNREADABLE_RESPONSE.to_string(),
            )),
        },
        Ok(Err(error)) => Err(ClientError::Unavailable(format!(
            "Couldn’t read Loop’s response: {error}"
        ))),
        Err(_) => Err(ClientError::Timeout(
            "Loop didn’t respond in time, so the action may still complete".to_string(),
        )),
    }
}

/// `Loop4Win.exe` to start: next to `loop.exe`, or in the per-user install folder
/// (docs/06 §15 decision 3).
fn daemon_executable() -> Option<PathBuf> {
    if let Some(directory) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
    {
        let sibling = directory.join("Loop4Win.exe");
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    let mut candidates = Vec::new();
    if let Some(base) = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
        // Current per-user install location (Loop4WinSetup.exe / install.ps1).
        candidates.push(
            PathBuf::from(&base)
                .join("Programs")
                .join("Loop4Win")
                .join("Loop4Win.exe"),
        );
        // Legacy install locations and executables, kept for upgrades from the
        // pre-Loop4Win layout.
        for folder in ["Loop", "LoopWindows"] {
            let dir = PathBuf::from(&base).join("Programs").join(folder);
            candidates.push(dir.join("Loop4Win.exe"));
            candidates.push(dir.join("LoopApp.exe"));
        }
    }
    if let Some(base) = std::env::var_os("APPDATA").filter(|value| !value.is_empty()) {
        let root = PathBuf::from(&base).join("Loop4Win");
        candidates.push(root.join("Loop4Win.exe"));
        let legacy = PathBuf::from(base).join("Loop");
        candidates.push(legacy.join("Loop4Win.exe"));
        candidates.push(legacy.join("LoopApp.exe"));
        candidates.push(legacy.join("app").join("Loop4Win.exe"));
        candidates.push(legacy.join("app").join("LoopApp.exe"));
    }
    candidates.into_iter().find(|candidate| candidate.is_file())
}

/// Starts `Loop4Win.exe` detached with the given arguments.
fn spawn_daemon(args: &[&str]) -> Result<(), ClientError> {
    let Some(executable) = daemon_executable() else {
        return Err(ClientError::Unavailable(
            "Couldn’t find Loop4Win.exe next to loop.exe or in %LOCALAPPDATA%\\Programs\\Loop4Win"
                .to_string(),
        ));
    };
    let mut command = ProcessCommand::new(&executable);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// Don't flash a console window for the background daemon (docs/06 §7.8).
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(|_child| ())
        .map_err(|error| ClientError::Unavailable(format!("Couldn’t open Loop: {error}")))
}

// ---------------------------------------------------------------------------
// Text output
// ---------------------------------------------------------------------------

/// A table column (docs/06 §7.3).
struct Column {
    title: &'static str,
    flexible: bool,
}

/// How a result is rendered: a table on a terminal, tab-separated when piped.
fn render_result(result: &LoopAutomationResult) -> Option<String> {
    let tty = std::io::stdout().is_terminal();
    let colors = colors_enabled(tty);
    match result {
        LoopAutomationResult::WindowList { windows } => {
            let columns = [
                Column {
                    title: "ID",
                    flexible: false,
                },
                Column {
                    title: "APP",
                    flexible: true,
                },
                Column {
                    title: "BUNDLE ID",
                    flexible: true,
                },
                Column {
                    title: "SIZE",
                    flexible: false,
                },
                Column {
                    title: "POSITION",
                    flexible: false,
                },
                Column {
                    title: "TITLE",
                    flexible: true,
                },
            ];
            let rows: Vec<Vec<Option<String>>> = windows
                .iter()
                .map(|window| {
                    vec![
                        Some(window.id.to_string()),
                        clean(window.app_name.as_deref()),
                        clean(window.bundle_id.as_deref()),
                        Some(size_text(&window.frame)),
                        Some(position_text(&window.frame)),
                        clean(window.title.as_deref()),
                    ]
                })
                .collect();
            let dimmed = vec![false; rows.len()];
            render_table(&columns, &rows, &dimmed, "windows", tty, colors)
        }
        LoopAutomationResult::ScreenList { screens } => {
            let columns = [
                Column {
                    title: "ID",
                    flexible: false,
                },
                Column {
                    title: "NAME",
                    flexible: true,
                },
                Column {
                    title: "SIZE",
                    flexible: false,
                },
                Column {
                    title: "POSITION",
                    flexible: false,
                },
                Column {
                    title: "MAIN",
                    flexible: false,
                },
            ];
            let rows: Vec<Vec<Option<String>>> = screens
                .iter()
                .map(|screen| {
                    vec![
                        Some(screen.id.to_string()),
                        clean(Some(screen.name.as_str())),
                        Some(size_text(&screen.frame)),
                        Some(position_text(&screen.frame)),
                        Some(if screen.is_main { "yes" } else { "no" }.to_string()),
                    ]
                })
                .collect();
            let dimmed = vec![false; rows.len()];
            render_table(&columns, &rows, &dimmed, "screens", tty, colors)
        }
        LoopAutomationResult::ActionList { actions } => {
            let columns = [
                Column {
                    title: "ACTION",
                    flexible: false,
                },
                Column {
                    title: "NAME",
                    flexible: true,
                },
                Column {
                    title: "CATEGORY",
                    flexible: true,
                },
            ];
            let rows: Vec<Vec<Option<String>>> = actions
                .iter()
                .map(|action| {
                    vec![
                        Some(action.key.clone()),
                        clean(Some(action.name.as_str())),
                        clean(Some(action.category.as_str())),
                    ]
                })
                .collect();
            let dimmed = vec![false; rows.len()];
            render_table(&columns, &rows, &dimmed, "actions", tty, colors)
        }
        LoopAutomationResult::BindingList {
            binding_kind,
            bindings,
        } => {
            let columns = [
                Column {
                    title: "TARGET",
                    flexible: false,
                },
                Column {
                    title: "ACTION",
                    flexible: true,
                },
                Column {
                    title: "TRIGGER",
                    flexible: true,
                },
                Column {
                    title: "LINKED TO",
                    flexible: false,
                },
                Column {
                    title: "NOTE",
                    flexible: true,
                },
            ];
            let rows: Vec<Vec<Option<String>>> = bindings
                .iter()
                .map(|binding| {
                    vec![
                        clean(binding.target.as_deref()),
                        clean(Some(binding_action_text(binding).as_str())),
                        clean(binding.trigger.as_deref()),
                        clean(binding.linked_target.as_deref()),
                        clean(binding.note.as_deref()),
                    ]
                })
                .collect();
            let dimmed: Vec<bool> = bindings
                .iter()
                .map(|binding| {
                    !binding.is_active || binding.target.is_none() || binding.action.is_none()
                })
                .collect();
            let empty_message = match binding_kind {
                LoopBindingKind::Keybind => "No keybinds",
                LoopBindingKind::Gesture => "No gestures",
                LoopBindingKind::RadialMenu => "No radial menu actions",
            };
            render_table(&columns, &rows, &dimmed, empty_message, tty, colors)
        }
        LoopAutomationResult::Run { action, window, .. } => {
            let name = if action.name.is_empty() {
                action.key.as_str()
            } else {
                action.name.as_str()
            };
            let mut text = format!("Ran {name}");
            if let Some(app) = window
                .as_ref()
                .and_then(|window| window.app_name.as_deref())
            {
                if !app.is_empty() {
                    text.push_str(&format!(" on {app}"));
                }
            }
            if tty {
                Some(format!("{} {text}", paint("✓", "32", colors)))
            } else {
                Some(text)
            }
        }
    }
}

/// The ACTION cell of a binding row (docs/06 §7.3).
fn binding_action_text(binding: &LoopBindingSummary) -> String {
    if let Some(action) = &binding.action {
        return action.name.clone();
    }
    if binding.kind == LoopBindingKind::Gesture && binding.id.is_none() {
        "Opens the radial menu".to_string()
    } else {
        "No action".to_string()
    }
}

/// `W×H` for a frame (docs/06 §7.3).
fn size_text(frame: &LoopRect) -> String {
    format!(
        "{}×{}",
        format_number(frame.width),
        format_number(frame.height)
    )
}

/// `x,y` for a frame (docs/06 §7.3).
fn position_text(frame: &LoopRect) -> String {
    format!("{},{}", format_number(frame.x), format_number(frame.y))
}

/// Formats a number with up to two decimals and no grouping, like the source's
/// `en_US_POSIX` number style (docs/06 §7.3).
fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let rounded = (value * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        return format!("{}", rounded.round() as i64);
    }
    let text = format!("{rounded:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Text sanitizer of the formatter: tabs become spaces, lines are trimmed and joined
/// with single spaces; empty text becomes `None` (docs/06 §7.3).
fn clean(value: Option<&str>) -> Option<String> {
    let text = value?;
    let joined = text
        .replace('\t', " ")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!joined.is_empty()).then_some(joined)
}

/// Renders one table. Returns `None` when a piped list is empty, so scripts can count
/// lines (docs/06 §7.3).
fn render_table(
    columns: &[Column],
    rows: &[Vec<Option<String>>],
    dimmed: &[bool],
    empty_message: &str,
    tty: bool,
    colors: bool,
) -> Option<String> {
    if rows.is_empty() {
        return tty.then(|| paint(empty_message, "2", colors));
    }
    if !tty {
        let lines: Vec<String> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| cell.as_deref().unwrap_or("").replace('\t', " "))
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect();
        return Some(lines.join("\n"));
    }

    // All-empty columns are hidden, except the first one (docs/06 §7.3).
    let visible: Vec<usize> = (0..columns.len())
        .filter(|index| {
            *index == 0
                || rows
                    .iter()
                    .any(|row| row.get(*index).and_then(Option::as_deref).is_some())
        })
        .collect();
    let mut widths: Vec<usize> = visible
        .iter()
        .map(|index| {
            let header = display_width(columns[*index].title);
            rows.iter()
                .map(|row| {
                    row.get(*index)
                        .and_then(Option::as_deref)
                        .map_or(0, display_width)
                })
                .fold(header, usize::max)
        })
        .collect();
    if let Some(max_width) = terminal_width() {
        loop {
            let gap = COLUMN_GAP.len() * visible.len().saturating_sub(1);
            let total: usize = widths.iter().sum::<usize>() + gap;
            if total <= max_width {
                break;
            }
            let mut squeezed = false;
            for position in (0..visible.len()).rev() {
                if columns[visible[position]].flexible && widths[position] > MIN_FLEXIBLE_WIDTH {
                    widths[position] -= 1;
                    squeezed = true;
                    break;
                }
            }
            if !squeezed {
                break;
            }
        }
    }

    let header: String = visible
        .iter()
        .enumerate()
        .map(|(position, index)| {
            pad_to_width(
                &truncate_to_width(columns[*index].title, widths[position]),
                widths[position],
            )
        })
        .collect::<Vec<_>>()
        .join(COLUMN_GAP)
        .trim_end()
        .to_string();
    let mut lines = vec![paint(&header, "2", colors)];

    for (row_index, row) in rows.iter().enumerate() {
        let is_dimmed = dimmed.get(row_index).copied().unwrap_or(false);
        let mut parts: Vec<String> = Vec::with_capacity(visible.len());
        for (position, index) in visible.iter().enumerate() {
            let width = widths[position];
            let raw = row.get(*index).and_then(Option::as_deref).unwrap_or("");
            let text = if position == 0 && raw.is_empty() {
                "—".to_string()
            } else {
                raw.to_string()
            };
            let fitted = truncate_to_width(&text, width);
            let padding = width.saturating_sub(display_width(&fitted));
            let styled = if is_dimmed || text == "—" {
                paint(&fitted, "2", colors)
            } else if position == 0 {
                paint(&fitted, "1", colors)
            } else {
                fitted
            };
            parts.push(format!("{styled}{}", " ".repeat(padding)));
        }
        let line = parts.join(COLUMN_GAP).trim_end().to_string();
        lines.push(if is_dimmed {
            paint(&line, "2", colors)
        } else {
            line
        });
    }
    Some(lines.join("\n"))
}

/// Width of the terminal when it can be guessed from `COLUMNS` (docs/06 §7.3).
fn terminal_width() -> Option<usize> {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|width| *width > 0)
}

/// Whether ANSI styles may be used (docs/06 §7.3).
fn colors_enabled(tty: bool) -> bool {
    if let Ok(no_color) = std::env::var("NO_COLOR") {
        if !no_color.is_empty() {
            return false;
        }
    }
    if let Ok(term) = std::env::var("TERM") {
        if term.eq_ignore_ascii_case("dumb") {
            return false;
        }
    }
    if let Ok(force) = std::env::var("CLICOLOR_FORCE") {
        if !force.is_empty() && force != "0" {
            return true;
        }
    }
    tty
}

/// Wraps `text` in an ANSI style when colors are on.
fn paint(text: &str, code: &str, colors: bool) -> String {
    if colors {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// Terminal columns a character occupies. ASCII is one column; East Asian wide text and
/// emoji are two (docs/06 §15 decision 5).
fn char_width(ch: char) -> usize {
    if ch == '\u{FE0F}' || ch.is_control() {
        return 0;
    }
    let code = ch as u32;
    let wide = matches!(
        code,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F000..=0x1FAFF
            | 0x20000..=0x3FFFD
    );
    if wide { 2 } else { 1 }
}

/// Sum of the columns of every character in `text`.
fn display_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

/// Pads `text` with spaces up to `width` columns.
fn pad_to_width(text: &str, width: usize) -> String {
    let current = display_width(text);
    if current >= width {
        text.to_string()
    } else {
        format!("{text}{}", " ".repeat(width - current))
    }
}

/// Truncates `text` to `width` columns, ending in `…` when it had to cut.
fn truncate_to_width(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let limit = width - 1;
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let cells = char_width(ch);
        if used + cells > limit {
            break;
        }
        out.push(ch);
        used += cells;
    }
    format!("{}…", out.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::automation::{LoopActionSummary, LoopBoundAction, LoopScreenSummary};

    fn row(cells: &[&str]) -> Vec<Option<String>> {
        cells
            .iter()
            .map(|cell| (!cell.is_empty()).then(|| (*cell).to_string()))
            .collect()
    }

    #[test]
    fn numbers_match_the_posix_style() {
        assert_eq!(format_number(1440.0), "1440");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(12.5), "12.5");
        assert_eq!(format_number(1.0 / 3.0), "0.33");
        assert_eq!(format_number(1234.567), "1234.57");
    }

    #[test]
    fn wide_characters_take_two_columns() {
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("↩"), 1);
        assert_eq!(display_width("窗口"), 4);
        assert_eq!(display_width("🪟"), 2);
        assert_eq!(truncate_to_width("abcdef", 4), "abc…");
        assert_eq!(pad_to_width("ab", 4), "ab  ");
    }

    #[test]
    fn text_cells_are_sanitized() {
        assert_eq!(
            clean(Some("  Title\twith tab  ")),
            Some("Title with tab".to_string())
        );
        assert_eq!(
            clean(Some("line one\n\n  line two  ")),
            Some("line one line two".to_string())
        );
        assert_eq!(clean(Some("   ")), None);
        assert_eq!(clean(None), None);
    }

    #[test]
    fn piped_output_is_tab_separated_without_a_header() {
        let columns = [
            Column {
                title: "TARGET",
                flexible: false,
            },
            Column {
                title: "ACTION",
                flexible: true,
            },
            Column {
                title: "TRIGGER",
                flexible: true,
            },
            Column {
                title: "NOTE",
                flexible: true,
            },
        ];
        let rows = vec![
            row(&["keybind:maximize", "Maximize", "Trigger + Enter", ""]),
            row(&["keybind:halves", "Halves", "", "No keys"]),
        ];
        let dimmed = vec![false, true];
        let text = render_table(&columns, &rows, &dimmed, "No keybinds", false, false)
            .expect("rows are present");
        assert_eq!(
            text,
            "keybind:maximize\tMaximize\tTrigger + Enter\t\nkeybind:halves\tHalves\t\tNo keys"
        );
    }

    #[test]
    fn table_output_pads_columns_and_hides_empty_ones() {
        let columns = [
            Column {
                title: "TARGET",
                flexible: false,
            },
            Column {
                title: "ACTION",
                flexible: true,
            },
            Column {
                title: "TRIGGER",
                flexible: true,
            },
            Column {
                title: "NOTE",
                flexible: true,
            },
        ];
        let rows = vec![
            row(&["keybind:maximize", "Maximize", "Trigger + Enter", ""]),
            row(&["keybind:halves", "Halves", "", "No keys"]),
        ];
        let dimmed = vec![false, true];
        let text = render_table(&columns, &rows, &dimmed, "No keybinds", true, false)
            .expect("rows are present");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        // Columns are 16 / 8 / 15 / 7 wide, separated by three spaces.
        let header = format!(
            "{:<16}   {:<8}   {:<15}   NOTE",
            "TARGET", "ACTION", "TRIGGER"
        );
        assert_eq!(lines[0], header);
        assert_eq!(lines[1], "keybind:maximize   Maximize   Trigger + Enter");
        let second = format!(
            "{:<16}   {:<8}   {:<15}   No keys",
            "keybind:halves", "Halves", ""
        );
        assert_eq!(lines[2], second);
    }

    #[test]
    fn empty_lists_are_silent_when_piped_and_named_on_a_terminal() {
        let columns = [Column {
            title: "TARGET",
            flexible: false,
        }];
        assert!(render_table(&columns, &[], &[], "No keybinds", false, false).is_none());
        assert_eq!(
            render_table(&columns, &[], &[], "No keybinds", true, false).as_deref(),
            Some("No keybinds")
        );
    }

    #[test]
    fn missing_first_column_shows_a_dash() {
        let columns = [
            Column {
                title: "TARGET",
                flexible: false,
            },
            Column {
                title: "ACTION",
                flexible: true,
            },
        ];
        let rows = vec![row(&["", "Opens the radial menu"])];
        let text = render_table(&columns, &rows, &[true], "No gestures", true, false)
            .expect("rows are present");
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[1].starts_with('—'), "{text}");
        assert!(lines[1].ends_with("Opens the radial menu"), "{text}");
    }

    #[test]
    fn actions_are_rendered_with_key_name_and_category() {
        let result = LoopAutomationResult::ActionList {
            actions: vec![LoopActionSummary {
                key: "right-half".to_string(),
                name: "Right Half".to_string(),
                category: "Halves".to_string(),
            }],
        };
        let text = render_result(&result).expect("an action row");
        assert!(text.contains("right-half"), "{text}");
        assert!(text.contains("Right Half"), "{text}");
        assert!(text.contains("Halves"), "{text}");
    }

    #[test]
    fn screens_are_rendered_with_main_column() {
        let result = LoopAutomationResult::ScreenList {
            screens: vec![LoopScreenSummary {
                id: 11,
                name: r"\\.\DISPLAY1".to_string(),
                frame: LoopRect {
                    x: 0.0,
                    y: 0.0,
                    width: 1920.0,
                    height: 1080.0,
                },
                is_main: true,
            }],
        };
        let text = render_result(&result).expect("a screen row");
        assert!(text.contains("1920×1080"), "{text}");
        assert!(text.contains("0,0"), "{text}");
        assert!(text.contains("yes"), "{text}");
    }

    #[test]
    fn run_results_name_the_action_and_the_app() {
        let result = LoopAutomationResult::Run {
            target: "right-half".to_string(),
            action: LoopBoundAction {
                key: "right-half".to_string(),
                name: "Right Half".to_string(),
            },
            window: None,
        };
        let text = render_result(&result).expect("a run summary");
        assert!(text.ends_with("Ran Right Half"), "{text}");
    }

    #[test]
    fn binding_action_cell_explains_missing_actions() {
        let gesture = LoopBindingSummary {
            kind: LoopBindingKind::Gesture,
            id: None,
            target: None,
            action: None,
            linked_target: None,
            trigger: Some("2-finger Swipe or Magnify, Title Bar Only".to_string()),
            is_active: true,
            note: Some("Can’t be run".to_string()),
        };
        assert_eq!(binding_action_text(&gesture), "Opens the radial menu");
        let keybind = LoopBindingSummary {
            kind: LoopBindingKind::Keybind,
            id: Some("link".to_string()),
            target: Some("keybind:link".to_string()),
            action: None,
            linked_target: Some("gesture:top-half".to_string()),
            trigger: Some("Trigger + L".to_string()),
            is_active: true,
            note: None,
        };
        assert_eq!(binding_action_text(&keybind), "No action");
    }

    #[test]
    fn error_lines_include_suggestions() {
        let error = LoopAutomationError::invalid_request("Unknown command: nope")
            .with_available_routes(vec![
                "loop://list/keybinds".to_string(),
                "loop://run/right-half".to_string(),
            ])
            .with_replacement_route("loop://list/windows");
        let lines = automation_error_lines(&error);
        assert_eq!(lines[0], "Error: Unknown command: nope");
        assert_eq!(lines[1], "Try: loop list windows");
        assert_eq!(
            lines[2],
            "Available commands: loop list keybinds, loop run right-half"
        );
    }

    #[test]
    fn subjects_are_matched_exactly() {
        assert_eq!(
            parse_subject("radial-menu").ok(),
            Some(LoopListSubject::RadialMenu)
        );
        assert!(parse_subject("RADIAL-MENU").is_err());
        assert!(parse_subject("all").is_err());
    }

    #[test]
    fn routes_build_the_documented_requests() {
        let options = LoopTargetOptions {
            window_id: Some(1234),
            bundle_id: None,
            screen_id: None,
        };
        let route = LoopRoute::Run(LoopTarget::parse("keybind:portrait").expect("valid target"));
        assert_eq!(
            route.url(&options).ok().as_deref(),
            Some("loop://run/keybind:portrait?windowID=1234")
        );
        assert_eq!(
            LoopRoute::List(LoopListSubject::Windows)
                .url(&LoopTargetOptions::default())
                .ok()
                .as_deref(),
            Some("loop://list/windows")
        );
    }
}
