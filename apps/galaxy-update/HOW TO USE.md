# Cosmos Update 1.3.9

Shows you **at a glance which apps need updates** and installs them: all Cosmos Suite apps from
**your own server** (updates.example.com), and, in a second section, other apps on the laptop
through winget. Nothing installs by itself: you press the button.

Folder on the laptop: `C:\Cosmos Suite\GalaxyUpdate\`
(`GalaxyUpdate.exe`, `GalaxyUpdate.com`, `libunwind.dll`). Data: `%LOCALAPPDATA%\GalaxyStudio\Update\`.

## Installing this version

1. Copy `GalaxyUpdate.exe` into the folder above as `GalaxyUpdate.new.exe`, and `GalaxyUpdate.com` and
   `libunwind.dll` over the old ones.
2. Close the Cosmos Update window. Rename `GalaxyUpdate.exe` to `GalaxyUpdate.exe.old` and
   `GalaxyUpdate.new.exe` to `GalaxyUpdate.exe`, then open it. (Windows allows the renaming while the
   background checker runs; the new checker starts at the next sign-in.)

From now on Cosmos Update updates itself from its own window, and you never need the `… update.bat`
files of the other apps again (see "Builds copied by hand" below).

## On the desktop PC (x64)

The same program, built for the Ryzen PC. `GalaxyStudioSetup.exe` installs it to
`%LOCALAPPDATA%\Programs\Cosmos Suite\GalaxyUpdate\` together with the other apps; the steps under
"Installing this version" are for the laptop. What's different there:

- It reads its own update list, `<channel>/manifest-x64.json`, so it only ever offers x64 builds.
  Until x64 builds are published, it has nothing to offer.
- It needs no SSH key and no login: it reads the server over HTTPS. If the server
  can't be reached under its public name from inside your home network, Cosmos Update looks for it there
  itself (see "How Cosmos Update reaches your server").
- Publishing stays on the laptop, which has the signing key. For a desktop build:
  `GalaxyUpdate --publish "<folder>" --app Video --version 1.4.0 --platform x64 --notes "..."`
  (add `--local-root <empty folder>` first for a dry run that doesn't touch the server).
- Copy only x64 builds in as `Galaxy<App>.new.exe`. Cosmos Update doesn't check whether a build copied
  in by hand is for this kind of processor.

## The window

Open `GalaxyUpdate.exe` (no arguments). It checks right away.

- **The top card** says "Everything is up to date" or "3 updates available", when it last checked
  and how it reached the server (home network, internet, or SSH).
  **Update all** (Ctrl+U) and **Check now** (F5) are here.
- **Cosmos Suite**: one row per app (Cosmos Video is called **Cosmos Studio** now; its files and its
  id `Video` stay the same) with its icon, the installed version → the new version, and a
  status:

  | Status | What it means | Button |
  |---|---|---|
  | Up to date (green) | nothing to do | – |
  | Up to date (newer than server) | what's installed is newer than what's published (a build you copied in by hand); it's never "updated" back | ⋯ → **Publish x.y.z to the server** copies the `--publish` command |
  | Update available (amber) | a newer version is on your server | **Update** |
  | Downloading xx % | – | – |
  | Downloaded – installs on restart | downloaded and checked; the app installs it the next time you close it | **Restart to update** (app open) / **Install** (closed) |
  | Ready to install (amber) | a `GalaxyXxx.new.exe` you copied into the app's folder | **Restart to install** / **Install** |
  | Not installed | the app isn't on this laptop (folded at the bottom) | **Install**, if it's on the server |
  | Signature check failed / Error (red) | see the red text under the row; nothing was installed | – |

  **What's new** under a row shows the release notes you wrote with `--notes`.
  The installed version is read from the exe itself (its version resource, or the signed release it
  matches, or the version the app reports to the updater), so builds you swapped in by hand show
  their real version right away, not the one from the app's last start.
- **Update** on an app that isn't open downloads and installs it at once. On an open app it only
  downloads; then **Restart to update** closes the app the normal way (like its close button: it can
  still ask you to save), installs, and opens it again. If it doesn't close within 10 seconds,
  Cosmos Update asks you before closing it by force. It never forces anything without asking; if you
  close the app yourself meanwhile, it goes on at once.
- **Cosmos Taskbar** is closed with its own `--quit` (it gives the Windows taskbar back meanwhile),
  updated and started again. If anything goes wrong, the Windows taskbar is restored
  (`--restore`) and the old Cosmos Taskbar starts again, exactly like "GalaxyTaskbar update.bat".
- **⋯ → Go back to previous version** appears when the version before the last update is still kept
  (`GalaxyXxx.exe.old`). It closes the app, puts the old version back, reopens it, and that newer
  version isn't offered again. (The server only signs the newest version of each app, so going back
  always uses the copy kept on the laptop; nothing unsigned is ever downloaded.)
- **⋯ → Show in folder** opens the app's folder (in Cosmos Files if it's installed).
- **Update all** downloads everything and installs what isn't open. Open apps then show
  **Restart to update**.

### Builds copied by hand ("Ready to install")
Copy a new build as `GalaxyMail.new.exe` (etc.) into the app's folder, as before. Cosmos Update shows
it as **Ready to install**; **Install** / **Restart to install** swaps it in with the same steps as above
and keeps the old exe for "Go back". If the file is byte-for-byte the signed release on your server,
the row says "matches the signed release". This also works for Cosmos Update itself
(`GalaxyUpdate.new.exe`) and for the taskbar (`GalaxyTaskbar.new.exe`).

### Other apps
Fold open **Other apps**. Cosmos Update asks winget (Windows' app installer) which apps have updates
(`winget upgrade --include-unknown`); on phone data it waits until you press **Check anyway**.
- **Update** on a row runs `winget upgrade --id <id> --exact --silent --accept-package-agreements
  --accept-source-agreements` for that one app; pressing it is your OK for that app. **Output** shows
  what winget printed and its exit code. Installers that need administrator rights show the normal
  Windows prompt.
- **Update all (n)** shows the list first and only runs after you confirm. It never includes
  Samsung's apps (Samsung Settings, Samsung Settings Runtime, Samsung Internet, Samsung Notes, Galaxy
  Buds, Samsung Account, Samsung Cloud, Samsung Pass, Knox, Color Engine: marked "Samsung · only one
  by one"), pinned apps, or Microsoft Store apps.
- Microsoft Store apps: **Check Microsoft Store** (or **Open Store** on their row) opens the Store's
  Downloads and updates page; Cosmos Update doesn't update Store apps itself.
- If winget isn't installed, the section says so and offers **Get App Installer**. If winget asks
  you once to accept its source terms, run `winget upgrade` in Terminal and answer Y.

### Check for updates in the background
Switch at the bottom (on by default). It adds `GalaxyUpdate.exe --tray` to your sign-in programs
(HKCU Run, "GalaxyStudio.Update"; switching it off removes it and stops the checker). The checker
has no window and uses no CPU while waiting. Every 6 hours, and shortly after you connect to a
network, it checks your server (winget only when plugged in and not on phone data), and shows **one**
Windows notification, "3 updates available", when something new turned up. Clicking it opens the
window. It never downloads or installs anything.

It writes `%LOCALAPPDATA%\GalaxyStudio\Update\status.json` (what was found), so Cosmos Taskbar can
show a badge later.

### Add Cosmos Suite apps to the Start menu
Second switch at the bottom (on by default). Cosmos Update keeps one entry per installed Cosmos app
in `Start menu → Cosmos Suite` (`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Cosmos Suite\`,
only for your account; entries in the older folder "Cosmos Studio"
move there), so Windows search and other launchers find them. It checks them on every update check and after every install: missing or broken entries are fixed, entries of apps you
removed go away. It only touches its own `Cosmos <App>.lnk` files there (Cosmos Tasks' keyboard
shortcut on its entry is kept). Switching it off removes those entries (and the folder, if empty).

### Private downloads
Your server can ask for an **access code** before it hands out update lists and files. Then only your
own devices can download. Cosmos Update and all Cosmos apps send the code by themselves.
- **On the laptop:** Settings → Private downloads → **Create code**, once. **Show code** shows it again.
- **On the desktop PC:** Settings → Private downloads → **Enter code**, once. It has 25 letters and
  digits; capital letters, dashes and spaces don't matter, and a typing mistake is noticed right away.
- Windows stores it encrypted for your Windows account (`%LOCALAPPDATA%\GalaxyStudio\access.dat`; the
  file is useless on another PC). The server only keeps a scrambled form. The code is sent only over
  connections whose certificate was fully checked, and it's never written to a log.
- Without a code everything keeps working until the server asks for one. Publishing uses your SSH key
  and doesn't need the code.

### Window
Cosmos Update reopens where you left it (size, position, monitor, maximized) and with "Other apps"
folded as you left it. `GalaxyUpdate.exe --reset-window` forgets the size and position.

## How Cosmos Update reaches your server

The window only **reads** from the server, and needs no SSH key for that. It always tries, in order:
1. at home, if the server's home network address is set (Server settings → At home): the web address
   below sent straight to that address (the real name, full certificate check), then the home
   address itself over https (only the certificate's name check skipped), then over http. If it
   doesn't answer at all (you're away), the other home ways are skipped;
2. from anywhere: `https://updates.example.com/galaxy-studio/`;
3. if nothing works: Windows' ssh with your key, as the command line does (only on the PC that publishes).

If all of that fails and the network is one Windows lists as **private**, Cosmos Update looks for your
server among the devices in the same network and remembers its address. Only a device with your
server's valid certificate counts. By itself it does this at most once a day; **Check now** does it
right away. `GalaxyUpdate --find-home` does only this step.

⋯ (top card) → **Connection details** shows each way tried in the last check, what happened and
how long it took (also in `Updates\update.log`, lines starting with `check:`).

Whatever way it comes, the update list must carry your Ed25519 signature and every file must match
its SHA-256 from that list; otherwise you see **Signature check failed** and nothing is installed.
Publishing stays on the command line.

## Publishing settings (only on the laptop, already done)

Checking for updates needs none of this. The private values for publishing are not part of Galaxy
Update: they exist only in `%LOCALAPPDATA%\GalaxyStudio\update.json` on the laptop. Don't publish or
share that file.

1. **The settings** are shared by all apps on the PC (any app's Updates → Server settings):
   `host` (server name), `lan_host` (its home network address, optional), `user` (login name), `port`,
   `key_file` (name of the key file in `.ssh`; only its location is handed to Windows' ssh, it's never
   read or copied), `folder` (the server folder, ending in `/galaxy-studio`) and `https_base` (web address).
   If one of them is missing, `--publish` and `--test` say that publishing isn't set up on this PC.
2. **Trust the server once.** Open Terminal and run `ssh -i %USERPROFILE%\.ssh\<key file> <user>@<server>`,
   answer **yes**, then type `exit`. (This covers the home address too.)
3. `GalaxyUpdate --test` should say "Connected to updates.example.com. The updates folder is there."
4. Your signing key is in `%LOCALAPPDATA%\GalaxyStudio\Publish\` (only your account can read
   `signing.key`; back it up, never share it). The apps trust its public half. On a new PC, bring this
   key over before you publish: without it, or with another key, Cosmos Update refuses to publish as
   soon as the server has updates, instead of making a new key that your PCs wouldn't accept.

## Command line (unchanged)

In Terminal, in this folder, type `GalaxyUpdate …` (PowerShell: `.\GalaxyUpdate …`). That runs
`GalaxyUpdate.com`, which waits and prints everything; `GalaxyUpdate.exe` itself is now the window
(given a command it still works, but the terminal doesn't wait for it).

- `GalaxyUpdate --publish "C:\path\to\GalaxyVideo-build" --app Video --version 1.0.1 --notes "Faster export"`
  uploads a build and signs the update list (`--channel beta`, `--force`, `--local-root <folder>` for
  a dry run; phone apps: `--publish GalaxyLink.apk --app Link --version 1.2.0 --package com.galaxystudio.link --version-code 12`).
  Only the new and the previous version of an app are kept on the server. Cosmos Suite only ever
  writes inside the server's `galaxy-studio` folder.
  From a folder it takes only the app's own files: `GalaxyXxx.exe` (and `.com`), the `.dll` files, the
  how-to, licence texts and a `GalaxyXxx-source` archive. Backups, `.old` and `.new.exe` files, scripts,
  logs and other folders stay on the laptop; it lists what it left out. With `--complete` it stops instead
  if the folder holds anything else. Two apps have subfolders that ship: Cosmos Write (`german`,
  `licences`) and Cosmos Taskbar (`identity`).
  Cosmos Taskbar also ships `GalaxyShellGuard.exe`, which Windows starts at sign-in while Cosmos Shell is
  on. From 0.3.28 on a taskbar isn't published without it. Going back to an older taskbar keeps it.
  Before anything is uploaded it looks for private details (login name, home address, key file name,
  Windows user name, access code, private keys), also inside programs and archives, and stops if it
  finds one. Your own extra words, such as names: one per line in
  `%LOCALAPPDATA%\GalaxyStudio\Publish\private-words.txt`.
- `GalaxyUpdate --check-all [--force]` the daily check Cosmos Taskbar runs (downloads, installs on restart).
- `GalaxyUpdate --rollback Video` goes back to the previous version from the command line.
- `GalaxyUpdate --test`, `GalaxyUpdate --find-web-folder`, `GalaxyUpdate --find-home`.
- `GalaxyUpdate --access-code status` (also `set`, `new`, `clear`, `server-line`; see `GalaxyUpdate --help`).
- Apps start `GalaxyUpdate.exe --apply …` themselves when they close with an update waiting.

## Automatic rollback
If a new version of an app doesn't open properly twice in a row, the previous version is put back
and that version isn't offered again.
If the PC goes off in the middle of an install, the old version is put back the next time Cosmos Update or
its background checker starts.

## If something goes wrong

| Message | What to do |
|---|---|
| Signature check failed | The list or a download on the server isn't signed with your key (or was changed). Nothing was installed. Publish again with `--publish`. |
| "The downloads are private" / "doesn't accept the access code" | Settings → Private downloads → Enter code. The laptop shows it. |
| Couldn't check for updates | No connection to the server at home or over the internet. Check Wi-Fi; try `GalaxyUpdate --test`. |
| "Cosmos Xxx is still open" | It didn't close within 10 s (maybe it's asking to save). Close it yourself, or choose Close by force. |
| "This PC doesn't trust … yet" | "Publishing settings", step 2. |
| winget missing / asks for terms | See "Other apps". |

Logs: `%LOCALAPPDATA%\GalaxyStudio\Updates\update.log`. Status for other apps:
`%LOCALAPPDATA%\GalaxyStudio\Update\status.json`. Performance log: start with `--perf`
(`%LOCALAPPDATA%\GalaxyStudio\Update\perf.jsonl`).
