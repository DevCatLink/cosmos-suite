//! GalaxyDesktop.exe: runs the desktop (the `galaxy_desktop` library) in its own process.
//!
//! Arguments: `--settings` open Settings, `--edit` start edit mode, `--restore` put the Windows
//! desktop back (works with or without a running desktop), `--quit`, `--perf` write perf.jsonl.
//! A second start forwards its command to the running desktop.

#![windows_subsystem = "windows"]

fn main() {
    let has = |a: &str| std::env::args().any(|x| x == a);
    if has("--restore") {
        if !galaxy_desktop::send_command(galaxy_desktop::CMD_RESTORE) { galaxy_desktop::restore_offline(); }
        galaxy_desktop::message("The Windows desktop is back to normal (Explorer's icons and your wallpaper).", false);
        return;
    }
    if has("--quit") { galaxy_desktop::send_command(galaxy_desktop::CMD_QUIT); return; }
    let cmd = if has("--edit") { Some(galaxy_desktop::CMD_EDIT) } else if has("--settings") { Some(galaxy_desktop::CMD_SETTINGS) } else { None };
    if let Some(c) = cmd && galaxy_desktop::send_command(c) { return; }
    // Cosmos Update (INTEGRATION.md recipe C): count this start; a version that fails twice is rolled back
    const APP: &str = "Desktop";
    galaxy_update::app_start(APP, env!("CARGO_PKG_VERSION"));
    let _ = unsafe { windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Desktop")) };
    let h = galaxy_desktop::run(None);
    if !h.is_owner() { return; }
    // the desktop runs on its own thread: it "started fine" once it has survived 15 s
    let _ = std::thread::Builder::new().name("upd-mark".into()).spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(15));
        galaxy_update::mark_started_ok(APP);
    });
    if let Some(c) = cmd { std::thread::sleep(std::time::Duration::from_millis(400)); galaxy_desktop::send_command(c); }
    h.join();
    // an update Cosmos Taskbar downloaded installs now that we've quit (unless Settings → Updates did it)
    if !galaxy_desktop::update_handled() && galaxy_update::update_ready(APP, env!("CARGO_PKG_VERSION")).is_some() {
        galaxy_update::spawn_apply(APP, false, &[]);
    }
}
