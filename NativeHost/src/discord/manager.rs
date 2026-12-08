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
        // Only *connected* endpoints count as known. A clientless
        // endpoint (reconnect failed) must not shadow its path forever:
        // discovery has to be able to retry it once Discord returns.
        let known = Self::known_connected_paths(&self.endpoints);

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

    /// Paths with a live connection. Clientless endpoints are excluded
    /// so rediscovery retries them instead of treating them as known.
    fn known_connected_paths(endpoints: &[Endpoint]) -> HashSet<String> {
        endpoints
            .iter()
            .filter(|e| e.is_connected())
            .map(|e| e.path.clone())
            .collect()
    }

    /// Drop endpoints whose client was lost (failed reconnect). They
    /// carry no connection worth keeping; removing them lets the next
    /// discovery pass recreate the endpoint if Discord is back.
    fn prune_disconnected(&mut self) {
        self.endpoints.retain(|e| e.is_connected());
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
                        // Client stays dropped: endpoint is disconnected
                        // and pruned below, so later discovery retries it.
                    }
                },
            }
        }
        self.prune_disconnected();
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

    #[test]
    fn known_paths_exclude_clientless_endpoints() {
        // Regression: an endpoint whose reconnect failed stays in the
        // vec with client=None. If discovery treated its path as known,
        // the path would never be retried after Discord returns.
        let endpoints = vec![Endpoint::new("/run/user/1000/discord-ipc-0".into(), 0)];
        assert!(PresenceManager::known_connected_paths(&endpoints).is_empty());
    }

    #[test]
    fn prune_disconnected_removes_clientless_endpoints() {
        let mut manager = PresenceManager::new();
        manager
            .endpoints
            .push(Endpoint::new("/tmp/discord-ipc-0".into(), 0));
        manager
            .endpoints
            .push(Endpoint::new("/tmp/discord-ipc-1".into(), 1));
        manager.prune_disconnected();
        assert!(manager.endpoints.is_empty());
        // Idempotent: pruning an empty manager is a no-op.
        manager.prune_disconnected();
        assert!(manager.endpoints.is_empty());
    }

    // --- fake Discord IPC server for lifecycle tests ---
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    struct FakeDiscord {
        path: PathBuf,
        stop: Arc<AtomicBool>,
        streams: Arc<Mutex<Vec<UnixStream>>>,
        accept_thread: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeDiscord {
        fn start(path: PathBuf) -> Self {
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).expect("bind fake discord socket");
            listener
                .set_nonblocking(true)
                .expect("nonblocking listener");
            let stop = Arc::new(AtomicBool::new(false));
            let streams: Arc<Mutex<Vec<UnixStream>>> = Arc::new(Mutex::new(Vec::new()));
            let thread_stop = stop.clone();
            let thread_streams = streams.clone();
            let accept_thread = std::thread::spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if let Ok(clone) = stream.try_clone() {
                                thread_streams.lock().unwrap().push(clone);
                            }
                            std::thread::spawn(move || handle_conn(stream));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                path,
                stop,
                streams,
                accept_thread: Some(accept_thread),
            }
        }

        fn stop(mut self) {
            self.stop.store(true, Ordering::SeqCst);
            for s in self.streams.lock().unwrap().iter() {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            if let Some(t) = self.accept_thread.take() {
                let _ = t.join();
            }
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn handle_conn(mut stream: UnixStream) {
        let mut header = [0u8; 8];
        loop {
            if stream.read_exact(&mut header).is_err() {
                return;
            }
            let opcode = u32::from_le_bytes(header[0..4].try_into().unwrap());
            let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            if stream.read_exact(&mut body).is_err() {
                return;
            }
            let payload: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let reply: Value = if opcode == 0 {
                json!({"cmd": "DISPATCH", "data": {"v": 1, "config": {}, "user": {"id": "1", "username": "fake"}}, "evt": "READY", "nonce": null})
            } else {
                let nonce = payload.get("nonce").cloned().unwrap_or(Value::Null);
                json!({"cmd": "SET_ACTIVITY", "data": {}, "evt": null, "nonce": nonce})
            };
            let raw = serde_json::to_vec(&reply).unwrap();
            let mut out = Vec::new();
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            out.extend_from_slice(&raw);
            if stream.write_all(&out).is_err() {
                return;
            }
        }
    }

    fn fake_count(manager: &PresenceManager, path: &str) -> usize {
        manager.endpoints.iter().filter(|e| e.path == path).count()
    }

    #[test]
    fn lifecycle_recovers_after_discord_restart_without_manager_restart() {
        // Full regression for the zombie-endpoint bug: connect, kill the
        // server, fan out (reconnect fails), then bring the server back
        // and require rediscovery + successful updates on the *same*
        // manager, with no duplicate endpoints for the fake path.
        let uniq = format!(
            "ytdp-fake-{ }-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&dir).unwrap();
        let fake_path = dir.join("discord-ipc-0");
        let fake_path_str = fake_path.to_string_lossy().into_owned();
        let prev_runtime = std::env::var("XDG_RUNTIME_DIR").ok();
        std::env::set_var("XDG_RUNTIME_DIR", &dir);

        let activity = Activity {
            details: Some("lifecycle".into()),
            ..Default::default()
        };

        // Phase 1: Discord up, host connects to the fake endpoint.
        let server = FakeDiscord::start(fake_path.clone());
        let mut manager = PresenceManager::new();
        let mut endpoint = Endpoint::new(fake_path_str.clone(), 0);
        endpoint
            .connect(AppKind::YouTube.app_id())
            .expect("connect fake");
        manager.endpoints.push(endpoint);
        assert!(manager.update(&activity).is_ok());
        assert_eq!(fake_count(&manager, &fake_path_str), 1);
        assert!(manager
            .endpoints
            .iter()
            .find(|e| e.path == fake_path_str)
            .unwrap()
            .is_connected());

        // Phase 2: rediscovery must not recreate or duplicate the live endpoint.
        manager.discover_and_connect(false);
        assert_eq!(fake_count(&manager, &fake_path_str), 1);

        // Phase 3: Discord dies. Fan-out fails reconnect; the endpoint
        // must be pruned, not kept forever as a clientless zombie.
        server.stop();
        let _ = manager.update(&activity);
        assert_eq!(
            fake_count(&manager, &fake_path_str),
            0,
            "clientless endpoint must be pruned after failed reconnect"
        );

        // Phase 4: Discord returns on the same socket path. The same
        // manager must rediscover and reconnect without a restart.
        let server = FakeDiscord::start(fake_path.clone());
        manager.discover_and_connect(false);
        assert_eq!(fake_count(&manager, &fake_path_str), 1);
        assert!(manager.update(&activity).is_ok());
        manager.clear();
        let ep = manager
            .endpoints
            .iter()
            .find(|e| e.path == fake_path_str)
            .expect("fake endpoint after recovery");
        assert!(ep.is_connected(), "endpoint connected after recovery");
        server.stop();

        match prev_runtime {
            Some(v) => std::env::set_var("XDG_RUNTIME_DIR", v),
            None => std::env::remove_var("XDG_RUNTIME_DIR"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
