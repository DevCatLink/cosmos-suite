# Cosmos Settings — how to use

Cosmos Settings is the settings and tuning app of Cosmos Suite, made for your Galaxy Book
(Windows 11 on ARM). It runs as a normal app. It only asks for administrator
rights for a single change at a time, and Windows always shows its own permission prompt first.

## Install

Copy the `GalaxySettings` folder (GalaxySettings.exe + libunwind.dll) to
`C:\Cosmos Suite\GalaxySettings\`, next to the other Cosmos apps, and start
GalaxySettings.exe.

## The golden rule: everything can be undone

* Before anything is changed, the old value is written to
  `%LOCALAPPDATA%\GalaxyStudio\Settings\undo.json`.
* Every changed setting shows an **Undo** chip next to it, and the message after a change has **Undo**.
* The **Change history** page has **Undo last change**, lists every change (newest first) with
  **Undo**, plus **Restore all defaults I changed**, which puts everything back (admin items need one
  Windows prompt).
* Changes to other Cosmos apps' settings (Taskbar, Desktop, Index) are recorded the same way.
* If you change the same setting several times, Undo always goes back to the value from *before the
  first change*.
* "Restore all" puts back everything it can. What Windows refuses stays in the list, so you can try
  again; something that is gone (an uninstalled program's startup entry) no longer blocks the rest.
* If the history file can't be read, Cosmos Settings says so at the start, keeps it next to the new one as
  `undo.damaged1.json` and begins an empty history.
* Three things to know: a wallpaper **slideshow** or **Windows Spotlight** comes back as the picture that
  was showing, not as a slideshow. An app's volume can only be put back while the app plays sound. The
  "Remember window size and position" switch isn't in the history; flip it back yourself.
* Things that can't be undone are labelled as such and always ask first, naming the item: deleting
  cache/temp files, emptying the Recycle Bin, "End task", clearing Cosmos Taskbar's search history,
  forgetting a Wi-Fi network, removing a Bluetooth device and uninstalling a desktop program.

## The shield icon (admin)

A shield on a button means the change affects the whole PC (power plan, all-users startup items,
services, scheduled tasks, Defender, machine policies). Cosmos Settings explains the change, then
Windows asks for permission. Only that one change runs elevated, then the helper closes.
If you click **No** in the Windows prompt, nothing is changed.

Never touched, on purpose: Defender real-time/cloud/tamper protection, firewall, UAC, SmartScreen,
Windows Update, boot settings (BCD), system files, explorer.exe (it is never killed; the optional
"Restart Explorer" uses Windows' Restart Manager), and anything the Fn keys, touch, pen, audio,
Wi-Fi/Bluetooth, Windows Hello or the Cosmos apps need.

## Search

Type in the search box at the top left, in English or German: "Helligkeit", "brightness",
"Lautstärke", "Akku", "Hintergrund", "Taskleiste Position", "Bluetooth", "Standort", "startup",
"defender"… Tap a result: the page (or sub-page) opens and exactly that setting is outlined in blue.

## Layout

Like One UI's Settings app: the sidebar lists every page in three groups, each with a monochrome
icon (blue on the page you're on) and its full name:
* **Cosmos Suite**: Cosmos Suite, Cosmos Taskbar, Cosmos Desktop
* **Windows**: Network & internet, Bluetooth & devices, Display, Sound, Personalization,
  Power & battery, Apps, Accounts, Time & language, Notifications, Privacy, Windows Security,
  Windows Update, System
* **Tune-up**: Performance, Process diet, Startup & background, Storage, Galaxy Book, Change history
  (the number on Change history is how many changes you can undo)

Rows with **›** open a sub-page; **‹** at the top goes back. When the window is narrow, the names
sit under the icons. After a change, the message at the bottom has an **Undo** button.

**Process diet** starts with **Make it faster**: one tap applies the recommended Light set (you get
one confirmation first). **Review changes** shows the full checklist; **More options** has Strong,
Max and Explorer lite.

## Pages

### Cosmos Suite
Every Cosmos app (Studio, Gallery, Photo, Motion, Files, AI, Messenger, Select, Share, Mail, Record,
Display, Play, Write, Index, Tasks, Desktop, Taskbar, Update, Settings): installed or not, version and **Open**. The **⋯**
button of a row has **Set as default** (for Studio, Gallery, Photo, Motion, Files and Mail; then confirm in
Windows' Default apps page), **Start with
Windows** (Taskbar, Desktop, Select, AI, Messenger, Share, Mail, Record, Write, Index) and the matching Undo.
*Remember window size and position* (every Cosmos app). **App settings**: Cosmos Taskbar › and Galaxy
Desktop › (their pages here), **Open settings** for Cosmos Record and Cosmos Select (their own settings
windows), Cosmos Share. **Cosmos Update**: the result of the last check (updates available, when,
errors), **Open** (the Cosmos Update window, Check now and Update all live there) and **Check for
updates in the background**. **Cosmos Messenger**: keep running when closed, message
notifications, chat zoom. **Cosmos Index**: search engine (automatic, processor, graphics, NPU/DSP),
text in photos, PDF summaries, text documents, downloads on phone data, the **Folders** it searches
(add/remove) and **Index now** for just those folders. **Index all drives now** covers the photos and
documents on every built-in drive, however many there are (Windows and program folders are left out).
If the AI models are missing it offers their download first and shows its size; on phone data it asks
before downloading. You see the progress here and can **Pause**, **Resume** or **Stop**; a paused run
stays paused after a restart, and what is indexed already stays searchable. Keep Cosmos Settings open
while the models download (a stopped download continues where it was). Needs Cosmos Index 0.5.0.
Then the shared **Cosmos Suite look** and **Updates** (server settings,
channel, roll back).

### Cosmos Taskbar
Everything in Cosmos Taskbar's settings, in one place (it's the same settings file the taskbar uses):
position, size, style, hide when not in use, start with Windows, Cosmos Taskbar on/off, hiding the
Windows taskbar and **Restore Windows taskbar**; **Search** (search box, what the search button opens,
Left Alt+Space, search history, **Clear search history**); **Buttons** (Cosmos Select and keyboard
buttons, Right Ctrl, the ^ button, **Battery** as icon or number, percentage in the battery icon, phone battery); **Now Bar** (position, Spotify
Client ID; connecting Spotify itself starts in the taskbar's own settings, because it signs in through
Spotify's page); **Control Center** (one panel, Ctrl+Alt+A, show all toggles, **Tiles ›**: reorder with
the arrows, show/hide each tile, Reset); **Notifications** (Cosmos notification panel, replace
Windows' notifications); **Built into the taskbar** (Select, Quick Share, Record, Safe mode); **Look** (blur, **Glass
(advanced) ›**: blur methods and tint); **Pinned apps ›** (reorder, Unpin, Import Windows taskbar pins).
Cosmos Taskbar (0.3.2 and later) takes changes made here over right away. Its own menu has
"More in Cosmos Settings", which opens this page.

### Cosmos Desktop
Cosmos Desktop on/off, start with Windows, **Edit widgets on the desktop**, Restore Windows desktop;
**Widgets** (remove, **+ Add**: the new widget lands on the first free cells); **Desktop icons**
(replace desktop icons, auto arrange, sort, icon size, edit button); **Grid** (density, show grid
while editing); **Weather** (place, °C/°F, use Windows location); **Desktop wallpaper** (Windows,
One UI gradient or video, pause on battery). Cosmos Desktop 0.2.3 applies changes right away.

### Network & internet
Wi-Fi switch, airplane mode (link: no documented switch), the **connection** in use (and whether it's
metered), **Mobile hotspot** on/off (when your connection can be shared), the proxy (shown; change it
in Windows Settings), **Known networks** with **Forget** (asks first and names the network; its saved
password is gone afterwards, so this one can't be undone), data usage and advanced settings links.
The row "Wi-Fi details in Cosmos Taskbar" jumps to the location switch the taskbar needs.

### Bluetooth & devices
Bluetooth switch, Add a device, **Paired devices** with **Remove** (asks first, can't be undone: pair it
again to use it), **Mouse** (pointer speed, **Cosmos pointers**, primary button, lines to scroll), **Keyboard** (repeat delay
and rate), and links for the touchpad (Windows has no documented API for it), typing, pen and printers.

### Display
Brightness, **Adaptive brightness** (if the screen has a light sensor), night light (link: Windows has
no documented switch), **Resolution**, **Refresh rate** and **Orientation**: a change is shown for 15
seconds with **Keep changes** / **Revert**, and goes back by itself if you don't answer (also when
Cosmos Settings closes). Scale and HDR open Windows Settings. With more than one screen (or Galaxy
Display installed): every screen with its mode, **Open Cosmos Display**, Arrange screens.

### Sound
Speakers/headphones and microphones (the one in use is marked; change it in Windows' Sound page,
because Windows has no documented way for apps to switch it), **Volume** and **Mute**, **Microphone
volume** and mute, the **Volume mixer** with a slider for every app that's playing, and links to the
sound scheme and Windows' mixer. The levels follow the keyboard keys while the page is open.

**Galaxy Buds** (only the Galaxy Buds3 Pro, and only while they are connected to this PC): a card at the
top of the page with the battery of both earbuds and the case, **Noise control** (Off, Ambient,
Adaptive, ANC), **Noise cancelling level**, **Ambient sound volume**, **Equalizer**, **Voice detect** and
when it ends, **Siren detect**, **Noise control with one earbud**, **Pause when an earbud is taken out** and
**Find my Buds**.
* The settings are stored in the Buds, so they also apply on your phone.
* Every change has Undo. The Buds must be connected to this PC for it.
* A change only counts when the Buds confirm it. If they refuse, the old value stays and a message says so.
* Find my Buds is loud. It only starts while neither earbud is in your ear, and stops when you put one
  in, leave the page or close the window.
* Only one app per PC can open the Buds' settings. If the card says they can't be opened, close
  Samsung's Galaxy Buds app. Cosmos Settings lets go of them a few seconds after you leave the page.
* The taskbar's Sound panel (Cosmos Taskbar 0.3.22 or newer) goes first: while it is open, the card here waits
  and comes back when you close the panel.
* Your own equalizer curve, touch controls, 360 Audio, the fit test and Buds updates stay in Samsung's app.

### Personalization
**Dark mode** (Windows) and **Apps use dark mode**, accent colour (shown; picked in Windows
Settings), accent from wallpaper, accent on Start/taskbar and title bars, **Transparency effects**,
**Wallpaper**: **From Cosmos Gallery** opens the Cosmos photo picker (your Gallery photos, albums
and cameras), **Browse…** the Windows file dialog, and **Fit** (Fill, Fit, Stretch, Tile, Centre,
Span). Lock screen, themes, fonts and Start open Windows Settings.

### Power & battery
**Power mode** (Best power efficiency / Balanced / Best performance), battery health and drain,
**Protect battery** (Samsung's charging limit stays in Samsung Settings; Cosmos Settings never touches
it), **Energy saver** (always on battery, or the % it turns on at, and battery use per app),
**Screen and sleep** (screen off, sleep, hibernate — on battery and plugged in) and **Lid and power
button**. These apply at once, like Windows Settings; only if Windows refuses one does it ask for
administrator permission.

### Apps
Every installed app (Store apps for your account and desktop programs) with publisher, version and
size, a search box, and **Uninstall** (always asks first, naming the app). Store apps are removed for
your account, and Undo puts them back (or opens their Store page). For desktop programs Galaxy
Settings starts the program's own uninstaller, which shows its own steps; that can't be undone here.
Plus Startup apps (opens Startup & background), Default apps, Optional features.

### Accounts
Your name and account, and links for your info, **sign-in options** (Cosmos Settings never asks for
or stores a password or PIN), email & accounts, Windows backup, family, other users.

### Time & language
**Time zone** (no admin needed), **Set time zone automatically** and **Set time automatically**
(settings for the whole PC: one Windows permission prompt each, Undo puts them back), **24-hour
clock**, **Short date**, **First day of the week**, your languages and keyboards (add them in Windows
Settings), typing.

### Notifications
The main **Notifications** switch, Do not disturb and Focus (links: Windows has no documented switch),
Cosmos Taskbar's notification panel options, and a switch for **every app** that shows notifications.
While Cosmos Taskbar runs with **Replace Windows' notifications** on, it manages the main switch itself.

### Windows Update
Status (and whether a restart is waiting) with **Open Windows Update**, and **Active hours** (from/to,
or "Adjust automatically"; one Windows permission prompt, Undo puts the old hours back). Galaxy
Settings never pauses or turns off updates.

### System
Storage at a glance (Open Storage, Storage Sense), **Clipboard history** (Win+V), **About** (device
name, model, Windows, processor, memory, serial number) and **Rename this PC** (asks first, needs
permission, applies after a restart; Undo renames it back).

### Privacy
**Location**: "Let apps access your location" and **"Let desktop apps access your location"** — Galaxy
Taskbar needs the second one to show Wi-Fi names and signal strength, Cosmos Desktop's weather to use
Windows location. "Location services" for the whole PC is shown and opens Windows Settings.
**Camera and microphone** for Store apps and for desktop apps. Then the Windows privacy switches and
the diagnostic data level, as before.

### Performance
* **Live**: one line per core (load bar, %, GHz), the performance cores in the left
  column and the efficiency cores in the right one (8 and 4 on the
  Galaxy Book4 Edge, 4 and 4 on the Galaxy Book S; a processor with one kind of core fills both columns), then CPU, memory, GPU and battery
  watts on the same grid. It only measures while the page is open and the window isn't minimised
  (once per second; the process list is not sampled for this page).
* **Power mode** moved to Power & battery (a row here jumps there).
* **Processor tuning** (shield): minimum/maximum processor state, big-core cap, boost mode, energy
  preference, core parking, and where long and short threads go (big or little cores).
  "Prefer performance cores" works like your BigCores-ON script; "Cool and quiet" prefers the
  efficiency cores. The presets only fill in the values; tap **Apply** to change them (one prompt).
  On a processor with one kind of core, "Prefer performance cores" and every value about big and little
  cores are hidden, and "Cool and quiet" only sets a gentler boost and more power saving.
  Values are separate for "Plugged in" and "On battery". Your BigCores-UNDO script is still valid, but
  Cosmos Settings' own Undo is the easier way back.
* **Visual effects**: animations, fades, shadows, transparency, menu delay. **Make it snappy**
  turns animations off but keeps shadows and transparency.

### Process diet
* **Right now**: processes, services, RAM in use and explorer.exe memory, plus a **Before** and
  **After** measurement (process count, RAM, idle CPU over 5 s, boot time if Windows lets us read it).
  Measurements are also written to `perf.jsonl`.
* **Presets**: Light, Strong, Max and Explorer lite. Choosing one only *shows* a checklist — each line
  says what it changes and the trade-off. Untick anything you want to keep. "Locked" lines can't be
  chosen (and say why), "Already done" lines are skipped.
  * Light: startup apps, Store apps' background permission, Widgets/Copilot buttons, Recall/Copilot
    policy, Game Bar, tips and suggestions, Edge background mode.
  * Strong: + optional Windows services set to Manual/Disabled (admin) and preinstalled Store apps
    (removed for your account only; Undo puts them back or opens their Store page).
  * Max: + telemetry scheduled tasks (admin), printing (only if you tick it), Cosmos Taskbar at sign-in.
  * Explorer lite: stop recent-file tracking, hide Home/Gallery/OneDrive in the navigation pane (only
    when Cosmos Files is installed), no Bing results in search, no cloud tips in Start, remove taskbar
    buttons, one Explorer process, no folder type sniffing, optional thumbnail cleanup and fewer animations.
    **Restart Explorer** applies it right away.
* **Create a restore point first** is ticked by default (one Windows prompt). If the restore point
  fails, nothing else is applied.
* **Running now**: every process in plain words, grouped Essential (lock, never touched), Optional, Bloat.
* **Restore everything** goes to the Changes page.

### Startup & background
Startup apps with the same on/off switch as Task Manager (all-users items have a shield), Store apps'
background permission, and the heaviest processes with **End task** (asks first; system-critical
processes, Explorer and Cosmos Settings itself are locked).

### Storage
Drive usage (C: and the microSD card), **Scan** for the biggest folders (tap a folder to go deeper,
**Open** shows it in Cosmos Files), and **Cleanup**: temp files older than a day, Explorer's thumbnail
cache, Cosmos app caches and the Recycle Bin. Tap **Review files** to see every file before **Delete**.
Delivery Optimization files are cleaned in Windows' own Temporary files page (link).

### Windows Security
Defender status (real-time protection, signature age, last scans, threats), **Quick scan**,
**Full scan**, **Update signatures**, and "Make scans cheaper": low CPU priority, 20 % average CPU,
scan only when idle, a daily quick scan at 03:00, signatures before scanning, optionally skip
catch-up scans. **Use the efficient set** fills these in; **Apply** changes them (one prompt).
Optional exclusions only for the Cosmos apps' own caches (Video cache, Gallery thumbnails).
If Tamper Protection blocks a change, change it in Windows Security.

### Galaxy Book
Model, processor, memory, graphics, Windows build, uptime, firmware and battery health, plus the
**Fn keys** check: whether the parts the Fn keys need are running (audio, HID, radio management,
WMI/brightness, Samsung platform services, Samsung Settings). The list of single Fn shortcuts is only
shown on the Galaxy Book S; the Galaxy Book4 Edge's keys haven't been checked yet. Fn lock lives in Samsung
Settings (button).

## Opening a page directly

`GalaxySettings.exe --page <name>` opens one page: `apps`, `taskbar`, `desktop`, `network`,
`bluetooth`, `display`, `sound`, `personalization`, `battery` (or `power`), `winapps`, `accounts`,
`time`, `notifications`, `privacy`, `security`, `winupdate`, `system`, `performance`, `diet`, `background`, `storage`, `galaxybook`, `changes`.
(Cosmos Tasks uses `--page diet`.)
With `--card "<card>"` and `--row "<row>"` (and `--sub` for a sub-page), in the words of the page, it also
scrolls to that setting and outlines it. The Start menu's search uses this. If a Settings window is
already open, that window shows the page and comes to the front.

## Task Manager safety check

If Cosmos Tasks has taken over Ctrl+Shift+Esc but has failed to start 3 times, Cosmos Settings asks
it to hand Task Manager back to Windows when Cosmos Settings starts. If Cosmos Tasks was deleted,
Cosmos Settings offers to remove that switch itself (one Windows prompt), or puts back the
replacement that was there before.

## Performance test mode

Start with `GalaxySettings.exe --perf` (or set `GALAXY_PERF=1`). Each second one line is added to
`%LOCALAPPDATA%\GalaxyStudio\Settings\perf.jsonl` with start-up time, frame times, memory, CPU and
page-open / preset-check timings.

## Undo everything by hand (if the app can't start)

`undo.json` lists every change with its previous value. Per-user values are under HKEY_CURRENT_USER
at the shown key; admin entries name the power setting, service, task or policy and its old value.
Store apps removed by the Process diet can be reinstalled from the Microsoft Store.

## What's new in 0.2.0 (polish pass)
* One UI 9 colours everywhere: #000 window, #171717 cards, #2E2E2E dividers, system blue #3E91FF for
  switches, selection, primary buttons and progress; 56 px rows, 20 px list-group corners, content
  column capped at 760 px and centred, 28 px page titles, thin scroll bars.
* Performance → Live: cores as aligned one-line rows (no more wrapped "CPU 4 · 2.8 GHz" labels),
  thicker bars, the stats row on the same grid.
* The "Changes" badge grows with the number (129 fits) and sits right-aligned in the sidebar.
* Live readings stop when the window is minimised; background threads now actually wake the window
  (the Live card updates every second without moving the mouse).
* Battery page reads only the battery (no CPU/GPU counters).
* Cosmos Update built in: an "Update ready" chip appears under the title when an update is downloaded.

## What's new in 0.2.1 (new icon)
- New One UI 9-style app icon: a blue-grey squircle with a white gear, in the colour of Samsung's Settings app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## What's new in 0.2.2
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. It also reopens on the page you had open (unless it's started with `--page`). Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.
- Cosmos Suite page: new switch *Remember window size and position* (for every Cosmos app).

## Live changes (how the Cosmos apps hear about a change)
When Cosmos Settings changes another Cosmos app's settings it writes only the changed keys (anything
else in the file stays as it is) and then tells every Cosmos app "settings changed". Cosmos Desktop
0.2.3 and Cosmos Taskbar 0.3.2 apply it immediately (a few taskbar options, such as running Select,
Share or Record built in, still take effect after the taskbar restarts).
Cosmos Index reads its settings before every indexing pass. Cosmos Settings itself re-reads those files
whenever a page opens or its window comes to the front, so changes made in the apps show up here.

## What's new in 0.3.0
* **One place for settings**: new pages **Cosmos Taskbar** (every taskbar option, Control Center
  tiles, pins, glass), **Cosmos Desktop**, **Sound** (volume, mute, microphone, per-app mixer),
  **Personalization** (dark mode, accent options, transparency, wallpaper with the Cosmos Gallery
  picker), **Network & internet**, **Bluetooth & devices**; **Display** gained adaptive brightness,
  resolution, refresh rate, orientation (15-second "Keep changes?") and all screens; **Power &
  battery** gained the power mode, energy saver "always on battery" and applies times at once;
  **Privacy** gained location (incl. desktop apps, which Cosmos Taskbar's Wi-Fi details need),
  camera and microphone; **Cosmos Suite** gained Cosmos Update and Cosmos Index cards and links to
  each app's own settings.
* Sidebar in three groups (Cosmos Suite, Windows, Tune-up); rows with › open sub-pages.
* **Search** understands German and English ("Helligkeit", "Lautstärke", "Akku", "Hintergrund",
  "Taskleiste"…) and outlines the exact row.
* **Undo** in the message after every change; **Undo last change** on Change history.

## What's new in 0.4.0
* New pages: **Apps** (installed apps, search, uninstall), **Accounts**, **Time & language** (time zone,
  automatic time, 24-hour clock, date formats, languages, keyboards), **Notifications** (per app),
  **Windows Update** (status, active hours), **System** (storage, clipboard history, about, rename PC).
* **Network & internet**: connection, mobile hotspot, proxy, known networks with Forget.
* **Bluetooth & devices**: paired devices with Remove, mouse and keyboard settings.
* Search knows all of them too ("Zeitzone", "Zwischenablage", "Maus", "deinstallieren", "nicht stören"…).

## What's new in 0.4.18

- Knows the new app Cosmos Notes.

## What's new in 0.4.17

- **Cosmos pointers** (Bluetooth & devices, Mouse): black, rounded mouse pointers with a white edge, for Windows and all
  apps. The switch is off until you turn it on. Turning it off brings back the pointers you had before.

## What's new in 0.4.16

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- Opens faster from the second start on.

## What's new in 0.4.15
* Fixed: choosing another power mode (or undoing it) closed Cosmos Settings on ARM laptops.
* The power mode shows your own choice even while energy saver is on, and Undo goes back to that choice.

## What's new in 0.4.14
* **Set as default** for Cosmos Files: .zip and .rar files. (Folders have their own switch in Cosmos Files.)
* Cosmos Gallery 0.2.13 or newer can also be the default for .jpe, .jfif, .heif, .avif, .webm, .3gp, .mts and
  .m2ts. If it is already registered, **Default apps…** adds them.
* Cosmos Mail is no longer offered for .eml files, because it can't show one yet. It stays available for
  e-mail links.

## What's new in 0.4.13
* Performance: the speed of each core is right on the Galaxy Book4 Edge (it was shown too low).

## What's new in 0.4.12
* Made for the Galaxy Book4 Edge too: the Performance page groups its 8 fast and 4 slow cores as Windows
  reports them, hides tuning for two kinds of cores on PCs with only one kind, and the Galaxy Book page no
  longer names parts of the old laptop. The Galaxy Book S keeps everything it had.
* The Fn shortcut list is only shown on the Galaxy Book S for now.
* Cosmos Chat is called Cosmos AI. Newest updater (1.3.7).

## What's new in 0.4.11
* **Sound** page: Ambient sound volume was missing with the Buds' current firmware. It has five steps there.

## What's new in 0.4.10
* **Sound** page: the Galaxy Buds card makes room while the taskbar's Sound panel controls the Buds.

## What's new in 0.4.9
* **Sound** page: controls for the Galaxy Buds3 Pro while they are connected (see "Sound" above). The
  search finds them too ("ANC", "Equalizer", "Find my Buds").

## What's new in 0.4.8
* **Cosmos Taskbar › Buttons**: **Battery** can be an icon or only a number (needs Cosmos Taskbar 0.3.20).
  "Battery percentage" is now called **Percentage in the battery icon**, like in the taskbar's own settings.

## What's new in 0.4.7
* The Start menu's search (Cosmos Taskbar 0.3.19) can open Cosmos Settings at the exact setting you picked.
* When another app opens a page of Cosmos Settings and it is already open, that window is used. Before, a
  second window opened.
* A setting picked in the search is also outlined when its page needs a moment to load.

## What's new in 0.4.6
* **Cosmos Desktop**: the new **Weather and clock** widget can be added and removed (needs Cosmos Desktop 0.4).

## What's new in 0.4.5
* **From Cosmos Gallery** (wallpaper): the folder list no longer pushes the photos out of the window, and
  photos that are only in OneDrive are no longer downloaded just to show their thumbnail.
* The window draws itself again after a graphics driver update or restart. It could stay blank before.
* Newer shared code for updates and for remembering the window's size and place.

## What's new in 0.4.4
A round of bug fixes, mostly for Undo. Nothing looks or works differently otherwise.
* With "Create a restore point first", one change that Windows refused also removed the Undo of all the
  changes that did work. Now each change keeps its own Undo.
* A damaged history file no longer empties the history without a word (see "The golden rule").
* Cancelling the Windows prompt for a setting you had changed before no longer loses its first value.
* **Restore all** no longer stops when one item is gone or refused.
* Undo now puts back the exact old value in more cases: special registry values, "scroll one screen at a
  time", long menu delays and sleep times, the 0 % Defender limit, "no wallpaper", and active hours that
  were never set.
* Power plan values go back into the plan they were changed in, even if another plan is active now.
* Quick changes one after the other always finish in order, and two open windows share one history.
* A settings file that is busy for a moment is never overwritten.
* **Keep changes?** (screen resolution) also goes back by itself while the window is minimized.
* The exe shows its version in Windows' Properties, and the app list shows versions as 0.4.4.

## What's new in 0.4.19
- **Cosmos Music**, **Cosmos Lounge**, **Cosmos Camera** and **Cosmos Trade** are in the app list, with their version. Lounge can be set to start with Windows there.

## What's new in 0.4.3
- **Cosmos Suite › Cosmos Index**: **Index all drives now**, with progress, pause and resume, and the
  download of the AI models when they are missing. Needs Cosmos Index 0.5.0 or newer.
- "Index now" for the chosen folders is called **Index the folders above now**.
- **Cosmos Write** is in the app list.
- **Display** used the processor all the time on PCs whose screen brightness Windows can't change. Fixed;
  the page now says so instead.
- New names: the video editor is shown as **Cosmos Studio** (it was Cosmos Video), and all apps together
  are **Cosmos Suite**, so this app's "Cosmos Studio" page is now "Cosmos Suite". Folders and files keep
  their names.
- Checking for updates works on every PC, without the laptop's server key.

## What's new in 0.4.2
* **Cosmos Messenger** is in the app list, with a card for its options.
* Cosmos Desktop's **Search** widget can be added and removed (needs Cosmos Desktop 0.3).
* Choices such as °C / °F and Left / Center are in the right order. They were shown back to front.
* The window no longer redraws all the time while nothing is happening.
* On a PC without a battery, the battery, energy saver and lid settings and the "On battery" values are
  hidden. On an x64 PC, so are the Snapdragon search engines and "Prefer performance cores".
* Notifications: "Hide Windows' own notification center" is now **Replace Windows' notifications**.
