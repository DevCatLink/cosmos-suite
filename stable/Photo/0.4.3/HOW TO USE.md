# Cosmos Photo — how to use it

Cosmos Photo is the photo editor of Cosmos Suite. It is made for the Galaxy Book S and for photos
from the Samsung NX300M (raw `.SRW` files and JPEGs), but it also opens DNG, PNG, TIFF and HEIC.
Your original photo is never changed: every edit is stored in a small file next to the photo
(`SAM_0412.SRW.galaxyphoto.json`). Open the photo again and everything is back, layers included.

## Install

1. Copy the whole `GalaxyPhoto` folder to `C:\Cosmos Suite\GalaxyPhoto\`
   (next to the other Cosmos Suite apps, so "Show in Gallery" and "Send to…" can find them).
2. Double-click `GalaxyPhoto.exe`. Keep `libunwind.dll` in the same folder.
3. Optional: **Settings (gear, top right) → About → Set as default app**. Windows Settings opens;
   choose Cosmos Photo for `.srw`, `.dng`, `.jpg`, `.png`, `.tif`. From then on a double-click opens the photo here.

## The screen

Before a photo is open you only see one card in the middle: **Open photos** (or drop photos on the window).
Everything else appears once a photo is open:

- **Top bar**: the big title shows what you're doing (Develop, Adjust, Crop, Retouch, Mask, Select).
  *Open* (more photos), *Before / after*, *Presets*, Undo / Redo, the camera info (camera · focal length ·
  f-number · shutter · ISO), Settings and the pink **Export** button. When an update has been downloaded,
  an *Update ready – Restart to update* chip appears there too.
- **Left column**: the tools as icons (hover or long-press for the name and key):
  move/hand (V) · crop (C) · brush (B) · eraser (E) · clone (S) · heal (J) · selection (M) ·
  gradient mask (G) · text (T) · white-balance picker (W) · zoom (Z).
- **Middle**: your photo. The pill at the bottom: *Fit*, *100%*, the zoom level, *Show in Gallery* and
  *Send to…* (only apps that are installed are listed). The pill at the top shows the options of the current tool.
- **Right**: *Histogram* (tap *Clipping* to see blown highlights in red and black shadows in blue on the photo),
  the *Develop / History* card, and *Layers*.
- **Bottom**: the filmstrip (when you opened several photos) and the status bar (photo size, raw or sRGB,
  "Opening…", export progress with *Cancel*). The battery is shown by the taskbar, not here.

## Open photos

- Tap **Open photos** in the middle card, or **Open** in the top bar once a photo is open (Ctrl+O). The Cosmos Suite picker shows your photos like the gallery; tap one or several and
  press *Open*. *Use Windows dialog…* gives you the normal Windows file window.
- Or drag photos from Explorer onto the window, or right-click a photo → Open with → Cosmos Photo.
- With several photos open, the filmstrip appears at the bottom; tap a thumbnail to switch
  (Ctrl+← / Ctrl+→ also work). Your edits are saved automatically when you switch.

## Develop (the main adjustments)

The *Develop* card has sections; tap a title to open or close it.

- **Light**: Exposure, Contrast, Highlights, Shadows, Whites, Blacks. *Auto* sets a good starting point.
- **Colour**: White balance (in Kelvin for raw files) and Tint, Vibrance, Saturation.
  Faster: tap the eyedropper next to the *Colour* title (or press **W**) and tap something that should be white or grey.
- **Colour mixer (HSL)**: pick a colour dot (red … magenta), then shift its hue, saturation and brightness.
  Example: darken the blue sky with *Blue luminance*.
- **Tone curve**: choose RGB, Red, Green or Blue. Tap the curve to add a point, drag to move it,
  double-tap a point to remove it.
- **Detail**: Clarity (local contrast), Sharpening (amount, radius, masking) and Noise reduction
  (brightness noise and colour noise). Look at 100 % (Ctrl+1) to judge these.
- **Effects**: Vignette (darker or lighter corners) and film Grain.
- **Lens corrections**: *Automatic* reads which Samsung NX lens took the photo and corrects its distortion
  (profiles for the 16-50 mm and 20-50 mm kit lenses and more are built in). You can also pick a lens by hand
  and use the Distortion, Vignetting and Colour fringing sliders.

Slider tricks: double-tap a slider to reset it, tap the number to type a value, hold Shift while dragging
for fine steps. Sliders snap to zero when you pass it.

**Before / after** (or the `\` key) splits the photo: left is the original, right is your edit.
Drag the white circle to move the line.

**Presets** (top bar): *Natural*, *Vivid*, *B&W* and *Film* are built in. Type a name under
"Save the current look" to keep your own. The same menu has *Copy settings* / *Paste settings*
(Ctrl+Shift+C / Ctrl+Shift+V) to give another photo the same look, and *Reset develop*.

## Crop and straighten (C)

- Drag the corners or edges of the frame to crop. Drag inside the frame to move it.
- Drag **outside** the frame to rotate the photo, or use the *Straighten* slider at the top.
- The top pill also has the aspect ratio (Free, Original, 1:1, 3:2, 4:3, 16:9, …), *Rotate left/right*,
  *Flip* and *Reset*. Tap **Done** when finished. The thirds grid helps with composition.

## Retouch: clone (S) and heal (J)

- **Heal (J)**: just paint over a spot, a sensor dust speck or a small distraction. It borrows texture
  from next to the brush and matches the colour and brightness around it.
- **Clone (S)**: first choose where to copy from: Alt+click there, or tap *Set source* in the top pill and
  then tap the spot. Then paint where it should be covered. The source follows your brush.
- Brush size, hardness and flow are in the top pill. `[` and `]` make the brush smaller or bigger.

## Layers (like Affinity Photo, simpler)

Tap **Add** in the Layers card:

- **Adjustment layer**: the Light, Colour, HSL and Curve controls as an extra layer on top. While it is
  selected, the Develop card edits that layer (it says "Editing layer …"). Tap *Back to the photo* or the
  photo row at the bottom of the list to edit the photo again.
- **Brush adjustment**: an adjustment that starts hidden. Paint with the **Brush (B)** where it should apply,
  use the **Eraser (E)** to take it away. Example: brighten only a face.
- **Linear gradient** and **Radial gradient**: an adjustment that fades out softly. See *Gradient masks* below.
- **Text**: see *Text* below.
- **Pixel layer**: paint with colour (pick it in the top pill). The Eraser removes paint.
- **Place image…**: put another picture on top (a logo, a texture). With the **Move tool (V)** drag it into
  place, pull a corner to change its size and the red handle to turn it (Shift: steps of 15°). The top pill
  has Size and Rotate as well.

For the selected layer: Opacity slider, blend mode (Normal, Multiply, Screen, Overlay, Soft Light, …),
up/down, duplicate and delete. Double-tap a layer name to rename it. The eye shows or hides it.

**Masks**: the grey square next to a layer is its mask. Tap it, then paint with Brush (show) or
Eraser (hide). Buttons: *Mask* on/off, *View* (shows the mask in red), *Show all*, *Hide all*, *Invert*,
*Remove*. Layers without a mask have *Add mask*.

**Gradient masks (G)**: change only the sky, a face or the edges of a photo.
1. Choose *Linear* or *Radial* in the top pill and drag on the photo. Linear: from where the change should be
   full to where it should end. Radial: from the centre outwards. Shift keeps it straight or round.
2. Move the sliders in the *Adjustment* card, for example Exposure down for a darker sky. Until you change
   something, the area that stays as it is is shown in red.
3. Adjust it any time: drag the ends or the middle, or the ellipse's edge; the grey handle turns it. *Feather*
   sets how soft an ellipse is, *Invert* swaps inside and outside, *Subtract* takes the area away from the
   mask, the bin (or Delete) removes the gradient.

Another drag adds a second gradient to the same mask; *New adjustment* starts a separate one. Tap a small dot
to edit another gradient of the layer, or an ellipse that came from a selection. Gradients also work on the
masks of text, pixel layers and placed images, for example to fade a logo out.

**Text (T)**: tap the photo and type. The card on the right has the font (any installed one), bold, italic,
alignment, colour, size, letter spacing and rotation. Drag the text to move it, pull a corner to change its
size, use the red handle to turn it. Tap a text later to change it. The bin in the Layers card removes it.

**Selections (M)**: drag a rectangle or ellipse (choose in the top pill; *Feather* softens the edge,
Shift makes it square/round). With a selection:
- a new Adjustment layer only affects the selection,
- brush strokes stay inside it,
- *Fill* paints it with the brush colour on a pixel layer, Delete clears it on a pixel layer or mask,
- *Invert* (Ctrl+Shift+I) and *Deselect* (Ctrl+D).

## History and undo

Ctrl+Z undoes, Ctrl+Shift+Z (or Ctrl+Y) redoes. The *History* tab lists every step; tap one to go back to it.
A slider drag or a brush stroke counts as one step.

## Export

Tap **Export** (Ctrl+Shift+E):
- Format: **JPEG** (with quality), **PNG**, or **TIFF 16-bit** (best for printing or further editing).
- Size: Full size, 4K, 2560, Full HD, Web 1600 or Instagram 1080 (longest side).
- Save to: next to the photo, or a folder you choose. The file name gets the ending you type (default `-edit`);
  nothing is ever overwritten.
- **Batch** (when several photos are open): tick the round boxes on filmstrip thumbnails, then *Export N ticked*.
  Each photo uses its own edits, or tick "Give the ticked photos this photo's edits".
- Progress shows in the window and the status bar; *Cancel* stops it.
- Closing the window during an export asks: *Close when finished*, *Close now* or *Stay*.
- Exports keep the original's date, camera, lens and exposure. Location, serial numbers and names are left out.

## Sharing with the other Cosmos Suite apps

In the bottom pill: **Show in Gallery** opens the photo in Cosmos Gallery. **Send to…** offers
Show in Files, Use in a video (Cosmos Studio), Share (Quick Share), Email it, and Search this image (Cosmos Select).
Edited or raw photos are first saved as a JPEG next to the original, and that JPEG is what gets sent.

## Settings (gear icon, Ctrl+,)

- **Appearance**: Solid, Mica or Acrylic window, and the colour theme. "Windows 11 × One UI" is the One UI 9
  dark look with Cosmos Photo's own pink (the Samsung Gallery colour). Shared by all Cosmos Suite apps.
- **Shortcuts**: every shortcut can be changed: tap it and press the new keys.
- **Performance**: preview quality (Full, Balanced, Fast), lower resolution while dragging, and the performance
  read-out (Ctrl+Shift+P). On battery below 20 % or with battery saver on, the preview automatically uses 75 %
  (the status bar then says "Lighter preview to save battery").
- **About**: **Updates** (Check now, Restart to update, automatic updates, channel, roll back, server settings;
  shared with every Cosmos app), **Set as default app** for raw and photo files, version and credits.

## Updates

Cosmos Photo 0.2.0 and newer update themselves over the internet (see Cosmos Update's HOW TO USE).
Cosmos Taskbar downloads updates in the background; when one is ready the top bar shows
*Update ready – Restart to update*. Tapping it saves your edits, closes Cosmos Photo, installs the update and
reopens the same photo. It never restarts during an export. Keep `..\GalaxyUpdate\GalaxyUpdate.exe` installed.

## Touch and pen

- Pinch with two fingers to zoom, drag with two fingers to move around.
- With the Move tool (V) one finger moves the photo; Space + drag does the same with mouse/touchpad.
- A pen's pressure changes the brush size (or its strength: toggle *Pressure* in the top pill).

## Keyboard shortcuts (defaults)

| Action | Keys |
|---|---|
| Move · Crop · Brush · Eraser | V · C · B · E |
| Clone · Heal · Select · White balance · Zoom | S · J · M · W · Z |
| Gradient mask · Text | G · T |
| Brush smaller / bigger | [ / ] |
| Undo / Redo | Ctrl+Z / Ctrl+Shift+Z |
| Fit / 100 % / zoom in / out | Ctrl+0 / Ctrl+1 / Ctrl+= / Ctrl+- |
| Pan | Space + drag |
| Before / after · Clipping | \ · Shift+C |
| Deselect · Invert selection · Clear selection | Ctrl+D · Ctrl+Shift+I · Delete |
| Copy / paste develop settings · Reset develop | Ctrl+Shift+C / Ctrl+Shift+V · Ctrl+Shift+R |
| New adjustment layer · New pixel layer | Ctrl+Shift+A · Ctrl+Shift+N |
| Open · Save edits now · Export · Settings | Ctrl+O · Ctrl+S · Ctrl+Shift+E · Ctrl+, |
| Previous / next photo | Ctrl+← / Ctrl+→ |

## If something goes wrong

- *"Showing the camera's embedded JPEG preview"*: the raw data couldn't be read; you are editing the small
  JPEG the camera stored inside the raw file. Install Microsoft's free "Raw Image Extension" as an extra fallback.
- HEIC photos need Microsoft's free "HEIF Image Extensions".
- Performance log for testing: start `GalaxyPhoto.exe --perf`; one line per second is written to
  `%LOCALAPPDATA%\GalaxyStudio\Photo\perf.jsonl`.

## What's new in 0.4.3
- Closing the window while photos are exported asks first. *Close when finished* lets the export end and then closes; if something went wrong, the window stays so you can read it.
- If your edits couldn't be written, for example because the card is full or was taken out, closing says so instead of losing them.

## What's new in 0.4.2
- Windows now offers Cosmos Photo under "Open with" and in Default apps after its first start, without pressing a button in the app first. What opens your files changes only when you choose it.

## What's new in 0.4.1

- Signing out or shutting down with unsaved changes, or while a photo is being exported: Windows shows that and waits for you.

## What's new in 0.4.0
- Cosmos Gallery can develop RAW photos with your presets, using Cosmos Photo in the background. Looks saved there are in the *Presets* menu here.
- Presets can be warmer or cooler than the photo's own white balance (set it in Cosmos Gallery).
- A damaged RAW file is now called that instead of showing a technical message.

## What's new in 0.2.1 (new icon)
- New One UI 9-style app icon: a coral-orange squircle with a white photo with a pencil, in the colour of Samsung's Photo Editor app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- The window and taskbar button now show the app icon (before it was the generic Windows icon).
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## What's new in 0.2.2
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. Turn it off for every app in Cosmos Settings → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.

## What's new in 0.2.4
- Fixed: opening another photo during an export mixed both photos in the exported file. The other photo now opens when the export is done.
- Fixed: edits made while the next photo was still opening were lost.
- Fixed: *Send to…* during a running export could send the wrong photo.
- Fixed: flipping a cropped or straightened photo changed the crop, and flipping a rotated one went the wrong way.
- Fixed: a failed export (for example, disk full) could leave a `.part` file behind.

## What's new in 0.2.5
- Exported photos keep the date, camera, lens and exposure of the original (JPEG, PNG and TIFF).
- Fixed: the window kept redrawing while nothing happened, which used battery for nothing.

## What's new in 0.2.6
- New names: the suite is now called **Cosmos Suite**, and the video editor is shown as **Cosmos Studio**. Folders and files keep their names.
- Newer built-in updater: "Check now" works on every PC.
- Fixed: the photo picker kept working in the background when a file had no thumbnail.

## What's new in 0.2.7

- Opens faster: the window no longer waits for the photo engine, and its compiled GPU programs are kept in
  `%LOCALAPPDATA%\GalaxyStudio\Photo\shaders` (safe to delete; the next start makes them again).
- With a photo open, the window no longer keeps drawing while nothing changes (less battery and heat), and the
  Develop panel and the layer list scroll independently.

## What's new in 0.2.8
- Fixed: edits could get lost when you went back to a photo while the next one was still opening.
- Fixed: when edits can't be saved next to the photo (locked memory card, full disk), the message stays visible, and the app keeps the edits while it is open and tries again. They are lost if it still can't save them when you close it.
- Fixed: a damaged edits file was treated as "no edits" and overwritten. A copy is now kept next to it (`….galaxyphoto.json.unreadable`) and the app tells you.
- Fixed: a brush stroke still being drawn when the next photo opened, or during Undo, could continue on the wrong stroke.
- Fixed: the end of a quick brush stroke could be cut off.
- Fixed: holding the arrow keys started opening the next photo over and over, and they got stuck at a photo that can't be opened.
- Fixed: no preview in the filmstrip for 16-bit TIFF and PNG files, and one damaged file could stop all other previews.
- An export tells you when a placed image is missing because its file couldn't be opened.
- Ctrl+C, Ctrl+X, Ctrl+V and Shift+Delete can be used as your own shortcuts.
- If Windows resets the graphics driver, the app saves and reopens your photo instead of staying blank.
- *Restart to update* closes the app right away.

## What's new in 0.2.9
- Fixed: the photo picker downloaded online-only pictures (OneDrive) just to show their previews.
- Fixed: in the photo picker, the folders stood side by side and pushed the photos out of the window. They are a column on the left again.
- Fixed: a power cut right after an edit could leave an empty edits file.
- Fixed: in the picker, files without a capture date could show a time one hour off.
- Newer built-in updater: changing an update setting no longer undoes what another app changed.

## What's new in 0.3.1

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.

## What's new in 0.3.0
- **Gradient masks** (G): linear and radial, with handles on the photo, feather, invert and subtract.
- **Text layers** (T): any installed font, colour, size, spacing and rotation. Text stays editable.
- Placed images have handles for size and rotation on the photo. Drag the image itself to move it; dragging next to it moves the view.
- Fixed: a long, strongly feathered ellipse selection had hard cuts at its ends.
- Fixed: the status bar slid out of the window during an export.
- Fixed: tool shortcuts work again as soon as you tap the photo after typing in a text box.
- Online-only pictures that the photo index doesn't know as such yet are no longer downloaded either.
- Your older edits open unchanged. Photos with gradients or text need 0.3.0: an older version can't read those edits. It says they're damaged and keeps a copy (`….unreadable`), so update both PCs.
