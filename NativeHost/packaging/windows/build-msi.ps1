# Build YTDPsetup.msi. Needs a release build of the host and WiX 5.0.2:
#   dotnet tool install --global wix --version 5.0.2
param([string]$Version)
$ErrorActionPreference = "Stop"
Push-Location $PSScriptRoot
try {
    wix extension add --global WixToolset.UI.wixext/5.0.2
    if ($LASTEXITCODE -ne 0) { throw "could not add the WiX UI extension" }

    $wixArgs = @("build", "YTDPsetup.wxs", "YTDPui.wxs", "-arch", "x64",
                 "-ext", "WixToolset.UI.wixext", "-o", "YTDPsetup.msi")
    if ($Version) { $wixArgs += @("-d", "Version=$Version") }
    wix @wixArgs
    if ($LASTEXITCODE -ne 0) { throw "wix build failed" }

    # WiX marks a package that may write to Program Files as per-machine
    # by adding ALLUSERS=1. Without that row the package still elevates but
    # defaults to per-user, exactly like the upstream installer.
    # COM rejects PowerShell-wrapped values, hence the plain [string].
    [string]$msi = Join-Path $PSScriptRoot "YTDPsetup.msi"
    $invoke = [Reflection.BindingFlags]::InvokeMethod
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $db = $installer.GetType().InvokeMember("OpenDatabase", $invoke, $null, $installer, [object[]]@([string]$msi, [int]1))
    $sql = 'DELETE FROM `Property` WHERE `Property` = ''ALLUSERS'''
    $view = $db.GetType().InvokeMember("OpenView", $invoke, $null, $db, [object[]]@([string]$sql))
    $view.GetType().InvokeMember("Execute", $invoke, $null, $view, $null) | Out-Null
    $view.GetType().InvokeMember("Close", $invoke, $null, $view, $null) | Out-Null
    $db.GetType().InvokeMember("Commit", $invoke, $null, $db, $null) | Out-Null
    foreach ($o in $view, $db, $installer) { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($o) | Out-Null }
    Write-Host "Built $msi"
} finally {
    Pop-Location
}
