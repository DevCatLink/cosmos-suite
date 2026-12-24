# Hosting Cosmos Record inside Cosmos Taskbar

Two halves:

- **Controls** — library `galaxy_record` (this crate). It has the hotkeys, floating toolbar, region/window picker, 3-2-1 countdown, result cards, screenshots, webcam bubble, drawing layer, keystroke overlay, Now Bar item (`live\Record.json`) and Settings. These are raw Win32 windows drawn with egui on D3D11 + DirectComposition. There is **no winit**, so the controls never touch the host's event loop. They run on **one UI thread of their own** that `start()` creates in the host process, the same pattern as Cosmos Share. The thread sleeps in its message loop (0 % CPU, EcoQoS) and creates windows only when needed. Hosted, there is no tray icon and no "start with Windows" entry of its own; GalaxyRecord's Run entry is removed, because the taskbar starts with Windows.
- **Engine** — `GalaxyRecord.exe --engine <pipe>`, a separate process. It is started only for a recording, or while instant replay is on, and exits when that ends. Its pipeline is capture → shader → hardware encoder → MP4 mux, plus audio, webcam and the replay ring. Controls and engine talk over a per-user pipe, `\\.\pipe\GalaxyRecord-<SID>-<host pid>-<n>`. The pipe allows the current user only (SDDL), local clients only, and one client. Commands are `arm`/`go`/`stop`/`pause`/`lock`/`fps`/`mic`/`cam`/`cam_pos`/`save_replay`. The engine sends a `tick` with time and stats every second (see `src/rec/proto.rs`).
  - A driver or encoder crash only takes the engine down. The controls then report *"Recording stopped unexpectedly. The file was saved up to 1:23."* in `state().problem` and on the card. Recordings are fragmented MP4, so everything up to the last 2-second piece plays.
  - If the host dies instead, the engine sees the pipe close, finishes the file and exits.

GalaxyRecord.exe stays a full standalone app (same library, its own UI thread, tray icon). When the controls are running, in the taskbar or standalone, launching GalaxyRecord.exe with arguments forwards them to the running controls. This includes `--live-action <id> <action>` from the Now Bar, plus `--start` and `--screenshot`.

## Glue (taskbar)
`Cargo.toml`: `galaxy-record = { path = "../record" }` (same windows 0.101 / egui 0.38). Ship GalaxyRecord.exe in `..\GalaxyRecord\`, because the engine is started from there.

```rust
static REC: std::sync::Mutex<Option<galaxy_record::RecordHandle>> = std::sync::Mutex::new(None);
fn start_record(bar: HWND) {
    let b = bar.0 as isize; // HWND isn't Send
    let hooks = galaxy_record::HostHooks {
        hosted: true,
        on_change: Some(Box::new(move || unsafe { let _ = PostMessageW(Some(HWND(b as _)), WM_APP_RECORD, WPARAM(0), LPARAM(0)); })),
        popup_anchor: Some(Box::new(|| Some(bar_popup_corner()))), // physical px: bottom-right corner for our cards
        ..Default::default() // on_toast: None = our One UI cards; or render ToastInfo yourself and return true
    };
    match galaxy_record::start(hooks) { Ok(h) => *REC.lock().unwrap() = Some(h), Err(e) => log(&e) } // Err: a standalone instance is recording; retry later
}
// WM_APP_RECORD => if let Some(h) = &*REC.lock().unwrap() { self.rec = h.state(); invalidate(); }
// Record button    => h.show_toolbar()            (or h.start(None) / h.start(Some(TargetMode::Region)))
// while recording  => show state().elapsed_secs, Pause → h.pause(true/false), Stop → h.stop()
// Screenshot       => h.screenshot(TargetMode::Screen | Region | Window)
// Replay           => if state().replay_on { h.save_replay() }
// Settings         => h.open_settings()
// on exit          => if let Some(h) = REC.lock().unwrap().take() { h.shutdown(); }
```

## API
- `start(HostHooks) -> Result<RecordHandle, String>`. The controls' UI thread is up when this returns. If a standalone GalaxyRecord.exe is running, it is asked to hand over: immediately if it is idle, otherwise after its current recording (then this returns `Err`).
- `HostHooks { hosted, args, on_change, on_toast, popup_anchor }`.
  - `on_change` fires on every phase change, and once a second while recording.
  - `popup_anchor` is the bottom-right corner, in physical px, for our cards.
  - `on_toast` lets the host render `ToastInfo::Info { title, text }` or `ToastInfo::Saved { path, video, secs, bytes, note }` itself; return true if it did.
- `RecordHandle`: `start(Option<TargetMode>)`, `stop()`, `pause(bool)`, `screenshot(TargetMode)`, `save_replay()`, `show_toolbar()`, `open_settings()`, `handle_args(&[String])`, `state() -> RecordState`, `shutdown(self)`.
- `RecordState { phase: Idle | Countdown(n) | Recording | Paused | Stopping, elapsed_secs, preset, replay_on, last_saved, problem }`.
- The hotkeys (Ctrl+Shift+R, Ctrl+Alt+Shift+S, Ctrl+Shift+B; while recording Ctrl+Shift+D, while drawing Esc and Ctrl+Z, during the countdown Esc) are registered by the controls' own hidden window, `GalaxyStudio.Record`. The host does not need to forward them.
- Look: the toolbar and cards are One UI 9 frosted glass, made the same way as the taskbar's pop-ups (host backdrop
  blur behind the DirectComposition swap chain, #0B0B0F tint, 1 px highlight). They follow the taskbar's
  `"frosted"` setting in `Taskbar\settings.json`, Windows' Transparency effects and Battery saver, and fall back to
  solid #171717 cards. No API change.
- The Now Bar file `live\Record.json` keeps app "Record". `clock_ms` is the recorded time without pauses and `clock_at`
  the Unix time (ms) when that was true; count on from there unless `paused`. `text` has only the details, `mode` is
  `recording`. The file is written when something changes and every ten seconds. Buttons are `actions` in display order:
  pause or resume, mic_off or mic_on (missing when the recording has no sound track), pen_on or
  pen_off (pen_off = drawing now), cam_on or cam_off (only with the webcam bubble switched on), stop. `pen` has `colors` and the chosen
  `color`; more commands: `pen_color:<n>` (takes the pen out too), `pen_undo`, `pen_clear`. Actions run `GalaxyRecord.exe --live-action …`, which forwards to the hosted controls.
- Hosted, the floating toolbar is only for choosing what to record. It closes when a recording starts, because the Now Bar
  has all its buttons; `show_toolbar()` still opens it during a recording. The drawing layer covers the monitor's work
  area, and the whole monitor only while a full-screen app is in front.
- **The big window** (0.3.0) is a process of its own: `GalaxyRecord.exe --studio`, opened from the toolbar's button, which looks for
  GalaxyRecord.exe next to the host as for the engine. It publishes `live\RecordStudio.json` with app "Record", ids that start with `studio-`, and `mode`
  `recording`, `streaming` or `both`; no pause while only streaming, no `pen`. Its actions go through `GalaxyRecord.exe --live-action`
  like the others. `show_toolbar()` opens the big window instead of the toolbar when that was used last (`Record\mode`), unless the
  small recorder is busy; its "Small recorder" button runs `GalaxyRecord.exe --small`. While it is open, the record shortcut works there. New dependencies: rustls (ring) and webpki-roots.
