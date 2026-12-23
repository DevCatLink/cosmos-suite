@echo off
setlocal
title Cosmos Now Bar on the lock screen
cd /d "%~dp0"
set "PKG=%~dp0GalaxyLockBar.msix"
if not exist "%PKG%" (echo GalaxyLockBar.msix is missing next to this file. & pause & exit /b 1)
echo This adds a small widget to Windows: the Cosmos Now Bar for the lock screen.
echo Windows will ask for permission once, because the package has no signature.
echo.
pause
rem Tell Cosmos Taskbar that the widget is in use
if not exist "%LOCALAPPDATA%\GalaxyStudio\live" mkdir "%LOCALAPPDATA%\GalaxyStudio\live"
type nul > "%LOCALAPPDATA%\GalaxyStudio\live\lockbar.on"
rem The administrator window doesn't inherit our variables: the path travels inside the command
powershell -NoProfile -Command "$p = $env:PKG.Replace([string][char]39, [string][char]39 * 2); $c = 'try { Add-AppxPackage -Path ' + [char]39 + $p + [char]39 + ' -AllowUnsigned -ForceApplicationShutdown -ErrorAction Stop } catch { Write-Host $_ -ForegroundColor Red; Read-Host ''Press Enter'' }'; $e = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($c)); try { Start-Process powershell -Verb RunAs -Wait -ArgumentList '-NoProfile','-EncodedCommand',$e -ErrorAction Stop } catch { exit 1 }"
powershell -NoProfile -Command "if (Get-AppxPackage GalaxyStudio.LockBar) { exit 0 } else { exit 1 }"
if errorlevel 1 (echo. & echo The widget was NOT installed. Please send Claude the red text from the other window. & del "%LOCALAPPDATA%\GalaxyStudio\live\lockbar.on" & pause & exit /b 1)
echo.
echo Installed.
powershell -NoProfile -Command "if (Get-AppxPackage MicrosoftWindows.Client.WebExperience) { exit 0 } else { exit 1 }"
if errorlevel 1 (
  echo Windows' own Widgets are missing on this PC. The Microsoft Store opens now:
  echo install "Windows Web Experience Pack" there.
  pause
  start "" "ms-windows-store://pdp/?ProductId=9MSSGKG348SP"
)
echo Then: Settings ^> Personalization ^> Lock screen ^> Add widget ^> Now Bar.
pause
start "" "ms-settings:lockscreen"
