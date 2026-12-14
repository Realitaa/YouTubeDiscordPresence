# NativeHost — YouTubeDiscordPresence Desktop Host

Rust Native Messaging Host for the YouTubeDiscordPresence browser
extension in `../Extension/`. The host is both the Native Messaging
endpoint the browser spawns and the Discord IPC client — one binary,
no separate runtime.

When you play a YouTube or YouTube Music video, the extension sends the
video metadata to this host. The host forwards it to the Discord desktop
app as a Rich Presence activity (Watching for YouTube, Listening for
YouTube Music) and clears it when playback stops.

```mermaid
flowchart LR
    EXT["Browser extension"]
    HOST["NativeHost<br/>(this crate)"]
    DISC["Discord desktop app"]
    EXT -->|"Native Messaging"| HOST
    HOST -->|"Discord IPC<br/>(Rich Presence)"| DISC
```

## Requirements

- Rust 1.81 or newer (for `cargo build`).
- A browser with the YouTubeDiscordPresence extension installed
  (Chrome/Chromium family or Firefox).
- The Discord desktop app, running and logged in, with
  **Share my activity** enabled (Settings → Activity Privacy).

Discord in a browser tab is not enough — the desktop app owns the IPC
socket this host talks to.

## Build

```sh
cd NativeHost
cargo build --release
cargo test
```

Binary: `target/release/youtubediscordpresence-host`
(`youtubediscordpresence-host.exe` on Windows).

The protocol version the host reports (`NATIVE_VERSION`, `1.7.0`) must be
**at least** `REQUIRED_NATIVE_VERSION` in `../Extension/background.js`:
the extension only warns when the host reports something older. The
installer/release version (the Git tag, MSI `Version`) is a separate,
package-level number and does not have to match it.

## Install and register the host

The browser finds the host through a small JSON manifest. Point
`path` at the built binary using an absolute path.

### Linux

Recommended (per-user installer, no sudo):

```sh
cd NativeHost
cargo build --release
sh packaging/linux/install.sh
```

This installs the binary to
`~/.local/lib/youtubediscordpresence/youtubediscordpresence-host`,
generates Native Messaging manifests with that absolute path, and
registers the host with every detected browser:

- Chrome: `~/.config/google-chrome/NativeMessagingHosts/com.ytdp.discord.presence.json`
  (`allowed_origins`, production Web Store id)
- Chromium: `~/.config/chromium/NativeMessagingHosts/...`
- Brave: `~/.config/BraveSoftware/Brave-Browser/NativeMessagingHosts/...`
- Firefox: `~/.mozilla/native-messaging-hosts/...`
  (`allowed_extensions`: `@youtubediscordpresence`)

Restart the browser (or reload the extension) afterwards.
Re-running `install.sh` upgrades the binary in place. If a manifest
already existed (e.g. hand-written), its extra allowed
origins/extensions are preserved — only its `path` is updated.

Uninstall (removes only what the installer created; a hand-edited
manifest pointing at a different binary is left in place):

```sh
sh packaging/linux/uninstall.sh
```

Manual equivalent (user-level Chrome):

```sh
mkdir -p ~/.config/google-chrome/NativeMessagingHosts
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

- Chromium/Brave: use `~/.config/chromium/NativeMessagingHosts/` or
  `~/.config/BraveSoftware/Brave-Browser/NativeMessagingHosts/` instead.
- The origin above is the Web Store extension id. For a locally unpacked
  development extension, Chrome derives the id from the extension path —
  read it at `chrome://extensions` and add
  `chrome-extension://<that-id>/` to `allowed_origins`.
- Firefox: `~/.mozilla/native-messaging-hosts/com.ytdp.discord.presence.json`
  with `"allowed_extensions": ["@youtubediscordpresence"]` instead of
  `allowed_origins`.
- System-wide locations: `/etc/opt/chrome/native-messaging-hosts/`,
  `/etc/chromium/native-messaging-hosts/`,
  `/usr/lib/mozilla/native-messaging-hosts/`.

### macOS

Same JSON files under
`~/Library/Application Support/Google/Chrome/NativeMessagingHosts/` and
`~/Library/Application Support/Mozilla/NativeMessagingHosts/`.
Not yet E2E-tested on macOS.

### Windows

Registration uses the registry keys
`HKCU\Software\Google\Chrome\NativeMessagingHosts\com.ytdp.discord.presence`
(and the Firefox equivalent), whose default value is the path to the
manifest JSON. Packaging this binary into an `.msi` installer is future
work; the Windows runtime is not E2E-tested yet.

## Run

You normally never start the host by hand: the browser spawns it when
the extension connects, and it exits when the browser closes the port
(stdin EOF). To test it manually, feed it framed JSON on stdin — see
`docs/development.md` and `manual_test.py` for a runnable example.

All diagnostics go to stderr. Stdout carries protocol bytes only.

## Troubleshooting

| Symptom | Check |
|---|---|
| Popup says “Desktop: Not connected” | Registration file exists at the path above, `path` points at an executable binary, and the browser was restarted after installing it. |
| Popup shows a red “Incompatible operating system” banner | Cosmetic and expected on every non-Windows OS: the extension popup hard-codes that banner for `info.os != "win"`. It does not block anything. |
| No presence while a video plays | Video must actually be playing (not paused), the tab visible enough for the content script to run, no ad break showing. Presence appears only during playback and clears on pause/idle. |
| Presence shows for others but not on your own profile buttons | Known Discord limitation: Listen Along / View Channel buttons are hidden on your own profile. |
| Nothing happens at all | Discord desktop must be running and logged in with activity sharing on. Restarting Discord clears wedged IPC state. |

## Documentation

- [Architecture](docs/architecture.md) — communication flow, module
  responsibilities, connection lifecycle, error handling.
- [Development](docs/development.md) — layout, commands, contributing.
- [Compatibility](docs/compatibility.md) — the Native Messaging contract,
  host behaviour, and test status.

## License

MIT, same as the rest of YouTubeDiscordPresence. See `../LICENSE.txt`.
