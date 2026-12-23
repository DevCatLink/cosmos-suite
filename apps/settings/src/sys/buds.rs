//! The Galaxy Buds3 Pro's settings channel: finds the Buds while they are connected to this PC, opens
//! the channel (a Bluetooth RFCOMM socket) and keeps the last known status. What goes over it is in
//! pure/buds.rs.
//!
//! One worker thread does all of it. The channel is only open while the Sound page is on screen, or
//! for a moment to undo a change: the Buds take one program per PC at a time. A change counts as done
//! when the Buds repeat the value. If they don't, the channel is opened again, because they
//! send their full status at the start and that shows what they really have.
//!
//! The taskbar's Sound panel has the same controls and goes first: while it is open, a named event
//! exists (`PANEL`), and the channel stays closed here until it is gone.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Networking::WinSock::*;

use crate::pure::buds::{self as proto, Setting, Status};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Link { #[default] Closed, Up, Failed,
    /// The taskbar's Sound panel has the Buds right now.
    Panel }

#[derive(Clone, PartialEq, Debug, Default)]
pub struct State {
    /// Buds3 Pro are connected to this PC: their Bluetooth name.
    pub name: Option<String>,
    pub link: Link,
    pub status: Option<Status>,
    pub ringing: bool,
}

type Reply = Sender<Result<(), String>>;

enum Ev {
    /// Only find out whether Buds are connected.
    Look,
    /// Keep the channel open for the next few seconds.
    Watch,
    Set(&'static Setting, u8, Reply),
    Ring(bool),
    /// The window closes: stop a running ring tone.
    Close(Sender<()>),
    Data(u64, Vec<u8>),
    Gone(u64),
}

static TX: OnceLock<Sender<Ev>> = OnceLock::new();

pub struct Buds { tx: Sender<Ev>, state: Arc<Mutex<State>> }

impl Buds {
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let _ = TX.set(tx.clone());
        let (st, own) = (state.clone(), tx.clone());
        crate::power::spawn("buds", move || Worker::new(st, own, ctx).run(rx));
        Buds { tx, state }
    }
    pub fn get(&self) -> State { self.state.lock().unwrap().clone() }
    pub fn connected(&self) -> bool { self.state.lock().unwrap().name.is_some() }
    pub fn look(&self) { let _ = self.tx.send(Ev::Look); }
    /// Call at least every `KEEP` while the controls are on screen.
    pub fn watch(&self) { let _ = self.tx.send(Ev::Watch); }
    pub fn ring(&self, on: bool) { let _ = self.tx.send(Ev::Ring(on)); }
    pub fn close(&self) {
        if !self.state.lock().unwrap().ringing { return; }
        let (tx, rx) = channel();
        let _ = self.tx.send(Ev::Close(tx));
        let _ = rx.recv_timeout(Duration::from_millis(500));
    }
}

/// Change one setting and wait until the Buds confirm it (change / undo worker).
pub fn set_now(id: &str, value: u8) -> Result<(), String> {
    let s = proto::setting(id).ok_or("unknown Buds setting")?;
    let (tx, rx) = channel();
    TX.get().and_then(|t| t.send(Ev::Set(s, value, tx)).ok()).ok_or("the Buds can't be reached")?;
    rx.recv_timeout(Duration::from_secs(45)).unwrap_or_else(|_| Err(NO_ANSWER.into()))
}

const NO_ANSWER: &str = "the Galaxy Buds didn't answer";
const NOT_HERE: &str = "the Galaxy Buds aren't connected to this PC. Connect them and try again";
const IN_PANEL: &str = "the Galaxy Buds are in use by the taskbar's Sound panel. Close it and try again";
/// Agreed with Cosmos Taskbar: it creates this event before it connects and closes it afterwards.
const PANEL: windows::core::PCWSTR = windows::core::w!("Local\\GalaxyStudio.Buds.Panel");
const PANEL_CHECK: Duration = Duration::from_millis(500);
const KEEP: Duration = Duration::from_secs(6);

struct Change { s: &'static Setting, value: u8, reply: Reply, until: Instant, again: bool }

struct Worker {
    state: Arc<Mutex<State>>,
    ctx: egui::Context,
    tx: Sender<Ev>,
    now: State,
    port: Option<Port>,
    ports: u64,
    buf: Vec<u8>,
    look: Instant,
    watch: Instant,
    /// Next look for the Buds, or the next try to open the channel.
    next: Instant,
    /// When the panel was last seen open: the Buds may need a moment after it.
    panel: Option<Instant>,
    /// The channel is open, but the full status hasn't come yet.
    hello: Option<Instant>,
    queue: VecDeque<(&'static Setting, u8, Reply)>,
    change: Option<Change>,
    /// Bluetooth devices already recognised by what they offer (renamed Buds).
    known: HashMap<String, bool>,
}

impl Worker {
    fn new(state: Arc<Mutex<State>>, tx: Sender<Ev>, ctx: egui::Context) -> Self {
        let t = Instant::now();
        Worker { state, ctx, tx, now: State::default(), port: None, ports: 0, buf: vec![], look: t, watch: t, next: t, panel: None, hello: None,
            queue: VecDeque::new(), change: None, known: HashMap::new() }
    }

    fn run(mut self, rx: Receiver<Ev>) {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            WSAStartup(0x0202, &mut WSADATA::default());
        }
        loop {
            // nothing to do for anyone: sleep until asked, no timer
            let ev = match self.wake() {
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
            };
            match ev {
                Ok(e) => self.event(e),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while let Ok(e) = rx.try_recv() { self.event(e); }
            self.step();
            self.publish();
        }
    }

    fn busy(&self) -> bool { self.change.is_some() || !self.queue.is_empty() }

    fn wake(&self) -> Option<Instant> {
        let now = Instant::now();
        let mut t = vec![];
        if self.port.is_some() { t.push(self.watch.min(now + PANEL_CHECK)); } else if self.busy() || now < self.look { t.push(self.next); }
        t.extend(self.hello);
        t.extend(self.change.as_ref().map(|c| c.until));
        t.into_iter().min()
    }

    fn event(&mut self, e: Ev) {
        let now = Instant::now();
        match e {
            Ev::Look => { if now >= self.look && self.port.is_none() { self.next = now; } self.look = self.look.max(now + KEEP); }
            Ev::Watch => {
                // the page was just opened: don't wait for the next look
                if now >= self.watch && self.port.is_none() { self.next = now; }
                self.look = now + KEEP;
                self.watch = now + KEEP;
            }
            Ev::Set(s, v, r) => { if self.port.is_none() && !self.busy() { self.next = now; } self.queue.push_back((s, v, r)); }
            Ev::Ring(on) => self.ring(on),
            Ev::Close(done) => { self.ring(false); let _ = done.send(()); }
            Ev::Data(n, d) => if self.port.as_ref().is_some_and(|p| p.n == n) {
                self.buf.extend(d);
                for (id, p) in proto::take_messages(&mut self.buf) { self.message(id, &p); }
            },
            Ev::Gone(n) => if self.port.as_ref().is_some_and(|p| p.n == n) { self.disconnect(); self.next = now + Duration::from_millis(500); },
        }
    }

    fn ring(&mut self, on: bool) {
        if on == self.now.ringing { return; }
        // never in someone's ear: the page doesn't offer it then, and putting one in stops it (`message`)
        if on && self.now.status.as_ref().is_none_or(|s| s.worn()) { return; }
        if self.send(&proto::frame(if on { proto::RING } else { proto::RING_STOP }, &[])) { self.now.ringing = on; }
    }

    fn message(&mut self, id: u8, p: &[u8]) {
        match &mut self.now.status {
            Some(s) => { s.update(id, p); }
            None if id == proto::FULL_STATUS => {
                self.now.status = Status::full(p);
                if self.now.status.is_none() { return; }
                self.now.link = Link::Up;
                self.hello = None;
                // "a phone app is here": version 1, Samsung, Android 14 (what the Buds expect)
                self.send(&proto::frame(proto::HELLO, &[1, 1, 34]));
            }
            None => {}
        }
        if id == proto::RING_STOP { self.now.ringing = false; }
        if self.now.ringing && self.now.status.as_ref().is_some_and(|s| s.worn()) { self.ring(false); }
        let Some(c) = &self.change else { return };
        if c.again && id == proto::FULL_STATUS {
            // connected once more after a missing confirmation: this is what the Buds have
            let have = self.now.status.as_ref().and_then(|s| s.get(c.s.id));
            let r = if have == Some(c.value) { Ok(()) } else { Err(format!("the Galaxy Buds kept \"{}\"", have.map_or("?", |v| c.s.name(v)))) };
            self.finish(r);
        } else if proto::answer(c.s, id, p) == Some(c.value) { self.finish(Ok(())); }
    }

    fn finish(&mut self, r: Result<(), String>) {
        if let Some(c) = self.change.take() { let _ = c.reply.send(r); }
        // Undo from another page: stay connected briefly, the next one may follow
        self.watch = self.watch.max(Instant::now() + Duration::from_secs(2));
    }

    fn fail_all(&mut self, why: &str) {
        self.finish(Err(why.into()));
        for (_, _, r) in self.queue.drain(..) { let _ = r.send(Err(why.into())); }
    }

    fn step(&mut self) {
        let now = Instant::now();
        if self.hello.is_some_and(|t| now >= t) { self.broken(NO_ANSWER); }
        if self.change.as_ref().is_some_and(|c| now >= c.until) {
            if let Some(c) = &mut self.change { if !c.again {
                c.again = true;
                c.until = now + Duration::from_secs(20);
                self.disconnect();
                self.next = now + Duration::from_millis(300);
            } else { self.fail_all(NO_ANSWER); } }
        }
        if self.port.is_some() && self.change.is_none() && panel_open() { self.give_way(); }
        if self.port.is_some() && now >= self.watch && !self.busy() {
            self.disconnect();
        }
        if self.port.is_none() && now >= self.next && (self.busy() || now < self.look) { self.find(); }
        if self.change.is_none() && self.now.link == Link::Up {
            if let Some((s, value, reply)) = self.queue.pop_front() {
                match self.now.status.as_ref().and_then(|st| st.get(s.id)) {
                    None => { let _ = reply.send(Err("these Galaxy Buds don't have this setting".into())); }
                    Some(v) if v == value => { let _ = reply.send(Ok(())); }
                    Some(_) => {
                        self.change = Some(Change { s, value, reply, until: Instant::now() + Duration::from_secs(3), again: false });
                        self.send(&s.message(value));
                    }
                }
            }
        }
        // the next one in the queue is looked at right away
        if self.change.is_none() && !self.queue.is_empty() && self.now.link == Link::Up { self.step(); }
    }

    /// Look for connected Buds; open the channel if someone needs it.
    fn find(&mut self) {
        let found = connected_buds(&mut self.known);
        let now = Instant::now();
        let Some((name, addr)) = found else {
            self.now = State::default();
            self.fail_all(NOT_HERE);
            self.next = now + Duration::from_secs(3);
            return;
        };
        self.now.name = Some(name);
        if !self.busy() && now >= self.watch { self.next = now + Duration::from_secs(3); return; }
        if panel_open() { self.give_way(); return; }
        if self.now.link == Link::Panel { self.now.link = Link::Closed; }
        self.publish(); // opening can take seconds: show the card already
        self.ports += 1;
        match Port::open(addr, self.ports, self.tx.clone()) {
            Ok(p) => { self.port = Some(p); self.buf.clear(); self.hello = Some(Instant::now() + Duration::from_secs(5)); }
            Err(_) => self.broken("the Galaxy Buds didn't open their settings"),
        }
    }

    fn broken(&mut self, why: &str) {
        self.disconnect();
        self.now.link = Link::Failed;
        self.fail_all(why);
        let soon = self.panel.is_some_and(|t| t.elapsed() < Duration::from_secs(10));
        self.next = Instant::now() + Duration::from_secs(if soon { 2 } else { 10 });
    }

    /// The taskbar's Sound panel is open: leave the Buds to it and look again shortly.
    fn give_way(&mut self) {
        self.disconnect();
        self.now.link = Link::Panel;
        self.fail_all(IN_PANEL);
        self.panel = Some(Instant::now());
        self.next = Instant::now() + PANEL_CHECK;
    }

    fn disconnect(&mut self) {
        // without a channel nobody could stop it any more
        self.ring(false);
        self.port = None;
        self.hello = None;
        self.now = State { name: self.now.name.take(), ..Default::default() };
    }

    fn send(&mut self, d: &[u8]) -> bool { self.port.as_ref().is_some_and(|p| p.send(d)) }

    fn publish(&self) {
        let mut s = self.state.lock().unwrap();
        if *s != self.now { *s = self.now.clone(); drop(s); self.ctx.request_repaint(); }
    }
}

fn panel_open() -> bool {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::{OpenEventW, SYNCHRONIZATION_SYNCHRONIZE}};
    unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PANEL).map(|h| { let _ = CloseHandle(h); }).is_ok() }
}

/// An open channel; its reader thread hands on what arrives.
struct Port { sock: SOCKET, n: u64, reader: Option<JoinHandle<()>> }

impl Port {
    fn open(addr: u64, n: u64, tx: Sender<Ev>) -> windows::core::Result<Port> {
        let sock = connect_to(addr)?;
        // SOCKET holds a pointer-sized number; only this number goes to the thread
        let raw = sock.0;
        let reader = std::thread::Builder::new().name("buds-read".into()).spawn(move || {
            crate::power::background_thread();
            let mut b = [0u8; 1024];
            loop {
                let got = unsafe { recv(SOCKET(raw), &mut b, SEND_RECV_FLAGS(0)) };
                if got <= 0 || tx.send(Ev::Data(n, b[..got as usize].to_vec())).is_err() { let _ = tx.send(Ev::Gone(n)); return; }
            }
        });
        Ok(Port { sock, n, reader: reader.ok() })
    }

    fn send(&self, d: &[u8]) -> bool { unsafe { send(self.sock, d, SEND_RECV_FLAGS(0)) == d.len() as i32 } }
}

impl Drop for Port {
    fn drop(&mut self) {
        // closing ends the reader's recv; wait for it, so that a new socket with the same number can't be read by it
        unsafe { shutdown(self.sock, SD_BOTH); closesocket(self.sock); }
        if let Some(r) = self.reader.take() { let _ = r.join(); }
    }
}

fn open_socket(af: i32, proto: i32, addr: *const SOCKADDR, len: usize) -> windows::core::Result<SOCKET> {
    unsafe {
        let s = socket(af, SOCK_STREAM, proto)?;
        if connect(s, addr, len as i32) != 0 {
            let e = windows::core::Error::from(windows::Win32::Foundation::WIN32_ERROR(WSAGetLastError().0 as u32));
            closesocket(s);
            return Err(e);
        }
        Ok(s)
    }
}

#[cfg(not(feature = "buds-test"))]
fn connect_to(addr: u64) -> windows::core::Result<SOCKET> {
    use windows::Win32::Devices::Bluetooth::{AF_BTH, BTHPROTO_RFCOMM, SOCKADDR_BTH};
    // port 0: Windows asks the Buds where the service is
    let a = SOCKADDR_BTH { addressFamily: AF_BTH, btAddr: addr, serviceClassId: windows::core::GUID::from_u128(proto::SERVICE), port: 0 };
    open_socket(AF_BTH as i32, BTHPROTO_RFCOMM as i32, &a as *const _ as _, size_of_val(&a))
}

/// Buds3 Pro that are connected to this PC right now: name and Bluetooth address.
#[cfg(not(feature = "buds-test"))]
fn connected_buds(known: &mut HashMap<String, bool>) -> Option<(String, u64)> {
    use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothConnectionStatus, BluetoothDevice};
    use windows::Devices::Enumeration::DeviceInformation;
    let sel = BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected).ok()?;
    for d in DeviceInformation::FindAllAsyncAqsFilter(&sel).and_then(|op| op.join()).ok()? {
        let (Ok(name), Ok(id)) = (d.Name(), d.Id()) else { continue };
        let (name, key) = (name.to_string_lossy(), id.to_string_lossy());
        let dev = || BluetoothDevice::FromIdAsync(&id).and_then(|op| op.join());
        let yes = proto::is_buds3_pro(&name, &[]) || match known.get(&key) {
            Some(k) => *k,
            None => {
                let ids = dev().and_then(|d| d.GetRfcommServicesWithCacheModeAsync(BluetoothCacheMode::Cached)).and_then(|op| op.join()).and_then(|r| r.Services());
                let Ok(ids) = ids else { continue };
                let ids: Vec<u128> = ids.into_iter().filter_map(|s| s.ServiceId().and_then(|i| i.Uuid()).ok()).map(|g| g.to_u128()).collect();
                let k = proto::is_buds3_pro(&name, &ids);
                known.insert(key, k);
                k
            }
        };
        if yes { if let Ok(a) = dev().and_then(|d| d.BluetoothAddress()) { return Some((name, a)); } }
    }
    None
}

// Test builds only (`--features buds-test`): pretend Buds on this machine, port 47630
// (settings-tools/fake_buds.py), so that everything above runs without Bluetooth.
#[cfg(feature = "buds-test")]
fn connect_to(_: u64) -> windows::core::Result<SOCKET> {
    let a = SOCKADDR_IN { sin_family: AF_INET, sin_port: 47630u16.to_be(), sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes([127, 0, 0, 1]) } }, ..Default::default() };
    open_socket(AF_INET.0 as i32, 0, &a as *const _ as _, size_of_val(&a))
}
#[cfg(feature = "buds-test")]
fn connected_buds(_: &mut HashMap<String, bool>) -> Option<(String, u64)> {
    (!std::path::Path::new("C:\\buds-away").exists()).then(|| ("Galaxy Buds3 Pro (TEST)".to_string(), 0))
}
