# Compatibility

The extension in `../Extension/` is a finished consumer. This document
is the contract the host satisfies, audited from its source
(`background.js`, `popup.js`, `content.js`). The extension must not be
changed to accommodate this host.

## Native Messaging contract

| Item | Value |
|---|---|
| Host name | `com.ytdp.discord.presence` |
| Framing | 4-byte little-endian length + UTF-8 JSON, both directions (`native_messaging.rs`) |
| Stdout | Framed replies only; all diagnostics to stderr |
| EOF on stdin | Clear presence on connected endpoints, close, exit 0 |

### Extension → host

| Message | Meaning | Host action |
|---|---|---|
| `{"getNativeVersion": true}` | Version query (sent on connect, and whenever the stored version status is stale) | Reply `VERSION_REQUEST_RECEIVED`, `{"nativeVersion": "1.8.0"}`, then `{"discordAccounts": [...]}` |
| `{"presenceData": {...}, "jsApplicationType": "youtube"\|"youtubeMusic", "discordAccountId": "", ...}` | Presence update; `presenceData` is the final Discord activity object, legacy fields (`cppData`, `jsTitle`, …) are ignored | Reply `UPDATE_REQUEST_RECEIVED`, then fan out; reply `PRESENCE_UPDATING_ERROR` when no endpoint accepts it (the activity is kept for replay, nothing is cleared) |
| `{"presenceData": "#*IDLE*#"}` | Idle / playback stopped | Reply `CLEAR_REQUEST_RECEIVED`, then clear everywhere |

Dispatch order: idle string first, then `presenceData`, then
`getNativeVersion`.
Messages without any of these shapes are ignored (logged to stderr).

### Host → extension

| Reply | Meaning |
|---|---|
| `{"nativeVersion": "1.8.0"}` | Host version; must be at least `REQUIRED_NATIVE_VERSION` in `background.js` |
| `{"discordAccounts": [{"id", "name"}]}` | Connected Discord accounts, one entry per account. Sent after every version reply (even empty: it tells the extension that selection is supported) and whenever the list changes |
| `{"data": "0_SUCCESS: <EVENT>"}` | Lifecycle notices the extension logs (`PRESENCE_UPDATED`, `PRESENCE_CLEARED`, `VERSION_REQUEST_RECEIVED`, …) |
| `{"data": "1_CLIENT_ERROR: <EVENT>[: <detail>]"}` | Failures; the extension console-logs any `data` containing “error” (case-insensitive) as an error |

The extension sets `isNativeConnected` from any host reply, so the
version reply doubles as the connection signal.

### Activity payload

Built by `generatePresenceData()` in the extension and forwarded here:

- `type`: `3` Watching (YouTube) / `2` Listening (YouTube Music)
- `status_display_type`: YouTube Music only; `2` (title, or title and
  artist) or `1` (artist), from the popup setting
- `details`, `state`: title/byline, pre-truncated to 128 chars
- `details_url`, `state_url`: optional links that make them clickable
- `assets`: `large_image` (thumbnail URL or bundled asset key),
  `large_text`, optional `small_image`/`small_text`
- `timestamps`: `{start, end}` in **milliseconds**. Extensions
  before 1.9.0 sent floats (e.g. `1796578613041.966`); the host
  truncates to integer ms on deserialisation. Livestreams send only `start`.
- `buttons`: no longer sent since extension 1.9.0; still forwarded for
  older extensions.

## Host behaviour

- Dispatch order: idle string → `presenceData` → `getNativeVersion`.
- Reply strings use `0_SUCCESS:` / `1_CLIENT_ERROR:` prefixes
  (`CONNECTED_TO_PIPE_{n}`, `CONNECTED_TO_{n}_DISCORD_CLIENTS`,
  `PRESENCE_UPDATED`, `PRESENCE_CLEARED`, `PRESENCE_UPDATING_ERROR`,
  `CLIENT_CONNECTION_ERROR`, `NO_CLIENTS_CONNECTED`,
  `NO_DISCORD_CLIENTS_CONNECTED`, `FATAL_RUNTIME_ERROR`).
- App switch: clear with old app → drop all connections → rediscover →
  reconnect with new app id → replay latest activity.
- Account selection: `discordAccountId` is read from every presence
  update; absent or empty means all accounts. Other accounts are cleared
  before the selected one is updated. If the selected account is not
  connected, nothing is shown and the activity waits for it.
- A total update failure keeps the activity for replay on reconnect.
- Multi-endpoint fan-out with per-endpoint failure isolation and a
  single reconnect+replay retry.
- EOF: clear, close all, exit 0. Version `1.8.0`.
- Discovery covers endpoints 0..9 and runs every 10s from a
  timer, or every 2s while an activity waits for a connection. The
  extension only sends on changes, so nothing depends on messages.
- Connections quiet for 10s are probed by re-sending their current state,
  because PresenceForge does not report disconnects.
- Application errors from Discord are surfaced as
  `PRESENCE_UPDATING_ERROR`. Live Discord reports them as
  `evt: "ERROR"` + `data:{code,message}`; the drain checks that shape
  plus a top-level `"error"` shape.
- **Fractional timestamps are normalised** (see above): the extension's
  float epoch-ms values are truncated to integer ms on deserialisation.
- **Invalid `presenceData`** ends the session with
  `FATAL_RUNTIME_ERROR`. Valid extension payloads never reach this
  (contract tests cover the real shapes, including fractional
  timestamps).
- No `CLIENT_READY_PIPE_{n}` / `CLIENT_DISCONNECTED_PIPE_{n}` events:
  the sync client reports state via return values. The extension only
  logs those strings; nothing depends on them functionally.
- Connect/handshake (15s) and response waits (5s) are time-bounded, so a
  wedged Discord IPC endpoint cannot wedge native-messaging replies
  forever.

## Known extension-side quirks (documented, not patched)

1. The popup shows a red “Incompatible operating system” banner on
   every non-Windows OS (`info.os != "win"` check in `popup.js`). It is
   display-only and does not block presence. Status that matters is
   the `Desktop: v1.8.0` line at the bottom of the popup.
2. The version gate is hard-coded (`REQUIRED_NATIVE_VERSION = "1.8.0"`).
   Bumping the host version requires a coordinated extension release;
   this host therefore reports `1.8.0`.
3. Legacy message fields are ignored; only
   `presenceData`, `jsApplicationType`, `discordAccountId`, and
   `getNativeVersion` are read.

## Test status

Verified:

- `cargo check`, `cargo fmt --check`, `cargo test` — unit tests plus
  `tests/native_messaging.rs` (framing, sequential messages, malformed
  input) and `tests/extension_contract.rs` (Watching/Listening/
  livestream payloads, fractional timestamps, reply formats, version
  pin). No browser or Discord needed.
- `tests/discord_lifecycle.rs`: relaunch recovery, account selection
  (only the chosen account shows presence, offline accounts recover,
  replay never leaks, reconnects re-check the account) and the
  `extension_messages_drive_accounts_and_selection` path. These use fake
  endpoints, so no Discord is needed.
- `node --test tests/*.test.js` in the repository root: the extension
  tests, run in CI.
- CI manual run on the fork (`build.yml`, Windows, Linux, and macOS
  jobs): build and tests pass on all three.
- Manual stdio test (`manual_test.py`) against a running Discord
  desktop app on Linux: version query, YouTube update
  (`PRESENCE_UPDATED`), idle clear, clean EOF exit 0.
- Live field diagnosis (Dec 2026): service-worker log exposed the
  fractional-timestamp rejection; fixed in-host. After the fix,
  presence reaches Discord end-to-end during real playback.

Not tested / limitations:

- Discord kill/restart cycle live: reconnect-once is implemented, but a
  full restart E2E against a user's running Discord was not performed.
- Windows: tested by the fork's maintainer on a dual-boot machine. The
  patcher (`windows-patch/ApplyPatch.ps1`) replaced the Node `YTDPwin.exe`
  with the Rust binary under the same name, and presence showed in
  Discord. Memory use in Task Manager (several snapshots) was 0.3–0.5 MB
  private working set, against roughly 10–19 MB for the Node host. The
  `.msi` installer also works on that machine, and CI installs and
  uninstalls it on every build. From 1.8.2 it replaces an upstream
  install, confirmed on that machine and by CI against the real upstream
  1.8.0 `.msi`. The 1.8.1
  `.msi` did not: it left the Node host in place (see
  `packaging/windows/README.md`).
- macOS: CI builds and runs the tests on a macOS runner, and they pass.
  Socket discovery relies on PresenceForge's `$TMPDIR` handling. No macOS
  device has run presence end to end yet.
- Firefox E2E: registration follows the documented manifest shape;
  Chrome/Chromium E2E is the verified path.
- Discord installed as `.deb`, Flatpak, or Snap: discovery enumerates
  each of those directories, and the host runs unsandboxed as a
  native-messaging host. All three verified by the fork's maintainer.
