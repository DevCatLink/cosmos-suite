# Cosmos Update 1.4.1

Shows you **at a glance which apps need updates** and installs them: all Cosmos Suite apps from
**GitHub** (the public repository `DevCatLink/cosmos-suite`), and, in a second section, other apps
through winget. It needs no sign-in and no key. Nothing installs by itself: you press the button.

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
- Copy only x64 builds in as `Galaxy<App>.new.exe`. Cosmos Update doesn't check whether a build copied
  in by hand is for this kind of processor.

## The window

Open `GalaxyUpdate.exe` (no arguments). It checks right away.

- **The top card** says "Everything is up to date" or "3 updates available", when it last checked
  and from where ("via GitHub").
  **Update all** (Ctrl+U) and **Check now** (F5) are here.
- **Cosmos Suite**: one row per app (Cosmos Video is called **Cosmos Studio** now; its files and its
  id `Video` stay the same) with its icon, the installed version → the new version, and a
  status:

  | Status | What it means | Button |
  |---|---|---|
  | Up to date (green) | nothing to do | – |
  | Up to date (newer than published) | what's installed is newer than what's published (a build you copied in by hand); it's never "updated" back | – |
  | Update available (amber) | a newer version is on GitHub | **Update** |
  | Downloading xx % | – | – |
  | Downloaded – installs on restart | downloaded and checked; the app installs it the next time you close it | **Restart to update** (app open) / **Install** (closed) |
  | Ready to install (amber) | a `GalaxyXxx.new.exe` you copied into the app's folder | **Restart to install** / **Install** |
  | Not installed | the app isn't on this laptop (folded at the bottom) | **Install**, if it's on GitHub |
  | Signature check failed / Error (red) | see the red text under the row; nothing was installed | – |

  **What's new** under a row shows the release notes.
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
  version isn't offered again. (The signed list only names the newest version of each app, so going back
  always uses the copy kept on the laptop; nothing unsigned is ever downloaded.)
- **⋯ → Show in folder** opens the app's folder (in Cosmos Files if it's installed).
- **Update all** downloads everything and installs what isn't open. Open apps then show
  **Restart to update**.

### Builds copied by hand ("Ready to install")
Copy a new build as `GalaxyMail.new.exe` (etc.) into the app's folder, as before. Cosmos Update shows
it as **Ready to install**; **Install** / **Restart to install** swaps it in with the same steps as above
and keeps the old exe for "Go back". If the file is byte-for-byte the published release,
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
network, it checks GitHub (winget only when plugged in and not on phone data), and shows **one**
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

### Window
Cosmos Update reopens where you left it (size, position, monitor, maximized) and with "Other apps"
folded as you left it. `GalaxyUpdate.exe --reset-window` forgets the size and position.

## Where updates come from

Cosmos Update reads the branch `updates` of the public repository `DevCatLink/cosmos-suite` on GitHub.
Other PCs of yours, your home server and access codes aren't needed for that. Whatever GitHub hands out, the
update list must carry your Ed25519 signature and every file must match its SHA-256 from that list; otherwise
you see **Signature check failed** and nothing is installed. GitHub needs up to five minutes to show a new version.

⋯ (top card) → **Connection details** shows the last check (also in `Updates\update.log`).

## Signing updates (only on the PC with the signing key)

New versions are built elsewhere and wait on GitHub until you sign them. Cosmos Update then shows the card
**For you to sign** with everything that changes and a check number. Compare the number with the one you were
given, press **Sign and copy**, and paste the copied line where you got the number. The line holds only
signatures; the key never leaves this PC. It is `signing.key` in `%LOCALAPPDATA%\GalaxyStudio\Publish\`:
back it up and never share it. Without it, nobody can publish updates that your PCs accept.

An update source of your own (another repository, or a web server with an access code) can be set in any app's
Updates → Server settings; see `docs/UPDATES.md` and `apps/galaxy-update/INTEGRATION.md` in the repository.

## Command line

In Terminal, in this folder, type `GalaxyUpdate …` (PowerShell: `.\GalaxyUpdate …`). That runs
`GalaxyUpdate.com`, which waits and prints everything; `GalaxyUpdate.exe` itself is now the window
(given a command it still works, but the terminal doesn't wait for it).

- `GalaxyUpdate --sign-updates` shows what waits on GitHub, `GalaxyUpdate --sign-updates <check number>` signs it.
- `GalaxyUpdate --prepare`, `--finish` and `--publish`: for building updates, see `docs/UPDATES.md` in the repository.
  A release takes only the app's own files, and stops if it finds private details in them. Going back to an older
  taskbar keeps `GalaxyShellGuard.exe`, which Windows starts at sign-in while Cosmos Shell is on.
- `GalaxyUpdate --check-all [--force]` the daily check Cosmos Taskbar runs (downloads, installs on restart).
- `GalaxyUpdate --rollback Video` goes back to the previous version from the command line.
- Apps start `GalaxyUpdate.exe --apply …` themselves when they close with an update waiting.

## Automatic rollback
If a new version of an app doesn't open properly twice in a row, the previous version is put back
and that version isn't offered again.
If the PC goes off in the middle of an install, the old version is put back the next time Cosmos Update or
its background checker starts.

## If something goes wrong

| Message | What to do |
|---|---|
| Signature check failed | The list or a download isn't signed with your key (or was changed). Nothing was installed. Try again in ten minutes; if it stays, the list has to be signed again. |
| "too many downloads in a short time" | GitHub limits downloads without sign-in. Wait a few minutes. |
| Couldn't check for updates | No connection to GitHub. Check Wi-Fi; ⋯ → **Connection details** shows what happened. |
| "Cosmos Xxx is still open" | It didn't close within 10 s (maybe it's asking to save). Close it yourself, or choose Close by force. |
| winget missing / asks for terms | See "Other apps". |

Logs: `%LOCALAPPDATA%\GalaxyStudio\Updates\update.log`. Status for other apps:
`%LOCALAPPDATA%\GalaxyStudio\Update\status.json`. Performance log: start with `--perf`
(`%LOCALAPPDATA%\GalaxyStudio\Update\perf.jsonl`).
