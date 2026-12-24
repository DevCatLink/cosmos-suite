@echo off
title Cosmos Now Bar on the lock screen
echo This removes the Now Bar widget and its certificate from Windows. Nothing else changes.
echo Windows asks for permission once, for the certificate.
pause
powershell -NoProfile -Command "Get-AppxPackage GalaxyStudio.LockBar | Remove-AppxPackage"
del "%LOCALAPPDATA%\GalaxyStudio\live\lockbar.on" 2>nul
powershell -NoProfile -Command "if (Test-Path 'Cert:\LocalMachine\TrustedPeople\THUMB') { Start-Process certutil.exe -Verb RunAs -Wait -ArgumentList '-delstore TrustedPeople THUMB' }"
echo Done.
pause
