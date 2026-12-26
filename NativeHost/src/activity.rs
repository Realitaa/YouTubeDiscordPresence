//! Typed Activity model matching the payload the immutable extension sends.
//!
//! The extension (`Extension/background.js`, `generatePresenceData()`) builds:
//! `{ details, details_url?, state, state_url?, assets{...},
//! timestamps{start,end? ms}, type, status_display_type? }` (extensions
//! before 1.9.0 sent `buttons` instead of the two URLs) and sends it verbatim inside `presenceData`.
//! The host forwards that object to Discord (with epoch-ms normalisation,
//! see below). This module mirrors that shape exactly: fields the extension
//! sends are present, fields it never sends are omitted from serialization.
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
/// `1796578613041.966`. Discord expects integer milliseconds, so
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
/// what the extension produced.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Activity {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub activity_type: Option<ActivityType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_display_type: Option<StatusDisplayType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    /// Makes `details` (the title) clickable; extension 1.9.0+.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Makes `state` (the channel/artist) clickable; extension 1.9.0+.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<Timestamps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<Assets>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
}
