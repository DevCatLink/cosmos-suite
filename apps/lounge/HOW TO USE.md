# Cosmos Lounge: how to use

Cosmos Lounge shows **Discord** (discord.com) in its own window, with a Cosmos Suite title bar, Windows notifications, a badge with your mentions and a tray icon.

**Unofficial.** Cosmos Lounge is not made by, affiliated with, or endorsed by Discord. Inside the window is Discord's real web app. Only its colors and shapes are changed (the *Cosmos look*), and you can switch that off.

## Install

Keep these files together in the `GalaxyLounge` folder:

- `GalaxyLounge.exe`
- `libunwind.dll`
- `WebView2Loader.dll`

Double-click `GalaxyLounge.exe`. Windows 11 already includes the page engine (Microsoft Edge WebView2). On the first start the app adds **Cosmos Lounge** to Start (folder *Cosmos Suite*).

## Sign in (first start)

Discord's own sign-in page appears. Sign in with your email and password, or scan the QR code with the Discord app on your phone. You type everything into Discord's page; Cosmos Lounge never sees or stores it. Next time you are still signed in.

## Everyday use

- **Closing the window** (the ✕, Alt+F4, or **Ctrl+W**) hides it to the **tray**. Calls, messages and notifications go on.
- **Quit completely:** **Ctrl+Q**, or right-click the tray icon → **Quit**.
- **Voice and video:** when you join a call for the first time, Windows' page engine asks if Discord may use the microphone or camera. Click **Allow**; it remembers the answer.
- **Share your screen:** click Discord's share button, then pick a screen or a window. Switch on the sound option there if you want to share sound too.
- **Streams in full screen:** use the full screen button on the stream. Esc leaves it. **F11** makes the whole app full screen.
- **Notifications:** switch on *Desktop Notifications* once in Discord's own settings (Notifications). They then come as Windows notifications from *Cosmos Lounge*, and also appear in Cosmos Taskbar. Do Not Disturb and muted servers work as you set them in Discord.
- **Mentions:** their number is shown next to the title, on the taskbar button and, as a dot, on the tray icon. Other unread messages don't count.
- **Mute sound:** right-click the tray icon → **Mute sound**. It silences the app, not your microphone.
- **Downloads** go to your **Downloads** folder. **Links** open in your default browser.

## Shortcuts

| Keys | What it does |
|---|---|
| Ctrl + W | Hide the window (to the tray) |
| Ctrl + Q | Quit |
| F11 | Full screen on/off |
| Ctrl + + / Ctrl + − / Ctrl + 0 | Zoom in / out / back to 100 % (remembered) |
| Ctrl + R | Reload Discord |

Discord's own shortcuts (Ctrl + K, Ctrl + Shift + M and so on) keep working while the window is in front.

## Settings (⋯ in the title bar)

- **Keep running in the tray** (on): closing hides the window. Off: closing quits.
- **Start with Windows** (off): opens quietly in the tray when you sign in to Windows.
- **Notifications** (on): off silences all of them, whatever is set in Discord.
- **Cosmos look** (on): Discord in true black with cyan accents, round buttons and frosted menus. Off: Discord's own look. The page reloads when you switch, so don't do it during a call. It fits Discord's dark theme; a light theme stays as it is. If Discord changes its page, single spots can look odd until Cosmos Lounge is updated.
- **Page zoom**, **Updates**.
- **Sign out on this PC**: asks first, then removes the sign-in and everything Discord stored here.

## The risk with the look

Discord's terms don't allow changing its app. The Cosmos look only changes how the page is drawn on your PC, but a small risk for your account remains. Switch it off if you don't want that.

## What doesn't work

These need Discord's own desktop app:

- Push-to-talk and mute shortcuts while another window is in front. Use voice activity instead.
- The overlay in games, and showing the game you play by itself.
- Discord's Krisp noise removal may be missing or weaker than in the desktop app.

## What Cosmos Lounge does and doesn't do

It **does**: show Discord's web app, turn its notifications into Windows notifications, read the number of mentions from the page title, save downloads, open links in your browser.

It **doesn't**: use Discord's servers itself, see your password or sign-in token, run any script in the page, read, store or send messages, or automate anything. Your sign-in stays in the page engine's own storage on this PC (`%LOCALAPPDATA%\GalaxyStudio\Lounge\WebView2`), like in a browser.

## If something is wrong

Run `GalaxyLounge.exe --check`. It opens Discord's sign-in page in a hidden window with an empty profile and writes `check.json` and a picture to `%LOCALAPPDATA%\GalaxyStudio\Lounge\check`. Your real sign-in isn't touched. `--test-notification` shows a test notification.

## What's new in 0.1.3

- A page that stops answering for a moment is no longer loaded again at once. That could end a running call. Now it happens only after 30 seconds.
- A crash that keeps coming back no longer reloads the page forever.
- Long messages, and messages with unusual characters, get their notification too.
- Opening Lounge right after closing it works, and a hanging window no longer blocks the next start.
- If Windows is still busy after you sign in, the tray icon is added a little later. Before, it could be missing.
- Clicking a download notification never opens files that can run something, such as `.iso`, `.chm` or `.msc`.
- The settings fit on low screens with large scaling.
