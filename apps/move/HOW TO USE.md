# Cosmos Move 1.2

Moves your files, the Cosmos apps' settings and other programs from the old laptop to the new one. The laptops connect directly to each other, wirelessly and encrypted. No router is needed for the copy. The old laptop is only read: nothing on it is changed or deleted.

## Steps

1. Plug in both laptops, put them next to each other and leave both lids open. Copy `GalaxyMove.exe` (the same version) to both. Leave the new laptop in its usual Wi-Fi: then the direct link can use the fast 5 GHz band.
2. **New laptop:** open it, choose **The new one**, then **Show the code**. Windows asks for permission once: choose Yes.
3. **Old laptop** (on the monitor): close your programs, open Cosmos Move, choose **The old one** and type the code.
4. **New laptop:** switch off what you don't want and press **Start moving**. The Cosmos apps can stay open on the new laptop. At the end they close for a moment and open again with the settings from the old one.
5. When it's done, sign out and in once on the new laptop and look through your files. Then switch the old laptop off and leave it off. Don't reset it until you're sure.

In a hurry? **Only the keys now** instead of **Start moving** brings only the signing keys, the server key, the server entry of Cosmos Update and the saved sign-ins. That takes seconds, and updates can then be uploaded from the new laptop. Do the rest later: open Cosmos Move on both again and press **Start moving**.

If Windows says it protected your PC, choose **More info**, then **Run anyway**: the program isn't signed.

If the connection drops or you close the window, open Cosmos Move on both again. It goes on where it stopped, also after a move that was begun with version 1.0.

With a lid closed, Windows goes to sleep and the copy waits. While Cosmos Move copies, it keeps both screens on.

## Where things go

- Desktop, Documents, Pictures, Downloads, Videos, Music and the rest of your user folder: to the same places. A file that already exists with other content stays, and yours gets "(from ...)" in its name.
- If OneDrive looks after a folder on the new laptop, the files go next to it, for example to `C:\Users\<you>\Documents`. Nothing is put into OneDrive.
- `C:\Users\<you>\From <old laptop>`: the report, files OneDrive hadn't uploaded, browser bookmarks to import, settings of programs that can't simply be put in place, and a list of all programs.
- Cosmos apps: files the new laptop already has stay. While copying, the settings from the old laptop wait in `%LOCALAPPDATA%\GalaxyStudio arriving`. At the end they take the place of those on the new laptop, which are kept in `%LOCALAPPDATA%\GalaxyStudio before the move ...`. Web sign-ins and downloaded models of the new laptop stay in use.
- Both signing keys and the server key are read back and compared with the old laptop. The report says so for each.

## What doesn't move

- Sign-ins of browsers and web apps (WhatsApp, Claude, Discord, Spotify's player), and passwords saved in browsers.
- Files that exist only in OneDrive. They come back when you sign in to OneDrive.
- Programs that aren't in Microsoft's list. They are in the list of programs.
- Cosmos Shell: it stays on or off as it is on the new laptop. If it is running, Windows' own desktop shows until you sign in the next time.
- Windows settings such as the wallpaper, and the history of Cosmos Settings.

## If the laptops don't find each other

Check that the code is the same and that Wi-Fi is on. After a minute the old laptop also looks on the network both are in. To use a network cable or your home Wi-Fi from the start, open **Other ways to connect** on both and switch the direct connection off. A plain USB-C cable can't connect these two laptops.

## If it is slow

Under the progress it says which band the link uses, how fast it is at the moment and what is left. On 2.4 GHz expect about 5 to 10 MB per second. A network cable between the laptops (two USB network adapters) is the fastest. You can switch at any time: close Cosmos Move on both, connect the cable, switch the direct connection off under **Other ways to connect** on both, and start again.
