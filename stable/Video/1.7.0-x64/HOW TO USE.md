# Cosmos Studio 1.7.0

The video editor of the Cosmos Suite, this build is for laptops with an ARM processor (native ARM64; decode and
export run on the graphics chip). Projects are `.galaxyvideo` files (old `.splice` projects still open).

## Install

Put the `GalaxyVideo` folder (with `GalaxyVideo.exe` and `libunwind.dll`) next to the other
Cosmos Suite apps. With Cosmos Update
installed, newer versions arrive by themselves ("Update ready" chip next to Open).

## The screen

- **Top bar:** project name (click to rename), format (`1920×1080` and the **frame rate** menu) and the 16:9 / 9:16 / 1:1
  switch, then Open, Save, Undo / Redo, Settings and **Export**.
- **Library** (left): Media, Effects, Titles, Transitions. Tap **Import media** or drop files from
  Explorer anywhere on the window. Drag anything onto the timeline, or tap it to use it on the selected clip.
- **Viewer** (middle): the preview. The **View** menu above it holds preview quality, *Snap to frame* and
  the guides (centre cross, thirds grid, safe areas); they are remembered. The time on the right is the
  playhead (while you skim the timeline it shows the time under the mouse instead, in white). Double-click
  the picture to play / stop; drag, scale and rotate the selected clip right in it. On an empty start screen
  a **Reopen last project** card brings back the project you had open (it never opens by itself).
- **Inspector / Deliver** (right): settings of the selected clip, and the export page.
- **Timeline** (bottom): its bar has four groups: *Split, Delete, Enable* · *Text, Transition, + Track* ·
  the *Select / Trim / Blade* tools · the *Snap, Linked, Skim, Keyframes* switches, with zoom and **Fit** on the right.
  On a narrow window the buttons show only their icons (hover for the name). The top-left corner shows
  the length of the project.

## Timeline: scroll, step, skim, split

- **Scroll:** mouse wheel = tracks up / down (the track names scroll with them, the time ruler stays on top,
  a slim scrollbar appears on the right when not all tracks fit). **Shift+wheel** = along the time,
  **Ctrl+wheel** or a touchpad pinch = zoom around the mouse. Two fingers on the touchpad move both ways.
  Video tracks stay above, audio tracks below.
- **Step:** ← / → one frame, **Shift+← / →** one second, **↑ / ↓** previous / next edit point (a clip start or
  end on any unlocked track). Hold the key to keep going. The viewer shows the exact frame each time
  (stepping back reuses the last few decoded frames, so it doesn't stutter). The keys do nothing while you
  type in a text box.
- **Skim:** move the mouse over the tracks: a thin white line follows it and the viewer shows that frame.
  The red playhead doesn't move; click to move it there. Move the mouse off the timeline and the viewer
  shows the playhead's frame again. Turn skimming off with **P**, the **Skim** switch in the timeline bar or
  **View → Hover skimming** (above the viewer). *Play audio while skimming* is in the same menu (off by default).
  Skimming pauses while playing.
- **Split:** **S** cuts at the mouse when it is over the tracks (at the white line), otherwise at the playhead.
  It cuts the selected clips that cross that point; with nothing selected (or the selection elsewhere) it cuts
  every clip there on unlocked tracks that are switched on. A video and its audio are always cut together.
  One Ctrl+Z undoes the whole cut. Keyframes and effects carry on in both halves; a transition at the cut
  point goes away, the ones at the outer ends stay. **Ctrl+B** still works too.

## Keyboard shortcuts (change them in Settings → Keyboard shortcuts)

| Keys | What it does |
|---|---|
| Space | Play / stop |
| J / L | Play backwards / forwards (press again = faster) |
| ← / → | One frame back / forward |
| Shift+← / Shift+→ | One second back / forward |
| ↑ / ↓ | Previous / next edit point |
| Home / End | Go to start / end |
| I / O | Mark in / out |
| **S** (or Ctrl+B) | Split at the mouse (over the tracks) or at the playhead |
| **P** | Hover skimming on / off |
| A / T / B | Select / Trim / Blade tool |
| N | Snapping on / off |
| Ctrl+Shift+L | Linked selection on / off |
| D | Enable / disable clip |
| Backspace | Delete (leave the gap) |
| Shift+Backspace or Del | Ripple delete |
| Ctrl+T | Cross dissolve |
| Ctrl+A / Ctrl+Shift+A | Select all / deselect |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy, cut, paste clips at the playhead |
| Alt+V | Paste attributes: choose what the selected clips take over from the copied one |
| M | Marker at the playhead; again: name and colour |
| Shift+Up / Shift+Down | Previous / next marker |
| Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y | Undo / redo |
| K / Shift+K / Alt+K | Add or remove keyframe (stops playback) / next / previous keyframe |
| Shift+Z | Zoom timeline to fit |
| Ctrl+wheel, Ctrl+= / Ctrl+- | Zoom timeline |
| F10 / Shift+F12 | Overwrite newest clip at the playhead / append it at the end |
| Shift+2 / Shift+4 / Shift+8 | Media / Edit / Deliver page |
| Ctrl+I / Ctrl+O / Ctrl+S / Ctrl+Shift+S | Import / open / save / save as |
| Ctrl+, | Settings |
| Ctrl+Shift+P | Performance overlay |

## Export

Export (top right) opens **Deliver**: pick a preset, check name, folder, codec, frame rate and quality, tap **Render**.
**Frame rate** is the project's unless you pick another one, from 23.976 to 120 fps. If clips have fewer pictures than that,
Cosmos Studio offers to turn on Smooth motion for them.
When it's done: **Show** (in Cosmos Files), **Share** (Cosmos Share) and **Email** (Cosmos Mail); the last
two only appear when those apps are installed.

From other apps: `GalaxyVideo.exe --import "C:\path\clip.mp4"` (or just the file) adds it to the Library.
If Cosmos Studio is already open, the file goes into that window (it comes to the front) instead of a
second window opening. Opening a project file still opens its own window.

While a video renders, Cosmos Taskbar's Now Bar shows "Exporting video" with the progress, the time left
and a **Cancel** button. It disappears when the export is done, fails or is cancelled.

## Keyframes

1. Select a clip and put the playhead where a movement should start.
2. In the Inspector, tap **◇** next to a value (Zoom, Position, Rotation, Anchor, Crop, Opacity, Volume or
   an effect setting). It becomes **◀ ◆ ▶**: animation is on, with a keyframe at the playhead.
3. Move the playhead, change the value: a keyframe is made there by itself. Play it back.

- ◀ / ▶ jump between keyframes; a filled ◆ means there is one at the playhead (tap removes it).
- On the timeline, the selected clip shows its keyframes as diamonds (turn on **Keyframes** in the timeline
  bar to see them on every clip). Tap to select, Shift-tap for more, drag to move, Delete removes.
- Right-click or long-press a diamond: Ease in / Ease out / Ease in-out / Linear / Hold, Copy, Paste at
  playhead, Delete.
- K adds / removes a keyframe at the playhead, Shift+K next, Alt+K previous (Settings → Keyboard shortcuts).
- **Animation curves** at the bottom of the Inspector shows the value over time; drag points and ease handles.

## Slow motion and smooth motion

1. Select a clip. In the Inspector under **Speed**, tap 10% to 400%, or drag the number (5% to 800%).
   The clip gets longer or shorter, and the clips after it on its tracks move along.
2. **Smooth motion** draws the missing pictures in between, so slow motion doesn't stutter. It switches on by
   itself (Fast) when you slow a clip down.
   - **Fast**: good for the laptop. **Best**: measures movement more finely, for the final export.
   - On the laptop, playback uses a quicker, rougher version so it stays fluid; a paused picture and the export use your setting.
3. To make a 30 fps clip run at 60 fps: choose **60 fps** in the menu at the top, then turn on Smooth motion for the clip.

Good to know: very fast or tangled movement (spinning wheels, splashing water, things crossing each other) can show small
smears. At a cut inside a clip nothing is blended. The sound follows the speed, so it gets deeper when slowed down.

## Settings (gear, or Ctrl+,)

Keyboard shortcuts (Resolve defaults), Appearance (window material and colours: the "Windows 11 × One UI"
colours now use Samsung Studio's violet), Playback, Storage (caches; "Open cache folder" uses Cosmos Files),
Content packs (GL Transitions) and Updates.

## What's new in 1.3.0
- Export progress in the Now Bar (Cosmos Taskbar), with Cancel.
- One window: files sent from Gallery, Record, Files or Motion land in the open Cosmos Studio.

## What's new in 1.2.0 (polish)

- One UI 9 look with Studio violet as the accent; 26 px cards, pill buttons, the One UI type and spacing scale.
- Viewer header tidied into one **View** menu; only one playhead time on screen (the timeline corner now shows
  the project length).
- Inspector: the duplicate "INSPECTOR" heading is gone; calm empty state; cleaner clip header.
- Timeline bar grouped with equal-height controls, icons instead of letters on the track headers
  (mute / hide / lock).
- Status bar: battery removed (the taskbar shows it); messages fade after 8 seconds; a warning only when
  battery saver pauses background work.
- After export: Show / Share / Email with the other Cosmos apps. `--import` from other apps works.
- Snap and guides are remembered; frame rates like 29.97 show correctly.
- Faster: the Inspector no longer copies the whole project every frame during playback, the transitions
  list is shared instead of copied every frame, settings are read once at start.

## Performance test

`GalaxyVideo.exe --perf` (or `GALAXY_PERF=1`) writes one line per second to
`%LOCALAPPDATA%\GalaxyStudio\Video\perf.jsonl` (start time, frame times, RAM, CPU).
`--perf --perf-anim --perf-play "<project>"` animates six values on every clip and loops playback.

## What's new in 1.3.1 (new icon)
- New One UI 9-style app icon: a violet squircle with a white play button in a frame, in the colour of Samsung's Studio / Video Editor app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- The window and taskbar button now show the app icon (before it was the generic Windows icon).
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## What's new in 1.3.2
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.

## What's new in 1.3.3
- Library tabs fixed: Media, Effects, Titles and Transitions sit side by side again as one full-width control (they were stacked on top of each other).

## What's new in 1.4.0
- **Scroll the timeline:** the wheel scrolls the tracks up and down (Shift+wheel along the time, Ctrl+wheel zooms), with a slim scrollbar; the track names scroll along, the ruler stays.
- **Frame-step with the arrow keys:** ← → one frame, Shift one second, ↑ ↓ edit points, exact frames without the stutter when stepping back.
- **Hover skimming:** the viewer shows the frame under the mouse; the playhead stays put. P turns it off; optional audio.
- **Split with S** at the mouse (or the playhead), cutting the selected clips or everything there; video and audio together, one undo step. Ctrl+B still works.
- **Library tabs fixed** (Media, Effects, Titles, Transitions side by side).
- **Reopens the way you left it:** window size and place, maximized, panel layout and sizes, timeline zoom and scroll, and a *Reopen last project* card. Settings → Appearance → *Remember window size and position*.

## What's new in 1.4.2
- **Uses far less power when you're not doing anything:** the window kept redrawing nonstop while idle. Now it rests.
- **Exports never overwrite your files:** if the name is taken, also by a clip you imported, the new video gets "(2)" added. Only the video you just exported is replaced when you render it again.
- Editing while an export runs no longer changes the exported video. Opening another project waits until it's done.
- Cancelled and failed exports clean up their unfinished file.
- Projects are saved safely: a crash or a full disk can't leave half a project file.
- A clip whose sound can't be read no longer keeps the app busy forever.

## What's new in 1.4.3
- **Asks before you lose work:** closing Cosmos Studio or opening another project with unsaved changes asks *Save*, *Don't save* or *Cancel*. Enter saves, Esc goes back. Nothing is asked when everything is saved.
- Closing during an export removes the unfinished video file.

## What's new in 1.4.4
- **New name:** Cosmos Video is now called **Cosmos Studio** (and all the Cosmos apps together are the Cosmos Suite). The folder, `GalaxyVideo.exe`, your settings and your projects stay as they are.
- New built-in updater. "Check now" also works on PCs that aren't set up for the private connection.

## What's new in 1.5.1
- **Slow motion and fast motion:** a speed for every clip, 5% to 800%.
- **Smooth motion (frame interpolation):** new in-between pictures, made on the graphics chip, in the viewer and in the export.
- **Frame rate menu** at the top: 23.976 to 60 fps. Clips and keyframes stay where they are.

## What's new in 1.5.2
- **Frame rate of the export:** choose it under Export, 23.976 to 120 fps, without changing the project.
- Starts faster from the second start on.
- Fixed: the app could freeze when a video or the sound device stopped answering, for example after standby.
- Windows shows the version number in the file's properties.

## What's new in 1.5.3
- Fixed: after closing the window, the app could stay open until you moved the mouse.

## What's new in 1.5.4
- **Exported videos show every picture in the right order.** With the graphics chip's encoder, pictures could end up in earlier frames, and short moments could be missing. If a video you exported earlier jerks, export it again.
- **Sound and pictures match.** In many MP4 files the pictures came about two frames late, and in videos trimmed without re-encoding (phones and quick cutters do that) the sound could be off by any amount.
- Selecting an animated clip no longer adds keyframes by itself while the playhead moves, and a zoom above 500% stays as you set it.
- H.265 videos no longer get thin black lines at the top and bottom, and MKV files no longer come in with half their frame rate.
- Export waits until everything on the timeline is imported, instead of leaving black or silent parts.
- Locked tracks can't be overwritten by accident.
- Fixed two crashes: trimming a clip that is one frame long, and a very narrow timeline panel.
- Damaged project files are repaired when they're opened, and opening another project stops the work for the old one.
- The colours and window material you choose in other Cosmos apps are no longer undone by Cosmos Studio.

## What's new in 1.5.5
- **Starts faster,** because graphics, fonts and video decoding get ready at the same time.
- **Sharper preview while playing:** on PCs with enough memory and fast cores, *View: Auto* now plays in full resolution. It drops to half by itself when the PC can't keep up.
- Large films get their optimized copy in 1080p instead of 540p on such PCs. The copy is made again the first time you open an older project.
- **The PC no longer goes to sleep during an export,** and the screen stays on while a video plays.
- Export no longer waits for the screen, and big exports with several clips and effects use less memory.

## What's new in 1.5.6
- Pictures with see-through parts (PNG titles, frames) that fill the whole video no longer turn everything below them black.
- Sound from MP3 files starts on time; it was about 37 ms late.
- Projects with uneven keyframe times open again, and if a project can't be opened, the app says what is wrong with it.
- After an export the app tells you when an older video with the same name is still there, and when the graphics chip left out pictures.
- Exports smaller than 4K may use more of the graphics chip at once.

## What's new in 1.7.0

- **Files that were moved or renamed** can be found again: click the file marked *Can't open* in the Library and show where it is now. Other missing files in the same folder come back with it, and all clips keep their cuts and effects.
- A project that was moved together with its videos finds them by itself when they are in the project's folder.
- Render asks first when a file on the timeline can't be opened. Before, those clips were simply black or silent in the finished video.
- What Cosmos Studio answers to **Render** is scrolled into view.

## What's new in 1.6.4

- Closing the window during an export asks first, also when the project is saved. Before, the export was thrown away without a word.

## What's new in 1.6.3

- Signing out or shutting down saves the project's safety copy first. While a video is being exported, Windows shows that and waits for you.

## What's new in 1.6.2

- A transition that was only half saved is made again. Before, it could stay broken.
- *Show in Explorer* works for folders with spaces in their names.
- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.

## What's new in 1.6.1

- H.264 and H.265 exports are faster: the app reads the next pictures of your videos while it draws and encodes the ones before.
- Small clips cost much less work, with or without effects, in the viewer and in exports.

## What's new in 1.6.0
- **Unsaved changes survive a crash.** About a minute after you change something, Cosmos Studio keeps a copy next to its own settings. If the app or the PC stops before you saved, the next start offers to restore it. Your project file is only ever written when you save.
- **Older copies:** Settings, Storage lists earlier versions of the open project (up to 30 days) and projects you never saved.
- If the graphics driver is reset, Cosmos Studio starts again by itself with your changes, instead of showing an empty window.
- **Copy and paste clips** with Ctrl+C, Ctrl+X and Ctrl+V. Linked sound comes along.
- **Paste attributes** (Alt+V): give the selected clips the effects and colour, position and zoom, crop, opacity or volume of the copied clip, with its keyframes. You choose which.
- **Markers** (M) with a name and one of eight colours. Clips snap to them, and Shift+Up and Shift+Down jump between them.
- Right-click (or press and hold) a clip or the empty timeline for a menu.
- MKV videos show every picture at the right moment; some could come one picture late.
- H.264 and H.265 exports no longer leave out pictures after black passages.
