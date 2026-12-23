# Cosmos Now Bar for Windows' lock screen

A small widget for Windows 11's own lock screen. It shows what the Now Bar in Cosmos Taskbar shows:

- the song: cover, title and artist, on the cover's colours
- a recording or live stream: "Since 19:42"
- a transfer or export: the app's name and how far it is
- a phone call: only "Phone call"

Everyone who passes by can read a lock screen, so message texts, callers' names and file names never appear there.

## What you need

- Cosmos Taskbar 0.3.24 or newer, running.
- Windows' own Widgets: "Windows Web Experience Pack" from the Microsoft Store. The installer opens its page if it is missing.

## Install it

1. Run **Install lock screen widget.bat** and say yes when Windows asks for permission. It asks because the package has no signature. Developer Mode stays off and no certificate is added.
2. Open Settings > Personalization > Lock screen, choose **Add widget** and pick **Now Bar**.

To remove it, run **Remove lock screen widget.bat**.

## Good to know

- It is a still picture that changes with the song. Windows doesn't let widgets move, so the waves stand still.
- It has no play buttons. Windows' own media controls are on the lock screen anyway.
- Windows decides when it redraws the lock screen, so a change can appear late.
- When nothing is going on it says "Nothing playing"; a widget can't hide itself.
- Log for problems: `%LOCALAPPDATA%\GalaxyStudio\LockBar\lockbar.log`. It never contains what is playing.
