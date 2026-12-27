# Cosmos Taskbar: how to use it

Cosmos Taskbar is a fast replacement for the Windows 11 taskbar. It looks like the rest of Cosmos Suite: One UI 9 frosted glass and calm dark greys, with system blue (#3E91FF) only for what's on or selected.

Version 0.3.45.

It runs as a normal app for your user account. It doesn't need admin rights, it doesn't install a service and it doesn't change Explorer.

## Start it

1. Put the `GalaxyTaskbar` folder (GalaxyTaskbar.exe and libunwind.dll) in `C:\Cosmos Suite\`, next to the other Cosmos apps.
2. Double-click **GalaxyTaskbar.exe**.

Cosmos Taskbar appears edge to edge at the bottom of the screen and stays there. Maximized windows stop above it. The Windows taskbar is hidden only while Cosmos Taskbar runs. Win+X and the system pop-ups keep working, and notifications appear in the Cosmos style. When a game, an F11 video or a stream goes full screen, the bar steps behind it and comes back afterwards.

**Updating:**

- **By hand:** put `GalaxyTaskbar.new.exe` next to `GalaxyTaskbar.exe` and double-click `GalaxyTaskbar update.bat`.
- **From GitHub:** with `GalaxyUpdate` installed next to the other Cosmos apps, Cosmos Taskbar checks once a day (on power and on an unmetered network) for all Cosmos apps, itself included. When something is ready, the Control Center shows **Updates ready (n)** at the bottom and the Now Bar shows a quiet item. Tap it: the taskbar installs its own update and restarts itself; the other apps install on their next start.

## What's on the bar

- **Start (Windows 11 logo):** opens the Cosmos Start menu (also a lone tap on the Win key). Right-click it for the Win+X menu. Settings → More settings → **Use Cosmos Start menu** switches back to Windows' own.
- **Search box:** a rounded "Search" box next to Start, like Windows 11. Click it (or press **Left Alt+Space**) and type: the text appears in the box and the results above it update as you type. Esc clears the text, a second Esc closes. With nothing typed, it shows what you opened from the search lately ("5 min ago · App"; right-click one for **Remove from recent**, or use **Clear recent**), your **Top apps** (pinned and most used, 6 per row) and **Quick actions**. The panel is only as tall as what it shows and sits centred over the box. Left Alt+Space replaces the window-menu shortcut (Alt+Space) while the bar runs; Right Alt/AltGr+Space keeps working, and full-screen games, Cosmos Play and remote desktops keep their own Alt+Space. Search box, Alt+Space and the history each have a switch in More settings.
- **Search (magnifier, when the box doesn't fit or is switched off):** opens the Cosmos launcher. It lists all your apps, and typing searches them. If Cosmos Index is installed, it also finds photos by what's in them (for example "cat on a tree") and PDFs, with short summaries. You can switch this button to Windows Search in Settings.
- **Cosmos Select:** press **Print** or tap **Right Ctrl** on its own (normal Ctrl shortcuts keep working), or use its Control Center tile. Its bar button is off; turn it on in More settings if you want it.
- **Cosmos Suite group (shared pill):** every installed Cosmos app.
- **Pinned and open apps:**
  - Click an app to switch to it. Click again to minimize it.
  - If an app has several windows, each click cycles through them.
  - Middle-click or Shift+click opens a new window.
  - Right-click to pin or unpin, open the file location or close the app. **End task** ends a frozen app at once: it isn't asked to save, so unsaved work is lost. File Explorer and the taskbar's own windows (Share, Record) don't offer it.
  - Drag icons to reorder them.
  - Hover for live window previews. Moving to the next icon slides the preview across. Click a preview to switch to that window, and use its X to close it.
- **Now Bar (pill at the left edge, or next to the status icons):** shows what's happening right now, most important first:
  - calls on your phone
  - Cosmos Record recordings
  - Cosmos app progress, such as exports and transfers
  - music or video playing on Windows or on your phone

  Tap it for a card with the buttons (play/pause/next, Stop, Answer…). Scroll or swipe on the pill to switch between activities, and use ✕ on the card to hide one. When nothing is live, the pill disappears and costs nothing.
- **Touch keyboard:** the Control Center's Keyboard tile. The bar button is off by default (More settings).
- **^:** shows the hidden tray icons (Win+B). You can switch it to Quick Settings in Settings.
- **Wi-Fi / Bluetooth / phone / volume / battery:**
  - Click or tap to open the Cosmos **Control Center** (shortcut: Ctrl+Alt+A). It opens on the release of the click, so it also works with a touch tap or a click from a remote-control or automation tool that doesn't move the mouse first. It has:
    - toggles: Wi-Fi, Bluetooth, Quick Share, airplane mode, energy saver, dark mode, night light, do not disturb, hotspot, screen recorder, Cosmos Select, Cosmos Display, keyboard, rotation
    - brightness and volume sliders, and the sound output
    - your phone (Find, Send clipboard) and battery details (time left, watts)
    - ⚙ for settings, ✎ to reorder or hide toggles, and ⏻ for Sleep, Restart, Shut down and Sign out
  - Right-click (or long-press) Wi-Fi, Bluetooth or Quick Share to see networks, devices or nearby phones.
  - Scroll the mouse wheel over this area to change the volume.
- **Quick Share is built in.** Drop files onto the taskbar to send them to a nearby phone. Incoming files ask with Accept/Decline and a PIN just above the bar. The Control Center has one Quick Share tile: tap it to switch "visible to nearby phones", long-press or right-click it to open all of Cosmos Share right there.
- **Relay server (Cosmos Relay):** in the Share window (More → Settings) there is a **Relay server** switch. It shows **Not set up** until Cosmos Relay is installed on your relay server; nothing runs in the background while it's off. Once it's on, files you send to your phone while it's away go to your relay server and reach the phone the moment it's online again (and the same the other way round).
- **Clock:** opens the Cosmos notification center. In More settings you can combine it with the Control Center into one panel. The shortcut is Win+N (Ctrl+Alt+N if **Replace Windows' notifications** is off). The notification center has:
  - quick toggles
  - Windows and phone notifications, grouped by app
  - replies and actions on phone notifications
  - swipe or X to dismiss, and Clear all
  - a month calendar with your phone's calendars (e.g. your Samsung account), where you can add, edit and delete events
- **Thin strip at the far right:** shows the desktop.
- **Right-click an empty part of the bar:** Taskbar settings, Task Manager, Cosmos Tasks (if installed), show or hide the Windows taskbar, and Quit. Right-click menus use the Cosmos style. "Show more options" opens the classic Windows menu.

Phone notifications and the calendar come through **Cosmos Share**, which must be connected to your phone. Without it, those parts of the notification center hide.

**Windows notifications** all go to Cosmos Taskbar while it runs: every app's banner shows above the bar in the Cosmos style, and the notification center lists them by app.

- Click a banner or a card to open it. If the app gave Windows a link (a chat, for example), that link opens; otherwise the app itself does. The ✕ or a sideways swipe dismisses it, for Windows too.
- **Not possible:** buttons and reply boxes inside another Windows app's notification, and its pictures. Windows doesn't hand those to other programs. Open the app instead. Notifications from your phone keep their buttons and replies.
- Some programs draw their own pop-ups instead of using Windows notifications. Those still appear as before.
- Notification sounds are still played by Windows.
- **Do not disturb** in the Control Center stops the banners; the list still fills.
- If the panel says it needs Notification access: Windows Settings → Privacy & security → Notifications → turn on access for desktop apps.
- Nothing is lost when Cosmos Taskbar quits or crashes: Windows shows its own banners and notification center again. If Cosmos Taskbar was killed by force, start it again or run `GalaxyTaskbar.exe --restore`.
- To keep Windows' own: More settings → Notifications → turn off **Replace Windows' notifications**.

## Settings

**Frosted glass** (More settings, on by default) gives the bar and everything it opens the One UI 9 look. That covers the Control Center, notifications, Now Bar cards, previews, search, menus, tooltips and banners. Windows blurs what's behind them, with a dark tint and a fine grain on top. The tint gets a little stronger over bright wallpapers so text stays readable. With Windows' Transparency effects off or Battery saver on, the surfaces are solid instead. Cosmos Settings can switch it with `"frosted": false` in `settings.json`.

Right-click the bar and choose **Taskbar settings**. The main page shows:

- position (centre or left)
- size
- start with Windows (off by default)
- Windows taskbar: "Hidden while Cosmos Taskbar runs", with a Show button
- background (shared by all Cosmos apps)
- a button to restore the Windows taskbar and quit

Everything else is under **More settings**:

- floating pill or edge to edge
- taskbar on other screens (Simple / Off)
- hide when not in use (off: the bar is always shown)
- Control Center: one panel for both, and the Ctrl+Alt+A shortcut
- colours
- what the Search and ^ buttons do
- the Print key and Right Ctrl for Cosmos Select
- battery percentage
- the Cosmos notification center
- your pinned apps
- hiding the Windows taskbar
- the Fn keys test
- the experimental Cosmos Shell

## What's new in 0.3.45

- **Cosmos Shell, snapping:** after a window goes into one half of the screen (Win+Left/Right, or dragged to the side), a card in the free half offers your other windows. Click one to put it there; Esc, any other key or a click elsewhere closes the card. It isn't shown when another snapped window is there already, or when "suggest what I can snap next to it" is off in Windows' settings (System > Multitasking).
- **Energy saver while plugged in** (Windows 11 24H2) counts too: solid surfaces instead of blur, and its tile shows that it is on.
- Fixed: pressing and holding the title of a maximized window at the very edge of the screen could snap it.
- Fixed: a window on its way to or from the taskbar could get stuck when the PC went to sleep in that moment.
- Fixed: a window minimized on a screen that is gone now no longer flies in from nowhere, and the flight into the icon comes back after the graphics driver restarts.

## What's new in 0.3.44

- **A Discord call in Cosmos Lounge** sits on the Now Bar with a running clock and buttons for mute, deafen and hang up. Tap it for the card: server and channel, camera, screen sharing, mute, deafen and hang up; a tap on the title opens Lounge. Needs Lounge 0.1.6 (with 0.1.5 the card has fewer buttons).
- The recorder built into the taskbar is Cosmos Record 0.5.0.

## What's new in 0.3.43

- **Minimize and restore from the bar:** the window rounds off, turns into its app icon and lands on the taskbar with a small bounce; coming back, the icon opens into the window. The icon stays on the taskbar all the time. Click again while a window is on its way down and it turns around. A window you minimize or maximize with its own buttons still gets Windows' animation.
- **Galaxy Buds over LE Audio:** the Sound popup shows the battery of both earbuds and the case again. Noise control needs classic Bluetooth, and the card says so.
- **App volume** names the app a sound comes from, for example Cosmos Music or Cosmos Lounge, instead of "Microsoft Edge WebView2".

## What's new in 0.3.42

- The clipboard sync of Cosmos Share in the Control Center leaves out what password managers mark as secret.

## What's new in 0.3.41

- **Minimize and restore from the bar** play once: Windows' own animation is switched off altogether for that moment (less than a second, for this session only, never in your settings). A window you minimize with its own button gets only Windows' animation.

## What's new in 0.3.40

- **A call in Cosmos Messenger** gets a card of its own above the bar, also while Messenger is minimized: the caller, **Open** (the call is answered in Messenger) and **Silence**. It stays while it rings, one minute at most. Needs Messenger 0.1.9 or newer. Like other notifications, it doesn't show with Do not disturb or over a full-screen app.
- Windows' own banner is hidden earlier for the first notification after signing in.

## What's new in 0.3.39

- **Minimize and restore** play once: Windows' own animation is off for just that moment. A window you bring back from the bar flies out of its icon first and then appears.

## What's new in 0.3.38

- **Minimize and restore:** the bar draws the flight into and out of the app's icon itself, because Windows 11 only fades the window where it is. It follows Windows' animation setting and leaves full-screen games alone.
- **Print, Alt+Tab, the Win key and the Right Ctrl tap** keep working: Windows can switch a keyboard listener off without a word, so it is put in place again every 10 seconds. Print also has a second way in.
- **Another key for Cosmos Select:** on laptops where Print needs Fn, go to Settings → More settings, press **Choose** and then the key without Fn. It opens Cosmos Select from then on.
- Settings and Cosmos Update see the taskbar's real version again (it said 0.3.32 since then).
- The **Fn keys test** shows the keys' names again instead of squares.
- **Search finds any file by its name** while you type (group **Files**; right-click one for its folder). It needs Cosmos Index 0.6.1 or newer: choose **Turn on instant file search** in the results once; Windows asks for permission.

## What's new in 0.3.37

- **Minimize and restore:** a window shrinks into its icon on the taskbar and grows out of it again, also on a second screen. It is Windows' own animation, so it follows Windows' animation setting (Settings → Accessibility → Visual effects).

## What's new in 0.3.36

- **Print** and the Right Ctrl tap open Cosmos Select also while another app is in use: it used to close again at once when Windows refused to put it in front. Pressing the key twice quickly no longer closes it either.
- The log says what Cosmos Select did after each press.

## What's new in 0.3.35

- **Progress bar for Cosmos AI** (0.5.3 or newer) on the Now Bar's pill and card. It fills where the progress is known, and moves along where it isn't. Values of all apps now glide instead of jumping.

## What's new in 0.3.34

- **The Print key opens Cosmos Select again** on keyboards that send only half of the key press, or send it through a driver. `taskbar.log` now notes when Print or a special Fn key arrives (never what you type).

## What's new in 0.3.33

- **Cosmos AI in the Now Bar** (with Cosmos AI 0.5.2 or newer): while its local AI works, the pill shows the step it is at, with Stop right on it. Tap the pill for Open and Stop. If it has a question, that goes in front of everything else. Whenever the Now Bar can't be seen, for example in full screen, Cosmos AI shows its own panel instead.
- The search finds the "Cosmos pointers" setting (Cosmos Settings 0.4.17 or newer).

## What's new in 0.3.32

- Knows the new app Cosmos Notes.

## What's new in 0.3.31

- **Cosmos Record 0.4.2 built in:** it opens in the mode you used last, the small or the big one, and the big one has a button back to the small one.

## What's new in 0.3.30

- **Cosmos Alt+Tab:** hold Alt and press Tab to see all open windows with live previews, the one you used last first. A quick Alt+Tab switches straight to the last window.
  - Tab, Shift+Tab and the arrow keys choose; letting go of Alt, Enter or a click switches. Esc cancels. Delete or the X closes a window.
  - It works with Explorer and in Cosmos Shell. Settings → More settings → **Cosmos Alt+Tab** switches back to Windows' own.
  - When a program that runs as administrator is in front, Windows' own Alt+Tab opens, because Windows hides such a program's keys from the taskbar. Remote desktops and Cosmos Play streams keep their Alt+Tab.
- **Window snapping in Cosmos Shell** (with Explorer, Windows does this itself):
  - **Win+arrow keys:** halves, quarters, full size and minimize. Win+Shift+Left or Right moves the window to another screen.
  - **Dragging:** drop a window at the left or right edge for a half, near a corner for a quarter, at the top for full size. A preview shows where it will go. Drag it away again and it gets its old size back. Esc cancels.
  - Windows' own switch **Snap windows** (Settings → System → Multitasking) turns it off. Suggestions for the other half of the screen aren't included, and windows of programs that run as administrator can't be moved.
- **Startup programs in Cosmos Shell:** one that Windows leaves out now starts a few seconds after the others, instead of 90 seconds after sign-in. Programs switched off in Startup apps are never started by the taskbar.
- **Fixed:** the taskbar could end if the Control Center was opened in the first minute after the PC was switched on.

## What's new in 0.3.29

- **Keyboard light in the Control Center** (Samsung laptops with a lit keyboard): the tile shows the level and goes to the next one: off, 30 %, 60 %, 100 %. Tap its name, or right-click or hold the tile, to pick a level. Windows has no setting for this light on these laptops, so the taskbar presses the same key as the Fn shortcut and Samsung's background program does the rest. If that program doesn't answer, the tile says so. Not confirmed on a real laptop yet.
- **The Fn shortcut itself** also needs Samsung's background program, which did not start under Cosmos Shell before 0.3.28.

## What's new in 0.3.28

- **Fixed: the performance numbers stood still after standby.** They go on when you unlock, move the mouse over the bar, or at the latest within a minute of using the PC. A bar that hides itself starts measuring again when it comes back.
- **Fixed: Temperature and AI chip could be missing in the Performance card** when it was opened right after signing in.
- **Samsung's own programs under Cosmos Shell:** Samsung's background program waits at sign-in until it sees a visible Windows taskbar, and did nothing under Cosmos Shell. The Shell now has a fully transparent one for it, outside the screen. Samsung's performance modes should follow the performance tile with that; not confirmed on a real laptop yet.
- **A way back if the taskbar's file is ever missing:** Cosmos Shell now starts through a small guard program, `GalaxyShellGuard.exe`, in the same folder. If a security program removes GalaxyTaskbar.exe, or it can't start, Windows' own desktop starts instead of an empty screen.
- **The Now Bar's card:** tap another item in the lower part and its bubble rises from there and becomes the card, with its lower edge staying in place.

## What's new in 0.3.27

- **Samsung's performance modes:** on a Samsung laptop the performance tile, its list and the Performance card show the mode Samsung's own software is really in (Quiet, Optimized, High performance), also when you change it in Samsung Settings. The tile switches Windows' power mode. Samsung's background program is built to follow it, but that is not confirmed on a real laptop yet. If it doesn't follow within 5 seconds, the list says so and names the mode Samsung is still in. Nothing of Samsung's is changed or bypassed.
- Switching the mode no longer makes the taskbar wait for Windows.

## What's new in 0.3.26

- **Fixed: switching the power mode crashed the taskbar** on PCs with an ARM processor such as the Galaxy Book4 Edge (tile in the Control Center and Performance card, 0.3.24 and 0.3.25). PCs with an Intel or AMD processor weren't affected.
- The names and numbers in the Performance pill have the same text size.

## What's new in 0.3.25

- **Performance in the Now Bar** (off until you switch it on): a pill with live numbers, processor and memory at first. Switch it on by right-clicking an empty place on the bar > "Show performance in the Now Bar", in the taskbar's settings under More settings, or in the Control Center: tap the name under the performance tile > "Show live in the Now Bar". Music, calls, timers and other items still come first; scroll on the pill or open its card to get back to the numbers.
- **Its card** (tap the pill) shows processor, memory, graphics, AI chip, battery power and temperature with a graph of the time measured in the last minute, as far as the PC tells them without administrator rights. Tap a value to show it in the pill or take it off (1 to 3 values). Below you switch Windows' power mode, and the button at the top opens Cosmos Tasks. A value turns orange when it is very high.
- **It measures only what you can see:** every 2 seconds for the pill, every second for the open card, and not at all while another item is shown, a full-screen app is in front, the bar is hidden, the PC is locked or the screen is off. The temperature is the hottest sensor, slightly smoothed.

## What's new in 0.3.24

- **Performance tile in the Control Center:** a tap on the round button goes to the next of Windows' power modes: Power saving, Balanced, High performance. Tap the name under it (or right-click or long-press the button) to choose from a list. The tile is white when the mode isn't Balanced and follows changes made in Windows' settings. Windows remembers one mode for mains and one for battery; the tile switches the one in use. While energy saver is on, Windows holds the PC back whatever is chosen, and the tile says so. Samsung's own performance modes can't be switched by other apps; they stay in Samsung Settings.
- **The Print key opens Cosmos Select** instead of Windows' Snipping Tool. Print together with Ctrl, Alt, Shift or Win works as before, and Win + Shift + S still opens the Snipping Tool. To switch it off: More settings > "Print key opens Cosmos Select".
- **Now Bar for Windows' lock screen:** the taskbar feeds the separate small widget "Cosmos Now Bar" (see its own HOW TO USE.md). Without that widget nothing is written.
- Cosmos Select 0.2.6 is built in.

## What's new in 0.3.23

- **Ready for the Galaxy Book4 Edge:** Cosmos Share inside the taskbar introduces the PC by its real name instead of always "Galaxy Book S", and the performance log counts the processor's real number of cores. Not tried on a Book4 Edge yet.
- Cosmos Chat is now shown as **Cosmos AI** in the Start menu, search and pins. Typing "chat" still finds it.
- Cosmos Select 0.2.5 is built in.

## What's new in 0.3.22

- **Galaxy Buds in the Sound popup:** while your Buds3 Pro are connected to the PC, the popup shows their battery and lets you choose Off, Ambient, Adaptive or ANC, plus the noise cancelling level or the ambient volume. "More" opens all of their settings in Cosmos Settings (0.4.9 or newer). The Buds take one app per PC at a time, so the taskbar only talks to them while the popup is open. Cosmos Settings 0.4.10 steps aside for that moment by itself.
- The Sound popup grows when its content needs more room.

## What's new in 0.3.21

- **Charging like on the phone:** the battery keeps its colour and shows a small bolt before the number; the "Number" style shows the bolt in place of the %. The numbers are thinner.
- **Menus in Cosmos Share's pages** (the ⋯ menu in the Control Center) and hover hints have a solid background: text behind them no longer shows through. Cosmos Share 0.2.8 is built in.
- Cosmos Gallery is named correctly in the Now Bar.

## What's new in 0.3.20

- **Hidden icons are complete:** programs that run as administrator, or that don't answer when the taskbar starts after them, were missing behind ^. The taskbar now remembers the icons over its own restart (`tray_icons.json` in its folder under %LOCALAPPDATA%, without their texts), and next to Explorer it also checks Windows' own list of icons. For an icon found only there, a click opens the program; restart that program once and its own menu works too.
- **Battery like One UI 9:** a filled pill with the number in it. Settings, "Battery": "Number" shows only the number with a small %. Red at 15 % and below, amber in energy saver.

## What's new in 0.3.19

- **The search finds settings:** over 100 pages of Windows' Settings and classic control panels (Device Manager, Power Options, System properties ...) and every setting in Cosmos Settings. German and English words both work, also in part: "helligkeit", "wlan passwort", "refresh rate", "drucker", "umgebungsvariablen". Each result says where it opens, and settings opened from the search are listed under Recent.
- A result from Cosmos Settings opens its page there.

## What's new in 0.3.18

- **Samsung Internet gets the browser card** (wide picture, longer title, 10 seconds back and forward, volume). It was still treated as an unknown player.

## What's new in 0.3.17

- **Every player shows in the Now Bar:** before, only the one player that Windows calls the current one was shown, so a browser stayed hidden while a music app was open, even paused. Now all of them are there: what starts to play comes to the front, the others are one scroll on the pill or a click in the card away.
- A player that doesn't answer no longer keeps the others from showing.

## What's new in 0.3.16

- **Now Bar for browsers:** a video or song in Chrome, Edge, Firefox, Brave, Opera, Vivaldi or Arc gets the big card: the picture in its real shape, the title on two lines, the site (when the window's title shows it), 10 seconds back, 30 seconds ahead, previous and next where the page has them, and the browser's own volume. A click on the picture brings the browser's window to the front. The pill shows the picture, the progress ring, pause and next (or 30 seconds ahead).
- **Items blend:** switching between Now Bar items (music, a video, a recording …) blends on the pill and on the card instead of cutting.
- **Waves in the pill:** the waves in the cover's colours also move along the bottom of the pill while something plays. On battery they move a little less often; with animations off or Battery saver they stand still.
- **Start menu** is only as high as what is in it, and glides to full height for All apps.
- **Fixed:** an app icon that couldn't be loaded, or one shown in two sizes at once, made the bar redraw all the time.

## What's new in 0.3.15

- **Songs flow into each other:** when the song changes, the Now Bar's card and pill blend from one to the next: cover, background, colours, title, the progress line and the next song. If the new cover takes a moment, the last one stays until it is there. The card also glides when it gets taller or shorter.
- **Waves in the song's colours:** the progress line, its knob and the waves take their colours from the cover. A song without a cover keeps the phone's red, a black and white cover gets light grey.

## What's new in 0.3.14

- **Now Bar waves like on the phone:** in the music card, soft red, pink and cream waves rise from the played part of the progress line and move along it, like in One UI's player. The knob has a white ring and a red glow. When paused, the waves sink into the line.

## What's new in 0.3.13

- **Windows key in full screen:** it opens Cosmos Start over full-screen and borderless games too. Some games (running as administrator, or reading the keyboard themselves) keep the key press from other programs. Then Windows opens its own Start menu, and Cosmos Taskbar replaces it with Cosmos Start at once; it can flash up briefly.
- **Click outside to close:** Start, search, menus, the Control Center, the notification center and the Now Bar card close when you click anywhere else. The click still reaches what you clicked.
- **Cosmos Music in the Now Bar** (needs a Cosmos Music version that supports it): the cover, song and artist on the pill with pause and next, the song's progress around the cover, and a bigger card.
- **Fixed:**
  - After a restart of the graphics driver the taskbar draws itself again instead of staying blank.
  - After standby and after unlocking, the Windows key, the clock and the Wi-Fi and Bluetooth buttons are set up again.
  - If the taskbar freezes, Windows' own taskbar comes back more reliably, also on the desktop PC.
  - @, €, \ and other AltGr characters and emoji can be typed in the taskbar's text fields.
  - Tray icons work again after their app was restarted.
  - Apps pinned from the search by their file start again.
  - Settings can't be lost by a power cut while they are being saved.
  - Several smaller ones: quick presses on Next, search results that didn't appear, popups on small upright screens.
- **Starts a little faster:** the graphics programs are kept from the last start.
- Built in: Cosmos Share 0.2.7, Cosmos Select 0.2.4 and Cosmos Record 0.3.2.

## What's new in 0.3.12

- **Second screen tile:** as long as no tablet is connected, a tap opens the page, looks for your paired tablet and says what to do or what is missing (no tablet paired, driver missing, waiting for the tablet). The tile is white only while a tablet really shows something. With a tablet connected, a tap starts or stops it.
- **Cosmos Music:** its songs show with its name in the Now Bar, and with the heart if Spotify is connected in the taskbar's settings.
- **Cosmos Record's big window:** the recording toolbar has a button that opens it (needs Cosmos Record 0.3.0). It runs as its own program, not inside the taskbar.
- Recordings and live streams from the big window show in the Now Bar too, with a LIVE badge while streaming. While you only stream there is no pause button.
- While the big window is open, **Ctrl+Shift+R** starts and stops the recording there.

## What's new in 0.3.11

- **Second screen in the Control Center:** tap the name under the **Second screen** tile (or right-click or long-press the tile) to open its page.
  - **Tablets** (needs Cosmos Display 0.2.7): see whether one is connected, connect or disconnect it, and pair another one. 
  - Extend or duplicate, where the tablet stands, quality, and touch and pen input are on the same page. If the driver for extending is missing, the page says so.
  - **Monitors:** with a second monitor connected, choose **This screen only**, **Duplicate**, **Extend** or **Second only**, like Win+P. This works without Cosmos Display too. If a screen stays dark, press **Win+P** and choose again there.
  - While your desktop is extended to a tablet, the monitor choices are off. Disconnect the tablet first.

## What's new in 0.3.10

- **Pen for recordings:** while Cosmos Record records or streams, the Now Bar has a pen button. With the pen out you draw on the screen with mouse, touch or S Pen, and the drawing is in the recording. The card (tap the time) then shows five colours, undo and clear.
  - **Ctrl+Shift+D** takes the pen out or puts it away, **Ctrl+Z** undoes a stroke, **Esc** puts the pen away. While the pen is out, clicks draw instead of reaching your apps; the taskbar stays usable.
- **No floating recording toolbar:** its buttons are all in the Now Bar now. In full screen, where the taskbar is hidden, use Cosmos Record's shortcut keys.
- **Webcam bubble:** if it is switched on in Cosmos Record, the card has a button to hide and show it.
- Built in: Cosmos Record 0.2.7.

## What's new in 0.3.9

- **New names:** the apps together are called Cosmos Suite, and Cosmos Video is now Cosmos Studio. Cosmos Start, the search and the taskbar show the new name, and searching for "Video" still finds the app. Folders and file names stay the same.
- **Cosmos Record's messages:** clean blur without noise or streaks, and long text no longer runs out of the card.
- **Recording card:** round buttons, and no X, so the controls can't be hidden by accident.
- **Updates:** Cosmos Share's relay server settings are now read from Cosmos Update's settings on this PC.

## What's new in 0.3.8

- **Recording controls in the Now Bar:** while Cosmos Record records or streams, the Now Bar shows the time with pause, microphone mute and stop right on it, and a LIVE badge while streaming. A tap on the time opens the card with the same controls.
- The taskbar no longer disappears while you take a picture with the Snipping Tool.
- In full screen the taskbar is hidden, so use Cosmos Record's shortcut keys there.

## What's new in 0.3.7

- **Full screen:** the taskbar steps aside for every full-screen app, borderless ones too, with Explorer and in Cosmos Shell. It comes back when the app closes, leaves full screen, or you open another window on top. Each screen counts by itself, and maximized windows keep the taskbar.
- **Cosmos Shell, sign-in:** the taskbar no longer waits for its keyboard helper, which could take some 5 seconds right after a cold start.
- **Second monitor:** its taskbar has a Start button too. Cosmos Start opens on that monitor, and a right-click shows the same menu as on the main one.
- **Notification banners** and the volume pop-up use the same live blur as the Control Center.

## What's new in 0.3.6

- **Cosmos Shell, sign-in:** your wallpaper covers the screen as the first step, instead of Windows' plain blue. While Cosmos Shell is on, Windows' background colour behind it is black; **Restore Explorer as shell** puts your old one back. If your desktop is a plain colour instead of a picture, nothing changes.
- **Cosmos Shell, loading:** the taskbar no longer waits for Windows' network state (the Wi-Fi symbol comes a moment later), and Cosmos Desktop starts right after the taskbar.
- **Cosmos Share 0.2.4** is built in: the phone should no longer drop out once about 30 seconds after pairing.

## What's new in 0.3.5

- **Win key:** a second press closes Cosmos Start, and Windows' Start no longer opens. Cosmos Share, which runs inside the taskbar, had the side effect that the taskbar didn't notice the Win key while one of its own windows was in front.
- The recording of the first 25 Win presses stays in for now, to check this.

## What's new in 0.3.4.9

- **Cosmos Shell:** switching back to Explorer no longer counts as a crash. **Settings → Experimental** shows what is running now and what starts at your next sign-in, and the log says why the taskbar ended.
- **Win key, fixed in 0.3.5:** Windows' Start can still open on a Win press while Explorer runs. To find the cause, the first 25 Win presses after each start are recorded in `taskbar.log`: the Win key itself, which program comes to the front, and when Windows' Start shows. Other keys are only noted as "another key", never which one.
- **Cosmos Share lives in the Control Center.** Tap the phone there to open all of it: nearby phones, sending files, transfers, your phone's page, history and settings with the Relay server. The arrow at the top left leads back.
  - **Quick Share** (right-click or long press) and **Cosmos Link** open it as well, and so do files dropped on the taskbar and **Send with Cosmos Share** in Explorer. It has no window of its own any more while it runs in the taskbar.
  - Drop files on a phone there to send them right away.
  - While you choose files, the Control Center closes, and it comes back when you're done.

## What's new in 0.3.4.8

- **Maximized windows** stop above the bar again. Since 0.3.4.7 they could go under it. If Windows still doesn't keep the strip free, Cosmos Taskbar gives up its own hidden icons flyout (^ then opens Windows' own) rather than let windows be cut off.
- **Settings → Experimental** says whether Cosmos Shell is off, on from your next sign-in, or running.

## What's new in 0.3.4.7

- **Cosmos Shell, getting ready for daily use:**
  - Store apps, Settings and the touch keyboard: Windows 11's own helper for them (ShellAppRuntime) now starts with the Shell. Without it they stay on their splash screen.
  - Your wallpaper is drawn behind everything.
  - Minimized windows go into the taskbar instead of leaving small bars at the bottom left.
  - Every way back to Explorer now really makes Explorer the shell again: after a crash or a hang, with **Ctrl+Shift+Alt+E**, with the **Restore Windows shell** shortcut and with Quit.
  - Startup programs don't start twice. They can take up to about 90 seconds after sign-in.
- **Hidden icons (^)** open in our own flyout, also while Explorer runs. Click, double-click and right-click go straight to the app. If no app has reported an icon yet, Windows' own flyout opens as before.

## What's new in 0.3.4.6

- **Win key:** the keyboard is watched on a thread of its own, so a Win press that comes while Cosmos Start is still opening no longer slips through to Windows.
- **Windows' own taskbar** is now transparent as well as hidden, so it stays out of sight when Windows brings it back, for example when the mouse goes to the bottom edge. The ^ button opens the hidden icons without showing the old taskbar.

## What's new in 0.3.4.5

- **Win key:** a press of the Win key on its own no longer reaches Windows at all, so only Cosmos Start opens and closes. Win+D, Win+L and all other shortcuts keep working. Exception: while a program that runs as administrator is in front, Windows doesn't let Cosmos Taskbar see the key, so Windows' own Start opens there.

## What's new in 0.3.4.4

- **Win key:** pressing it a second time only closes the Cosmos Start menu. Windows' own Start no longer opens. The first press after unlocking the laptop opens Cosmos Start too.
- **End task** in the right-click menu of an app on the taskbar, below Close window.

## What's new in 0.3.4.3

- **Cosmos' notification center replaces Windows'.** Banners from every app appear in the Cosmos style, all of them land in the Cosmos notification center, and Win+N or a swipe from the right edge opens it. No Developer Mode or setup needed any more.
- Clicking a notification opens it (its link or its app), and app icons are shown on banners and in the list.

## What's new in 0.3.4.2

- **The Win key opens only the Cosmos Start menu.** On 0.3.4.1, Windows' own Start menu opened together with it.
- **Control Center popups float again.** Wi-Fi, Bluetooth, Sound, Quick Share and Second screen are raised cards, and the Control Center behind them is blurred and dimmed. A click beside the card closes it.
- **Internet speed test:** in the Wi-Fi popup, **Test speed** measures download, upload and ping in about 15 seconds. It uses Cloudflare's speed test servers, runs only when you press the button, and stops when you close the popup. On a metered network, such as your phone's hotspot, it asks first and uses about 35 MB; on a fast normal connection it can use up to about 550 MB.
- **Control Center:** the music card is gone (music lives in the Now Bar). The sliders now sit right under the toggles, the phone card is one row, and the panel no longer ends in a half-visible slider.
- **Now Bar pill:** the player's icon and its waving ring stay inside the pill.
- **Hidden icons (^) in Cosmos Shell:** the flyout shows the name of the icon you point at, resizes when an app adds or removes its icon, and a long press works like a right-click.

## What's new in 0.3.4.1

- **The Win key works again.** On 0.3.4, pressing the Win key on its own made the taskbar crash, so Windows' own Start menu opened. Now a lone Win press opens the Cosmos Start menu, and every Win shortcut (Win+L, Win+D, Win+V, Win+Shift+S, Win+number…) works as before. A bug in the keyboard code can no longer close the bar: the key is passed on and a line is written to `taskbar.log`.
- **Cosmos Shell:** a lone Win press opens the Cosmos Start menu directly. Win+A opens the Control Center. Win+Shift+S starts the screen clip if Windows doesn't handle it.
- **Maximized windows stay above the bar.** If Windows didn't shrink the screen's work area when the bar reserved its strip (seen after a crash), the bar tries again after 1 s. If that doesn't help, it registers itself again and sets the work area. `taskbar.log` says what happened.

## What's new in 0.3.4

- **Several screens (your desktop PC, or the tablet with Cosmos Display).** The full bar stays on the main screen. Every other screen gets a **simple bar** at its bottom edge, with the same glass:
  - the apps whose windows are on that screen (they move over live when you drag a window to another screen),
  - the clock with the date.
  - Tap an app to switch to it or minimize it (several windows: each tap cycles). Shift+click or middle-click opens a new window, right-click shows the app's menu.
  - Tap the clock to open the notification center on that screen. Menus from a simple bar open on its screen too.
  - Each bar keeps its own strip free, so maximized windows stop above it. A full-screen game or video on that screen puts its bar behind it.
  - Screens can be plugged in and out, and their resolution or scaling can change; the bars follow. With one screen, nothing changes.
  - More settings → **Taskbar on other screens**: Simple / Off.
- **Windows' taskbars on the other screens** are hidden too while "Hide the Windows taskbar" is on, including on a screen you plug in later. They come back on quit, after a crash and with `--restore`, like the main one.
- **Animations at your screen's refresh rate.** Panels, popups and the Now Bar move at the rate Windows draws at (144 Hz or more on a fast monitor, not capped at 60). Nothing runs while nothing moves.
- **Bluetooth:** battery levels and live updates (see 0.3.3.1).
- **Drop files on the Control Center's Quick Share tile** and Cosmos Share opens with them ready to send. The Control Center stays open while you drag files from another window.
- **Cosmos Shell: a brightness pop-up** shows when the brightness changes (Explorer normally shows it).
- **The calendar's week starts on the first day from your regional format** (Windows Settings → Time & language → Region), not always on Monday.
- **New apps show up by themselves:** when an app is installed or removed, the Start menu and search read their app list again (a couple of seconds later).
- **Faster start:** app icons are kept on disk (`%LOCALAPPDATA%\GalaxyStudio\Taskbar\icon-cache`, at most about 16 MB), so the bar has its icons at once after a restart. An app's icon is loaded again when the app is updated.
- **Lock:** the power menus in Start and the Control Center have **Lock**. With Cosmos Lock installed next to the other Cosmos apps, it shows Cosmos Lock's lock screen; otherwise Windows locks as usual. Win+L isn't changed and always locks the Windows way.
- **For Cosmos Lock:** the bar writes which apps have notifications to `%LOCALAPPDATA%\GalaxyStudio\Taskbar\unread_apps.json` (only app names and icons, never titles or message text), so the lock screen can show their icons.

## What's new in 0.3.3.1

- **Control Center popups are really blurred now.** Wi-Fi, Bluetooth, Sound, Quick Share and Second screen no longer lie as a see-through layer over the Control Center. Like One UI's quick panel, the tile you tap grows into the whole panel while the panel's own toggles, cards and sliders fade out and shrink slightly behind it. The popup then sits directly on the panel's blurred glass: no unblurred toggles behind it, no second outline, and the title sits at the top where the panel's header icons were. A popup is never bigger than the Control Center; long lists scroll inside it. Esc or OK closes the popup first, a second Esc closes the panel.
- **Bluetooth popup:**
  - **Connected** devices are on top, with the battery level when Windows knows it (Galaxy Buds: "Connected · 80% battery"). Your Buds3 Pro shows as Connected when they are.
  - The list updates live while it's open: connect or disconnect a device anywhere and it moves at once. Battery levels are re-read once a minute while the popup is open.
  - **Tap headphones or a speaker to connect or disconnect it**, the same way Windows' own Bluetooth settings do it. Other devices (controllers, mice, phones), or a device Windows refuses to switch, open Bluetooth settings.
  - The Bluetooth pill shows the connected device's name live too.
- **One clean edge on every popup.** The Now Bar card, menus, search, Start and the Control Center are cut exactly to their rounded card. Before, a second, larger rounded edge could show around the card, with a fine grain on it.
- **No grain.** Windows only blurs behind a popup while it's the active window. If a popup isn't active (for example when another app took the focus), it now shows the plain dark One UI card instead of Windows' grainy flat fallback, and switches to the blur as soon as it's active.
- Also runs on x64 Windows (the program manifest no longer says ARM64 only).

## What's new in 0.3.3

- **Cosmos Start menu.** Tap the Win key on its own, or click Start. It closes on Esc, a click outside, or Win again.
  - **Search pill on top:** start typing and you're in the bar's search with your text.
  - **Pinned:** 6 per row. Drag to reorder. Right-click for Unpin from Start / Pin to taskbar / Open file location / Uninstall. Uninstall opens Cosmos Settings' Apps page (or Windows' Installed apps); nothing is removed without you.
  - **All apps:** A–Z. Tap a letter to jump.
  - **Recommended:** apps and files you used lately (switch: More settings → **Recommended in Start**).
  - **Bottom row:** your account, and ⏻ for Lock, Sign out, Sleep, Shut down and Restart.
  - Every Win shortcut keeps working: Win+L, Win+D, Win+Shift+S, Win+V, Win+., Win+1…9 and the rest. The bar never holds the Win key back. It only adds an unused key press just before a lone Win is released, so Windows doesn't open its own menu. With a full-screen game or remote desktop in front, the Win key is left alone.
  - **Right-click Start** (Win+X style): Installed apps, Power options, Event Viewer, System, Device Manager, Network connections, Disk Management, Computer Management, Terminal, Terminal (Admin) through the normal UAC prompt, Cosmos Tasks, Cosmos Settings, Cosmos Files, Search, Run, Shut down or sign out, Desktop.
- **Sound popup:** in the Control Center, tap "Sound output", or click the speaker icon on the bar. It shows:
  - output devices (tap one to make it the default; if Windows refuses, Sound settings open);
  - microphones (tap to expand);
  - the volume slider and Mute;
  - **App volume**: one slider and mute per app playing sound (system sounds behind a checkbox).
- **Second screen popup (Cosmos Display 0.2.2):** in the Control Center, tap the label of the Second screen tile (the circle switches the tablet screen on and off). It shows the tablet and its state, Extend / Duplicate, the tablet's position (tap a spot on the mini map), quality for the current power source, and Touch & pen input.
- **Bluetooth:** the pill shows the connected device ("Buds3 Pro", or "2 devices"). The popup lists **Connected** devices first, then the other paired ones.
- **White highlights**, like One UI 9's quick panel: sliders, active toggles, switches, selections and the calendar's today circle are white with dark icons. Red, green, amber and the Now Bar's cover colour stay. `"accent": "Blue"` in settings.json switches back.
- **Notification center sizes itself:** the calendar sits at the bottom and the notifications above it. The panel grows upward with each notification and shrinks when you dismiss one; past the screen height the list scrolls. The live progress chip (exports etc.) is gone from here; it lives in the Now Bar.
- **The Control Center popups** (Wi-Fi, Bluetooth, Quick Share, Sound, Second screen) are raised glass cards over the blurred panel.
- **Cosmos Settings:** only its Taskbar messages reload the bar. Switching the built-in Select / Quick Share / Record, the Windows notification center, search history (Clear search history) and auto-hide all take effect at once.
- **Cosmos Shell (Explorer replacement), ready for daily use** (see "Experimental: Cosmos Shell" below):
  - **Startup programs:** your startup programs start once per sign-in. That covers Run, RunOnce (deleted after starting, like Explorer does) and the Startup folders; ones switched off in Startup apps are skipped.
  - **Cosmos Desktop** starts if it isn't running yet.
  - **Volume pop-up:** a One UI pop-up shows when the volume changes.
  - **Hotkeys:** Win+I opens Cosmos Settings, Win+X the Start button menu, Win+1…9 the bar's apps. **Ctrl+Shift+Alt+E** starts Explorer in an emergency.
  - **Command line:** `GalaxyTaskbar.exe --enable-shell` / `--restore-explorer` print what they did.
  - Every step is written to `taskbar.log` as "shell: …".

## What's new in 0.3.2

- **Now Bar, One UI style.**
  - The pill sits at the left edge (More settings → **Now Bar position**). Music takes the colour of the album cover, cross-fading when the song changes.
  - The player's icon sits in a ring that waves while playing. Long titles scroll while playing and pause at both ends; with Windows' animation effects off they're cut with "…".
  - Tap the pill and the card grows out of it: blurred cover, title and artist, a wavy progress line (tap or drag to seek where the player allows it), times, and shuffle / previous / play / next / repeat. The card is always on the blurred glass, also without a cover. Tapping outside, Esc, or the pill again shrinks it back.
  - Spotify's heart: see "Spotify heart" below.
- **Phone music on the Now Bar (Cosmos Link 1.4 on the phone):** the cover, position, and the player's own buttons, such as Spotify's "Add to Liked Songs", which the phone then presses. With the older phone app, the card shows the phone app's icon and no progress line.
- **Control Center:**
  - Tap the text of the Wi-Fi or Bluetooth pill, or long-press Quick Share: a popup grows out of the pill.
    - **Wi-Fi:** On switch, current network, available networks (tap to connect; Windows asks for the password of a new secured network).
    - **Bluetooth:** paired devices with their type.
    - **Quick Share:** all of Cosmos Share (since 0.3.4.9).
    - Details opens the full settings, OK closes.
  - Wi-Fi only scans while that popup is open.
  - Sliders glide when you change volume or brightness with the keys.
- **Calendar:** the notification center shows this week, Monday to Sunday. The month name, the handle, a swipe or the mouse wheel shows the whole month (it remembers your choice). ‹ › move by a week or a month, and **Today** brings you back.
- **Search:** finds every app: Start menu apps, Store apps and all Cosmos apps, with or without a Start menu entry. It also finds Windows Settings pages (in English or German). Matching ignores accents, finds word starts and initials ("gs" → Cosmos Studio), and knows German/English names ("Rechner" finds Calculator). The list is kept in `apps.json` and refreshed in the background.
- **Motion:** apps hop when launched from the bar, menus grow from where you clicked, banners slide out as well as in. All of it turns into short fades with Windows' animation effects off or Battery saver on.
- **Text never runs past a card's edge:** long titles end with "…", and in "Title · Artist" the artist is shortened first.
- **Cosmos Settings:** right-click the bar → **More in Cosmos Settings** opens its Taskbar page. When Cosmos Settings changes the taskbar's settings, the bar applies them at once, and the bar's own saves keep changes made there.

## What's new in 0.3.1.2

- **App icons stay right while an app runs.** For a running desktop app the bar now uses the app's own exe icon first. Before, Cosmos apps that give their window an app ID (Cosmos Studio, for example) got Windows' generic window icon from it. An empty or transparent window icon never replaces a good one. If an exe has no icon yet, the bar asks again 1 s and 3 s after its window appears, because some apps set the icon a moment later. When an app is updated on disk, the bar loads its new icon.
- **Phone notifications show the phone app's real icon** (WhatsApp, Instagram, Gmail…) in the notification center and on banners. Icons are stored in `%LOCALAPPDATA%\GalaxyStudio\Taskbar\phone-icons` (at most 5 MB). Until an icon has arrived, there's a coloured tile with the app's initial.
- **Now Bar preview** (finished in 0.3.2, see above):
  - The pill sits at the **left edge** of the bar (More settings → **Now Bar position**: Left edge / Next to the icons). With the apps aligned left, it goes right after them.
  - Music shows the player's icon in a ring that waves while playing, and the title scrolls when it doesn't fit.
  - Tap the pill and the card grows out of it: blurred cover, a wavy progress line (tap or drag to seek where the player allows it), and shuffle / previous / play / next / repeat.
  - Spotify's heart: see "Spotify heart" below.

### Spotify heart (Add to Liked Songs)

The Now Bar card can show Spotify's own heart for songs playing in the Spotify app on this laptop. Spotify only allows this through your own free "app" at Spotify:

1. Open https://developer.spotify.com/dashboard, sign in with your Spotify account, and click **Create app**.
2. Enter any name and description (for example "Cosmos Taskbar"). Under **Redirect URIs**, add exactly `http://127.0.0.1:47833/callback` and click Add. Tick **Web API**, accept the terms and save.
3. Open the app's **Settings** and copy the **Client ID**. You don't need the Client secret.
4. In Cosmos Taskbar: Settings → More settings → **Spotify**. Paste the Client ID and click **Connect Spotify**. Your browser opens Spotify's "Allow access" page; click **Agree**. The tab then says Cosmos Taskbar is connected.

Cosmos Taskbar only asks for your library and playback state, never your password. The sign-in is stored encrypted for your Windows user in `%LOCALAPPDATA%\GalaxyStudio\Taskbar\spotify.bin`. **Disconnect** removes it. You can also remove access at spotify.com → Account → Apps.

## What's new in 0.3.1.1

- **Windows come back from the bar the way they were.** Clicking the icon of a minimized window restores it, maximized if it was maximized. The bar checks again after 150 ms and 400 ms: a window that is still minimized, or came back un-maximized, is fixed, and only then is it brought to the front. A click minimizes only a window that is really in front. Previews use the same path. `taskbar.log` gets one line per restore, e.g. `activate: Chrome_WidgetWin_1 iconic=true restore_max=true after=zoomed fg=ok`.
- **Clean live blur, no grain.** The frosted noise is gone from the bar and every panel. The bar uses Windows' plain blur instead of acrylic (which adds its own noise layer), and our tint sits on top. The switch is now called **Blur behind panels** (More settings).
- Music on the Now Bar pill takes the colour of the album cover.

## What's new in 0.3.1

- **Space works again everywhere.** On 0.3.0 a plain Space could open the search and never reach the app you were typing in (after a missed Alt key-up, e.g. after Win+L or Alt+Tab, the bar thought Left Alt was still held). Now the search only opens when Windows itself reports Left Alt as held at that moment; AltGr+Space, Ctrl+Alt+Space and Space alone always go to your app. If you used "Turn off Alt+Space.bat", 0.3.1 switches **Left Alt+Space opens search** back on once; turn it off again in More settings if you prefer.
- **No dark box around the search panel and previews.** 0.2.1 had saved `"glass_popup": "accent"` in settings.json, so 0.3.0's rounded blur never applied. 0.3.1 changes it to `"auto"` once, and surfaces that use the rounded blur switch the window-wide blur off explicitly.
- **Search panel fits its content**: recents, Top apps and Quick actions, no empty blur. It closes without the old panel (with its own Search field) flashing up.
- **Real app icons** in search results and recents (Cosmos apps and other apps started by their exe showed a grey letter).
- **The real network icon.** On Wi-Fi the bar showed an Ethernet icon: since Windows 11 24H2, reading the Wi-Fi connection needs location access, and without it the bar fell back to "wired". Now it uses Windows' own connection profile: Wi-Fi with 4 strength levels, Ethernet only for a real cable, mobile data, a hotspot icon on your phone's hotspot (needs Cosmos Share connected to the phone), a small "!" without internet and a small cross when disconnected. The tooltip shows the network name, and the signal % and band (2.4/5 GHz) when location access for desktop apps is on.
- **Phone battery off the bar by default.** The Control Center's phone card still shows it; to get it back on the bar: More settings → **Show phone battery in the taskbar**.
- **Start-up doesn't resize maximized windows twice**: the bar waits up to 3 s for the hidden Windows taskbar to give up its strip, then reserves its own strip once.

## What's new in 0.3.0

- **Search box in the bar**, Left Alt+Space, and a history of what you opened from the search (see "What's on the bar").
- **New Control Center**, like One UI's quick panel: account picture, edit, power and settings at the top; big **Wi-Fi** and **Bluetooth** pills (the round chip switches, the text opens the list of networks/devices); then round toggles, 5 per row. Only the first **two rows** show until you tap the handle under them (or scroll/swipe there), and it remembers what you chose. ✎ edits: ◀ ▶ move a toggle (the first 10 are the ones that show when collapsed), the middle button hides or shows it. New toggles: Location and Cosmos Link. The panel is exactly as tall as its content.
- **Motion:** panels and the search rise 28 px out of the bar while fading in (260 ms) and sink back when they close (200 ms). Toggles fill with a short pulse, and expanding the toggles reveals the rows one after the other. With Windows' "Animation effects" off or Battery saver on, there are only short fades.
- **Fixes from 0.2.1:**
  - No more dark square box behind tooltips, previews or the Control Center. Panels that take the focus (Control Center, notifications, search, menus) blur behind a rounded card. Tooltips, previews and banners are solid dark cards.
  - Only one bar popup is open at a time.
  - A maximized window you minimize and bring back from the bar comes back maximized. The bar now minimizes and restores windows the way Windows' own taskbar does.
  - Hover previews are one rounded card: the title row is on top, and the blue outline only shows while you point at the thumbnail.
  - The bar reserves its strip only when its size actually changes; every change is written to `taskbar.log` together with the resulting work area.
  - The Cosmos Select and touch keyboard buttons are gone from the bar (switches in More settings). The Start button is the Windows 11 four-pane logo with its blue gradient.

## What's new in 0.2.1

- **Real blur behind the glass.** The Control Center, notifications, menus, previews, search and banners now blur what's behind them even when they aren't the active window, with a much lighter tint (panels 34 %, menus 40 %, bar 42 %, at most +12 % over bright wallpapers) and finer grain, so the colours behind glow through like One UI 9's quick panel.
- **The bar stays usable on the desktop.** With Cosmos Desktop (or the plain desktop) in front, Windows thought a full-screen app was running and the bar stepped behind it, so clicks on the bar landed on the desktop. The desktop never counts as full screen now, and the bar comes back on top whenever the desktop is in front (Win+D, Show desktop, a click on the wallpaper). Cosmos Desktop 0.2.1 also stops its window above the taskbar.
- **Pins are kept.** Every pin, unpin and reorder is saved right away (and once more when the bar quits). If `settings.json` can't be read, it's kept as `settings.json.bak`, your pins are rescued from it, and nothing overwrites it with defaults. Cosmos apps you unpinned no longer come back at the next start. Problems saving are written to `taskbar.log`.
- **Import Windows taskbar pins:** Settings → More settings → Pinned apps → **Import** adds the apps pinned to the Windows taskbar that aren't on Cosmos Taskbar yet.
- `taskbar.log` now gets one line per start (where the settings were read from and how many pins), and one `glass:` line per surface. If the log folder can't be written, the lines go to `%TEMP%\GalaxyTaskbar.log`. The log keeps the last 1–2 MB.

### Glass switches for testing (settings.json)

In `%LOCALAPPDATA%\GalaxyStudio\Taskbar\settings.json`, then restart the taskbar:

| Key | Values | What it does |
|---|---|---|
| `"glass_popup"` | `"auto"` (default), `"accent"`, `"blurbehind"`, `"hostbackdrop"` | auto: rounded blur on panels that take the focus, solid tooltips and previews, live blur on banners. accent/blurbehind: window-wide blur (on Windows build 26340 it fills the whole popup rectangle, the "square box"). hostbackdrop: rounded blur everywhere (flat when a popup isn't active) |
| `"glass_tint"` | `0.0` to `1.0` | One tint for every surface, instead of the defaults above |
| `"glass_bar"` | `"auto"`, `"accent"`, `"backdrop"` | How the bar itself blurs (auto: edge to edge = accent) |

## What's new in 0.2.0

- **Control Center opens on every tap.** A click on the Wi-Fi, sound or battery icons (or the clock) now always opens its panel, also when the click comes without any mouse movement before it (touch taps, remote-control and automation tools). Clicks that arrive while the bar is busy are no longer lost. If another app grabs the focus right after the panel opens, the panel takes it back once instead of closing.
- **One UI 9 colours** on the bar's solid surfaces, Settings and the Control Center: background #000000, cards #171717, pressed #2A2A2A, dividers #2E2E2E, text #FAFAFA / #A6A6AB, system blue #3E91FF for toggles, selection and the primary button; red #FF5A52 for low battery and "close", amber #FFB224 for Battery saver and apps asking for attention.
- **Settings tidied:** 28 px title, section names in grey, 56 px rows, 20 px rounded groups, pill buttons, spacing on the 4/8/12/16/24/32 scale. Long hints wrap next to their switch instead of running under it at 125 % scaling.
- **No duplicate Quick Share tile:** with Quick Share built in, the separate "Nearby share" tile is gone.
- **Menus grow with their labels**, so long app names and "Quit and restore Windows taskbar" are never cut off.
- **Cosmos Share 0.2.0, Cosmos Select 0.2.0 and Cosmos Record 0.2.0** built in, with Cosmos Relay (Relay server) in Share.
- **Updates:** a second start of GalaxyTaskbar.exe (which only opens Settings of the running bar) no longer counts as a failed start of a new version, so it can't trigger an automatic rollback.

## How to undo everything

| What | How to undo it |
|---|---|
| Cosmos Taskbar running and the Windows taskbar hidden | Right-click the bar → **Quit and restore Windows taskbar**. Or Settings → **Restore Windows taskbar and quit**. |
| Keep Cosmos Taskbar but bring back the Windows taskbar | Right-click the bar → **Show Windows taskbar**. |
| Cosmos Taskbar froze | It notices within about 6 seconds: it puts the Windows taskbar back, writes `taskbar.log` and starts itself again. After 3 freezes within 2 minutes it stops and leaves the Windows taskbar in place. Send Claude the `taskbar.log` line: it says what the bar was doing, plus the call stack. |
| Cosmos Taskbar keeps freezing | Start it with `GalaxyTaskbar.exe --safe`. That turns off the built-in apps (Select, Quick Share, Record), window previews, Index search, Control Center radios and the update check. If that runs, turn on **Safe mode** in Settings → More settings to keep it that way while you look for the cause. |
| Cosmos Taskbar crashed or was killed | Start GalaxyTaskbar.exe again, then quit it from its menu. Or run `GalaxyTaskbar.exe --restore` (in File Explorer's address bar or Win+R, using the full path). That restores the Windows taskbar and shows "The Windows taskbar is back to normal." |
| Still stuck with an auto-hidden Windows taskbar | Settings > Personalization > Taskbar > Taskbar behaviors > untick **Automatically hide the taskbar**. Apart from the notification switch below, that's the only Windows setting Cosmos Taskbar changes. |
| Start with Windows | Settings → turn off **Start with Windows**. This removes `HKCU\...\Run\GalaxyTaskbar`. |
| "Replace Windows' notifications" | Turn the switch off in Settings. Cosmos Taskbar also undoes it whenever it quits or crashes. Windows' main notification switch goes back to how it was before. |
| App identity for notifications (no longer needed since 0.3.4.3) | `Get-AppxPackage GalaxyStudio.Taskbar \| Remove-AppxPackage` |
| Cosmos Shell (experimental, below) | Settings → **Restore Explorer as shell**, the desktop shortcut **Restore Windows shell**, or `GalaxyTaskbar.exe --restore-explorer` |

Cosmos Taskbar stores its own data in these places:

- `%LOCALAPPDATA%\GalaxyStudio\Taskbar\` (settings.json, undo.json, perf.jsonl)
- `HKCU\Software\GalaxyStudio\Taskbar` (the saved Windows taskbar state)

Deleting both removes every trace.

## Fn keys

Cosmos Taskbar never blocks any key. Brightness, volume, mute, mic, media, Print Screen, F-keys and the Samsung Fn shortcuts all keep going to Windows and to Samsung's tools.

To check which keys reach Windows: Settings → More settings → **Fn keys test** → turn on **Show the keys Windows receives**, then press each Fn combination.

## Experimental: Cosmos Shell replaces Explorer

In this mode Explorer doesn't run as the Windows shell; Cosmos Taskbar takes its place. It's off by default and only applies to your user.

**Desktop icons:** Cosmos Desktop (0.3.2 or newer) shows them by itself while Cosmos Shell runs.

**Turn it on:** Settings → More settings → **Experimental** → **Use Cosmos Shell from next sign-in** → confirm, then sign out and back in.

**Get Explorer back:**

- **Right now:** press **Ctrl+Shift+Alt+E**, or right-click the bar → **Quit and switch to Explorer**. Cosmos Shell comes back at the next sign-in.
- **For good:** double-click **Restore Windows shell** on the desktop or find it in Cosmos Start, or use Settings → **Restore Explorer as shell**.
- **If the screen stays empty:** press Ctrl+Alt+Del → Task Manager → Run new task → `explorer.exe`. To undo it for good from there, run `GalaxyTaskbar.exe --restore-explorer` with its full path.
- **By itself:** if Cosmos Shell crashes or hangs twice within 2 minutes, Explorer starts.
- **If GalaxyTaskbar.exe is missing:** GalaxyShellGuard.exe starts Explorer and says so. Install Cosmos Taskbar again to get Cosmos Shell back.
- **If the screen stays empty all the same:** press **Ctrl+Shift+Esc** (or Ctrl+Alt+Del > Task Manager), choose **Run new task**, type `explorer` and press Enter. To make it last, run this the same way, then sign out and in: `reg delete "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /f`

**What you'd notice without Explorer:**

- Windows' own Start menu, Quick Settings, notification center and calendar are gone. Cosmos Start, the Control Center and the notification center replace them.
- Some Win+key shortcuts may do nothing. Win alone, Win+E, D, R, I, X, A, N, Win+1 to 9, Win+Shift+S and Ctrl+Shift+Esc are handled by Cosmos Taskbar.
- Notifications from some apps may be missing or come late. Pop-ups from tray icons are shown by Cosmos Taskbar.
- Startup programs come one after the other, usually within half a minute after sign-in.

Folder windows and Open/Save dialogs still come from Windows. Ctrl+Alt+Del and Win+L always work.

## Command line

| Switch | What it does |
|---|---|
| `--restore` | quits a running Cosmos Taskbar and makes sure the Windows taskbar is shown |
| `--quit` | quits a running Cosmos Taskbar quietly |
| `--enable-shell` | Cosmos Shell replaces Explorer from the next sign-in (HKCU only; prints the result) |
| `--restore-explorer` | makes Explorer the shell again |
| `--safe` | starts with the built-in apps, previews, Index search, Control Center radios and the update check turned off (for finding a part that misbehaves) |
| `--perf` | writes one line per second to `%LOCALAPPDATA%\GalaxyStudio\Taskbar\perf.jsonl` (start time, frame times, RAM, CPU %) |

## Licence

This build includes Cosmos Share, so Cosmos Taskbar as a whole is under the GNU GPL v3. See `LICENSE.txt` and `THIRD-PARTY-NOTICES.txt`. Windows Firewall only allows the listening program, so to let phones find this laptop, allow it once: Cosmos Share → More → Settings → More settings → Windows Firewall.
