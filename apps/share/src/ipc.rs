//! Local IPC: `\\.\pipe\GalaxyLink-<user SID>`, newline-delimited JSON (see galaxy_link_proto::ipc).
//! Cosmos Share owns the phone connection; Cosmos Taskbar's notification center and Galaxy
//! Desktop widgets subscribe here. The pipe's ACL admits only the current user, and remote
//! (network) clients are rejected.
//!
//! Overlapped I/O: each client has a blocking reader thread, and writers (the link threads)
//! write concurrently with a timeout, so a stuck client can't stall the phone connection.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use galaxy_link_proto::ipc::{self as proto, IpcIn, LineDecoder};
use galaxy_link_proto::Msg;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcess, OpenProcessToken, WaitForSingleObject, INFINITE};

use crate::hub;

struct Client {
    id: u64,
    pipe: HANDLE,
    topics: Mutex<Vec<String>>,
    write: Mutex<()>,
}
// HANDLEs are plain kernel handles; access is serialized by the mutexes above.
unsafe impl Send for Client {}
unsafe impl Sync for Client {}

impl Drop for Client {
    fn drop(&mut self) { unsafe { let _ = DisconnectNamedPipe(self.pipe); let _ = CloseHandle(self.pipe); } }
}

static CLIENTS: Mutex<Vec<Arc<Client>>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The current user's SID as a string (S-1-5-21-…).
fn user_sid() -> Option<String> {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let ok = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as _), len, &mut len);
        let _ = CloseHandle(tok);
        ok.ok()?;
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(tu.User.Sid, &mut s).ok()?;
        let r = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0 as _)));
        r
    }
}

struct Event(HANDLE);
impl Event {
    fn new() -> Option<Event> { unsafe { CreateEventW(None, true, false, None).ok().map(Event) } }
}
impl Drop for Event { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

/// Wait for an overlapped operation; `timeout_ms` None = forever. Returns bytes transferred.
unsafe fn finish(pipe: HANDLE, ov: &mut OVERLAPPED, started: windows::core::Result<()>, timeout_ms: Option<u32>) -> Option<u32> { unsafe {
    if let Err(e) = started {
        if e.code() != ERROR_IO_PENDING.to_hresult() { return None; }
    }
    if let Some(ms) = timeout_ms {
        if WaitForSingleObject(ov.hEvent, ms) != WAIT_OBJECT_0 {
            let _ = CancelIoEx(pipe, Some(ov));
            let mut n = 0;
            let _ = GetOverlappedResult(pipe, ov, &mut n, true);
            return None;
        }
    } else {
        WaitForSingleObject(ov.hEvent, INFINITE);
    }
    let mut n = 0u32;
    GetOverlappedResult(pipe, ov, &mut n, true).ok().map(|_| n)
} }

/// Start the pipe server (one thread waiting for clients, one per client).
pub fn start() {
    let Some(sid) = user_sid() else { return };
    let name = HSTRING::from(format!(r"\\.\pipe\GalaxyLink-{sid}"));
    let _ = std::thread::Builder::new().name("ipc".into()).spawn(move || {
        crate::power::background_thread();
        // Only this user (full access); protected DACL, no inheritance.
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})"));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None) }.is_err() { return; }
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let mut first = true;
        loop {
            let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
            if first { open_mode |= windows::Win32::Storage::FileSystem::FILE_FLAG_FIRST_PIPE_INSTANCE; }
            let pipe = unsafe {
                CreateNamedPipeW(PCWSTR(name.as_ptr()), open_mode, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES, 256 * 1024, 64 * 1024, 0, Some(&sa))
            };
            if pipe.is_invalid() {
                // another Cosmos Share instance owns the name (single-instance guard normally prevents this)
                crate::log("ipc: couldn't create the pipe");
                return;
            }
            first = false;
            let Some(ev) = Event::new() else { return };
            let mut ov = OVERLAPPED { hEvent: ev.0, ..Default::default() };
            let started = unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) };
            let connected = match &started {
                Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
                _ => unsafe { finish(pipe, &mut ov, started, None) }.is_some(),
            };
            if !connected { unsafe { let _ = CloseHandle(pipe); } continue; }
            let c = Arc::new(Client { id: NEXT.fetch_add(1, Ordering::Relaxed), pipe, topics: Mutex::new(vec![]), write: Mutex::new(()) });
            CLIENTS.lock().unwrap().push(c.clone());
            let _ = std::thread::Builder::new().name("ipc-client".into()).spawn(move || {
                crate::power::background_thread();
                serve(&c);
                CLIENTS.lock().unwrap().retain(|x| x.id != c.id);
                update_external();
            });
        }
    });
}

fn serve(c: &Arc<Client>) {
    let Some(ev) = Event::new() else { return };
    let mut buf = vec![0u8; 64 * 1024];
    let mut dec = LineDecoder::default();
    loop {
        let mut ov = OVERLAPPED { hEvent: ev.0, ..Default::default() };
        let started = unsafe { ReadFile(c.pipe, Some(&mut buf), None, Some(&mut ov)) };
        let Some(n) = (unsafe { finish(c.pipe, &mut ov, started, None) }) else { return };
        if n == 0 { return; }
        dec.push(&buf[..n as usize]);
        loop {
            match dec.next_line() {
                Ok(Some(l)) => handle(c, &l),
                Ok(None) => break,
                Err(_) => return,
            }
        }
    }
}

fn write(c: &Client, data: &[u8]) -> bool {
    let _g = c.write.lock().unwrap();
    let Some(ev) = Event::new() else { return false };
    let mut ov = OVERLAPPED { hEvent: ev.0, ..Default::default() };
    let started = unsafe { WriteFile(c.pipe, Some(data), None, Some(&mut ov)) };
    unsafe { finish(c.pipe, &mut ov, started, Some(3000)) }.is_some_and(|n| n as usize == data.len())
}

fn handle(c: &Arc<Client>, line: &[u8]) {
    match proto::parse_in(line) {
        Ok(IpcIn::Sub { topics }) => {
            *c.topics.lock().unwrap() = topics.clone();
            update_external();
            snapshot(c, &topics);
        }
        Ok(IpcIn::SendFiles { paths }) => crate::relay_hook::send_files( /* GALAXY RELAY HOOK */ paths.into_iter().map(Into::into).collect()),
        Ok(IpcIn::Link(m)) if proto::allowed_from_client(&m) => {
            if let Msg::NotifDismiss { key } = &m { crate::link::notif_dismiss(key); } else { crate::link::send(m); }
        }
        Ok(IpcIn::Link(m)) => { write(c, &proto::line(&serde_json::json!({"t":"error","msg": format!("{} is not allowed", m.kind())}))); }
        Err(e) => { write(c, &proto::line(&serde_json::json!({"t":"error","msg": e}))); }
    }
}

/// Current state for a new subscriber, so it doesn't wait for the next change.
fn snapshot(c: &Client, topics: &[String]) {
    let has = |t: &str| topics.iter().any(|x| x == t);
    let (state, notifs, media, cal, bat) = {
        let s = hub::lock();
        (state(&s), s.phone.notifs.clone(), s.phone.media.clone(), s.calendar.as_msg(), s.phone.battery.map(|b| (b, s.phone.charging)))
    };
    if has("state") { write(c, &proto::state_line(&state)); }
    if has("battery") { if let Some((percent, charging)) = bat { write(c, &proto::event_line(&Msg::Battery { percent, charging }, None)); } }
    if has("notif") {
        for n in notifs.iter().rev() {
            let m = Msg::Notif { key: n.key.clone(), app: n.app.clone(), title: n.title.clone(), text: n.text.clone(), len: None, actions: n.actions.clone(), when_ms: None, category: n.category.clone(),
                pkg: n.pkg.clone(), icon_key: n.icon_key.clone(), color: n.color };
            write(c, &proto::event_line(&m, n.icon.as_deref().map(|v| v.as_slice())));
        }
    }
    if has("media") {
        if let Some(m) = media {
            let msg = m.raw.clone().unwrap_or(Msg::Media { title: m.title, artist: m.artist, playing: m.playing, app: Some(m.app), album: String::new(), pos_ms: None, dur_ms: None,
                actions: Vec::new(), len: None, art_id: None, label: None, icon_key: None });
            write(c, &proto::event_line(&msg, m.art.as_deref().map(|v| v.as_slice())));
        }
    }
    if has("cal") { write(c, &proto::event_line(&cal, None)); }
}

/// The notification center is running: Cosmos Share stops showing its own phone toasts.
fn update_external() {
    let any = CLIENTS.lock().unwrap().iter().any(|c| c.topics.lock().unwrap().iter().any(|t| t == "notif"));
    hub::with(|s| s.external_notif_ui = any);
}

fn send_topic(topic: &str, line: &[u8]) {
    let targets: Vec<Arc<Client>> = CLIENTS.lock().unwrap().iter().filter(|c| c.topics.lock().unwrap().iter().any(|t| t == topic)).cloned().collect();
    for c in targets {
        if !write(&c, line) {
            // stuck or gone: drop it (its reader thread ends when the handle closes)
            unsafe { let _ = CancelIoEx(c.pipe, None); let _ = DisconnectNamedPipe(c.pipe); }
            CLIENTS.lock().unwrap().retain(|x| x.id != c.id);
        }
    }
}

/// Forward a phone message to subscribers of its topic.
pub fn broadcast(m: &Msg, icon: Option<&[u8]>) {
    if let Some(t) = proto::topic_of(m) { send_topic(t, &proto::event_line(m, icon)); }
}

fn state(s: &hub::State) -> proto::State {
    proto::State {
        connected: s.phone.connected, phone_name: s.phone.name.clone(), battery: s.phone.battery,
        charging: s.phone.connected.then_some(s.phone.charging), hotspot: s.phone.hotspot, metered: s.net.metered,
    }
}

/// Push the connection state (connect/disconnect, battery, hotspot, metered).
pub fn push_state() {
    let st = state(&hub::lock());
    send_topic("state", &proto::state_line(&st));
}
