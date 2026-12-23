//! Icons our tray (trayhost.rs, tray.rs) didn't hear about. Apps tell the tray about an icon once,
//! when they add it. When the taskbar starts later it asks all apps to add theirs again, but some
//! never answer: programs running as administrator (Windows keeps the question from them), programs
//! that don't listen for it, and icons added in the moment Explorer's window was in front of ours.
//! - Our own list from last time (tray_icons.json, no names or texts of the icons) brings them back
//!   after an update or restart of the taskbar, with everything a click needs.
//! - While Explorer runs, Windows' own list of icons (HKCU\Control Panel\NotifyIconSettings, only
//!   read) says which programs have one, and Explorer says whether it is there right now. We ask
//!   these programs once more; what still doesn't answer is shown with the program's picture, and a
//!   click opens the program (Windows doesn't say how to open its menu).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, HSTRING, w};

use crate::tray::TrayIcon;
use crate::trayhost::icons;

static TARGET: AtomicIsize = AtomicIsize::new(0);
static BUSY: AtomicBool = AtomicBool::new(false);
/// The list from last time has been read: from now on ours may replace it.
static READY: AtomicBool = AtomicBool::new(false);
static LAST: AtomicU64 = AtomicU64::new(0);

fn tick() -> u64 { unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } }

// ------------------------------------------------------------------ our list from last time

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Saved { hwnd: isize, uid: u32, guid: Option<[u8; 16]>, cb: u32, version: u32, hidden: bool, hicon: isize, pid: u32, started: u64, exe: String }

fn path() -> std::path::PathBuf { crate::config::suite_dir().join("Taskbar").join("tray_icons.json") }

fn pid_of(h: isize) -> u32 { let mut pid = 0; unsafe { GetWindowThreadProcessId(HWND(h as _), Some(&mut pid)); } pid }

/// When a process started: tells it from a later one with the same number.
fn started(pid: u32) -> u64 {
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return 0 };
        let (mut c, mut e, mut k, mut u) = Default::default();
        let ok = GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u).is_ok();
        let _ = CloseHandle(p);
        if ok { (c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64 } else { 0 }
    }
}

/// Write the list when an icon came, went or changed how it is clicked (UI thread, cheap to repeat).
pub fn save() {
    if !READY.load(Ordering::Relaxed) { return; }
    let list: Vec<(isize, u32, Option<[u8; 16]>, u32, u32, bool, isize)> = icons().icons.iter().filter(|t| t.cb_msg != 0).map(|t| (t.hwnd, t.uid, t.guid, t.cb_msg, t.version, t.hidden, t.src)).collect();
    // (the picture is left out here: some icons change it all the time)
    let sig: Vec<_> = list.iter().map(|l| (l.0, l.1, l.3, l.4, l.5)).collect();
    static WRITTEN: Mutex<Option<Vec<(isize, u32, u32, u32, bool)>>> = Mutex::new(None);
    let mut w = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    if w.as_ref() == Some(&sig) { return; }
    *w = Some(sig);
    let v: Vec<Saved> = list.into_iter().map(|(hwnd, uid, guid, cb, version, hidden, hicon)| {
        let pid = pid_of(hwnd);
        Saved { hwnd, uid, guid, cb, version, hidden, hicon, pid, started: started(pid), exe: crate::tasks::process_path(pid).unwrap_or_default() }
    }).filter(|s| s.started != 0).collect();
    let (p, tmp) = (path(), path().with_extension("json.tmp"));
    if !serde_json::to_vec(&v).is_ok_and(|b| std::fs::write(&tmp, b).is_ok() && std::fs::rename(&tmp, &p).is_ok()) { crate::modules::log("tray: couldn't save the list of icons"); }
}

/// Is this still the same window of the same running program?
fn same(s: &Saved) -> bool { s.started != 0 && unsafe { IsWindow(Some(HWND(s.hwnd as _))) }.as_bool() && pid_of(s.hwnd) == s.pid && started(s.pid) == s.started }

fn known(l: &[TrayIcon], hwnd: isize, uid: u32, guid: Option<[u8; 16]>) -> bool {
    l.iter().any(|t| (t.hwnd == hwnd && t.uid == uid) || (guid.is_some() && t.guid == guid))
}

/// The same for our list (a function of its own, so that the lock is free again when it returns:
/// holding it while asking `there` would block both sides).
fn have(hwnd: isize, uid: u32, guid: Option<[u8; 16]>) -> bool { known(&icons().icons, hwnd, uid, guid) }

fn stem(exe: &str) -> String { std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() }

fn copy_icon(h: isize) -> isize { if h == 0 { 0 } else { unsafe { CopyIcon(HICON(h as _)) }.map(|c| c.0 as isize).unwrap_or(0) } }

/// Take back what didn't answer; returns the programs' names.
fn restore(list: Vec<Saved>, there: impl Fn(&Saved) -> bool) -> Vec<String> {
    let mut back = Vec::new();
    for s in list {
        if s.cb == 0 || have(s.hwnd, s.uid, s.guid) || !same(&s) || !there(&s) { continue; }
        let hicon = copy_icon(s.hicon);
        let mut t = icons();
        // (it may have answered just now)
        if known(&t.icons, s.hwnd, s.uid, s.guid) { continue; }
        back.push(stem(&s.exe));
        t.icons.push(TrayIcon { hwnd: s.hwnd, uid: s.uid, guid: s.guid, cb_msg: s.cb, version: s.version, tip: stem(&s.exe), hicon, src: s.hicon, hidden: s.hidden, rev: 0, found: true, exe: s.exe });
    }
    back
}

// ------------------------------------------------------------------ Windows' list

#[derive(Clone, Debug, PartialEq)]
struct Entry { exe: String, uid: u32, guid: Option<GUID>, tip: String }

fn value(k: HKEY, name: &str) -> Option<(u32, Vec<u8>)> {
    let n = HSTRING::from(name);
    let (mut kind, mut len) = (REG_VALUE_TYPE(0), 0u32);
    unsafe {
        if RegQueryValueExW(k, &n, None, Some(&mut kind), None, Some(&mut len)).is_err() || len > 1 << 16 { return None; }
        let mut b = vec![0u8; len as usize];
        RegQueryValueExW(k, &n, None, Some(&mut kind), Some(b.as_mut_ptr()), Some(&mut len)).is_ok().then(|| { b.truncate(len as usize); (kind.0, b) })
    }
}

fn text(v: Option<(u32, Vec<u8>)>) -> String {
    let Some((1 | 2, b)) = v else { return String::new() };
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&u)
}

/// "{6D809377-…}\App\App.exe" names a folder by its id.
fn full_path(p: &str, folder: impl Fn(&GUID) -> Option<String>) -> Option<String> {
    let Some(rest) = p.strip_prefix('{') else { return (!p.is_empty()).then(|| p.to_string()) };
    let (id, tail) = rest.split_once('}')?;
    Some(format!("{}{tail}", folder(&guid(id)?)?))
}

fn guid(s: &str) -> Option<GUID> {
    let h: String = s.chars().filter(|c| !matches!(c, '-' | '{' | '}')).collect();
    (h.len() == 32 && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u128::from_str_radix(&h, 16).ok().map(GUID::from_u128))?
}

fn known_folder(id: &GUID) -> Option<String> {
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// Every icon Windows knows, also of programs that don't run.
fn entries() -> Vec<Entry> {
    let mut out = Vec::new();
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"Control Panel\NotifyIconSettings"), None, KEY_READ, &mut root).is_err() { return out; }
        for i in 0..2000 {
            let mut name = [0u16; 256];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(root, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() { break; }
            let mut k = HKEY::default();
            if RegOpenKeyExW(root, windows::core::PCWSTR(name.as_ptr()), None, KEY_READ, &mut k).is_err() { continue; }
            let uid = value(k, "UID").filter(|v| v.1.len() >= 4).map(|v| u32::from_le_bytes([v.1[0], v.1[1], v.1[2], v.1[3]]));
            let g = match value(k, "IconGuid") { Some((3, b)) if b.len() == 16 => Some(guid_from(&b)), v => guid(&text(v)) }.filter(|g| *g != GUID::zeroed());
            if let Some(exe) = full_path(&text(value(k, "ExecutablePath")), known_folder) && (uid.is_some() || g.is_some()) {
                out.push(Entry { exe, uid: uid.unwrap_or(0), guid: g, tip: text(value(k, "InitialTooltip")) });
            }
            let _ = RegCloseKey(k);
        }
        let _ = RegCloseKey(root);
    }
    out
}

fn guid_from(b: &[u8]) -> GUID { GUID::from_values(u32::from_le_bytes([b[0], b[1], b[2], b[3]]), u16::from_le_bytes([b[4], b[5]]), u16::from_le_bytes([b[6], b[7]]), b[8..16].try_into().unwrap()) }
fn guid_bytes(g: &GUID) -> [u8; 16] {
    let mut o = [0u8; 16];
    o[..4].copy_from_slice(&g.data1.to_le_bytes()); o[4..6].copy_from_slice(&g.data2.to_le_bytes()); o[6..8].copy_from_slice(&g.data3.to_le_bytes()); o[8..].copy_from_slice(&g.data4);
    o
}

/// Does Explorer have this icon right now? (Never call it while holding `icons()`: the question goes
/// through our own tray window.)
fn there(hwnd: isize, uid: u32, guid: Option<GUID>) -> bool {
    let id = NOTIFYICONIDENTIFIER { cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: HWND(hwnd as _), uID: uid, guidItem: guid.unwrap_or(GUID::zeroed()) };
    unsafe { Shell_NotifyIconGetRect(&id) }.is_ok()
}

/// All top-level windows and the invisible "message only" ones, by program (lower case).
fn windows_by_exe() -> HashMap<String, Vec<isize>> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL { unsafe { (*(l.0 as *mut Vec<isize>)).push(h.0 as isize); } true.into() }
    let mut all: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        let mut prev = None;
        for _ in 0..20_000 {
            match FindWindowExW(Some(HWND_MESSAGE), prev, None, None) { Ok(h) if !h.is_invalid() => { all.push(h.0 as isize); prev = Some(h); } _ => break }
        }
    }
    let mut paths: HashMap<u32, String> = HashMap::new();
    let mut out: HashMap<String, Vec<isize>> = HashMap::new();
    for h in all {
        let pid = pid_of(h);
        let p = paths.entry(pid).or_insert_with(|| crate::tasks::process_path(pid).unwrap_or_default().to_lowercase());
        if !p.is_empty() { out.entry(p.clone()).or_default().push(h); }
    }
    out
}

struct Missing { hwnd: isize, uid: u32, guid: Option<[u8; 16]>, exe: String, tip: String }

/// Icons Explorer has right now and we don't.
fn missing() -> Vec<Missing> {
    let mut list = entries();
    let own = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    // (Explorer's own icons, like "Safely remove hardware", only work inside it)
    list.retain(|e| { let l = e.exe.to_lowercase(); l != own && !l.ends_with(r"\explorer.exe") });
    if list.is_empty() { return Vec::new(); }
    let wins = windows_by_exe();
    let mut out: Vec<Missing> = Vec::new();
    for e in list {
        let Some(hs) = wins.get(&e.exe.to_lowercase()) else { continue };
        let g = e.guid.map(|g| guid_bytes(&g));
        if let Some(g) = e.guid {
            if !have(0, u32::MAX, guid_bytes(&g).into()) && there(0, 0, Some(g)) { out.push(Missing { hwnd: hs[0], uid: e.uid, guid: Some(guid_bytes(&g)), exe: e.exe, tip: e.tip }); }
            continue;
        }
        for &h in hs {
            if have(h, e.uid, g) || out.iter().any(|m| m.hwnd == h && m.uid == e.uid) { continue; }
            if there(h, e.uid, None) { out.push(Missing { hwnd: h, uid: e.uid, guid: None, exe: e.exe.clone(), tip: e.tip.clone() }); }
        }
    }
    out
}

/// The question for the icons again, to these programs only and also to windows a broadcast skips.
fn ask(exes: &[String]) {
    let msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let wins = windows_by_exe();
    for h in exes.iter().filter_map(|e| wins.get(&e.to_lowercase())).flatten() { unsafe { let _ = SendNotifyMessageW(HWND(*h as _), msg, WPARAM(0), LPARAM(0)); } }
}

// ------------------------------------------------------------------ when

fn look(first: bool) {
    let shell = crate::shellmode::active();
    if first {
        let list: Vec<Saved> = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let n = list.len();
        // with Explorer: only what is really there (when it answers that question at all)
        let sure = shell || !{ let l: Vec<_> = icons().icons.iter().map(|t| (t.hwnd, t.uid, t.guid)).collect(); l.iter().any(|t| there(t.0, t.1, t.2.map(|g| guid_from(&g)))) };
        let back = restore(list, |s| sure || there(s.hwnd, s.uid, s.guid.map(|g| guid_from(&g))));
        if n > 0 { crate::modules::log(&format!("tray: {} of {n} icons from last time didn't answer and were taken back: {}", back.len(), back.join(", "))); }
        READY.store(true, Ordering::Relaxed);
        changed();
    }
    if shell || !crate::trayhost::on() { return; }
    let m = missing();
    if m.is_empty() { return; }
    let mut exes: Vec<String> = m.iter().map(|m| m.exe.clone()).collect();
    exes.sort(); exes.dedup();
    ask(&exes);
    std::thread::sleep(Duration::from_millis(1500));
    let still = missing();
    crate::modules::log(&format!("tray: Explorer has {} icons we didn't hear of; after asking again {} are left: {}", m.len(), still.len(), still.iter().map(|m| stem(&m.exe)).collect::<Vec<_>>().join(", ")));
    {
        let mut t = icons();
        for m in still {
            if known(&t.icons, m.hwnd, m.uid, m.guid) { continue; }
            let tip = if m.tip.trim().is_empty() { stem(&m.exe) } else { m.tip };
            t.icons.push(TrayIcon { hwnd: m.hwnd, uid: m.uid, guid: m.guid, cb_msg: 0, version: 0, tip, hicon: 0, src: 0, hidden: false, rev: 0, found: true, exe: m.exe });
        }
    }
    changed();
}

fn changed() { unsafe { let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), crate::trayhost::WM_TRAY, WPARAM(0), LPARAM(0)); } }

fn go(waits: &'static [u64], first: bool) {
    if BUSY.swap(true, Ordering::SeqCst) { return; }
    let r = std::thread::Builder::new().name("tray-find".into()).spawn(move || {
        crate::power::eco_thread();
        for (i, w) in waits.iter().enumerate() {
            std::thread::sleep(Duration::from_millis(*w));
            // (a bug in here must not cost more than the missing icons)
            if std::panic::catch_unwind(|| look(first && i == 0)).is_err() { crate::modules::log("tray: looking for missing icons failed"); }
        }
        LAST.store(tick(), Ordering::Relaxed);
        BUSY.store(false, Ordering::SeqCst);
    });
    if r.is_err() { BUSY.store(false, Ordering::SeqCst); }
}

/// Once, when the taskbar has started: after the apps had time to answer, and again when a slow
/// sign-in is over.
pub fn start(target: HWND) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    if !crate::modules::safe() { go(&[7000, 60_000], true); }
}

/// The hidden icons are being opened: look again, if that is a while ago.
pub fn again() { if READY.load(Ordering::Relaxed) && tick().saturating_sub(LAST.load(Ordering::Relaxed)) > 10_000 { go(&[0], false); } }

/// A click on an icon whose menu we can't reach: its window to the front, else start it (most
/// programs then show the window of the one already running).
pub fn open(hwnd: isize, exe: &str) {
    let pid = pid_of(hwnd);
    let win = windows_by_exe().remove(&exe.to_lowercase()).unwrap_or_default().into_iter().find(|&h| {
        let h = HWND(h as _);
        pid_of(h.0 as isize) == pid && unsafe { IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 && GetWindow(h, GW_OWNER).unwrap_or_default().is_invalid() }
    });
    match win { Some(h) => { crate::shell::activate(HWND(h as _)); } None => crate::shell::run(exe, "") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> isize { unsafe { CreateWindowExW(Default::default(), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None) }.unwrap().0 as isize }

    fn message(kind: u32, hwnd: isize, uid: u32, flags: u32, cb: u32) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        for (o, v) in [(0, 0x34753423), (4, kind), (8, 956), (12, hwnd as u32), (16, uid), (20, flags), (24, cb)] { b[o..o + 4].copy_from_slice(&u32::to_le_bytes(v)); }
        b
    }

    fn send(b: &[u8], copy: bool) -> isize {
        let c = windows::Win32::System::DataExchange::COPYDATASTRUCT { dwData: 1, cbData: b.len() as u32, lpData: b.as_ptr() as _ };
        icons().on_copydata(&c, copy).0.0
    }

    // one test: the icons are one list for the whole program
    #[test]
    fn icons_come_back_and_answer_normally_afterwards() {
        let (h, pid) = (window(), std::process::id());
        let s = Saved { hwnd: h, uid: 7, guid: None, cb: 0x8001, version: 4, hidden: false, hicon: 0, pid, started: started(pid), exe: r"C:\A\Companion.exe".into() };
        assert!(s.started != 0);
        // another program, a window that is gone, one Explorer doesn't have
        let other = Saved { uid: 8, started: s.started + 1, ..s.clone() };
        let gone = Saved { uid: 9, hwnd: 0x7fff_fff0, ..s.clone() };
        let not_there = Saved { uid: 10, ..s.clone() };
        assert_eq!(restore(vec![s.clone(), other, gone, not_there], |s| s.uid != 10), ["Companion"]);
        assert!(restore(vec![s.clone()], |_| true).is_empty()); // not twice
        { let t = icons(); let v = t.shown(); assert_eq!((v.len(), t.icons[v[0]].cb_msg, t.icons[v[0]].version), (1, 0x8001, 4)); }
        // it adds its icon after all: fine also in Cosmos Shell, where a second "add" is refused
        assert_eq!(send(&message(0, h, 7, 1, 0x9000), false), 1);
        assert_eq!(send(&message(0, h, 7, 1, 0x9000), false), 0);
        { let t = icons(); assert_eq!((t.icons.len(), t.icons[0].cb_msg, t.icons[0].found), (1, 0x9000, false)); }
        // one we only know from Windows' list is shown, learns its message and goes when it is removed
        icons().icons.push(TrayIcon { hwnd: h, uid: 11, guid: None, cb_msg: 0, version: 0, tip: "x".into(), hicon: 0, src: 0, hidden: false, rev: 0, found: true, exe: "x.exe".into() });
        assert_eq!(icons().shown().len(), 2);
        assert_eq!(send(&message(1, h, 11, 1, 0x8002), true), 1);
        { let t = icons(); assert_eq!((t.icons.len(), t.icons[1].cb_msg), (2, 0x8002)); }
        send(&message(2, h, 11, 0, 0), true);
        send(&message(2, h, 7, 0, 0), true);
        assert!(icons().icons.is_empty());
        unsafe { let _ = DestroyWindow(HWND(h as _)); }
    }

    #[test]
    fn windows_list_is_understood() {
        let f = |g: &GUID| (*g == GUID::from_u128(0x6D809377_6AF0_444B_8957_A3773F02200E)).then(|| r"C:\Program Files".to_string());
        assert_eq!(full_path(r"{6D809377-6AF0-444B-8957-A3773F02200E}\A\B.exe", f).as_deref(), Some(r"C:\Program Files\A\B.exe"));
        assert_eq!(full_path(r"{00000000-6AF0-444B-8957-A3773F02200E}\A.exe", f), None);
        assert_eq!(full_path(r"D:\Games\C.exe", f).as_deref(), Some(r"D:\Games\C.exe"));
        assert_eq!(full_path("", f), None);
        let g = guid("{6D809377-6AF0-444B-8957-A3773F02200E}").unwrap();
        assert_eq!(guid_from(&guid_bytes(&g)), g);
        assert_eq!(guid("nonsense"), None);
        assert_eq!(text(Some((1, vec![65, 0, 66, 0, 0, 0]))), "AB");
        assert_eq!(text(Some((4, vec![1, 0, 0, 0]))), "");
    }

    #[test]
    fn hidden_windows_are_found_by_program() {
        let h = window();
        let m = unsafe { CreateWindowExW(Default::default(), w!("STATIC"), w!(""), Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) }.unwrap().0 as isize;
        let me = crate::tasks::process_path(std::process::id()).unwrap().to_lowercase();
        let l = windows_by_exe().remove(&me).unwrap();
        assert!(l.contains(&h) && l.contains(&m));
        unsafe { let _ = DestroyWindow(HWND(h as _)); let _ = DestroyWindow(HWND(m as _)); }
    }
}
