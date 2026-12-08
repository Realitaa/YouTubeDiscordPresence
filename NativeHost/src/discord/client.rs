//! One Discord IPC endpoint: connection, handshake, and SET_ACTIVITY.
//!
//! PresenceForge provides endpoint discovery, specific-endpoint
//! connections (`PipeConfig::CustomPath`), the handshake (which validates
//! the READY dispatch), and packet-level `send_message`/`recv_message`.
//!
//! Because PresenceForge's typed `Activity` lacks `type` and
//! `status_display_type`, activities are sent as JSON values built from
//! this project's own typed model ([`crate::activity`]) through the
//! packet API, and responses are drained by nonce here. The drain checks
//! BOTH error shapes live Discord uses:
//!   - `evt: "ERROR"` with `data: {code, message}` (verified live), and
//!   - a top-level `"error"` field (PresenceForge's internal shape).
//! Checking only the second silently accepts rejected activities.

use std::process;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use presenceforge::ipc::Opcode;
use presenceforge::sync::DiscordIpcClient;
use presenceforge::PipeConfig;
use serde_json::{json, Value};

use crate::activity::Activity;

/// Total budget for one endpoint connect+handshake. Discord normally
/// answers in milliseconds, but under connection churn (e.g. Flatpak
/// startup/login) the READY dispatch can take several seconds; 15s
/// covers observed >10s spikes without letting a wedged endpoint block
/// the host forever.
pub(crate) const CONNECT_TIMEOUT_MS: u64 = 15_000;

/// Budget for the nonce-matched SET_ACTIVITY response drain in
/// [`set_activity_on`]. The socket is already connected and handshaken,
/// so a healthy Discord answers in milliseconds; keep this tighter
/// than the connect budget so a wedged endpoint triggers the
/// manager's reconnect-once path promptly instead of stalling fan-out.
pub(crate) const RESPONSE_TIMEOUT_MS: u64 = 5_000;

/// A single Discord endpoint (one discovered socket/pipe).
pub(crate) struct Endpoint {
    pub(crate) path: String,
    pub(crate) pipe_number: u8,
    pub(crate) client: Option<DiscordIpcClient>,
}

impl Endpoint {
    pub(crate) fn new(path: String, pipe_number: u8) -> Self {
        Self {
            path,
            pipe_number,
            client: None,
        }
    }

    /// Connect and handshake with a hard timeout. PresenceForge's sync
    /// `connect()` blocks on recv() for the READY frame with no timeout
    /// knob (the socket is private; there is no `set_read_timeout`
    /// surface). Run connect+handshake on a worker thread and abandon it
    /// after the budget: the host stays responsive, reports the failure,
    /// and can retry on the next update. A wedged worker eventually
    /// errors out on its own and exits.
    pub(crate) fn connect(&mut self, app_id: &str) -> Result<(), String> {
        let path = self.path.clone();
        let app_id_owned = app_id.to_string();
        let (tx, rx) = mpsc::channel::<Result<DiscordIpcClient, String>>();
        thread::spawn(move || {
            let result = (|| -> Result<DiscordIpcClient, String> {
                let mut client = DiscordIpcClient::new_with_config_and_timeout(
                    app_id_owned.as_str(),
                    Some(PipeConfig::CustomPath(path.clone())),
                    CONNECT_TIMEOUT_MS,
                )
                .map_err(|e| format!("socket connect to {path} failed: {e}"))?;
                client
                    .connect()
                    .map_err(|e| format!("handshake on {path} failed: {e}"))?;
                Ok(client)
            })();
            let _ = tx.send(result);
        });
        match rx.recv_timeout(Duration::from_millis(CONNECT_TIMEOUT_MS)) {
            Ok(Ok(client)) => {
                self.client = Some(client);
                Ok(())
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(format!(
                "connect+handshake to {} timed out after {CONNECT_TIMEOUT_MS}ms",
                self.path
            )),
        }
    }

    pub(crate) fn close(&mut self) {
        if let Some(mut client) = self.client.take() {
            client.close();
        }
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.client.is_some()
    }

    /// Take the client out so retry logic can re-borrow freely; a failed
    /// reconnect simply leaves the endpoint disconnected.
    pub(crate) fn take_client(&mut self) -> Option<DiscordIpcClient> {
        self.client.take()
    }

    pub(crate) fn restore_client(&mut self, client: DiscordIpcClient) {
        self.client = Some(client);
    }
}

/// Sends SET_ACTIVITY for `activity` (None = clear) and drains responses
/// until the nonce matches. Returns Err with a human-readable reason when
/// Discord reports an error or the connection fails.
pub(crate) fn set_activity_on(
    client: &mut DiscordIpcClient,
    activity: Option<&Activity>,
) -> Result<(), String> {
    let nonce = uuid::Uuid::new_v4().to_string();
    let activity_value = match activity {
        Some(a) => serde_json::to_value(a).map_err(|e| e.to_string())?,
        None => Value::Null,
    };
    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": process::id(), "activity": activity_value },
        "nonce": nonce,
    });
    client
        .send_message(Opcode::Frame, &payload)
        .map_err(|e| format!("send failed: {e}"))?;

    // Bound the wait for Discord's nonce-matched response. Without this,
    // a Discord that accepts the frame but never answers wedges fan-out
    // (and therefore every subsequent native-messaging reply) forever.
    // The recv itself is still blocking; the deadline is checked between
    // frames, and a timeout is reported as a normal per-endpoint error
    // which triggers the reconnect-once path in the manager.
    let deadline = Instant::now() + Duration::from_millis(RESPONSE_TIMEOUT_MS);
    loop {
        if Instant::now() >= deadline {
            return Err(format!(
                "timed out after {RESPONSE_TIMEOUT_MS}ms waiting for Discord response"
            ));
        }
        let (opcode, response) = client
            .recv_message()
            .map_err(|e| format!("recv failed: {e}"))?;
        if opcode != Opcode::Frame {
            continue;
        }
        if response.get("evt").and_then(|e| e.as_str()) == Some("ERROR") {
            return Err(format!("Discord returned error: {response}"));
        }
        if let Some(err) = response.get("error") {
            return Err(format!("Discord returned error: {err}"));
        }
        if response.get("nonce").and_then(|n| n.as_str()) == Some(nonce.as_str()) {
            return Ok(());
        }
        // Unrelated frame (stale response/event): keep draining for ours.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_budget_covers_slow_flatpak_handshake() {
        // Investigation observed Flatpak Discord READY latencies above
        // 10s under connection churn; 5s produced NO_CLIENTS_CONNECTED.
        assert_eq!(CONNECT_TIMEOUT_MS, 15_000);
    }

    #[test]
    fn response_budget_stays_tight() {
        // SET_ACTIVITY drain must not inherit the connect budget: a
        // wedged endpoint should fail fast into reconnect-once.
        assert_eq!(RESPONSE_TIMEOUT_MS, 5_000);
    }
}
