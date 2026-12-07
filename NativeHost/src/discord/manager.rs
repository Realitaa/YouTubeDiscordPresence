//! Many-endpoint management: discovery, fan-out, reconnect, app switching.
//!
//! Multi-instance fan-out is part of the host contract: the host connects
//! to every discovered Discord endpoint (PresenceForge discovery covers
//! 0..9), fans each update
//! out to all of them, and keeps rediscovering so instances started after
//! the host get connected too. A per-endpoint failure never blocks the
//! others; aggregate results drive the `0_SUCCESS`/`1_CLIENT_ERROR`
//! replies the extension logs.
//!
//! The manager is single-threaded: stdin is read on the main thread and
//! discovery happens lazily at message boundaries. The 10-second
//! rediscovery cadence is approximated by rediscovering whenever a
//! message arrives after that interval elapsed — matching the
//! extension's cadence closely enough, since it sends updates about once
//! per second while playing and an idle/clear when playback stops.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use presenceforge::{DiscoveredPipe, IpcConnection};
use serde_json::{json, Value};

use crate::activity::Activity;

use super::client::{set_activity_on, Endpoint};

/// How often endpoint discovery reruns at message boundaries.
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(10);

/// Which Discord application identity the presence is shown under.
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
            Self::YouTube => super::YT_APP_ID,
            Self::YouTubeMusic => super::YT_MUSIC_APP_ID,
        }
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
    /// (Logged on startup/app switch, not on periodic scans).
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
            let mut endpoint = Endpoint::new(pipe.path.clone(), pipe.pipe_number);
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

    /// Lazy periodic rediscovery at message boundaries.
    fn maybe_discover(&mut self) {
        if self.last_discovery.elapsed() >= DISCOVERY_INTERVAL {
            self.discover_and_connect(false);
        }
    }

    fn connected_count(&self) -> usize {
        self.endpoints.iter().filter(|e| e.is_connected()).count()
    }

    /// Fan an activity out to every endpoint. On a per-endpoint connection
    /// failure, try PresenceForge's reconnect once and replay (mirrors
    /// single retry layer). Returns per-endpoint errors.
    fn fan_out(&mut self, activity: Option<&Activity>) -> Vec<(u8, String)> {
        self.maybe_discover();
        if self.connected_count() == 0 {
            // One last try right now rather than reporting failure blindly:
            // Discord may have started since the last scan.
            self.discover_and_connect(false);
        }
        let mut errors = Vec::new();
        for endpoint in &mut self.endpoints {
            let Some(mut client) = endpoint.take_client() else {
                continue;
            };
            let pipe = endpoint.pipe_number;
            let path = endpoint.path.clone();
            match set_activity_on(&mut client, activity) {
                Ok(()) => {
                    endpoint.restore_client(client);
                }
                Err(first) => match client.reconnect() {
                    Ok(_) => match set_activity_on(&mut client, activity) {
                        Ok(()) => {
                            endpoint.restore_client(client);
                        }
                        Err(e) => {
                            eprintln!("[ytdp-host] pipe {pipe} retry failed: {e}");
                            errors.push((pipe, format!("{first}; retry: {e}")));
                            endpoint.restore_client(client);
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
    /// then replay the latest activity.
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
    /// Clear on already-connected endpoints only; never rediscover
    /// while exiting (would stall behind connect timeouts).
    pub fn shutdown(&mut self) {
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

// --- replies to the extension ---
// The dispatcher in `crate::app` writes these through the
// native-messaging writer. The helpers here only format the payload.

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

// Aggregate outcomes are mirrored to stderr in the same vocabulary the
// extension logs; structured replies are emitted by the dispatcher.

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
    fn error_formatting_matches_nodehost() {
        let errs = vec![(0u8, "boom".to_string()), (2u8, "bam".to_string())];
        assert_eq!(format_errors(&errs), "Pipe 0: boom; Pipe 2: bam");
    }
}
