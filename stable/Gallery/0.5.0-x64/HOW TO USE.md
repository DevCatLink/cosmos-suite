# Cosmos Gallery – how to use

Cosmos Gallery shows every photo and video on your PC, very fast. It is part of Cosmos Suite:
"Edit" opens Cosmos Photo (photos) or Cosmos Studio (videos), "Share" uses Cosmos Share, and so on.
Keep the folder `GalaxyGallery` (with `GalaxyGallery.exe` and `libunwind.dll`) next to the other Cosmos Suite folders.

## First start
- Double-click `GalaxyGallery.exe`. The window opens at once and the gallery starts looking for photos and videos
  in the background (bottom-left card: "Scanning this PC…").
- It searches Pictures, Camera Roll, Screenshots, Videos, Downloads, Desktop, your user folder and all drives
  (also SD cards and USB sticks). The next start is instant: it only looks at folders that changed.
- Thumbnails, icons, caches and pictures that belong to apps and games are **hidden** automatically.
  The card shows "Hidden: N". Click **Show** to see them (hover a tile to see why it was hidden).
- On battery saver, or on battery below 20 %, scanning pauses to save power (the card says so).

## The gallery
- **Left side:** All, Favourites, Pictures, Camera Roll, Screenshots, Videos, Downloads, Desktop; your cameras
  (e.g. "Camera (NX300M)" – every photo shot with it, wherever it is) and SD cards; your own folders.
- **Favourites:** click the heart in a tile's bottom left corner, use the heart above an open photo, or press **H**
  (also for a whole selection). *Favourites* on the left shows them all.
- **Albums:** **New album…** on the left, or select photos and choose **Album** in the bar at the bottom. An album can hold photos
  and videos from any folder, and one photo can be in several albums. It only points to the files: nothing is copied or moved,
  and deleting an album or using **Remove from album** never deletes a photo. Rename or delete an album with a right-click on it
  or with ⋯ next to **Sort**. (**Delete** on a photo does move the file to the Recycle Bin, also inside an album.)
- **Copies** finds photos and videos that are on this PC more than once, also under another name. They are compared byte for byte, and what
  takes the most space comes first. The first of each group is the one to keep: a favourite or one from an album, else the oldest. Rest the pointer on a photo to
  see its folder. **Select the extra copies** selects all the others; look them over, then choose **Delete** (they go to the Recycle Bin).
  Memory cards, USB sticks and files that are only in OneDrive are left out, so a photo you imported never counts as a copy of the one on the card.
- **Add folder…** (bottom of the list): add any folder, e.g. where you import NX300M photos. It is always scanned
  and never treated as junk.
- **Top:** search, **Open** (pick files), **Sort**, **Settings** (gear).
  Typing filters by file name, folder, camera or date (e.g. "December 2026").
  With Cosmos Index installed, press **Enter** to search by what is *in* the photo, e.g. "cat on a tree"
  (results show as "Best matches"; Esc goes back).
- **Chips:** All · Photos · Videos · RAW. The slider on the right makes thumbnails bigger or smaller (also Ctrl + / Ctrl −).
- While a thumbnail loads, the tile shows a small photo/video/RAW symbol. While the card bottom-left says
  "Scanning this PC…", the count can still change a little.
- Photos are grouped by the day they were taken. Videos show their length, RAW files (.srw) a brown "RAW" badge.
- **Sort → RAW and JPEG as one photo**: when the camera saved both, only the JPEG is shown, with a "+ RAW" badge. The chip
  **RAW** still shows the RAW files. What you do with such a photo (delete, share, copy) is done to the JPEG only: after
  deleting it, the RAW file is shown.
- **Click** a tile to open it. **Ctrl+click**, a **long press** (touch) or the **round check mark** selects tiles.
  With a selection a floating bar appears: Edit in Cosmos Photo · Edit in Cosmos Studio · heart · Album · Copy · Share · Email · Delete.
- **Right-click** a tile: Open, Edit, Search this image, Open file location, Add to favourites, Add to album…, Copy, Share, Email, Select,
  "Not junk: always include this folder", "Never show this folder", Delete (same rounded menu as the rest of Cosmos Suite).
- Scroll with the mouse wheel, the touchpad or by swiping with your finger (it keeps gliding).

## Photo viewer
- **Next / previous:** arrow keys, the round arrows at the sides, or swipe left/right.
- **Zoom:** mouse wheel, pinch, or the zoom bar at the bottom (− / % / + / Fit). **Double-click/tap**: 100 % ↔ fit.
  Drag to move around when zoomed in.
- **Top bar:** Back · **Edit** (Cosmos Photo / Cosmos Studio) · Rotate · Details (i) · Favourite (heart) · Share · Delete · More (…) · Full screen.
- **Rotate** (Ctrl+R) is saved into JPEG files without losing quality. RAW and other formats are only turned on screen.
- **Details** (I, or the (i) button): a card on the right with date, camera, lens, shutter speed, aperture, ISO,
  focal length, size and folder. The × closes it.
- **Delete** (Del) asks first, then moves the file to the Recycle Bin (you can restore it from there).
- **Copy** (Ctrl+C) copies the file – paste it into Explorer, WhatsApp, Mail…
- **More (…):** Add to album…, Copy, Copy file path, Open file location, Email, Search this image (Cosmos Select), Rotate left, Slideshow, Settings.
- **Slideshow:** F5 (full screen, next photo every 4 s; change it in Settings → Look). Space pauses, Esc stops.
- **Full screen:** F11 or F. The controls hide after a moment; move the mouse to show them.

## Develop RAW photos
Turns RAW files (e.g. the NX300M's .SRW) into finished JPEGs with a look you choose. Cosmos Photo 0.4.0 or newer does the
work in the background, so it has to be installed; without it the button isn't there.
- **Open it:** select one or more RAW photos (the "RAW" chip shows only those), then **Develop** in the bar at the bottom.
  Also: key **D**, right-click → *Develop RAW…*, or the camera button in the photo viewer.
- **Look:** Original, Natural, Vivid, B&W, Film, and your own. The sliders change it: exposure, contrast, highlights,
  shadows, warmth, vibrance, saturation, clarity, sharpening, noise reduction, vignette, grain. Double-click a slider to
  go back to the look's value.
- **Save as my look…** keeps your settings under a name. Your looks are the presets of Cosmos Photo, so they show up in both.
- **Arrow keys** or the round arrows show the same look on the next selected photo. **Hold to compare** shows it without.
- **Save JPEGs** writes a new file next to each RAW file, in full size, with date and camera: `SAM_0001.SRW` becomes
  `SAM_0001-edit.jpg`. The RAW file is never changed and nothing is overwritten (a second one is called `-edit-2`).
  It goes on in the background; **Stop** ends it. If you close the gallery, the photos still being saved are finished first.
- If you already edited a RAW photo in Cosmos Photo, its crop and layers stay and the look replaces its colours.

## Video player
- **Space / K** play-pause · **Left / Right** ±5 s · **J / L** ±10 s · **, / .** one frame back/forward ·
  **Up / Down** volume · **M** mute · **Ctrl+L** loop · **Shift+, / Shift+.** slower/faster · **F** full screen.
- The bar at the bottom: play, frame step, time, seek bar (hover it to see a preview picture), speed (0.5×–2×), loop,
  mute, volume, full screen (for videos this is the only full-screen button). Click the video to pause, double-click for full screen.
- PageUp / PageDown go to the previous/next item.
- HEVC videos need "HEVC Video Extensions" from the Microsoft Store.

## Settings (gear button or Ctrl+,)
Four pages:
- **Look:** Solid (true black) / Mica / Acrylic, colours, slideshow speed. "Windows 11 × One UI" is the default
  (One UI 9 dark colours; Cosmos Gallery uses Samsung Gallery's pink). This look is shared by all Cosmos Suite apps.
- **Folders:** scan the whole PC on/off, folders that are always included, excluded folders, "Scan now";
  below it **Storage**: thumbnail cache size, clear thumbnails, open the cache folder, performance overlay.
- **More:** updates and keyboard shortcuts (click a shortcut and press new keys to change it).
- **Default apps:** Gallery adds itself to Windows' "Open with" and Default apps lists when it starts; "Remove registration" undoes that for good. "Set as default app…" registers Cosmos Gallery for .jpg .jpeg .jpe .jfif .png .heic .heif .avif .webp .bmp .gif .tif .tiff
  .srw .dng .mp4 .mov .mkv .m4v .avi .wmv .webm .3gp .mts .m2ts. Windows then opens its Default apps page: pick Cosmos Gallery there
  (Windows 11 always asks you to confirm). "Remove registration" undoes it.

## Good to know
- You can open files directly: `GalaxyGallery.exe "C:\path\photo.jpg"` (or drag files onto the window).
  The arrows then browse that photo's folder.
- For HEIC photos install "HEIF Image Extensions", for RAW thumbnails in full quality "Raw Image Extension"
  (Microsoft Store). Without it, RAW files (e.g. NX300M .SRW) use the JPEG preview stored inside the file.
- Everything Cosmos Gallery stores is in `%LOCALAPPDATA%\GalaxyStudio\Gallery\` (index, thumbnails, settings, and `collections.json` with your favourites and albums).
- Performance test: start with `GalaxyGallery.exe --perf`; it writes one line per second to `perf.jsonl` in that folder.
- When the window is minimized Cosmos Gallery stops drawing and stops making thumbnails (0 % CPU); it picks up again
  when you bring it back.

## What's new in 0.5.0
- **Copies**, on the left: finds photos and videos you have more than once and selects the extra ones for you.
- **RAW and JPEG as one photo**, under Sort: shots the camera saved twice take one place. Off until you turn it on.

## What's new in 0.4.3
- Windows now offers Cosmos Gallery under "Open with" and in Default apps after its first start, without pressing a button in the app first. What opens your files changes only when you choose it.

## What's new in 0.4.2

- Signing out or shutting down while RAW photos are being saved as JPEGs: Windows shows that and waits for you.

## What's new in 0.4.1

- SD cards and USB sticks you put in while Cosmos Gallery is open show up by themselves. New photos on a card appear when you come back to the window.
- **Safely remove** works while Cosmos Gallery is open.
- Changing the filter or the search takes away the selection from photos that are no longer shown, so **Delete** only takes what you see.

## What's new in 0.4.0
- New: develop RAW photos with a look of your own, one or many at a time (see "Develop RAW photos"). Needs Cosmos Photo 0.4.0.

## What's new in 0.2.1 (new icon)
- New One UI 9-style app icon: a pink-red squircle with a white flower, in the colour of Samsung's Gallery app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## What's new in 0.2.2
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.

## What's new in 0.2.4
- **Reopens on the last view**: the same folder or camera, the same filter (Photos, Videos, RAW) and the same scroll position. If you were at the top it stays at the top, so new photos are the first you see. If the SD card or folder is gone, it shows everything. It follows the same switch, *Remember window size and position*.

## What's new in 0.2.5
- The window no longer redraws nonstop while nothing is happening, which saves battery.

## What's new in 0.2.6
- Thumbnails no longer stay grey until you move the mouse when many finish loading at the same moment.

## What's new in 0.2.7
- `GalaxyGallery.exe --scan-all` scans every drive without opening a window. Cosmos Settings uses it for "Index all drives now". If Gallery is open, that window does the scan. It turns on *Scan the whole PC* in Settings → Folders.
- A scan that was interrupted now also reads the photo details it hadn't got to yet.
- Windows shows the version number in the file's properties.

## What's new in 0.2.8
- New names: the suite is now called Cosmos Suite, and Cosmos Video is now called Cosmos Studio. Folders and program files keep their names.
- Newer built-in updater (1.3.1). If the update server asks for an access code, you enter it once in Cosmos Update.

## What's new in 0.2.9
- Ctrl+C copies the selected photos and videos again (before, it did nothing). If you have selected text, for example in Details, it copies that text.
- Shift+Delete now works like Delete: Gallery asks first, then moves the files to the Recycle Bin. It never skips the bin.
- Ctrl+C, Ctrl+X, Ctrl+V and Shift+Delete can also be chosen as your own shortcuts in Settings → More.

## What's new in 0.2.10
Bug fixes only; everything looks and works as before.
- Typing in the search box: Backspace, Delete, the arrow keys, Ctrl+A and Esc work there now.
- A damaged video or RAW file can no longer close the app or use up the memory.
- Photos that another app saves over, and files that were still being copied, get their new thumbnail and size.
- Rotating a photo twice quickly no longer leaves the old picture or thumbnail.
- After a graphics driver update or reset the window comes back by itself.
- Pulling out an SD card or USB stick no longer keeps the scanner busy.
- If deleting stops halfway, the files that are already in the Recycle Bin also disappear from the list.
- Several files dropped on the window open together.
- Settings are saved in one step, so a power cut can't leave half a file. A damaged settings file is kept as `settings.broken.json`.
- Files without a date taken show the right time all year (before, one hour off in the other half of the year). This applies to new and changed files.

## What's new in 0.2.11
- "Open photos or videos…" (Ctrl+O) shows its folders in a list on the left again, with the photos next to it. Before, the folders could stand side by side and push the photos out of the window.

## What's new in 0.2.12
- **Now Bar:** a running video or slideshow shows up in the taskbar's Now Bar with its picture, name and position. Play, pause, previous, next and jumping work from there, also while Gallery is minimized. The media keys work too.
  Previous and next go from video to video. A slideshow that starts while music plays stays out of the Now Bar, so the media keys keep controlling the music.
- **Space** pauses and continues a slideshow. A minimized slideshow goes on.
- **Esc** really stops a slideshow (before, it only left full screen).
- The photo picker no longer downloads online-only OneDrive photos that it took for local ones.

## What's new in 0.2.13
- **Default apps:** Gallery can now also be the default app for .jpe .jfif .heif .avif photos and .webm .3gp .mts .m2ts videos.
  If Gallery is already registered, the new types are added by themselves shortly after the start. Which app opens a file only changes when you choose it in Windows' settings.

## What's new in 0.3.0
- **Favourites:** a heart on photos and videos, the key H, and a Favourites view.
- **Albums:** your own collections from any folder. They only point to the files.
- Favourites and albums are kept in Gallery's own data, so your photo files stay unchanged. They follow a photo that you rename or
  move, as long as it stays in a place Gallery scans. If several identical copies are left, Gallery doesn't guess.
- A deleted favourite is a favourite again when you restore it from the Recycle Bin.
- Menus are narrower: they no longer cover half of the window.

## What's new in 0.3.2

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- Opens faster from the second start on.

## What's new in 0.3.1
- Short camera videos (.m2ts) that had no preview picture in the gallery now show their first picture.
