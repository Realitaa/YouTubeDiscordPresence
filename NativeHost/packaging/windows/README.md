# Windows installer (MSI) — Rust Native Host

Drop-in replacement for the historical installer (`.vdproj`, commit
`176eadc`), rebuilt with the WiX Toolset because the Visual Studio
Installer Project format is deprecated. It installs the Rust host
under the **same name, location, registry keys and UpgradeCode** as
the upstream Node.js host. It does not upgrade an upstream install,
which must be uninstalled first (see below).

| Aspect | Historical (.vdproj, Node host) | This package (WiX, Rust host) |
|---|---|---|
| Binary | `YTDPwin.exe` (`pkg` node14-win) | `YTDPwin.exe` (cargo `youtubediscordpresence-host.exe`, installed under the upstream name) |
| Scope | Per-user (`InstallAllUsers = FALSE`) | Per-machine |
| Install dir | `C:\Program Files\YouTubeDiscordPresence` (admin) | same |
| Registry | HKLM Chrome + Mozilla `NativeMessagingHosts` | same |
| Registry cleanup on uninstall | **No** (`DeleteAtUninstall=FALSE`) | Yes (WiX default removes the values) |
| Manifest `path` | `"YTDPwin.exe"` (relative) | same |
| UpgradeCode | `{E382DBD1-8EDE-47B6-A376-403178519F67}` | same |
| ProductVersion | `1.8.0` | from the release tag (must increase every release; default `1.8.1`) |
| Prerequisites | .NET Framework 4.7.2 bootstrapper | None |

`ProductVersion` is the **package** version only. The Native Host
protocol version stays `1.8.0` (`Cargo.toml`, `NATIVE_VERSION`); the
extension only requires `>= REQUIRED_NATIVE_VERSION` (`1.8.0`). The
two are independent and must not be auto-synchronized.

Per-machine install needs administrator rights (one UAC prompt). The
upstream installer is per-user.

## Moving from an upstream install

The MSI does **not** replace an upstream install. The upstream package is
per-user and this one is per-machine, and Windows Installer never upgrades
across scopes, even with the same UpgradeCode. Running it anyway leaves two
entries in Installed apps that share one folder, and uninstalling either
one can delete the files of the other.

1. Uninstall the upstream YouTubeDiscordPresence from Installed apps.
2. Run this MSI.

If both are already installed, uninstall both and run this MSI again.

To keep the upstream installation, use the patcher (`../windows-patch/`)
instead.

## Build the MSI (on Windows)

CI (`.github/workflows/build.yml`) builds and smoke-tests the MSI on
every run. Locally, from this directory, after building the host:

```powershell
cd NativeHost
cargo build --release        # produces target\release\youtubediscordpresence-host.exe
cd packaging\windows
dotnet tool install --global wix
wix build YTDPsetup.wxs -arch x64 -d Version=1.8.1 -o YTDPsetup.msi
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
7. On a machine that had the **upstream** MSI: uninstall it, run this
   MSI, and confirm there is one entry in Installed apps and the
   extension connects.
8. Install a newer build over this one: binary replaced, manifests
   intact, no duplicate registry values.
9. Uninstall: registry values and install folder removed.

The CI smoke test automates steps 1–3 and 9 (install, verify files and
registry, uninstall) on a clean runner. Steps 4–8 need a real machine.
