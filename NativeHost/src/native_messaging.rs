//! Chrome/Firefox Native Messaging framing: 4-byte little-endian length
//! prefix followed by a UTF-8 JSON payload, over stdin/stdout.
//!
//! Protocol contract (audited from `Extension/background.js`):
//! - The browser spawns the host, writes framed JSON messages to its stdin.
//! - The host writes framed JSON replies to stdout. **Stdout carries only
//!   framed protocol bytes**; all diagnostics go to stderr.
//! - EOF on stdin means the browser closed the port: the host must exit.
//!
//! Messages are processed strictly in the order they arrive. A read loop
//! (rather than a buffered reader abstraction) keeps partial-frame handling
//! explicit and unit-testable.

use std::io::{self, Read, Write};

/// Maximum message size. Chrome caps native messages at 1 MiB; presence
/// payloads are ~1 KiB. Reject absurd length prefixes instead of trying
/// to allocate gigabytes for a corrupt/hostile stream.
pub const MAX_MESSAGE_BYTES: u32 = 1024 * 1024;

/// Encode one message value into a framed byte vector.
pub fn encode_message(value: &serde_json::Value) -> io::Result<Vec<u8>> {
    let payload =
        serde_json::to_vec(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Write one framed message to `w` and flush.
pub fn write_message<W: Write>(w: &mut W, value: &serde_json::Value) -> io::Result<()> {
    let bytes = encode_message(value)?;
    w.write_all(&bytes)?;
    w.flush()
}

/// Read framed messages from `r`, invoking `on_message` per message.
/// Returns when EOF is reached. `on_message` returns `false` to stop early
/// (e.g. after a fatal dispatch error); errors from the handler propagate.
///
/// Malformed input (oversized length, invalid UTF-8, invalid JSON) is
/// reported as an `io::Error` after logging to stderr by the caller; this
/// function itself never panics on bad input.
pub fn read_loop<R: Read>(
    reader: &mut R,
    mut on_message: impl FnMut(serde_json::Value) -> bool,
) -> io::Result<()> {
    let mut header = [0u8; 4];
    loop {
        // read_exact returns Ok(0)-equivalent UnexpectedEof at clean EOF
        // before any header byte; treat that as orderly termination.
        match reader.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        }
        let len = u32::from_le_bytes(header);
        if len > MAX_MESSAGE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("native message length {len} exceeds maximum {MAX_MESSAGE_BYTES}"),
            ));
        }
        let mut payload = vec![0u8; len as usize];
        reader.read_exact(&mut payload)?;
        let text = std::str::from_utf8(&payload)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let value: serde_json::Value = serde_json::from_str(text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if !on_message(value) {
            return Ok(());
        }
    }
}

// Wire-protocol integration tests live in `tests/native_messaging.rs`;
// this module keeps no unit tests because every behaviour here is
// part of the public framing contract.
