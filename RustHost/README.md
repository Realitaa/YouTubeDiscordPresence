# RustHost — YouTubeDiscordPresence Native Messaging Host

Rust replacement for the Node.js desktop component (`NodeHost/`). Same wire
contract with the immutable browser extension in `Extension/`:

| | Contract |
|---|---|
| Host name | `com.ytdp.discord.presence` |
| Framing | 4-byte little-endian length + UTF-8 JSON, both directions |
| Version reply | `{"nativeVersion": "1.7.0"}` (must match `REQUIRED_NATIVE_VERSION`) |
| Update | `{"presenceData": {...}, "jsApplicationType": "youtube"\|"youtubeMusic"}` |
| Idle/clear | `{"presenceData": "#*IDLE*#"` |
| Replies | `{"data": "0_SUCCESS: ..."}` / `{"data": "1_CLIENT_ERROR: ...: ..."}` |
| Logs | stderr only; stdout is protocol-only |
| EOF on stdin | Clear presence everywhere, close, exit 0 |

## Modules

| File | Responsibility |
|---|---|
| `src/main.rs` | Lifecycle + message dispatch (extension -> action mapping) |
| `src/native_messaging.rs` | 4-byte LE framing encode/decode, multi-message read loop |
| `src/activity.rs` | Typed Activity model mirroring the extension payload (ms timestamps, `type`, `status_display_type`) |
| `src/discord.rs` | PresenceForge discovery/connections, multi-endpoint fan-out, nonce-correlated SET_ACTIVITY drain, app-ID switch, reconnect-once retry |

## Build

```sh
cd RustHost
cargo build --release
cargo test
```

Binary: `target/release/youtubediscordpresence-host` (Linux/macOS) or
`youtubediscordpresence-host.exe` (Windows).

Notes:

- Pinned dependency: `presenceforge = "=0.3.0"`.
- Package version must stay `"1.7.0"` in lock-step with
  `Extension/background.js` (`REQUIRED_NATIVE_VERSION`) and
  `NodeHost/package.json`. The extension compares versions and re-asks
  when the host reports something older.

## Native Messaging registration

### Linux (development, per-user)

Chrome —The Chrome extension UUID arrives as argv[1] when the host is
launched; unregistered origin (e.g. a freshly unpacked extension with a
new ID) is rejected by Chrome before the host starts.

```sh
mkdir -p ~/.config/google-chrome/NativeMessagingHosts
# a) web-store extension (usual case):
cat > ~/.config/google-chrome/NativeMessagingHosts/com.ytdp.discord.presence.json <<'JSON'
{
    "name": "com.ytdp.discord.presence",
    "description": "YouTubeDiscordPresence Rust Native Messaging Host",
    "path": "/absolute/path/to/youtubediscordpresence-host",
    "type": "stdio",
    "allowed_origins": [
        "chrome-extension://hnmeidgkfcbpjjjpmjmpehjdljlaeaaa/"
    ]
}
JSON
```

For a locally unpacked (development) extension, Chrome derives the ID
from the extension path. Determine it at `chrome://extensions` (the ID
shown for the unpacked entry) and add
`chrome-extension://<that-id>/` to `allowed_origins`.

Chromium/Brave: replace `google-chrome` with `chromium` / `BraveSoftware`
in the config path.

Firefox — `~/.mozilla/native-messaging-hosts/com.ytdp.discord.presence.json`:

```json
{
    "name": "com.ytdp.discord.presence",
    "description": "YouTubeDiscordPresence Rust Native Messaging Host",
    "path": "/absolute/path/to/youtubediscordpresence-host",
    "type": "stdio",
    "allowed_extensions": ["@youtubediscordpresence"]
}
```

Chromium-family and Firefox system-wide locations:
`/etc/opt/chrome/native-messaging-hosts/`,
`/etc/chromium/native-messaging-hosts/`, `/usr/lib/mozilla/native-messaging-hosts/`.

### macOS (development, per-user)

Same JSON files under
`~/Library/Application Support/Google/Chrome/NativeMessagingHosts/` and
`~/Library/Application Support/Mozilla/NativeMessagingHosts/`.
Discord socket discovery covers `$TMPDIR` via PresenceForge;
verified Linux-only so far — treat macOS E2E as untested.

### Windows

PresenceForge ships Windows named-pipe support, but this host is not yet
packaged for Windows: registration is via registry keys
`HKCU\Software\Google\Chrome\NativeMessagingHosts\com.ytdp.discord.presence`
(default value = path to the host manifest JSON) and the Firefox
equivalent. The existing `Host/main.json` (path `YTDPwin.exe`) and the
`.msi` installer in `Host/YTDPsetup/` still target the Node host.
Retargeting the installer to the Rust binary (renamed to
`YTDPwin.exe`, or updating `path` in the manifest) is a packaging task,
not done here. Windows runtime has **not** been E2E-tested.

## Behaviour notes (parity vs NodeHost, and deliberate changes)

Preserved from NodeHost:

- Dispatch order: idle string -> presenceData -> getNativeVersion.
- Reply strings: `VERSION_REQUEST_RECEIVED`, `UPDATE_REQUEST_RECEIVED`,
  `CLEAR_REQUEST_RECEIVED`, `PRESENCE_UPDATED`, `PRESENCE_CLEARED`,
  `PRESENCE_UPDATING_ERROR`, `CLIENT_CONNECTION_ERROR`,
  `NO_CLIENTS_CONNECTED`, `CONNECTED_TO_PIPE_{n}`,
  `CONNECTED_TO_{n}_DISCORD_CLIENTS`, `NO_DISCORD_CLIENTS_CONNECTED`,
  `FATAL_RUNTIME_ERROR`, `0_SUCCESS:`/`1_CLIENT_ERROR:` prefixes.
- App switch: clear with old app -> destroy all connections ->
  rediscover -> reconnect with new app id -> replay latest activity.
- Total update failure triggers a clear (NodeHost `updatePresence` does
  the same after all clients fail).
- EOF: clear + close all + exit 0.

Deliberate differences:

- **No 10-second background rediscovery thread.** The host is
  single-threaded; rediscovery runs lazily at message boundaries plus
  immediately when no endpoint is connected. The extension sends ~1 update
  per second while playing, so discovery stays fresh during playback;
  a Discord instance started while idle is picked up at the next update.
- **Endpoint range 0..9** (PresenceForge discovery) instead of NodeHost's
  patched 0..3.
- **Application-level rejections are now explicit errors.** NodeHost
  relayed Discord application errors through `discord-rpc` request
  rejections. The Rust drain checks both Discord error shapes
  (`evt: "ERROR"` + `data:{code,message}`, verified live, and top-level
  `"error"`) and surfaces them as `PRESENCE_UPDATING_ERROR`.
- **Invalid `presenceData` payloads** (fail typed deserialization) end the
  session after a `FATAL_RUNTIME_ERROR` reply, rather than being
  forwarded blindly to Discord as NodeHost did. Valid extension payloads
  never hit this path (covered by round-trip tests copied from
  `generatePresenceData()` shapes).
- No `CLIENT_READY_PIPE_{n}` / `CLIENT_DISCONNECTED_PIPE_{n}` events:
  PresenceForge's sync client reports connection state through
  return values, not async events. The extension only logs these strings
  to console; no functional contract depends on them.

## Verification performed

- `cargo check`, `cargo test` (framing round-trip, sequential messages,
  oversized/truncated/invalid input; extension payload round-trips for
  Watching/Listening/livestream; reply-format parity; version pin).
- Manual local protocol test (`manual_test.py`): version query, YouTube
  update, idle clear over real stdio framing; clean EOF exit 0.
- E2E with the **unchanged** extension loaded unpacked in Chrome
  headless: host spawned by Chrome under host name
  `com.ytdp.discord.presence`, YouTube and YouTube Music tabs both
  produced established Discord IPC connections
  (`ss -x` shows ESTAB to `/run/user/1000/discord-ipc-0`).
  Visual presence confirmation on the user's Discord profile was not
  captured headlessly; the POC 1 live tests (same code path, same
  payloads) confirmed display for both app ids.

## Not tested

- Discord kill/restart cycle live (reconnect-once per endpoint is
  implemented and unit-adjacent, but a full restart E2E was not run
  against the user's running Discord).
- Windows (named pipes, registry registration, installer).
- macOS (socket discovery under `$TMPDIR`, notarization/packaging).
- Firefox E2E (registration file provided from the existing manifest;
  Chrome E2E passed).
- Flatpak/Snap Discord socket visibility from the host process
  (PresenceForge discovery enumerates those dirs; host runs unsandboxed
  as a native messaging host).

## Contract mismatches found (extension NOT modified)

None blocking. Observations:

1. `background.js` compares the host version against `1.7.0`; the Rust
   host therefore reports `1.7.0` regardless of its internal release
   numbering. Bump all three places together (`RustHost/Cargo.toml`,
   `NodeHost/package.json`, `REQUIRED_NATIVE_VERSION`) — the extension
   side is a release decision, not something this host can change.
2. Legacy fields (`cppData`, `jsTitle`, `jsPresenceSettings`, ...) are
   ignored by both hosts; only `presenceData`, `jsApplicationType`, and
   `getNativeVersion` are read. Kept for parity.
3. The extension treats any host reply containing "error"
   (case-insensitive substring check on `message.data`) as an error for
   console logging. Our `1_CLIENT_ERROR:` prefix contains it, matching
   NodeHost.
