//! Named pipe transport for Loop's automation protocol (docs/06 §2.6, §15.1).
//!
//! # Protocol
//!
//! * Pipe name: [`PIPE_NAME`] (`\\.\pipe\loop4win`).
//! * One connection carries exactly one request and one response (docs/06 §2.5).
//! * The client writes the request text (`loop://…`), followed by a single `\n`,
//!   and then reads until the server closes the pipe. The newline is the framing
//!   marker recommended by docs/06 §2.6, because a named pipe cannot express a
//!   half-close.
//! * The server reads until the first `\n` or until the client closes its end,
//!   capped at [`MAX_REQUEST_BYTES`] (4096) bytes, trims the text and hands it to
//!   the handler. It writes the JSON envelope back, flushes and disconnects, which
//!   is how the client knows the response is complete (docs/06 §2.4 step 7).
//! * Requests larger than [`MAX_REQUEST_BYTES`] are answered with an
//!   `invalidRequest` envelope ("The request is too long"), reads that take longer
//!   than [`IO_TIMEOUT`] with "Loop didn’t receive the full request in time"
//!   (docs/06 §2.4 step 3). Both mirror `LoopSocketManager.handleConnection`.
//! * Every connection is served on its own task, so a slow request never blocks
//!   another client (docs/06 §2.5, §2.6); the handler itself runs on the blocking
//!   pool because the daemon answers it through the coordinator thread.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};

/// Default pipe name shared by the daemon and its clients (docs/06 §2.6, §15.1).
pub const PIPE_NAME: &str = r"\\.\pipe\loop4win";

/// Largest request the server accepts (docs/06 §1.6); longer ones get an error envelope.
pub const MAX_REQUEST_BYTES: usize = 4096;

/// Largest response a client reads (docs/06 §1.6: 16 MiB).
pub const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// Server-side read and write timeout (docs/06 §1.6: 5 s).
pub const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Client-side response timeout: the 10 s command timeout plus the server's 5 s write
/// budget (docs/06 §1.6).
pub const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);

/// Interval between connection attempts while a freshly started daemon comes up
/// (docs/06 §1.6, §7.6).
pub const RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// How long the CLI waits for an auto-started daemon (docs/06 §1.6, §7.6).
pub const AUTO_START_DEADLINE: Duration = Duration::from_secs(10);

/// Request text as read from the pipe, trimmed, ready for the automation runner.
pub type PipeRequest = String;

/// OS error code of "the pipe does not exist" (`ERROR_FILE_NOT_FOUND`).
const ERROR_FILE_NOT_FOUND: i32 = 2;
/// OS error code of "all pipe instances are busy" (`ERROR_PIPE_BUSY`).
const ERROR_PIPE_BUSY: i32 = 231;
/// OS error code of "the pipe is being closed" (`ERROR_NO_DATA`).
const ERROR_NO_DATA: i32 = 232;
/// OS error code of "the pipe has been ended" (`ERROR_PIPE_NOT_CONNECTED`).
const ERROR_PIPE_NOT_CONNECTED: i32 = 233;
/// OS error code of "the pipe is closed" (`ERROR_BROKEN_PIPE`).
const ERROR_BROKEN_PIPE: i32 = 109;

/// Response for a request that exceeds [`MAX_REQUEST_BYTES`].
const REQUEST_TOO_LONG: &str = r#"{"error":{"availableRoutes":null,"code":"invalidRequest","message":"The request is too long","replacementRoute":null},"result":null,"success":false,"version":1}"#;

/// Response for a request that did not arrive within [`IO_TIMEOUT`].
const REQUEST_TIMED_OUT: &str = r#"{"error":{"availableRoutes":null,"code":"invalidRequest","message":"Loop didn’t receive the full request in time","replacementRoute":null},"result":null,"success":false,"version":1}"#;

/// Response for an empty request.
const EMPTY_REQUEST: &str = r#"{"error":{"availableRoutes":null,"code":"invalidRequest","message":"Empty request","replacementRoute":null},"result":null,"success":false,"version":1}"#;

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// Sends a raw request text to `\\.\pipe\loop4win` and returns the raw response text.
///
/// This is the frozen `loop-win` API of docs/02 §5.5. It blocks the calling thread
/// (the CLI is synchronous) and fails when the daemon is not listening.
pub fn send_request(req: &str) -> anyhow::Result<String> {
    send_request_to(PIPE_NAME, req)
}

/// Sends a request to a specific pipe name; used by tests and by tools that run a
/// private daemon instance.
pub fn send_request_to(pipe_name: &str, req: &str) -> anyhow::Result<String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| anyhow::anyhow!("failed to start the pipe client runtime: {error}"))?;
    runtime.block_on(exchange(pipe_name, req))
}

/// Writes `req` plus the `\n` framing marker and reads the response until the server
/// closes the pipe.
async fn exchange(pipe_name: &str, req: &str) -> anyhow::Result<String> {
    let mut client = connect(pipe_name).await?;
    let mut payload = Vec::with_capacity(req.len() + 1);
    payload.extend_from_slice(req.as_bytes());
    payload.push(b'\n');

    let write_result = tokio::time::timeout(IO_TIMEOUT, async {
        client.write_all(&payload).await?;
        client.flush().await
    })
    .await;
    match write_result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => anyhow::bail!("couldn’t send the command to {pipe_name}: {error}"),
        Err(_) => anyhow::bail!("timed out sending the command to {pipe_name}"),
    }

    read_response(&mut client, pipe_name).await
}

/// Opens a client pipe. A few short retries hide the moment between one connection
/// being handed out and the server creating its next pipe instance.
async fn connect(pipe_name: &str) -> anyhow::Result<NamedPipeClient> {
    let mut last_error: Option<io::Error> = None;
    // Concurrent clients can all race for the single listening instance; retry
    // `ERROR_PIPE_BUSY` for up to ~1 s before giving up.
    for attempt in 0..64u32 {
        match ClientOptions::new().open(pipe_name) {
            Ok(client) => return Ok(client),
            Err(error) => {
                let retryable = error.kind() == io::ErrorKind::NotFound
                    || matches!(
                        error.raw_os_error(),
                        Some(ERROR_FILE_NOT_FOUND) | Some(ERROR_PIPE_BUSY)
                    );
                last_error = Some(error);
                if !retryable || attempt == 63 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(16)).await;
            }
        }
    }
    match last_error {
        Some(error) => anyhow::bail!("couldn’t open the pipe {pipe_name}: {error}"),
        None => anyhow::bail!("couldn’t open the pipe {pipe_name}"),
    }
}

/// Reads the response until the server closes the pipe, capped at
/// [`MAX_RESPONSE_BYTES`] and [`RESPONSE_TIMEOUT`].
async fn read_response(client: &mut NamedPipeClient, pipe_name: &str) -> anyhow::Result<String> {
    let mut data: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + RESPONSE_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            anyhow::bail!("timed out waiting for a response from {pipe_name}");
        }
        match tokio::time::timeout(remaining, client.read(&mut buffer)).await {
            Err(_) => anyhow::bail!("timed out waiting for a response from {pipe_name}"),
            Ok(Ok(0)) => break,
            Ok(Ok(count)) => {
                data.extend_from_slice(&buffer[..count]);
                if data.len() > MAX_RESPONSE_BYTES {
                    anyhow::bail!("the response from {pipe_name} is too large");
                }
            }
            Ok(Err(error)) if is_pipe_closed(&error) => break,
            Ok(Err(error)) => {
                anyhow::bail!("couldn’t read the response from {pipe_name}: {error}");
            }
        }
    }
    String::from_utf8(data).map_err(|error| {
        anyhow::anyhow!("the response from {pipe_name} is not valid UTF-8: {error}")
    })
}

/// Whether `error` means "the other side closed the pipe", which ends a response.
fn is_pipe_closed(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof | io::ErrorKind::NotConnected
    ) || matches!(
        error.raw_os_error(),
        Some(ERROR_BROKEN_PIPE) | Some(ERROR_NO_DATA) | Some(ERROR_PIPE_NOT_CONNECTED)
    )
}

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// Starts the pipe server on `\\.\pipe\loop4win`, answering every request with
/// `handler` (docs/02 §5.5, docs/06 §2.6).
///
/// The server runs on its own thread with a small tokio runtime and lives until the
/// process exits. Returns once the first pipe instance exists, so clients can connect
/// immediately, or with an error when the pipe could not be created (for instance
/// because another daemon already owns it).
pub fn spawn_pipe_server(
    handler: impl Fn(String) -> String + Send + Sync + 'static,
) -> anyhow::Result<()> {
    spawn_pipe_server_named(PIPE_NAME, handler)
}

/// Like [`spawn_pipe_server`] but on a custom pipe name, so tests and tools can run a
/// private instance without colliding with the daemon's pipe.
pub fn spawn_pipe_server_named(
    pipe_name: &str,
    handler: impl Fn(String) -> String + Send + Sync + 'static,
) -> anyhow::Result<()> {
    let handler: Arc<dyn Fn(String) -> String + Send + Sync> = Arc::new(handler);
    let name = pipe_name.to_string();
    let thread_name = format!("loop-ipc-{}", std::process::id());
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

    std::thread::Builder::new()
        .name(thread_name)
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name("loop-ipc-worker")
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = ready_tx.send(Err(format!(
                        "failed to start the IPC runtime for {name}: {error}"
                    )));
                    return;
                }
            };
            runtime.block_on(async move {
                let server = match ServerOptions::new().first_pipe_instance(true).create(&name) {
                    Ok(server) => server,
                    Err(error) => {
                        let _ = ready_tx
                            .send(Err(format!("failed to create the pipe {name}: {error}")));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                accept_loop(server, name, handler).await;
            });
        })
        .map_err(|error| anyhow::anyhow!("failed to spawn the IPC server thread: {error}"))?;

    match ready_rx.recv_timeout(IO_TIMEOUT) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(message)) => anyhow::bail!("{message}"),
        Err(_) => anyhow::bail!("timed out waiting for the pipe server on {pipe_name}"),
    }
}

/// Accepts connections forever, handing each one to its own task.
///
/// The next pipe instance is created before the connected one is served, so a client
/// almost never finds the pipe missing (docs/06 §2.6: one instance per connection).
async fn accept_loop(
    mut server: NamedPipeServer,
    pipe_name: String,
    handler: Arc<dyn Fn(String) -> String + Send + Sync>,
) {
    loop {
        if let Err(error) = server.connect().await {
            tracing::warn!("pipe {pipe_name}: ConnectNamedPipe failed: {error}");
            break;
        }
        let connected = server;
        match ServerOptions::new().create(&pipe_name) {
            Ok(next) => server = next,
            Err(error) => {
                tracing::error!("pipe {pipe_name}: failed to create the next instance: {error}");
                drop(connected);
                break;
            }
        }
        let handler = Arc::clone(&handler);
        tokio::spawn(async move {
            handle_connection(connected, handler).await;
        });
    }
}

/// Serves one connection: read the request, ask the handler, write the response, close.
async fn handle_connection(
    mut pipe: NamedPipeServer,
    handler: Arc<dyn Fn(String) -> String + Send + Sync>,
) {
    let response = match read_request(&mut pipe).await {
        Ok(request) if request.is_empty() => EMPTY_REQUEST.to_string(),
        Ok(request) => {
            let handler = Arc::clone(&handler);
            match tokio::task::spawn_blocking(move || handler(request)).await {
                Ok(response) => response,
                Err(error) => {
                    error_envelope("failed", &format!("Couldn’t run the request: {error}"))
                }
            }
        }
        Err(RequestError::TooLong) => REQUEST_TOO_LONG.to_string(),
        Err(RequestError::Timeout) => REQUEST_TIMED_OUT.to_string(),
        Err(RequestError::Io(message)) => error_envelope(
            "invalidRequest",
            &format!("Couldn’t read the request: {message}"),
        ),
    };

    let write_result = tokio::time::timeout(IO_TIMEOUT, async {
        pipe.write_all(response.as_bytes()).await?;
        pipe.flush().await
    })
    .await;
    match write_result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!("pipe: failed to write the response: {error}"),
        Err(_) => tracing::warn!("pipe: timed out writing the response"),
    }
    // Drop the handle without calling DisconnectNamedPipe: DisconnectNamedPipe
    // discards unread output, which truncated responses larger than the pipe
    // buffer. Closing the handle lets the client drain the response and then
    // observe EOF.
    drop(pipe);
}

/// Why a request could not be read.
enum RequestError {
    /// The request exceeded [`MAX_REQUEST_BYTES`] (docs/06 §1.6).
    TooLong,
    /// The client did not finish writing within [`IO_TIMEOUT`].
    Timeout,
    /// Any other read failure, with a human readable description.
    Io(String),
}

/// Reads one request: everything up to the first `\n` (or until the client closes the
/// pipe), trimmed, at most [`MAX_REQUEST_BYTES`] bytes.
async fn read_request(pipe: &mut NamedPipeServer) -> Result<String, RequestError> {
    let mut data: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 512];
    loop {
        let count = match tokio::time::timeout(IO_TIMEOUT, pipe.read(&mut buffer)).await {
            Err(_) => return Err(RequestError::Timeout),
            Ok(Ok(0)) => break,
            Ok(Ok(count)) => count,
            Ok(Err(error)) if is_pipe_closed(&error) => break,
            Ok(Err(error)) => return Err(RequestError::Io(error.to_string())),
        };
        let chunk = &buffer[..count];
        let end = chunk
            .iter()
            .position(|byte| *byte == b'\n')
            .unwrap_or(chunk.len());
        data.extend_from_slice(&chunk[..end]);
        if data.len() > MAX_REQUEST_BYTES {
            return Err(RequestError::TooLong);
        }
        if end < chunk.len() {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&data).trim().to_string())
}

/// Builds a failure envelope for transport-level errors (docs/06 §3.4, §3.5).
///
/// `loop-win` does not depend on `serde_json`, so the shape is written out by hand;
/// it matches the envelope `loop-core` serializes.
fn error_envelope(code: &str, message: &str) -> String {
    format!(
        "{{\"error\":{{\"availableRoutes\":null,\"code\":\"{code}\",\"message\":\"{}\",\"replacementRoute\":null}},\"result\":null,\"success\":false,\"version\":1}}",
        escape_json(message)
    )
}

/// Escapes a string for embedding in a JSON string literal.
fn escape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if control < ' ' => {
                out.push_str(&format!("\\u{:04x}", u32::from(control)));
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pipe name unique to this process and test, so tests never collide with each
    /// other or with the running daemon.
    fn unique_pipe(tag: &str) -> String {
        format!(r"\\.\pipe\loop4win-test-{}-{tag}", std::process::id())
    }

    #[test]
    fn echo_round_trip() {
        let pipe = unique_pipe("echo");
        spawn_pipe_server_named(&pipe, |request| {
            format!("{{\"echo\":\"{}\"}}", escape_json(&request))
        })
        .expect("server should start");

        let response =
            send_request_to(&pipe, "loop://list/windows").expect("request should succeed");
        assert_eq!(response, "{\"echo\":\"loop://list/windows\"}");
    }

    #[test]
    fn newline_framing_trims_the_request() {
        let pipe = unique_pipe("framing");
        spawn_pipe_server_named(&pipe, |request| format!("[{}]", request))
            .expect("server should start");

        let response =
            send_request_to(&pipe, "  loop://run/right-half  ").expect("request should succeed");
        assert_eq!(response, "[loop://run/right-half]");
    }

    #[test]
    fn concurrent_requests_are_all_answered() {
        let pipe = unique_pipe("concurrent");
        spawn_pipe_server_named(&pipe, |request| format!("len={}", request.len()))
            .expect("server should start");

        let handles: Vec<_> = (1..=6)
            .map(|index| {
                let pipe = pipe.clone();
                std::thread::spawn(move || {
                    let request = format!("loop://run/action-{index:02}");
                    let expected = format!("len={}", request.len());
                    let response =
                        send_request_to(&pipe, &request).expect("request should succeed");
                    assert_eq!(response, expected);
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("client thread should finish");
        }
    }

    #[test]
    fn oversized_request_is_rejected() {
        let pipe = unique_pipe("oversized");
        spawn_pipe_server_named(&pipe, |request| format!("len={}", request.len()))
            .expect("server should start");

        let request = "a".repeat(MAX_REQUEST_BYTES + 100);
        let response = send_request_to(&pipe, &request).expect("the server should answer");
        assert!(response.contains("The request is too long"), "{response}");
        assert!(response.contains("\"success\":false"), "{response}");
    }

    #[test]
    fn missing_pipe_reports_an_error() {
        let pipe = format!(r"\\.\pipe\loop4win-missing-{}", std::process::id());
        let error =
            send_request_to(&pipe, "loop://list/windows").expect_err("no server is listening");
        assert!(
            error.to_string().contains("couldn’t open the pipe"),
            "{error}"
        );
    }

    #[test]
    fn json_escaping_covers_special_characters() {
        assert_eq!(escape_json("a\"b\\c\n"), "a\\\"b\\\\c\\n");
        assert_eq!(
            error_envelope("failed", "x"),
            "{\"error\":{\"availableRoutes\":null,\"code\":\"failed\",\"message\":\"x\",\"replacementRoute\":null},\"result\":null,\"success\":false,\"version\":1}"
        );
    }
}
