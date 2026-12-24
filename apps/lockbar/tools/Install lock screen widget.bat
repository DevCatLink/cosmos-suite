@echo off
setlocal
title Cosmos Now Bar on the lock screen
cd /d "%~dp0"
set "PKG=%~dp0GalaxyLockBar.msix"
set "CER=%~dp0GalaxyLockBar.cer"
if not exist "%PKG%" (echo GalaxyLockBar.msix is missing next to this file. Extract the whole ZIP first. & pause & exit /b 1)
if not exist "%CER%" (echo GalaxyLockBar.cer is missing next to this file. Extract the whole ZIP first. & pause & exit /b 1)
rem 0. is this package whole? Windows compares it with its signature. If not, change nothing
powershell -NoProfile -Command "if ('HashMismatch','NotSigned' -contains (Get-AuthenticodeSignature -LiteralPath $env:PKG).Status) { exit 1 } else { exit 0 }"
if errorlevel 1 (echo Windows says this package is damaged, so nothing was changed. Please tell Claude. & pause & exit /b 1)
echo This adds a small widget to Windows: the Cosmos Now Bar for the lock screen.
echo Windows asks for permission once, to trust the certificate this widget is signed with.
echo Its key was deleted after signing, so nothing else can ever be signed with it.
echo "Remove lock screen widget.bat" takes the widget and the certificate away again.
echo.
pause
rem Tell Cosmos Taskbar that the widget is in use
if not exist "%LOCALAPPDATA%\GalaxyStudio\live" mkdir "%LOCALAPPDATA%\GalaxyStudio\live"
type nul > "%LOCALAPPDATA%\GalaxyStudio\live\lockbar.on"
rem 1. the certificate: Windows' own certutil adds it, as administrator, and takes those of older versions away
powershell -NoProfile -Command "if (Test-Path 'Cert:\LocalMachine\TrustedPeople\THUMB') { exit 0 }; try { Start-Process cmd.exe -Verb RunAs -Wait -ArgumentList ('/c certutil -addstore TrustedPeople ' + [char]34 + $env:CER + [char]34 + ' & certutil -delstore TrustedPeople 2AC798A1B100D33341D9D63CD4068F579479960F & certutil -delstore TrustedPeople 1A15B7CE9F0AFBD6369A05C51BAF5217C3D33217 & certutil -delstore TrustedPeople 773995F9A6FDA6FFB91E345474B826B941BA94B8 & certutil -delstore TrustedPeople 834BDB44B0CC8E97B3D6D17A7667F512EDD1CDEE') -ErrorAction Stop } catch { exit 1 }; if (Test-Path 'Cert:\LocalMachine\TrustedPeople\THUMB') { exit 0 } else { exit 1 }"
if errorlevel 1 (echo. & echo Windows did not take the certificate, so nothing was installed. & pause & exit /b 1)
rem 2. the widget, for this user. The version without a signature has another identity and goes first
powershell -NoProfile -Command "try { Get-AppxPackage GalaxyStudio.LockBar | Where-Object { $_.SignatureKind -eq 'None' } | Remove-AppxPackage -ErrorAction Stop; Add-AppxPackage -Path $env:PKG -ForceApplicationShutdown -ErrorAction Stop } catch { Write-Host $_ -ForegroundColor Red; exit 1 }"
if errorlevel 1 (echo. & echo The widget was NOT installed. Please send Claude the red text above. & pause & exit /b 1)
echo.
echo Installed.
powershell -NoProfile -Command "if (Get-AppxPackage MicrosoftWindows.Client.WebExperience) { exit 0 } else { exit 1 }"
if errorlevel 1 (
  echo Windows' own Widgets are missing on this PC. The Microsoft Store opens now:
  echo install "Windows Web Experience Pack" there.
  pause
  start "" "ms-windows-store://pdp/?ProductId=9MSSGKG348SP"
)
echo Then: close Windows Settings if it is open, and open it again:
echo Personalization ^> Lock screen ^> Add widget ^> Now Bar.
echo If it isn't in the list yet, sign out and in once.
pause
start "" "ms-settings:lockscreen"
