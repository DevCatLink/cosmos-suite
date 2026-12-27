# Cosmos Select

Circle anything on your screen to search it, copy it, translate it or share it. It works like
"Circle to Search" on a Galaxy phone, made for the Galaxy Book S and your desktop PC. It is part of Cosmos Suite.

## Install

1. On the desktop PC, the Cosmos Suite setup installs it. On the laptop, the `GalaxySelect` folder sits next to
   the other Cosmos Suite apps: `C:\Cosmos Suite\GalaxySelect\` (with `GalaxySelect.exe` and `libunwind.dll`).
2. Double-click `GalaxySelect.exe`. A small blue ring icon appears in the taskbar corner (the tray).
   Cosmos Select now waits in the background and uses no CPU until you call it.
3. It starts with Windows automatically. You can switch that off in Settings.

## Start a selection

- **Print key** (Druck). It opens Cosmos Select instead of Windows' Snipping Tool, which stays on Win + Shift + S.
  Alt + Print, Win + Print and other combinations work as before. You can switch this off in Settings.
- **Shortcut: Win + Shift + A.** If another app already uses it, Cosmos Select switches to **Ctrl + Alt + S**
  and shows a notification telling you so.
- **Right Ctrl tap.** Press Right Ctrl on its own and let go quickly. Right Ctrl + C, V and other combinations
  work as before. AltGr (for @, €, { } and so on) is not affected.
- **Tray icon.** Click the Cosmos Select icon in the taskbar corner.
- **Edge handle.** A slim purple-blue (Cosmos AI) handle sits on the right edge of the screen. Tap it with your finger or the pen.
  Drag it up or down to move it. It hides while a full-screen app is in front.
- **Pen button.** Open Windows Settings → Bluetooth & devices → Pen & Windows Ink → pen shortcuts, choose
  "Open a specific app" and pick `GalaxySelect.exe`. Opening the app again always starts a selection.
- When Cosmos Taskbar runs Cosmos Select itself, there is no separate tray icon: use Right Ctrl or the Control Center tile.
- From other apps: `GalaxySelect.exe --now` (select now) or `GalaxySelect.exe --image "C:\path\picture.jpg"`
  (search inside a picture). The Cosmos Taskbar's Select button and Gallery/Photo's "Search this image" use these.

## Select

The screen freezes and dims slightly. Then you can:

- **Circle** (default): circle or scribble over something with your finger, the pen or the mouse.
  Hold the pen's side button while drawing to get a box instead.
- **Box**: drag a rectangle.
- **Text**: every word on the screen gets a light highlight. Tap words, or swipe across them.
- **Full screen**: uses the whole screen.
- Tapping a word in Circle mode selects its whole line.
- Drag a white corner of the selection to adjust it.
- **Record button** (the ring with a dot, next to Close): records the live screen with Cosmos Record. It only appears when Cosmos Record is installed.
- **Esc** closes Cosmos Select. Switching to another window also closes it.

## What you can do with it

A card at the bottom shows the text it found (you can edit it, or highlight only part of it):

- **Search Google** – searches the text in your browser.
- **Google Lens** – copies the selected picture and opens Google Lens. Press **Ctrl + V** on the Lens page.
- **Translate** – opens Google Translate into your Windows language.
- **Copy text / Copy image / Save** (saves to `Pictures\Galaxy Select`).
- **Share** – sends the picture with Cosmos Share, or with the Windows share window if Cosmos Share isn't installed.
- **Edit in Cosmos Photo**, **Cosmos Mail** (attach the picture), **Ask in Cosmos AI** (copies the text or picture and
  opens a new chat tab; press Ctrl + V). These buttons only appear when those apps are installed.
- **Chips** for things it recognises: links open, e-mail addresses start a new mail, phone numbers are copied,
  dates (like 24.12.2026 um 14:30) become a calendar entry, and QR codes open their link.

Press **Enter** to run the highlighted action. You choose which one in Settings.

## Settings

Right-click the tray icon → **Settings**. There you can change the shortcut, switch the Right Ctrl tap and
the edge handle on or off, choose the default action and the starting mode, see the text-recognition
languages, set "Start with Windows" and pick the look (shared by all Cosmos Suite apps).

**More languages for text recognition:** Windows Settings → Time & language → Language & region → add the
language (or open its options) and install "Optical character recognition".

## Privacy

Everything happens on your PC. Text recognition (Windows OCR) and QR decoding run locally.
Nothing leaves the device unless you tap a web action. Search and Translate send the selected text to Google.
For Lens, the picture only goes to your clipboard and you paste it yourself. There is no telemetry and no history.

## Good to know

- The Print key and the Right Ctrl tap can't be seen while a window running as administrator is in front. The shortcut still works there.
- Many Win + letter combinations belong to Windows and can't be recorded as a shortcut.

## Performance test

Start it with `GalaxySelect.exe --perf` (or set the environment variable `GALAXY_PERF=1`). Exit it from the
tray first if it is already running. Once a second it writes a line to
`%LOCALAPPDATA%\GalaxyStudio\Select\perf.jsonl`: start time, frame times, memory, CPU, how long it took from the
shortcut to the overlay, capture time, text-recognition time, QR time and what the Right Ctrl key watcher costs.

## What's new in 0.2.0 (polish)
- Cosmos AI colours: the selection glow, the edge handle and the main action button use the purple → blue
  gradient of Samsung's AI Select; selected modes and options are tinted instead of solid blue.
- The toolbar, the result card, hints and toasts are frosted dark cards with a fine light edge.
- Settings: One UI cards with the section title above, a centred column (max. about 720 px) when the window
  is wide, longer descriptions wrap instead of pushing the switches off.
- Settings uses less CPU while open (no registry read and no config comparison by text on every frame).

## What's new in 0.2.1
- New One UI 9-style app icon: a violet-to-blue Cosmos AI gradient squircle with a white set of selection corners with a sparkle, in the colour of Samsung's AI Select app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## What's new in 0.2.2
- Fixed a crash when the recognised text had a date and time followed by a no-break space before "Uhr".
- The Settings window reopens where you left it, also maximized. `GalaxySelect.exe --reset-window` forgets the place.
- A record button in the toolbar starts a full-screen recording with Cosmos Record.
- Copying tries again when another app is using the clipboard, and says so if it still fails.
- A new look chosen in one Cosmos app shows here at once, and Cosmos Select no longer overwrites other apps' shared settings.
- Windows and Cosmos Update can read the version number from the file.

## What's new in 0.2.3
- The suite is now called Cosmos Suite in Settings, in the file details and in this guide. Nothing else changes.

## What's new in 0.2.4
- Fixed a crash when a selection contained certain shapes that look like the corners of a QR code.
- Cosmos Select works again by itself after a graphics driver update or reset. Before, it had to be restarted.
- If the frozen picture can't be shown, you get a message instead of an invisible window covering the screen.
- The Right Ctrl tap no longer misses a tap after the lock screen or an administrator window, and switching it off and on quickly works.
- Two quick Right Ctrl taps no longer restart Cosmos Select inside Cosmos Taskbar.
- Making a selection very small keeps the old selection instead of copying the whole screen.
- Print Screen can be recorded as a shortcut, and leaving Settings while recording brings the old shortcut back.
- Damaged settings are kept as `settings.json.damaged`, "Start with Windows" stays as you set it, and a full disk no longer leaves half a picture behind.

## What's new in 0.2.5
- Cosmos Chat is now called Cosmos AI, so the button says "Ask in Cosmos AI". It works as before.

## What's new in 0.2.8

- Opens reliably when started with a key while another app is in use, and stays open when the key is pressed twice quickly.

## What's new in 0.2.7

- Shift, Ctrl and Alt work inside its window, also when they are pressed on their own.
- It opens faster and can't end with an error any more when Windows gives it no picture of the screen.

## What's new in 0.2.6
- The Print key opens Cosmos Select. Inside Cosmos Taskbar this needs Taskbar's next version.
