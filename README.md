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
| Cosmos Update | Installs new versions of all apps from this repository | `GalaxyUpdate.exe` |

The suite used to be called Galaxy Suite. Programs, folders and settings keep their old technical names, so
installed copies and paired phones keep working: see [docs/NAMES.md](docs/NAMES.md).

## Download and start

The [downloads branch](../../tree/downloads) has all apps in one ZIP for each kind of PC, and a setup for x64:

- **x64**: PCs with an Intel or AMD processor that has AVX2 (about 2015 and newer)
- **ARM64**: laptops with a Snapdragon processor (8cx, X Plus, X Elite and newer)

Unpack the ZIP into a folder of your choice, for example `C:\Cosmos Suite`, and start the program. Keep all files
of an app's folder together. Each folder has a `HOW TO USE.md`.

The programs aren't signed yet, so Windows may show a SmartScreen warning at the first start. Microsoft Defender has
also removed some earlier builds under the name `Trojan:Win32/Bearfoos.A!ml`. The ending `!ml` means that machine
learning guessed it. The removed files still matched our own builds exactly, so it's probably a false alarm, but
Microsoft hasn't confirmed that. Please leave Defender on. Check your download with the `SHA256SUMS.txt`
there, or you can build the programs yourself.

## Updates

Cosmos Update looks for new versions in the branch `updates` of this repository and installs what you choose. The
apps only accept updates signed with the suite's own key. How that works, and how to use a repository or server of
your own: [docs/UPDATES.md](docs/UPDATES.md).

## Build it yourself

On Linux, with Rust 1.97 or newer and [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) (UCRT) in `/opt/llvm-mingw`:

    rustup component add rust-src
    tools/build-all.sh x64            # every app for x64
    tools/build-all.sh arm64 files    # only Cosmos Files, for ARM64

The programs end up in `out/x64` and `out/arm64`. More, including the on-device AI engine, the setup and the
Android apps, is in [docs/BUILDING.md](docs/BUILDING.md).

## Licences

The suite is free software under the [GPL v3](LICENSE). What it uses from others keeps its own licence:
see [LICENSING.md](LICENSING.md).

Not affiliated with Samsung, Microsoft, Anthropic, Spotify, WhatsApp, Meta, Discord or Google. All product names
belong to their owners.
