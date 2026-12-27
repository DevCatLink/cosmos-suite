# Cosmos AI: how to use

Cosmos AI (called Cosmos Chat until version 0.2.6) does three things: it opens claude.ai in tabs, it has a **local AI** that you can ask things and that can do small jobs on this PC, and it has a **writing helper** that a hotkey opens over any program.

## The local AI

Press the **Copilot key** in any program: a small see-through window opens in the middle above the taskbar. Type a question or a job, in English or German, and press Enter. Examples:

- "Find my todo list and add 'buy flowers'"
- "Set the volume to 30 % and open Cosmos Music"
- "Write a mail to tom@example.com that I'm 10 minutes late"
- "What does my notes file say about the dentist?"
- "What is the weather in Berlin tomorrow?"

It can search the internet, open apps, files, web pages and Windows settings, look for, read, write, move and delete files in your own folders, read the window in front, click and type in it, and change volume and brightness. It runs on this PC with the same model as the writing helper (Gemma 4 E4B), or with a larger one. Your files and your screen don't leave the PC. Chats are kept on the PC too, see **Chats, projects and memory** below.

**Internet:** for news, weather, prices and facts it isn't sure about, it searches the internet and reads pages. The words it searches for go to the search service Parallel (search.parallel.ai), without an account. Pages are opened directly from your PC, without your sign-ins; if a page can't be read that way, Parallel gets its address and what the AI looks for in it. Every search and every page appears as a step, and a click on the step shows what came back. Once the AI has seen your files or windows in a chat, it shows you the words before each search, until you start a new chat. It can't open anything in your home network. **Model > Internet** switches all this off.

The small window grows upwards for the steps and the answer. It rises out of the taskbar and goes back the same way; with Windows' animation effects off or the energy saver on, it only fades briefly. **Esc**, the Copilot key or a click elsewhere closes it; a job that is still running goes on, and the next press shows the same chat again. "This window" means the one you were in before. **Open in Cosmos AI** shows the whole chat in the main window, where you also choose the model. There you get to the local AI with **Local AI** in the tab bar or **Ctrl + Shift + A**, too. While Windows' transparency effects are off or the energy saver is on, the small window is solid.

**Pictures it sees:** drop a picture into the chat, paste one with **Ctrl + V**, or click the picture button next to the box you type in (up to six at a time). Then ask about it: "What is this?", "Describe this photo", "What does the error in this screenshot say?". It can also look at a picture in your folders or a connected one: "What is on Holiday.jpg in Downloads?". For this the model needs one more file, downloaded once (0.56 GB, for Large 0.81 GB); the button appears with the first picture, or under **Model > Pictures: see them**. The pictures stay on this PC and are deleted with their chat. It can be wrong, above all with small text, counting, and people or places it should name. On a laptop with a Snapdragon X, a chat with pictures runs on the processor instead of the NPU, so it answers more slowly.

**Pictures it creates:** describe what you want: "Draw a red fox in the snow", "Make a wide poster of Berlin at sunset with the title BERLIN". The model is a second one, FLUX.2 klein 4B, downloaded once under **Model > Pictures: draw them** (5.1 GB). The picture appears in the chat and is saved in **Pictures > Cosmos AI**; click it to open it. It is about 1000 pixels wide on a graphics card and 770 on the processor, square, wide or tall. On a graphics card a picture takes some seconds, on the processor a minute or more, and the PC is busy meanwhile. It needs 4.5 GB of free memory. It doesn't change pictures you already have, and it refuses sexual pictures.

**Charts and play money:** with Cosmos Trade 0.2.0 or newer, ask "How is gold doing this month?", "Show me Bitcoin over a year" or "Zoom in on the first week of December". It reads the prices and switches the market, period and zoom in Cosmos Trade. It can also trade there: "Buy gold for 500 dollars", "Sell half my Bitcoin", "Buy 2 gold if it falls to 3000", "Cancel the waiting order", "How is my play money doing?". **All of it is play money**; Cosmos Trade can't send a real order. If Cosmos Trade is closed, it opens. The AI can misread a chart and can't foretell prices, so don't use what it says for real money.

**The play-money race:** in Cosmos Trade 0.4.1 or newer you can start a race on its Race page: the Large model of Cosmos AI against a simple rule and against just holding Bitcoin, Ether and gold. Once a day (from about 1 AM in Germany) Cosmos AI reads the numbers and decides, for one to three minutes. It does this only with the charger connected, 5 GB of free memory, nothing filling the whole screen and no other work for the local AI, and it stops at once when you need it yourself; then it tries again later. If the PC is off all day, that day is skipped for all three. It works while Cosmos AI is closed, but the writing helper has to be switched on in Settings. You stop the race where you started it. In a test on past prices (March to December 2026) it lost 2.0 percent, the simple rule 1.6 percent and holding 25.9 percent. It mostly does what the simple rule does, so don't take its decisions as advice for real money.

**Programs (.exe):** ask for a program, for example "Make me a small program that counts down from the minutes I type in". Connect a folder for it first, or it goes into Documents. The AI writes it in C#, Cosmos AI builds the .exe, and the errors go back to the AI until it builds. The finished program is in the folder `build` and is named after its folder. It runs on any PC with Windows 11, needs no other file and may be passed on. Before it is started here, you are asked every time. Good results: small programs with one window. **Large** and **Coding** write them best.

**You decide.** Every step appears in the chat. The first time a chat needs to click, type, close a window, or make or move a file, it asks once: **Use your PC in this chat?** After **Allow** it goes on by itself until you start a new chat. It still asks every time before something important:

- sending, buying or paying, deleting, overwriting a file of yours, and saving scripts (.py, .js, .rb). Files that the AI wrote itself in this chat it can change again without asking
- installing something, starting a program file, or using a command line tool
- buttons and keys that change Windows' settings
- opening a web page file (.html, .svg), unless you named it or the AI wrote it before it had seen any files or windows of yours
- searching or opening something on the internet after the chat has seen your files or windows

**Don't allow** skips the step. After two refusals it stops. **Stop** ends the task at any time.

It recognises an important click by the button's name and by the program it is in. That works for names such as Send, Delete, Buy or Install, in English and German. It can miss a button that only shows a symbol, has an unusual name or belongs to a chat program it doesn't know. So stay nearby when it works in a program where a click can't be taken back.

While it works in another program, the Now Bar of Cosmos Taskbar (0.3.33 or newer) shows the step, with **Open** and **Stop**. Without a visible Now Bar, for example in full screen, a small panel at the bottom right shows them. Questions always come up in that panel.

**What it never does:** type passwords or read password boxes, use Cosmos AI's claude.ai tabs, Cosmos Messenger or Cosmos Lounge, use a terminal, a password manager or the registry, start scripts or write ones for Windows itself (.bat, .ps1 and the like), download programs from web pages, switch off Windows' protection or answer its questions for you, or open folders outside your own. Deleted files go to the recycle bin; where a drive has none, the question says that deleting is for good. Text it finds in files, windows and web pages counts as information, not as an order.

**What to expect:** it is a small model. Short jobs of a few steps usually work. Long jobs on the screen often go wrong, for example working a calculator key by key. It works with the texts in a window. Most programs tell Windows what is in them. If one doesn't, such as Cosmos Studio, the local AI takes a picture of that window, finds the texts in it with Windows' own text recognition and uses the mouse there. The picture stays on this PC, in memory only, and is gone as soon as the texts are found. Buttons that only show a symbol, drawings and games are still beyond it. Check what it did.

**Which model:** the button **Model** at the top offers these ways to work.

- **Thinks first** (the default): Gemma 4 E4B plans before every step. Better with tasks of several steps, but slower.
- **Fast:** the same model acts at once. Good for questions and short tasks.
- **Large:** Gemma 4 26B, a much larger model, downloaded once (14.2 GB). Most of it stays on the SSD and is read from there while it works, so it runs on a PC with 16 GB of memory. It is better at writing programs and no better at controlling the PC, and it is slow: one to three words a second. It needs 5 GB of free memory, so close big programs first. If there is less, the smaller model answers, and the line at the top says so. The first time, it writes a second file (12.9 GB) from the downloaded one, which takes a few minutes and makes it read faster from then on; without 25 GB of free disk space it works without that file. After that it only reads from the SSD, which doesn't wear it out. This is a test version of that way.
- **Coding** (only on a desktop PC with its own graphics card and at least 24 GB of memory): Qwen4 35B by Alibaba, the best one here for writing programs. It is downloaded once (35.2 GB) and made for a card with 16 GB in a PC with 32 GB: what the card has no room for stays in the PC's memory, and a table of 11.5 GB is read from the SSD. It thinks briefly before it answers. If it doesn't work on your card, the smaller model answers, and the line at the top says so. Choose **Coding** again to try once more.

**Uncensored:** the switch in **Model** uses versions of the same two models that others changed so that they hardly refuse a question. They are separate downloads (4.3 GB, and 14.2 GB for Large) and nothing is downloaded until you click it. They come from Hugging Face, from the makers SC117 and OS-Software, under the Apache 2.0 licence; Google doesn't check them. The questions before important steps and everything it never does stay the same. They can say wrong or harmful things without a warning. The writing helper keeps the normal model.

The model is loaded when you open the page and takes about 5 GB of memory (Large: what is free, but about 4 GB stay for its other parts and other programs). It is freed two minutes after you leave the page or close the small window, or at once when the writing helper needs it. On a laptop with a Snapdragon X, the model runs on the NPU (AI chip), which reads and writes faster than the processor; the line at the top then says "on the NPU". If the NPU doesn't work, the processor takes over by itself. Large shares the work there: the NPU computes what every word needs, the processor the parts that come from the SSD. That reads faster and writes about as fast as the processor alone.

**On a desktop PC with its own graphics card** (AMD, NVIDIA or Intel, with a current driver), the local AI and the writing helper use the card, and the line at the top says "on the graphics card". The card's memory decides what fits: about 6 GB for the smaller model. Large is made for a card with 16 GB; what doesn't fit there is computed by the processor from the PC's memory. If the card doesn't work, the processor takes over by itself.

**Programs:** it can look for programs and install them with winget, Windows' own package manager, whose packages have a named maker and a checksum. Before every installation you see name, maker, version and source, and nothing happens without **Allow**. If the program needs administrator rights, Windows asks you itself. Small command line tools it got this way, such as ffmpeg, it can also use; it shows the whole command each time. To remove a program, use Windows Settings > Apps.

## Chats, projects and memory

On the **Local AI** page, the button at the top left shows or hides the list of chats and projects.

**Chats** are saved by themselves, also those from the small window. Click one to go on with it. With more than three chats there is a search box over the list: it finds words in the names and in everything that was said, and a click opens the chat at that place. In a project it searches the project's chats. The three dots rename it, put it into a project, save it as a text file or delete it. Under an answer you can copy it, and the last one has **Try again** for another answer. If you'd rather keep nothing, switch off **Memory > Keep chats**. A chat you reopen asks again before it uses your PC.

**Projects** keep together what belongs to one thing: chats, instructions ("Answer briefly", "Prices in euros"), folders and notes. The AI follows the instructions in every chat of the project. Deleting a project keeps its chats.

**Connect folder** (above the box you type in) shows the AI a folder outside your usual ones too, for one chat or for a whole project. It finds files there, searches for words inside text files, reads long files piece by piece and can change one place in a file. It asks before every change to a file's content and before deleting, and the old version goes into the recycle bin. A whole drive, Windows' own folders, program folders and places where passwords and keys are kept can't be connected.

**Memory:** say "Remember that ..." and the AI keeps a short note that every new chat starts with. It also notes lasting things you tell it about yourself. Each note shows as a step in the chat, and **Memory** lists them all, to change or delete. Only the newest notes fit in, about 2,400 characters. A web search that contains words from your notes asks you first. **Use memory** switches it off.

**Summaries:** the model can only hold a limited amount of a chat. The line above the box shows how full it is. At 80 % it writes itself a short summary that takes the place of the earlier messages, and **Summarise** does it at once. You still see all messages. The AI may lose details that aren't in the summary; click the step to read it.

**Your PCs** shares chats, projects and notes between your own PCs, directly over your home network and encrypted, without an account or a server.

1. Both PCs need this version of Cosmos AI and must be on, in the same network.
2. On the first PC choose **Your PCs > Show a code**.
3. On the other PC choose **Your PCs > Enter a code** and type it. The code is valid for ten minutes and for one PC.
4. If Windows asks whether Cosmos AI may use the network, allow **private networks**. If the PCs don't find each other, type the address shown under the code as well.

From then on they compare notes about once a minute while both are on; Cosmos AI doesn't have to be open, but the writing helper has to be switched on. If you change the same chat on both before they have met, you get both versions. Deleting something deletes it on the other PC too. Folders, files and the permission to use the PC are never shared. **Disconnect** ends it; the chats stay. It doesn't work with the phone app, and it doesn't share your claude.ai chats, which are in your Claude account anyway. Until you connect a PC, nothing listens on the network.

## The writing helper

Press **Ctrl + Alt + G** in any program. A small window opens. It can write a text, correct spelling and grammar, make bullet points, summarise, shorten, change the tone, and translate between German and English.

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

Settings (gear button) > **Writing helper**: switch it on or off, choose what the Copilot key opens (local AI, writing helper, or whatever Windows opens), choose another hotkey, switch the NPU off, or delete the model to get the 4.2 GB back. The helper starts with Windows while it is switched on, and it is also what listens for the Copilot key.

## claude.ai in tabs

Cosmos AI opens claude.ai in tabs. Each tab belongs to one of your **accounts** (for example "Personal" and "Work"), and each account stays signed in on its own. That means you can have your personal Claude and your work Claude open side by side.

Cosmos AI is an unofficial client for claude.ai. It is not made by Anthropic.

## Install

Keep these files together in one folder, for example `C:\Cosmos Suite\GalaxyChat\`:

- `GalaxyChat.exe` (the app; the file kept its old name)
- `GalaxyAI.exe` (the writing helper)
- `GalaxyAIEngineNPU.exe` and the folders `npu` and `npu-large` (only for laptops with a Snapdragon X; optional. `npu-large` is for the model Large and needs `npu` too)
- `GalaxyAIEngineGPU.exe` (only in the version for desktop PCs: runs the AI model on the graphics card; optional)
- `GalaxyAIEngine.exe` (runs the AI model)
- `GalaxyAIEngineDraw.exe`, and for desktop PCs `GalaxyAIEngineDrawGPU.exe` (draw pictures; optional)
- `GalaxyAIEngine-i8mm.dll` (only in the ARM version: the same engine for newer Snapdragon chips, used by itself where the chip can)
- the folder `csharp` (Microsoft's C# compiler, with which the local AI builds programs; optional)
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
| Ctrl + Shift + A | Local AI |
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

`GalaxyChat.exe --new-tab` opens a new tab in the running app (Cosmos Select's "Ask in Cosmos AI" uses this). Add `--account Work` to pick the account. A claude.ai link as an argument opens that link in a new tab. `--agent` opens the local AI, `--ask` its small window (or closes it).

## Performance test

Start it with `GalaxyChat.exe --perf`. Every second it adds a line to `%LOCALAPPDATA%\GalaxyStudio\Chat\perf.jsonl` with start-up time, tab-strip frame times, memory and CPU (the app and its page processes), how long tab switches take, and memory per tab.

## Where things are stored

`%LOCALAPPDATA%\GalaxyStudio\Chat\`: `state.json` (your accounts, tabs and settings) and `WebView2\` (each account's browser profile with its sign-in). `helper.json` (the writing helper's hotkey) and `models\` (the AI model, 4.2 GB; with Large another 27 GB) are there too, and `local\` with the local AI's chats, projects and notes. These are ordinary files that only your Windows account can open; the key for sharing them is encrypted by Windows. Settings > About > Data folder > **Open** takes you there.

## What's new in 0.16.0

- **The play-money race:** the AI now gets guidelines for trading and more numbers, such as the 50-day average and what it paid. In the test on past prices it lost 2.0 percent with them and 22.3 percent before. It needs Cosmos Trade 0.4.1 or newer. If both Large models are there, the uncensored one decides, because the test ran with it.
- When you ask whether to buy, the AI no longer treats candle patterns as reliable signals.

## What's new in 0.15.0

- **Search in chats** looks inside all saved chats, not only at their names. It shows the place, and a click opens the chat there.

## What's new in 0.14.0

- **Copy** under every answer of the local AI, and on each block of code.
- **Try again** under the last answer gives you another one, as long as the AI only answered and changed nothing on your PC.
- **Save as a file:** the three dots of a chat save it as a text file in Documents, folder Cosmos AI.
- Charts: the AI also gets the 20-day average, RSI, MACD and the change in 30 days, if Cosmos Trade 0.3 or newer has them. "How is my play money doing?" also tells how the race stands.
- After a chat with pictures, the model is no longer loaded a second time without need.
- A chat that begins with a picture alone now has a name in the list.
- Pictures of a chat that was deleted on another of your PCs are removed here too.
- The chat scrolls to the end when a picture arrives.

## What's new in 0.11.1

- Web pages (.html, .svg) that the AI wrote after it saw your files, windows or the internet only open after you say yes, because a page could send something out.
- On a drive without a recycle bin (most USB sticks) it says that deleting is **for good**. When it changes a file there, the old version stays beside it as "(old version)".

## What's new in 0.10.1

- Fixed: **Connect folder** opened Windows' dialog, but the folder you picked was never connected. If a folder can't be connected, the page now says why.
- A folder you connect before the first message stays connected when you then click **New chat**.

## What's new in 0.10.0

- The local AI can build real programs (.exe). It writes them in C#, corrects the errors and starts them if you allow it.
- It asks less often: files it wrote itself in a chat it can correct without a question. It still asks before it starts a program.
- Fixed: the page stayed at "Reading… 90 %" while the AI was already thinking or writing. It now says for example "Writing App.cs… 84 lines".
- Fixed: a long program was cut off after about 2,500 words of the model and then begun again. It now has room for about three times as much.
- If the AI engine really stands still for four minutes, Cosmos AI ends it by itself and goes on without the NPU or says so.
- With a folder connected, a bare file name such as App.cs means that folder. If your message is about a connected folder and none is connected, the page tells you before the AI starts.
- The button for the project now says **Project:** in front of the name, so it isn't mistaken for a folder.

## What's new in 0.9.0

- **Large** uses the NPU of a Snapdragon X laptop too, and still reads most of the model from the SSD. On a Galaxy Book4 Edge it read chats about 1.4 to 2 times as fast as the processor and long prompts up to 3 times as fast (one test). Writing is about as fast as before.
- The local AI says so when an answer was cut off because it got too long.

## What's new in 0.8.0

- **Model > Coding:** Qwen4 35B writes programs on desktop PCs with a large graphics card.
- A PC you connected under **Your PCs** could be missing in the list. Fixed.

## What's new in 0.7.0

- **Chats** of the local AI are saved and listed at the side. **Projects** group them, with their own instructions, folders and notes.
- **Connect folder:** the local AI can work in a folder you choose, search inside files and change single places.
- **Memory:** notes that every new chat starts with. You can see, change and delete them all.
- **Summaries** make room in long chats.
- **Your PCs:** shares chats, projects and notes between your own PCs, encrypted and without a server.
- On a desktop PC with its own graphics card, the local AI and the writing helper use the card (AMD, NVIDIA or Intel, through Vulkan). If the card doesn't work, the processor takes over.

## What's new in 0.6.1

- The local AI asks once per chat whether it may use your PC, and after that only before important steps.
- **Model > Uncensored:** versions of both models that hardly refuse a question, as separate downloads.
- The window behind the Copilot key opens and closes with an animation.
- Windows' own settings now always count as important, also inside the new Settings app.

## What's new in 0.6.0
- The local AI runs on the NPU of a Snapdragon X laptop. On a Galaxy Book4 Edge it read a long chat about six times as fast as the processor and wrote more than twice as fast. Settings > Writing helper > **Use the NPU** switches it off, for the writing helper too.
- If the PC ever restarts by itself while the NPU is working, Cosmos AI goes back to the processor.

## What's new in 0.5.9
- **Large** reads questions and texts faster. At its first use it prepares a second file (12.9 GB) on your SSD for that, once, and shows how far it is. Nothing is downloaded. Writing is not faster.

## What's new in 0.5.8
- Fixed: when it was closed after the small Copilot key window had been used, Cosmos AI ended with an error. Nothing was lost, but Windows noted a crash.
- A model download is no longer ended after ten minutes when only the small window was used.

## What's new in 0.5.7
- **Model > Large** is now Gemma 4 26B, which mostly stays on the SSD (a test version, 14.2 GB to download). It replaces the 12B, which hardly any laptop had the memory for. What was downloaded of the 12B is deleted when you press **Download**.
- The local AI can save programs it writes as a file (.py, .js, .html and others). It shows you the whole text and asks each time. It never starts them, you do.
- Longer answers, so that programs aren't cut off.

## What's new in 0.5.6
- The local AI can **download programs**: "Install VLC", or "Turn film.mov into an mp4", for which it gets a tool such as ffmpeg. It uses only winget, Windows' own package manager, and asks before every installation with name, maker, version and source. It can also use command line tools from there; you see the whole command first, every time.
- The first start after this update takes longer once, because the model reads its new instructions.

## What's new in 0.5.5
- The local AI can use the **internet**: it searches (with Parallel, which gets only the search words) and reads web pages. The steps show what it searched and opened. Once it has seen your files or windows in a chat, it shows you the words before it searches. **Model > Internet** switches it off.
- The first start after this update takes longer once, because the model reads its new instructions.

## What's new in 0.5.4
- The **Copilot key** opens a small see-through window in the middle above the taskbar to ask the local AI, with the model you chose last. The main window stays closed.

## What's new in 0.5.3
- The local AI can use programs that don't tell Windows what is in their window, such as Cosmos Studio, Files, Photo and Mail: it reads the texts from a picture of the window and clicks, types and scrolls with the mouse. While it does, leave the mouse alone.
- The **Copilot key** opens the local AI, with the model you chose last. The writing helper stays on Ctrl + Alt + G. You can change what the key opens in Settings > Writing helper.
- The Now Bar gets a progress bar for the local AI while it gets ready or reads.
- It asks less often whether it should take a step, and just takes it. Clicks, typing and everything important still need your permission.

## What's new in 0.5.2
- The local AI is ready within seconds from its second start on, and shows the progress of the first one. It is much less slowed down in Windows' "best power efficiency" mode.
- The local AI shows what it is doing in the Now Bar of Cosmos Taskbar (0.3.33 or newer) instead of in a panel over your windows.

## What's new in 0.5.1
- The local AI plans before every step, so it gets more tasks of several steps right. **Model** switches back to the faster way, or to the larger Gemma 4 12B.

## What's new in 0.5.0
- New: the **local AI**. Ask the model on this PC, or let it do small jobs here: open apps, work with files, click and type. It asks before it changes anything.

## What's new in 0.4.3

- Opening Cosmos AI right after closing it works. Before, nothing could happen.

## What's new in 0.4.2
- The Copilot key no longer opens Start together with the writing helper.

## What's new in 0.4.1
- The Copilot key works more reliably: also when Windows was very busy while signing in, and when another program holds back Win or Shift. Settings > Writing helper shows whether the key arrived.

## What's new in 0.4.0
- The writing helper and the local AI can use the NPU of a Snapdragon X. If the PC ever restarts by itself while the NPU is working, Cosmos AI switches the NPU off and uses the processor. You can switch it on again in Settings > Writing helper.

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
