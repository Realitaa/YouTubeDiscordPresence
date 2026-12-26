# Architecture

How a video playing in the browser ends up as a Discord Rich Presence
activity, and where each responsibility lives in this crate.

## Communication flow

```mermaid
flowchart TD
    CS["Extension content script<br/>polls player every 1s,<br/>only while playing"]
    BG["Extension background<br/>builds final Discord payload<br/>immutable"]
    NM["Native Messaging<br/>4-byte LE length + JSON"]
    DISP["app::dispatch<br/>idle / update / version routing<br/>+ app::tick timer"]
    ACT["activity.rs<br/>typed model, epoch-ms<br/>normalisation"]
    MGR["PresenceManager<br/>discovery · fan-out · app switch"]
    EP["Endpoint<br/>connect · handshake<br/>SET_ACTIVITY + nonce drain"]
    PF["PresenceForge packet API"]
    DISC["Discord desktop<br/>IPC socket / named pipe"]

    CS -->|"chrome.runtime.sendMessage"| BG
    BG --> NM --> DISP
    DISP --> ACT
    DISP --> MGR
    MGR --> EP --> PF --> DISC
```

Stdout carries framed protocol replies only. Every diagnostic goes to
stderr.

## Module responsibilities

| Module | Owns |
|---|---|
| `src/main.rs` | Entry point only: read stdin on its own thread, run the message/timer loop, exit code. |
| `src/lib.rs` | Crate root; declares modules so `tests/` can use them. |
| `src/app.rs` | Application lifecycle + dispatch: idle/update/version routing, app-kind switch decision, account list reporting, reply writing. |
| `src/activity.rs` | Typed Activity model mirroring the extension payload; epoch-ms normalisation (the extension sends fractional timestamps). |
| `src/native_messaging.rs` | 4-byte LE framing encode/decode and the multi-message read loop; size cap and malformed-input rejection. |
| `src/discord/mod.rs` | Contract constants (app ids, idle sentinel) and module wiring. |
| `src/discord/client.rs` | One endpoint: bounded connect+handshake, SET_ACTIVITY send, nonce drain with both Discord error shapes, account identity from READY. |
| `src/discord/manager.rs` | Many endpoints: discovery, dedupe, account selection, fan-out with reconnect-once, liveness probes, app-ID switch, shutdown; reply/error formatting helpers. |

Visibility is deliberately minimal: cross-module items are
`pub(crate)` where possible; `pub` is reserved for what `main.rs`,
integration tests, or the documented library surface need.

## Activity lifecycle

1. **Update** — extension sends a full `presenceData` object when
   something changes. The host deserialises it into the typed model and
   fans it out to every endpoint of the selected account (all of them by
   default), clearing the others first. `PRESENCE_UPDATING_ERROR` is
   replied when no endpoint accepted it; the activity is kept for replay.
2. **App switch** — when `jsApplicationType` changes, the host clears
   everywhere with the old application id, drops all connections,
   rediscovers, reconnects under the new id, and replays the latest
   activity. The app id is fixed per connection, so there is no
   in-place switch.
3. **Clear / idle** — the extension sends the `#*IDLE*#` sentinel when
   playback stops, the tab closes, or settings disable presence. The
   host sends `activity: null` to every endpoint showing an activity.
4. **Shutdown** — stdin EOF (browser closed the port): clear on
   already-connected endpoints, close sockets, exit 0. Shutdown never
   rediscovers; that would stall exit behind connect timeouts.

PresenceForge's own typed `Activity` cannot be used for step 1: it has
no `type` or `status_display_type`, and its timestamps count seconds.
This crate therefore sends its own typed model as a JSON value through
PresenceForge's packet API (`send_message`/`recv_message`).

## Discovery and connection management

- Discovery uses `IpcConnection::discover_pipes()` from PresenceForge:
  candidate directories (XDG runtime dir, Flatpak and Snap variants,
  `/run/user/{uid}` fallback) × endpoints `discord-ipc-0..9`. The same
  endpoint reachable through several directories is connected once.
- Connections are established **lazily**: `PresenceManager::new()` does
  no discovery so the first native-messaging reply is never blocked on
  Discord. Discovery runs from `PresenceManager::tick()`, which the main
  loop calls after each message and at least every 500 ms: every 10
  seconds, or every 2 while an activity waits for a connection.
- Only the main thread touches the manager and stdout. The stdin reader
  and the connect/discovery workers hand results over channels.
- Every send goes through `deliver`, which compares the endpoint's
  account with the selection. The account is re-read on each reconnect
  and on a READY received mid-connection.
- `tick()` probes connections that were quiet for 10 seconds by
  re-sending their current state, and drops the dead ones.
- Each endpoint is connected with `PipeConfig::CustomPath`, so the
  manager controls exactly which socket it talks to — required for
  multi-instance fan-out.
- Connect+handshake runs on a worker thread with a 15 second budget.
  PresenceForge's sync `connect()` blocks on `recv()` with no timeout
  surface (the socket is private), so abandoning the worker is the only
  bound available without forking the library. The response drain is
  likewise deadline-checked between frames.

## Error handling and reconnect

- Per-endpoint failures never block other endpoints. `fan_out` collects
  them; `update` fails only when every endpoint failed.
- On a per-endpoint failure the manager calls PresenceForge
  `reconnect()` once and replays the activity (single retry layer). A failed reconnect drops the endpoint; a later rediscovery
  recreates it.
- Discord application errors are detected in the nonce drain. Live
  Discord reports them as `evt: "ERROR"` with `data: {code, message}`;
  PresenceForge's internal check looks for a top-level `"error"` field
  instead. The drain checks **both** shapes — checking only the second
  silently accepts rejected activities (verified live).
- Invalid `presenceData` (typed deserialisation failure) replies
  `FATAL_RUNTIME_ERROR` and ends the session. Valid extension payloads
  never hit this path; see `tests/extension_contract.rs`.
- Malformed native-messaging input (oversized length, invalid UTF-8 or
  JSON, truncated payload) ends the read loop with an `io::Error`; the
  host logs it to stderr, best-effort replies `FATAL_RUNTIME_ERROR`,
  and exits 1.

