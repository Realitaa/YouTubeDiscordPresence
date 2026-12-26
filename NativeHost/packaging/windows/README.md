# Windows installer (MSI) — Rust Native Host

Drop-in replacement for the historical installer (`.vdproj`, commit
`176eadc`), rebuilt with the WiX Toolset because the Visual Studio
Installer Project format is deprecated. It installs the Rust host
under the **same name, location, registry keys and UpgradeCode** as
the upstream Node.js host, and replaces an upstream install (see below).

| Aspect | Historical (.vdproj, Node host) | This package (WiX, Rust host) |
|---|---|---|
| Binary | `YTDPwin.exe` (`pkg` node14-win) | `YTDPwin.exe` (cargo `youtubediscordpresence-host.exe`, installed under the upstream name) |
| Scope | "Everyone" or "Just me" (default) | same; an existing install's scope is preselected |
| Install dir | `C:\Program Files\YouTubeDiscordPresence` (admin) | same |
| Registry | HKLM and HKCU, Chrome + Mozilla `NativeMessagingHosts` | same |
| Registry cleanup on uninstall | **No** (`DeleteAtUninstall=FALSE`) | Yes (WiX default removes the values) |
| Manifest `path` | `"YTDPwin.exe"` (relative) | same |
| UpgradeCode | `{E382DBD1-8EDE-47B6-A376-403178519F67}` | same |
| ProductVersion | `1.8.0` | from the release tag (must increase every release; default `1.8.2`) |
| Prerequisites | .NET Framework 4.7.2 bootstrapper | None |

`ProductVersion` is the **package** version only. The Native Host
protocol version stays `1.8.0` (`Cargo.toml`, `NATIVE_VERSION`); the
extension only requires `>= REQUIRED_NATIVE_VERSION` (`1.8.0`). The
two are independent and must not be auto-synchronized.

Both scopes install to `Program Files` and need administrator rights (one
UAC prompt).

## Replacing an existing install

Run the MSI; it removes the upstream package, or an earlier build of this
one, and installs the Rust host.

- Windows Installer only replaces a package in the **same scope**. The
  dialogs preselect the scope of the existing install and refuse the other
  one, because a mismatch leaves two entries sharing one folder.
- Silent installs (`/qn`) show no dialog and default to "Just me". Add
  `ALLUSERS=1` to replace an "Everyone" install.
- If both scopes are already installed, setup asks to uninstall both first.
- **Version 1.8.1 of this MSI does not replace the upstream host.** It
  leaves two entries and keeps the Node.js `YTDPwin.exe`. Uninstall both
  entries, then install 1.8.2 or later.

To keep the upstream installation, use the patcher (`../windows-patch/`)
instead.

## Build the MSI (on Windows)

CI (`.github/workflows/build.yml`) builds and tests the MSI on every
run. Locally, from this directory, after building the host:

```powershell
cd NativeHost
cargo build --release        # produces target\release\youtubediscordpresence-host.exe
cd packaging\windows
dotnet tool install --global wix --version 5.0.2
./build-msi.ps1 -Version 1.8.2
```

The `.wxs` references `..\..\target\release\youtubediscordpresence-host.exe`
and installs it as `YTDPwin.exe`.

## Test checklist (on Windows)

1. Install `YTDPsetup.msi` (one UAC prompt).
2. Confirm `C:\Program Files\YouTubeDiscordPresence\` contains
   `YTDPwin.exe`, `main.json`, `main-firefox.json`.
3. Confirm registry values (64-bit view):
   - `HKLM\SOFTWARE\Google\Chrome\NativeMessagingHosts\com.ytdp.discord.presence`
     → `...main.json`
   - `HKLM\SOFTWARE\Mozilla\NativeMessagingHosts\com.ytdp.discord.presence`
     → `...main-firefox.json`
4. Open Chrome with the extension: popup shows `Desktop: v1.8.0`.
5. Play a YouTube video with Discord desktop running (Share my
   activity on): presence appears. Pause: presence clears.
6. Close Discord, reopen it: presence recovers without restarting
   browser or reinstalling.
7. On a machine with the **upstream** MSI, run this MSI without
   uninstalling: one entry remains in Installed apps, `YTDPwin.exe` is
   under 1 MB, and the extension connects.
8. Install a newer build over this one: binary replaced, manifests
   intact, no duplicate registry values.
9. Uninstall: registry values and install folder removed.

`test-msi.ps1` automates everything except the browser and Discord steps:
clean installs, upgrades over the real upstream 1.8.0 MSI and our 1.8.1,
another folder, the dialogs, and uninstalling. It removes existing installs
and therefore only runs in CI, where the `msi-test` artifact keeps its logs
and screenshots.
