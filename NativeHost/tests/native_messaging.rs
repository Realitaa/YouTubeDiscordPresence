//! Integration tests for the Native Messaging wire protocol.
//!
//! These exercise the same framing the browser uses: 4-byte little-endian
//! length + JSON, several messages in one stream, malformed input.
//! No browser or Discord required.

use std::io::Cursor;

use serde_json::json;
use youtube_discord_presence_host::native_messaging::{
    encode_message, read_loop, MAX_MESSAGE_BYTES,
};

#[test]
fn encode_uses_little_endian_length_prefix() {
    let bytes = encode_message(&json!({"a": 1})).unwrap();
    // {"a":1} is 7 bytes.
    assert_eq!(&bytes[..4], &7u32.to_le_bytes());
    assert_eq!(&bytes[4..], b"{\"a\":1}");
}

#[test]
fn roundtrip_multiple_messages_in_one_stream() {
    let mut stream = Vec::new();
    stream.extend(encode_message(&json!({"getNativeVersion": true})).unwrap());
    stream.extend(encode_message(&json!({"presenceData": "#*IDLE*#", "x": [1, 2, 3]})).unwrap());
    stream.extend(encode_message(&json!({"presenceData": {"type": 3}})).unwrap());

    let mut cursor = Cursor::new(stream);
    let mut received = Vec::new();
    read_loop(&mut cursor, |v| {
        received.push(v);
        true
    })
    .unwrap();

    assert_eq!(
        received,
        vec![
            json!({"getNativeVersion": true}),
            json!({"presenceData": "#*IDLE*#", "x": [1, 2, 3]}),
            json!({"presenceData": {"type": 3}}),
        ]
    );
}

#[test]
fn clean_eof_at_message_boundary_is_ok() {
    let mut cursor = Cursor::new(Vec::new());
    let mut count = 0;
    read_loop(&mut cursor, |_| {
        count += 1;
        true
    })
    .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn handler_can_stop_the_loop_early() {
    let mut stream = Vec::new();
    stream.extend(encode_message(&json!({"n": 1})).unwrap());
    stream.extend(encode_message(&json!({"n": 2})).unwrap());
    let mut cursor = Cursor::new(stream);
    let mut received = Vec::new();
    read_loop(&mut cursor, |v| {
        received.push(v);
        false // stop after first
    })
    .unwrap();
    assert_eq!(received, vec![json!({"n": 1})]);
}

#[test]
fn oversized_length_prefix_is_rejected() {
    let mut stream = Vec::new();
    stream.extend((MAX_MESSAGE_BYTES + 1).to_le_bytes());
    stream.extend(b"{}");
    let mut cursor = Cursor::new(stream);
    let result = read_loop(&mut cursor, |_| true);
    assert!(result.is_err());
}

#[test]
fn invalid_json_is_rejected_not_panicked() {
    let payload = b"not json";
    let mut stream = Vec::new();
    stream.extend((payload.len() as u32).to_le_bytes());
    stream.extend(payload);
    let mut cursor = Cursor::new(stream);
    let result = read_loop(&mut cursor, |_| true);
    assert!(result.is_err());
}

#[test]
fn truncated_payload_is_an_error() {
    let mut stream = Vec::new();
    stream.extend(10u32.to_le_bytes()); // promises 10 bytes
    stream.extend(b"{}"); // provides 2
    let mut cursor = Cursor::new(stream);
    let result = read_loop(&mut cursor, |_| true);
    assert!(result.is_err());
}
