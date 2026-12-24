# Cosmos Display

Use your **Galaxy Tab S6 Lite** as a second screen for the **Galaxy Book S**, with touch and S Pen
(pressure, hover, side button, eraser) going back to Windows. Part of Cosmos Suite.

What's in this folder:

| File | Where it goes |
|---|---|
| `GalaxyDisplay.exe` + `libunwind.dll` | Laptop: `C:\Cosmos Suite\GalaxyDisplay\` |
| `GalaxyDisplay.apk` | Tablet (sideload, see below) |
| `HOW TO USE.md` | This guide |

The same app also runs on a desktop PC with Windows 11 x64: see section 7.

Version 0.2.11 (Windows) / 1.2.0 (tablet): One UI 9 look (true black, #171717 cards, system blue),
a compact laptop window, one status line instead of a status pill, and built-in updates.

## 1. Install the app on the tablet (sideloading)

1. Copy `GalaxyDisplay.apk` to the tablet: Cosmos Share / Quick Share, a USB cable (shows up as
   *Tablet → Download*), or `adb install GalaxyDisplay.apk`.
2. On the tablet open **My Files → Downloads** and tap `GalaxyDisplay.apk`.
3. Android asks to allow installs from My Files: **Settings → allow from this source**, go back, **Install**.
4. "Cosmos Display" appears in the app drawer. It needs no permissions besides the network.

**Coming from 1.1.1 or older?** Uninstall Cosmos Display on the tablet first, once: version 1.1.2 is signed
with a new key, and Android refuses it as an update. Then pair the tablet with the laptop again (section 2).

It works on every Tab S6 Lite: 2020 (SM-P610/P615, Exynos 9611), 2022 (SM-P613/P619,
Snapdragon 720G) and 2024 (SM-P620/P625, Exynos 1280), Android 11 or newer.

## 2. Pair (once)

1. Laptop: open **Cosmos Display** → **Pair a tablet**. It shows a 6-digit code and a QR code.
2. Tablet: open **Cosmos Display** → **Pair with laptop**, tap **Pair with <your laptop>** and type the code.
   - Or scan the QR code with the tablet's **Camera** app and tap the link: Cosmos Display opens and pairs by itself.
   - Laptop not found (some hotspots block searching)? **More options → Enter the laptop's address**
     (the address is shown on the laptop under **More options**).
3. Done. From now on the tablet connects by itself when you open the app.

Pairing pins both devices' certificates (TLS 1.3, both sides checked); unpaired devices can't
connect. Remove a pairing on either side under **More options**.

## 3. Use it

Both apps have one card with one big button; everything else is under **More options** at the
bottom of that card. The laptop window is small and sizes itself to what it shows (it grows when
you open More options, and shrinks back when you close them).

- **Tablet**: open Cosmos Display (or tap **Connect**). It finds the laptop on the same Wi-Fi,
  your phone's hotspot or the USB cable.
- **Laptop**: the picture starts by itself (turn that off under More options → Settings), or click
  **Connect** / press **Ctrl+Alt+D**. **Disconnect** (or Ctrl+Alt+D again) stops it.
- **Now Bar**: while the tablet is connected, Cosmos Taskbar's Now Bar shows it with the current
  delay and a Connect / Disconnect button.
- **On the tablet while streaming**: tap the small bar at the top edge for **Keyboard**,
  **Rotate**, **Touchpad** and **Disconnect** (they hide by themselves; Back also opens them).
  Touchpad: one finger moves the mouse, tap = click, two-finger tap = right click, two fingers = scroll.
- **S Pen** works like a Windows pen (Windows Ink, OneNote, Photoshop…): pressure, hover, side
  button, eraser where supported. Your palm is ignored while the pen is near the screen.
- The tablet stays awake only while connected. Screen off or leaving the app disconnects cleanly;
  the laptop switches the virtual monitor off again.

**More options** on the laptop:
- **Show on the tablet**: **Second screen** (a real extra monitor; needs the driver, section 5;
  choose Left / Right / Above), **Mirror** (copy of the laptop screen), **One window** (pick a window).
- **Quality**: **Battery** (1600 × 960, up to 30 fps), **Balanced** (2000 × 1200, up to 60 fps),
  **Smooth 60** (2000 × 1200, 60 fps); one choice for plugged in and one for on battery (default Battery).
- Paired tablets, the display driver, USB help, settings (auto-start, tablet input, shortcut, performance log).
- **Updates**: Cosmos Display updates itself from GitHub like the other Cosmos Suite apps
  (Check now, automatic updates, channel, roll back). When an update is downloaded, an
  "Update ready – Restart to update" chip appears above the card; it never restarts while the
  tablet is showing something.

**More options** on the tablet: paired laptops, enter an address, USB help, "Show speed and delay while
streaming", **Battery & memory**.

Nothing changes on the screen = nothing is sent; the tablet keeps the last picture.

## 4. USB for the lowest latency

Plug the tablet into the laptop with a USB-C cable, then **either**:

- **USB tethering** (no tools needed): tablet **Settings → Connections → Mobile Hotspot and
  Tethering → USB tethering** on. The laptop gets a small network over the cable; Cosmos Display
  finds the laptop there and prefers it (status shows "USB").
  On the Wi-Fi-only tablets (SM-P610/P613/P620) the switch may be missing; use ADB then.
- **ADB** (developer option): enable *Developer options → USB debugging* on the tablet, then on the laptop run
  `adb reverse tcp:47830 tcp:47830`. The tablet reaches the laptop at 127.0.0.1 over the cable.
  Run it again after replugging.

Over Wi-Fi it also works on your phone's hotspot (laptop and tablet both on it; traffic stays
local, no mobile data used). Cosmos Display shows **Phone hotspot** in that case.

## 5. The virtual display driver (for "Second screen")

**On the laptop (Windows 11 on ARM) this driver can't be installed at the moment.** Windows there only accepts
display drivers signed by Microsoft, and this one is signed by its makers only. Cosmos Display doesn't offer
the install any more; the rest of this section applies once a Microsoft-signed version exists. Turning off
Secure Boot or driver signature checks would be needed to force it: don't.

Windows can only add a monitor through a display driver. Cosmos Display uses the open-source
**Virtual Display Driver** by MikeTheTech / VirtualDrivers (MIT licence), release **26.12.2**, its
ARM64 package (`VirtualDisplayDriver-ARM64.Driver.Only.zip`, SHA-256
`51955ad1d1ad2861d3970c949a02826d19fbcce4b49cccf826770f125924ae07`). The three driver files are
built into GalaxyDisplay.exe and checked by hash before use.

- It is an *Indirect Display* driver that runs in user mode (WUDFHost), not a kernel driver.
- It is signed by **SignPath Foundation** (Authenticode, GlobalSign CA), **not by Microsoft**.
  Windows therefore asks once: *"Would you like to install this device software? Publisher:
  SignPath Foundation"* - choose **Install**. Test-signing / boot settings are never touched.
- Install: Cosmos Display → **More options** → *Virtual display driver* → **Set up…** shows exactly what is
  installed → **Install** → one Windows admin prompt (+ the publisher prompt). It creates the
  device *Display adapters → Virtual Display Driver*, writes its settings to
  `C:\VirtualDisplayDriver\vdd_settings.xml` (the tablet's modes: 2000×1200, 1600×960 and their
  portrait versions) and adds a firewall rule "Cosmos Display" limited to the local network.
- The virtual monitor is switched **off** whenever nothing streams, so windows never get lost on it.
- Uninstall: same card → **Uninstall…** → **Uninstall** (removes the device, the driver package,
  the settings folder and the firewall rule).
- If the laptop screen ever stays black after a Windows/GPU driver update: Safe Mode → Device
  Manager → Display adapters → remove "Virtual Display Driver" (the driver's own advice).

Without the driver, **Mirror** and **One window** still work.

## 6. Measuring latency and performance

- Laptop: start `GalaxyDisplay.exe --latency-test` (or with it running: run the command again).
  While streaming it shows a millisecond clock on the laptop screen and one on the tablet's
  screen (second-screen mode). Take a phone photo of both screens: the difference between the
  two clocks is the true glass-to-glass latency. The tablet also shows its own estimate
  (capture → on screen, clock-corrected) at the bottom.
- `GalaxyDisplay.exe --perf` (or More options → Settings → Performance log) writes one line per second to
  `%LOCALAPPDATA%\GalaxyStudio\Display\perf.jsonl`: capture→encode ms (avg/p95), bitrate, fps,
  laptop CPU %, RAM, latency to the tablet screen, RTT, and the tablet's decode ms and dropped frames.
- Tablet: **More options → Battery & memory** shows memory (PSS), data received/sent,
  wake-ups and the decoder in use.

## 7. On the desktop PC (x64)

Copy `GalaxyDisplay.exe` and `libunwind.dll` into one folder (the Cosmos Suite setup does this for you) and
start it. Pairing, Mirror, One window, touch, pen and USB work as described above; "laptop" in this guide
then means the PC. The differences:

- **Firewall:** click **More options → Allow on the local network (firewall)** once (one admin prompt).
  On the laptop, installing the driver does this.
- **Second screen:** the built-in driver is ARM64 only, so this version neither installs nor removes one.
  Install the x64 **Virtual Display Driver** from
  https://github.com/VirtualDrivers/Virtual-Display-Driver/releases yourself, then **More options →
  Virtual display driver → Check again**. The first time you use Second screen, Cosmos Display writes the
  tablet's modes to `C:\VirtualDisplayDriver\vdd_settings.xml` and keeps a copy of your own file next to it
  (`vdd_settings.before-galaxy-display.xml`). If Windows doesn't allow that, the tablet shows a copy of the
  main screen instead and the window says why.
- **Mirror** shows the main screen, scaled down to fit the tablet.
- **Quality** has one row, because there is no battery.

## Command line

`GalaxyDisplay.exe [--toggle] [--show] [--background] [--pair] [--perf] [--latency-test] [--live-action <id> <action>]`
(`--toggle` = start/stop streaming, used by the Cosmos Taskbar quick action; `--live-action` comes from the Now Bar).

Data: `%LOCALAPPDATA%\GalaxyStudio\Display\` (settings.json, trusted.json, identity.bin, display.log, perf.jsonl).
Ports: TCP 47830 (control + video over TCP), UDP 47830 (video), UDP 47831 (discovery).

## What's new in 0.2.1
- New One UI 9-style app icon: a blue squircle with a white laptop and tablet, in the colour of Samsung's Second screen app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- The tablet app (GalaxyDisplay.apk 1.1.1) has the matching launcher icon (adaptive, themed-icon ready).
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).


## What's new in 0.2.2

- **Cosmos Taskbar's Control Center controls Cosmos Display.** The "Second screen" tile's text opens a popup there: mode (Extend / Duplicate), tablet position, quality, and touch & pen input. Under the hood the taskbar runs `GalaxyDisplay.exe --set key=value` (`mode=extend|mirror`, `arrange=left|right|above`, `preset_ac` / `preset_battery=battery|balanced|smooth`, `input=on|off`). A running Cosmos Display picks it up, saves it like a change in its own window, and restarts a running stream with it. The virtual display driver is unchanged.

## What's new in 0.2.4

- Runs on the desktop PC (x64) too; see section 7.
- Fixed: hardware encoders that announce their output format on the first picture could make the stream
  restart over and over.
- If the virtual monitor can't be set up, the tablet mirrors the main screen instead of showing nothing.
- The first use of Second screen after the driver re-reads its settings waits until its monitor is back.
- On a PC without a battery, Quality shows one row. Texts say "PC" or "main screen" where they said "laptop".

## What's new in 0.2.5

- "Update ready" and download progress show up right away instead of after the next click or mouse move.

## What's new in 0.2.6

- The app suite is now called Cosmos Suite; this app keeps its name, folder and settings.
- New updater: "Check now" needs no SSH key any more. If your update server asks for an access code,
  enter it once in Cosmos Update.

## What's new in 0.2.8

- **The second screen can be controlled from the taskbar's quick settings** without this window (the page
  there comes with Cosmos Taskbar 0.3.11): choose a paired tablet, connect as a second screen or as a copy
  of the main screen, and disconnect.
- The tablet connects to the PC, not the other way round. If it isn't there yet, the PC waits two minutes:
  open Cosmos Display on the tablet in that time (or tap Connect if it is already open).
- If quick settings had to start Cosmos Display, it closes by itself a few minutes after the last use.
- The driver for a real second screen can be installed from there too (laptop, one Windows admin prompt).
  The desktop PC version leads to the driver's download page.
- Fixed: Quit took up to minutes to take effect while the window was closed.
- For scripts: `--connect <tablet id|any> [extend|mirror]`, `--disconnect`, `--status`, `--install-driver`.
  The answer is in `%LOCALAPPDATA%\GalaxyStudio\Display\status.json`.

## What's new in 0.2.9

Bug fixes only; everything looks and works as before. Windows app and tablet app 1.1.3:

- Pairing answers at once, and a wrong code is always reported as such instead of as a network error.
- A picture that got lost over Wi-Fi is sent again after a second, also when nothing else on the screen changes.
- Keys and mouse buttons no longer stay pressed when the tablet disconnects or Ctrl is let go first.
- Connecting, stopping and changing settings quickly one after another can't leave a second stream running.
- After a crash the next start switches a virtual monitor that was left on off again.
- A damaged settings or pairing file is kept as a copy (`.damaged`), and readable settings are taken over.
- The window comes back by itself after a graphics driver reset.
- A pairing code disappears when it expires (5 minutes) and after 5 wrong tries.
- Tablet: no connection in the background after leaving the app early, no touch from a palm left on the glass
  after drawing, no pointer jump after two-finger scrolling, emoji from the keyboard arrive, and the video
  decoder is freed when the connection ends.

Update both sides: 1.1.3 installs over 1.1.2 and keeps the pairing. The older tablet app still works.

## What's new in 0.2.11

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- Opens faster from the second start on.
- Opening it right after closing it works.
- No crash when it starts right after Windows.

## What's new in 0.2.10

- The laptop version says why the driver for a real second screen can't be installed (see section 5) and no
  longer offers to. It showed only "Windows didn't install the driver: (0x80070109)" before.
- After such a failed install the driver was shown as ready. It is shown as missing now.
- **More options → Virtual display driver → Remove them** removes the unused devices that failed installs left
  in Windows' Device Manager (one Windows admin prompt). It only appears when there are any.

## What's new in the tablet app 1.2.0: a real second screen without a driver (new, being tested)

Windows has a signed display driver of its own, for wireless displays. The tablet app can now be such a display,
so Windows adds it as a real extra monitor. No driver, no changed security setting.

1. Both devices in the same Wi-Fi. On the laptop the network must be set to **Private** (Settings → Network &
   internet → Wi-Fi → properties), or Windows' firewall blocks the connection.
2. Open Cosmos Display on the tablet and leave it open.
3. On the laptop press **Windows + K** and choose **Galaxy Tab S6 Lite**. The first time, tap **Allow** on the tablet.
4. Press **Windows + P** and choose **Extend**.

- Touch, pen and keyboard on the tablet don't reach the laptop in this mode yet. Sound stays on the laptop.
- The picture is 1920×1200 at up to 60 pictures per second.
- Windows sends this picture without encryption of its own, so only your Wi-Fi's password protects it. Use it at
  home, not in an open Wi-Fi. (Cosmos Display's own mirroring is always encrypted.)
- The tablet can only be found while the app is open on it. Allowed PCs are listed under **More options**.
