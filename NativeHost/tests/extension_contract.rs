//! Contract tests against the immutable browser extension.
//!
//! Payloads below mirror `Extension/background.js`
//! (`generatePresenceData()`) exactly, including the fractional-second
//! timestamps the extension really sends, and the reply strings the
//! extension expects. If these fail, the Rust host no longer matches the
//! extension — fix the host, never the extension.

use serde_json::json;
use youtube_discord_presence_host::activity::{Activity, ActivityType, StatusDisplayType};
use youtube_discord_presence_host::app::NATIVE_VERSION;
use youtube_discord_presence_host::discord::{
    error_message, success_message, AppKind, YT_APP_ID, YT_MUSIC_APP_ID,
};

/// Payload copied from Extension/background.js generatePresenceData()
/// for a normal (non-livestream) YouTube video.
fn extension_watching() -> serde_json::Value {
    json!({
        "details": "Never Gonna Give You Up",
        "state": "by Rick Astley",
        "assets": {
            "large_image": "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg",
            "large_text": "Never Gonna Give You Up",
            "small_image": "playing-icon-6",
            "small_text": "YouTubeDiscordPresence on GitHub"
        },
        "timestamps": { "start": 1730000000000i64, "end": 1730000210000i64 },
        "type": 3,
        "buttons": [
            { "label": "Watch Video", "url": "https://youtube.com/watch?v=dQw4w9WgXcQ" },
            { "label": "View Channel", "url": "https://www.youtube.com/@RickAstley" }
        ]
    })
}

fn extension_listening() -> serde_json::Value {
    json!({
        "details": "Never Gonna Give You Up",
        "state": "by Rick Astley",
        "assets": {
            "large_image": "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg",
            "large_text": "Whenever You Need Somebody",
            "small_image": "playing-icon-6",
            "small_text": "YouTubeDiscordPresence on GitHub"
        },
        "timestamps": { "start": 1730000000000i64, "end": 1730000210000i64 },
        "type": 2,
        "status_display_type": 2,
        "buttons": [
            { "label": "Listen Along", "url": "https://youtube.com/watch?v=dQw4w9WgXcQ" }
        ]
    })
}

fn extension_livestream() -> serde_json::Value {
    // Livestream: only start timestamp, no end, type 3, no buttons.
    json!({
        "details": "Live Stream Title",
        "state": "[LIVE] on Some Channel",
        "assets": { "large_image": "youtubelive1", "large_text": "Live Stream Title" },
        "timestamps": { "start": 1730000000000i64 },
        "type": 3
    })
}

#[test]
fn extension_watching_roundtrips() {
    let input = extension_watching();
    let activity: Activity = serde_json::from_value(input.clone()).unwrap();
    let output = serde_json::to_value(&activity).unwrap();
    assert_eq!(output, input);
}

#[test]
fn extension_listening_roundtrips() {
    let input = extension_listening();
    let activity: Activity = serde_json::from_value(input.clone()).unwrap();
    let output = serde_json::to_value(&activity).unwrap();
    assert_eq!(output, input);
    assert_eq!(activity.activity_type, Some(ActivityType::Listening));
    assert_eq!(
        activity.status_display_type,
        Some(StatusDisplayType::Details)
    );
}

#[test]
fn extension_livestream_roundtrips() {
    let input = extension_livestream();
    let activity: Activity = serde_json::from_value(input.clone()).unwrap();
    let output = serde_json::to_value(&activity).unwrap();
    assert_eq!(output, input);
    assert!(output.get("buttons").is_none());
    assert!(output.get("status_display_type").is_none());
}

#[test]
fn extension_1_9_links_and_live_timer_reach_discord_unchanged() {
    let input = json!({
        "details": "Song - Artist",
        "details_url": "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
        "state": "Artist",
        "state_url": "https://music.youtube.com/channel/UCuAXFkgsw1L7xaCfnd5JJOw",
        "assets": { "large_image": "https://i.ytimg.com/vi/x/hq.jpg", "large_text": "Album" },
        "timestamps": { "start": 1796578613041i64 },
        "type": 2,
        "status_display_type": 1
    });
    let activity: Activity = serde_json::from_value(input.clone()).unwrap();
    assert_eq!(serde_json::to_value(&activity).unwrap(), input);
}

#[test]
fn fractional_epoch_timestamps_are_truncated() {
    // Exact shape observed live from the extension service worker:
    // duration/timeLeft are fractional seconds, so start/end are floats.
    let input = json!({
        "details": "God Knows... (NTE Cover Ver.) | Special Animation",
        "state": "by NTE Global",
        "timestamps": { "start": 1796578613041.966, "end": 1796578903091.134 },
        "type": 3
    });
    let activity: Activity = serde_json::from_value(input).unwrap();
    let ts = activity.timestamps.clone().expect("timestamps present");
    assert_eq!(ts.start, Some(1796578613041));
    assert_eq!(ts.end, Some(1796578903091));
    let output = serde_json::to_value(&activity).unwrap();
    assert_eq!(output["timestamps"]["start"], 1796578613041i64);
    assert_eq!(output["timestamps"]["end"], 1796578903091i64);
}

#[test]
fn integer_epoch_timestamps_still_parse() {
    let input = json!({ "timestamps": { "start": 1730000000000i64 } });
    let activity: Activity = serde_json::from_value(input).unwrap();
    assert_eq!(activity.timestamps.unwrap().start, Some(1730000000000));
}

#[test]
fn unknown_type_code_is_rejected() {
    let bad = json!({ "type": 99 });
    assert!(serde_json::from_value::<Activity>(bad).is_err());
}

#[test]
fn type_codes_match_extension() {
    // Extension/background.js: activityType = 3 (Watching), 2 (Listening).
    assert_eq!(ActivityType::Watching as u8, 3);
    assert_eq!(ActivityType::Listening as u8, 2);
    // status_display_type = 2 for YouTube Music.
    assert_eq!(StatusDisplayType::Details as u8, 2);
}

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
    // `${CSM}: ${message}` / `${CEM}: ${message}` / `${CEM}: ${message}: ${err}`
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
fn version_matches_extension_requirement() {
    // Extension/background.js: REQUIRED_NATIVE_VERSION = "1.7.0".
    assert_eq!(NATIVE_VERSION, "1.7.0");
    assert_eq!(env!("CARGO_PKG_VERSION"), "1.7.0");
}
