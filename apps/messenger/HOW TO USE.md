# Cosmos Messenger: how to use

Cosmos Messenger shows **WhatsApp Web** (web.whatsapp.com) in its own window, with a Cosmos Suite title bar, Windows notifications, an unread badge on the taskbar and a tray icon, so WhatsApp feels like an app on your PC.

**Unofficial.** Cosmos Messenger is not made by, affiliated with, or endorsed by WhatsApp or Meta. Inside the window is the real, official WhatsApp Web. Only its colors and shapes are changed (the *Cosmos look*), and you can switch that off.

## Install

Keep these files together in the `GalaxyMessenger` folder (on the laptop: `C:\Cosmos Suite\GalaxyMessenger\`):

- `GalaxyMessenger.exe`
- `libunwind.dll`
- `WebView2Loader.dll`

Double-click `GalaxyMessenger.exe`. Windows 11 already includes the page engine (Microsoft Edge WebView2), so there is nothing else to install. On the first start the app adds **Cosmos Messenger** to Start (folder *Cosmos Suite*).

## Link your phone (first start)

1. Open Cosmos Messenger. WhatsApp Web loads and shows a **QR code**.
2. On your phone, open **WhatsApp** → **⋮** (or Settings) → **Linked devices** → **Link a device**.
3. Point the phone at the QR code on the PC screen.

That's it. Next time you open the app you are still linked. You scan the code yourself on the phone; Cosmos Messenger never asks for a password or a code.

## Everyday use

- **Closing the window** (the ✕, Alt+F4, or **Ctrl+W**) hides it to the **tray** (the icon near the clock), so messages and notifications keep arriving. The first time, a notification tells you so.
- **Open it again:** click the tray icon, or start Cosmos Messenger from Start or the taskbar.
- **Quit completely:** **Ctrl+Q**, or right-click the tray icon → **Quit**.
- **Notifications:** new messages show as Windows notifications from *Cosmos Messenger* (they also appear in Cosmos Taskbar's notification center). Click one to open that chat. An incoming call has its own notification with **Open** (brings up WhatsApp, where you answer or decline) and **Silence** (only stops the ringing here). Cosmos Messenger allows them for WhatsApp Web by itself, so you don't have to turn them on in the page. If WhatsApp Web sends no notification of its own, you get a plain "New WhatsApp message" with the number of unread chats. It appears when that number goes up while the window isn't in front, not for further messages in a chat that is already unread. It can't show who wrote.
- **Unread chats:** the number appears next to the title, as a green badge on the taskbar button, and as a green dot on the tray icon (hover it for the number).
- **Send files:** drag files from Cosmos Files or the desktop onto an open chat.
- **Downloads** (photos, documents you save) go to your **Downloads** folder. A notification "Saved … " offers **Open** (not for programs such as .exe), **Show in folder** (opens Cosmos Files) and **Share** (opens Cosmos Share with the file, if it is installed).
- **Links** in messages open in your default browser.
- **Snap layouts:** hover the maximize button in the title bar.

## Shortcuts

| Keys | What it does |
|---|---|
| Ctrl + W | Hide the window (to the tray) |
| Ctrl + Q | Quit |
| F11 | Full screen on/off |
| Ctrl + + / Ctrl + − / Ctrl + 0 | Zoom in / out / back to 100 % (remembered) |
| Ctrl + R | Reload WhatsApp Web |
| Ctrl + , | Settings |

WhatsApp Web's own shortcuts (Ctrl + Alt + …) keep working.

## Settings (⋯ in the title bar)

- **Keep running in the tray** (on): closing hides the window so messages keep coming. Off: closing quits.
- **Start with Windows** (off): opens quietly in the tray when you sign in to Windows.
- **Notifications** (on): new messages as Windows notifications.
- **Cosmos look** (on): shows WhatsApp Web in Cosmos Suite's colors and shapes: true black, green bubbles for your messages, rounder bubbles, chat list, menus and input field. Off: WhatsApp's own look. The page reloads when you switch, so don't do it during a call. The QR code page always keeps WhatsApp's own look. If WhatsApp changes its page so that the colors no longer fit, its own look comes back by itself; smaller changes can leave single spots looking odd until Cosmos Messenger is updated. WhatsApp doesn't support changed looks, so a small risk for the account remains.
- **Page zoom**: − / + (click the percentage to go back to 100 %).
- **Updates**: shows the update status; **Check now**, or **Restart to update** when a new version is ready (also shown as a green chip in the title bar).
- **Log out of WhatsApp Web**: asks first, then removes the login and everything WhatsApp Web stored on this PC, and shows the QR code again. To also remove this PC from your phone's list, open **Linked devices** on the phone and tap it → **Log out** (or use WhatsApp Web's own menu → *Log out* before).

These settings live only in this app (Cosmos Settings has no Messenger page yet).

## Spelling

Typing is spell-checked in German and English by Windows' own spell checker. If one language isn't underlined, add it under Windows Settings → Time & language → Language & region.

## What Cosmos Messenger does and doesn't do

It **does**: show the official WhatsApp Web, turn the notifications WhatsApp Web asks for into Windows notifications, count unread chats from the page title (for example "(3) WhatsApp"), save downloads, open links in your browser.

It **doesn't**: talk to WhatsApp's servers itself, run any script in the WhatsApp page (the Cosmos look is only a style sheet: it reads nothing), send or read messages on its own (no auto-replies, no bulk messages, no scraping), or store, log or upload your messages, contacts or phone numbers. Your login and chats stay inside WhatsApp Web's own storage on this PC (`%LOCALAPPDATA%\GalaxyStudio\Messenger\WebView2`), just like in a browser.

## Troubleshooting

- **"No internet connection. Trying again…":** nothing to do. It loads by itself once you are online (it tries after 5 seconds, later once a minute).
- **Blank or error page:** check the internet connection, then press **Ctrl + R**.
- **No notifications:** check that the switch in Settings is on, that Windows Settings → System → Notifications → *Cosmos Messenger* is on, and that Do not disturb is off. Notifications only come while Cosmos Messenger is running (window or tray).
- **"Could not start Microsoft Edge WebView2":** WebView2 is part of Windows 11; if it was removed, install the *Evergreen WebView2 Runtime* (ARM64 for the Galaxy Book, x64 for the desktop PC) from Microsoft.
- **Something in a chat looks wrong or can't be read:** switch off **Cosmos look** in Settings.
- **Window off screen / wrong size:** start it once with `GalaxyMessenger.exe --reset-window`.

## For testing

- `GalaxyMessenger.exe --perf` writes one line per second to `%LOCALAPPDATA%\GalaxyStudio\Messenger\perf.jsonl`: time to the first frame, time until WhatsApp Web loaded, memory and CPU of the app and of its WebView2 processes (the number to look at while it sits in the tray).
- `--test-notification` shows one test notification.
- `--test-call` shows the notification for a call. Nobody is called.
- `--background` starts it hidden in the tray (what "Start with Windows" uses).

Version 0.1.11. Calls and messages can make a sound right after Windows starts Messenger in the tray. Before, WhatsApp could stay silent until you first clicked in its window.

New in 0.1.10: A call's notification is always gone once you open the call.

New in 0.1.9: An incoming call has its own notification with *Open* and *Silence*; before, it looked like a message. The window for incoming and running calls has the Cosmos look. Fix: a video call you accepted, or *Move to new window*, could replace WhatsApp in the window and end the call. Calls now stay in the Messenger window; WhatsApp may say that pop-ups are blocked, which you can close.

Fixed in 0.1.7: Messenger could crash while quitting, and the ⋯ button missed every second quick click.

Fixed in 0.1.6: the window comes back maximized if you left it that way, and not in full-screen size after being closed in full screen. The tray icon is added again if Windows wasn't ready for it when you signed in. A busy WhatsApp page isn't reloaded too early any more. Long messages and messages with unusual characters can't stop a notification any more.

New in 0.1.5: the Start menu entry is in the folder *Cosmos Suite* now, and the updater is newer.

New in 0.1.4: the **Cosmos look** for WhatsApp Web, with a switch in Settings.

New in 0.1.3: a "New WhatsApp message" notification when WhatsApp Web sends none itself.

New in 0.1.2: WhatsApp notifications are allowed from the start.

New in 0.1.1: **Share** for saved files, and it tries again by itself when started without internet.
