# Cosmos Suite

Fast native Windows 11 apps written in Rust, for x64 PCs and ARM64 laptops. They share one look, start quickly
and use little memory. Some of them also have an Android companion app.

| App | What it does | Program |
|---|---|---|
| Cosmos Files | File explorer with tabs, two panes, search and archives | `GalaxyFiles.exe` |
| Cosmos Gallery | Photos and videos | `GalaxyGallery.exe` |
| Cosmos Photo | Photo editor with RAW support | `GalaxyPhoto.exe` |
| Cosmos Studio | Video editor | `GalaxyVideo.exe` |
| Cosmos Motion | Motion graphics and titles | `GalaxyMotion.exe` |
| Cosmos Record | Screen recording, screenshots, streaming | `GalaxyRecord.exe` |
| Cosmos Music | Player for Spotify (unofficial, needs your own Spotify account) | `GalaxyMusic.exe` |
| Cosmos Play | Game streaming from a Sunshine or GameStream PC | `GalaxyPlay.exe` |
| Cosmos AI | claude.ai in tabs (unofficial), and a writing helper that runs on the PC | `GalaxyChat.exe` |
| Cosmos Write | Checks spelling and grammar while you type, English and German, on the PC | `GalaxyWrite.exe` |
| Cosmos Select | Search anything you see on the screen | `GalaxySelect.exe` |
| Cosmos Index | On-device search in photos and PDFs, works in the background | `GalaxyIndex.exe` |
| Cosmos Mail | Email for all your accounts | `GalaxyMail.exe` |
| Cosmos Messenger | WhatsApp Web in its own window (unofficial) | `GalaxyMessenger.exe` |
| Cosmos Lounge | Discord's web app in its own window (unofficial) | `GalaxyLounge.exe` |
| Cosmos Share | Quick Share, and your phone's files, notifications and calls | `GalaxyShare.exe` |
| Cosmos Display | A tablet as an extra screen | `GalaxyDisplay.exe` |
| Cosmos Taskbar | Taskbar, Control Center, notifications, launcher; can also replace Explorer as the shell | `GalaxyTaskbar.exe` |
| Cosmos Desktop | Widgets and wallpaper | `GalaxyDesktop.exe` |
| Cosmos Settings | Windows and Cosmos settings in one place | `GalaxySettings.exe` |
| Cosmos Tasks | Task manager | `GalaxyTasks.exe` |
| Cosmos Move | Moves files, settings and programs to a new laptop | `GalaxyMove.exe` |
| Cosmos Update | Installs new versions from an update server of your own | `GalaxyUpdate.exe` |

The suite used to be called Galaxy Suite. Programs, folders and settings keep their old technical names, so
installed copies and paired phones keep working: see [docs/NAMES.md](docs/NAMES.md).

## Download and start

The [releases](../../releases) have one ZIP per app and one with all apps, each for both kinds of PC:

- **x64**: PCs with an Intel or AMD processor that has AVX2 (about 2015 and newer)
- **ARM64**: laptops with a Snapdragon processor (8cx, X Plus, X Elite and newer)

Unpack the ZIP into a folder of your choice, for example `C:\Cosmos Suite`, and start the program. Keep all files
of an app's folder together. Each folder has a `HOW TO USE.md`.

The programs aren't signed yet, so Windows may show a SmartScreen warning at the first start. Microsoft Defender has
also removed some earlier builds under the name `Trojan:Win32/Bearfoos.A!ml`. The ending `!ml` means that machine
learning guessed it. The removed files were identical to the ones built here, so it's probably a false alarm, but
Microsoft hasn't confirmed that. Please leave Defender on. Each release has a `SHA256SUMS.txt` to check your download
with, or you can build the programs yourself.

## Updates

No update server is built in, so the apps don't look for updates until you give them one. How to run your own is
described in [apps/galaxy-update/INTEGRATION.md](apps/galaxy-update/INTEGRATION.md#your-own-update-server).

## Build it yourself

On Linux, with Rust 1.97 or newer and [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) (UCRT) in `/opt/llvm-mingw`:

    rustup component add rust-src
    tools/build-all.sh x64            # every app for x64
    tools/build-all.sh arm64 files    # only Cosmos Files, for ARM64

The programs end up in `out/x64` and `out/arm64`. More, including the on-device AI engine, the setup and the
Android apps, is in [docs/BUILDING.md](docs/BUILDING.md).

## Licences

Parts of the suite are GPL v3. Which licence applies to what is in [LICENSING.md](LICENSING.md).

Not affiliated with Samsung, Microsoft, Anthropic, Spotify, WhatsApp, Meta, Discord or Google. All product names
belong to their owners.
