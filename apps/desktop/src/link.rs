//! Client of the Cosmos Link service that Cosmos Share runs on this laptop
//! (`\\.\pipe\GalaxyLink-<user SID>`, newline-delimited JSON; see SUITE.md "Local IPC").
//! Feeds the phone battery, phone media and calendar widgets. When the pipe is absent (Cosmos Share
//! not running or no phone paired) those widgets hide.
//!
//! One thread blocks in an overlapped ReadFile (sleeping in the kernel, no CPU); writes (media
//! buttons, "Ring phone") go through the same handle from the UI thread. While the pipe is absent
//! the thread retries once a minute — a single failed CreateFile, nothing else.

use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcess, INFINITE, OpenProcessToken, WaitForSingleObject};
use windows::core::{HSTRING, PWSTR};

use crate::jobs::{Update, send};

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Calendar {
    #[serde(default)] pub id: serde_json::Value,
    /// ARGB as Android stores it.
    #[serde(default)] pub color: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Event_ {
    pub id: serde_json::Value,
    #[serde(default)] pub cal_id: serde_json::Value,
    #[serde(default)] pub title: String,
    #[serde(default)] pub start_ms: i64,
    #[serde(default)] pub end_ms: i64,
    #[serde(default)] pub all_day: bool,
    #[serde(default)] pub location: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CalData {
    #[serde(default)] pub calendars: Vec<Calendar>,
    #[serde(default)] pub events: Vec<Event_>,
    #[serde(default)] pub deleted: Vec<serde_json::Value>,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// The pipe opened (true) or went away (false).
    Present(bool),
    State { connected: bool, phone: String },
    Battery { percent: u8, charging: bool },
    Media { title: String, artist: String, playing: bool },
    Calendar(CalData),
}

/// The pipe is open now (read by a desktop that starts again inside the same process).
pub static PRESENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Current pipe handle (0 = none), shared with `command`.
static PIPE: Mutex<isize> = Mutex::new(0);

fn user_sid() -> Option<String> {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut buf = vec![0u8; 256];
        let mut n = 0u32;
        let ok = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as _), buf.len() as u32, &mut n);
        let _ = CloseHandle(tok);
        ok.ok()?;
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = PWSTR::null();
        windows::Win32::Security::Authorization::ConvertSidToStringSidW(tu.User.Sid, &mut s).ok()?;
        let r = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0 as _)));
        r
    }
}

pub fn pipe_name() -> Option<String> { user_sid().map(|s| format!(r"\\.\pipe\GalaxyLink-{s}")) }

/// Overlapped read or write that waits for completion on its own event. A write gives up after half a
/// second: Cosmos Share takes nothing any more, and this may be the desktop thread.
fn io(h: HANDLE, buf: &mut [u8], write: bool) -> Option<u32> {
    unsafe {
        let ev = CreateEventW(None, true, false, None).ok()?;
        let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
        let r = if write { WriteFile(h, Some(buf), None, Some(&mut ov)) } else { ReadFile(h, Some(buf), None, Some(&mut ov)) };
        let mut n = 0u32;
        let ok = match r {
            Ok(()) => GetOverlappedResult(h, &ov, &mut n, true).is_ok(),
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() || e.code() == ERROR_MORE_DATA.to_hresult() => {
                if WaitForSingleObject(ev, if write { 500 } else { INFINITE }) != WAIT_OBJECT_0 { let _ = CancelIoEx(h, Some(&ov)); }
                GetOverlappedResult(h, &ov, &mut n, true).is_ok() || GetLastError() == ERROR_MORE_DATA
            }
            Err(_) => false,
        };
        let _ = CloseHandle(ev);
        ok.then_some(n)
    }
}

/// Send one JSON message to Cosmos Share (no-op when the pipe is absent).
pub fn command(v: serde_json::Value) {
    // (locked until it is written: the reader closes the handle only after taking it out of here)
    let pipe = PIPE.lock().unwrap();
    let h = *pipe;
    if h == 0 { return; }
    let mut line = v.to_string().into_bytes();
    line.push(b'\n');
    io(HANDLE(h as _), &mut line, true);
}

pub fn start() {
    // one client per process, even if the desktop is started again inside a host process
    static STARTED: std::sync::Once = std::sync::Once::new();
    let mut first = false;
    STARTED.call_once(|| first = true);
    if !first { return; }
    let Some(name) = pipe_name() else { return };
    std::thread::Builder::new().name("galaxy-link".into()).spawn(move || {
        crate::power::eco_thread();
        let mut announced = false;
        loop {
            let h = unsafe {
                CreateFileW(&HSTRING::from(name.as_str()), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_NONE, None, OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED, None)
            };
            match h {
                Ok(h) if !h.is_invalid() => {
                    *PIPE.lock().unwrap() = h.0 as isize;
                    PRESENT.store(true, std::sync::atomic::Ordering::Relaxed);
                    send(Update::Link(Event::Present(true)));
                    announced = true;
                    if let Some(c) = cached_calendar() { send(Update::Link(Event::Calendar(c))); }
                    command(serde_json::json!({"t":"sub","topics":["battery","cal","media","state"]}));
                    read_loop(h);
                    *PIPE.lock().unwrap() = 0;
                    PRESENT.store(false, std::sync::atomic::Ordering::Relaxed);
                    unsafe { let _ = CloseHandle(h); }
                    send(Update::Link(Event::Present(false)));
                    std::thread::sleep(Duration::from_secs(5));
                }
                _ => {
                    if !announced { send(Update::Link(Event::Present(false))); announced = true; }
                    std::thread::sleep(Duration::from_secs(60));
                }
            }
        }
    }).ok();
}

fn read_loop(h: HANDLE) {
    let mut buf = vec![0u8; 64 * 1024];
    let mut acc: Vec<u8> = Vec::new();
    while let Some(n) = io(h, &mut buf, false) {
        if n == 0 { continue; }
        acc.extend_from_slice(&buf[..n as usize]);
        while let Some(i) = acc.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = acc.drain(..=i).collect();
            if let Some(e) = parse(&line) { send(Update::Link(e)); }
        }
        if acc.len() > 32 << 20 { acc.clear(); } // a broken peer never grows us without bound
    }
}

fn parse(line: &[u8]) -> Option<Event> {
    let v: serde_json::Value = serde_json::from_slice(line).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    match v.get("t")?.as_str()? {
        "state" => Some(Event::State { connected: v.get("connected").and_then(|x| x.as_bool()).unwrap_or(false), phone: s("phone_name") }),
        "battery" => Some(Event::Battery {
            percent: v.get("percent").and_then(|x| x.as_u64()).unwrap_or(0).min(100) as u8,
            charging: v.get("charging").and_then(|x| x.as_bool()).unwrap_or(false),
        }),
        "media" => Some(Event::Media { title: s("title"), artist: s("artist"), playing: v.get("playing").and_then(|x| x.as_bool()).unwrap_or(false) }),
        "cal_data" => serde_json::from_value(v).ok().map(Event::Calendar),
        _ => None,
    }
}

/// Cosmos Share's offline copy of the phone calendars.
fn cached_calendar() -> Option<CalData> {
    let b = std::fs::read(crate::util::suite_dir().join("Share").join("calendar.json")).ok()?;
    serde_json::from_slice(&b).ok()
}

/// Merged view of the phone's calendars kept by the UI thread.
#[derive(Default)]
pub struct Agenda {
    pub calendars: Vec<Calendar>,
    pub events: Vec<Event_>,
}

impl Agenda {
    pub fn apply(&mut self, d: CalData) {
        if !d.calendars.is_empty() { self.calendars = d.calendars; }
        let key = |v: &serde_json::Value| v.to_string();
        let gone: std::collections::HashSet<String> = d.deleted.iter().map(key).chain(d.events.iter().map(|e| key(&e.id))).collect();
        self.events.retain(|e| !gone.contains(&key(&e.id)));
        self.events.extend(d.events);
        self.events.sort_by_key(|e| e.start_ms);
    }

    /// Upcoming events (or ongoing ones) starting from now.
    pub fn upcoming(&self, now_ms: i64, n: usize) -> impl Iterator<Item = &Event_> {
        self.events.iter().filter(move |e| e.end_ms.max(e.start_ms) >= now_ms).take(n)
    }

    pub fn color_of(&self, cal: &serde_json::Value) -> egui::Color32 {
        let c = self.calendars.iter().find(|c| &c.id == cal).map(|c| c.color).unwrap_or(0xFF3E91FF);
        egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
    }
}
