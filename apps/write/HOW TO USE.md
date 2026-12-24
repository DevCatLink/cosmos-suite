# Cosmos Write

Checks grammar and spelling live, in English and German, while you type in other programs.

## Start
1. Open `GalaxyWrite.exe`. The window opens and the checker starts in the background (icon next to the clock). From then on it starts with Windows.
2. Type in any text box. Mistakes get a wavy line: **red** = spelling, **violet** = grammar, **yellow** = commas and capital letters.
3. Rest the pointer on a marked word. A card opens with the explanation and up to four corrections. Click one to put it in.
4. The round counter in the corner of the text box shows how many mistakes there are. Click or tap it to go through them one by one (this is the way to do it by touch).

On the card, **Ignore** hides the word until the checker restarts. **Add to my words** keeps it for good.

The language is recognised for each sentence, so English and German can be mixed. Other languages are left alone.

## Where it works
- Browsers (Chrome, Edge, Firefox), Word, Outlook, Notepad, Cosmos Chat, Cosmos Messenger and most other programs with normal text boxes.
- In Cosmos Chat and Cosmos Messenger only the box you type in is read, never chats or messages.
- Not in the other Cosmos apps' own text boxes yet (for example writing a mail in Cosmos Mail): they draw their text themselves and Windows can't see it.
- Not in programs that run as administrator, unless Cosmos Write does too.
- Left out on purpose: password boxes, address bars, terminals, code editors, password managers and remote desktops. You can change that list in the window under **Apps to leave alone**. Password boxes are never read, not even after "Show password".

## Icon next to the clock
Click: opens the window. Right-click: pause for an hour, don't check in the current app, quit.

## Window
- **Try it**: a box to test sentences.
- **Relaxed**: ignores small letters and missing commas, for chats.
- **Counter**, **Start with Windows**, **Apps to leave alone**, **My words**.

## Privacy
Everything is checked on this PC. The text is only held in memory while its box is active. It is never saved, logged or sent, and the checker has no internet access of its own (only Cosmos Update looks for new versions). Keys are not recorded: Cosmos Write reads the text box itself, the way a screen reader does.

`%LOCALAPPDATA%\GalaxyStudio\Write\settings.json` holds the settings, the list of apps and the words you added.

## Good to know
- The first check takes a moment because the rules are loaded. They need about 170 MB for English and about as much again for German, and are unloaded after five minutes without typing.
- It finds many mistakes, not all. Some correct sentences may get marked too.
- Undo (Ctrl+Z) takes a correction back in most programs.

## Command line
`--background` checker without a window · `--quit` end the checker · `--perf` write `perf.jsonl` (speed and memory, never text) · `--reset-window` forget the window's place

## Licences
The folder `licences` has all texts and says where each part comes from.
- English: Harper, Apache License 2.0.
- German rules (`german\de_rules.bin`, `de_tokenizer.bin`): LanguageTool, converted by nlprule, LGPL 2.1.
- German dictionary (`german\de.dic`, `de.aff`): igerman98 by Björn Jacke, GPL version 2 or 3.

The German files are separate files that Cosmos Write only reads. Without the folder `german` it checks English only.

## Version 0.1.3 (24 December 2026)

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- Opens faster from the second start on.
- No crash when it starts right after Windows.

## Version 0.1.2 (22 December 2026)
- A correction is only put in when the right word is really selected in the right box. Before, a program that was slow to answer could get it in the wrong place.
- A password stays unread when "Show password" makes it visible.
- The card closes when you go on typing, and opens again after you move the pointer.
- Damaged settings are repaired as far as possible; the old file is kept as `settings.damaged.json`.
- The checker recovers when its engine or the graphics driver was stopped.

## Version 0.1.1 (22 December 2026)
The German dictionary and rules are separate files in the folder `german`, and all licence texts are included.

## Version 0.1.0 (21 December 2026)
First version.
