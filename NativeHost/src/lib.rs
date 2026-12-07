//! YouTubeDiscordPresence Native Messaging Host (library root).
//!
//! This crate is the desktop component for the
//! YouTubeDiscordPresence extension. The binary in `main.rs` is only an entry point;
//! all behaviour lives in these modules:
//!
//! - [`app`] — application lifecycle and extension-message dispatch.
//! - [`activity`] — typed Activity payload model.
//! - [`native_messaging`] — Native Messaging framing (4-byte LE length).
//! - [`discord`] — PresenceForge integration: per-endpoint clients and the
//!   multi-endpoint manager.
//!
//! The library root exists so integration tests under `tests/` can
//! exercise the public module surface without a running browser or Discord.

pub mod activity;
pub mod app;
pub mod discord;
pub mod native_messaging;
