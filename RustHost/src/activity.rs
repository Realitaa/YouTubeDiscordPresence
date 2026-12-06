//! Typed Activity model matching the payload the immutable extension sends.
//!
//! The extension (`Extension/background.js`, `generatePresenceData()`) builds:
//! `{ details, state, assets{...}, timestamps{start,end ms}, type, buttons?,
//! status_display_type? }` and sends it verbatim inside `presenceData`.
//! NodeHost forwards that object untouched to Discord. This module mirrors
//! that shape exactly: fields the extension sends are present, fields it
//! never sends are omitted from serialization.
//!
//! PresenceForge's own `Activity` cannot be used here: it has no `type`,
//! no `status_display_type`, and its timestamps count seconds, not the
//! millisecond epochs the extension computes.

use serde::{Deserialize, Deserializer, Serialize};

/// Deserialize an epoch-milliseconds value that may arrive as a JSON
/// floating-point number.
///
/// The extension computes timestamps as
/// `Date.now() - ((duration - timeLeft) * 1000)` where `duration` and
/// `timeLeft` come from the YouTube player API in fractional seconds.
/// The resulting `start`/`end` values are therefore floats such as
/// `1796578613041.966`. Discord expects integer milliseconds (NodeHost
/// forwarded the numbers untouched, and Discord accepted them), so
/// truncate toward zero on the way in.
fn deserialize_epoch_ms<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        None => Ok(None),
        Some(serde_json::Value::Number(n)) => match n.as_i64() {
            Some(v) => Ok(Some(v)),
            None => match n.as_f64() {
                Some(f) if f.is_finite() => Ok(Some(f.trunc() as i64)),
                _ => Err(serde::de::Error::custom(format!(
                    "invalid epoch milliseconds value: {n}"
                ))),
            },
        },
        Some(other) => Err(serde::de::Error::custom(format!(
            "expected numeric epoch milliseconds, got {other}"
        ))),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityType {
    Playing = 0,
    Listening = 2,
    Watching = 3,
    Competing = 5,
}

impl ActivityType {
    pub fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Playing),
            2 => Some(Self::Listening),
            3 => Some(Self::Watching),
            5 => Some(Self::Competing),
            _ => None,
        }
    }
}

impl Serialize for ActivityType {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for ActivityType {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let code = i64::deserialize(d)?;
        ActivityType::from_code(code)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown activity type code {code}")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusDisplayType {
    Name = 0,
    State = 1,
    Details = 2,
}

impl StatusDisplayType {
    pub fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Name),
            1 => Some(Self::State),
            2 => Some(Self::Details),
            _ => None,
        }
    }
}

impl Serialize for StatusDisplayType {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for StatusDisplayType {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let code = i64::deserialize(d)?;
        StatusDisplayType::from_code(code).ok_or_else(|| {
            serde::de::Error::custom(format!("unknown status display type code {code}"))
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Timestamps {
    /// Unix epoch milliseconds (extension uses Date.now()).
    #[serde(
        default,
        deserialize_with = "deserialize_epoch_ms",
        skip_serializing_if = "Option::is_none"
    )]
    pub start: Option<i64>,
    #[serde(
        default,
        deserialize_with = "deserialize_epoch_ms",
        skip_serializing_if = "Option::is_none"
    )]
    pub end: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Assets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Button {
    pub label: String,
    pub url: String,
}

/// Activity payload exactly as produced by the extension.
///
/// Note the extension omits `buttons` entirely when empty and omits
/// `status_display_type` for plain YouTube. Serialization preserves that
/// (empty/missing fields are skipped), so Rust -> Discord traffic matches
/// what NodeHost forwarded.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Activity {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub activity_type: Option<ActivityType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_display_type: Option<StatusDisplayType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<Timestamps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<Assets>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
