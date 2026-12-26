//! Discord IPC integration over PresenceForge.
//!
//! - [`client`] — one endpoint: connect, handshake, and SET_ACTIVITY.
//! - [`manager`] — many endpoints: discovery, fan-out, app switching.
//!
//! Contract constants and the activity dialects (YouTube app id vs
//! YouTube Music app id) live here; the app-kind mapping from extension
//! values is in [`manager::AppKind`].
//!
//! Logging: everything goes to **stderr** (stdout is the native-messaging
//! wire). Aggregate `0_SUCCESS:`/`1_CLIENT_ERROR:` lines are always
//! emitted; verbose lifecycle detail (discovery scans, connect attempts,
//! in-flight skips, replays) is gated behind `YTDP_DEBUG=1`.

pub mod client;
pub mod manager;

pub use client::DiscordUser;
pub use manager::{error_message, success_message, AppKind, PresenceManager};

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Discord application id registered for plain YouTube presences.
pub const YT_APP_ID: &str = "847682519214456862";
/// Discord application id registered for YouTube Music presences.
pub const YT_MUSIC_APP_ID: &str = "1064295774592180254";
/// Sentinel the extension sends as `presenceData` to request a clear.
/// Mirrors `NMF.IDLE` in the extension.
pub const IDLE_MESSAGE: &str = "#*IDLE*#";

/// Whether verbose lifecycle logging is on (`YTDP_DEBUG=1`/`true`).
pub(crate) fn debug_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("YTDP_DEBUG")
            .map(|v| {
                let v = v.trim().to_ascii_lowercase();
                v == "1" || v == "true" || v == "yes"
            })
            .unwrap_or(false)
    })
}

/// Current UTC time as `HH:MM:SS.mmm`, for correlating stderr lines.
/// Computed from the Unix epoch without a datetime dependency; the
/// value is only ever compared against other lines from this process.
pub(crate) fn log_timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() % 86_400;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60,
        now.subsec_millis()
    )
}

/// Verbose lifecycle diagnostic, emitted only under `YTDP_DEBUG=1`.
/// Also appended to `$YTDP_LOG_FILE` when that env var is set — needed
/// because stderr of a Chrome-spawned host is invisible from outside.
pub(crate) fn debug_log(message: &str) {
    let line = format!("[ytdp-host][{}] {message}", log_timestamp());
    if debug_enabled() {
        eprintln!("{line}");
    }
    if let Ok(path) = std::env::var("YTDP_LOG_FILE") {
        if !path.is_empty() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path.as_str())
            {
                let _ = writeln!(f, "{line}");
            }
        }
    }
}
