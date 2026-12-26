//! Application lifecycle and extension-message dispatch.
//!
//! Owns the mapping from inbound Native Messaging values to presence
//! actions (see `docs/compatibility.md` for the full contract):
//!
//! - `{ "presenceData": "#*IDLE*#" }` → clear everywhere.
//! - `{ "presenceData": {...}, "jsApplicationType": ... }` → update,
//!   switching the Discord application first when the type changed.
//!   `discordAccountId` limits it to one account (absent/empty = all).
//! - `{ "getNativeVersion": true }` → version and Discord account list.
//!
//! The account list is also sent whenever it changes. Dispatch order:
//! idle string, then presenceData, then getNativeVersion. Stdout is written
//! only through [`crate::native_messaging`]; diagnostics go to stderr.

use std::io::Write;

use serde_json::{json, Value};

use crate::activity;
use crate::discord::{error_message, success_message, AppKind, PresenceManager, IDLE_MESSAGE};
use crate::native_messaging::write_message;

/// Host version reported to the extension. Must match
/// `REQUIRED_NATIVE_VERSION` in `../Extension/background.js` ("1.7.0")
/// The extension compares versions and
/// re-asks when ours is older; reporting the same version keeps behaviour
/// identical.
pub const NATIVE_VERSION: &str = "1.7.0";

/// Handle one incoming message, then report any account change it caused.
/// Returns false when the host should stop (stdout broken or a malformed
/// presence payload).
pub fn dispatch(message: &Value, manager: &mut PresenceManager, stdout: &mut impl Write) -> bool {
    handle_message(message, manager, stdout) && report_account_change(manager, stdout)
}

/// Periodic work between messages. Returns false if stdout is broken.
pub fn tick(manager: &mut PresenceManager, stdout: &mut impl Write) -> bool {
    manager.tick();
    report_account_change(manager, stdout)
}

fn report_account_change(manager: &mut PresenceManager, stdout: &mut impl Write) -> bool {
    match manager.take_account_change() {
        Some(accounts) => reply(stdout, &json!({ "discordAccounts": accounts })),
        None => true,
    }
}

fn handle_message(message: &Value, manager: &mut PresenceManager, stdout: &mut impl Write) -> bool {
    // Collect background discovery/connect results at every message
    // boundary. This is non-blocking: it never waits on a pipe open.
    // Newly connected endpoints get the last activity replayed here.
    manager.poll_background();
    let presence = message.get("presenceData");

    // Idle / clear — checked first.
    if presence == Some(&Value::String(IDLE_MESSAGE.to_string())) {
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
                manager.select_account(message.get("discordAccountId").and_then(Value::as_str));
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
        // The account list, even when empty, is also how the extension
        // learns that this host supports account selection.
        return reply(stdout, &json!({ "nativeVersion": NATIVE_VERSION }))
            && reply(
                stdout,
                &json!({ "discordAccounts": manager.report_accounts() }),
            );
    }

    // Unknown shape (e.g. legacy-only fields without presenceData):
    // Silently ignored apart from the parse-error path.
    eprintln!("[ytdp-host] ignoring message without presenceData/getNativeVersion: {message}");
    true
}

fn handle_update(
    message: &Value,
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
            // Clear -> destroy all -> rediscover with the new app id
            // -> update with the new payload.
            manager.switch_app(kind, activity);
        }
        _ => match manager.update(activity) {
            Ok(()) => {}
            Err(e) => {
                let _ = reply(stdout, &error_message("PRESENCE_UPDATING_ERROR", Some(&e)));
                // Deliberately do NOT clear the replay baseline here:
                // `update` already stored this activity, and the next
                // successful connect (Discord relaunch) replays it.
                // Clearing would turn a transient Discord outage into
                // a presence that never returns.
            }
        },
    }
}

fn reply(stdout: &mut impl Write, value: &Value) -> bool {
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
