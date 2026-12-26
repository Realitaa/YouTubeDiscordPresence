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
//!
//! Checking only the second silently accepts rejected activities.

use std::process;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use presenceforge::ipc::Opcode;
use presenceforge::sync::DiscordIpcClient;
use presenceforge::PipeConfig;
use serde::Serialize;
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

/// The Discord account logged in behind one endpoint, as announced in
/// its READY dispatch and offered to the extension for selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordUser {
    pub id: String,
    pub name: String,
}

impl DiscordUser {
    /// `None` when the READY payload carries no usable account: the
    /// connection still works, it just cannot be selected.
    pub fn from_ready(ready: &Value) -> Option<Self> {
        let user = ready.get("data")?.get("user")?;
        let text = |key: &str| {
            user.get(key)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
        };
        let id = text("id")?;
        let username = text("username")?;
        // "0" marks accounts migrated to unique usernames.
        let name = match text("discriminator") {
            Some(d) if d != "0" => format!("{username}#{d}"),
            _ => username.to_string(),
        };
        Some(Self {
            id: id.to_string(),
            name,
        })
    }
}

/// Why a SET_ACTIVITY exchange failed.
#[derive(Debug)]
pub(crate) enum SendError {
    /// Discord answered, but refused the activity. The connection is fine.
    Rejected(String),
    /// The connection is dead or unresponsive.
    Connection(String),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected(e) | Self::Connection(e) => f.write_str(e),
        }
    }
}

type Connected = (DiscordIpcClient, Option<DiscordUser>);

/// A single Discord endpoint (one discovered socket/pipe).
pub(crate) struct Endpoint {
    pub(crate) path: String,
    pub(crate) pipe_number: u8,
    client: Option<DiscordIpcClient>,
    /// Account behind the live connection.
    user: Option<DiscordUser>,
    /// Whether Discord may be showing an activity we sent on this
    /// connection. Stays true after a failed send: it may have landed.
    has_presence: bool,
    /// Last completed exchange (handshake or SET_ACTIVITY response).
    last_exchange: Instant,
    pending_connect: Option<ConnectAttempt>,
    next_generation: u64,
}

impl Endpoint {
    pub(crate) fn new(path: String, pipe_number: u8) -> Self {
        Self {
            path,
            pipe_number,
            client: None,
            user: None,
            has_presence: false,
            last_exchange: Instant::now(),
            pending_connect: None,
            next_generation: 0,
        }
    }
    pub(crate) fn close(&mut self) {
        self.cancel_pending_connect();
        if let Some(mut client) = self.client.take() {
            client.close();
        }
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.client.is_some()
    }

    /// Account behind the live connection, if connected and announced.
    pub(crate) fn user(&self) -> Option<&DiscordUser> {
        self.client.as_ref().and(self.user.as_ref())
    }

    pub(crate) fn has_presence(&self) -> bool {
        self.has_presence
    }

    pub(crate) fn idle_for(&self) -> Duration {
        self.last_exchange.elapsed()
    }

    fn install(&mut self, (client, user): Connected) {
        self.client = Some(client);
        self.user = user;
        self.has_presence = false;
        self.last_exchange = Instant::now();
    }

    /// Forget a dead connection; discovery retries the path later.
    pub(crate) fn drop_client(&mut self) {
        self.client = None;
        self.user = None;
        self.has_presence = false;
    }

    /// Send one SET_ACTIVITY (`None` = clear) and wait for its response.
    /// Also picks up an account change announced on the open connection.
    pub(crate) fn send(&mut self, activity: Option<&Activity>) -> Result<(), SendError> {
        let Some(client) = self.client.as_mut() else {
            return Err(SendError::Connection("not connected".to_string()));
        };
        self.has_presence |= activity.is_some();
        let result = set_activity_on(client, activity, &mut self.user);
        if !matches!(result, Err(SendError::Connection(_))) {
            self.last_exchange = Instant::now();
        }
        if result.is_ok() {
            self.has_presence = activity.is_some();
        }
        result
    }

    /// Reopen the connection once. The account may differ afterwards.
    /// On failure the endpoint is left disconnected.
    pub(crate) fn reconnect(&mut self) -> Result<(), String> {
        let Some(mut client) = self.client.take() else {
            return Err("not connected".to_string());
        };
        match client.reconnect() {
            Ok(ready) => {
                self.install((client, DiscordUser::from_ready(&ready)));
                Ok(())
            }
            Err(e) => {
                self.drop_client();
                Err(e.to_string())
            }
        }
    }

    /// Start a background connect for this endpoint if none is running.
    /// Returns the attempt generation (monotonic per endpoint) or `None`
    /// when an attempt is already in flight — the caller must not spawn a
    /// second one for the same path.
    pub(crate) fn begin_connect(&mut self, app_id: &str) -> Option<u64> {
        if self.pending_connect.is_some() {
            return None;
        }
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.pending_connect = Some(ConnectAttempt::spawn(
            generation,
            self.path.clone(),
            app_id.to_string(),
        ));
        Some(generation)
    }

    pub(crate) fn has_pending_connect(&self) -> bool {
        self.pending_connect.is_some()
    }

    pub(crate) fn pending_generation(&self) -> Option<u64> {
        self.pending_connect.as_ref().map(|p| p.generation())
    }

    /// Elapsed time of the in-flight attempt, if any.
    pub(crate) fn pending_started_elapsed(&self) -> Option<Duration> {
        self.pending_connect.as_ref().map(|p| p.started().elapsed())
    }

    /// Non-blocking poll of a pending connect. `None` = still running.
    /// On completion the attempt is consumed exactly once; a result
    /// whose generation no longer matches `expected` is dropped (and
    /// its client closed) instead of overwriting newer state — this is
    /// what stops a late-finishing abandoned worker from clobbering a
    /// connection installed later.
    pub(crate) fn poll_connect(&mut self, expected: Option<u64>) -> Option<Result<(), String>> {
        // Copy out what we need first so the borrow ends before we
        // assign `self.pending_connect = None` below.
        let (generation, result) = {
            let pending = self.pending_connect.as_ref()?;
            if let Some(want) = expected {
                if pending.generation() != want {
                    return None;
                }
            }
            (pending.generation(), pending.receiver.try_recv())
        };
        match result {
            Ok(Ok(connected)) => {
                // Re-check generation after recv: a newer attempt may
                // have been installed while this result was in flight.
                // A stale success is dropped (closed), never installed.
                let still_current =
                    self.pending_connect.as_ref().map(|p| p.generation()) == Some(generation);
                self.pending_connect = None;
                if !still_current {
                    drop(connected);
                    return Some(Err(format!(
                        "connect result for {} gen {} superseded; discarded",
                        self.path, generation
                    )));
                }
                self.install(connected);
                Some(Ok(()))
            }
            Ok(Err(e)) => {
                self.pending_connect = None;
                Some(Err(e))
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                // Worker thread exited without sending (panic). Treat as
                // a failed attempt so the endpoint is retried later.
                self.pending_connect = None;
                Some(Err(format!(
                    "connect worker for {} exited without a result",
                    self.path
                )))
            }
        }
    }

    /// Abandon any in-flight connect. The worker may still be blocked in
    /// the pipe open/read, but its eventual result is discarded by
    /// `poll_connect`'s generation check and any client it produced is
    /// dropped (closed) there, never installed.
    pub(crate) fn cancel_pending_connect(&mut self) {
        self.pending_connect = None;
    }

    /// Synchronous connect used by tests and the app-switch path: begin
    /// an attempt and wait for it with the hard budget. Delegates to the
    /// same coordinated machinery so behaviour cannot drift.
    #[allow(dead_code)]
    pub(crate) fn connect_blocking(&mut self, app_id: &str) -> Result<(), String> {
        let generation = match self.begin_connect(app_id) {
            Some(g) => g,
            None => match self.pending_generation() {
                Some(g) => g,
                None => return Err(format!("connect already in flight for {}", self.path)),
            },
        };
        let deadline = Instant::now() + Duration::from_millis(CONNECT_TIMEOUT_MS);
        loop {
            match self.poll_connect(Some(generation)) {
                Some(result) => return result,
                None => {
                    if Instant::now() >= deadline {
                        self.cancel_pending_connect();
                        return Err(format!(
                            "connect+handshake to {} timed out after {CONNECT_TIMEOUT_MS}ms",
                            self.path
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }
}

/// One background connect+handshake attempt for one endpoint.
///
/// The worker owns the client until it reports over the channel. If the
/// manager abandons the attempt (timeout/cancel/endpoint dropped) the
/// receiver side is dropped with the `Endpoint`; the worker's eventual
/// `tx.send` then fails harmlessly and the client it built is dropped
/// and closed — a late success can never be installed.
pub(crate) struct ConnectAttempt {
    generation: u64,
    path: String,
    started: Instant,
    receiver: mpsc::Receiver<Result<Connected, String>>,
}

impl ConnectAttempt {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    #[allow(dead_code)]
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn started(&self) -> Instant {
        self.started
    }

    fn spawn(generation: u64, path: String, app_id: String) -> Self {
        let (tx, rx) = mpsc::channel::<Result<Connected, String>>();
        let worker_path = path.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Connected, String> {
                let mut client = DiscordIpcClient::new_with_config_and_timeout(
                    app_id.as_str(),
                    Some(PipeConfig::CustomPath(worker_path.clone())),
                    CONNECT_TIMEOUT_MS,
                )
                .map_err(|e| format!("socket connect to {worker_path} failed: {e}"))?;
                let ready = client
                    .connect()
                    .map_err(|e| format!("handshake on {worker_path} failed: {e}"))?;
                Ok((client, DiscordUser::from_ready(&ready)))
            })();
            // Receiver may be gone (attempt abandoned); the client in
            // `result` is then dropped here and closed by its Drop impl.
            let _ = tx.send(result);
        });
        Self {
            generation,
            path,
            started: Instant::now(),
            receiver: rx,
        }
    }
}

impl std::fmt::Debug for ConnectAttempt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectAttempt")
            .field("generation", &self.generation)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Sends SET_ACTIVITY for `activity` (None = clear) and drains responses
/// until the nonce matches. Returns Err with a human-readable reason when
/// Discord reports an error or the connection fails. A READY seen while
/// draining (account switched inside Discord) replaces `user`.
fn set_activity_on(
    client: &mut DiscordIpcClient,
    activity: Option<&Activity>,
    user: &mut Option<DiscordUser>,
) -> Result<(), SendError> {
    let nonce = uuid::Uuid::new_v4().to_string();
    let activity_value = match activity {
        Some(a) => serde_json::to_value(a).map_err(|e| SendError::Rejected(e.to_string()))?,
        None => Value::Null,
    };
    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": process::id(), "activity": activity_value },
        "nonce": nonce,
    });
    client
        .send_message(Opcode::Frame, &payload)
        .map_err(|e| SendError::Connection(format!("send failed: {e}")))?;

    // Bound the wait for Discord's nonce-matched response. Without this,
    // a Discord that accepts the frame but never answers wedges fan-out
    // (and therefore every subsequent native-messaging reply) forever.
    // The recv itself is still blocking; the deadline is checked between
    // frames, and a timeout is reported as a normal per-endpoint error
    // which triggers the reconnect-once path in the manager.
    let deadline = Instant::now() + Duration::from_millis(RESPONSE_TIMEOUT_MS);
    loop {
        if Instant::now() >= deadline {
            return Err(SendError::Connection(format!(
                "timed out after {RESPONSE_TIMEOUT_MS}ms waiting for Discord response"
            )));
        }
        let (opcode, response) = client
            .recv_message()
            .map_err(|e| SendError::Connection(format!("recv failed: {e}")))?;
        if opcode != Opcode::Frame {
            continue;
        }
        if response.get("evt").and_then(|e| e.as_str()) == Some("READY") {
            *user = DiscordUser::from_ready(&response);
            continue;
        }
        if response.get("evt").and_then(|e| e.as_str()) == Some("ERROR") {
            return Err(SendError::Rejected(format!(
                "Discord returned error: {response}"
            )));
        }
        if let Some(err) = response.get("error") {
            return Err(SendError::Rejected(format!(
                "Discord returned error: {err}"
            )));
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
    fn ready_user_names_follow_discord_conventions() {
        let user = |u: Value| DiscordUser::from_ready(&json!({"data": {"user": u}}));
        let name = |u: Value| user(u).map(|u| u.name);
        assert_eq!(
            name(json!({"id": "1", "username": "a", "discriminator": "0"})).as_deref(),
            Some("a")
        );
        assert_eq!(
            name(json!({"id": "1", "username": "a", "discriminator": "0042"})).as_deref(),
            Some("a#0042")
        );
        assert_eq!(
            name(json!({"id": "1", "username": "a"})).as_deref(),
            Some("a")
        );
        assert!(user(json!({"id": "", "username": "a"})).is_none());
        assert!(user(json!({"id": "1"})).is_none());
        assert!(DiscordUser::from_ready(&json!({})).is_none());
    }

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

    #[test]
    fn second_begin_connect_while_pending_is_none() {
        // One in-flight attempt per path: a second begin_connect must
        // be refused while the first is running (regression for the
        // Windows relaunch busy-pipe storm).
        let mut endpoint = Endpoint::new(
            if cfg!(windows) {
                r"\\.\pipe\discord-ipc-nonexistent-ytfp".into()
            } else {
                "/nonexistent/discord-ipc-0".into()
            },
            0,
        );
        let first = endpoint.begin_connect("app");
        assert!(first.is_some(), "first attempt must start");
        assert_eq!(endpoint.pending_generation(), first);
        assert!(endpoint.has_pending_connect());
        assert!(
            endpoint.begin_connect("app").is_none(),
            "duplicate must be refused"
        );
        // Stale-generation poll can never consume the live attempt.
        assert!(
            endpoint.poll_connect(Some(first.unwrap() + 999)).is_none()
                || endpoint.has_pending_connect()
        );
        endpoint.cancel_pending_connect();
        assert!(!endpoint.has_pending_connect());
        // After cancel, a fresh attempt may start (new generation).
        let again = endpoint.begin_connect("app");
        assert!(again.is_some());
        assert_ne!(again, first);
        endpoint.cancel_pending_connect();
    }

    #[test]
    fn poll_connect_without_pending_is_none() {
        let mut endpoint = Endpoint::new("/tmp/discord-ipc-0".into(), 0);
        assert!(!endpoint.has_pending_connect());
        assert!(endpoint.poll_connect(None).is_none());
        assert!(endpoint.poll_connect(Some(7)).is_none());
    }
}
