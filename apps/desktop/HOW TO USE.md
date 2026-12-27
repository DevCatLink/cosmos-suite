# Cosmos Desktop — how to use

Cosmos Desktop puts One UI widgets on your Windows desktop: clock, weather, both in one, battery (laptop + phone), now playing, system monitor, notes, photo frame, quick toggles, Cosmos apps, mail, calendar and recent files. If you want, it can also replace the desktop icons with its own grid and show One UI wallpapers.

It never deletes or patches anything in Windows. Quitting it (or "Restore Windows desktop") puts everything back.

## Start it

1. Keep `GalaxyDesktop.exe` and `libunwind.dll` together in `C:\Cosmos Suite\GalaxyDesktop\`.
2. Double-click `GalaxyDesktop.exe`. The first time, a clock, weather, battery and quick-toggles widget appear on the right of the screen. Explorer's icons stay on the left.
3. If you start it again while it runs, its Settings window opens.

## Widgets

- **Edit mode:** tap the round **pencil** button at the bottom right of the screen. You can also right-click a widget and choose **Edit widgets**. With your own icons switched on, a long press on empty desktop works too.
  - The desktop is a grid of cells, like a One UI home screen. Drag a card: a blue outline shows the cells where it will land, and it glides into place when you let go. Widgets in the way step aside to the nearest free cells; if there is no room, the outline turns red and the card shakes back.
  - Drag the blue **↘** handle to resize it in whole cells.
  - Settings → Desktop icons → **Grid density** (Comfortable or Compact) and **Show grid while editing**.
  - The red **−** removes a widget. The **⚙** opens its options.
  - **+ Widgets** opens the gallery. Each preview is live; tap one to add it.
  - **Done**, Esc or a tap on empty space ends edit mode.
- **Right-click a widget** (or long-press it on the touchscreen) for the Cosmos menu: Edit widgets, Widget options, Next photo, Refresh weather and Remove. Use the arrow keys, Enter and Esc in it too.
- With Explorer's icons (own icons off), right-clicking empty desktop still shows Explorer's own menu. Windows doesn't let other apps restyle it; turn on your own icons to get the Cosmos menu there too.
- **Weather:** in Settings → Weather, type your city (for example "Berlin"), press Search and pick the right place. Only that place is sent to Open-Meteo.com. The forecast refreshes every 30 minutes. On a metered connection (your phone's hotspot) it refreshes only every 2 hours and shows "Using phone data". It never refreshes while battery saver is on. Tap the widget to refresh it now.
- **Weather and clock** looks like the widget on a Galaxy phone's home screen: temperature, place, weather symbol, date and time in white straight on the wallpaper, without a card. Its sentence says whether today is colder or warmer than yesterday, or that rain, snow or thunderstorms are expected. With German regional settings in Windows, the date and the sentence are German. It uses the same place as the Weather widget. Tap the weather to refresh it.
- **Battery** hides on a PC without a battery until Cosmos Share runs; then it shows your phone. On the laptop it shows the Galaxy Book and, while Cosmos Share is connected to your phone, the phone too.
- **Phone** and **Calendar** appear only while Cosmos Share is running. They show your phone's battery and your phone calendars, including your Samsung account. On the Phone widget, **Ring** makes your phone ring.
- **Now playing** controls whatever plays on the laptop (Spotify, Edge, Media Player…). If nothing plays there, it controls your phone's music through Cosmos Share.
- **Photo frame** shows a random photo from Cosmos Gallery, or from a folder you choose in its options. It changes every 15 minutes; tap ↻ for the next one. Tap the photo to open it in Cosmos Gallery. It never downloads OneDrive "online-only" photos.
- **Quick toggles:** Wi-Fi, Bluetooth, Dark mode and a brightness slider. The brightness slider is only there on a laptop screen, and a PC without a battery has a Display button instead of Saver. The Saver and Focus buttons open the right Windows Settings page, because Windows doesn't let apps switch those directly.
- **Cosmos apps** starts your installed Cosmos apps. Scroll if there are more than fit. Its search pill starts Cosmos Select.
- **Notes** saves your text automatically.
- **Recent files:** click a file to open it. Right-click it to show it in Cosmos Files.
- **Search** finds photos by what's in them and PDFs and documents by their text ("cat on a tree"). Type and press Enter; click a result to open it, right-click to show it in its folder. It needs Cosmos Index, and everything stays on this device.
- **Mail** shows your unread count from Cosmos Mail; tap it to open Cosmos Mail.

## Your own desktop icons (optional)

Turn on Settings → Desktop icons → **Replace desktop icons**. Explorer's icons are hidden and Cosmos Desktop draws the same items (your Desktop, the Public Desktop, This PC, the Recycle Bin).

Under Cosmos Shell you don't need to turn this on: without Explorer, Cosmos Desktop always shows your icons.

- Double-click to open. Folders open in Cosmos Files if you have it.
- Right-click shows the Cosmos menu (Open, Open with, Share, Cut, Copy, Rename, Delete, Properties). **Show more options** at the bottom opens the full Windows menu, with 7-Zip, Send to and the other extras. Right-click on empty space has View, Sort by, Refresh, New, Paste, Widgets, Wallpaper and Settings.
- **F2** renames and **Del** moves the selection to the Recycle Bin.
- **Ctrl+C**, **Ctrl+X** and **Ctrl+V** copy, cut and paste. **Ctrl+A** selects everything. **Ctrl+click** adds an icon to the selection.
- **Alt+Enter** opens Properties and **Shift+F10** opens the full Windows menu.
- Drag files in from other apps or out to other apps. Drop files onto a folder or the Recycle Bin.
- Icons use the same grid as widgets, one icon per cell. Drag icons to any free cell. Right-click empty space → View → **Auto arrange icons** makes them flow around your widgets again.
- Positions are saved separately for each display setup, so plugging into a TV or monitor doesn't mix them up.

Turning the switch off (or quitting) brings Explorer's icons back.

## Wallpaper (optional)

In Settings → Wallpaper:

- **Windows wallpaper** is the default; nothing is changed.
- **One UI gradient** has five true-black and blue styles.
- **Video** plays a muted, looping video. It pauses while a window is maximized or full screen, and on battery if you leave **Pause on battery** on.

Your real Windows wallpaper setting is never changed.

## Start with Windows / undo everything

- Settings → Start & restore → **Start with Windows** (off by default).
- **Restore Windows desktop** shows Explorer's icons again, removes the Cosmos wallpaper, turns off start with Windows and quits. Your widgets and notes are kept.
- The same thing from outside the app: run `GalaxyDesktop.exe --restore`.

## Other ways to start it

- `GalaxyDesktop.exe --settings` opens Settings.
- `GalaxyDesktop.exe --edit` starts edit mode.
- `GalaxyDesktop.exe --quit` closes Cosmos Desktop.
- `GalaxyDesktop.exe --perf` writes a performance log, one line per second, to `%LOCALAPPDATA%\GalaxyStudio\Desktop\perf.jsonl`.
- `GalaxyDesktop.exe --no-cover-check` (for testing) keeps the widgets drawn even when a window is maximized.

## Where things are saved

Everything is in `%LOCALAPPDATA%\GalaxyStudio\Desktop\`:

- `desktop.json` holds your widgets, notes, icon positions and settings.
- `weather.json` is the last forecast, so the widget shows it straight after a restart.
- `perf.jsonl` is the performance log (only in `--perf` mode).
- `shaders\` holds compiled graphics code so the next start is faster. It is safe to delete.
- `desktop.log` notes the start-up, the wallpaper layer, and which window covered the desktop whenever that changes.

The colours follow the shared Cosmos Suite look in `%LOCALAPPDATA%\GalaxyStudio\suite.json`.

## What's new in 0.4.3

- The **Next photo** button on the photo widget stays where it is while the pointer is on it, and reacts to every click.

## What's new in 0.2.0 (polish pass)
* Right-click menus are frosted glass (One UI 9: blurred background, dark tint, thin light edge) when
  Windows' Transparency effects are on and Battery saver is off; solid dark otherwise.
* One UI 9 colours and spacing in widgets and Settings (monochrome sidebar icons, 28 px titles,
  grey section labels, 44 px touch targets).
* Widgets: the weather place name and summary never run into the icon or the forecast; the clock's
  date wraps instead of leaving the card; the system monitor's two columns line up.
* Fixed: a covered photo-frame widget whose next picture was due kept the desktop waking up at 60 Hz;
  covered now really means 0 % CPU.
* Settings → **Updates & about**: Cosmos Update (status, Check now / Restart to update, channel,
  roll back, server). Updates that Cosmos Taskbar downloaded install when Cosmos Desktop quits.

## What's new in 0.2.1

- The widget window now ends above Cosmos Taskbar's strip instead of covering the whole screen. Windows no longer mistakes the desktop for a full-screen app, so the taskbar stays visible and clickable while the desktop is in front.

## What's new in 0.2.2
- New One UI 9-style app icon: a blue squircle with a white widget grid, in the colour of Samsung's One UI Home app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## What's new in 0.2.3
- **Cosmos Settings → Cosmos Desktop** can now change everything here too (widgets, desktop icons, grid, weather units, wallpaper). Cosmos Desktop applies those changes right away, without a restart. Widgets added there land on the first free cells. A change you're in the middle of on the desktop itself (a drag) is kept.

## What's new in 0.2.4
- **Two screens:** a video wallpaper now plays on every screen, each with the whole picture, instead of only on the main one. Each screen pauses its own video while a window covers it.
- There is now a version for x64 PCs (Ryzen/Intel) next to the ARM64 one for the Galaxy Book.

## What's new in 0.4.2

- Deleting something Windows can't put in the recycle bin (too large, or on a drive without one) asks first, because then it's for good.
- Fixed a possible crash when Cosmos Desktop closes.

## What's new in 0.4.1

- The menu and the widgets come back by themselves after a graphics driver update.
- Renaming a file such as `.gitignore` selects its whole name.

## What's new in 0.4.0

- **New widget "Weather and clock"**, like the one on your phone. Add it with **+ Widgets**; it is the first one in the list.

## What's new in 0.3.4

Fixes only; nothing looks or works differently on purpose.

- Renaming a shortcut on Cosmos Desktop's own icon grid no longer breaks it (the hidden ending `.lnk` was lost).
- Ctrl+click, Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V, Alt+Enter and Shift+F10 work on the icons.
- **Two screens:** widgets from a screen that was switched off go back to their old places when it returns.
- The desktop comes back by itself after a graphics driver update or reset.
- Notes typed just before signing out are saved. If the disk is full, saving is tried again.
- A damaged settings file no longer replaces a layout that is already loaded.
- Less memory and processor use in rare cases (changing icons, a deleted desktop folder, slow network drives).

## What's new in 0.3.3

- The app suite is now called **Cosmos Suite**, and Cosmos Video is now **Cosmos Studio** (shown as "Studio" in the Cosmos apps widget). Your files, settings and folders keep their names.
- **Updates:** checking for updates works without extra set-up. If the server asks for an access code, enter it once in Cosmos Update.

## What's new in 0.3.2

- Under Cosmos Shell, an Open or Save window can't make the desktop icons disappear any more.

## What's new in 0.3.1

- **Works with Cosmos Shell.** When Cosmos Shell runs instead of Explorer, your desktop icons appear by themselves, even with "Replace desktop icons" off. That setting isn't changed, and Explorer's icons are used again as soon as Explorer is back.
- One UI and video wallpapers also work under Cosmos Shell. With "Windows wallpaper" chosen, Cosmos Shell shows your Windows wallpaper.
- New and removed files on the desktop show up under Cosmos Shell too.

## What's new in 0.3.0
- **New Search widget:** photos, PDFs and documents through Cosmos Index, right on the desktop. Add it with + Widgets.
- **Cosmos apps** now also lists Record, Play, Tasks, Messenger and Display, and scrolls.
- **On a PC without a battery:** the first layout has the system monitor instead of an empty battery card, and laptop-only controls are hidden.
- Emoji typed or picked with Win+. now arrive in Notes.
- **Safer settings file:** a widget from a newer version is skipped instead of resetting your whole layout, and a file that can't be read is kept as `desktop.json.broken`.
