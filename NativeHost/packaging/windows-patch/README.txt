YouTubeDiscordPresence - Rust Native Host Patch
================================================

WHAT THIS DOES
--------------
Replaces the Node.js native host executable (YTDPwin.exe) that came
with the upstream installer with the Rust native host from this
project. The file name stays YTDPwin.exe, so your existing upstream
installation keeps working exactly as before:

  - registry entries ........ unchanged
  - manifest JSON files ....... unchanged
  - browser extension ......... unchanged
  - Discord IPC setup ......... unchanged

Only the executable file itself is swapped. The original Node.js
executable is kept next to it as YTDPwin.exe.node-backup so you can
roll back at any time.

NOTE: this patcher is for people who want to keep their existing
upstream installation. For a new install, use the MSI instead
(YouTubeDiscordPresence-Windows-x64.msi on the GitHub Releases page).
If the upstream version is installed, uninstall it before running the
MSI; the MSI does not replace it.

BEFORE YOU START
----------------
1. Install YouTubeDiscordPresence from the upstream installer first
   (the normal .msi / setup), and confirm the extension works.
2. Close Chrome, Edge, Brave and Firefox COMPLETELY.
   (If the host executable is running, the patcher stops and asks you
   to close the browsers. It will never force-kill a process.)

APPLY THE PATCH
---------------
Double-click  ApplyPatch.bat
- Windows will ask for administrator permission (UAC): click Yes.
  This is needed because the upstream app lives in Program Files.
- The patcher finds the installation folder from the existing
  registration, backs up the original executable (first run only),
  swaps in the Rust binary, and verifies it answers correctly.
- If anything goes wrong, the original executable is restored
  automatically.

Afterwards: reopen your browser, play a YouTube video. Done.

UNDO THE PATCH
--------------
Double-click  Rollback.bat  (same UAC prompt). This restores the
original Node.js executable from the backup. The backup file itself
is kept, so you can patch / roll back repeatedly.

RUNNING THE PATCH AGAIN
-----------------------
Safe. If the Rust binary is already installed, the patcher says so
and changes nothing. The original backup is created once and is
never overwritten by later patch runs.

FILES IN THIS ZIP
-----------------
  ApplyPatch.bat / ApplyPatch.ps1 ... install the Rust host
  Rollback.bat   / Rollback.ps1 ..... restore the Node.js host
  YTDPwin.exe ................ the Rust binary (renamed; replaces the Node.js one)
  README.txt ........................ this file

TROUBLESHOOTING
---------------
- "YTDPwin.exe is currently running": close all browsers completely
  (check the system tray), then run ApplyPatch.bat again.
- "Could not find the YouTubeDiscordPresence installation": install
  the upstream app first, then run the patcher.
- "Rust host binary not found": keep all ZIP files together in one
  folder; do not move ApplyPatch.bat away from the .ps1/.exe files.
