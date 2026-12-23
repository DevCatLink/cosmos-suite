@echo off
title Cosmos Now Bar on the lock screen
echo This removes the Now Bar widget from Windows. Nothing else changes.
pause
powershell -NoProfile -Command "Get-AppxPackage GalaxyStudio.LockBar | Remove-AppxPackage"
del "%LOCALAPPDATA%\GalaxyStudio\live\lockbar.on" 2>nul
echo Done.
pause
