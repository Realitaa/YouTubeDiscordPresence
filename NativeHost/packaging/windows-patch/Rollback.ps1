<#
.SYNOPSIS
  Restore the original upstream Node.js YTDPwin.exe from the backup
  created by ApplyPatch.ps1. Only the executable file is touched;
  manifests, registry and all other installed files are left alone.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\Rollback.ps1
#>
[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
$HostName    = "com.ytdp.discord.presence"
$TargetName  = "YTDPwin.exe"
$BackupName  = "YTDPwin.exe.node-backup"
$ScriptDir   = if ($PSScriptRoot) { $PSScriptRoot } else { Split-Path -Parent $MyInvocation.MyCommand.Path }

function Fail($msg) {
    Write-Host ""
    Write-Host "ROLLBACK FAILED: $msg" -ForegroundColor Red
    exit 1
}

function Get-Hash([string]$Path) {
    (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash
}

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

$installDir = Find-InstallDir
if (-not $installDir) {
    Fail "Could not find the YouTubeDiscordPresence installation directory."
}

$target = Join-Path $installDir $TargetName
$backup = Join-Path $installDir $BackupName

if (-not (Test-Path -LiteralPath $backup)) {
    Fail "No backup found at $backup.`nThe patch was never applied, or the backup was moved. Nothing was changed."
}

$running = Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($TargetName)) -ErrorAction SilentlyContinue |
           Where-Object { $_.Path -eq $target }
if ($running) {
    Fail "YTDPwin.exe is currently running.`nClose Chrome, Edge, Brave and Firefox completely, then run Rollback again.`nNo process will be force-killed."
}

if ((Test-Path -LiteralPath $target) -and ((Get-Hash $target) -eq (Get-Hash $backup))) {
    Write-Host "Original executable is already in place. Nothing to do."
    exit 0
}

Copy-Item -LiteralPath $backup -Destination $target -Force

if ((Get-Hash $target) -ne (Get-Hash $backup)) {
    Fail "rollback verification failed (hash mismatch after restore)."
}

Write-Host ""
Write-Host "ROLLBACK COMPLETE" -ForegroundColor Green
Write-Host "  Restored  : $target (original Node.js executable)"
Write-Host "  Backup kept at: $backup"
Write-Host ""
Write-Host "Restart your browser to use the original host again."
exit 0
