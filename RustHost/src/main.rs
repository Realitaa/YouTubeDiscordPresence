//! YouTubeDiscordPresence Native Messaging Host (Rust).
//!
//! Drop-in replacement for the Node.js host in `NodeHost/src/app.js`.
//! The browser extension (`Extension/`, immutable) spawns this binary as
//! host `com.ytdp.discord.presence` and exchanges length-prefixed JSON:
//!
//!   extension -> host
//!     { "getNativeVersion": true }
//!     { "presenceData": {details, state, assets, timestamps, type,
//!                        buttons?, status_display_type?},
//!       "jsApplicationType": "youtube" | "youtubeMusic", ...legacy fields }
//!     { "presenceData": "#*IDLE*#" }
//!
//!   host -> extension
//!     { "nativeVersion": "1.7.0" }
//!     { "data": "0_SUCCESS: PRESENCE_UPDATED" }
//!     { "data": "1_CLIENT_ERROR: PRESENCE_UPDATING_ERROR: Pipe 0: ..." }
//!
//! Dispatch order mirrors NodeHost `processData()` exactly:
//! idle string first, then presenceData, then getNativeVersion.
//! All diagnostics go to stderr; stdout is protocol-only.
//!
//! Modules:
//! - `native_messaging`: framing read/write.
//! - `activity`: typed payload model (extension-shaped, ms timestamps).
//! - `discord`: PresenceForge discovery/connections/fan-out/app switch.

mod activity;
mod discord;
mod native_messaging;

use std::io::{self, Write};
use std::process;

use discord::{error_message, success_message, AppKind, PresenceManager, IDLE_MESSAGE};
use native_messaging::{read_loop, write_message};

/// Must match `REQUIRED_NATIVE_VERSION` in Extension/background.js ("1.7.0")
/// and NodeHost/package.json. The extension compares versions and re-asks
/// when ours is older; reporting the same version keeps behaviour identical.
const NATIVE_VERSION: &str = "1.7.0";

fn main() {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    let mut manager = PresenceManager::new();

    let result = read_loop(&mut stdin, |message| {
        dispatch(&message, &mut manager, &mut stdout)
    });

    manager.shutdown();

    match result {
        Ok(()) => {}
        Err(e) => {
            eprintln!("[ytdp-host] native messaging stream ended: {e}");
            // Best-effort notice; the browser already treats a closed or
            // broken host pipe as "desktop component not installed".
            let _ = write_message(
                &mut stdout,
                &error_message("FATAL_RUNTIME_ERROR", Some(&e.to_string())),
            );
            let _ = stdout.flush();
            process::exit(1);
        }
    }
}

/// Handle one incoming message. Returns false only if writing the reply
/// failed (host stdout broken -> nothing more can be delivered).
fn dispatch(
    message: &serde_json::Value,
    manager: &mut PresenceManager,
    stdout: &mut impl Write,
) -> bool {
    let presence = message.get("presenceData");

    // Idle / clear — NodeHost checks this first.
    if presence == Some(&serde_json::Value::String(IDLE_MESSAGE.to_string())) {
        if !reply(stdout, &success_message("CLEAR_REQUEST_RECEIVED")) {
            return false;
        }
        manager.clear();
        return true;
    }

    // Presence update.
    if let Some(presence_value) = presence {
        if !reply(stdout, &success_message("UPDATE_REQUEST_RECEIVED")) {
            return false;
        }
        match serde_json::from_value::<activity::Activity>(presence_value.clone()) {
            Ok(activity) => {
                handle_update(message, manager, &activity, stdout);
            }
            Err(e) => {
                let _ = reply(
                    stdout,
                    &error_message("FATAL_RUNTIME_ERROR", Some(&e.to_string())),
                );
                return false;
            }
        }
        return true;
    }

    // Version query.
    if message.get("getNativeVersion").is_some() {
        if !reply(stdout, &success_message("VERSION_REQUEST_RECEIVED")) {
            return false;
        }
        return reply(
            stdout,
            &serde_json::json!({"nativeVersion": NATIVE_VERSION}),
        );
    }

    // Unknown shape (e.g. legacy-only fields without presenceData):
    // NodeHost silently ignores it apart from the parse-error path.
    eprintln!("[ytdp-host] ignoring message without presenceData/getNativeVersion: {message}");
    true
}

fn handle_update(
    message: &serde_json::Value,
    manager: &mut PresenceManager,
    activity: &activity::Activity,
    stdout: &mut impl Write,
) {
    let requested = message
        .get("jsApplicationType")
        .and_then(|v| v.as_str())
        .and_then(AppKind::from_extension_value);

    match requested {
        Some(kind) if kind != manager.current_app() => {
            // NodeHost: clearPresence -> destroy all -> rediscover with the
            // new app id -> updatePresence with the new payload.
            manager.switch_app(kind, activity);
        }
        _ => match manager.update(activity) {
            Ok(()) => {}
            Err(e) => {
                let _ = reply(stdout, &error_message("PRESENCE_UPDATING_ERROR", Some(&e)));
                // NodeHost clears presence after a total update failure.
                manager.clear();
            }
        },
    }
}

fn reply(stdout: &mut impl Write, value: &serde_json::Value) -> bool {
    match write_message(stdout, value) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[ytdp-host] failed to write reply: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn version_matches_extension_requirement() {
        // Extension/background.js: REQUIRED_NATIVE_VERSION = "1.7.0".
        assert_eq!(NATIVE_VERSION, "1.7.0");
        assert_eq!(env!("CARGO_PKG_VERSION"), "1.7.0");
    }

    #[test]
    fn version_reply_shape() {
        let v = json!({ "nativeVersion": NATIVE_VERSION });
        assert_eq!(v["nativeVersion"], "1.7.0");
    }
}
