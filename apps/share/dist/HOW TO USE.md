# Cosmos Share — how to use

Cosmos Share replaces Samsung Quick Share on your Galaxy laptop. It works in two ways:

- **Quick Share** (built into every Galaxy / Android phone): nothing to install on the phone.
- **Cosmos Link** (the Cosmos Suite app for your phone): faster, transfers resume after a
  dropped connection, plus phone notifications, clipboard, battery, media controls, calendar
  and "Find my phone".

If Cosmos Taskbar includes Cosmos Share, you don't need to start anything: it's built in and
`GalaxyShare.exe` just passes things on to the taskbar. Otherwise put the `GalaxyShare` folder next to the other Cosmos Suite apps
(`C:\Cosmos Suite\GalaxyShare\`) and start `GalaxyShare.exe`. It lives in the tray
(bottom-right, the blue share icon). Closing the window keeps it running there, ready to receive.
It reopens on the page you used last. Right-click the tray icon for: Open, Visible to nearby phones, Send files…, Pair a phone…, Quit.

## First start: allow Cosmos Share in Windows Firewall

If Windows hasn't been told to let your phone in, Cosmos Share's **Home** starts with a card
**"Windows may block your phone"** (or "…is blocking…") and an **Allow** button. Click it and confirm
Windows' permission prompt once. This replaces any old rules for Cosmos Share (also "block" rules
Windows makes when its own prompt was cancelled) with two rules for Cosmos Share only: TCP 47820 and
47821 and UDP 5353, from your local network only, on Private *and* Public networks (home Wi-Fi and
phone hotspots are often marked Public). The firewall stays on. Remove it under
More → Settings → More settings → Windows Firewall.

## Receive from a Galaxy phone (Quick Share)

1. Phone and laptop on the **same Wi-Fi**.
2. On the laptop, Cosmos Share's **Home** shows **"Ready to receive"**. If it says
   "Hidden from phones", turn on **Visible to nearby phones**.
3. On the phone: open the photo/file → **Share** → **Quick Share**.
   If the laptop isn't listed, open Quick Share settings on the phone and set
   **Who can share with you / Visibility → Everyone** (or "Everyone for 10 minutes").
4. Tap your laptop's name, for example **Galaxy Book4 Edge**.
5. A card pops up at the bottom-right of the laptop screen: sender, file names, sizes and a
   **PIN**. Check that the phone shows the same PIN, then click **Accept**.
   ("Always accept from …" skips this step for that phone next time.)
6. Files land in **Downloads\Galaxy Share**. The card has **Open** (or **Show in Files** for
   several files); the **⋯** button has **Show in Files** (Cosmos Files) and **Open in Gallery**.
   Links sent from the phone get **Open link**; text gets **Copy**.

## Send to a phone

- **From Explorer**: More → Settings → turn on **Send from Explorer**.
  Then right-click files → *Show more options* → **Send with Cosmos Share**.
- **From other Cosmos apps**: their *Share* buttons open Cosmos Share with the files.
- **In Cosmos Share** (Home → "Send to"): drag files onto a phone's round picture, or just tap a
  phone and pick files. To send a link or text: **⋯** → type it → tap the phone.

For Quick Share the phone must be ready to receive: on the phone pull down the quick panel,
long-press **Quick Share** and set it to **Everyone** (keep the screen on). Cosmos Share also
sends a Bluetooth "nearby sharing" signal for 2 minutes, which wakes many phones.
The phone asks its owner to accept; the PIN is shown on both screens.

If the connection drops, Cosmos Share retries by itself. (Quick Share can't continue a
half-sent file, so unfinished files are sent again; with Cosmos Link it continues where it
stopped.)

## Cosmos Link (with the Cosmos Link app on the phone)

1. Install Cosmos Link on the phone.
2. Laptop: Cosmos Share → **Phone** tab → **Show pairing code**.
3. Phone: Cosmos Link → **Pair** → scan the QR code (or type the 6-digit code).
4. Done: the **Phone** tab shows the phone's battery, **Find my phone**, what's playing
   (play/pause/next), upcoming calendar events and notifications (with reply/actions).
   **⋯** has *Send files* and *Open a link on the phone*. Clipboard sync is a switch in **More → Settings**.
5. **Folders the phone can browse**: More → Settings → More settings → *Share a folder…*
   (nothing is shared until you add a folder; the phone can only read, never change files).

**Using your phone's hotspot?** Just connect the laptop to it. Cosmos Share finds the phone
through the hotspot by itself and shows **"On your phone's hotspot"**. Transfers between the two
stay local and don't use mobile data. While on a metered connection, the header shows
**"Using phone data"** and Cosmos apps don't download things on their own.

**Find laptop**: in Cosmos Link on the phone tap *Find laptop*. The laptop rings loudly for up to
30 seconds, even when muted (your volume is put back afterwards). Stop it with **Stop** on the
pop-up, in the Now Bar, or from the phone.

To remove a phone: More → Settings → More settings → **Unpair** (the phone is told too).

**Now Bar**: with Cosmos Taskbar running, transfers (progress + Cancel), "wants to share"
(Accept/Decline), *Find my phone* (Stop) and incoming calls from the phone appear in the
taskbar's Now Bar. Phone notifications then show in Cosmos Taskbar's notification center
instead of Cosmos Share's own pop-ups.

## Relay server (send even when the phone is away)

More → Settings → **Relay server**. With it on, "send to my phone" goes directly when the phone is
nearby (or connects within about 5 seconds), and otherwise to your relay server, which hands the
files to the phone the moment it's online again. Files the phone sends while the laptop is away
arrive the same way, in Downloads\Galaxy Share, with "(relay server)" next to the phone's name.
Everything is end-to-end encrypted; the server only stores scrambled data.

- **Not set up**: Cosmos Relay isn't installed on your relay server yet (or the switch was never
  turned on). Nothing runs in the background then.
- **Not set up on this PC**: the switch is on, but this PC doesn't know your server. Enter it once
  in Cosmos Update → Server settings, then switch Relay server off and on.
- **Not set up on your relay server yet · trying again in 5 min**: the switch is on, but the
  server doesn't have Cosmos Relay yet. It retries quietly every 5 minutes.
- **On · open Cosmos Link on your phone once to finish**: the phone needs to connect once (same
  Wi-Fi or hotspot) to exchange keys.
- On your phone's hotspot (metered), nothing is downloaded on its own: the card shows how many
  files are waiting and a **Download now** button.

## Troubleshooting

| Problem | What to do |
|---|---|
| The laptop doesn't appear in the phone's Quick Share list | Same Wi-Fi? (Guest networks often block devices from seeing each other.) Phone visibility set to *Everyone*? Cosmos Share says *Ready to receive*? Firewall allowed (Home shows an **Allow** button if not)? Toggle *Visible to nearby phones* off and on. |
| "Can't reach the phone. Phone and laptop must be on the same Wi-Fi…" | The phone is on mobile data or another network, or the phone's screen turned off. Wake the phone, keep Quick Share open, try again. |
| "The phone refused the connection" | Quick Share on the phone isn't receiving. Set it to *Everyone* and keep the screen on. |
| It connects but stops at "Waiting for the phone to accept" | Accept on the phone; check the PIN matches. |
| Windows Firewall blocked it / nothing arrives | Home shows **Allow** when Windows would block the phone; click it. Also under More → Settings → More settings → Windows Firewall. |
| Pairing doesn't finish | Check the **Allow** card on Home first. The steps (connection from the phone, TLS, pair_req, pair_ok/pair_fail and why) are written to `share.log`. |
| Cosmos Link says "Not connected" | Open Cosmos Link on the phone; same Wi-Fi or the laptop on the phone's hotspot. If you re-installed the phone app, **Unpair** and pair again. |
| Phone notifications don't pop up | They are shown by Cosmos Taskbar's notification center when it's running. Otherwise check More → Settings → *Phone notifications*. |
| Where are my files? | Downloads\Galaxy Share (change it in More → Settings → More settings). |

Logs for support: `%LOCALAPPDATA%\GalaxyStudio\Share\share.log`; transfer history:
`history.jsonl` in the same folder.

## Performance log

More → Settings → More settings → **Performance log** (or start `GalaxyShare.exe --perf`) writes one line per
second to `%LOCALAPPDATA%\GalaxyStudio\Share\perf.jsonl`: start time, frame times, memory, CPU and
transfer speed (MB/s).

## Licence

Cosmos Share is free software under the GNU GPL v3 (`LICENSE.txt`). Its Quick Share support is
based on rquickshare by Martichou and NearDrop by grishka; see `THIRD-PARTY-NOTICES.txt`.

## What's new in 0.2.0 (polish)
- **Relay server** (Cosmos Relay): send to your phone even when it's not nearby; see above.
- One UI 9 look with Quick Share's colour (#1FA8FF): calmer cards, pill buttons, tinted selected tab.
- The window keeps a readable column (about 720 px wide) when maximized instead of stretching.
- "Visible to nearby phones" is only on Home now (next to "Ready to receive"); Settings no longer repeats it.
- More shows History, Settings and About as list rows with their description visible.

## What's new in 0.2.2
- New One UI 9-style app icon: a cyan-blue squircle with a white pair of arcs around a dot, in the colour of Samsung's Quick Share app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.

## What's new in 0.2.3
- Closing a message at the top of the window no longer freezes Cosmos Share.
- **Pair a phone…** in the tray menu opens the Phone page with the code right away.
- Sending from Explorer or another Cosmos app always opens Home, where you pick the phone.
- Cosmos Share reopens on the page you used last (same switch as *Remember window size and position*).
- On a desktop PC, phones see the PC's own Windows name instead of "Galaxy Book S" (new installs; change it in More → Settings → More settings).
- On a desktop PC, **Relay server** needs that PC to have its own access to the relay server first.

## What's new in 0.2.4
- Right after pairing, the phone should no longer drop its connection once after about 30 seconds.
- Ready to be shown inside Cosmos Taskbar's Control Center (needs the matching Cosmos Taskbar).
- Choosing a phone, sending text and the Relay server switch never make the window wait.

## What's new in 0.2.5
- Your relay server's login, address and key name are no longer part of the app. Cosmos Share reads
  them from Cosmos Update's server settings on this PC. If Relay server already works, it keeps working.

## What's new in 0.2.6
- **Relay server**: the laptop keeps one quiet connection to your server instead of reconnecting again
  and again, so files from your phone arrive right away.

## What's new in 0.2.7
- **Files, pictures and long texts to the phone** work over the direct connection again, whatever
  their size. Anything over about 64 KB failed before and was tried again and again.
- A phone that loses its connection in the middle of a file no longer blocks the next connection.
- Transfers that take longer than 30 minutes continue after a short interruption.
- Two files with the same name in one transfer are both saved, and very long names work.
- **Relay server**: Cancel stops a running upload right away, and a file you cancel while offline is
  also removed from the server.
- Pairing and settings survive a power cut better; Quit is immediate; the window comes back after a
  graphics driver update.

## What's new in 0.2.8
- The ⋯ menus and hover texts in the taskbar's Control Center have a solid background, so nothing
  behind them shows through.
- **Relay server**: a waiting file you change before it is sent goes out with its new content.

## What's new in 0.2.11

- Clipboard sync leaves out what password managers mark as secret.

## What's new in 0.2.10

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- Opens faster from the second start on.
- The history can't get lost any more if the PC goes off while it is being shortened.
- The tray icon no longer uses up a little more memory with every change of its text.

## What's new in 0.2.9
- Ready for the Galaxy Book4 Edge: phones see the laptop's real model name. Settings brought over
  from a Galaxy Book S take the new laptop's name too; a name you chose yourself stays.
