# Cosmos Suite on Windows 10

Cosmos is made for Windows 11. This branch makes the parts that replace Windows' own surfaces work on Windows 10 too,
and adds a few things found while using it there.

## What was tried

This is a source preview. An earlier build of Taskbar, Desktop, Files, Settings and Tasks was compiled
on Windows 10 Pro 22H2 (build 19045, x64 with AVX2). The current revision still needs a native Windows
smoke test. Keep Explorer as the shell while testing. Windows 11 has not been verified.

Install Desktop, Taskbar and Settings from the same revision. Settings checks the installed applications'
version resources before offering Islands or the additional widgets. Restart the applications after updating.
Before rolling back, switch to Docked or Floating and back up your settings. Older versions can discard
unrecognised widgets or reset taskbar preferences.

## What is different on Windows 10

- **No Mica or Acrylic.** Windows 10 doesn't have them, and a see-through window would show what's behind it.
  Settings and the Taskbar read the build number and use the solid backdrop below build 22000, whatever
  `suite.json` says. Windows 11 is unchanged.
- **Store app icons.** Windows 10 hands them out on a coloured square tile. The Taskbar now takes the logo from the
  app's package instead, so Store apps look like the others.

## What this branch adds

The defaults stay as they were: the new things are options.

- **Taskbar:** the Islands style (apps and status as separate pills), icon motion after OpenTaskbar (off until
  switched on), and a switch for the window previews.
- **Look:** a fourth palette, shellkit (blue-grey with a blue accent).
- **Desktop:** GPU load and temperature and the CPU temperature in the system monitor, and nine new widgets: Month,
  Countdown, Focus timer, To-do, Calculator, Quick links, Internet, Downloads and Clipboard.
- **Building:** `tools\build-windows.ps1` builds and tests on Windows itself (see [BUILDING.md](BUILDING.md)).

## Good to know

- The GPU values come from NVIDIA's driver (`nvml.dll`); other graphics cards show no GPU line.
- Windows gives CPU temperatures only to administrators. The system monitor reads them from LibreHardwareMonitor's
  web server (Options → Remote Web Server, port 8085) when it runs, and leaves the line out otherwise.
- The Clipboard widget keeps its texts in memory only, never on disk, and skips copies that password managers mark
  as private.
