# Code shared by the apps

A fix made here reaches every app that uses the part, so look here before you copy code from another app.

Crates (a `path` dependency in the app's `Cargo.toml`):

| Folder | Crate | What it does | Used by |
|---|---|---|---|
| `gfx` | `galaxy-gfx` | Direct3D 11 device and window surface, egui painter, shader cache, notice when the graphics driver restarts | all apps drawn with egui, except the taskbar (own copy) |
| `picker` | `galaxy-picker` | Our open dialog for pictures, videos and other files, picture decoding (WIC) | Gallery, Mail, Motion, Music (decoding only), Photo, Settings |
| `power` | `galaxy-power` | Battery saver and power state, threads for background work | Display, Files, Gallery, Mail, Motion, Music, Photo, Settings, Share |
| `signout` | `galaxy-signout` | Saves, or asks Windows to wait, when the person signs out or shuts down | Files, Gallery, Motion, Notes, Photo, Studio |
| `gl-transitions` | `galaxy-transitions` | The transitions of gl-transitions.com as HLSL | Studio, Motion |
| `window_state` | `galaxy-window-state` | Window size and position, folders of the suite | most apps |
| `checker` | `galaxy-checker` | Asks Cosmos Write's engine about spelling and grammar | Write, Notes |
| `device_info` | `galaxy-device-info` | Name and kind of the PC | Index, Play, Settings, Share, Tasks |

Source files (taken in with `#[path]`, because they use modules of the app that takes them in):

| Folder | What it does | Used by |
|---|---|---|
| `mail` | IMAP, SMTP, MIME, HTML clean-up | Mail on Windows and Android |
| `media` | Edit lists of MP4 files, start of MP3 files, unpacking sound, the loudspeaker | Studio, Motion |
| `brightness` | Read and set the screen brightness (WMI) | AI (the taskbar still has its own copy) |
| `ocr` | Words in a picture and where they are, with Windows' text recognition | AI (Select and Index still have their own) |
| `glass` | Blurred glass behind a window, and whether Windows allows see-through windows now | AI (the taskbar still has its own copy) |
| `webview` | Direct2D helpers, context menu, when to reload a crashed page | AI, Messenger, Lounge |

`tools/build-all.sh` builds with `--locked`. After a change to a `Cargo.toml` in here, run `cargo check` once in each
app that uses it, so that its `Cargo.lock` is up to date.
