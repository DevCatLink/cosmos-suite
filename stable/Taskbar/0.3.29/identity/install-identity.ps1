# Cosmos Taskbar: give GalaxyTaskbar.exe package identity (sparse package) so its notification
# panel can show Windows notifications (UserNotificationListener). Per-user, reversible.
#
# Needs Developer Mode (loose-manifest registration; no certificate involved).
# Undo:  Get-AppxPackage GalaxyStudio.Taskbar | Remove-AppxPackage
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path      # ...\GalaxyTaskbar\identity
$exeDir = Split-Path -Parent $here                           # ...\GalaxyTaskbar
$exe = Join-Path $exeDir 'GalaxyTaskbar.exe'
if (-not (Test-Path $exe)) { throw "GalaxyTaskbar.exe not found next to the identity folder ($exeDir)." }

$dev = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock' -ErrorAction SilentlyContinue
if (-not $dev -or $dev.AllowDevelopmentWithoutDevLicense -ne 1) {
    Write-Host 'Please turn on Developer Mode (Settings > System > For developers), then run this again.'
    Start-Process 'ms-settings:developers'
    exit 1
}

# The exe only picks up its identity when it starts: quit it cleanly first (restores the taskbar).
if (Get-Process GalaxyTaskbar -ErrorAction SilentlyContinue) {
    Start-Process $exe -ArgumentList '--quit' -Wait
    Start-Sleep -Seconds 1
}

Get-AppxPackage GalaxyStudio.Taskbar | Remove-AppxPackage -ErrorAction SilentlyContinue
Add-AppxPackage -Register (Join-Path $here 'AppxManifest.xml') -ExternalLocation $exeDir
Get-AppxPackage GalaxyStudio.Taskbar | Format-List Name, Version, PackageFullName, InstallLocation

Start-Process $exe
Write-Host 'Done. Open the notification panel (click the clock) and allow access to notifications when Windows asks.'
