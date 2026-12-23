//! Cosmos Update from the taskbar: once a day (the library's rules: AC power, unmetered, no game
//! running, 24 h since the last check) run `GalaxyUpdate.exe --check-all` in the background, then
//! read `Updates\ready.json` for the Control Center footer and a low-priority Now Bar item.
//! Installing stays in GalaxyUpdate.exe (`spawn_apply`), a separate process by design.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_UPDATES: u32 = WM_APP + 32;
pub const APP_ID: &str = "Taskbar";

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct ReadyApp { pub app: String, #[serde(default)] pub name: String, #[serde(default)] pub version: String }

#[derive(Default, serde::Deserialize)]
struct Ready { #[serde(default)] apps: Vec<ReadyApp> }

pub fn ready() -> Vec<ReadyApp> {
    let p = crate::config::suite_dir().join("Updates").join("ready.json");
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Ready>(&b).ok()).map(|r| r.apps).unwrap_or_default()
}

/// Run the daily check if the rules allow (cheap to call; e.g. at start and every few hours).
pub fn maybe_check(bar: HWND) {
    let Some(exe) = crate::config::sibling_exe("GalaxyUpdate") else { return };
    let b = bar.0 as isize;
    std::thread::Builder::new().name("update-check".into()).spawn(move || {
        crate::power::eco_thread();
        if !galaxy_update::should_check_now(false) { return; }
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(mut c) = std::process::Command::new(exe).arg("--check-all").creation_flags(CREATE_NO_WINDOW).spawn() {
            let _ = c.wait();
        }
        unsafe { let _ = PostMessageW(Some(HWND(b as _)), WM_UPDATES, WPARAM(0), LPARAM(0)); }
    }).ok();
}

/// "Updates ready": install the taskbar's own update now (it restarts itself), the rest from
/// Cosmos Settings → Updates.
pub fn install(apps: &[ReadyApp]) -> bool {
    if apps.iter().any(|a| a.app == APP_ID) { return galaxy_update::spawn_apply(APP_ID, true, &[]); }
    if let Some(e) = crate::config::sibling_exe("GalaxySettings") { let _ = std::process::Command::new(e).arg("--updates").spawn(); }
    false
}
