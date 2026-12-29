# Cosmos Files: how to use it

Cosmos Files is a fast file explorer for Windows 11. It is part of Cosmos Suite and is built natively in Rust, for ARM64 laptops and x64 PCs. It does not replace File Explorer unless you turn that on yourself (see "Make it the default" below).

## Install
1. Copy the `GalaxyFiles` folder (it holds `GalaxyFiles.exe` and `libunwind.dll`) to
   `C:\Cosmos Suite\GalaxyFiles\`.
2. Double-click `GalaxyFiles.exe`. You can pin it to the taskbar from there.

The other Cosmos Suite apps (Gallery, Photo, Studio, Motion, Share, Mail, Index) are found automatically when they sit next to it in the same `Cosmos Suite` folder. If one of them isn't installed, its buttons are hidden.

## The window
- **Tabs** run along the top. Ctrl+T opens a new tab and Ctrl+W closes one. Middle-click also closes a tab, and you can drag tabs to reorder them. Right-click a tab to duplicate it or close the others. Ctrl+Shift+T reopens a closed one.
- **Back / Forward / Up / Refresh**, then the **address bar**. Click a part of the path to jump there, or click the empty space (or press Ctrl+L) to type a path. You can type things like `%USERPROFILE%\Desktop`, `D:`, `home` or `recycle bin`.
  - The arrows between the parts list the folders inside, so you can jump sideways.
  - While you type a path, a list suggests folders. Pick one with ↓ and Enter, or click it.
  - Right-click **Back** or **Forward** to see where you have been.
  - When the window isn't in front yet, the first click on the address bar only opens it for typing; it never jumps to the part you happened to click.
- **Search box** on the right:
  - Typing filters the current folder instantly.
  - Press **Enter** to search all subfolders too. Results appear live while the search runs.
  - If instant file search is turned on in Cosmos Suite, the names come at once on this PC's own drives. Everywhere else (network, USB sticks, archives) Files looks through the folders as before.
  - If Cosmos Index is installed, Enter also finds files by their content (photos by what's in them, PDFs by text). Those hits show "Content: …" in the details.
- **Command bar** (kept simple, like Samsung My Files):
  - **New** (folder, text document, and the file types your installed programs offer, such as Word or Excel), and **Paste** when you've copied something.
  - **View** (Icons / List / Details) and **Sort**. Each folder remembers its own view. Folders you never switched open as Icons when they are mostly photos and videos, otherwise as Details.
  - **More**: Undo/Redo, Select all, Group, Hidden files, File extensions, Preview pane, Two panes and Settings.
- **Select files** and a floating bar appears at the bottom with Copy, Cut, Share, Delete and ⋯.
- **Sidebar**:
  - Home, your Desktop, Downloads, Documents, Pictures, Videos and Music.
  - **Pinned** folders. Drag a folder onto "Pinned", or right-click it and choose "Pin to sidebar". Right-click a pinned folder and choose "Unpin from sidebar" to remove it.
  - Your drives, with free-space bars. The SD card is marked, and a drive that doesn't answer says "Not responding" instead of freezing the window.
  - The **Recycle Bin**.
  - Right-click any of them for more: open in a new tab, eject (memory cards, USB sticks and discs), properties, or Windows' own menu.
- **Home** shows your folders, your storage and your recent files.

## Icons view
- Names use up to two lines. A name that is too long loses its middle (`GalaxyInd…probe.bat`), so the end and the extension stay readable. Hover a tile to see the full name, type, size and date.
- Folders are amber, like in Samsung My Files. Every file type has its own coloured icon: pictures, videos, music, PDFs, documents, spreadsheets, slides, text and logs, code, scripts (.bat, .ps1), ZIP and other archives, apps, libraries (.dll), fonts and disk images. Unknown types show a grey page with their extension (for example `.XYZ`).
- Photos and videos show a thumbnail. Programs (.exe), shortcuts (.lnk) and icon files (.ico) show their own icon. Until a thumbnail or icon has loaded, or if a file has none, you see the type's icon. A tile is never blank.

## Mouse, touch and keyboard
- Click selects and double-click opens. Use Ctrl+click and Shift+click for more items, or drag a box to select several.
  - The box can start anywhere that isn't a picture or a name: between the tiles, on the empty part of a row, or in the margin. Hold **Ctrl** to switch what it touches on or off, or **Shift** to add to the selection. Near the top or bottom edge the list scrolls along, and **Esc** puts the old selection back.
  - Dragging a file by its picture or name, or anywhere on it once it is selected, moves the file.
- On the touchscreen, a tap opens. Long-press to select (One UI style). While something is selected, a tap adds or removes items, and swiping scrolls.
- Right-click, long-press or Shift+F10 opens the Cosmos menu. You can also move through it with ↑ ↓ and Enter.
  - The top row has Cut, Copy, Rename, Share and Delete.
  - Below are the main actions, and **More** shows the rest (Open with, Copy as path, Pin, Terminal…).
  - **Show more options** at the bottom opens the full Windows menu, so 7-Zip, Defender, OneDrive and other add-ons all still work.
- To move or copy, drag files onto a folder, a sidebar entry, a tab, or the other pane. Drag them out of the window to move them to the desktop, File Explorer or mail. Ctrl while dropping = copy, Shift = move, and Alt (or Ctrl+Shift) = make a shortcut.
  - Drag with the **right mouse button** and Files asks when you let go: copy here, move here or create a shortcut.
  - A drag only starts once you clearly move the pointer with the button held (at least 10 px at 125 % scaling), so a click, also on the touchpad, never moves anything. Holding still does not start a drag either. With a finger, swiping always scrolls.
  - Rest on the folder for a moment. It lights up in amber, and the chip next to the pointer says **Move to <folder>** (or **Copy to …**). Only then does letting go move the files. If you let go before it lights up, nothing happens.
  - After a move or copy, a bar at the bottom says, for example, *Moved 'GalaxyDesktop' to GalaxyShare*. Press **Undo** there, or **Ctrl+Z**, to put it back.
- The **F2** box only selects the name part, not the extension. Enter saves and Esc cancels. **Tab** saves and goes on to the next file, Shift+Tab to the one before.
- Files you **cut** look faded until they are pasted.
- **More** in the right-click menu also has Create shortcut, Run as administrator (programs) and Set as desktop background (pictures). On empty space it has Paste shortcut, Invert selection, Find copies and Biggest files.
- **Ctrl and the mouse wheel** change the size of the icons, and **F11** fills the whole screen.
- **Delete** sends to the Recycle Bin, and **Ctrl+Z** brings it back. **Shift+Delete** deletes permanently, and asks first.
- **F3** turns dual pane on or off, and **F6** switches between the panes.

All shortcuts follow File Explorer and can be changed in **Settings → More settings**:

| Key | Action |
|---|---|
| Ctrl+C / X / V | Copy / Cut / Paste (works with File Explorer both ways) |
| Ctrl+Z / Ctrl+Y | Undo / Redo (rename, move, copy, new folder, delete) |
| F2 | Rename |
| Delete / Shift+Delete | Recycle / delete permanently |
| Ctrl+Shift+N | New folder |
| Alt+Left / Alt+Right / Alt+Up / Backspace | Back / Forward / Up / Back |
| Ctrl+L, Alt+D, F4 | Address bar |
| Ctrl+F, Ctrl+E | Search |
| Ctrl+T / Ctrl+W / Ctrl+Tab | New / close / next tab |
| Ctrl+Shift+T | Reopen closed tab |
| Ctrl+N | New window |
| F11 | Full screen |
| F5 | Refresh |
| F3 / F6 | Dual pane / switch pane |
| Alt+P | Preview pane |
| Alt+Enter | Properties |
| Shift+F10 | Context menu |
| Ctrl+H | Show hidden files |
| Ctrl+Shift+2 / 5 / 6 | Icons / List / Details view |
| Ctrl+Shift+C | Copy as path |
| Ctrl+, | Settings |
| Ctrl+Shift+P | Performance overlay |

## Preview pane (Alt+P)
- **Pictures** are shown sharp, the right way up.
- **Text and code** are shown with simple colours.
- **PDFs** show the first page. With Cosmos Index installed, a short summary appears too. Press **Better summary** for a longer one written on the laptop itself.
- **Videos** show a still frame, the length, and **Play in Cosmos Gallery**.
- **Folders** show how many files and folders they hold.

## Working with the other Cosmos apps
Right-click a file:
- **Pictures:** Open in Cosmos Gallery or Edit in Cosmos Photo.
- **Videos:** Play in Cosmos Gallery or Add to Cosmos Studio.
- **Projects:** `.galaxyvideo` (and older `.splice`) files open in Cosmos Studio, `.galaxymotion` files in Cosmos Motion.
- **Any file:** Share with Cosmos Share, or Email with Cosmos Mail.
- **Open with…** shows Windows' own app picker.

Other apps can show a file in Cosmos Files with `GalaxyFiles.exe --select "C:\path\file.jpg"`. To open a folder, a ZIP or a RAR, use `GalaxyFiles.exe "C:\path"`.

## Rename several files at once
Select two or more files or folders and press **F2** (or right-click → Rename).
- **Name and number:** type a name, and the files become `Holiday 1.jpg`, `Holiday 2.jpg` and so on, in the order they are shown. The small box holds the first number. Type `001` there if you want three digits.
- **Find and replace:** changes a part of every name, for example `IMG_` to `Trip `. Leave the second box empty to remove the text.
- The list shows every new name before anything happens. A name that is already taken or not allowed is marked red, and **Rename** stays off until that is solved. Hover it to see why.
- File extensions always stay as they are.
- **Ctrl+Z** brings all old names back in one step. If one file can't be renamed (because another program has it open, for example), none of them is.
- In a folder where Windows wants administrator rights, rename files one by one.

## How big is a folder?
Select a folder with the preview pane open (Alt+P). Its size and the number of files in it are counted in the background and shown there and in the bottom line.
- **Stop counting** stops it. Selecting something else does too.
- Folders on the network are only counted when you press **Count the size**.
- Files that are only in OneDrive count with their full size, and the pane says how much of it is only online. Nothing is downloaded. Links to other folders are not followed.

## Find copies and big files
Right-click a folder, or the empty space in one → **More**:
- **Find copies in here** lists files that exist more than once, also under another name, with the biggest first. They are compared byte for byte. The oldest of each group comes first, with the same date the one with the shorter name; **Select the extra copies** selects all the others. Look them over, then press Delete: they go to the Recycle Bin.
- **Biggest files in here** lists the biggest files in the folder and everything below it.

Find copies leaves out files that are only in OneDrive, so nothing is downloaded, and on a whole drive the folders of Windows and of installed programs.

## Archives: ZIP, RAR, 7z and TAR

### Look inside
Double-click a .zip, .rar, .7z, .tar or .tar.gz (.tgz) and it opens like a folder. Nothing is unpacked for that.
- Go through its folders, use Back, Up and the address bar, sort, filter and search as in any folder.
- **Open a file** with a double-click. Cosmos Files unpacks only that file and opens a **read-only copy**. To change a file, copy it out first.
- **A program** is started together with the files next to it. Windows still warns about programs from the internet.
- **Get files out**: select them and press **Copy** (Ctrl+C) and paste them where you want, press **Extract** to put them next to the archive, or drag them to a folder, the other pane, the sidebar or out of the window. With big files, hold the drag for a moment until they are unpacked. If you let go too early, just drag again.
- If a name is already taken, the new file gets a number (`photo (2).jpg`). Nothing is overwritten. **Undo** removes what came out.
- **Extract all** at the top unpacks everything into a new folder next to the archive.
- The preview pane shows files up to 24 MB. In big archives other than .zip (over 256 MB unpacked) it stays empty, because they may have to be read from the start.
- Archives inside archives open too. For a split one inside another archive, take all its parts out first.
- Archives can only be read: renaming, deleting or adding files inside one isn't possible. Extract it, change the files and compress them again.
- To open an archive with another program such as WinRAR, right-click it → More → **Open with…**

Opened and copied files are kept in a temporary folder. Cosmos Files clears it when you close the window, except for files that are still on the clipboard, were opened in the last minute or belong to a program you started. Those are cleared the next time you start it, once they are 12 hours old.

### Pack and unpack
- Right-click → **Compress to ZIP** packs the selection.
- Right-click → **Compress to RAR** does the same as a .rar file, also without WinRAR. Cosmos Files reads the finished archive back before it says it is done. The file is in the RAR 5 format, which WinRAR 5 and newer, 7-Zip and Cosmos Files open. If WinRAR is installed, its packer is used in the background instead, because it packs a little tighter.
- Right-click an archive → **Extract all** unpacks it into a new folder next to it. No other program is needed.
  - If a .rar or .7z has a password, a box asks for it. Cosmos Files remembers it until you close the window, and never saves it.
  - For an archive in several parts (`film.part1.rar`, `film.part2.rar`…), keep all parts in one folder and extract any one of them.
  - **Split ZIP files** work the same way: `film.zip.001`, `film.zip.002`… and `film.z01`, `film.z02`… with `film.zip`. Double-click any part to look inside, or select one part or all of them and choose **Extract all**. If a part is missing, a message names it before anything is unpacked. `.7z.001` works too.
  - If a file in a .rar is damaged, it is left out and named, and the others are still unpacked.
  - .7z and .tar files can only be unpacked, not made. A .7z packed with a rare method (such as Deflate or Zstandard) isn't supported.
  - Links inside a .rar, .7z or .tar are left out, because they could point to other places on your PC.
  - If the .rar, .7z or .tar was downloaded from the internet, the unpacked files keep that mark, so Windows still warns you about unknown programs.
- A progress card appears in the lower-right corner, and you can cancel from there.
- The progress also shows in Cosmos Taskbar's Now Bar.
- Password-protected ZIP files show their names here, but can't be unpacked. Use Windows' own ZIP support for those, or 7-Zip or WinRAR if the ZIP is split.

## Make it the default (optional)
These options are in **Settings → General**:
1. **"Open in Cosmos Files" in folder menus:** press **Add**. Right-clicking any folder, drive or folder background in File Explorer or on the desktop then shows "Open in Cosmos Files". File Explorer stays the default.
2. **Open folders in Cosmos Files by default:** this switch is **off** until you turn it on.
   - When on, double-clicking a folder anywhere in Windows opens Cosmos Files.
   - Win+E and some system windows still use File Explorer.
   - Turning the switch off puts back exactly what was there before.
   - If you ever move or delete `GalaxyFiles.exe`, turn the switch off first.
3. **Open ZIP and RAR files in Cosmos Files:** press **Choose…**. Windows' own settings page opens, because only you can choose a default app. Pick Cosmos Files there for `.zip` and `.rar`. **Remove** takes Cosmos Files off that list again, and Windows goes back to its own program.

All three only change settings for your own account, and need no admin.

## Settings (three pages)
- **General**
  - Hidden files, file extensions, picture previews and preview pane.
  - Which folder it starts on.
  - The two "Default app" options described above.
- **Look**
  - How folders open (Details, List or Icons; photo and video folders always start as Icons), and the icon size.
  - Window material (Solid / Mica / Acrylic) and colours. These are shared with every Cosmos Suite app, and the default is Windows 11 × One UI: the One UI 9 dark colours, with My Files' amber in Cosmos Files.
- **More settings**
  - About, start time and memory.
  - "Run speed test" (lists a 10,000-file folder).
  - The installed Cosmos apps.
  - All keyboard shortcuts (change any of them).

## Measuring performance
Start it with `GalaxyFiles.exe --perf` (or set `GALAXY_PERF=1`). It then writes one line per second to
`%LOCALAPPDATA%\GalaxyStudio\Files\perf.jsonl`, with:
- the start time,
- frame times (average and 95th percentile),
- memory and CPU use,
- the last folder listing time,
- the 10,000-file test result.

## Where it keeps things
`%LOCALAPPDATA%\GalaxyStudio\Files\settings.json` holds your settings: pinned folders, columns, shortcuts and the view of each folder. The shared theme is in `%LOCALAPPDATA%\GalaxyStudio\suite.json`.

## What's new in 0.2.1
- PDF summary card: the line next to "Summary" now says where it came from in plain words ("Quick summary"
  or "AI summary · on this device") instead of the model's file name, and the page count is no longer
  repeated under the summary (it's already in the details above). "Better summary" hides when the summary
  already is the AI one.

## What's new in 0.2.2 (new icon)
- New One UI 9-style app icon: a amber squircle with a white folder, in the colour of Samsung's My Files app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## What's new in 0.2.4
- **No more blank tiles.**
  - Folders now show the amber One UI folder.
  - Every file type has its own icon (.bat, .log, .md, .dll and so on). Unknown types show a page with their extension.
  - These icons are drawn by Cosmos Files itself. They no longer depend on Windows' icon lists, which on this Insider build gave nothing for most files.
  - Photos and videos still show thumbnails, and programs still show their own icon.
  - PDFs show the red PDF icon in the grid. The first page is still shown in the preview pane.
- **Safer drag and drop:**
  - A drag starts only after a clear move, at least Windows' drag distance and never under 8 px. A long, still press is no longer a drag.
  - A folder takes the drop only after the pointer has rested on it briefly, when it lights up and the chip says "Move to <folder>".
  - The gaps between tiles are no longer drop targets.
  - Every move or copy made by dragging can be undone from the bar at the bottom, or with Ctrl+Z.
- The preview pane shows a big folder or file-type icon when there is nothing else to show.

## What's new in 0.2.3
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. The last folder and sort order were already remembered. Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.

## What's new in 0.2.6
- **Fixed: Cosmos Files closed itself when you pressed Enter in the search box.** Pressing F5 while search results were showing could close it too.
- **Fixed: a rename could hit the wrong file** when something else changed the folder (a download finishing, for example) while the name box was open. The name box and the right-click menu now stay with their file.
- **Fixed: the window redrew itself all the time**, even when nothing happened. It now draws only when something changes, which saves battery.
- Search results update when you delete, move or rename something in them. F5 runs the search again.
- A tab you come back to shows what changed in its folder meanwhile.
- Dates now match File Explorer for files from the other half of the year (they were one hour off across summer and winter time).
- Compressing a folder that contains a link back to itself no longer runs forever.
- Dragging a tab quickly past several others keeps the right tab open.

## What's new in 0.3.0
- **Unpacks .rar files**, old and new ones, also with a password or in several parts. No other program is needed.
- **Packs .rar files** if WinRAR is installed.
- A file in a ZIP with a name Windows doesn't allow (such as `NUL`) now gets a `_` in front instead of causing an error.

## What's new in 0.3.1
- Checks for updates over the internet without needing a key on the PC.
- New names: the video editor is now shown as **Cosmos Studio**, and all apps together are **Cosmos Suite**. Folders and files keep their names.

## What's new in 0.4.0
- **ZIP and RAR files open like folders.** Look around, open files, and copy or drag single files out without unpacking everything.
- **Fixed: Ctrl+C, Ctrl+X, Ctrl+V and Shift+Delete did nothing.** They work on files now. The buttons and the menu always worked.
- Names with umlauts in ZIP files from older programs are shown correctly.

## What's new in 0.4.1
A clean-up version: many bug fixes, nothing looks or works differently.
- **Fixed: Undo could take away your own older files** when a copy or move had replaced or merged into them. Undo now only touches what the copy or move itself brought in.
- **Fixed: dragging something inside the Recycle Bin could delete it for good.** Dragging it into a folder now restores it there.
- **Fixed: files you couldn't see stayed selected** after filtering or hiding, so Delete could hit them too.
- **Fixed: Cosmos Files closed itself** when you held Shift and clicked, or pressed an arrow key, after the list had become shorter.
- **Fixed: closing the window cut off a running copy, move or compress.** The window closes at once, and the work is finished in the background.
- Compress to ZIP says so when a folder or file can't be read, instead of leaving it out silently. Files with the same name from different folders are all kept.
- Damaged ZIP files with a cut-off table of contents show an error instead of fewer files. Self-extracting ZIPs open too.
- The window comes back by itself after the graphics driver restarts.
- Two open windows no longer undo each other's settings.
- The preview pane no longer downloads files that are only in the cloud.

## What's new in 0.5.0
- **Compress to RAR works without WinRAR.**

## What's new in 0.5.1
- **Cosmos Files can be the default app for ZIP and RAR files** (Settings → General).
- Takes in the newest shared updater, and no longer names one laptop model.

## What's new in 0.9.0

- **Split ZIP files open and unpack**: `.zip.001`, `.zip.002`… and `.z01`, `.z02`… with a `.zip`. Split .7z files (`.7z.001`) too.

## What's new in 0.8.0

- **Find copies** and **Biggest files**, in the right-click menu under More.
- **Checksum (SHA-256)**, in the right-click menu of a file under More: copies the number. If you copied the one from a
  download page before, it says whether the file is the right one.
- The cross on a tab in the background closes it with one click. Before, it could disappear under the pointer.
- **Extract all** for .zip files keeps the files' own dates, and the mark that they came from the internet.

## What's new in 0.7.2

- Signing out or shutting down while files are being copied, moved or deleted: Windows now shows that Cosmos Files is still busy and waits for you, instead of cutting the copy off.

## What's new in 0.7.1
- Searching a folder and its subfolders is instant when Cosmos Suite's instant file search is on.

## What's new in 0.7.0
More of what Windows' Explorer does:
- **Tab in the rename box** goes on to the next file.
- **Cut files look faded** until they are pasted.
- **Dragging with the right mouse button** asks whether to copy, move or create a shortcut. New: Create shortcut and Paste shortcut.
- **Address bar:** the arrows list the folders inside, and typing suggests folders.
- **Menus** for tabs, for drives and sidebar folders (with Eject), and the history on Back and Forward.
- **New** offers the file types of your installed programs.
- Reopen closed tab, Run as administrator, Set as desktop background, Invert selection, several folders open in tabs, full screen, Ctrl+wheel for the icon size.
- The rename box and the arrow keys no longer end up behind the bar with Copy and Cut.

## What's new in 0.6.2
- **Fixed: dragging a box to select several files.** It only worked from a few spots, because the rows and tiles took the drag. Now it works in every view, with Ctrl, Shift and scrolling at the edge.

## What's new in 0.6.1

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.

## What's new in 0.6.0
- **Rename several files at once**, with a name and number or find and replace, a preview, and one Undo for all of them.
- **The size of a folder** in the preview pane.
- **.7z, .tar and .tar.gz files open like folders** and can be unpacked, just like .zip and .rar.
- In a narrow window, or next to the preview pane, the Details view makes its columns fit instead of cutting them off.
- After a moment without free graphics memory, the window draws again by itself instead of staying empty.

## Licence of the RAR and 7z code
Unpacking .7z files uses the open-source library sevenz-rust2 by its authors (Apache License 2.0, https://github.com/hasenbanck/sevenz-rust).

Packing .rar files uses the open-source packer rars by its authors (Apache License 2.0, https://github.com/bitplane/rars). It contains no code from RARLAB.

Unpacking .rar files uses UnRAR by Alexander Roshal. Its licence asks for this paragraph:

> UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words, is included in license, or in documentation if license is not available, and in source code comments of resulting package.
