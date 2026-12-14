# YouTubeDiscordPresence

<p align="left">
    <a href="https://chrome.google.com/webstore/detail/youtubediscordpresence/hnmeidgkfcbpjjjpmjmpehjdljlaeaaa" alt="Category: Social & Communication">
        <img src="https://img.shields.io/badge/Category-Social%20%26%20Communication-blueviolet" /></a>
    <a href="https://github.com/XFG16/YouTubeDiscordPresence#license" alt="MIT License">
        <img src="https://img.shields.io/badge/License-MIT-yellow" /></a>
</p>

**YouTubeDiscordPresence** (YTDP) is a desktop application and browser extension used to create a detailed rich presence for YouTube and YouTube Music on Discord. Only **Windows (x64)** is supported, although more operating systems may be supported in the future.

<br>

<img height="300px" src="Screenshots/newUiExample.png">

---

## Installation

<p align="left">
    <a href="https://chrome.google.com/webstore/detail/youtubediscordpresence/hnmeidgkfcbpjjjpmjmpehjdljlaeaaa" alt="Chrome Extension">
        <img src="https://img.shields.io/badge/Chrome%20Web%20Store-21%2C000%2B%20Users-critical" /></a>
    <a href="https://chrome.google.com/webstore/detail/youtubediscordpresence/hnmeidgkfcbpjjjpmjmpehjdljlaeaaa" alt="Category: Social & Communication">
        <img src="https://img.shields.io/badge/Total%20Installs-71%2C000%2B-blue" /></a>
</p>

If you've already downloaded the extension, **skip the first step!**

1. Add the extension to your browser. 
    - Access personalization settings later by clicking on the extension (puzzle piece) button at the top right corner of your browser.

<a href="https://chromewebstore.google.com/detail/youtubediscordpresence/hnmeidgkfcbpjjjpmjmpehjdljlaeaaa"><img alt="Download on the Chrome Web Store" src="https://developer.chrome.com/static/docs/webstore/branding/image/HRs9MPufa1J1h5glNhut.png" height=60px></img></a>
<a href="https://addons.mozilla.org/en-US/firefox/addon/youtubediscordpresence/"><img alt="Download on the Firefox Addon Store" src="https://extensionworkshop.com/assets/img/documentation/publish/get-the-addon-178x60px.dad84b42.png" height=60px></img></a>

2. Install the desktop component (Rust native host) from the
   [latest release](https://github.com/Realitaa/YouTubeDiscordPresence/releases/latest).
   Verify downloads against `SHA256SUMS` in the same release.

   | OS | Download | How |
   |---|---|---|
   | Windows | `YouTubeDiscordPresence-Windows-x64.msi` | Run it (one UAC prompt). It also upgrades an existing upstream install in place. |
   | Windows (keep upstream install) | `YouTubeDiscordPresence-Windows-Patcher.zip` | Extract, run `ApplyPatch.bat`. `Rollback.bat` restores the original. |
   | Linux | `YouTubeDiscordPresence-Linux-x64.tar.gz` | `tar xzf ...`, then `sh YouTubeDiscordPresence-Linux-x64/install.sh` |
   | macOS (Apple Silicon + Intel) | `YouTubeDiscordPresence-macOS-universal.tar.gz` | Extract, then run `macos/install.sh` (or open `macos/Install.command`). |

   - Releases are not code-signed yet. Windows SmartScreen may show
     "Windows protected your PC": choose **More info → Run anyway**.
     On macOS, if `Install.command` is blocked, right-click it and choose
     **Open**, or run `sh macos/install.sh` in Terminal.
   - Details and building from source: [`NativeHost/README.md`](NativeHost/README.md).
   - **Note:** Linux is verified; Windows/macOS packages are built by CI but not E2E-tested yet.

Still confused? Watch the **installation tutorial** on YouTube using [**<ins>this link</ins>**](https://www.youtube.com/watch?v=BWPNqPGFyL4).

---

## Troubleshooting/Known Issues

- The `Listen Along` and `View Channel` buttons in the rich presence don't show when looking at your own profile, but it will show for others. See the example image above. This is a Discord [**<ins>limitation</ins>**](https://github.com/discordjs/RPC/issues/180#issuecomment-2313232518).

- YouTubeDiscordPresence only works with the desktop application of Discord, **not the browser version.**

- Ensure that the `Share my activity` setting under `Activity Privacy` is **turned on**.

Restarting your PC usually resolves any issues, especially on first install.

---

## Bugs, Feature Requests, or Support

For problems with the Rust native host or its installers, open an issue
[here](https://github.com/Realitaa/YouTubeDiscordPresence/issues/new). For the
browser extension itself, see the upstream project
[here](https://github.com/XFG16/YouTubeDiscordPresence/issues/new/choose).

---

## Building

Desktop application (Rust Native Messaging Host):

- `cd NativeHost && cargo build --release`
- Register `target/release/youtubediscordpresence-host` as Native Messaging host
  `com.ytdp.discord.presence` — see [`NativeHost/README.md`](NativeHost/README.md).

Extension:

- Download the `Extension` directory and load the extension into your browser manually.
  - Chrome: add the local extension's ID to the `allowed_origins` array in your
  Native Messaging registration manifest (see [`NativeHost/README.md`](NativeHost/README.md)).

---

## Miscellaneous

**DISCLAIMER:** this is not a bootleg copy of PreMiD. On a more technical note, it works similar to the Spotify rich presence—it only appears **when a video is playing** and **disappears when there is no video or the video is paused**. In addition, it only displays the presence for videos. Idling and searching are **not displayed**. Features such as exclusions, fully customizable details, and thumbnail coverage are **unique and original** to YouTubeDiscordPresence. YouTubeDiscordPresence has not referenced nor is affiliated with PreMiD in any way whatsoever.

---

## License

Licensed under the [MIT](https://github.com/XFG16/YouTubeDiscordPresence/blob/main/LICENSE.txt) license.
