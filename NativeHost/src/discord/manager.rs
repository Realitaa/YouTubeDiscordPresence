//! Many-endpoint management: discovery, fan-out, reconnect, app switching.
//!
//! Multi-instance fan-out is part of the host contract: the host connects
//! to every discovered Discord endpoint (PresenceForge discovery covers
//! 0..9), fans each update out to all of them, and keeps rediscovering so
//! instances started after the host get connected too. A per-endpoint
//! failure never blocks the others; aggregate results drive the
//! `0_SUCCESS`/`1_CLIENT_ERROR` replies the extension logs.
//!
//! Lifecycle notes (Windows relaunch fix):
//! - Discovery and connect+handshake run on **background workers**. The
//!   calling thread (native-messaging loop) only polls results at
//!   message boundaries (`poll_background`), so a slow or wedged pipe
//!   open can never stall message processing for seconds.
//! - At most **one discovery scan** and **one connect attempt per
//!   endpoint path** are in flight at any time. A new scan is skipped
//!   while the previous one runs; a new connect for a path is skipped
//!   while its attempt is in flight. Attempts carry a generation; a
//!   late result from a superseded attempt is discarded, never
//!   installed over newer state.
//! - The manager remembers the latest activity (`last_activity`).
//!   Whenever a *new* endpoint finishes connecting, the activity is
//!   replayed to it immediately, so presence returns after a Discord
//!   relaunch without waiting for the extension. `clear()` empties the
//!   slot, so a cleared presence is never resurrected by replay.
//! - `tick()` drives discovery, replay and liveness probes from the main
//!   loop's timer. The extension only sends on changes, so nothing here
//!   may depend on a message arriving.
//!
//! Account selection: every send goes through `deliver`, which asks
//! `target_activity` what that endpoint's account should show. The
//! account is re-checked after each reconnect or mid-connection READY.

use std::collections::HashSet;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use presenceforge::{DiscoveredPipe, IpcConnection};
use serde_json::{json, Value};

use crate::activity::Activity;

use super::client::{DiscordUser, Endpoint, SendError, CONNECT_TIMEOUT_MS};
use super::debug_log;

/// How often endpoint discovery reruns at message boundaries.
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(10);

/// How long a connection may stay quiet before `tick` probes it.
const PROBE_INTERVAL: Duration = Duration::from_secs(10);

/// What `user`'s client should show: the latest activity, or nothing if
/// another account is selected (an unknown account never matches).
fn target_activity<'a>(
    latest: Option<&'a Activity>,
    selected: Option<&str>,
    user: Option<&DiscordUser>,
) -> Option<&'a Activity> {
    match selected {
        Some(id) if user.map(|u| u.id.as_str()) != Some(id) => None,
        _ => latest,
    }
}

/// Bring one endpoint to its target state, skipping a clear when nothing
/// is shown. If Discord announces another account during the exchange and
/// that account must not show the activity, it is cleared again.
fn deliver(
    endpoint: &mut Endpoint,
    latest: Option<&Activity>,
    selected: Option<&str>,
) -> Result<(), SendError> {
    let target = target_activity(latest, selected, endpoint.user());
    if target.is_some() {
        endpoint.send(target)?;
    }
    if target_activity(latest, selected, endpoint.user()).is_none() && endpoint.has_presence() {
        endpoint.send(None)?;
    }
    Ok(())
}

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

/// Finds candidate Discord endpoints; runs on a worker thread.
type Discovery = Arc<dyn Fn() -> Vec<DiscoveredPipe> + Send + Sync>;

/// Owns every Discord endpoint connection and the current application.
pub struct PresenceManager {
    discovery: Discovery,
    endpoints: Vec<Endpoint>,
    current_app: AppKind,
    last_discovery: Instant,
    /// Latest activity received from the extension, replayed to every
    /// endpoint that connects afterwards. `None` after a clear/idle.
    last_activity: Option<Activity>,
    /// Account id that alone receives presence; `None` = every client.
    selected_account: Option<String>,
    /// Account list last handed to the extension.
    reported_accounts: Vec<DiscordUser>,
    /// In-flight discovery scan, if any. At most one.
    discovery_rx: Option<mpsc::Receiver<Vec<DiscoveredPipe>>>,
    /// Timestamp the in-flight scan started (for timeout logging).
    discovery_started: Option<Instant>,
}

impl PresenceManager {
    pub fn new() -> Self {
        Self::with_discovery(IpcConnection::discover_pipes)
    }

    /// Like [`Self::new`] with another endpoint source. PresenceForge
    /// always scans the user's real runtime directory, so tests use this
    /// to stay away from a running Discord.
    pub fn with_discovery(
        discovery: impl Fn() -> Vec<DiscoveredPipe> + Send + Sync + 'static,
    ) -> Self {
        // Intentionally no discovery here: `main` must enter the
        // native-messaging read loop immediately so a version query is
        // answered even if Discord is absent or slow to handshake.
        // The first `tick`/`fan_out` starts discovery, and the 10s
        // interval keeps later scans fresh.
        Self {
            discovery: Arc::new(discovery),
            endpoints: Vec::new(),
            current_app: AppKind::YouTube,
            last_discovery: Instant::now() - DISCOVERY_INTERVAL,
            last_activity: None,
            selected_account: None,
            reported_accounts: Vec::new(),
            discovery_rx: None,
            discovery_started: None,
        }
    }

    pub fn current_app(&self) -> AppKind {
        self.current_app
    }

    /// Latest activity kept for replay; `None` before the first update
    /// and after a clear. Exposed for tests/diagnostics.
    pub fn last_activity(&self) -> Option<&Activity> {
        self.last_activity.as_ref()
    }

    /// Restrict presence to one Discord account (`None` or empty = all).
    /// Takes effect on the next `update`/`switch_app`.
    pub fn select_account(&mut self, id: Option<&str>) {
        self.selected_account = id.filter(|id| !id.is_empty()).map(str::to_string);
    }

    /// Accounts behind the live connections, one entry per account.
    pub fn accounts(&self) -> Vec<DiscordUser> {
        let mut accounts: Vec<DiscordUser> = Vec::new();
        for user in self.endpoints.iter().filter_map(Endpoint::user) {
            if !accounts.iter().any(|known| known.id == user.id) {
                accounts.push(user.clone());
            }
        }
        accounts
    }

    /// Accounts for an explicit request; counts as reported.
    pub fn report_accounts(&mut self) -> Vec<DiscordUser> {
        self.reported_accounts = self.accounts();
        self.reported_accounts.clone()
    }

    /// The account list, if it changed since it was last reported.
    pub fn take_account_change(&mut self) -> Option<Vec<DiscordUser>> {
        (self.accounts() != self.reported_accounts).then(|| self.report_accounts())
    }

    /// Periodic work, independent of incoming messages: collect
    /// background results, rediscover, and probe quiet connections.
    pub fn tick(&mut self) {
        self.poll_background();
        let interval = if self.last_activity.is_some() && self.connected_count() == 0 {
            Self::RECOVERY_INTERVAL
        } else {
            DISCOVERY_INTERVAL
        };
        if self.last_discovery.elapsed() >= interval && !self.has_inflight_discovery() {
            self.begin_discovery();
        }
        self.probe_quiet_endpoints();
    }

    /// PresenceForge has no disconnect event, so a closed Discord is only
    /// noticed by talking to it. Re-send what each quiet endpoint should
    /// already be showing; dead connections are dropped for discovery.
    fn probe_quiet_endpoints(&mut self) {
        for endpoint in &mut self.endpoints {
            if !endpoint.is_connected() || endpoint.idle_for() < PROBE_INTERVAL {
                continue;
            }
            let latest = self.last_activity.as_ref();
            let selected = self.selected_account.as_deref();
            // An endpoint showing nothing is probed with a clear, which may
            // reveal that its account became the selected one.
            let mut result = Ok(());
            if target_activity(latest, selected, endpoint.user()).is_none() {
                result = endpoint.send(None);
            }
            if result.is_ok() {
                result = deliver(endpoint, latest, selected);
            }
            match result {
                Ok(()) => {}
                Err(SendError::Rejected(e)) => {
                    debug_log(&format!(
                        "pipe {} probe rejected: {e}",
                        endpoint.pipe_number
                    ));
                }
                Err(SendError::Connection(e)) => {
                    debug_log(&format!("pipe {} is gone: {e}", endpoint.pipe_number));
                    endpoint.drop_client();
                }
            }
        }
        self.prune_disconnected();
    }

    fn has_inflight_discovery(&self) -> bool {
        self.discovery_rx.is_some()
    }

    /// Start a discovery scan on a worker thread unless one is already
    /// running. Returns true when a scan was started.
    fn begin_discovery(&mut self) -> bool {
        if self.discovery_rx.is_some() {
            debug_log("discovery already in flight; skipping new scan");
            return false;
        }
        let (tx, rx) = mpsc::channel::<Vec<DiscoveredPipe>>();
        let discovery = Arc::clone(&self.discovery);
        debug_log("discovery started");
        std::thread::spawn(move || {
            let _ = tx.send(discovery());
        });
        self.discovery_rx = Some(rx);
        self.discovery_started = Some(Instant::now());
        self.last_discovery = Instant::now();
        true
    }

    /// Collect a finished discovery scan (non-blocking) and kick off
    /// connects for newly seen endpoints. Returns true if a scan result
    /// was consumed this call.
    fn collect_discovery(&mut self) -> bool {
        let Some(rx) = self.discovery_rx.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Ok(discovered) => {
                let started = self.discovery_started.take();
                self.discovery_rx = None;
                if let Some(t) = started {
                    debug_log(&format!(
                        "discovery finished in {}ms: {} pipe(s) found",
                        t.elapsed().as_millis(),
                        discovered.len()
                    ));
                }
                self.last_discovery = Instant::now();
                self.start_connects_for(&discovered);
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                // Worker exited without sending (panic in discovery).
                debug_log("discovery worker exited without a result");
                self.discovery_rx = None;
                self.discovery_started = None;
                self.last_discovery = Instant::now();
                true
            }
        }
    }

    /// Start background connects for discovered pipes that are neither
    /// connected nor already connecting. Synchronous world only ever
    /// goes through here; callers needing results use `poll_connects`
    /// at the next message boundary (or `discover_and_connect`).
    fn start_connects_for(&mut self, discovered: &[DiscoveredPipe]) {
        let known = Self::known_connected_paths(&self.endpoints);
        for pipe in discovered {
            if known.contains(&pipe.path) {
                continue;
            }
            if let Some(existing) = self.endpoints.iter_mut().find(|e| e.path == pipe.path) {
                if existing.is_connected() {
                    continue;
                }
                if existing.has_pending_connect() {
                    debug_log(&format!(
                        "pipe {} connect already in flight (gen {:?}); skipping duplicate",
                        pipe.pipe_number,
                        existing.pending_generation()
                    ));
                    continue;
                }
                match existing.begin_connect(self.current_app.app_id()) {
                    Some(gen) => debug_log(&format!(
                        "connect pipe {} ({}) started gen={gen}",
                        pipe.pipe_number, pipe.path
                    )),
                    None => debug_log(&format!(
                        "pipe {} connect in flight; skipped",
                        pipe.pipe_number
                    )),
                }
                continue;
            }
            let mut endpoint = Endpoint::new(pipe.path.clone(), pipe.pipe_number);
            match endpoint.begin_connect(self.current_app.app_id()) {
                Some(gen) => {
                    debug_log(&format!(
                        "connect pipe {} ({}) started gen={gen}",
                        pipe.pipe_number, pipe.path
                    ));
                    self.endpoints.push(endpoint);
                }
                None => debug_log(&format!(
                    "pipe {} fresh endpoint unexpectedly in flight; skipped",
                    pipe.pipe_number
                )),
            }
        }
    }

    /// Poll all background work without blocking: finished discovery,
    /// finished connects, and connect attempts that exceeded the hard
    /// budget (cancelled; their late results are discarded by the
    /// generation check in `Endpoint::poll_connect`).
    ///
    /// Called at every message boundary — this is what keeps the
    /// native-messaging loop responsive while recovery runs.
    pub fn poll_background(&mut self) {
        self.collect_discovery();
        self.poll_connects();
    }

    fn poll_connects(&mut self) {
        let mut newly_connected: Vec<usize> = Vec::new();
        for (idx, endpoint) in self.endpoints.iter_mut().enumerate() {
            if endpoint.is_connected() {
                continue;
            }
            // Bound every attempt: past the budget, abandon it. The
            // worker may still finish later; its result is dropped by
            // generation check / closed on arrival, never installed.
            let expired = endpoint.pending_generation().is_some()
                && endpoint
                    .pending_started_elapsed()
                    .map(|e| e >= Duration::from_millis(CONNECT_TIMEOUT_MS))
                    .unwrap_or(false);
            if expired {
                debug_log(&format!(
                    "pipe {} connect timed out after {}ms; cancelling attempt gen={:?}",
                    endpoint.pipe_number,
                    CONNECT_TIMEOUT_MS,
                    endpoint.pending_generation()
                ));
                endpoint.cancel_pending_connect();
                continue;
            }
            match endpoint.poll_connect(None) {
                Some(Ok(())) => {
                    debug_log(&format!(
                        "pipe {} connected (gen completed)",
                        endpoint.pipe_number
                    ));
                    log_success(&format!("CONNECTED_TO_PIPE_{}", endpoint.pipe_number));
                    newly_connected.push(idx);
                }
                Some(Err(e)) => {
                    eprintln!(
                        "[ytdp-host] connect pipe {} failed: {e}",
                        endpoint.pipe_number
                    );
                }
                None => {}
            }
        }
        // Replay the latest activity to endpoints that just connected.
        // On failure keep the client: it handshaked fine, and the next
        // fan-out or probe retries it.
        for idx in newly_connected {
            let endpoint = &mut self.endpoints[idx];
            let latest = self.last_activity.as_ref();
            match deliver(endpoint, latest, self.selected_account.as_deref()) {
                Ok(()) => debug_log(&format!("pipe {} synchronised", endpoint.pipe_number)),
                Err(e) => eprintln!(
                    "[ytdp-host] pipe {} replay failed: {e}; will retry",
                    endpoint.pipe_number
                ),
            }
        }
        self.prune_disconnected();
    }

    /// Discover endpoints and connect to any not already connected.
    /// `log_summary` controls the aggregate CONNECTED_TO_* message
    /// (Logged on startup/app switch, not on periodic scans).
    ///
    /// This is the blocking compatibility entry point (used by tests
    /// compatibility entry point (used by tests
    /// and app switching): it starts a scan + connects and waits for
    /// them with the same hard budgets as the background path, by
    /// polling in a loop. Normal message handling goes through
    /// `fan_out` + `poll_background`, which never block.
    #[allow(dead_code)]
    fn discover_and_connect(&mut self, log_summary: bool) -> Vec<(u8, Result<(), String>)> {
        let started = Instant::now();
        self.begin_discovery();
        // Wait for the scan, bounded by the connect budget.
        while self.discovery_rx.is_some()
            && started.elapsed() < Duration::from_millis(CONNECT_TIMEOUT_MS)
        {
            if self.collect_discovery() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if self.discovery_rx.is_some() {
            debug_log("discovery scan exceeded budget; abandoning scan");
            self.discovery_rx = None;
            self.discovery_started = None;
        }
        // Wait for connects kicked off by the scan, bounded likewise.
        let deadline = Instant::now() + Duration::from_millis(CONNECT_TIMEOUT_MS);
        loop {
            self.poll_connects();
            let any_pending = self.endpoints.iter().any(|e| e.has_pending_connect());
            if !any_pending || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Latest known outcome per pipe for the (test) caller.
        let mut results = Vec::new();
        for endpoint in &self.endpoints {
            if endpoint.is_connected() {
                results.push((endpoint.pipe_number, Ok(())));
            }
        }
        if log_summary {
            if self.connected_count() == 0 {
                log_error("NO_DISCORD_CLIENTS_CONNECTED", None);
            } else {
                log_success(&format!(
                    "CONNECTED_TO_{}_DISCORD_CLIENTS",
                    self.connected_count()
                ));
            }
        }
        results
    }

    /// Lazy periodic rediscovery at message boundaries. Starts a scan
    /// (non-blocking) when the interval elapsed; results are collected
    /// by `poll_background` on a later boundary.
    fn maybe_discover(&mut self) {
        if self.last_discovery.elapsed() >= DISCOVERY_INTERVAL {
            self.begin_discovery();
        }
    }

    fn activity_for(&self, endpoint: &Endpoint) -> Option<&Activity> {
        target_activity(
            self.last_activity.as_ref(),
            self.selected_account.as_deref(),
            endpoint.user(),
        )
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

    /// Drop endpoints whose client was lost (failed reconnect) **and**
    /// which have no connect attempt in flight. Endpoints with an
    /// in-flight attempt are recovery candidates, not zombies.
    fn prune_disconnected(&mut self) {
        self.endpoints
            .retain(|e| e.is_connected() || e.has_pending_connect());
    }

    /// Bring every endpoint to its target state for `last_activity`.
    /// On a per-endpoint failure, reconnect once and retry. Endpoints to
    /// clear go first, so presence never shows on two accounts at once.
    /// Returns per-endpoint errors.
    ///
    /// Never blocks on discovery/connect: background results are
    /// collected first, a scan is started if due, and endpoints still
    /// connecting are simply skipped this round (the next boundary
    /// picks them up, with replay of `last_activity`).
    /// Minimum gap between recovery scans when nothing is connected.
    /// The full `DISCOVERY_INTERVAL` applies while endpoints are live;
    /// with zero connections we must notice a relaunched Discord
    /// within a couple of update messages, not after 10 s.
    const RECOVERY_INTERVAL: Duration = Duration::from_secs(2);

    fn fan_out(&mut self) -> Vec<(u8, String)> {
        self.poll_background();
        self.maybe_discover();
        if self.connected_count() == 0 && !self.has_inflight_discovery() {
            // Nothing connected and no scan running: start one now
            // (rate-limited by RECOVERY_INTERVAL via last_discovery
            // bookkeeping in begin_discovery). Without this, a Discord
            // relaunch after the endpoint was pruned waited a full
            // discovery interval before even being looked for.
            if self.last_discovery.elapsed() >= Self::RECOVERY_INTERVAL {
                self.begin_discovery();
            }
        }
        // Collect again in case a scan finished instantly.
        self.poll_background();
        let mut errors = Vec::new();
        let latest = self.last_activity.as_ref();
        let selected = self.selected_account.as_deref();
        let (clearing, showing): (Vec<_>, Vec<_>) = self
            .endpoints
            .iter_mut()
            .filter(|e| e.is_connected())
            .partition(|e| target_activity(latest, selected, e.user()).is_none());
        for endpoint in clearing.into_iter().chain(showing) {
            let Err(first) = deliver(endpoint, latest, selected) else {
                continue;
            };
            let pipe = endpoint.pipe_number;
            // A failed reconnect leaves the endpoint disconnected; it is
            // pruned below so later discovery retries it.
            let retry = endpoint
                .reconnect()
                .map_err(|e| format!("reconnect: {e}"))
                .and_then(|()| {
                    deliver(endpoint, latest, selected).map_err(|e| format!("retry: {e}"))
                });
            if let Err(e) = retry {
                eprintln!("[ytdp-host] pipe {pipe} ({}) {e}", endpoint.path);
                errors.push((pipe, format!("{first}; {e}")));
            }
        }
        self.prune_disconnected();
        errors
    }

    /// Update presence. Callers guarantee the app kind already matches
    /// (app switches go through `switch_app` first).
    ///
    /// Stores `activity` as the replay baseline *before* fan-out so a
    /// reconnecting endpoint receives it even if this round's fan-out
    /// raced connection loss.
    pub fn update(&mut self, activity: &Activity) -> Result<(), String> {
        self.last_activity = Some(activity.clone());
        let errors = self.fan_out();
        if self.connected_count() == 0 && errors.is_empty() {
            // Nothing connected yet (Discord down or still connecting):
            // activity is kept for replay once an endpoint connects.
            return Err("NO_CLIENTS_CONNECTED".to_string());
        }
        let delivered = self.endpoints.iter().any(|e| {
            e.is_connected()
                && self.activity_for(e).is_some()
                && !errors.iter().any(|(pipe, _)| *pipe == e.pipe_number)
        });
        if !delivered && !errors.is_empty() {
            return Err(format_errors(&errors));
        }
        if errors.is_empty() {
            log_success("PRESENCE_UPDATED");
        }
        Ok(())
    }

    /// Clear presence everywhere and forget the replay baseline, so a
    /// later reconnect never resurrects the cleared activity.
    pub fn clear(&mut self) {
        self.clear_connected();
    }

    /// Drop the baseline and clear endpoints that show an activity.
    fn clear_connected(&mut self) {
        self.last_activity = None;
        let errors = self.fan_out();
        if self.endpoints.is_empty() || errors.is_empty() {
            log_success("PRESENCE_CLEARED");
        } else if errors.len() == self.connected_count() {
            log_error("CLIENT_CONNECTION_ERROR", Some(&format_errors(&errors)));
        }
    }

    /// Switch the Discord application: clear everywhere with the old
    /// app, drop all connections, rediscover, reconnect with the new
    /// app id, then replay the latest activity.
    ///
    /// Non-blocking: connections are restarted in the background and
    /// `latest` becomes the replay baseline (and is pushed by the next
    /// `poll_background`/`fan_out`). The caller (`app::dispatch`) must
    /// not treat a switch as failed just because the new app's pipes
    /// are still connecting.
    pub fn switch_app(&mut self, kind: AppKind, latest: &Activity) {
        if kind == self.current_app {
            return;
        }
        self.clear_connected();
        for endpoint in &mut self.endpoints {
            endpoint.cancel_pending_connect();
            endpoint.close();
        }
        self.endpoints.clear();
        self.current_app = kind;
        self.last_activity = Some(latest.clone());
        debug_log("app switch: rediscovery started for new app id");
        self.begin_discovery();
        // Bounded wait for the common case where Discord is already up:
        // keeps the switch atomic from the extension's point of view
        // without letting a wedged pipe stall the host.
        let deadline = Instant::now() + Duration::from_millis(CONNECT_TIMEOUT_MS);
        loop {
            self.poll_background();
            if self.connected_count() > 0 || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if self.connected_count() == 0 {
            debug_log("app switch: no endpoint connected yet; recovery continues in background");
        }
    }

    /// Orderly shutdown on stdin EOF: clear activity, close sockets.
    /// Clear on already-connected endpoints only; never rediscover
    /// while exiting (would stall behind connect timeouts).
    pub fn shutdown(&mut self) {
        for endpoint in &mut self.endpoints {
            endpoint.cancel_pending_connect();
        }
        for endpoint in &mut self.endpoints {
            if endpoint.has_presence() {
                let _ = endpoint.send(None);
            }
        }
        for endpoint in &mut self.endpoints {
            endpoint.close();
        }
        self.endpoints.clear();
        self.last_activity = None;
        self.discovery_rx = None;
        self.discovery_started = None;
    }
}

fn format_errors(errors: &[(u8, String)]) -> String {
    errors
        .iter()
        .map(|(pipe, e)| format!("Pipe {pipe}: {e}"))
        .collect::<Vec<_>>()
        .join("; ")
}

impl Default for PresenceManager {
    fn default() -> Self {
        Self::new()
    }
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
    fn prune_keeps_endpoints_with_inflight_connect() {
        // An endpoint whose client is None because connect is still
        // running must NOT be pruned — pruning it was one half of the
        // relaunch bug (recovery candidate thrown away).
        let mut manager = PresenceManager::with_discovery(Vec::new);
        let mut connecting = Endpoint::new("/tmp/discord-ipc-0".into(), 0);
        connecting.begin_connect("app");
        let dead = Endpoint::new("/tmp/discord-ipc-1".into(), 1);
        manager.endpoints.push(connecting);
        manager.endpoints.push(dead);
        manager.prune_disconnected();
        assert_eq!(manager.endpoints.len(), 1);
        assert_eq!(manager.endpoints[0].pipe_number, 0);
        assert!(manager.endpoints[0].has_pending_connect());
        manager.endpoints[0].cancel_pending_connect();
        manager.prune_disconnected();
        assert!(manager.endpoints.is_empty());
    }

    #[test]
    fn clear_forgets_replay_baseline_and_update_sets_it() {
        let mut manager = PresenceManager::with_discovery(Vec::new);
        assert!(manager.last_activity().is_none());
        let activity = Activity {
            details: Some("baseline".into()),
            ..Default::default()
        };
        let _ = manager.update(&activity); // no Discord: stored anyway
        assert_eq!(
            manager.last_activity().map(|a| a.details.as_deref()),
            Some(Some("baseline"))
        );
        manager.clear();
        assert!(
            manager.last_activity().is_none(),
            "clear must prevent replay"
        );
    }
}
