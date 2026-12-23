//! `GalaxyUpdate --tray`: the background checker, started at sign-in when "Check for updates in the
//! background" is on (HKCU Run entry). No window, no polling: it sleeps on two kernel events (quit,
//! network address changed) and wakes at most every 30 minutes to look at the clock. Every 6 hours,
//! and shortly after the network changes, it checks the server (and winget, only on mains power and
//! not on phone data), writes status.json for the taskbar, and posts one notification
//! "3 updates available" when the set of updates is new. It never downloads or installs anything.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::IO::OVERLAPPED;
use windows::Win32::System::Threading::*;
use windows::core::HSTRING;

use galaxy_update::paths::{self, Paths};
use galaxy_update::{status, sys};

use crate::gui::ops;
use crate::rows::{self, Inputs};
use crate::gui::work;

const EVERY: u64 = 6 * 3600;
/// Wait after sign-in before the first check (sign-in is busy enough).
const AFTER_SIGN_IN: Duration = Duration::from_secs(90);
/// After the network changes: let it settle, and not more than once per 10 minutes.
const AFTER_NETWORK: Duration = Duration::from_secs(30);
const NETWORK_MIN_GAP: u64 = 600;
const NAP: Duration = Duration::from_secs(30 * 60);

#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct TrayState { last_attempt: u64, notified: String, /** The version of the checker that runs. */ version: String }

/// The running checker is another version than this program (a new build was put in place by hand).
pub fn outdated(p: &Paths) -> bool {
    let st: TrayState = paths::read_json(&state_file(p)).unwrap_or_default();
    ops::tray_running() && st.version != env!("CARGO_PKG_VERSION")
}

fn state_file(p: &Paths) -> std::path::PathBuf { status::dir(p).join("tray.json") }

/// Single instance per session: the mutex is held for the process's lifetime. A new checker started
/// while an old one is quitting (after an update) waits a moment for it.
fn single_instance() -> Option<HANDLE> {
    unsafe {
        let m = CreateMutexW(None, true, &HSTRING::from(ops::TRAY_MUTEX)).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let w = WaitForSingleObject(m, 5000);
            if w != WAIT_OBJECT_0 && w != WAIT_ABANDONED { let _ = CloseHandle(m); return None; }
        }
        Some(m)
    }
}

pub fn run() -> i32 {
    let Some(_mutex) = single_instance() else { return 0 };
    let p = Paths::system();
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    ops::register_runtime(&status::dir(&p));
    galaxy_update::lifecycle::recover_all(&p);
    sys::eco_thread();
    unsafe { let _ = SetPriorityClass(GetCurrentProcess(), IDLE_PRIORITY_CLASS); }
    let quit = unsafe { CreateEventW(None, true, false, &HSTRING::from(ops::TRAY_QUIT)) }.ok();
    // a quit signal still lying around was for the checker before us (we own the mutex now)
    if let Some(q) = quit { unsafe { let _ = ResetEvent(q); } }
    let net = unsafe { CreateEventW(None, false, false, None) }.ok();
    let (Some(quit), Some(net)) = (quit, net) else { return 1 };
    let mut ov = OVERLAPPED { hEvent: net, ..Default::default() };
    let arm = |ov: &mut OVERLAPPED| unsafe {
        let mut h = HANDLE::default();
        let _ = windows::Win32::NetworkManagement::IpHelper::NotifyAddrChange(&mut h, ov);
    };
    arm(&mut ov);

    let mut st: TrayState = paths::read_json(&state_file(&p)).unwrap_or_default();
    st.version = env!("CARGO_PKG_VERSION").into();
    let _ = paths::write_json(&state_file(&p), &st);
    let last = last_done(&p, &st);
    let mut due = if paths::now_secs().saturating_sub(last) >= EVERY { Instant::now() + AFTER_SIGN_IN }
        else { Instant::now() + Duration::from_secs(EVERY - paths::now_secs().saturating_sub(last)) };
    loop {
        let wait = due.saturating_duration_since(Instant::now()).min(NAP);
        let r = unsafe { WaitForMultipleObjects(&[quit, net], false, wait.as_millis() as u32) };
        if r == WAIT_OBJECT_0 { break; }
        if r.0 == WAIT_OBJECT_0.0 + 1 {
            arm(&mut ov);
            if paths::now_secs().saturating_sub(st.last_attempt) >= NETWORK_MIN_GAP { due = due.min(Instant::now() + AFTER_NETWORK); }
            continue;
        }
        if r != WAIT_TIMEOUT { std::thread::sleep(Duration::from_secs(60)); continue; }
        // the clock is what counts (a sleeping laptop doesn't run timers)
        let since = paths::now_secs().saturating_sub(last_done(&p, &st));
        if Instant::now() < due && since < EVERY { continue; }
        if p.gaming_flag().exists() { due = Instant::now() + Duration::from_secs(1800); continue; }
        check(&p, &mut st);
        due = Instant::now() + Duration::from_secs(EVERY);
    }
    unsafe { let _ = CloseHandle(net); let _ = CloseHandle(quit); }
    0
}

/// The last full check: ours, or one the window or `--check-all` did (they write status.json too).
fn last_done(p: &Paths, st: &TrayState) -> u64 { st.last_attempt.max(status::read(p).map(|s| s.checked_at).unwrap_or(0)) }

fn check(p: &Paths, st: &mut TrayState) {
    st.last_attempt = paths::now_secs();
    let _ = paths::write_json(&state_file(p), st);
    let root = rows::root();
    let (manifest, error) = match work::fetch(p, false) {
        Ok((m, _, _)) => (m, None),
        Err(galaxy_update::Error::BadSignature) => (None, Some("Signature check failed: the update list isn't signed with your key.".to_string())),
        Err(e) => (None, Some(e.to_string())),
    };
    let ok = error.is_none();
    rows::reconcile_versions(p, &root, manifest.as_ref());
    work::sync_start_menu(p, &root);
    let verified = work::verify_sideloads(p, &root, manifest.as_ref());
    let rows = rows::compute(p, &root, &Inputs { manifest: manifest.as_ref(), checked: ok, signature_failed: false, verified: &verified, running: None });
    // other apps: winget refreshes its catalogue (downloads), so only plugged in and not on phone data
    let other = if sys::on_ac() && !sys::metered() {
        let mut no_flag = false;
        work::list_packages(&mut no_flag, true).ok().map(|l| work::other_status(&l))
    } else { None };
    let at = other.is_some().then(paths::now_secs);
    let s = rows::write_status(p, &rows, other, at, error);
    if !ok || s.updates_available == 0 { return; }
    // only when something turned up that wasn't announced yet (installing some doesn't re-announce the rest)
    let fp = s.fingerprint();
    let told: std::collections::HashSet<&str> = st.notified.split('|').collect();
    if fp.split('|').all(|e| told.contains(e)) { return; }
    let names: Vec<&str> = s.apps.iter().map(|a| a.name.as_str()).collect();
    let body = match names.len() {
        1 => names[0].to_string(),
        2 => format!("{} and {}", names[0], names[1]),
        n => format!("{}, {} and {} more", names[0], names[1], n - 2),
    };
    if ops::notify(&s.headline(), &body) {
        st.notified = fp;
        let _ = paths::write_json(&state_file(p), st);
    }
}
