//! Galaxy Buds3 Pro in the Sound popup: finds the Buds while they are connected to this PC, opens
//! their settings channel (a Bluetooth RFCOMM socket) and keeps the last known status. What goes over
//! it is in buds_proto.rs; both come from Cosmos Settings (sys/buds.rs, pure/buds.rs), which has all
//! of the Buds' settings.
//!
//! The Buds take one program per PC at a time, so the channel is only open while the popup is, and the
//! popup goes first: while it is open the event `PANEL` exists, and Cosmos Settings lets go of the
//! Buds until the event is gone (Windows removes it when this process ends, however it ends).
//!
//! One worker thread does all of it and sleeps without a timer while the popup is closed. A change
//! counts as done when the Buds repeat the value. If they don't, the channel is opened again, because
//! they send their full status at the start and that shows what they really have.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Networking::WinSock::*;
use windows::core::w;

use crate::buds_proto::{self as proto, Setting, Status};

/// Agreed with Cosmos Settings 0.4.10 and later.
const PANEL: windows::core::PCWSTR = w!("Local\\GalaxyStudio.Buds.Panel");

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Link { #[default] Closed, Up, Failed }

#[derive(Clone, PartialEq, Debug, Default)]
pub struct State {
    /// Buds3 Pro are connected to this PC: their Bluetooth name.
    pub name: Option<String>,
    pub link: Link,
    /// Stays after the channel is closed, so that the card has its content at once next time.
    pub status: Option<Status>,
    /// Changes the Buds haven't confirmed yet.
    want: Vec<(&'static str, u8)>,
    pub error: Option<String>,
    /// Connected over Bluetooth LE only (LE Audio): there are battery levels, but the settings
    /// channel is a classic Bluetooth one, and the Buds don't answer on it then.
    pub le: bool,
    /// Looked for Buds since the popup opened.
    looked: bool,
}

impl State {
    /// What to show for a setting: the value just chosen, else what the Buds reported.
    pub fn shown(&self, id: &str) -> Option<u8> {
        let has = self.status.as_ref()?.get(id)?;
        Some(self.want.iter().rev().find(|w| w.0 == id).map_or(has, |w| w.1))
    }
    /// The connected Buds' name, once that has been checked since the popup opened.
    pub fn here(&self) -> Option<&str> { self.name.as_deref().filter(|_| self.looked) }
    /// Something is about to change: the popup should look again soon.
    pub fn waiting(&self) -> bool { !self.looked || !self.want.is_empty() || (self.name.is_some() && !self.le && self.link == Link::Closed) }
}

enum Ev {
    /// The popup is open (sent again and again).
    Watch,
    /// It closed.
    Leave,
    Set(&'static Setting, u8),
    Data(u64, Vec<u8>),
    Gone(u64),
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static TX: OnceLock<Sender<Ev>> = OnceLock::new();

fn state() -> std::sync::MutexGuard<'static, Option<State>> { STATE.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn view() -> State { state().clone().unwrap_or_default() }

/// Call at least every `KEEP` while the popup is open.
pub fn watch() {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel();
        let own = tx.clone();
        let _ = std::thread::Builder::new().name("buds".into()).spawn(move || Worker::new(own).run(rx));
        tx
    });
    let _ = tx.send(Ev::Watch);
}
/// The popup closed: let go of the Buds (after a running change).
pub fn leave() { if let Some(t) = TX.get() { let _ = t.send(Ev::Leave); } }
pub fn set(id: &str, value: u8) {
    if let (Some(s), Some(t)) = (proto::setting(id), TX.get()) { let _ = t.send(Ev::Set(s, value)); }
}

const NO_ANSWER: &str = "The Buds didn't answer.";
const KEEP: Duration = Duration::from_secs(6);
/// Cosmos Settings needs a moment to let go of the Buds: until then a failed try is no error.
const PATIENCE: Duration = Duration::from_secs(7);

struct Change { s: &'static Setting, value: u8, until: Instant, again: bool }

/// The event that tells Cosmos Settings to stay away; it exists as long as this does.
struct Claim(HANDLE);
impl Claim {
    fn new() -> Option<Claim> { unsafe { windows::Win32::System::Threading::CreateEventW(None, true, true, PANEL).ok().map(Claim) } }
}
impl Drop for Claim { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

struct Worker {
    tx: Sender<Ev>,
    now: State,
    // before `claim`: closed first when the worker ends
    port: Option<Port>,
    claim: Option<Claim>,
    ports: u64,
    buf: Vec<u8>,
    /// The popup is open until then; since when.
    watch: Instant,
    since: Instant,
    /// Next look for the Buds, or the next try to open the channel.
    next: Instant,
    /// The channel is open, but the full status hasn't come yet.
    hello: Option<Instant>,
    queue: VecDeque<(&'static Setting, u8)>,
    change: Option<Change>,
    /// Bluetooth devices already recognised by what they offer (renamed Buds).
    known: HashMap<String, bool>,
}

impl Worker {
    fn new(tx: Sender<Ev>) -> Self {
        let t = Instant::now();
        Worker { tx, now: State::default(), port: None, claim: None, ports: 0, buf: vec![], watch: t, since: t, next: t, hello: None,
            queue: VecDeque::new(), change: None, known: HashMap::new() }
    }

    fn run(mut self, rx: Receiver<Ev>) {
        crate::power::eco_thread();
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
        let mut t = vec![];
        if self.claim.is_some() { t.push(self.watch); }
        if self.port.is_none() && (self.busy() || Instant::now() < self.watch) { t.push(self.next); }
        // a running change goes on after the popup closed
        if self.busy() { t.retain(|x| *x != self.watch); }
        t.extend(self.hello);
        t.extend(self.change.as_ref().map(|c| c.until));
        t.into_iter().min()
    }

    fn event(&mut self, e: Ev) {
        let now = Instant::now();
        match e {
            Ev::Watch => {
                if now >= self.watch {
                    // just opened
                    self.since = now;
                    self.now.looked = false;
                    self.now.error = None;
                    if self.now.link == Link::Failed { self.now.link = Link::Closed; }
                    if self.port.is_none() { self.next = now; }
                }
                if self.claim.is_none() { self.claim = Claim::new(); }
                self.watch = now + KEEP;
            }
            Ev::Leave => self.watch = self.watch.min(now),
            Ev::Set(s, v) => {
                self.now.error = None;
                // only the last choice counts
                self.queue.retain(|q| q.0.id != s.id);
                self.queue.push_back((s, v));
            }
            Ev::Data(n, d) => if self.port.as_ref().is_some_and(|p| p.n == n) {
                self.buf.extend(d);
                for (id, p) in proto::take_messages(&mut self.buf) { self.message(id, &p); }
            },
            Ev::Gone(n) => if self.port.as_ref().is_some_and(|p| p.n == n) { self.disconnect(); self.next = now + Duration::from_millis(500); },
        }
    }

    fn message(&mut self, id: u8, p: &[u8]) {
        if self.hello.is_some() {
            if id != proto::FULL_STATUS { return; }
            let Some(s) = Status::full(p) else { return };
            self.now.status = Some(s);
            self.now.link = Link::Up;
            self.hello = None;
            // "a phone app is here": version 1, Samsung, Android 14 (what the Buds expect)
            self.send(&proto::frame(proto::HELLO, &[1, 1, 34]));
        } else if let Some(s) = &mut self.now.status { s.update(id, p); }
        let Some(c) = &self.change else { return };
        if c.again && id == proto::FULL_STATUS {
            // connected once more after a missing confirmation: this is what the Buds have
            let have = self.now.status.as_ref().and_then(|s| s.get(c.s.id));
            if have != Some(c.value) { self.now.error = Some(format!("The Buds kept \"{}\".", have.map_or("?", |v| c.s.name(v)))); }
            self.change = None;
        } else if proto::answer(c.s, id, p) == Some(c.value) { self.change = None; }
    }

    fn fail_all(&mut self, why: &str) {
        if self.busy() { self.now.error = Some(why.into()); }
        self.change = None;
        self.queue.clear();
    }

    fn step(&mut self) {
        let now = Instant::now();
        if self.hello.is_some_and(|t| now >= t) { self.broken(); }
        if self.change.as_ref().is_some_and(|c| now >= c.until) {
            if let Some(c) = &mut self.change { if !c.again {
                c.again = true;
                c.until = now + Duration::from_secs(10);
                self.disconnect();
                self.next = now + Duration::from_millis(300);
            } else { self.fail_all(NO_ANSWER); } }
        }
        while self.change.is_none() && self.now.link == Link::Up {
            let Some((s, value)) = self.queue.pop_front() else { break };
            if self.now.status.as_ref().and_then(|st| st.get(s.id)).is_none_or(|v| v == value) { continue; }
            self.change = Some(Change { s, value, until: Instant::now() + Duration::from_secs(3), again: false });
            self.send(&s.message(value));
        }
        if self.port.is_none() && now >= self.next && (self.busy() || now < self.watch) { self.find(); }
        // the popup is closed: let go of the Buds first, then tell Cosmos Settings
        if Instant::now() >= self.watch && !self.busy() {
            self.disconnect();
            self.claim = None;
            self.now.looked = false;
        }
    }

    /// Look for connected Buds and open the channel.
    fn find(&mut self) {
        let found = connected_buds(&mut self.known);
        self.now.looked = true;
        let Some((name, addr)) = found else {
            self.fail_all("");
            let le = le_buds();
            let was = std::mem::take(&mut self.now);
            self.now.looked = true;
            self.next = Instant::now() + Duration::from_secs(3);
            let Some((name, ears)) = le else { return };
            // the levels known so far stay until the new ones are here (a second or two)
            self.now = State { name: Some(name), le: true, looked: true, status: was.status.filter(|_| was.le), ..Default::default() };
            self.publish();
            let levels = le_battery(&ears);
            if !was.le { crate::modules::log(&format!("buds: connected over LE, {} earbud(s), battery {}", ears.len(), if levels.is_some() { "read" } else { "unknown" })); }
            if levels.is_some() { self.now.status = levels; }
            self.next = Instant::now() + Duration::from_secs(30);
            return;
        };
        if self.now.name.as_ref() != Some(&name) || self.now.le { self.now.status = None; }
        self.now.le = false;
        self.now.name = Some(name);
        self.publish(); // opening can take seconds: show the card already
        self.ports += 1;
        match Port::open(addr, self.ports, self.tx.clone()) {
            Ok(p) => { self.port = Some(p); self.buf.clear(); self.hello = Some(Instant::now() + Duration::from_secs(5)); }
            Err(_) => self.broken(),
        }
    }

    fn broken(&mut self) {
        self.disconnect();
        self.fail_all(NO_ANSWER);
        let now = Instant::now();
        let early = now < self.since + PATIENCE;
        if !early {
            if self.now.link != Link::Failed { crate::modules::log("buds: connected, but their settings channel doesn't open"); }
            self.now.link = Link::Failed;
        }
        self.next = now + if early { Duration::from_millis(1200) } else { Duration::from_secs(10) };
    }

    fn disconnect(&mut self) {
        self.port = None;
        self.hello = None;
        if self.now.link == Link::Up { self.now.link = Link::Closed; }
    }

    fn send(&mut self, d: &[u8]) -> bool { self.port.as_ref().is_some_and(|p| p.send(d)) }

    fn publish(&mut self) {
        self.now.want = self.change.iter().map(|c| (c.s.id, c.value)).chain(self.queue.iter().map(|q| (q.0.id, q.1))).collect();
        *state() = Some(self.now.clone());
    }
}

/// An open channel; its reader thread hands on what arrives.
struct Port { sock: SOCKET, n: u64, reader: Option<JoinHandle<()>> }

impl Port {
    fn open(addr: u64, n: u64, tx: Sender<Ev>) -> windows::core::Result<Port> {
        let sock = connect_to(addr)?;
        // SOCKET holds a pointer-sized number; only this number goes to the thread
        let raw = sock.0;
        let reader = std::thread::Builder::new().name("buds-read".into()).spawn(move || {
            crate::power::eco_thread();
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

/// Buds3 Pro that are connected over Bluetooth LE: their name, and the two earbuds (Windows lists
/// each on its own).
fn le_buds() -> Option<(String, Vec<windows::core::HSTRING>)> {
    use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothLEDevice};
    use windows::Devices::Enumeration::DeviceInformation;
    let sel = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected).ok()?;
    let mut found: Option<(String, Vec<windows::core::HSTRING>)> = None;
    for d in DeviceInformation::FindAllAsyncAqsFilter(&sel).and_then(|op| op.join()).ok()? {
        let (Ok(name), Ok(id)) = (d.Name(), d.Id()) else { continue };
        let name = name.to_string_lossy();
        if !proto::is_buds3_pro(&name, &[]) { continue; }
        found.get_or_insert_with(|| (name, vec![])).1.push(id);
    }
    found
}

/// `place`: Bluetooth's numbers for a value's description, left, right and external (the case).
fn set_level(s: &mut Status, place: u16, level: u8) -> bool {
    let part = match place { 0x010D => &mut s.left, 0x010E => &mut s.right, 0x0110 => &mut s.case, _ => return false };
    // (0 = that part isn't there, as on the Buds' own channel)
    part.battery = (1..=100).contains(&level).then_some(level);
    part.battery.is_some()
}

/// Battery levels from the standard battery service: each earbud has its own and the case's, told
/// apart by the place in the value's description.
fn le_battery(ears: &[windows::core::HSTRING]) -> Option<Status> {
    use windows::Devices::Bluetooth::GenericAttributeProfile::{GattCharacteristicUuids, GattServiceUuids};
    use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothLEDevice};
    let mut s = Status::default();
    let mut any = false;
    for id in ears {
        let _ = (|| -> windows::core::Result<()> {
            let dev = BluetoothLEDevice::FromIdAsync(id)?.join()?;
            for service in dev.GetGattServicesForUuidWithCacheModeAsync(GattServiceUuids::Battery()?, BluetoothCacheMode::Cached)?.join()?.Services()? {
                for c in service.GetCharacteristicsForUuidWithCacheModeAsync(GattCharacteristicUuids::BatteryLevel()?, BluetoothCacheMode::Cached)?.join()?.Characteristics()? {
                    let Some(place) = c.PresentationFormats()?.into_iter().next().and_then(|f| f.Description().ok()) else { continue };
                    let read = |mode| -> windows::core::Result<u8> {
                        let v = c.ReadValueWithCacheModeAsync(mode)?.join()?.Value()?;
                        windows::Storage::Streams::DataReader::FromBuffer(&v)?.ReadByte()
                    };
                    let Ok(level) = read(BluetoothCacheMode::Uncached).or_else(|_| read(BluetoothCacheMode::Cached)) else { continue };
                    any |= set_level(&mut s, place, level);
                }
            }
            Ok(())
        })();
    }
    any.then_some(s)
}

// Test builds only (`--features buds-test`): pretend Buds on this machine, port 47630
// (Cosmos Settings' tests, fake_buds.py), so that everything above runs without Bluetooth.
#[cfg(feature = "buds-test")]
fn connect_to(_: u64) -> windows::core::Result<SOCKET> {
    let a = SOCKADDR_IN { sin_family: AF_INET, sin_port: 47630u16.to_be(), sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes([127, 0, 0, 1]) } }, ..Default::default() };
    open_socket(AF_INET.0 as i32, 0, &a as *const _ as _, size_of_val(&a))
}
#[cfg(feature = "buds-test")]
fn connected_buds(_: &mut HashMap<String, bool>) -> Option<(String, u64)> {
    (!std::path::Path::new("Z:\\tmp\\e2e\\buds-away").exists()).then(|| ("Galaxy Buds3 Pro (TEST)".to_string(), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_over_le_go_to_their_part() {
        let mut s = Status::default();
        // what real Buds3 Pro reported
        for (place, level) in [(0x010D, 66), (0x0110, 98), (0x010E, 32), (0x0110, 98)] { assert!(set_level(&mut s, place, level)); }
        assert_eq!((s.left.battery, s.right.battery, s.case.battery), (Some(66), Some(32), Some(98)));
        assert!(!set_level(&mut s, 0x0110, 0) && s.case.battery.is_none());
        assert!(!set_level(&mut s, 0, 50));
    }

    #[test]
    fn nothing_to_wait_for_over_le() {
        let s = State { name: Some("Galaxy Buds3 Pro".into()), le: true, looked: true, ..Default::default() };
        assert!(!s.waiting() && s.here().is_some());
    }
}
