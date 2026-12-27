//! Windows' own notifications through UserNotificationListener. A desktop app may read the list
//! without package identity; only the change event is refused then ("Element not found"). So the
//! list is re-read when Windows' shell announces a change (WNF state names, undocumented but
//! unchanged since Windows 10), when its banner window appears, when our panel opens, and once a
//! minute in case all of that stops working after a Windows update.
//! Runs on its own MTA thread (the WinRT async calls block there, never on the UI thread).

use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, ToastNotificationManager, UserNotification};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, PCSTR, w};

use crate::toast_logic::{Call, MESSENGER};

#[derive(Clone, Debug, PartialEq)]
pub struct WinNotif { pub id: u32, pub app: String, pub aumid: String, pub title: String, pub text: String, pub time_100ns: i64 }

#[derive(Clone, Debug, PartialEq)]
pub enum Access { Unknown, Unavailable, Denied, Allowed }

pub struct Shared { pub access: Access, pub list: Vec<WinNotif>, pub fresh: Vec<u32>, pub calls: Vec<(u32, Call)>, primed: bool, next_local: u32 }

/// Ids from here on are our own entries (tray balloons in shell mode), unknown to Windows.
const LOCAL: u32 = 0x8000_0000;

enum Cmd { Refresh, Remove(u32), Open(WinNotif) }

pub struct WinNotifs { pub shared: Arc<Mutex<Shared>>, tx: Sender<Cmd>, notify: isize, msg: u32 }

/// For the triggers outside this module (WNF callback, WinEvent hook).
static TRIGGER: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);

/// Something about Windows' notifications changed: read the list again.
pub fn trigger() { if let Ok(t) = TRIGGER.lock() && let Some(t) = &*t { let _ = t.send(Cmd::Refresh); } }

impl WinNotifs {
    pub fn start(notify: HWND, msg: u32) -> Self {
        let shared = Arc::new(Mutex::new(Shared { access: Access::Unknown, list: Vec::new(), fresh: Vec::new(), calls: Vec::new(), primed: false, next_local: LOCAL }));
        let (tx, rx) = channel::<Cmd>();
        *TRIGGER.lock().unwrap() = Some(tx.clone());
        let (sh, target, tx2) = (shared.clone(), notify.0 as isize, tx.clone());
        std::thread::Builder::new().name("win-notifications".into()).spawn(move || {
            crate::power::eco_thread();
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let post = move || unsafe { let _ = PostMessageW(Some(HWND(target as _)), msg, WPARAM(0), LPARAM(0)); };
            let give_up = |a: Access, why: String| { crate::modules::log(&format!("notifications: Windows' list is not available ({why})")); sh.lock().unwrap().access = a; post(); };
            let listener = match UserNotificationListener::Current() {
                Ok(l) => l,
                Err(e) => return give_up(Access::Unavailable, e.to_string()),
            };
            match listener.RequestAccessAsync().and_then(|op| op.join()) {
                Ok(UserNotificationListenerAccessStatus::Allowed) => {}
                Ok(s) => return give_up(Access::Denied, format!("access {}", s.0)),
                Err(e) => return give_up(Access::Denied, e.to_string()),
            }
            sh.lock().unwrap().access = Access::Allowed;
            let t = tx2.clone();
            let event = listener.NotificationChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Cmd::Refresh); Ok(()) })).is_ok();
            let wnf = !event && subscribe_wnf();
            crate::modules::log(&format!("notifications: reading Windows' list, live updates by {}", if event { "event" } else if wnf { "shell state" } else { "banner window and timer" }));
            post();
            let _ = tx2.send(Cmd::Refresh);
            // after a change, one more look: the announcement can come before the list has it
            let mut again = false;
            let mut failed = false;
            loop {
                let c = match rx.recv_timeout(if again { Duration::from_millis(400) } else { Duration::from_secs(60) }) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                match c {
                    Some(Cmd::Remove(id)) => { let _ = listener.RemoveNotification(id); continue; }
                    Some(Cmd::Open(n)) => { open(&n); let _ = listener.RemoveNotification(n.id); continue; }
                    Some(Cmd::Refresh) => again = true,
                    None => again = false,
                }
                // Windows makes its banner window for the first notification: hide it before it shows
                crate::wintoast::look();
                let v = match listener.GetNotificationsAsync(NotificationKinds::Toast).and_then(|op| op.join()) {
                    Ok(v) => { failed = false; v }
                    Err(e) => { if !std::mem::replace(&mut failed, true) { crate::modules::log(&format!("notifications: reading failed ({e})")); } continue; }
                };
                let mut list: Vec<WinNotif> = v.into_iter().filter_map(|n| read(&n)).collect();
                // (looked up without the lock: the bar may be waiting for it)
                let new: Vec<WinNotif> = {
                    let s = sh.lock().unwrap();
                    list.iter().filter(|n| s.primed && n.aumid.eq_ignore_ascii_case(MESSENGER) && !s.list.iter().any(|o| o.id == n.id)).cloned().collect()
                };
                let calls: Vec<(u32, Call)> = new.iter().filter_map(|n| Some((n.id, ringing(n)?))).collect();
                let changed = {
                    let mut s = sh.lock().unwrap();
                    s.calls.retain(|c| list.iter().any(|n| n.id == c.0));
                    s.calls.extend(calls);
                    let fresh: Vec<u32> = list.iter().filter(|n| !s.list.iter().any(|o| o.id == n.id)).map(|n| n.id).collect();
                    list.extend(s.list.iter().filter(|n| n.id >= LOCAL).cloned());
                    list.sort_by_key(|n| -n.time_100ns);
                    let changed = list != s.list || !s.primed;
                    // the first read only fills the list; banners are for what arrives later
                    if s.primed { s.fresh.extend(fresh); }
                    s.primed = true;
                    s.list = list;
                    changed
                };
                if changed { post(); }
            }
        }).ok();
        WinNotifs { shared, tx, notify: notify.0 as isize, msg }
    }

    pub fn allowed(&self) -> bool { self.shared.lock().unwrap().access == Access::Allowed }
    pub fn refresh(&self) { let _ = self.tx.send(Cmd::Refresh); }
    pub fn remove(&self, id: u32) {
        self.shared.lock().unwrap().list.retain(|n| n.id != id);
        if id < LOCAL { let _ = self.tx.send(Cmd::Remove(id)); }
    }
    /// The notification was clicked: do what Windows would (its link, or its app), then drop it.
    pub fn open(&self, id: u32) {
        let n = { let mut s = self.shared.lock().unwrap(); s.list.iter().position(|n| n.id == id).map(|i| s.list.remove(i)) };
        if let Some(n) = n && id < LOCAL { let _ = self.tx.send(Cmd::Open(n)); }
    }
    /// A notification Windows doesn't know (a tray balloon while there is no Explorer).
    pub fn push_local(&self, app: String, title: String, text: String) {
        {
            let mut s = self.shared.lock().unwrap();
            let id = s.next_local;
            s.next_local = s.next_local.checked_add(1).unwrap_or(LOCAL);
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.as_millis() as i64 + 11_644_473_600_000) * 10_000).unwrap_or(0);
            s.list.insert(0, WinNotif { id, app, aumid: String::new(), title, text, time_100ns: t });
            s.fresh.push(id);
        }
        unsafe { let _ = PostMessageW(Some(HWND(self.notify as _)), self.msg, WPARAM(0), LPARAM(0)); }
    }
}

/// How Windows sees the main notification switch right now (for the log): 0 = on, 1 = off for
/// this app, 2 = off for the user, 3 = group policy, 4 = manifest.
pub fn windows_setting() -> i32 {
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from("GalaxyStudio.Taskbar")).and_then(|n| n.Setting()).map(|s| s.0).unwrap_or(-1)
}

// ---- live updates without package identity

type WnfCallback = unsafe extern "system" fn(u64, u32, *const core::ffi::c_void, *const core::ffi::c_void, *const core::ffi::c_void, u32) -> i32;
type Subscribe = unsafe extern "system" fn(*mut *mut core::ffi::c_void, u64, u32, WnfCallback, *const core::ffi::c_void, *const core::ffi::c_void, u32, u32) -> i32;

unsafe extern "system" fn on_wnf(_: u64, _: u32, _: *const core::ffi::c_void, _: *const core::ffi::c_void, _: *const core::ffi::c_void, _: u32) -> i32 {
    // on one of Windows' pool threads: only pass it on, and never unwind into Windows
    let _ = std::panic::catch_unwind(trigger);
    0
}

fn proc(dll: windows::core::PCWSTR, name: &[u8]) -> Option<usize> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    unsafe { GetProcAddress(LoadLibraryExW(dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?, PCSTR(name.as_ptr())).map(|f| f as usize) }
}

/// The shell publishes these when a toast arrives and when the kept notifications change.
fn subscribe_wnf() -> bool {
    const TOAST_PUBLISHED: u64 = 0x0D83_063E_A3BD_0035;
    const NOTIFICATIONS: u64 = 0x0D83_063E_A3BC_1035;
    let Some(f) = proc(w!("ntdll.dll"), b"RtlSubscribeWnfStateChangeNotification\0") else { return false };
    let f: Subscribe = unsafe { std::mem::transmute(f) };
    let mut any = false;
    for name in [TOAST_PUBLISHED, NOTIFICATIONS] {
        // kept for the life of the process: never unsubscribed
        let mut sub = std::ptr::null_mut();
        any |= unsafe { f(&mut sub, name, 0, on_wnf, std::ptr::null(), std::ptr::null(), 0, 0) } >= 0;
    }
    any
}

/// Is this one of Messenger's a ringing call? Windows' database can have it a moment later than the
/// list; if it never does, it is shown like a message.
fn ringing(n: &WinNotif) -> Option<Call> {
    for wait in [0, 60, 120, 200] {
        if wait > 0 { std::thread::sleep(Duration::from_millis(wait)); }
        if let Some(x) = toast_xml(&n.aumid).into_iter().find(|x| crate::toast_logic::is_toast(x, &n.title, &n.text)) { return crate::toast_logic::call(&x); }
    }
    crate::modules::log("notifications: a Messenger notification isn't in Windows' database; shown as a message");
    None
}

// ---- opening a clicked notification

fn open(n: &WinNotif) {
    let link = toast_xml(&n.aumid).into_iter().find(|x| crate::toast_logic::is_toast(x, &n.title, &n.text)).and_then(|x| crate::toast_logic::launch_link(&x));
    // (never the link itself in the log: it can carry private data)
    let how = if link.is_some() { "its link" } else { "its app" };
    crate::modules::log(&format!("notifications: clicked one from {}, opening {how}", n.aumid));
    match link {
        Some(l) => crate::shell::open_path(&l),
        None => if !n.aumid.is_empty() { crate::shell::launch(Some(&n.aumid), None); }
    }
}

/// The XML of this app's kept toasts, newest first, from the user's own notification database.
/// The listener API doesn't hand out a toast's launch link. Opened read-only, only on a click;
/// any surprise (another schema after a Windows update) just means the app is started instead.
fn toast_xml(aumid: &str) -> Vec<String> {
    use core::ffi::c_void;
    type P = *mut c_void;
    if aumid.is_empty() { return Vec::new(); }
    let Some(dir) = std::env::var_os("LOCALAPPDATA") else { return Vec::new() };
    let path = std::path::PathBuf::from(dir).join(r"Microsoft\Windows\Notifications\wpndatabase.db");
    if !path.is_file() { return Vec::new(); }
    let cstr = |s: &str| std::ffi::CString::new(s).ok();
    let (Some(path), Some(id)) = (cstr(&path.to_string_lossy()), cstr(aumid)) else { return Vec::new() };
    const SQL: &[u8] = b"SELECT n.Payload FROM Notification n JOIN NotificationHandler h ON n.HandlerId = h.RecordId WHERE n.Type = 'toast' AND h.PrimaryId = ?1 COLLATE NOCASE ORDER BY n.ArrivalTime DESC LIMIT 50\0";
    let f = |n: &[u8]| proc(w!("winsqlite3.dll"), n);
    let (Some(open), Some(close), Some(busy), Some(prepare), Some(bind), Some(step), Some(blob), Some(bytes), Some(finalize)) = (
        f(b"sqlite3_open_v2\0"), f(b"sqlite3_close\0"), f(b"sqlite3_busy_timeout\0"), f(b"sqlite3_prepare_v2\0"), f(b"sqlite3_bind_text\0"),
        f(b"sqlite3_step\0"), f(b"sqlite3_column_blob\0"), f(b"sqlite3_column_bytes\0"), f(b"sqlite3_finalize\0")) else { return Vec::new() };
    let mut out = Vec::new();
    unsafe {
        // (Windows' build of SQLite uses stdcall, which is the one convention on ARM64 and x64)
        let open: extern "system" fn(*const i8, *mut P, i32, *const i8) -> i32 = std::mem::transmute(open);
        let close: extern "system" fn(P) -> i32 = std::mem::transmute(close);
        let busy: extern "system" fn(P, i32) -> i32 = std::mem::transmute(busy);
        let prepare: extern "system" fn(P, *const i8, i32, *mut P, *mut *const i8) -> i32 = std::mem::transmute(prepare);
        let bind: extern "system" fn(P, i32, *const i8, i32, isize) -> i32 = std::mem::transmute(bind);
        let step: extern "system" fn(P) -> i32 = std::mem::transmute(step);
        let blob: extern "system" fn(P, i32) -> *const u8 = std::mem::transmute(blob);
        let bytes: extern "system" fn(P, i32) -> i32 = std::mem::transmute(bytes);
        let finalize: extern "system" fn(P) -> i32 = std::mem::transmute(finalize);
        let mut db: P = std::ptr::null_mut();
        if open(path.as_ptr(), &mut db, 1 /* SQLITE_OPEN_READONLY */, std::ptr::null()) == 0 {
            busy(db, 300);
            let mut st: P = std::ptr::null_mut();
            if prepare(db, SQL.as_ptr() as _, -1, &mut st, std::ptr::null_mut()) == 0 {
                // `id` outlives the statement (SQLITE_STATIC)
                bind(st, 1, id.as_ptr(), -1, 0);
                while step(st) == 100 /* SQLITE_ROW */ {
                    let (p, n) = (blob(st, 0), bytes(st, 0));
                    if !p.is_null() && n > 0 { out.push(String::from_utf8_lossy(std::slice::from_raw_parts(p, n as usize)).into_owned()); }
                }
                finalize(st);
            }
        }
        // (also after a failed open: SQLite hands out a handle then too)
        if !db.is_null() { close(db); }
    }
    out
}

/// Never drops one: a toast in an old layout or without text still shows with its app's name.
fn read(n: &UserNotification) -> Option<WinNotif> {
    let info = n.AppInfo().ok();
    let app = info.as_ref().and_then(|i| i.DisplayInfo().ok()).and_then(|d| d.DisplayName().ok()).map(|s| s.to_string_lossy()).unwrap_or_default();
    let aumid = info.as_ref().and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string_lossy()).unwrap_or_default();
    let visual = n.Notification().and_then(|n| n.Visual()).ok();
    let binding = visual.as_ref().and_then(|v| {
        KnownNotificationBindings::ToastGeneric().and_then(|g| v.GetBinding(&g)).ok()
            .or_else(|| v.Bindings().ok().and_then(|b| b.into_iter().next())) // ToastText02 and friends
    });
    let texts: Vec<String> = binding.and_then(|b| b.GetTextElements().ok()).map(|t| t.into_iter().filter_map(|t| t.Text().ok().map(|s| s.to_string_lossy())).filter(|t| !t.trim().is_empty()).collect()).unwrap_or_default();
    Some(WinNotif {
        id: n.Id().ok()?,
        title: texts.first().cloned().unwrap_or_else(|| "New notification".into()),
        text: texts.iter().skip(1).cloned().collect::<Vec<_>>().join("\n"),
        app, aumid,
        time_100ns: n.CreationTime().map(|t| t.universal_time).unwrap_or(0),
    })
}
