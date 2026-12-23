# Adding Cosmos Update to a Cosmos Suite app

Cosmos Update (apps/galaxy-update) gives every app signed updates from the owner's server.
The app itself has no network code and no settings of its own (`%LOCALAPPDATA%\GalaxyStudio\update.json`
is shared by all apps). Idle cost is zero: one EcoQoS background check at start-up, at most once a day.

**1.3.4 and 1.3.5: what changes for an app** (nothing in your code): fixes for shared settings, rollback and started
copies; see HOW TO ADOPT.md.

**1.3.1: what changes for an app** (nothing in your code)
- Replace the whole `apps/galaxy-update/` folder, run `cargo update -p galaxy_update --offline` once
  (only the version in your Cargo.lock changes), raise your app's version and rebuild.
- The library no longer contains the server login, home network address, server folder or key file name.
  They are read from `update.json`; only the PC that publishes has them there. Don't build them in anywhere else.
- "Check now" and the daily check now work without an SSH key: every Windows app has the HTTPS client
  (WinHTTP, part of Windows; no new crates).
- If an access code for private downloads is stored (`access.dat`, encrypted by Windows), it is sent
  automatically. Users enter it in Cosmos Update only. `Error::NeedsCode` carries the text to show.
- Messages and the Updates card show the new name "Cosmos Studio" for the app id `Video`
  (`galaxy_update::suite::display_name`); pass the same id as before.
- Never read, show or log the code in an app (`galaxy_update::access`).
- Add `--remap-path-prefix` for your home and source folder, so no build paths end up in the exe
  (example: tools/build-all.sh). Then check the finished folder with tools/private_details.py.

Reference implementations:
- egui + winit, document app: Cosmos Video (apps/video) and Cosmos Gallery (apps/gallery)
- egui tray app: Cosmos Mail (apps/mail)
- raw Win32 + HTML settings page: Cosmos Chat (apps/chat)

## Rules for every app
- **App id** = exe name without "Galaxy" (`GalaxyPhoto.exe` → `"Photo"`). Use `env!("CARGO_PKG_VERSION")`
  as the version and raise `version` in Cargo.toml for every release (it is what's compared).
- **Where `app_start` goes:** in `main()` *after* the early exits that are not real starts (forwarding to a
  running instance, `--admin`/elevated helper modes, `--live-action`, `--restore` etc.), but *before*
  any window/GPU/heavy init, so a crashing new version is still counted. It may hand over to
  `GalaxyUpdate --rollback` and exit the process when this version failed to start twice.
- **"Started fine":** the first `upd.frame(ctx)` call marks it. Apps that can start hidden (tray, `--background`)
  must also call `galaxy_update::mark_started_ok(APP)` once from the event loop
  (`static UPD_MARK: std::sync::Once` in `about_to_wait`), or two hidden starts would count as failures.
- **Never restart mid-work:** before acting on a `true` from `chip`/`settings_card`, save documents
  (call `upd.cancel_exit()` if the user cancels saving) and refuse while exporting/streaming/recording.
- Restart args: pass the open document to `on_exit(&args)` and make sure `main()` opens a path given as
  the first argument, so "Restart to update" reopens it.
- Ship the app next to `..\GalaxyUpdate\GalaxyUpdate.exe`; without it the chip and the install actions hide.
- GPL apps (Cosmos Play): the corresponding-source archive must then also contain `galaxy-update/`.
- Build with `CARGO_BUILD_JOBS=1 nice -n 19 cargo build --release --config 'profile.release.lto="thin"'`.

## A. egui apps (≈ 12 lines)
1. `Cargo.toml`:
   ```toml
   galaxy_update = { path = "../galaxy-update", features = ["egui"] }   # adjust ../ to the crate's depth
   ```
2. `main()`: `galaxy_update::app_start("Photo", env!("CARGO_PKG_VERSION"));` (see "Where" above).
3. App state: `pub upd: galaxy_update::ui::Updater` = `galaxy_update::ui::Updater::new("Photo", env!("CARGO_PKG_VERSION"))`,
   plus `pub quit: bool` (if the app has no such flag yet).
4. After `present()` each frame: `self.app.upd.frame(&self.egui);`
5. Top bar (next to the Settings button): `if app.upd.chip(ui) { /* save */ app.quit = true; }`
   (draws nothing unless an update is downloaded).
6. Settings: a page/section "Updates" (or inside "More"/"About" if the app keeps to 3–4 pages):
   `if app.upd.settings_card(ui) { /* save */ app.quit = true; }` (status, Check now / Restart to update,
   automatic switch, channel, Roll back, and the collapsed Server settings with Test connection).
7. `about_to_wait`: `if rt.app.quit { /* the app's normal shutdown, e.g. save settings */ el.exit(); return; }`
8. After `el.run_app(&mut h)` returns: `if let Some(rt) = &h.rt { rt.app.upd.on_exit(&restart_args); }`
   (installs a downloaded update after the process exits; restarts it if the user asked).

## B. raw Win32 / HTML UIs (Cosmos Chat)
Use `galaxy_update::Controller` (no egui):
1. `Cargo.toml`: `galaxy_update = { path = "../galaxy-update" }`
2. `main()`: `app_start(..)`; once the window is up: `galaxy_update::mark_started_ok("Chat")`.
3. App state: `upd: galaxy_update::Controller::new("Chat", env!("CARGO_PKG_VERSION"))`, then
   `upd.set_waker(move || PostMessageW(hwnd, WM_TIMER, TIMER_UPDATE, 0))` (any UI-thread wake-up).
4. On that message: `self.upd.tick();` and refresh the settings page.
5. Settings page state: `"update": self.upd.state_json()` →
   `{app, version, checked, status, ok, busy, ready:{version,notes}|null, helper, canRollBack, auto, channel}`.
6. Page messages `{"t":"upd","cmd":"check"|"restart"|"rollback"|"auto"|"channel","value":…}` →
   `if self.upd.handle(&msg) { /* close the app: PostMessageW(WM_CLOSE) */ }`.
7. At shutdown: `self.upd.on_exit(&[]);`
   Chat's JS (`renderUpd()` in apps/chat/src/settings_page.rs) can be copied.

## C. no UI for it (CLI/worker: Cosmos Index; Desktop's standalone exe)
```rust
galaxy_update::app_start("Index", env!("CARGO_PKG_VERSION"));      // main(), after argument early-exits
galaxy_update::mark_started_ok("Index");                           // once initialised (pipe listening, models loaded…)
// …work…
if galaxy_update::update_ready("Index", env!("CARGO_PKG_VERSION")).is_some() {
    galaxy_update::spawn_apply("Index", false, &[]);               // just before the process exits
}
```
Cosmos Taskbar's daily `--check-all` downloads its updates; they install the next time it exits.
For a process that runs on another thread (Desktop), mark after it has survived ~15 s.

## Cosmos Taskbar
- Once a day (and at start-up if the last check is > 24 h old), run
  `..\GalaxyUpdate\GalaxyUpdate.exe --check-all` with `CREATE_NO_WINDOW` (it applies the rules
  itself: AC power, unmetered, no gaming.flag, 24 h). It downloads updates for every app that has
  started once with the updater (`Updates\<App>\installed.json`) and updates itself.
- Read `%LOCALAPPDATA%\GalaxyStudio\Updates\ready.json`
  (`{"updated":ms,"apps":[{"app":"Video","name":"Cosmos Studio","version":"1.0.1","notes":"…","size":123}]}`;
  the file is deleted when nothing is waiting) to show "Updates ready" in the Now Bar.
- While downloading, `GalaxyUpdate` publishes `live\Update.json` (id `galaxy-update-download`,
  `"priority":"low"`, progress 0–1, no actions). Show it only when nothing else is active.

## GalaxyUpdate.exe 1.1: the window (for the per-app agents: nothing to change in your app)
- `GalaxyUpdate.exe` with no arguments opens the Cosmos Update window (single instance, class/AUMID
  `GalaxyStudio.Update`); every CLI flag works as before. It is a windowed exe now; the terminal front end is
  `GalaxyUpdate.com` (same folder). Apps keep spawning `GalaxyUpdate.exe --apply …` exactly as before.
- Built from `src/bin/GalaxyUpdate/` with the `gui` feature: **use `tools/build.sh`** (shared build lock,
  `--features gui`, key check). Without `gui` the bin is the old console helper (host tests). Apps that link the
  library never enable `gui`, so they get no winit code from this crate.
- To open it from your app (e.g. an "All updates" link): `..\GalaxyUpdate\GalaxyUpdate.exe` without arguments.
- Cosmos Taskbar badge: read `%LOCALAPPDATA%\GalaxyStudio\Update\status.json` (SUITE.md "Update status file").
- An app is treated as "has the updater built in" once it has called `mark_started_ok` (last_good.json): only then
  does the window watch a restart after installing (automatic rollback); other apps are just started again.
- 1.1.1: per-app agents, please embed VERSIONINFO from CARGO_PKG_VERSION (see apps/galaxy-update/build.rs, ~15 lines);
  until then Cosmos Update finds the version via `exe_version` (app_start literals, About text).
- New library pieces (additive): `exe_version` (detect/reconcile), `fetch_first_logged`, `lifecycle::record_installed`, `suite` (app list, row status), `sideload` (`Galaxy<App>.new.exe`), `winget`
  (parser), `status` (status.json), `transport::Web` + `web_candidates` + `fetch_first` (read-only HTTPS/HTTP to
  the same galaxy-studio folder, LAN first; since 1.3.0 compiled into every Windows app),
  `lifecycle::previous_kept`.

## Library API (crate `galaxy_update`)
```rust
app_start(app: &str, version: &str)                       // main(), after non-start early exits; may hand over to --rollback and exit
mark_started_ok(app: &str)                                 // after the first frame (Updater::frame does it)
should_check_now(forced: bool) -> bool                     // 24 h + AC + unmetered + no gaming.flag (+ auto on)
check(app, current_version) -> Result<Option<Release>>     // signed manifest from GitHub (or an own server)
download(&Release, |done, total| ..) -> Result<PathBuf>    // into Updates\<App>\<version>\, SHA-256 per file, resumable
staged(app) -> Option<Release>                             // newest complete download
update_ready(app, current_version) -> Option<Release>      // staged and newer than what runs
spawn_apply(app, restart: bool, restart_args: &[String]) -> bool
spawn_rollback(app) -> bool
Config::load()/save()                                      // update.json (github, host, lan_host, user, port, folder, key_file, https_base, channel, auto); private fields are empty by default
ui::Updater::{new, frame, chip, settings_card, on_exit, cancel_exit, ready, exit_intent, controller}   // feature "egui"
Controller::{new, set_waker, tick, ready, helper, can_roll_back, busy, status_line, checked_text, check_now,
             set_auto, set_channel, save_config, test_connection, find_web_folder, request(Exit), cancel_exit,
             on_exit, state_json, handle}                   // any toolkit
```

## Your own update server
The apps read GitHub (docs/UPDATES.md). To use a web server of your own instead, build with its name and your key.
`keys/update_public.key` in this folder belongs to this repository's updates; only its owner has the private half.

1. Run `GalaxyUpdate --publish … --local-root <empty folder>` once. It makes your signing key in
   `%LOCALAPPDATA%\GalaxyStudio\Publish\` and an `update_public.key` beside it. Back the key up and never share it.
2. Build the apps with both settings:

       COSMOS_UPDATE_HOST=updates.example.com COSMOS_UPDATE_KEY=/path/to/update_public.key tools/build-all.sh x64

3. The server only has to hand out files under `https://<host>/galaxy-studio/`. Publishing goes over SSH; the
   login for it is typed in on the publishing PC and is never part of a program.
