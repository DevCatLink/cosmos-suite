# Cosmos Play — how to use

Version 0.3.0 (laptop and desktop PC): One UI 9 look in the Game Launcher purple, a calmer start screen (cards centred,
one hint line), One UI menus, and built-in updates.

Cosmos Play streams games (or the whole desktop) from your gaming PC to your Galaxy Book
(or to another Windows PC with the x64 version).
It works with **Sunshine** (free) and with NVIDIA GeForce Experience GameStream, just like
Moonlight, and uses the same protocol. You can keep the official Moonlight installed: both
can be paired with the same PC.

## 1. Set up the gaming PC (once)

1. Install **Sunshine** on the gaming PC (github.com/LizardByte/Sunshine → Releases).
2. Open the Sunshine web page on that PC: `https://localhost:47990` (accept the browser
   warning, create a user name and password).
3. Leave it running. Sunshine starts with Windows by default.

The PC and the Galaxy Book must be on the same network (same Wi-Fi/router, or the laptop
on the PC's network cable side). Windows Firewall on the PC must allow Sunshine (its
installer does this).

## 2. Pair Cosmos Play with the PC (once)

1. Open **Cosmos Play**. The PC appears on the start screen within a few seconds
   ("Tap to connect"). If it doesn't, press **+** and type the PC's IP address
   (Sunshine shows it, or run `ipconfig` on the PC).
2. Tap the PC. Cosmos Play shows a big **4-digit PIN**.
3. On the PC, in the Sunshine web page, open the **PIN** tab, type the PIN, give the
   laptop a name (for example "Galaxy Book") and press **Send**.
4. Cosmos Play says "Paired" and shows the PC's apps.

(With GeForce Experience, the PIN box pops up on the PC by itself.)

## 3. Stream

- Tap **Desktop** (Sunshine's default) to see the PC's screen, or any game you added
  in Sunshine → Applications. Box art loads from the PC and is cached.
- A running app shows a green **Running** badge: tap it to **resume**, or use
  **Quit app** at the top to close it on the PC.
- On battery, Cosmos Play uses the **Battery** preset (720p, 60 fps, 10 Mbit/s) and warns
  you below 20 % battery. You can turn that off in Settings.
- On your phone's hotspot (a metered connection) it asks first and offers the Battery
  preset — streaming at 20 Mbit/s uses about 9 GB per hour.

While a stream runs, **Cosmos Taskbar's Now Bar** shows "Playing <game>" with the PC, frames per
second and delay, plus **Disconnect** and **Quit game** buttons.

While a stream runs, the other Cosmos Suite apps pause their background work
(Cosmos Play writes `%LOCALAPPDATA%\GalaxyStudio\gaming.flag`), and Windows holds back
notifications while the stream is full screen.

## 4. The stats overlay

Open it with **Ctrl+Alt+Shift+S** or a **three-finger tap** on the screen. It shows:

- video size and frames per second (shown / received), the decoder in use,
- network speed, round-trip time and lost frames (and how many the error correction fixed),
- host encode time, decode time (median and 95th percentile), render time,
  receive-to-screen latency, frames dropped,
- audio buffer, battery level and power draw in watts, and whether the CPU is throttled.

Its buttons (big enough for touch): back to the game, touch keyboard, mouse mode,
system keys, full screen/window, Cosmos Record (record / screenshot, if installed),
**Disconnect**, and **Quit app and disconnect**.
While the overlay is open, mouse and touch go to the overlay, not the PC.

## 5. Settings per PC

On a PC's games screen tap ⋯ → Stream settings (or ⋯ on the PC card). The first page has Quality (Battery / Balanced / Best), Full screen, Mouse and Touchscreen; everything else is under **More settings**:

| Setting | What it does |
|---|---|
| Preset | **Battery** 720p/60/10 Mbit/s · **Balanced** 1080p/60/20 Mbit/s (default) · **Best** 1080p/60/40 Mbit/s · **Sharp** 1440p/60/60 Mbit/s |
| Resolution / frame rate / bitrate | your own mix ("Custom"), up to 150 Mbit/s and your screen's own rate. **This screen** is your screen's own resolution, offered when it isn't one of the usual ones: the sharpest picture, without black bars if the gaming PC can show that size. More pixels and more frames need a higher bitrate. |
| Codec | **HEVC** (default, best quality per Mbit/s) or **H.264**. Without a hardware HEVC decoder (Microsoft Store: "HEVC Video Extensions") Cosmos Play uses H.264 automatically. **AV1** is offered only on a device that decodes it in hardware (with "AV1 Video Extension" from the Microsoft Store); a line under Codec suggests it when the gaming PC can send it too. |
| HDR | off by default (HDR games are shown in SDR colours) |
| V-Sync | **off** = lowest latency (may tear), **on** = smooth |
| Frame pacing | shows every frame evenly instead of always the newest |
| Audio | stereo or 5.1; optionally keep playing on the PC too |
| Mouse | **Games** (mouse captured, raw movement) or **Desktop** (pointer goes where you point) |
| Touchscreen | **Trackpad** (drag moves the pointer, tap = click, tap-tap-drag = drag, two-finger tap = right click, two-finger drag = scroll), **Direct** (touch where you want to click; hold = right click), **Multi-touch** (sent to the PC as real touch; Sunshine only) |
| Nintendo buttons | **By position** (the bottom button acts as A, like an Xbox pad) or **As labelled** |

App-wide Settings (gear on the start screen): Battery preset on battery, ask on metered
networks, show stats at start, send system keys (Win, Alt+Tab) to the PC, and the name the
PC shows for this laptop.

## 6. Controllers

- **Xbox / XInput controllers** work right away (USB, Bluetooth or wireless adapter),
  including rumble.
- **Nintendo Switch Pro Controller**: pair it with Windows over Bluetooth
  (hold the small sync button on top, then Settings → Bluetooth → Add device). Cosmos Play
  reads it directly: all buttons, sticks (with the controller's own calibration), rumble,
  battery level (shown on the PC), and the player light shows its number.
- Up to 4 controllers. The PC sees them as Xbox controllers (Sunshine).
- In Cosmos Play's menus the controller navigates too: D-pad/left stick moves, **A** selects,
  **B** goes back.
- **Start + Select + L + R** together: disconnect from the stream.

## 7. Keyboard and mouse shortcuts while streaming

| Keys | Action |
|---|---|
| Ctrl+Alt+Shift+**Q** | disconnect (the game keeps running on the PC) |
| Ctrl+Alt+Shift+**S** | stats overlay |
| Ctrl+Alt+Shift+**Z** | send / don't send system keys (Win, Alt+Tab…) to the PC |
| Ctrl+Alt+Shift+**X** | full screen ↔ window |
| Ctrl+Alt+Shift+**M** | mouse: games ↔ desktop |
| Ctrl+Alt+Shift+**D** | minimise |
| Ctrl+Alt+Shift+**V** | type the text you copied on this device into the PC (also a button in the overlay) |
| Three-finger tap | stats overlay |

When system keys go to the PC (the default), Win, Alt+Tab and Alt+F4 act on the PC while
the stream window is in front. Ctrl+Alt+Del always stays on the laptop.

## 8. Waking the PC

If the PC is off or asleep, its card says **Offline**. Tap it (or **⋯ → Wake PC**) to send a
wake-on-LAN packet (the PC must have wake-on-LAN enabled in its BIOS/network adapter, and
Cosmos Play must have seen it online once to learn its network address; until then the card's
tooltip says "no MAC address saved for wake-on-LAN yet" and Wake isn't offered).

## Updates

Cosmos Play updates itself from GitHub like the other Cosmos Suite apps: Settings →
**Updates** (Check now, automatic, channel, roll back). When an update has been downloaded, an
"Update ready – Restart to update" chip appears next to the + button on the start screen. It never
restarts during a stream.

## 9. If something doesn't work

- **The PC isn't found**: add it by IP (+). A paired PC that got a new IP address is found
  again by itself while the start screen is open (the PC and Sunshine must be running). Check both devices are on the same network.
- **"Wrong PIN" / pairing fails**: try again; type the PIN exactly as shown.
- **Connects, then "No video arrived"**: the PC's firewall blocks UDP 47998–48000
  (Sunshine's installer normally opens them).
- **Stutters**: open the overlay. High "lost frames" → lower the bitrate or move closer to
  the router; "CPU throttled" → the laptop is hot, use the Battery preset.
- A log of the last stream is in `%LOCALAPPDATA%\GalaxyStudio\Play\play.log`.

## Files

- `%LOCALAPPDATA%\GalaxyStudio\Play\hosts.json` — your PCs and their settings
- `client.pem` / `client.key` — Cosmos Play's pairing certificate (delete both to start
  over; you then pair again)
- `boxart\` — cached box art, `play.log` — last stream's log
- `perf.jsonl` — performance log, only when started with `--perf`

## Licence and source

Cosmos Play is free software under the **GNU GPL version 3** (because it is built on
moonlight-common-c). See `LICENSE.txt`, `THIRD-PARTY.txt` and `SOURCE.txt` in this folder;
the complete source code is in `GalaxyPlay-source.tar.gz` (Cosmos Play's own code, the
`galaxy-update`, `window_state` and `device_info` libraries it links, moonlight-common-c and libopus).

## What's new in 0.3.0
- **Type copied text**: Ctrl+Alt+Shift+V, or the button in the overlay, types what you copied here into the gaming PC,
  for example a long address or a chat message. Up to 10,000 characters. The PC needs Sunshine.
- New quality **Sharp**: 1440p, for a fast network. The frame rates offered fit your screen, and the bitrate goes up to 150 Mbit/s.
- The sound follows when you plug in headphones or choose another output during a stream. Before, it stayed on the old one,
  or went silent when that one was unplugged.

## What's new in 0.2.7
- Ready for the Galaxy Book4 Edge: the gaming PC sees this device's real name. A name that an older version
  filled in by itself is replaced, also when your settings were copied from another laptop.
- Stream settings offer **This screen**, the resolution of the screen the window is on.
- AV1 is suggested when both this device and the gaming PC can use it.

## What's new in 0.2.6
- The pairing page shows all four digits of the PIN again and fits small windows.
- The ⋯ menus are no longer as wide as the window.

## What's new in 0.2.5
This version only fixes bugs:
- Keys, mouse buttons and touches no longer stay pressed on the PC after opening the overlay with
  Ctrl+Alt+Shift+S, switching windows or disconnecting.
- The screen no longer switches off in the middle of a game played with a controller.
- 1080p video no longer shows a thin strip of padding at the bottom edge.
- A controller stops vibrating when the stream ends, a Switch Pro Controller reports its real battery
  level, and a second controller no longer makes the menus react twice.
- A saved PC that is also found under another name or address no longer hangs at "Checking…".
- After a graphics driver restart the window comes back by itself instead of staying frozen.
- A damaged list of PCs is kept as `hosts.damaged.json` instead of being overwritten.
- Each page keeps its own scroll position, and Cosmos Play closes at once.

## What's new in 0.2.4
- The suite is now called Cosmos Suite.
- Privacy: the program and its source archive no longer contain details of the private update server.

## What's new in 0.2.3
- The window no longer redraws while nothing happens, so it no longer keeps the processor busy while it is just open.
- A paired PC whose IP address changed is found again without pairing.
- Games without box art, and a PC without any games, no longer make Cosmos Play ask the PC over and over.
- Hints name the real size and refresh rate of your main screen, and the texts fit a desktop PC too.

## What's new in 0.2.1
- New One UI 9-style app icon: a purple squircle with a white gamepad, in the colour of Samsung's Game Launcher app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. Full screen during a stream isn't remembered (it always starts in a window). Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.
