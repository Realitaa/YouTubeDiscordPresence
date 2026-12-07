//! Discord IPC integration over PresenceForge.
//!
//! - [`client`] — one endpoint: connect, handshake, SET_ACTIVITY drain.
//! - [`manager`] — many endpoints: discovery, fan-out, app switching.
//!
//! Contract constants and the activity dialects (YouTube app id vs
//! YouTube Music app id) live here; the app-kind mapping from extension
//! values is in [`manager::AppKind`].

pub mod client;
pub mod manager;

pub use manager::{error_message, success_message, AppKind, PresenceManager};

/// Discord application id registered for plain YouTube presences.
pub const YT_APP_ID: &str = "847682519214456862";
/// Discord application id registered for YouTube Music presences.
pub const YT_MUSIC_APP_ID: &str = "1064295774592180254";
/// Sentinel the extension sends as `presenceData` to request a clear.
/// Mirrors `NMF.IDLE` in the extension.
pub const IDLE_MESSAGE: &str = "#*IDLE*#";
