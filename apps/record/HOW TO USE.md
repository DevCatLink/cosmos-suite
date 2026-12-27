# Cosmos Record

Version 0.7.0: a big window with scenes, sources, a sound mixer, recording and live streaming. Since 0.2.2: One UI 9 look with the Screen recorder red, frosted toolbar and cards (matching Galaxy
Taskbar), a simpler result card, and built-in updates.

Record your screen and take screenshots on your laptop or PC. It replaces Samsung's Screen
recorder and is part of Cosmos Suite. Recording runs on the graphics chip (its
hardware video encoder), so the laptop stays cool and the battery lasts.

## Install

1. Put the `GalaxyRecord` folder next to the other Cosmos Suite apps:
   `C:\Cosmos Suite\GalaxyRecord\` (with `GalaxyRecord.exe` and `libunwind.dll`).
2. Double-click `GalaxyRecord.exe`. A small icon (blue ring, red dot) appears in the taskbar corner, and
   the recording toolbar opens at the top of the screen.
3. Cosmos Record starts with Windows and waits in the background without using the CPU. You can switch
   that off in Settings.

## With Cosmos Taskbar

When Cosmos Taskbar is installed, the recorder's buttons live in the taskbar (the taskbar starts with
Windows, so Cosmos Record no longer needs its own tray icon). Keep the `GalaxyRecord` folder installed: the
taskbar starts `GalaxyRecord.exe` in the background only while you record or while instant replay is on, and
it closes again afterwards. If that background recorder ever crashes (for example a graphics-driver problem),
the taskbar keeps running and tells you "Recording stopped unexpectedly. The file was saved up to …" — the
video up to that moment is kept.

Without Cosmos Taskbar, `GalaxyRecord.exe` works on its own exactly as described below.

## Record

- **Ctrl + Shift + R** starts a recording. Press it again to stop. (Win + Alt + R belongs to the Xbox Game
  Bar, so Cosmos Record uses Ctrl + Shift + R. You can change it in Settings → More settings.)
- **Toolbar**: click the tray icon (or start `GalaxyRecord.exe` again) to open it. It is kept simple:
  - Full screen, Region or Window (the three buttons on the left),
  - laptop sound and microphone (two round buttons),
  - the big red record button, then screenshot, the gear for Settings, and close.
  - Selected buttons are tinted red; the toolbar and the cards are frosted glass like Cosmos Taskbar's
    pop-ups (solid dark cards when Windows' Transparency effects, the taskbar's "Frosted glass" switch or
    Battery saver say so).
- **Region**: the screen freezes and dims. Drag a rectangle (drag inside it to move it, outside to draw a new
  one), then press **Record**. **Window**: tap the window you want. **Esc** or **Cancel** goes back.
- A **3-2-1 countdown** appears in the middle (you can set 0, 3 or 5 seconds in Settings).
- Without Cosmos Taskbar, the toolbar stays while recording. It shows the time and has **Pause**, **Stop**, **Microphone** and **Draw** (and
  **Webcam** when the webcam bubble is switched on in Settings). Drag it by the dots on the left (or by the time) to move it. The toolbar, the countdown and the
  cards never appear in your video.
- The tray icon turns **red** while recording. Clicking it stops the recording.
- With Cosmos Taskbar, the **Now Bar** next to the clock shows the recording time with **Pause**, **microphone**,
  **pen** and **Stop**, and the floating toolbar stays away while you record. Tap the Now Bar for the pen's colours,
  **Undo**, **Clear** and the webcam. During the countdown, **Esc** cancels.
  While the microphone is off, your voice is silent in the file and the sound stays in sync. The buttons right on the
  Now Bar need the matching version of Cosmos Taskbar.
- Locking the laptop (Win + L) pauses the recording; it continues when you unlock.

When you stop, a card appears in the bottom-right corner (with Cosmos Taskbar: just above the taskbar)
with a preview:

- **Edit in Studio** (the one big button) adds the recording to Cosmos Studio, the video editor; for screenshots it is
  **Edit in Photo**. Without those apps the button is **Open**.
- The round buttons on the right: **Copy** (screenshots), **Show in Cosmos Files** (or File Explorer),
  **Share** with Cosmos Share (for example to your phone) and **Delete** (red).
- **Delete** asks "Move it to the Recycle Bin?" first, so you can still get it back.
- Tap the preview to play it. The card goes away by itself after 10 seconds.

Videos are saved in **Videos\Galaxy Record**, named like `Cosmos Record 2026-12-21 04-41-05.mp4`.

## Settings

Settings shows a short list: **Quality** (three choices), **Sound from this PC**, **Microphone**,
**Show taps**, **Webcam bubble**, **Countdown** and **Instant replay**. Everything else (microphone choice and
volume, noise filter, shortcuts, camera size, replay length, start with Windows, …) is under **More settings**.

## Quality

Settings → Quality:

| Preset | Frames | Bitrate | Codec | Good for |
|---|---|---|---|---|
| Battery saver | 30 fps | 8 Mbit/s | H.264 | long recordings, on battery |
| Balanced (default) | 60 fps | 16 Mbit/s | H.264 | everyday, smooth scrolling |
| Quality | 60 fps | 30 Mbit/s | H.264 | the sharpest text and detail |

On ARM laptops, Balanced and Quality record a bigger screen at its own resolution, such as 2880 x 1800, if the
encoder is fast enough for it. The first recording at a new size checks that, which takes up to a second. The bitrate then
grows with the size (2880 x 1800: about 32 and 60 Mbit/s). Battery saver, instant replay and the desktop version stay at
1080p at most. A smaller region or window is always recorded at its own size. When the laptop runs on
battery, Cosmos Record uses Battery saver automatically ("30 fps on battery" shows under the time); switch this
off under More settings if you want full quality on battery. When nothing on the screen moves, almost nothing is
recorded, so still screens cost no power and little space. H.264 files play everywhere.

While recording, Cosmos Record watches the battery and the laptop's temperature (Windows lowers the processor
speed when the laptop gets warm). If the battery drops below 15 % or the laptop throttles, a card
offers to **switch to 30 fps** for the rest of the recording.

Before recording it checks the free disk space and warns you when less than 2 GB is left. If the disk gets
almost full during a recording, the recording stops and is saved.

## Sound

- **Sound from this PC**: everything you hear (videos, games, calls). If you plug in headphones or switch the
  output device while recording, the sound carries on after a short gap.
- **Window recordings** record only that app's sound by default (no notification sounds from other apps).
- **Microphone**: pick the microphone under More settings. **Quiet between sentences** keeps the microphone
  silent between sentences so keyboard clicks and room noise stay out. **Microphone volume** makes a quiet
  microphone louder.
- **Voice on its own track** (More settings): the video gets two sound tracks (laptop sound and your voice), so you can
  change your voice's volume separately in Cosmos Studio. Some players only play the first track.
- The microphone button on the toolbar mutes and unmutes it while recording.

## The big window

For anything beyond "record my screen": put screens, windows, camera, pictures and text together, record the result,
stream it live, or both. The small recorder stays as it is. Open it with the big-window button on the toolbar
(right next to screenshot), or start `GalaxyRecord.exe --studio`.

- **Preview** at the top: exactly what ends up in the video. Click a source to select it, drag it to move it, drag a
  corner to resize it. It snaps to edges and the middle (hold **Ctrl** to stop that, **Shift** to change the
  proportions). It also snaps to the other sources. Hold **Alt** and drag an edge to cut that edge off. Below the
  preview you set shape, opacity and more for the selected source.
- **Adjust** (below the preview, for every picture source): brightness, contrast, colour, sharpness, cutting edges off, mirrored,
  upside down, and green screen for windows and pictures too. **Back to normal** takes it all back.
- **Scenes**: several arrangements to switch between, also while recording or live. Keys **1** to **9**.
- **Studio mode** (button beside "Scenes"): the left picture is the scene you prepare, the right one is on air, that is
  recorded and streamed. **Put on air** or **Enter** brings the left one over. The red dot marks the scene on air.
- **Scene change**: Cut, Fade, Slide, Swipe or through Black, with the time it takes (Settings, Picture).
- **Sources**: screen, window, camera, picture, video, slideshow, text, clock, countdown, colour. You can also drop pictures, videos
  and folders of pictures on the window. The upper one lies in front. The eye hides a source, the
  lock protects it from being moved. **Ctrl + C** and **Ctrl + V** copy a source, also into another scene.
- **Video**: plays a video file as often as you like (**Repeat**) or once; then it disappears at its end. It begins at the start
  whenever its scene goes on air. Its sound goes into the recording and stream only, you don't hear it yourself; you see it in
  the mixer, and its loudness has its own slider. It plays what Windows can play. Everything is under **Video** below the preview.
- **Slideshow**: shows the pictures of a folder, by name or in mixed order, with the seconds you choose. To choose the folder, open any
  picture in it. Pictures you add to the folder later join in by themselves.
- **Time in a text**: a clock, a countdown (press **Start**), or how long you are on air or recording. Write **#** where
  the time should stand, otherwise it stands at the end.
- **Audio mixer**: loudness and mute for the PC's sound and your microphone. The microphone is off until you turn it on.
- **Add a program** (in the mixer): a slider for the sound of one program, up to six of them, for example the game but not the chat.
  With the first one, "This PC" goes off, because it has the program in it too. The small cross takes a program out again.
  A program that isn't running yet is heard as soon as you start it.
- **Instant replay**: keeps the last seconds in memory (10 seconds to 5 minutes, Settings, Recording). When something good happened, press
  **Save last … s** or **Ctrl + Shift + B** and it becomes a video. It works with and without a recording or stream, and forgets
  everything when the PC is locked. It is off until you turn it on, also after the window was closed. If the small recorder's own instant replay
  is on as well, that one takes the shortcut.
- The **camera button** saves the picture as it is on air as a PNG file.
- **Voice** (Settings, Sound): noise suppression, quiet between sentences, **Even loudness** (quiet and loud words closer
  together), **Quieter PC sound while you speak**, **Push to talk** with any key or mouse button, and **Voice later** or **PC sound
  later** when sound and lips don't fit together.
- **Shortcuts in every program** (Settings): choose keys for each scene, microphone, picture, replay and "Put on air". They work while a
  game is in front, except in programs that run as administrator. None are set at first, apart from the one for instant replay.
- **Controls**: **Start recording**, **Go live**, **Settings**. While something runs, the Now Bar shows it too. While
  the big window is open, **Ctrl + Shift + R** starts and stops the recording there.
- **Small recorder** closes the big window and opens the toolbar. Cosmos Record remembers which of the two you used last and
  opens that one the next time. While something runs, stop it first.
- **Ctrl + Z** undoes changes to scenes, **F11** is full screen. The window itself stays out of your videos (Settings).

**Quality** is chosen to suit the graphics chip: HEVC and 60 fps on a strong graphics card and on
Snapdragon X laptops, H.264 and 30 fps on other laptop chips. Turn on **Advanced** to set codec (H.264, HEVC, AV1 where the chip has it), CBR, VBR or fixed quality, bitrate,
keyframes, B-frames, encoder effort and sound bitrate yourself, separately for recording and streaming.

**Live streaming** goes to Twitch, YouTube or your own server:

1. **Go live**, choose the service, and paste your stream key. The panel says where to find it.
2. The key is stored encrypted for your Windows account. It is never shown again and never written to a log.
3. Press **Go live on … now**. From then on everyone who can open your channel sees the preview picture.
4. **End stream** stops it. If the connection drops, it reconnects by itself.

**Also record** keeps a copy on this PC in recording quality. All recordings survive a crash up to the last few seconds.

## On screen

- **Taps and clicks**: a ripple appears in the video wherever you tap (blue for your finger) or click (white).
- **Webcam bubble**: your camera in a round bubble. Drag the bubble on the screen to move it; it is placed at
  the same spot in the video (this also works for window recordings). Size and mirroring are under More settings.
- **Draw**: press the pen button in the Now Bar (or on the toolbar), or **Ctrl + Shift + D**, and draw on the screen
  with your finger, the pen or the mouse. Pick a colour, **Undo** (Ctrl + Z) takes back the last line, **Clear** wipes
  everything. **Esc** or the pen button puts the pen away and removes the drawing. This also works in full screen,
  where the taskbar is hidden. The drawing is part of the screen, so it is in the
  video for full-screen and region recordings.
- **Show keys you press** (More settings, off by default): big labels at the bottom show your shortcuts and typing.
  **Careful: everything you type appears in the video, including passwords.** Only use it for tutorials and turn
  it off before typing anything private. Like drawing, it shows in full-screen and region recordings.

## Screenshots

- **Ctrl + Alt + Shift + S** takes a screenshot of the whole screen (Ctrl + Shift + S stays "Save as" in your
  apps). With Region or Window chosen on the toolbar, it lets you pick first.
- The camera button on the toolbar does the same.
- Screenshots are PNG files in **Pictures\Screenshots\Galaxy Record** and are also copied to the clipboard
  (switch that off under More settings). The card offers **Edit in Cosmos Photo**, **Copy**, **Files**, **Share** and
  **Delete**.

## Instant replay

Off by default. Turn on **Settings → Instant replay**. Cosmos Record then keeps the last
30 to 120 seconds of the screen (30 fps) in memory. Press **Ctrl + Shift + B** (or "Save instant replay" in the
tray menu) to save them as `Cosmos Replay ….mp4` in Videos\Galaxy Record. It uses about 1 MB of memory per
second you keep (Settings shows the exact amount) and pauses on battery unless you allow it. It also pauses
while you make a normal recording and while the laptop is locked. It records the laptop's sound but never the
microphone, so nothing listens in the background.

## From other apps

Cosmos Taskbar and Cosmos Select can start Cosmos Record:

- `GalaxyRecord.exe --start` (what the shortcut records), `--start --screen`, `--start --region`, `--start --window`
- `GalaxyRecord.exe --stop`, `--toggle`
- `GalaxyRecord.exe --screenshot` (add `--region` or `--window` to pick first)
- `GalaxyRecord.exe --save-replay`, `--settings`
- `GalaxyRecord.exe --small` (the toolbar), `--studio` (the big window); without either, the one you used last
- `GalaxyRecord.exe --live-action <id> stop|pause|resume|mic_on|mic_off` (sent by the Now Bar)

## Tray menu

Right-click the tray icon: record the screen / a region / a window, screenshot, stop or pause, save instant
replay, switch instant replay on or off, open the Videos folder, Settings, Exit.

## Updates

On its own (without Cosmos Taskbar), Cosmos Record updates itself from GitHub like the other Galaxy
Studio apps: Settings → More settings → **Updates** (Check now, automatic, channel, roll back). An update
never installs during a recording. With Cosmos Taskbar, the recorder's controls are part of the taskbar and
update with it; `GalaxyRecord.exe` (the background recorder) is replaced together with it.

## Performance test (for checking the app on the laptop)

Start `GalaxyRecord.exe --perf` (or set the environment variable `GALAXY_PERF=1`). Cosmos Record then writes one
line per second to `%LOCALAPPDATA%\GalaxyStudio\Record\perf.jsonl`: memory, CPU use of the app, and while
recording the frames encoded per second, frames skipped, the delay from screen to encoder, the encoder's
waiting time, the graphics-chip time per frame, the encoder's name and (instant replay) the memory the replay
uses. Without `--perf` none of this runs.

## Good to know

- Some apps (for example streaming services with DRM) show up black in recordings and screenshots; that is
  Windows protecting the content.
- Recording a single window records that window even when other windows cover it. Minimised windows record
  nothing until you restore them; closing the window ends the recording and saves it.
- Settings are stored in `%LOCALAPPDATA%\GalaxyStudio\Record\settings.json`. The look (Solid, Mica, Acrylic) is
  shared by all Cosmos Suite apps.

## What's new in 0.7.0

In the big window:

- **Add a program** in the audio mixer: record the sound of single programs, each with its own slider.
- **Video files** and **slideshows** as sources.
- **Drop files on the window** to add them.
- Photos from phones and cameras stand upright. Before, those held upright lay on their side.
- Big pictures load in the background and no longer hold up a running recording. A picture that you change on the disk is shown new.
- A camera that was unplugged comes back by itself when it is plugged in again. Its last picture no longer stands still in the video,
  and another camera never takes its place.
- Studio mode: a camera, window or picture that you exchange while preparing is seen on the left at once.
- Instant replay: changing its length no longer forgets what is in memory. After a restart of the graphics driver it goes on.
- When the sound of the stream or of instant replay fails, a running recording goes on.

## What's new in 0.5.0

The big window learned the things from OBS Studio that were missing most:

- **Studio mode**: prepare a scene on the left while another one is on air.
- **Adjust** for every picture source: brightness, contrast, colour, sharpness, cutting edges off (also Alt and dragging),
  mirrored, upside down. Green screen now also for windows, screens and pictures.
- Scene changes: besides Cut and Fade now **Slide**, **Swipe** and **Black**, each as fast as you like.
- **Instant replay** in the big window, 10 seconds to 5 minutes.
- **Clock**, **countdown** and running time as text.
- Sound: even loudness, quieter PC sound while you speak, push to talk, and a delay for voice and PC sound. Two loud
  sounds together no longer crackle.
- **Shortcuts that work in games** for scenes, microphone, replay, picture and studio mode.
- Copy sources, also between scenes; sources snap to each other; save the picture as a file.
- **Extra loudness** for the microphone now works at once. Before, it only changed when the microphone was turned off and on.
- The camera's **Mirror** button moved into **Adjust**.

## What's new in 0.4.4

- Fixed a possible crash when Cosmos Record closes.

## What's new in 0.4.3

- Deleting on a drive without a recycle bin (most USB sticks) asks first, because there it's for good.

## What's new in 0.4.2

- Cosmos Record remembers whether you last used the small recorder or the big window, and opens that one. When Cosmos
  Record is part of Cosmos Taskbar, its taskbar button does this from the next Taskbar version on.
- The big window has a button **Small recorder** that takes you back to the toolbar.

## What's new in 0.4.1

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- Opens faster from the second start on.
- Opening the big window right after closing it works.

## What's new in 0.4.0
- **Noise suppression** for the microphone: a switch in Settings, in the small recorder and in the big window. It takes
  fans, hum and hiss out of your voice and runs on this PC only. It is off until you switch it on. A strong, even hiss needs a few
  seconds until it is gone. Sound from the PC is never changed. When Cosmos Record is part of Cosmos Taskbar, the switch
  in the small recorder's settings needs a Taskbar version that has it.
- **Split into files** (big window, Settings, Recording): a new file after a time or at a size. No picture and no sound is missing between
  the files. They are called "… part 2", "… part 3" and so on.
- **Green screen** for cameras (big window): pick the camera, then **Green screen**. Choose the colour, the strength and
  how soft the edge is.
- The window draws again when the graphics chip was briefly out of memory.
- The built-in updater is newer.

## What's new in 0.3.4

Ready for the Galaxy Book4 Edge. The desktop version records as before.

- On ARM laptops, quick recordings keep the screen's own resolution when the encoder is fast enough (see Quality).
- Big window: Snapdragon X laptops start with 60 fps and HEVC, and with 1440p on a tall screen. AV1 can be chosen under
  Advanced. If your settings came from an older laptop, only what you never changed is raised, once.

## What's new in 0.3.3

- Pictures can no longer end up in the wrong order in an H.264 recording when the encoder falls far behind.
- Recordings and streams now say which colours they use (BT.709). Without that, players could show small
  recordings, such as a region, in slightly wrong colours.

## What's new in 0.3.2

A round of repairs, nothing looks or works differently:

- If the PC goes to standby with the big window open, a recording running or instant replay on, the time asleep is left
  out. Before, the recorder tried to fill it with silence on waking and could run out of memory.
- In the big window, Shift and Ctrl now do what Settings says: free proportions, no magnet, bigger steps with the
  arrows.
- Changing "Show the mouse pointer" during a recording no longer causes a moment of black.
- Sound is picked up as soon as a speaker, headphones or a microphone is plugged in, also when there was none before.
- After a restart of the graphics driver, open windows draw again instead of staying black.
- A recording no longer pauses for a moment when a stream on a bad connection ends.
- If the disk fills up or the encoder stops answering, you are told and what was recorded so far stays playable.
- A screenshot also reaches the clipboard when another app is using the clipboard at that moment.
- The toolbar comes back when the display it was on is unplugged. Shortcut names fit your keyboard (Ü, Ö, Ä).

## What's new in 0.3.1

- The big window records at a steady 30 or 60 pictures a second, also when the screen stands still. Before, it only
  wrote a picture when something on the screen changed, so the frame rate went up and down.
- Screens are captured without losing pictures at 60 Hz, and faster screens (such as 144 Hz) really give 60 fps. This
  also helps the small recorder.
- If the PC can't keep up while recording, the status line now says how many pictures were late.

## What's new in 0.3.0

- New: the big window, see above.
- HEVC and AV1 recordings now survive a crash too (big window).
- Choices in Settings are in the usual order again (30 fps before 60 fps).

## What's new in 0.2.7

- With Cosmos Taskbar, the floating toolbar no longer appears while you record. The Now Bar has all its buttons,
  now also the pen with its colours, Undo and Clear, and the webcam.
- **Ctrl + Shift + D** takes out the pen while recording, **Esc** puts it away. Undo is new.

## What's new in 0.2.6

- Cards and the toolbar: clean blur without noise or streaks, and a card is as high as its text needs.

## What's new in 0.2.5

- The HEVC message at the start of a recording is gone. **Quality** now records H.264 directly, which is what it
  ended up using anyway: Windows can't write HEVC into the kind of file that survives a crash.
- `%LOCALAPPDATA%\GalaxyStudio\Record\record.log` notes which encoder a recording used. It never holds names or
  contents of recordings.

## What's new in 0.2.4

- Checking for updates works without any setup on every PC.
- New names: the video editor is now called Cosmos Studio, and all the apps together are Cosmos Suite.

## What's new in 0.2.3

- Now Bar: turn the microphone off and on while recording. The time runs on smoothly, and the file behind it is
  written every ten seconds instead of every second.
- A tap in the Now Bar after the recorder is gone no longer opens the recorder.

## What's new in 0.2.2
- Sound carries on when you plug in headphones, or switch the output device or the default microphone, during a
  recording. Before, the rest of the video was silent.
- Instant replay starts when you plug in the charger, and restarts by itself if it stops. You get one message if
  it keeps failing, not one every 10 seconds.
- The toolbar, cards and countdown have the right size on screens with different scaling.
- The "30 fps" note comes back after you unlock the screen.
- On a PC without a battery, the battery switches are hidden.
- With Cosmos Taskbar, the sound fix works right away; the others arrive with the next Cosmos Taskbar version.

## What's new in 0.2.1
- New One UI 9-style app icon: a red squircle with a white record dot on a screen, in the colour of Samsung's Screen recorder app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- The tray icon while recording is the same red squircle with a white ring and dot.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).

## Licence of the noise suppression
Noise suppression uses RNNoise in its Rust version nnnoiseless:

```
Copyright (c) 2020, Joe Neeman
Copyright (c) 2017, Mozilla
Copyright (c) 2007-2017, Jean-Marc Valin
Copyright (c) 2005-2017, Xiph.Org Foundation
Copyright (c) 2003-2004, Mark Borgerding

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

- Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

- Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

- Neither the name of the Xiph.Org Foundation nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION
OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```
