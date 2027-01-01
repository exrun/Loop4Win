//! Named pipe server task (docs/06 §2.6, §15.1; task M3-9).
//!
//! The pipe transport itself lives in `loop-win::ipc`; this module turns every
//! request text into a [`DaemonMsg::Ipc`] message for the coordinator thread, waits
//! for its reply and hands the JSON envelope back to the pipe server.
//!
//! `internal/reload` is handled here instead: it is the one whitelisted internal
//! command (docs/06 §15.1) and simply asks the coordinator to re-read `settings.json`.

use std::sync::mpsc::{RecvTimeoutError, Sender, sync_channel};
use std::time::Duration;

use loop_core::automation::{LoopAutomationErrorCode, LoopAutomationResponse};

use crate::daemon::DaemonMsg;
use crate::daemon::runner::{encode_response, is_internal_reload, reload_response};

/// How long a connection waits for the coordinator to answer (docs/06 §1.6: the 10 s
/// command timeout).
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

/// Starts the pipe server on `\\.\pipe\loop4win` (docs/06 §2.6).
///
/// Every connection is answered by [`handle_pipe_request`]; the server runs on its own
/// thread for the lifetime of the daemon. Call this once from the coordinator thread
/// and keep `tx` as a sender to the coordinator's channel.
pub fn spawn_ipc_server(tx: Sender<DaemonMsg>) -> anyhow::Result<()> {
    loop_win::ipc::spawn_pipe_server(move |request| handle_pipe_request(&request, &tx))
}

/// Handles one trimmed request text and returns the JSON envelope to send back.
///
/// * `internal/reload` (docs/06 §15.1) queues [`DaemonMsg::ConfigReloaded`] and answers
///   with an empty success envelope.
/// * Everything else becomes [`DaemonMsg::Ipc`]. The coordinator answers by sending the
///   JSON envelope on the reply channel; if it does not answer within
///   [`COMMAND_TIMEOUT`] the client gets a `timeout` envelope, and if the coordinator
///   is gone an `unavailable` one (docs/06 §3.4).
pub fn handle_pipe_request(request: &str, tx: &Sender<DaemonMsg>) -> String {
    let trimmed = request.trim();
    if is_internal_reload(trimmed) {
        let _ = tx.send(DaemonMsg::ConfigReloaded);
        return encode_response(&reload_response());
    }

    let (reply_tx, reply_rx) = sync_channel::<String>(1);
    if tx
        .send(DaemonMsg::Ipc {
            request: trimmed.to_string(),
            reply: reply_tx,
        })
        .is_err()
    {
        return encode_error(
            LoopAutomationErrorCode::Unavailable,
            "Loop is shutting down and can’t run the command",
        );
    }

    match reply_rx.recv_timeout(COMMAND_TIMEOUT) {
        Ok(response) => response,
        Err(RecvTimeoutError::Timeout) => encode_error(
            LoopAutomationErrorCode::Timeout,
            "Command timed out, so the action may still complete",
        ),
        Err(RecvTimeoutError::Disconnected) => encode_error(
            LoopAutomationErrorCode::Unavailable,
            "Loop couldn’t run the command",
        ),
    }
}

/// Builds a failure envelope for a transport-level error.
pub fn encode_error(code: LoopAutomationErrorCode, message: &str) -> String {
    encode_response(&LoopAutomationResponse::error(code, message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    /// A coordinator stand-in that answers every `Ipc` message.
    fn replying_coordinator(
        rx: Receiver<DaemonMsg>,
        answer: &'static str,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            while let Ok(message) = rx.recv() {
                if let DaemonMsg::Ipc { request, reply } = message {
                    let _ = reply.send(format!("{answer}::{request}"));
                }
            }
        })
    }

    #[test]
    fn request_is_forwarded_to_the_coordinator() {
        let (tx, rx) = channel::<DaemonMsg>();
        let coordinator = replying_coordinator(rx, "{\"success\":true}");
        let response = handle_pipe_request("  loop://list/windows \n", &tx);
        assert_eq!(response, "{\"success\":true}::loop://list/windows");
        drop(tx);
        coordinator
            .join()
            .expect("coordinator thread should finish");
    }

    #[test]
    fn internal_reload_reloads_the_config_and_answers_success() {
        let (tx, rx) = channel::<DaemonMsg>();
        for text in ["loop://internal/reload", "internal/reload"] {
            let response = handle_pipe_request(text, &tx);
            let value: serde_json::Value =
                serde_json::from_str(&response).expect("valid JSON envelope");
            assert_eq!(value["version"], 1);
            assert_eq!(value["success"], true);
            assert_eq!(value["result"], serde_json::Value::Null);
            assert_eq!(value["error"], serde_json::Value::Null);
            assert!(matches!(rx.try_recv(), Ok(DaemonMsg::ConfigReloaded)));
        }
    }

    #[test]
    fn dropped_coordinator_reports_unavailable() {
        let (tx, rx) = channel::<DaemonMsg>();
        drop(rx);
        let response = handle_pipe_request("loop://list/windows", &tx);
        let value: serde_json::Value = serde_json::from_str(&response).expect("valid JSON");
        assert_eq!(value["success"], false);
        assert_eq!(value["error"]["code"], "unavailable");
        assert_eq!(
            value["error"]["message"],
            "Loop is shutting down and can’t run the command"
        );
        assert_eq!(value["result"], serde_json::Value::Null);
    }

    #[test]
    fn unanswered_request_reports_unavailable_when_the_reply_is_dropped() {
        let (tx, rx) = channel::<DaemonMsg>();
        let coordinator = std::thread::spawn(move || {
            if let Ok(DaemonMsg::Ipc { request, reply }) = rx.recv() {
                assert_eq!(request, "loop://list/screens");
                assert_eq!(reply.send(String::from("{\"ok\":1}")), Ok(()));
            }
        });
        let response = handle_pipe_request("loop://list/screens", &tx);
        assert_eq!(response, "{\"ok\":1}");
        coordinator
            .join()
            .expect("coordinator thread should finish");
    }
}
