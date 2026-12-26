# Development

## Directory structure

```mermaid
flowchart TD
    RH["NativeHost/"]
    RH --> CARGO["Cargo.toml · Cargo.lock<br/>presenceforge =0.3.0 pinned"]
    RH --> DOCS["docs/<br/>architecture · development · compatibility"]
    RH --> SRC["src/<br/>lib · main · app · activity<br/>native_messaging · discord/"]
    RH --> TESTS["tests/<br/>native_messaging · extension_contract"]
    RH --> PY["manual_test.py<br/>stdio E2E, needs Discord"]
```

## Setup

Requirements: Rust 1.81+ (`rustc --version`). No other tooling is
required; tests run without a browser or a running Discord.

```sh
cd NativeHost
cargo build            # debug build
cargo build --release  # release binary: target/release/youtubediscordpresence-host
```

## Commands

| Command | Purpose |
|---|---|
| `cargo check` | Fast type/borrow check without codegen. |
| `cargo fmt` / `cargo fmt --check` | Format / verify formatting. Run before committing. |
| `cargo test` | Unit tests (in-module) + integration tests (`tests/`). |
| `cargo build --release` | Build the binary the browser registration points at. |
| `cargo clippy` | Optional lint pass if clippy is installed; not enforced in CI scripts here. |
| `python3 manual_test.py` | Manual end-to-end stdio test against the release binary and a running Discord desktop app. |

### Manual test

`manual_test.py` spawns the release binary, sends a version query, a
YouTube update, and an idle clear over real framed stdio, and asserts
clean EOF exit. It needs Discord desktop running; it does **not** open
a browser. For a browser E2E, register the host (see `README.md`),
load the extension, and play a video.

## Testing conventions

- **Unit tests** stay next to the code (`#[cfg(test)]` inside the
  module) when they assert internal details: error-string formatting,
  version constants.
- **Integration tests** go in `tests/` when they exercise the public
  contract other code depends on:
  - `tests/native_messaging.rs` — framing, sequential messages,
    malformed input. Mirrors what the browser sends/receives.
  - `tests/extension_contract.rs` — payloads copied from
    `generatePresenceData()` in `../Extension/background.js`, reply
    formats expected by the extension. If a contract test fails, the host is
    wrong; never “fix” the extension to make it pass.
- Do not duplicate the same assertion in both layers.
- `cargo test` must stay green with no Discord and no browser running.

## Contributing changes

1. Keep the extension contract intact — see `docs/compatibility.md`
   before touching dispatch, payload types, or reply strings.
2. `PresenceForge` is pinned (`=0.3.0` in `Cargo.toml`). Upgrading it
   is a deliberate change: re-verify `send_message`/`recv_message`,
   `connect()` validation, and the error-shape drain.
3. Package version stays `1.8.0` in lock-step with
   `../Extension/background.js` (`REQUIRED_NATIVE_VERSION`).
4. Run `cargo fmt && cargo check && cargo test` before finishing, and
   `node --test tests/*.test.js` in the repository root after merging
   extension changes from upstream. Lifecycle tests must build their
   manager with `PresenceManager::with_discovery`: `new()` also finds
   the developer's running Discord.
5. Update docs in the same change when behaviour, layout, or commands
   move: user-facing facts in `README.md`, internals in
   `docs/architecture.md`, contract facts in
   `docs/compatibility.md`.
6. `../Extension/` is immutable for this host's purposes. Contract
   mismatches get documented, not patched over in the extension.

## Extending

- **New activity fields**: add them to `src/activity.rs` with the same
  skip-if-empty pattern, plus a round-trip case in
  `tests/extension_contract.rs` using the extension's real output.
- **New message kinds**: extend `app::dispatch` keeping the
  ordering (idle → presence → version) unless the contract says
  otherwise, and add a contract test.
- **New endpoints behaviour**: keep it in `discord/manager.rs`;
  per-connection protocol details belong in `discord/client.rs`.
