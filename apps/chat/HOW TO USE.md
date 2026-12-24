# Cosmos AI: how to use

Cosmos AI (called Cosmos Chat until version 0.2.6) does two things: it opens claude.ai in tabs, and it has a **writing helper** that a hotkey opens over any program.

## The writing helper

Press the **Copilot key** or **Ctrl + Alt + G** in any program. A small window opens. It can write a text, correct spelling and grammar, make bullet points, summarise, shorten, change the tone, and translate between German and English.

The AI model behind it is Gemma 4 E4B by Google. It runs on this PC, without internet, and your texts never leave the PC. Nothing you type there is saved.

**The first time:** click **Download**. The model is 4.2 GB and is downloaded once. You can close the window meanwhile. If the download stops, **Continue** picks it up where it was.

**Correct or change a text**

1. Select the text in your program, for example in a mail you're writing.
2. Press **Ctrl + Alt + G**. The selected text is already in the lower box. If it isn't (some programs don't tell Windows what is selected), copy it and paste it there.
3. Click what you want: **Spelling & grammar**, **Bullet points**, **Summarise**, **Shorter**, **Professional**, **Friendly** or **Translate**. Translate turns German into English and everything else into German.
4. Click **Insert** to put the result in place of the selection, or **Copy**. Insert is only there when the text came from a box you can type in. The result stays on the clipboard.

**Write a new text:** type what you need into the upper box, for example "write a short message to my landlord that the heating is broken", and press **Enter**. Leave the lower box empty for this.

**Your own instruction for a text:** put the text in the lower box and type the instruction above it, for example "make this funnier" or "translate to French", then press **Enter**.

- **Try again** gives another version. **Work on this text** moves the result to the lower box, so you can do the next step with it. You can also type in the result.
- **Esc** stops an answer. Pressed again, it closes the window. The hotkey closes it too.
- Shift + Enter makes a new line in the upper box, Ctrl + Enter starts from any box.
- Up to about 1,500 words work at once.
- It is a small model. It is good with texts, but it makes mistakes and it doesn't know much, so check names, numbers and facts.
- The model is loaded when you open the window and takes about 5 GB of memory. Closing the window frees that memory at once, also in the middle of an answer. After that the helper only waits for the hotkey.
- On a laptop with a Snapdragon X, the model can run on the NPU (AI chip), so the processor stays free. This needs Qualcomm's GenieX files in the folder `npu`. The line under the buttons then says "on the NPU". Texts of more than about 3,000 characters use the processor, and so does everything else if the NPU doesn't work.
- It never reads anything from Cosmos AI's claude.ai tabs, Cosmos Messenger or Cosmos Lounge, and never from password boxes. In those apps, copy and paste.

Settings (gear button) > **Writing helper**: switch it on or off, give the Copilot key back to Windows, choose another hotkey, switch the NPU off, or delete the model to get the 4.2 GB back. The helper starts with Windows while it is switched on.

## claude.ai in tabs

Cosmos AI opens claude.ai in tabs. Each tab belongs to one of your **accounts** (for example "Personal" and "Work"), and each account stays signed in on its own. That means you can have your personal Claude and your work Claude open side by side.

Cosmos AI is an unofficial client for claude.ai. It is not made by Anthropic.

## Install

Keep these files together in one folder, for example `C:\Cosmos Suite\GalaxyChat\`:

- `GalaxyChat.exe` (the app; the file kept its old name)
- `GalaxyAI.exe` (the writing helper)
- `GalaxyAIEngineNPU.exe` and the folder `npu` (only for laptops with a Snapdragon X; optional)
- `GalaxyAIEngine.exe` (runs the AI model)
- `GalaxyAIEngine-i8mm.dll` (only in the ARM version: the same engine for newer Snapdragon chips, used by itself where the chip can)
- `libunwind.dll`
- `WebView2Loader.dll`

Double-click `GalaxyChat.exe`. Windows 11 already includes the page engine it needs (Microsoft Edge WebView2), so there is nothing else to install.

## First start

1. The first tab opens with the account **Personal**.
2. Sign in on the claude.ai page as you would in a browser. You can use Google, Apple, Microsoft or email.
3. Next time you start the app, you stay signed in and your tabs come back.

Cosmos AI never sees your password. You type it on the claude.ai page itself, and the sign-in is stored only inside that account's own browser profile on this PC.

## Add a second account (for example Work)

1. Click the **gear** button (top right), or press **Ctrl + ,**.
2. Under **Accounts**, type a name such as `Work` and click **Add account**.
3. A new tab opens for that account. Sign in there with your other Claude login.

Each account gets a coloured dot, and its tabs show that colour and the account name. To change an account's name or colour, use Settings > Accounts.

**Signing in with email:** claude.ai may email you a sign-in link. Your mail app opens links in your normal browser, not in Cosmos AI. If the email also has a code, type the code on the page in Cosmos AI instead of clicking the link.

**Work account with company sign-in (single sign-on):** if your company sign-in page opens in your normal browser instead of in the tab, look at the small message at the top of Cosmos AI. It says which website was opened. Add that site's domain, for example `okta.com`, in Settings > **Sign-in pages**, then try signing in again.

## Tabs

- **+** opens a new tab with the same account as the tab you're on.
- The **⌄** half of the same button lets you pick the account for the new tab.
- With more than one account, each tab shows the account name in its colour; with one account only
  the page title is shown.
- Click a tab to open it. Drag a tab left or right to move it.
- Click **×** on a tab, or **middle-click** the tab, to close it.
- With more tabs than fit, turn the **mouse wheel** over the tab bar to scroll it. The tab you open always comes into view.
- **Right-click** a tab for more options: Reload, Duplicate, Copy link, Show in split view, Open in another account, Close other tabs. The menu is Cosmos Suite's own frosted One UI menu: use the mouse, touch or the arrow keys + Enter; Esc or a click elsewhere closes it.
- If you close every tab, a button for each account appears so you can start again.

Links to other websites open in your normal browser. Downloads go to your **Downloads** folder: the
tab bar shows "Downloading …", then "Saved … · Show" — click it to see the file in Cosmos Files (or
Explorer).

## Split view: two tabs side by side

- Click the **split** button (the rectangle with a line, next to the gear), or press **Ctrl + Shift + S**.
- The second pane shows your most recently used tab from a *different* account, so you get Personal and Work next to each other. If you only have one tab, a new one opens.
- Drag the thin bar in the middle to make one side bigger.
- Click a tab in the tab strip to show it in the side you last clicked in.
- Press **Ctrl + Shift + S** again to go back to one tab.

## Shortcuts

| Keys | What it does |
|---|---|
| Ctrl + T | New tab (same account) |
| Ctrl + Shift + T | New tab, choose the account |
| Ctrl + W | Close tab |
| Ctrl + Tab / Ctrl + Shift + Tab | Next / previous tab |
| Ctrl + 1 to Ctrl + 8 | Go to tab 1 to 8 |
| Ctrl + 9 | Go to the last tab |
| Ctrl + R | Reload |
| Ctrl + L | Copy the page link |
| Ctrl + Shift + S | Split view on or off |
| Ctrl + , | Settings |
| Ctrl + mouse wheel | Zoom this tab |
| Middle-click a tab | Close it |

## Remove an account

1. Open Settings (gear button or **Ctrl + ,**).
2. Under **Accounts**, click **Remove** next to the account.
3. Click **Remove and sign out?** to confirm.

This closes that account's tabs and deletes its sign-in and site data from this PC. Your chats are not deleted; they stay in your Claude account online. You always keep at least one account.

## Settings

- **Pages:** ask claude.ai to show Dark (default), Light, or follow Windows.
- **Zoom:** text size for all tabs.
- **Window backdrop and Colours:** shared by every Cosmos Suite app. If you change it here, the other Cosmos apps change too. "One UI" (default) is the One UI 9 dark look with the Messages blue accent.
- **Reopen tabs on start:** on by default.
- **Put hidden tabs to sleep:** tabs you aren't looking at go to sleep after 30 seconds. They use almost no CPU and less memory, and they wake up when you click them. When Windows Energy Saver is on, they sleep after 5 seconds. Choose **Never** if you want answers in background tabs to keep updating live.
- **Advanced** (tap to open) holds the Memory saver, Close sleeping tabs completely and Sign-in pages settings.
- **Memory saver** (Normal / **Lean**, the default / Max): Lean makes pages use less memory and turns off browser services a Claude window doesn't need. While Cosmos AI is in the background, the visible tab trims its memory too. After 2 minutes minimised, the visible tab sleeps as well and wakes when you open the window. Max saves the most: on top of Lean it uses smaller caches and closes sleeping tabs after 2 minutes. In Max, long chats can scroll a little less smoothly. After you change the mode, click **Restart now**. Your tabs reload and you stay signed in.
- **Close sleeping tabs completely:** after a tab has slept for 10 minutes (or 2 min, 30 min, Never), Cosmos AI closes its page to free all its memory. The tab stays in the strip, dimmed with a hollow dot, keeping its title and account. Click it and the page loads again (about a second). A tab whose title changed in the last minute is left alone, so an answer that is still coming in isn't cut off.
- **Start with Windows:** off by default. When on, Cosmos AI starts minimised and loads tabs only when you open it.

## For other Cosmos apps

`GalaxyChat.exe --new-tab` opens a new tab in the running app (Cosmos Select's "Ask in Cosmos AI" uses this). Add `--account Work` to pick the account. A claude.ai link as an argument opens that link in a new tab.

## Performance test

Start it with `GalaxyChat.exe --perf`. Every second it adds a line to `%LOCALAPPDATA%\GalaxyStudio\Chat\perf.jsonl` with start-up time, tab-strip frame times, memory and CPU (the app and its page processes), how long tab switches take, and memory per tab.

## Where things are stored

`%LOCALAPPDATA%\GalaxyStudio\Chat\`: `state.json` (your accounts, tabs and settings) and `WebView2\` (each account's browser profile with its sign-in). `helper.json` (the writing helper's hotkey) and `models\` (the AI model, 4.2 GB) are there too. Settings > About > Data folder > **Open** takes you there.

## What's new in 0.4.3

- Opening Cosmos AI right after closing it works. Before, nothing could happen.

## What's new in 0.4.2
- The Copilot key no longer opens Start together with the writing helper.

## What's new in 0.4.1
- The Copilot key works more reliably: also when Windows was very busy while signing in, and when another program holds back Win or Shift. Settings > Writing helper shows whether the key arrived.

## What's new in 0.4.0
- The writing helper can use the NPU of a Snapdragon X. If the PC ever restarts by itself while the NPU is working, the helper switches the NPU off and uses the processor. You can switch it on again in Settings > Writing helper.

## What's new in 0.3.3
- The writing helper uses a larger model, Gemma 4 E4B (4.2 GB). It writes better German, but more slowly. If the earlier model is on your PC, it is used until you delete it in Settings > Writing helper; then the helper offers the new one.
- Closing the writing helper frees the model's memory at once.

## What's new in 0.3.2
- The Copilot key opens the writing helper instead of Copilot. You can switch that off in Settings > Writing helper.

## What's new in 0.3.1
- The writing helper has a second engine for newer Snapdragon chips, such as the one in the Galaxy Book4 Edge.

## What's new in 0.3.0
- The app is now called Cosmos AI. Files, folders and your settings stay where they are.
- New: the writing helper on Ctrl + Alt + G, with an AI model that runs on this PC.
- Newer built-in updater.

## What's new in 0.2.6
- If the file with your accounts and tabs is ever damaged, it is kept as `state.damaged.json`, and a new account can never open with an old account's sign-in.
- A page that keeps crashing is no longer reloaded over and over. Ctrl+R tries again.
- Quick clicks on + and × all count.
- "Close other tabs" no longer loads the tabs it is about to close.
- The tab bar comes back after standby or a graphics driver update.
- Less battery use while minimised with a tab that can't sleep, for example one playing sound.
- Settings: an account name you are typing isn't lost while an update downloads.
- Tabs are saved when Windows shuts down.
- Cosmos AI now ends fully when you close it, so it always starts again right away.

## What's new in 0.2.5
- Newer built-in updater: "Check now" works on every PC, also without the server login.
- The suite is now called Cosmos Suite. Folders and settings stay where they are.

## What's new in 0.2.4
- The tab bar no longer says it opened a link in your browser when it only blocked an app link.

## What's new in 0.2.3
- Closing a sign-in popup returns to the tab that opened it, and that tab stays awake while you sign in.
- Only Google's real addresses count as Google sign-in pages.
- A page that is only busy is no longer reloaded, so a typed draft isn't lost.
- Every tab can be reached when there are more than fit, and + always opens a new tab.
- Removing an account finishes at the next start if you close the app right away.
- The account list is written more safely, so a power cut can't empty it.

## What's new in 0.2.2
- New One UI 9-style app icon: a blue squircle with a white speech bubble, in the colour of Samsung's Messages app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. Tabs and split view were already restored; the window now also comes back maximized when it was minimized from maximized, and moves onto the screen if that monitor is gone. Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.
