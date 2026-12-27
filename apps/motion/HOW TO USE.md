# Cosmos Motion: how to use it

Cosmos Motion is the motion graphics app in Cosmos Suite. It works like a simpler, faster After Effects, made for touchscreen laptops. You can animate titles, shapes, photos and videos, add GPU effects, and render to MP4 or PNG. A finished render opens straight in Cosmos Studio.

## Install

1. Copy the `GalaxyMotion` folder (it holds `GalaxyMotion.exe` and `libunwind.dll`) to
   the folder with your other Cosmos apps, for example `C:\Cosmos Suite\GalaxyMotion\`.
   The other apps are in folders next to it, for example `C:\Cosmos Suite\GalaxyVideo\`. That is how the apps find each other.
2. Double-click `GalaxyMotion.exe`.
3. Optional: go to Settings (gear, top right) → **About** → **Set as default app**. Windows Settings opens. Pick Cosmos Motion there, because Windows 11 asks you to confirm defaults yourself.

## The screen

| Area | What it's for |
|---|---|
| **Top bar** | **More** (New / Open / Save, Import, Render queue, Settings, About), the composition name (tap it to change size, fps, length and background) and the tool switcher **Select · Hand · Anchor · Shape · Pen mask · Text**. On the right: **RAM preview**, **Render** (renders to MP4 and opens it in Cosmos Studio), undo/redo and settings. |
| **Effect controls** (left) | Settings of the selected layer: text and font, shape type. **More layer options** holds blend mode, track matte, parent and transition. Below that, its effects as cards with big sliders. |
| **Composition** (middle) | The picture. The zoom pill (e.g. **Fit · 24 %**) has Fit, 25–200 % and the preview resolution (Auto, Full, Half, Quarter); the **⋯** button next to it has transparency grid, guides, motion paths and render region. Drag a layer to move it. Use the corner squares to scale and the round knob above a layer to rotate. Pinch or scroll to zoom, and use the Hand tool, middle mouse or Space+drag to pan. |
| **Effects & presets / Project** (right) | Effects, one-tap animation presets and GL transitions. In **Project** you import photos, videos and sound and manage compositions. |
| **Timeline** (bottom) | Layers, keyframes and the graph editor. The **Render queue** opens from **More** (or Ctrl+M) as a tab next to it. |

Each panel can be dragged to another spot by its tab; panels can't be closed by accident. The status bar at the bottom only appears when there is something to say (RAM preview memory, render progress, battery saver, messages).

**Time readout** (top left of the Timeline): shows the timecode. Click it to switch to frame numbers, drag it left/right to step through frames; hover to see the other one.

## Tutorial: a title that flies in with easy ease and a glow (about 5 minutes)

1. **Background.** In the Timeline, tap **+ Layer → Solid…**. Pick a dark blue and tap **OK**.
2. **Title.** In the top bar, tap **Text**, then tap the middle of the picture. Type `GALAXY` and tap **Done**.
   In Effect controls you can change the font (with a search box), bold/italic and alignment. To change the size, open the layer in the timeline (▸) → **Text → Font Size**.
3. **End position.** Go to 1 second: drag in the ruler above the layers, or drag the time readout until it shows `0:00:01:00`.
4. With the title selected, press **P**. That shows only its Position. Tap the **stopwatch** next to Position. A yellow diamond (keyframe) now marks the spot where the title stops.
5. **Start position.** Press **Home** to go to frame 0. Drag the title off the left edge of the picture. A second keyframe is made for you. A dotted **motion path** shows the route. You can drag its squares, and drag the round handles to curve it.
6. **Easy ease.** Drag a box around both diamonds in the timeline. Press **F9**, or tap **Easy ease** in the timeline header. The diamonds turn into circles, so the title now speeds up and slows down smoothly.
7. **Watch it.** Press **Space** to play. **RAM preview** (or **0**) first renders the work area into memory and then plays it in real time. A green line in the ruler shows the frames that are ready.
8. **Glow.** Go to **Effects & presets → Light & Shadow → Glow** and tap it (or drag it onto the layer in the timeline). In Effect controls, set **Radius** about 40 and **Intensity** about 1.5.
   To make it pulse, go to 1 s, tap the stopwatch next to **Intensity** and set it to 3. Then go to 2 s and set it to 1.
9. **Make it snappier (optional).** In the timeline, tap the name **Position**, then turn on **Graph editor** and pick **Speed**. Drag the round handles up or down and left or right to change how hard it brakes.
10. **Render.** Tap **Render**. The work area renders to an MP4 in your Videos folder, using the Snapdragon's hardware encoder, and opens in Cosmos Studio.
    For other formats, open **More → Render queue**, then **Add current composition** → choose a format → **Render**.
11. **Save.** Press **Ctrl+S**. The project is saved as a `.galaxymotion` file.

## What else you can do

- **Presets.** Effects & presets → *Animation presets*: Fade in/out, Fly in, Pop in, Spin in, Drop and bounce, Typewriter and Cascade (text), Shake, Glow pulse. Each one adds keyframes at the playhead.
- **Shapes.** Use the Shape tool (**Q**; press Q again to change the shape) and drag in the picture to draw a rectangle, ellipse, polygon or star. Fill, stroke, roundness and trim paths can all be animated. Trim End 0→100 % gives a "draw-on" line.
- **Masks.** Select a layer. With the Shape tool, turn on **Draws mask** and drag a rectangle or ellipse. Or use **Pen mask** (**G**): tap points, drag while tapping to curve, and tap the first point to close.
  In the timeline you can set mask mode, invert, feather, opacity and expansion. You can drag mask points in the picture.
- **Track matte.** Put a text or shape layer directly above a video or photo layer. On the lower layer, open **More layer options** and set **Track matte → Alpha matte** (or Luma). The upper layer becomes a stencil and is hidden.
- **Parenting.** In Effect controls → **More layer options**, set **Parent** to another layer, for example a Null object. The child then moves, scales and rotates with it, and stays in place when you link it.
- **Pre-compose.** Select layers → **Ctrl+Shift+C**. They move into their own composition, used as one layer. Double-click it in the picture to open it. Use the **←** button in the top bar to go back.
- **Adjustment layer.** Its effects change everything below it.
- **Motion blur.** Tap **M** next to a layer in the timeline. Moving layers then blur like in a camera; nothing changes for layers that stand still. **Motion blur** in the timeline header switches it on or off for the whole composition, and the **Shutter angle** is in the composition settings (Ctrl+K): 180° is the usual film look, 360° blurs twice as far. The preview uses fewer steps than the render, which is always smooth.
- **Transitions.** In Effect controls → **More layer options** → **Transition in**, choose one of the GL transitions. It plays from the layers below into this layer at its start.
- **Character animator (text).** In Effect controls, tap **Add character animator**. Animate **Range Start** while the Char offsets are set. The Typewriter and Cascade presets do this for you.
- **Footage.** Project → **Import** opens the Cosmos photo/video picker. It has a **Use Windows dialog…** button if you need the normal one. Tap **+** on a file to put it at the playhead. You can also drop files onto the window.
  Videos use the hardware decoder. Large photos (NX300M) are fitted to the composition.
- **Speed tricks.** Zoom pill → **Preview resolution: Half/Quarter**. Use **⋯ → Render only a region** to render just part of the picture. On battery saver, or below 20 % battery, the preview drops to half resolution by itself.

## Shortcuts (After Effects style; change them in Settings → Shortcuts)

| Keys | Action |
|---|---|
| V / H / Y / Q / G / Ctrl+T | Select, Hand, Pan Behind (anchor), Shape, Pen, Text |
| Space / 0 | Play / RAM preview |
| PageUp / PageDown (Ctrl+←/→) | Previous / next frame; with Shift, 10 frames |
| Home / End, J / K | Start / end, previous / next keyframe |
| B / N | Work area start / end at the playhead |
| P S R T A | Show Position / Scale / Rotation / Opacity / Anchor |
| U / M / E | Show animated properties / masks / effects |
| F9, Shift+F9, Ctrl+Shift+F9 | Easy ease, ease in, ease out |
| Ctrl+Alt+H / Ctrl+Alt+L | Hold / linear keyframes |
| Ctrl+D / Ctrl+Shift+D | Duplicate / split layer at the playhead |
| Alt+[ / Alt+] | Trim layer start / end to the playhead |
| [ / ] | Move layer so it starts / ends at the playhead |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy / cut / paste keyframes (or layers) at the playhead |
| Ctrl+Shift+C | Pre-compose |
| Ctrl+Y, Ctrl+Alt+Y, Ctrl+Alt+Shift+Y | New solid, adjustment layer, null |
| Arrows (Shift = 10 px) | Nudge the selected layers |
| Ctrl+N / Ctrl+K / Ctrl+M | New composition / composition settings / add to render queue |
| Ctrl+J, Ctrl+Shift+J, Ctrl+Alt+Shift+J | Full / half / quarter resolution |
| Shift+F3 | Graph editor |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| Ctrl+S / Ctrl+O / Ctrl+I | Save / open / import |

## Working with the other Cosmos apps

These buttons appear only when the other app is installed next to Cosmos Motion:

- Finished render → **Open in Cosmos Studio**, **Share** (Cosmos Share), **Email** (Cosmos Mail), **Show in Cosmos Files**.
- Footage layer → **Edit in Cosmos Photo**, **Edit in Cosmos Studio**, **View in Cosmos Gallery**.
- The look (Solid / Mica / Acrylic and the colour palette) is shared by every Cosmos app. Change it in one app and the others follow.

## Saving and updates

- **Safety copies.** While there are unsaved changes, Cosmos Motion keeps a copy once a minute, apart from your own file. After a crash or a power cut it offers to restore it at the next start. Older copies are under **More → Safety copies**. Your own file changes only when you save. Switch it off in Settings → **Preview**.
- The title bar shows **•** when the project has unsaved changes. Closing the window, **New project** or **Open project** first asks *Save changes?* (Save / Don't save / Cancel); closing while a render runs asks before stopping it.
- Cosmos Motion 0.2.0 and newer update themselves from the Cosmos update server. When an update is downloaded, the top bar shows *Update ready – Restart to update*; it asks to save first, then reopens the saved project. Settings → **About** has the Updates card (Check now, automatic, channel, roll back, server settings). Keep `..\GalaxyUpdate\GalaxyUpdate.exe` installed.
- Settings → **About** also shows the graphics chip and whether videos use the hardware decoder.

## Good to know

- PNG sequences have no sound; render an MP4 for that. Sound files: **Sound** in the Project panel, **More → Import sound**, or drop them onto the window (.mp3, .wav, .m4a, .aac, .flac, .wma, .ogg, .opus).
- The sound of a video is unpacked once, to `%LOCALAPPDATA%\GalaxyStudio\Motion\sound` (about 700 MB per hour of film). What isn't used for a month is deleted.
- "Alpha" output is a PNG sequence with transparency, because ProRes doesn't exist on Windows on ARM.
- Settings → **Preview** sets how much memory RAM preview may use (default 1 GB). At full 1080p a frame takes about 8 MB; at half resolution, about 2 MB.
- Performance log: start with `GalaxyMotion.exe --perf`. One line per second goes to `%LOCALAPPDATA%\GalaxyStudio\Motion\perf.jsonl`.

## What's new in 0.5.0

- **Music and other sound files.** Add them with **Sound** in the Project panel or drop them onto the window. They are layers like the others: move and trim them on the timeline and animate the **Volume**. They are heard during playback and are in the MP4. An older version of Cosmos Motion opens such a project without the sound.
- **Files that were moved or renamed** can be found again: click them in the Project panel and show where they are now. Others in the same folder come back with them. A project that was moved together with its files finds them by itself.
- A render stops with a message when one of its files can't be opened. Before, the layer was simply missing in the video.

## What's new in 0.4.0

- **Sound.** Videos on the timeline are heard during playback and RAM preview, and an MP4 render has their sound. Each video layer has a speaker button and a **Volume** you can animate. Like in After Effects, a hidden layer is still heard until you switch its speaker off.
- Signing out or shutting down saves the safety copy first. While something renders, Windows shows that and waits for you.

## What's new in 0.3.1

- Transitions you downloaded in Cosmos Studio appear here again.
- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- The window for adding media shows folder lists correctly.
- Videos with a changing frame rate: a picture stays on until the next one begins, and some MKV files get the right frame rate.

## What's new in 0.3.0
- **Starts faster.** The shaders are prepared once and kept, and the parts of the app get ready at the same time instead of one after another.
- **Safety copies.** Unsaved work is kept once a minute and offered again after a crash. See *Saving and updates*.
- **Motion blur** for each layer, with a shutter angle. See *What else you can do*.
- Videos from phones, OBS and other programs that store pictures in a different order start exactly where they should. Before, they could be a few pictures late. Trimmed videos start at the trim.
- Videos in MKV files that report half their frame rate show all their pictures, and videos with a changing frame rate (phones) keep their own timing.
- Sliders no longer change a value just by being shown.

## What's new in 0.2.1 (new icon)
- New One UI 9-style app icon: a indigo squircle with a white keyframe on a motion path, in the colour of Samsung's Video Editor app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- The window and taskbar button now show the app icon (before it was the generic Windows icon).
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## What's new in 0.2.2
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.

## What's new in 0.2.8 (bug fixes)
- **MP4 renders had pictures in the wrong order.** This affected every version before, on PCs that encode with the graphics chip. Please render important videos again. Small videos (below HD) now also keep their exact colours.
- Errors no longer leave broken files behind, and damaged footage can't make a render hang.
- HEVC videos no longer show a thin strip at the bottom that isn't part of the picture.
- Video layers that start between two frames no longer repeat a frame now and then. A very quick drag no longer loses its last bit.
- After a graphics driver update or crash the window comes back by itself instead of staying blank.
- Undo right after making a composition can no longer crash the app. Saving no longer clears Redo and isn't an undo step.
- Impossible numbers typed into a field are ignored. Before, they were saved and the project couldn't be opened again. Damaged projects open more safely.
- More than six videos in one picture, and one composition used twice, play smoothly instead of reloading all the time.
- The photo picker lists its folders below each other again, so the pictures are in view.
- Import takes every picture type that the photo picker shows. Pictures that are only in OneDrive are no longer downloaded for their thumbnail.
- Cancelling "Save changes?" really cancels: the dropped project isn't opened later on.
- Clicking in a menu or window above the timeline no longer selects keyframes below it.
- Opening a project no longer changes the size of clips whose anchor sits in the top left corner.
- "Show in folder" works for folders with spaces, files with unusual names no longer stop the app from starting, and the app closes at once.

## What's new in 0.2.7 (bug fixes)
- Ctrl+C, Ctrl+X and Ctrl+V work for layers and keyframes. Before, only text fields reacted to them. Shift+Delete deletes, like Delete.
- Copying a layer also copies its track matte.
- A composition can't be pasted into itself, and copied layers are forgotten when you open another project.

## What's new in 0.2.6
- New names: the suite is now called Cosmos Suite, and Cosmos Video is now called Cosmos Studio. Folders and file names stay the same.
- Checking for updates now also works on PCs that were not set up for it. If the server wants an access code, enter it once in Cosmos Update.

## What's new in 0.2.5 (bug fixes)
- Update messages, such as "Update ready" and the result of **Check now**, appear on their own again, without moving the mouse first. (0.2.4 only.)
- Videos you no longer use are closed again while the app sits idle.
- The photo picker no longer keeps retrying files that have no thumbnail.

## What's new in 0.2.4 (bug fixes)
- An idle window no longer redraws nonstop: less CPU, battery and heat.
- A render never replaces an existing file: if the name is taken, the new one is called "Name (2)". **Stop** removes only its own unfinished video.
- Clearing or removing queue items during a render no longer crashes the app.
- You can keep editing during a render: it uses the project as it was when the render started.
- Dropping or importing a project file asks to save your current project first, and so does New or Open while a render runs.
- Saving can't leave a half-written project behind.
- Duplicating or splitting a layer with a track matte keeps the matte on both. The second half of a split no longer replays the transition.
- Videos whose sound is longer than the picture hold the last frame.
- Changing the look keeps the other Cosmos apps' entries in the shared settings.
