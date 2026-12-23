# Hosting Cosmos Share inside Cosmos Taskbar

`galaxy_share` (this crate's library) runs Quick Share + Cosmos Link + the pipe + Now Bar file on its
own threads, with its own UI thread for the windows (opened on demand, freed when closed). Hosted:
no tray icon, no window at start. GalaxyShare.exe keeps working: it forwards `--send`, `--pair`,
`--live-action` and paths to the host (hidden window class `GalaxyStudio.Share.Msg`, now in the
taskbar process). If a standalone GalaxyShare.exe is running, `start` asks it to hand over (~1 s).

Glue (taskbar `Cargo.toml`: `galaxy-share = { path = "../share" }`; same windows 0.101 / egui 0.38):
```rust
static SHARE: std::sync::Mutex<Option<galaxy_share::ShareHandle>> = std::sync::Mutex::new(None);
fn start_share(bar: HWND) {
    let b = bar.0 as isize; // HWND isn't Send
    let hooks = galaxy_share::HostHooks {
        hosted: true,
        on_change: Some(Box::new(move || unsafe { let _ = PostMessageW(Some(HWND(b as _)), WM_APP_SHARE, WPARAM(0), LPARAM(0)); })),
        popup_anchor: Some(Box::new(|| Some(bar_popup_corner()))), // physical px (right, top of bar)
        ..Default::default() // on_toast: None = built-in One UI pop-ups (or render ToastInfo yourself, answer with respond())
    };
    match galaxy_share::start(hooks) { Ok(h) => *SHARE.lock().unwrap() = Some(h), Err(e) => log(&e.to_string()) }
}
// WM_APP_SHARE   => if let Some(h) = &*SHARE.lock().unwrap() { self.share = h.state(); invalidate(); }
// Share button   => h.open_window(galaxy_share::OpenPage::Home);  toggle: h.set_visible(!state.visible)
// on exit        => if let Some(h) = SHARE.lock().unwrap().take() { h.stop(); }
// About page     => show galaxy_share::LICENSE_NOTE
```
Licence: linking this makes GalaxyTaskbar.exe GPL-3.0 as a whole. Ship `LICENSE.txt` and
`THIRD-PARTY-NOTICES.txt` (from the GalaxyShare folder) next to GalaxyTaskbar.exe.
Firewall: the rules follow the listening exe. Hosted, Cosmos Share's Home shows the "Allow" card again
(for GalaxyTaskbar.exe); one click adds TCP 47820/47821 + UDP 5353, local subnet, Private + Public.
One winit event loop per process: the host must not create its own (Cosmos Taskbar uses raw Win32).
Live activities stay in `live\Share.json` (app "Share" → GalaxyShare.exe forwards the action).

## Showing Share in the host's own panel

- `HostHooks::on_open`: called when Share wants to be seen. Post a message to your UI thread, open your panel there and return true; false = Share's usual window. It may be called from Share's UI thread.
- `Embedded::new()` after `start` returned; `ui(&mut Ui)` in your frame (true = the back arrow was tapped); `set_open(on)` whenever the panel shows or hides it (starts and stops looking for phones and pairing); `drop_files` for WM_DROPFILES.
- The host's egui must be the same version and have a font family named "bold", with the icon font in it and in the proportional one.
- Repaint on `on_change`. File pickers run on their own thread; the panel may close meanwhile and is asked to open again through `on_open`.
