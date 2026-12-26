# Installs, upgrades and uninstalls YTDPsetup.msi in every supported way,
# including over the real upstream installer. Changes the machine and
# removes any existing install: run it on a throwaway machine (CI) only.
param(
    [Parameter(Mandatory)][string]$HostExe,
    [string]$Out = "msi-test"
)
$ErrorActionPreference = "Stop"
if (-not $env:CI) { throw "Refusing to run outside CI: this removes existing installs." }

$Msi = Join-Path $PSScriptRoot "YTDPsetup.msi"
$HostExe = (Resolve-Path $HostExe).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$UpgradeCode = "{E382DBD1-8EDE-47B6-A376-403178519F67}"
$DefaultDir = Join-Path $env:ProgramFiles "YouTubeDiscordPresence"
$HostName = "com.ytdp.discord.presence"

function Get-Installer($name, $url, $sha256) {
    $path = Join-Path $Out $name
    Invoke-WebRequest $url -OutFile $path -UseBasicParsing
    if ((Get-FileHash $path -Algorithm SHA256).Hash -ne $sha256) { throw "$name has an unexpected hash" }
    $path
}
$ProgressPreference = "SilentlyContinue"
$Upstream = Get-Installer "upstream-1.8.0.msi" `
    "https://github.com/XFG16/YouTubeDiscordPresence/releases/download/1.8.0/YTDPsetup_v1.8.0.msi" `
    "ffb8d3008fc0743334fea59f1008e22cce1e9d9b10000694b833182711bcf804"
$Old = Get-Installer "fork-1.8.1.msi" `
    "https://github.com/Realitaa/YouTubeDiscordPresence/releases/download/v1.8.1/YouTubeDiscordPresence-Windows-x64.msi" `
    "3192ff1e4107491b4a650d2887f9fc0aa9910f1c179dfbb44216c8e5e83f0244"

$script:step = 0
function Invoke-Msi([string]$arguments) {
    $script:step++
    $log = Join-Path $Out ("{0:d2}.log" -f $script:step)
    $p = Start-Process msiexec.exe -ArgumentList "$arguments /qn /l*v `"$log`"" -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "msiexec $arguments exited with $($p.ExitCode), see $log" }
}

# Installed products of this family: "<product code>" -> "user" / "machine".
function Get-Products {
    $com = New-Object -ComObject WindowsInstaller.Installer
    $get = [Reflection.BindingFlags]::GetProperty
    $found = @{}
    foreach ($code in $com.GetType().InvokeMember("RelatedProducts", $get, $null, $com, [object[]]@([string]$UpgradeCode))) {
        $type = $com.GetType().InvokeMember("ProductInfo", $get, $null, $com, [object[]]@([string]$code, "AssignmentType"))
        $found[[string]$code] = if ($type -eq "1") { "machine" } else { "user" }
    }
    $found
}

function Assert($condition, $message) { if (-not $condition) { throw "FAILED: $message" } }

function Assert-Ours($scope, $dir = $DefaultDir) {
    $products = Get-Products
    Assert ($products.Count -eq 1) "expected one installed product, found $($products.Count): $($products.Values -join ', ')"
    Assert (@($products.Values)[0] -eq $scope) "expected $scope scope, got $($products.Values)"
    $exe = Join-Path $dir "YTDPwin.exe"
    Assert (Test-Path $exe) "$exe is missing"
    Assert ((Get-FileHash $exe).Hash -eq (Get-FileHash $HostExe).Hash) "$exe is not the Rust host"
    foreach ($hive in "HKLM:", "HKCU:") {
        foreach ($entry in @("Google\Chrome", "main.json"), @("Mozilla", "main-firefox.json")) {
            $value = (Get-ItemProperty "$hive\SOFTWARE\$($entry[0])\NativeMessagingHosts\$HostName").'(default)'
            Assert ($value -eq (Join-Path $dir $entry[1])) "$hive $($entry[0]) points at '$value'"
            $manifest = Get-Content $value -Raw | ConvertFrom-Json
            Assert (Test-Path (Join-Path $dir $manifest.path)) "$value names a missing host"
        }
    }
}

function Uninstall-All { foreach ($code in @((Get-Products).Keys)) { Invoke-Msi "/x $code" } }

function Assert-Removed($dir = $DefaultDir) {
    Assert ((Get-Products).Count -eq 0) "a product is still installed"
    Assert (-not (Test-Path (Join-Path $dir "YTDPwin.exe"))) "YTDPwin.exe is still present"
    foreach ($hive in "HKLM:", "HKCU:") {
        foreach ($browser in "Google\Chrome", "Mozilla") {
            $key = "$hive\SOFTWARE\$browser\NativeMessagingHosts\$HostName"
            $value = if (Test-Path $key) { (Get-ItemProperty $key).'(default)' }
            Assert (-not $value) "$key still points at '$value'"
        }
    }
}

# --- driving the dialogs ---------------------------------------------------
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public static class Ui {
    delegate bool Proc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(Proc p, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr w, Proc p, IntPtr l);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    static string Text(IntPtr h) { var s = new StringBuilder(1024); GetWindowText(h, s, 1024); return s.ToString(); }
    static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    // Visible, enabled controls of all installer windows, "text" -> handle.
    public static Dictionary<string, IntPtr> Controls() {
        var found = new Dictionary<string, IntPtr>();
        EnumWindows((w, l) => {
            if (IsWindowVisible(w) && IsWindowEnabled(w) && Class(w).StartsWith("MsiDialog"))
                EnumChildWindows(w, (c, m) => {
                    if (IsWindowVisible(c) && IsWindowEnabled(c)) found[Text(c).Replace("&", "")] = c;
                    return true;
                }, IntPtr.Zero);
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
"@

function Wait-Control($pattern, $seconds = 60) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        foreach ($c in [Ui]::Controls().GetEnumerator()) { if ($c.Key -like $pattern) { return $c.Value } }
        Start-Sleep -Milliseconds 200
    }
    Save-Screen "timeout"
    throw "FAILED: no '$pattern' on screen. Visible: $(([Ui]::Controls().Keys) -join ' | ')"
}
function Click($pattern) { [Ui]::PostMessage((Wait-Control $pattern), 0x00F5, 0, 0) | Out-Null; Start-Sleep -Milliseconds 700 }
function Is-Checked($pattern) { [Ui]::SendMessage((Wait-Control $pattern), 0x00F0, 0, 0) -eq 1 }
$script:shot = 0
function Save-Screen($name) {
    $script:shot++
    try {
        $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
        $bitmap = New-Object System.Drawing.Bitmap $b.Width, $b.Height
        [System.Drawing.Graphics]::FromImage($bitmap).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
        $bitmap.Save((Join-Path $Out ("{0:d2}-{1}.png" -f $script:shot, $name)))
    } catch { Write-Host "no screenshot: $_" }
}
function Start-Setup {
    $script:step++
    $log = Join-Path $Out ("{0:d2}-ui.log" -f $script:step)
    $script:setup = Start-Process msiexec.exe -ArgumentList "/i `"$Msi`" /l*v `"$log`"" -PassThru
    Wait-Control "Next" | Out-Null
    Save-Screen "welcome"
    Click "Next"
    Wait-Control "Everyone" | Out-Null
}
function Finish-Setup {
    Click "Next"
    Wait-Control "Install" | Out-Null
    Save-Screen "ready"
    Click "Install"
    Wait-Control "Finish" 120 | Out-Null
    Save-Screen "finish"
    Click "Finish"
    if (-not $script:setup.WaitForExit(30000)) { throw "FAILED: setup did not exit" }
}

# --- scenarios --------------------------------------------------------------
$failed = @()
function Scenario($name, [scriptblock]$body) {
    Write-Host "== $name"
    try { & $body; Write-Host "   ok" }
    catch {
        Write-Host "   $_"
        $script:failed += $name
        Get-Process msiexec -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 | Stop-Process -Force
    }
    try { Uninstall-All } catch { Write-Host "   cleanup: $_" }
    foreach ($hive in "HKLM:", "HKCU:") {
        foreach ($browser in "Google\Chrome", "Mozilla") {
            Remove-Item "$hive\SOFTWARE\$browser\NativeMessagingHosts\$HostName" -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

Scenario "clean install and uninstall, just me" {
    Invoke-Msi "/i `"$Msi`""; Assert-Ours "user"
    Uninstall-All; Assert-Removed
}
Scenario "clean install and uninstall, everyone" {
    Invoke-Msi "/i `"$Msi`" ALLUSERS=1"; Assert-Ours "machine"
    Uninstall-All; Assert-Removed
}
Scenario "silent upgrade over upstream" {
    Invoke-Msi "/i `"$Upstream`""
    Assert (@((Get-Products).Values)[0] -eq "user") "upstream is expected to install per-user"
    Invoke-Msi "/i `"$Msi`""; Assert-Ours "user"
    Uninstall-All; Assert-Removed
}
Scenario "upgrade over upstream into another folder" {
    $dir = Join-Path $env:SystemDrive "YTDP test"
    Invoke-Msi "/i `"$Upstream`""
    Invoke-Msi "/i `"$Msi`" APPLICATIONFOLDER=`"$dir`""; Assert-Ours "user" $dir
    Uninstall-All; Assert-Removed $dir
}
Scenario "dialogs: upgrade over upstream" {
    Invoke-Msi "/i `"$Upstream`""
    Start-Setup
    Save-Screen "folder-upstream"
    Assert (Is-Checked "Just me") "'Just me' should be preselected"
    Finish-Setup; Assert-Ours "user"
}
Scenario "dialogs: upgrade over fork 1.8.1 (everyone)" {
    Invoke-Msi "/i `"$Old`""
    Start-Setup
    Assert (Is-Checked "Everyone") "'Everyone' should be preselected"
    Finish-Setup; Assert-Ours "machine"
}
Scenario "dialogs: clean install for everyone" {
    Start-Setup
    Save-Screen "folder-clean"
    Assert (Is-Checked "Just me") "'Just me' should be the default"
    Click "Everyone"
    Finish-Setup; Assert-Ours "machine"
}
Scenario "dialogs: mismatched scope is refused" {
    Invoke-Msi "/i `"$Upstream`""
    Start-Setup
    Click "Everyone"
    Click "Next"
    Wait-Control "*already installed for*" | Out-Null
    Save-Screen "mismatch"
    Click "OK"
    Click "Just me"
    Finish-Setup; Assert-Ours "user"
}

if ($failed) { throw "$($failed.Count) scenario(s) failed: $($failed -join '; ')" }
Write-Host "All scenarios passed."
