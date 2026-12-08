# Windows installer (MSI) — Rust Native Host

Migration of the historical installer to the Rust host. The original
was a Visual Studio Installer Project (`.vdproj`, commit `176eadc`)
that installed the Node.js host (`YTDPwin.exe`) to
`C:\Program Files\YouTubeDiscordPresence` and registered Native
Messaging under **HKLM**. That project format is deprecated and
requires Visual Studio, so this package rebuilds the same MSI product
with the WiX Toolset instead:

| Aspect | Historical (.vdproj, Node host) | This package (WiX, Rust host) |
|---|---|---|
| Binary | `YTDPwin.exe` (`pkg` node14-win) | `youtubediscordpresence-host.exe` (cargo release) |
| Install dir | `C:\Program Files\YouTubeDiscordPresence` (admin) | `%LocalAppData%\YouTubeDiscordPresence` (per-user, no admin) |
| Registry | HKLM Chrome + Mozilla `NativeMessagingHosts` | HKCU, same subkeys |
| Registry cleanup on uninstall | **No** (`DeleteAtUninstall=FALSE`) | Yes (WiX default removes the values) |
| Manifest `path` | `"YTDPwin.exe"` (relative) | `"youtubediscordpresence-host.exe"` (relative, same mechanism) |
| UpgradeCode | `{E382DBD1-8EDE-47B6-A376-403178519F67}` | Same |
| ProductVersion | `1.7.0` | `1.7.1` — MSI package version only, raised so MajorUpgrade sees a newer package. The Native Host protocol version stays `1.7.0` (`Cargo.toml`, `NATIVE_VERSION`, extension `REQUIRED_NATIVE_VERSION`); the two versions are independent and must not be auto-synchronized |
| Prerequisites | .NET Framework 4.7.2 bootstrapper | None |

Per-user instead of per-machine is a deliberate change: Chrome and
Firefox read per-user (`HKCU`) Native Messaging registrations
identically, and installation no longer needs administrator rights.

## Migrating from the old NodeHost MSI

This installer detects the historical per-machine installation
before installing anything, using native MSI `RegistrySearch`
(one property per location, both 64-bit and 32-bit registry views
via `Bitness`): the old product's Uninstall entries and the HKLM
Native Messaging registrations for this host name. If any is found,
a `Launch` condition (explicitly sequenced after `AppSearch` in both
the UI and Execute sequences, so silent installs are checked too)
stops installation with instructions:

1. Uninstall the old version in Windows Settings (Apps).
2. If the message still appears afterwards, the old uninstaller left
   its HKLM registrations behind (it used
   `DeleteAtUninstall=FALSE`). Delete exactly these two keys with
   `regedit` as administrator, nothing else:
   - `HKEY_LOCAL_MACHINE\SOFTWARE\Google\Chrome\NativeMessagingHosts\com.ytdp.discord.presence`
   - `HKEY_LOCAL_MACHINE\SOFTWARE\Mozilla\NativeMessagingHosts\com.ytdp.discord.presence`
3. Re-run this installer.

The installer never deletes HKLM keys automatically and contains no
custom actions. Uninstalling this package removes only its own
HKCU values and files.

Upgrades between Rust builds work through normal MSI MajorUpgrade
(same UpgradeCode, same per-user scope, higher ProductVersion each
release — bump `Version` in `YTDPsetup.wxs` per release). Two builds
with the same ProductVersion are not a valid upgrade path.

## Build the MSI (on Windows)

From this directory, after building the host:

```powershell
cd NativeHost
cargo build --release        # produces target\release\youtubediscordpresence-host.exe
cd packaging\windows
dotnet tool install --global wix
wix build YTDPsetup.wxs -o YTDPsetup.msi
```

`YTDPsetup.msi` is produced next to `YTDPsetup.wxs`. The `.wxs`
references `..\..\target\release\youtubediscordpresence-host.exe`
relative to this folder, matching the CI artifact layout
(`NativeHost/target/release/youtubediscordpresence-host.exe` from
`.github/workflows/build.yml`).

> The MSI has **not** yet been built or run — this file was authored
> and reviewed from Linux only. First build must happen on Windows
> (or a `windows-latest` CI runner with the WiX step added).

## Test checklist (on Windows)

1. Install `YTDPsetup.msi` (no admin prompt expected).
2. Confirm `%LocalAppData%\YouTubeDiscordPresence\` contains
   `youtubediscordpresence-host.exe`, `main.json`, `main-firefox.json`.
3. Confirm registry values:
   - `HKCU\Software\Google\Chrome\NativeMessagingHosts\com.ytdp.discord.presence`
     → `...main.json`
   - `HKCU\Software\Mozilla\NativeMessagingHosts\com.ytdp.discord.presence`
     → `...main-firefox.json`
4. Open Chrome with the extension: popup shows `Desktop: v1.7.0`.
5. Play a YouTube video with Discord desktop running (Share my
   activity on): presence appears. Pause: presence clears.
6. Close Discord, reopen it: presence recovers without restarting
   browser or reinstalling.
7. Re-run the MSI (upgrade same version) and install a newer build:
   binary replaced, manifests intact, no duplicate registry values.
8. Uninstall: registry values and install folder removed; no Node.js
   or `YTDPwin.exe` required or left referenced.
