<div align="center">

<a href="https://devcatlink.github.io/cosmos-suite/"><img src="docs/pictures/banner.webp" alt="Cosmos Suite: 24 fast apps for Windows 11 that belong together" width="100%"></a>

**Files, photos, video, mail, even the taskbar: one look and one feel, written from scratch in Rust.**<br>
Free and open source, for x64 PCs and Snapdragon laptops.

**[Download](../../tree/downloads)** &nbsp;·&nbsp; **[Website](https://devcatlink.github.io/cosmos-suite/)** &nbsp;·&nbsp; [All 25 apps](#all-25-apps) &nbsp;·&nbsp; [Build it yourself](#build-it-yourself)

</div>

> [!IMPORTANT]
> This release is brand new. The x64 programs were only started in Wine so far, not yet on a real Windows PC, and the
> ARM64 programs haven't been started at all. Try it on a PC where a hiccup doesn't hurt.

## A look inside

<a href="docs/pictures/desktop.webp"><img src="docs/pictures/desktop.webp" alt="Cosmos Desktop widgets, the Cosmos Taskbar and its Control Center" width="100%"></a>

<table>
<tr><td width="50%" valign="top"><a href="docs/pictures/files.webp"><img src="docs/pictures/files.webp" alt="Cosmos Files"></a><br><b>Files</b>: tabs, two panes, previews, archives that open like folders</td><td width="50%" valign="top"><a href="docs/pictures/gallery.webp"><img src="docs/pictures/gallery.webp" alt="Cosmos Gallery"></a><br><b>Gallery</b>: every photo and video on the PC, sorted by day</td></tr>
<tr><td width="50%" valign="top"><a href="docs/pictures/studio.webp"><img src="docs/pictures/studio.webp" alt="Cosmos Studio"></a><br><b>Studio</b>: a video editor with titles, effects and transitions</td><td width="50%" valign="top"><a href="docs/pictures/motion.webp"><img src="docs/pictures/motion.webp" alt="Cosmos Motion"></a><br><b>Motion</b>: titles and graphics that move</td></tr>
<tr><td width="50%" valign="top"><a href="docs/pictures/photo.webp"><img src="docs/pictures/photo.webp" alt="Cosmos Photo"></a><br><b>Photo</b>: RAW developing, retouching and layers; the original stays untouched</td><td width="50%" valign="top"><a href="docs/pictures/tasks.webp"><img src="docs/pictures/tasks.webp" alt="Cosmos Tasks"></a><br><b>Tasks</b>: processes, performance and what slows the PC down</td></tr>
<tr><td width="50%" valign="top"><a href="docs/pictures/mail.webp"><img src="docs/pictures/mail.webp" alt="Cosmos Mail"></a><br><b>Mail</b>: Gmail, Outlook, GMX, iCloud and any IMAP account in one inbox</td><td width="50%" valign="top"><a href="docs/pictures/write.webp"><img src="docs/pictures/write.webp" alt="Cosmos Write"></a><br><b>Write</b>: spelling and grammar while you type, in English and German</td></tr>
</table>

<sub>The real apps, running in Wine with sample content. Fonts and icons differ a little from Windows. Taskbar, Desktop, Tasks and Photo needed small changes to run there, and the desktop picture is put together from their windows. Picture credits: rocket by SpaceX (CC0), deep field by NASA/ESA Hubble, cat and coffee from scikit-image (CC0).</sub>

## All 25 apps

### Files and media

| | App | What it does | Program |
|---|---|---|---|
| <img src="apps/icons/out/png/files/64.png" width="36" height="36" alt=""> | **Files** | File explorer with tabs, two panes, search and archives | `GalaxyFiles.exe` |
| <img src="apps/icons/out/png/gallery/64.png" width="36" height="36" alt=""> | **Gallery** | Photos and videos | `GalaxyGallery.exe` |
| <img src="apps/icons/out/png/photo/64.png" width="36" height="36" alt=""> | **Photo** | Photo editor with RAW support | `GalaxyPhoto.exe` |
| <img src="apps/icons/out/png/video/64.png" width="36" height="36" alt=""> | **Studio** | Video editor | `GalaxyVideo.exe` |
| <img src="apps/icons/out/png/motion/64.png" width="36" height="36" alt=""> | **Motion** | Motion graphics and titles | `GalaxyMotion.exe` |
| <img src="apps/icons/out/png/record/64.png" width="36" height="36" alt=""> | **Record** | Screen recording, screenshots, streaming | `GalaxyRecord.exe` |
| <img src="apps/music/assets/music.png" width="36" height="36" alt=""> | **Music** | Player for Spotify (unofficial, needs your own Spotify account) | `GalaxyMusic.exe` |
| <img src="apps/icons/out/png/play/64.png" width="36" height="36" alt=""> | **Play** | Game streaming from a Sunshine or GameStream PC | `GalaxyPlay.exe` |

### Writing, search and messages

| | App | What it does | Program |
|---|---|---|---|
| <img src="apps/icons/out/png/chat/64.png" width="36" height="36" alt=""> | **AI** | claude.ai in tabs (unofficial), plus a local AI that can use the PC for you and a writing helper, which both run on the PC itself | `GalaxyChat.exe` |
| <img src="apps/icons/svg/notes.svg" width="36" height="36" alt=""> | **Notes** | Documents and handwriting on one page: formatted text, tables, pens, Word files and PDFs (new; comes through Cosmos Update) | `GalaxyNotes.exe` |
| <img src="apps/icons/svg/trade.svg" width="36" height="36" alt=""> | **Trade** | Paper trading with real prices and play money, no real orders (new; comes through Cosmos Update) | `GalaxyTrade.exe` |
| <img src="apps/write/assets/write.svg" width="36" height="36" alt=""> | **Write** | Checks spelling and grammar while you type, English and German, on the PC | `GalaxyWrite.exe` |
| <img src="apps/icons/out/png/select/64.png" width="36" height="36" alt=""> | **Select** | Search anything you see on the screen | `GalaxySelect.exe` |
| <img src="apps/icons/out/png/index/64.png" width="36" height="36" alt=""> | **Index** | On-device search in photos and PDFs, works in the background | `GalaxyIndex.exe` |
| <img src="apps/icons/out/png/mail/64.png" width="36" height="36" alt=""> | **Mail** | Email for all your accounts | `GalaxyMail.exe` |
| <img src="apps/icons/out/png/messenger/64.png" width="36" height="36" alt=""> | **Messenger** | WhatsApp Web in its own window (unofficial) | `GalaxyMessenger.exe` |
| <img src="apps/lounge/assets/lounge.png" width="36" height="36" alt=""> | **Lounge** | Discord's web app in its own window (unofficial) | `GalaxyLounge.exe` |

### Phone and tablet

| | App | What it does | Program |
|---|---|---|---|
| <img src="apps/icons/out/png/share/64.png" width="36" height="36" alt=""> | **Share** | Quick Share, and your phone's files, notifications and calls | `GalaxyShare.exe` |
| <img src="apps/icons/out/png/display/64.png" width="36" height="36" alt=""> | **Display** | A tablet as an extra screen | `GalaxyDisplay.exe` |

### Windows itself

| | App | What it does | Program |
|---|---|---|---|
| <img src="apps/icons/out/png/taskbar/64.png" width="36" height="36" alt=""> | **Taskbar** | Taskbar, Control Center, notifications, launcher; can also replace Explorer as the shell | `GalaxyTaskbar.exe` |
| <img src="apps/icons/out/png/desktop/64.png" width="36" height="36" alt=""> | **Desktop** | Widgets and wallpaper | `GalaxyDesktop.exe` |
| <img src="apps/icons/out/png/settings/64.png" width="36" height="36" alt=""> | **Settings** | Windows and Cosmos settings in one place | `GalaxySettings.exe` |
| <img src="apps/icons/out/png/tasks/64.png" width="36" height="36" alt=""> | **Tasks** | Task manager | `GalaxyTasks.exe` |
| <img src="apps/move/assets/move.svg" width="36" height="36" alt=""> | **Move** | Moves files, settings and programs to a new laptop | `GalaxyMove.exe` |
| <img src="apps/icons/out/png/update/64.png" width="36" height="36" alt=""> | **Update** | Installs new versions of all apps from this repository | `GalaxyUpdate.exe` |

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
