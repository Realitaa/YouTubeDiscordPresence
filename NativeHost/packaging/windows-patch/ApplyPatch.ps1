<#
.SYNOPSIS
  Replace the upstream Node.js YTDPwin.exe with the Rust native host
  binary, keeping the SAME file name so the existing upstream
  installation (manifest + registry) keeps working unchanged.

  Only the executable file is touched. Manifests, registry keys, the
  browser extension, and all other installed files are left alone.

  The original Node.js executable is backed up exactly once to
  YTDPwin.exe.node-backup (next to the target). Re-running this script
  never overwrites that backup.

.PARAMETER BinaryPath
  Path to the Rust binary to install. Defaults to
  YTDPwin.exe next to this script (the distribution ZIP names the Rust binary YTDPwin.exe).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\ApplyPatch.ps1
#>
[CmdletBinding()]
param(
    [string]$BinaryPath = ""
)

$ErrorActionPreference = "Stop"
$HostName    = "com.ytdp.discord.presence"
$TargetName  = "YTDPwin.exe"
$BackupName  = "YTDPwin.exe.node-backup"
$ScriptDir   = if ($PSScriptRoot) { $PSScriptRoot } else { Split-Path -Parent $MyInvocation.MyCommand.Path }

function Fail($msg) {
    Write-Host ""
    Write-Host "PATCH FAILED: $msg" -ForegroundColor Red
    Write-Host "Nothing was changed (or the original executable was restored)."
    exit 1
}

function Get-Hash([string]$Path) {
    (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash
}

# --- locate the upstream install directory from its own registration ---
function Find-InstallDir {
    $roots = @(
        @{ Root = "HKLM"; Key = "SOFTWARE\Google\Chrome\NativeMessagingHosts\$HostName" },
        @{ Root = "HKCU"; Key = "Software\Google\Chrome\NativeMessagingHosts\$HostName" },
        @{ Root = "HKLM"; Key = "SOFTWARE\Mozilla\NativeMessagingHosts\$HostName" },
        @{ Root = "HKCU"; Key = "Software\Mozilla\NativeMessagingHosts\$HostName" }
    )
    foreach ($r in $roots) {
        try {
            $regPath = "$($r.Root):\$($r.Key)"
            if (Test-Path -LiteralPath $regPath) {
                $manifest = (Get-ItemProperty -LiteralPath $regPath).'(default)'
                if ($manifest) {
                    $dir = Split-Path -Parent $manifest
                    if (-not [System.IO.Path]::IsPathRooted($dir)) {
                        $dir = Join-Path $env:ProgramFiles "YouTubeDiscordPresence"
                    }
                    return $dir
                }
            }
        } catch { }
    }
    $pf = Join-Path $env:ProgramFiles "YouTubeDiscordPresence"
    if (Test-Path -LiteralPath (Join-Path $pf $TargetName)) { return $pf }
    return $null
}

# --- smoke test: run a binary with a framed version query on stdio ---
function Test-HostBinary([string]$ExePath) {
    $payload = '{"getNativeVersion":true}'
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($payload)
    $frame = [byte[]]::new(4 + $bytes.Length)
    [BitConverter]::GetBytes([uint32]$bytes.Length).CopyTo($frame, 0)
    $bytes.CopyTo($frame, 4)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $ExePath
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.CreateNoWindow = $true
    $proc = $null
    try {
        $proc = [System.Diagnostics.Process]::Start($psi)
        $proc.StandardInput.BaseStream.Write($frame, 0, $frame.Length)
        $proc.StandardInput.BaseStream.Flush()
        $buf = New-Object byte[] 4096
        $task = $proc.StandardOutput.BaseStream.ReadAsync($buf, 0, $buf.Length)
        if (-not $task.Wait(8000)) { return $false }
        $text = [System.Text.Encoding]::UTF8.GetString($buf, 0, $task.Result)
        return $text.Contains("VERSION_REQUEST_RECEIVED")
    } catch {
        return $false
    } finally {
        if ($proc) {
            try { $proc.StandardInput.Close() } catch { }
            if (-not $proc.WaitForExit(3000)) { $proc.Kill() }
            $proc.Dispose()
        }
    }
}

# --- main ---
if (-not $BinaryPath) { $BinaryPath = Join-Path $ScriptDir "YTDPwin.exe" }

if (-not (Test-Path -LiteralPath $BinaryPath)) {
    Fail "Rust host binary not found at: $BinaryPath`nPlace YTDPwin.exe (the Rust binary from the distribution ZIP) next to ApplyPatch.ps1, or pass -BinaryPath."
}

$installDir = Find-InstallDir
if (-not $installDir) {
    Fail "Could not find the YouTubeDiscordPresence installation. Install the upstream app first (its NodeHost MSI), then run this patcher."
}

$target = Join-Path $installDir $TargetName
$backup = Join-Path $installDir $BackupName
if (-not (Test-Path -LiteralPath $target)) {
    Fail "Target executable not found: $target`nThe upstream installation may be incomplete. Reinstall the upstream app, then try again."
}

$running = Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($TargetName)) -ErrorAction SilentlyContinue |
           Where-Object { $_.Path -eq $target }
if ($running) {
    Fail "YTDPwin.exe is currently running (the browser has the extension connected).`nClose Chrome, Edge, Brave and Firefox completely, then run this patcher again.`nThe patcher will not force-kill any process."
}

$srcHash = Get-Hash $BinaryPath
if ((Test-Path -LiteralPath $target) -and ((Get-Hash $target) -eq $srcHash)) {
    Write-Host "Rust host is already installed at $target. Nothing to do."
    exit 0
}

# Smoke-test the new binary before touching the installed one.
if (-not (Test-HostBinary $BinaryPath)) {
    Fail "The Rust host binary did not answer a version query correctly. Refusing to install it."
}

# Back up the original exactly once; never overwrite an existing backup.
$madeBackup = $false
if (-not (Test-Path -LiteralPath $backup)) {
    Copy-Item -LiteralPath $target -Destination $backup
    $madeBackup = $true
    Write-Host "Backed up original executable: $backup"
} else {
    Write-Host "Existing backup kept untouched: $backup"
}

# Swap atomically on the same volume: copy to temp, verify, rename over.
$tmp = Join-Path $installDir "YTDPwin.exe.tmp-patch"
try {
    Copy-Item -LiteralPath $BinaryPath -Destination $tmp -Force
    if ((Get-Hash $tmp) -ne $srcHash) { throw "hash mismatch on staged copy" }
    Move-Item -LiteralPath $tmp -Destination $target -Force
} catch {
    Write-Host "Replacement failed ($($_.Exception.Message)). Rolling back..." -ForegroundColor Yellow
    if (Test-Path -LiteralPath $backup) {
        Copy-Item -LiteralPath $backup -Destination $target -Force
    }
    if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
    Fail "installation did not complete; the original executable was restored from backup."
}

# Verify the installed file: hash + functional smoke test.
if ((Get-Hash $target) -ne $srcHash -or -not (Test-HostBinary $target)) {
    Write-Host "Verification of the installed executable failed. Rolling back..." -ForegroundColor Yellow
    Copy-Item -LiteralPath $backup -Destination $target -Force
    Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
    Fail "the installed executable did not verify; the original was restored from backup."
}

Write-Host ""
Write-Host "PATCH APPLIED SUCCESSFULLY" -ForegroundColor Green
Write-Host "  Installed : $target (Rust native host)"
Write-Host "  Original  : $backup (kept for rollback)"
Write-Host ""
Write-Host "Restart your browser to load the new host, then play a video."
Write-Host "To undo: run Rollback.bat in this folder."
exit 0
