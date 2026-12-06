//! Discord IPC integration over PresenceForge.
//!
//! PresenceForge provides endpoint discovery (`IpcConnection::discover_pipes`),
//! specific-endpoint connections (`PipeConfig::CustomPath`), the handshake
//! (`DiscordIpcClient::connect`, which validates the READY dispatch), and
//! packet-level `send_message`/`recv_message`.
//!
//! Because PresenceForge's typed `Activity` lacks `type` and
//! `status_display_type`, activities are sent as hand-built JSON values
//! (built from this project's own typed model in `activity.rs`) through
//! the packet API, and responses are drained by nonce here. The drain
//! checks BOTH error shapes live Discord uses:
//!   - `evt: "ERROR"` with `data: {code, message}` (verified live), and
//!   - a top-level `"error"` field (PresenceForge's internal shape).
//! Checking only the second silently accepts rejected activities.
//!
//! Multi-instance fan-out is part of the existing NodeHost contract: the
//! host connects to every discovered Discord endpoint (NodeHost scans
//! pipeIndex 0..4; PresenceForge discovery covers 0..9), fans each update
//! out to all of them, and keeps rediscovering so instances started after
//! the host get connected too. A per-endpoint failure never blocks the
//! others; aggregate results drive the `0_SUCCESS`/`1_CLIENT_ERROR`
//! replies the extension logs.
//!
//! The manager is single-threaded: stdin is read on the main thread and
//! discovery happens lazily at message boundaries (plus once at startup).
//! NodeHost's 10-second rediscovery interval is approximated by
//! rediscovering whenever a message arrives after that interval elapsed,
//! which matches the extension's behaviour closely enough: the extension
//! sends updates about once per second while playing and an idle/clear
//! when playback stops, so discovery stays fresh during active use.

use std::collections::HashSet;
use std::process;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use presenceforge::ipc::Opcode;
use presenceforge::sync::DiscordIpcClient;
use presenceforge::{DiscoveredPipe, IpcConnection, PipeConfig};
use serde_json::{json, Value};

use crate::activity::Activity;

pub const YT_APP_ID: &str = "847682519214456862";
pub const YT_MUSIC_APP_ID: &str = "1064295774592180254";
pub const IDLE_MESSAGE: &str = "#*IDLE*#";

const DISCOVERY_INTERVAL: Duration = Duration::from_secs(10);
/// Total budget for one endpoint connect+handshake. Discord normally
/// answers in milliseconds; without a bound, a wedged Discord IPC
/// endpoint blocks the host (and therefore the first native-messaging
/// reply) forever. Verified in the field after many back-to-back test
/// connections left `sync::DiscordIpcClient::connect()` waiting on a
/// READY frame that never arrived.
const CONNECT_TIMEOUT_MS: u64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppKind {
    YouTube,
    YouTubeMusic,
}

impl AppKind {
    pub fn from_extension_value(v: &str) -> Option<Self> {
        match v {
            "youtube" => Some(Self::YouTube),
            "youtubeMusic" => Some(Self::YouTubeMusic),
            _ => None,
        }
    }

    pub fn app_id(self) -> &'static str {
        match self {
            Self::YouTube => YT_APP_ID,
            Self::YouTubeMusic => YT_MUSIC_APP_ID,
        }
    }
}

struct Endpoint {
    path: String,
    pipe_number: u8,
    client: Option<DiscordIpcClient>,
}

impl Endpoint {
    fn connect(&mut self, app_id: &str) -> Result<(), String> {
        // PresenceForge's sync `connect()` blocks on recv() for the READY
        // frame with no timeout knob (the socket is private; there is no
        // set_read_timeout surface). Run connect+handshake on a worker
        // thread and abandon it after CONNECT_TIMEOUT_MS: the host stays
        // responsive, reports the failure to the extension, and can retry
        // on the next update. A wedged worker eventually errors out on its
        // own (Discord eventually closes or the socket errors) and exits.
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

    fn close(&mut self) {
        if let Some(mut client) = self.client.take() {
            client.close();
        }
    }
}

/// Sends SET_ACTIVITY for `activity` (None = clear) and drains responses
/// until the nonce matches. Returns Err with a human-readable reason when
/// Discord reports an error or the connection fails.
fn set_activity_on(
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
    // which triggers the reconnect-once path in `fan_out`.
    let deadline = Instant::now() + Duration::from_millis(CONNECT_TIMEOUT_MS);
    loop {
        if Instant::now() >= deadline {
            return Err(format!(
                "timed out after {CONNECT_TIMEOUT_MS}ms waiting for Discord response"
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

/// Owns every Discord endpoint connection and the current application.
pub struct PresenceManager {
    endpoints: Vec<Endpoint>,
    current_app: AppKind,
    last_discovery: Instant,
}

impl PresenceManager {
    pub fn new() -> Self {
        // Intentionally no discovery here: `main` must enter the
        // native-messaging read loop immediately so a version query is
        // answered even if Discord is absent or slow to handshake.
        // `fan_out` triggers discovery before the first presence push,
        // and the 10s boundary keeps later scans fresh.
        Self {
            endpoints: Vec::new(),
            current_app: AppKind::YouTube,
            last_discovery: Instant::now() - DISCOVERY_INTERVAL,
        }
    }

    pub fn current_app(&self) -> AppKind {
        self.current_app
    }

    /// Discover endpoints and connect to any not already connected.
    /// `log_summary` controls the aggregate CONNECTED_TO_* message
    /// (NodeHost logs it on startup/app switch, not on periodic scans).
    fn discover_and_connect(&mut self, log_summary: bool) -> Vec<(u8, Result<(), String>)> {
        self.last_discovery = Instant::now();
        let discovered: Vec<DiscoveredPipe> = IpcConnection::discover_pipes();
        let known: HashSet<String> = self.endpoints.iter().map(|e| e.path.clone()).collect();

        let mut results = Vec::new();
        for pipe in &discovered {
            if known.contains(&pipe.path) {
                continue;
            }
            // Same pipe_number reachable via several candidate dirs
            // (e.g. XDG dir and the /run/user fallback): connect once.
            if self.endpoints.iter().any(|e| e.path == pipe.path) {
                continue;
            }
            let mut endpoint = Endpoint {
                path: pipe.path.clone(),
                pipe_number: pipe.pipe_number,
                client: None,
            };
            match endpoint.connect(self.current_app.app_id()) {
                Ok(()) => {
                    log_success(&format!("CONNECTED_TO_PIPE_{}", pipe.pipe_number));
                    results.push((pipe.pipe_number, Ok(())));
                    self.endpoints.push(endpoint);
                }
                Err(e) => {
                    eprintln!("[ytdp-host] connect pipe {} failed: {e}", pipe.pipe_number);
                    results.push((pipe.pipe_number, Err(e)));
                }
            }
        }

        if log_summary {
            if self.endpoints.is_empty() {
                log_error("NO_DISCORD_CLIENTS_CONNECTED", None);
            } else {
                log_success(&format!(
                    "CONNECTED_TO_{}_DISCORD_CLIENTS",
                    self.endpoints.len()
                ));
            }
        }
        results
    }

    /// Lazy periodic rediscovery at message boundaries (see module docs).
    fn maybe_discover(&mut self) {
        if self.last_discovery.elapsed() >= DISCOVERY_INTERVAL {
            self.discover_and_connect(false);
        }
    }

    fn connected_count(&self) -> usize {
        self.endpoints.iter().filter(|e| e.client.is_some()).count()
    }

    /// Fan an activity out to every endpoint. On a per-endpoint connection
    /// failure, try PresenceForge's reconnect once and replay (mirrors
    /// NodeHost's single retry layer). Returns per-endpoint errors.
    fn fan_out(&mut self, activity: Option<&Activity>) -> Vec<(u8, String)> {
        self.maybe_discover();
        if self.connected_count() == 0 {
            // One last try right now rather than reporting failure blindly:
            // Discord may have started since the last scan.
            self.discover_and_connect(false);
        }
        let mut errors = Vec::new();
        for endpoint in &mut self.endpoints {
            // Take the client out so retry logic can re-borrow freely and
            // a failed reconnect simply leaves the endpoint disconnected.
            let Some(mut client) = endpoint.client.take() else {
                continue;
            };
            let pipe = endpoint.pipe_number;
            let path = endpoint.path.clone();
            match set_activity_on(&mut client, activity) {
                Ok(()) => {
                    endpoint.client = Some(client);
                }
                Err(first) => match client.reconnect() {
                    Ok(_) => match set_activity_on(&mut client, activity) {
                        Ok(()) => {
                            endpoint.client = Some(client);
                        }
                        Err(e) => {
                            eprintln!("[ytdp-host] pipe {pipe} retry failed: {e}");
                            errors.push((pipe, format!("{first}; retry: {e}")));
                            endpoint.client = Some(client);
                        }
                    },
                    Err(e) => {
                        eprintln!("[ytdp-host] pipe {pipe} ({path}) reconnect failed: {e}");
                        errors.push((pipe, format!("{first}; reconnect: {e}")));
                        // client stays dropped = endpoint disconnected;
                        // a later rediscovery creates a fresh endpoint.
                    }
                },
            }
        }
        errors
    }

    /// Update presence. Callers guarantee the app kind already matches
    /// (app switches go through `switch_app` first).
    pub fn update(&mut self, activity: &Activity) -> Result<(), String> {
        let errors = self.fan_out(Some(activity));
        if self.connected_count() == 0 && errors.is_empty() {
            return Err("NO_CLIENTS_CONNECTED".to_string());
        }
        if errors.len() == self.connected_count() && !errors.is_empty() {
            return Err(format_errors(&errors));
        }
        if errors.is_empty() {
            log_success("PRESENCE_UPDATED");
        }
        Ok(())
    }

    /// Clear presence everywhere. Best effort per endpoint.
    pub fn clear(&mut self) {
        let errors = self.fan_out(None);
        if self.endpoints.is_empty() || errors.is_empty() {
            log_success("PRESENCE_CLEARED");
        } else if errors.len() == self.connected_count() {
            log_error("CLIENT_CONNECTION_ERROR", Some(&format_errors(&errors)));
        }
    }

    /// Switch the Discord application: clear everywhere with the old app,
    /// drop all connections, rediscover, reconnect with the new app id,
    /// then replay the latest activity (NodeHost `resetPresence` flow).
    pub fn switch_app(&mut self, kind: AppKind, latest: &Activity) {
        if kind == self.current_app {
            return;
        }
        self.clear();
        for endpoint in &mut self.endpoints {
            endpoint.close();
        }
        self.endpoints.clear();
        self.current_app = kind;
        self.discover_and_connect(true);
        let _ = self.update(latest);
    }

    /// Orderly shutdown on stdin EOF: clear activity, close sockets.
    pub fn shutdown(&mut self) {
        // Clear on already-connected endpoints only; never rediscover
        // while exiting (would stall behind connect timeouts).
        for endpoint in &mut self.endpoints {
            if let Some(client) = endpoint.client.as_mut() {
                let _ = set_activity_on(client, None);
            }
        }
        for endpoint in &mut self.endpoints {
            endpoint.close();
        }
        self.endpoints.clear();
    }
}

fn format_errors(errors: &[(u8, String)]) -> String {
    errors
        .iter()
        .map(|(pipe, e)| format!("Pipe {pipe}: {e}"))
        .collect::<Vec<_>>()
        .join("; ")
}

// --- replies to the extension (NodeHost `sendExtensionMessage` parity) ---
// These are written by main.rs through the native-messaging writer; the
// helpers here only format the payload. Storage in main keeps stdout
// ownership in one place.

pub fn success_message(message: &str) -> Value {
    json!({ "data": format!("0_SUCCESS: {message}") })
}

pub fn error_message(message: &str, err: Option<&str>) -> Value {
    let data = match err {
        Some(e) => format!("1_CLIENT_ERROR: {message}: {e}"),
        None => format!("1_CLIENT_ERROR: {message}"),
    };
    json!({ "data": data })
}

// The manager logs aggregate outcomes to stderr only; structured replies
// to the extension are emitted by the dispatcher in main.rs. These two
// helpers exist so lifecycle events discovered inside the manager can be
// mirrored to stderr in the same vocabulary the extension logs.

fn log_success(message: &str) {
    eprintln!("[ytdp-host] 0_SUCCESS: {message}");
}

fn log_error(message: &str, err: Option<&str>) {
    match err {
        Some(e) => eprintln!("[ytdp-host] 1_CLIENT_ERROR: {message}: {e}"),
        None => eprintln!("[ytdp-host] 1_CLIENT_ERROR: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_kind_values_match_extension() {
        assert_eq!(
            AppKind::from_extension_value("youtube"),
            Some(AppKind::YouTube)
        );
        assert_eq!(
            AppKind::from_extension_value("youtubeMusic"),
            Some(AppKind::YouTubeMusic)
        );
        assert_eq!(AppKind::from_extension_value("other"), None);
        assert_eq!(AppKind::YouTube.app_id(), YT_APP_ID);
        assert_eq!(AppKind::YouTubeMusic.app_id(), YT_MUSIC_APP_ID);
    }

    #[test]
    fn extension_reply_formats_match_nodehost() {
        // NodeHost: `${CSM}: ${message}` / `${CEM}: ${message}` / `${CEM}: ${message}: ${err}`
        assert_eq!(
            success_message("PRESENCE_UPDATED"),
            json!({"data": "0_SUCCESS: PRESENCE_UPDATED"})
        );
        assert_eq!(
            error_message("NO_CLIENTS_CONNECTED", None),
            json!({"data": "1_CLIENT_ERROR: NO_CLIENTS_CONNECTED"})
        );
        assert_eq!(
            error_message("PRESENCE_UPDATING_ERROR", Some("Pipe 0: boom")),
            json!({"data": "1_CLIENT_ERROR: PRESENCE_UPDATING_ERROR: Pipe 0: boom"})
        );
    }

    #[test]
    fn error_formatting_matches_nodehost() {
        let errs = vec![(0u8, "boom".to_string()), (2u8, "bam".to_string())];
        assert_eq!(format_errors(&errs), "Pipe 0: boom; Pipe 2: bam");
    }
}
