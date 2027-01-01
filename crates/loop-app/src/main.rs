#![cfg_attr(not(test), windows_subsystem = "windows")]

//! Loop4Win.exe entry point: argument dispatch, logging, single instance,
//! config loading and daemon startup (batch B3 pre-step M3-1).

mod daemon;
/// Multi-language UI support (embedded translation tables, system fonts).
pub mod i18n;
/// First-run wizard (`M5-8`, `docs/09` U-13).
pub mod onboarding;
/// Per-user directory layout under `%APPDATA%\Loop4Win` (`docs/09` U-20).
mod paths;
/// Settings window (`M5-1`/`M5-7`/`M5-10`, `docs/09` U-12/U-10).
pub mod settings;
/// Interactive startup update flow (check → prompt → install → restart).
pub mod update_flow;
/// Routed multi-channel update transport (fastest of direct / system /
/// proxy / accelerator, with download fallback).
pub mod update_network;
/// GitHub Releases updater (`M6-3`, `docs/06` §12).
pub mod updater;

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::writer::MakeWriterExt;

static LOG_GUARD: OnceLock<tracing_appender::non_blocking::WorkerGuard> = OnceLock::new();

fn config_path() -> PathBuf {
    paths::config_path()
}

fn init_logging() -> anyhow::Result<()> {
    let base = paths::logs_dir();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("loop_app=info,loop_win=warn"));
    let appender = std::fs::create_dir_all(&base)
        .map_err(anyhow::Error::from)
        .and_then(|()| {
            tracing_appender::rolling::Builder::new()
                .rotation(tracing_appender::rolling::Rotation::DAILY)
                .filename_prefix("loop")
                .filename_suffix("log")
                .build(&base)
                .map_err(anyhow::Error::from)
        });
    match appender {
        Ok(appender) => {
            let (non_blocking, guard) = tracing_appender::non_blocking(appender);
            let _ = LOG_GUARD.set(guard);
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(non_blocking.and(std::io::stderr))
                .with_ansi(false)
                .try_init();
        }
        Err(error) => {
            eprintln!(
                "warning: cannot create log file in {} ({error}); logging to stderr only",
                base.display()
            );
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(std::io::stderr)
                .with_ansi(false)
                .try_init();
        }
    }
    Ok(())
}

fn run() -> anyhow::Result<()> {
    loop_win::enable_per_monitor_v2();
    paths::migrate_legacy_data();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut as_daemon = false;
    let mut start_hidden = false;
    let mut as_settings = false;
    let mut url: Option<String> = None;
    let mut wait_pid: Option<u32> = None;
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        index += 1;
        match arg.as_str() {
            "--daemon" => as_daemon = true,
            "--start-hidden" => start_hidden = true,
            "--settings" => as_settings = true,
            // `--first-run` forces the onboarding wizard (`docs/09` U-13) and
            // then opens the settings window like `--settings`.
            "--first-run" => as_settings = true,
            // `--wait-pid <PID>`: wait for the previous daemon to exit and
            // release the single-instance mutex before acquiring it (used by
            // the daemon restart after an installed update). Invalid or
            // missing values are ignored.
            "--wait-pid" => {
                if let Some(pid) = args.get(index).and_then(|value| value.parse::<u32>().ok()) {
                    wait_pid = Some(pid);
                    index += 1;
                }
            }
            other if other.starts_with("loop://") => url = Some(other.to_string()),
            other if other.ends_with("/reload") || other == "reload" => url = Some("reload".into()),
            _ => {}
        }
    }

    if as_daemon {
        init_logging()?;
        tracing::info!("Loop4Win starting (daemon, start_hidden={start_hidden})");
        // Update restart: the previous daemon is still shutting down and holds
        // the single-instance mutex; wait for it to exit before acquiring it.
        if let Some(pid) = wait_pid
            && !loop_win::wait_for_process_exit(pid, 30_000)
        {
            tracing::warn!(
                pid,
                "the previous Loop4Win daemon did not exit within 30s; retrying the instance mutex"
            );
        }
        let instance = if wait_pid.is_some() {
            // The previous daemon may exit just after the wait timeout (or
            // OpenProcess may have been denied transiently). Retry the mutex
            // for another 30s instead of exiting immediately and leaving no
            // daemon behind after a successful update.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                if let Some(guard) = loop_win::single_instance::acquire() {
                    break Some(guard);
                }
                if std::time::Instant::now() >= deadline {
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        } else {
            loop_win::single_instance::acquire()
        };
        let instance = match instance {
            Some(guard) => guard,
            None => {
                tracing::info!("another Loop4Win daemon instance is already running; exiting");
                // `docs/06` §8.4: a second instance forwards its `loop://` URL to
                // the running daemon instead of dropping it, then exits 0.
                if let Some(target) = url.as_deref() {
                    match loop_win::ipc::send_request(&url_request(target)) {
                        Ok(response) => println!("{response}"),
                        Err(error) => {
                            tracing::warn!("failed to forward the URL to the daemon: {error:#}");
                        }
                    }
                }
                return Ok(());
            }
        };
        let path = config_path();
        let _settings = loop_core::config::load_or_init(&path);
        let result = daemon::coordinator::run_daemon(path);
        drop(instance);
        if let Some(guard) = LOG_GUARD.get() {
            let _ = std::io::stderr().flush();
            let _ = guard;
        }
        return result;
    }

    // Client mode: forward loop:// URLs to the running daemon.
    if let Some(target) = url {
        let request = url_request(&target);
        match forward_to_daemon(&request) {
            Ok(response) => {
                println!("{response}");
                return Ok(());
            }
            Err(error) => {
                tracing::warn!("failed to send request to daemon: {error:#}");
                println!("{error}");
                std::process::exit(1);
            }
        }
    }

    // Plain launch (no arguments, double-click / Start menu "background"):
    // make sure the first-run wizard has run, then keep Loop in the background
    // (tray + trigger hooks). No settings window or console is opened.
    if args.is_empty() {
        let path = config_path();
        if onboarding::needs_onboarding(&path) {
            onboarding::run_onboarding(&path)?;
        }
        if let Err(error) = forward_to_daemon("internal/reload") {
            anyhow::bail!("could not start the Loop4Win daemon: {error:#}");
        }
        // A manual launch also schedules a fresh delayed update check in a
        // resident daemon (deduplicated when the daemon just started).
        if let Err(error) = forward_to_daemon("internal/update-check") {
            tracing::debug!("could not request the startup update check: {error:#}");
        }
        return Ok(());
    }

    // `--settings` / `--first-run`: open the settings window (and guarantee the
    // tray daemon is running so the trigger key works immediately).
    if as_settings {
        let path = config_path();
        // `docs/09` U-13: the first-run wizard opens before the settings window
        // while `settings.json` is missing (or `--first-run` was passed); it
        // writes the file, registers `loop://` and starts the daemon.
        if onboarding::needs_onboarding(&path) {
            onboarding::run_onboarding(&path)?;
        }
        // `docs/02` §1 / §7.1: a plain launch (or `--settings`) also makes sure
        // the daemon is running, so the trigger key works immediately and the
        // tray icon is present even when the user closed it earlier.
        if let Err(error) = forward_to_daemon("internal/reload") {
            tracing::warn!("could not ensure the Loop4Win daemon is running: {error:#}");
        } else if let Err(error) = forward_to_daemon("internal/update-check") {
            tracing::debug!("could not request the startup update check: {error:#}");
        }
        // `docs/09` U-12: the settings window (`crate::settings::open_settings`,
        // lane L1).
        return settings::open_settings(path);
    }

    println!("usage: Loop4Win [--daemon] [--start-hidden] [--settings] [--first-run] [loop://...]");
    Ok(())
}

/// The request text of a `loop://` command-line argument (`docs/06` §8.2):
/// `reload` / `loop://...reload` becomes the whitelisted `internal/reload`,
/// every other URL is sent as is.
fn url_request(target: &str) -> String {
    let lower = target.to_ascii_lowercase();
    if lower == "reload" || lower.ends_with("/reload") {
        "internal/reload".to_string()
    } else {
        target.to_string()
    }
}

/// Whether `error` says the daemon pipe does not exist (`ERROR_FILE_NOT_FOUND`,
/// the only case where the daemon is really not running, `docs/06` §8.4).
fn is_pipe_missing(error: &anyhow::Error) -> bool {
    format!("{error:#}").contains("os error 2")
}

/// Sends `request` to the running daemon; when the pipe does not exist the
/// daemon is started once and the request is retried for up to
/// [`loop_win::ipc::AUTO_START_DEADLINE`] (`docs/06` §7.6, §8.4).
fn forward_to_daemon(request: &str) -> anyhow::Result<String> {
    let first_error = match loop_win::ipc::send_request(request) {
        Ok(response) => return Ok(response),
        Err(error) => error,
    };
    if !is_pipe_missing(&first_error) {
        return Err(first_error);
    }
    launch_daemon()?;
    let deadline = std::time::Instant::now() + loop_win::ipc::AUTO_START_DEADLINE;
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            anyhow::bail!("Loop didn’t start in time: {first_error:#}");
        }
        std::thread::sleep(loop_win::ipc::RETRY_INTERVAL.min(remaining));
        match loop_win::ipc::send_request(request) {
            Ok(response) => return Ok(response),
            Err(error) if !is_pipe_missing(&error) => return Err(error),
            Err(_) => {}
        }
    }
}

/// Starts `Loop4Win.exe --daemon --start-hidden` (the login/autostart command,
/// `docs/06` §7.6) without a console window.
fn launch_daemon() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let mut command = std::process::Command::new(exe);
    command
        .args(["--daemon", "--start-hidden"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// Don't flash a console window for the background daemon (`docs/06` §7.8).
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn()?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        let message = format!("{error:#}");
        eprintln!("Loop4Win fatal error: {message}");
        // The release binary is a GUI-subsystem executable, so stderr is not
        // visible when the user double-clicks it; show a native dialog instead.
        loop_win::show_error_message("Loop4Win", &message);
        std::process::exit(1);
    }
}

/// The `loop://` command line (`M5-5`): the URL is mapped to the request text
/// the named pipe carries, and a URL that arrives while the daemon is not
/// running starts the daemon and is forwarded to it (`docs/06` §8.4).
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_is_mapped_to_the_internal_command() {
        assert_eq!(url_request("reload"), "internal/reload");
        assert_eq!(url_request("loop://internal/reload"), "internal/reload");
        assert_eq!(url_request("loop://RELOAD"), "internal/reload");
        // Everything else is forwarded unchanged.
        assert_eq!(url_request("loop://list/windows"), "loop://list/windows");
        assert_eq!(
            url_request("loop://run/right-half"),
            "loop://run/right-half"
        );
    }

    #[test]
    fn only_a_missing_pipe_autostarts_the_daemon() {
        let missing = anyhow::anyhow!(
            "couldn’t open the pipe: The system cannot find the file specified. (os error 2)"
        );
        assert!(is_pipe_missing(&missing));
        let timed_out = anyhow::anyhow!("timed out waiting for a response from the pipe");
        assert!(!is_pipe_missing(&timed_out));
        let wrapped = anyhow::Error::new(std::io::Error::from_raw_os_error(2))
            .context("couldn’t open the pipe");
        assert!(is_pipe_missing(&wrapped));
    }
}
