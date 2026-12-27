# Cosmos Music: how to use

Cosmos Music plays your Spotify music in the look of the Cosmos Suite. It starts fast, loads long playlists as you
scroll, and draws nothing while nothing changes. You need **Spotify Premium**.

It isn't made by or connected to Spotify. It uses Spotify's official web interface and Spotify's own web player, and it
is for your own use only: Spotify's rules don't allow handing out an app like this one.

## Start

1. Keep `GalaxyMusic.exe`, `libunwind.dll` and `WebView2Loader.dll` together in one folder.
2. Double-click `GalaxyMusic.exe`.
3. The first time it asks for your **Client ID** (your own free key from Spotify). If you already entered one for the
   Spotify button in Cosmos Taskbar, it is used and this step is skipped.
4. Choose **Sign in with Spotify**. Your browser opens; sign in there and allow it. The app never sees your password.

### Make a Client ID (once)

1. Open <https://developer.spotify.com/dashboard>, sign in and choose **Create app**. Any name and description work.
2. As **Redirect URI** paste `http://127.0.0.1:47833/callback` and choose Add.
3. Tick **Web API** and **Web Playback SDK**, then save.
4. Open the app's settings there, copy the **Client ID** and paste it in Cosmos Music.

If Spotify refuses the sign-in later, check on that page under **User Management** that your own account is listed.

## Playing

- Tap a song to play it. The rest of the list follows. Tap it again to pause.
- The first song after a start takes a few seconds: Spotify's player is loaded only when it's needed. Ten minutes after
  the music stops it is closed again to free memory. **Settings > Always ready** keeps it loaded.
- **+** adds a song to Liked Songs, or an album, artist or playlist to your library. A tick means it is there.
- Right-click a song, or use the three dots: queue, playlists, album, artist, copy link.
- Tap the song at the bottom left for the large view with the queue.
- **Sleep timer** (the clock at the bottom right): the music gets quieter and stops after 15 to 90 minutes, or at the end
  of the song.
- The speaker at the bottom right turns the sound off and on. The mouse wheel over the volume changes it.
- When a list ends, the music goes on with the artist of the last song. **Settings > Go on when a list ends** turns that
  off. **Skip explicit songs** is there too.
- The device button chooses where the music plays: this PC, your phone, a speaker.
- Closing the window keeps the music playing; the icon by the clock brings the window back. You can turn that off in
  Settings.
- Media keys work, and Windows shows the song. From Cosmos Taskbar 0.3.12 on, its Now Bar card also has the heart,
  queue, shuffle, repeat, volume and device while Cosmos Music is running.
- You can paste a Spotify link into the search box.

| Action | Keys |
|---|---|
| Play or pause | Space |
| Next / previous song | Ctrl+Right / Ctrl+Left |
| Louder / quieter | Ctrl+Up / Ctrl+Down |
| Sound off or on | Ctrl+Shift+Down |
| 10 seconds forward / back | Shift+Right / Shift+Left |
| Shuffle / repeat | Ctrl+S / Ctrl+R |
| Settings | Ctrl+, |
| Search | Ctrl+F |
| Back | Alt+Left, or the mouse's back button |
| Close a panel | Esc |

## If something doesn't work

- **No sound, or "can't play protected music":** close the app, open a terminal in its folder and run
  `GalaxyMusic.exe --check-player`. After about ten seconds the result is at the end of
  `%LOCALAPPDATA%\GalaxyStudio\Music\music.log`.
- **"Spotify doesn't share this with other apps":** playlists made by Spotify itself can't be read by private apps.
  Use Open Spotify for those.
- **The music stops:** Cosmos Music starts Spotify's player again and goes on at the same place, up to five times. It
  writes the reason, without song names, to `%LOCALAPPDATA%\GalaxyStudio\Music\music.log`.
- **Not possible in an app like this one,** because Spotify doesn't offer it to other apps: sound quality, crossfade,
  equalizer, equal loudness, lyrics, Smart Shuffle and Spotify's own suggestions, private session, and moving or removing
  songs in the queue. For an equalizer, use your headphones' app or Windows: **Settings > Sound**.
- **Files from your own computer** in a playlist only play in Spotify's own app.

Everything is stored in `%LOCALAPPDATA%\GalaxyStudio\Music\`. The sign-in there is encrypted for your Windows account.
**Sign out** in Settings removes it together with the saved covers and lists.

## What's new in 0.2.0

- The music no longer stops when Spotify's player loses its sign-in, its connection or the song. It goes on at the same
  place by itself.
- Changing songs: the new song shows at once, and the connection to Spotify is ready before you tap.
- The queue stays: tapping a song in it no longer starts the list again, and songs you added survive a restart of the
  player.
- New: sleep timer, sound off, 10 seconds back and forward, going on when a list ends, skipping explicit songs, sound
  settings of Windows, more keys.

## What's new in 0.1.5

- If you sign out of Windows or shut down while Music is open, it still remembers the volume, the song and the window's place.

## What's new in 0.1.4

- If Windows is too busy to show the tray icon, Music tries again. Before, the icon could be missing.
- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- Opens faster from the second start on.
