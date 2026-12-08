# YouTubeDiscordPresence for macOS — install & uninstall

This package installs the Rust Native Messaging Host that lets the
YouTubeDiscordPresence browser extension show your YouTube activity
in Discord Rich Presence.

## Install (recommended)

1. Download the ZIP for your Mac:
   - Apple Silicon (M1/M2/M3/M4): `YouTubeDiscordPresence-macOS-arm64.zip`
   - Intel Mac: `YouTubeDiscordPresence-macOS-x64.zip`
   Unsure? Apple menu → **About This Mac**. Apple Silicon chips are
   named M1/M2/M3/M4; Intel Macs show an Intel processor name.
2. Unzip it anywhere (for example your Downloads or Desktop folder).
3. Close Chrome/Chromium/Brave/Firefox completely.
4. Double-click **Install.command** and wait for "Done".
5. Reopen your browser, make sure Discord desktop is running with
   **Share my activity** enabled, and play a YouTube video.

No administrator password is needed.

If macOS says the file is from an unidentified developer the first
time: don't disable Gatekeeper. Instead, in Finder **right-click**
`Install.command` and choose **Open**, then confirm **Open** in the
dialog. This one-time approval applies only to this file you just
downloaded and reviewed. The installer also removes the download
quarantine flag from the installed host binary itself so your
browser can start it without prompts; it does not change any macOS
security settings.

Prefer Terminal? Run `./install.sh` from this folder instead — same
result.

## What gets installed

- Host binary:
  `~/Library/Application Support/YouTubeDiscordPresence/youtubediscordpresence-host`
- Native Messaging manifests for each detected browser:
  - Chrome: `~/Library/Application Support/Google/Chrome/NativeMessagingHosts/com.ytdp.discord.presence.json`
  - Chromium: `~/Library/Application Support/Chromium/NativeMessagingHosts/...`
  - Brave: `~/Library/Application Support/BraveSoftware/Brave-Browser/NativeMessagingHosts/...`
  - Firefox: `~/Library/Application Support/Mozilla/NativeMessagingHosts/...`

Running Install again later upgrades the binary in place. If you
already had a manifest written by hand, its extra allowed origins
(development extension IDs) are preserved — only the binary path is
updated.

## Uninstall

Double-click **Uninstall.command** (or run `./uninstall.sh`).
This removes the manifests listed above **only if they still point
at the installed binary**, and removes the application folder only
if it contains nothing but the installed binary. Hand-edited
manifests and your other files are left untouched. Safe to run
more than once.

## Known limitations

- The host binary is **unsigned and not notarized** (no Apple
  Developer ID is used yet). macOS may warn the first time; see the
  right-click → Open note above. Nothing is bypassed silently.
- macOS runtime support is newer than Linux/Windows: it has not yet
  been verified on a physical Mac with Discord end-to-end (CI builds
  and tests compile and run the unit test suite, but browser spawn
  + Discord IPC on a real Mac still needs a first real-device
  confirmation).
