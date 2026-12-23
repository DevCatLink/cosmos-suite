//! Nintendo Switch Pro Controller over raw HID (Bluetooth, and USB), protocol as documented by the
//! community reverse-engineering notes (dekuNukem/Nintendo_Switch_Reverse_Engineering):
//!  - switch to the full input report (0x30, ~60–120 Hz) with subcommand 0x03,
//!  - read the factory stick calibration from SPI flash (0x603D / 0x6046),
//!  - enable vibration (0x48) and HD Rumble through report 0x10,
//!  - set the player LEDs (0x30) to the controller number,
//!  - battery level from every input report.
//! Reading uses its own overlapped handle and thread; writes go through a second handle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{GetOverlappedResult, OVERLAPPED, CancelIoEx};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{HSTRING, PCWSTR};

use super::Pad;
use crate::stream::ffi::*;

const NINTENDO: u16 = 0x057E;
const PRO_CONTROLLER: u16 = 0x2009;

/// Device paths of connected Pro Controllers.
pub fn enumerate() -> Vec<String> {
    let mut out = vec![];
    unsafe {
        let guid = HidD_GetHidGuid();
        let Ok(set) = SetupDiGetClassDevsW(Some(&guid), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) else { return out };
        let mut i = 0;
        loop {
            let mut did = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &guid, i, &mut did).is_err() { break; }
            i += 1;
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &did, None, 0, Some(&mut need), None);
            let mut buf = vec![0u64; need as usize / 8 + 2];
            let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*det).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &did, Some(det), need, None, None).is_err() { continue; }
            let Ok(path) = PCWSTR((*det).DevicePath.as_ptr()).to_string() else { continue };
            // VID/PID without opening the device
            let p = path.to_ascii_lowercase();
            if p.contains("vid_057e") && p.contains("pid_2009") || p.contains("057e") && p.contains("2009") {
                if let Some(h) = open(&path, false) {
                    let mut a = HIDD_ATTRIBUTES { Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32, ..Default::default() };
                    let ok = HidD_GetAttributes(h, &mut a) != 0 && a.VendorID == NINTENDO && a.ProductID == PRO_CONTROLLER;
                    let _ = CloseHandle(h);
                    if ok { out.push(path); }
                }
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

fn open(path: &str, overlapped: bool) -> Option<HANDLE> {
    unsafe {
        CreateFileW(&HSTRING::from(path), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING,
            if overlapped { FILE_FLAG_OVERLAPPED } else { FILE_ATTRIBUTE_NORMAL }, None).ok()
    }
}

#[derive(Clone, Copy)]
struct Axis { center: i32, plus: i32, minus: i32 }
impl Axis {
    const DEFAULT: Axis = Axis { center: 2048, plus: 1400, minus: 1400 };
    fn norm(&self, v: i32) -> i16 {
        let d = v - self.center;
        let f = if d >= 0 { d as f32 / self.plus.max(1) as f32 } else { d as f32 / self.minus.max(1) as f32 };
        let f = if f.abs() < 0.06 { 0.0 } else { f }; // small dead zone against drift
        (f.clamp(-1.0, 1.0) * 32767.0) as i16
    }
}

struct Writer { h: HANDLE, len: usize, counter: u8 }
unsafe impl Send for Writer {}

impl Writer {
    fn send(&mut self, report: &[u8]) -> bool {
        let mut buf = vec![0u8; self.len.max(report.len())];
        buf[..report.len()].copy_from_slice(report);
        let mut n = 0u32;
        unsafe { WriteFile(self.h, Some(&buf), Some(&mut n), None).is_ok() }
    }
    fn next(&mut self) -> u8 { self.counter = (self.counter + 1) & 0xF; self.counter }
    fn subcmd(&mut self, id: u8, args: &[u8]) -> bool {
        let mut r = vec![0x01, self.next(), 0x00, 0x01, 0x40, 0x40, 0x00, 0x01, 0x40, 0x40, id];
        r.extend_from_slice(args);
        self.send(&r)
    }
}

impl Drop for Writer { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.h); } } }

pub struct SwitchPad {
    pub path: String,
    writer: Arc<Mutex<Writer>>,
    state: Arc<Mutex<Pad>>,
    stop: Arc<AtomicBool>,
    reader: Option<std::thread::JoinHandle<()>>,
    rumble: (u16, u16),
    rumble_sent: Instant,
    pub alive: Arc<AtomicBool>,
}

impl SwitchPad {
    pub fn open(path: &str, player: u8) -> Option<SwitchPad> {
        let wh = open(path, false)?;
        let rh = match open(path, true) { Some(h) => h, None => { unsafe { let _ = CloseHandle(wh); } return None; } };
        let (in_len, out_len) = unsafe {
            let mut pp = PHIDP_PREPARSED_DATA::default();
            let mut caps = HIDP_CAPS::default();
            if HidD_GetPreparsedData(wh, &mut pp) != 0 {
                let _ = HidP_GetCaps(pp, &mut caps);
                let _ = HidD_FreePreparsedData(pp);
            }
            (caps.InputReportByteLength.max(64) as usize, caps.OutputReportByteLength.max(49) as usize)
        };
        let usb = in_len == 64;
        let writer = Arc::new(Mutex::new(Writer { h: wh, len: out_len, counter: 0 }));
        let state = Arc::new(Mutex::new(Pad::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let (w, s, st, al) = (writer.clone(), state.clone(), stop.clone(), alive.clone());
        let rh_raw = rh.0 as isize;
        let reader = std::thread::Builder::new().name("switch-pro".into())
            .spawn(move || reader(HANDLE(rh_raw as *mut _), in_len, usb, player, w, s, st, al)).ok()?;
        Some(SwitchPad { path: path.to_string(), writer, state, stop, reader: Some(reader), rumble: (0, 0), rumble_sent: Instant::now(), alive })
    }

    pub fn state(&self) -> Pad { *self.state.lock().unwrap() }

    /// Moonlight rumble (low = big motor, high = small motor) → HD Rumble on both sides.
    pub fn set_rumble(&mut self, low: u16, high: u16) {
        if (low, high) == self.rumble { return; }
        self.rumble = (low, high);
        self.send_rumble();
    }

    /// Re-send while active: the controller stops on its own after a short while otherwise.
    pub fn tick(&mut self) {
        if self.rumble != (0, 0) && self.rumble_sent.elapsed() > Duration::from_millis(50) { self.send_rumble(); }
    }

    fn send_rumble(&mut self) {
        let d = encode_rumble(self.rumble.0, self.rumble.1);
        let mut w = self.writer.lock().unwrap();
        let c = w.next();
        let r = [0x10, c, d[0], d[1], d[2], d[3], d[0], d[1], d[2], d[3]];
        w.send(&r);
        self.rumble_sent = Instant::now();
    }

}

impl Drop for SwitchPad {
    fn drop(&mut self) {
        if self.rumble != (0, 0) { self.rumble = (0, 0); self.send_rumble(); }
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.reader.take() { let _ = t.join(); }
    }
}

/// Amplitude (0–1) → the controller's 0–100 amplitude code (piecewise log curve from the
/// reverse-engineering notes; matches their table within one step).
fn amp_code(a: f32) -> u16 {
    if a <= 0.0 { return 0; }
    let c = if a > 0.23 { 32.0 * (8.7 * a).log2() } else if a > 0.12 { 16.0 * (17.0 * a).log2() } else { 4.0 * (119.6 * a).log2() };
    c.round().clamp(1.0, 100.0) as u16
}

/// 4 bytes of HD Rumble: high band 320 Hz (`high` motor), low band 160 Hz (`low` motor).
fn encode_rumble(low: u16, high: u16) -> [u8; 4] {
    if low == 0 && high == 0 { return [0x00, 0x01, 0x40, 0x40]; }
    const HF: u16 = 0x0074; // ≈ 320 Hz
    const LF: u8 = 0x3D; // ≈ 160 Hz
    let hc = amp_code(high as f32 / 65535.0);
    let lc = amp_code(low as f32 / 65535.0);
    let hf_amp = (hc * 2) as u8;
    let lf_amp: u16 = if lc & 1 == 1 { 0x8000 } else { 0 } | (0x40 + lc / 2);
    [(HF & 0xFF) as u8, hf_amp | ((HF >> 8) & 1) as u8, LF | ((lf_amp >> 8) & 0x80) as u8, (lf_amp & 0xFF) as u8]
}

fn pair12(d: &[u8]) -> (i32, i32) { ((d[0] as i32) | ((d[1] as i32 & 0xF) << 8), ((d[1] as i32) >> 4) | ((d[2] as i32) << 4)) }

#[allow(clippy::too_many_arguments)]
fn reader(h: HANDLE, len: usize, usb: bool, player: u8, w: Arc<Mutex<Writer>>, state: Arc<Mutex<Pad>>, stop: Arc<AtomicBool>, alive: Arc<AtomicBool>) {
    let ev = unsafe { CreateEventW(None, true, false, None) }.unwrap_or_default();
    let mut buf = vec![0u8; len];
    let mut cal = [Axis::DEFAULT; 4]; // lx, ly, rx, ry
    // set-up, waiting briefly for each acknowledgement (0x21 reply to our subcommand)
    let mut pending: Vec<(u8, Vec<u8>)> = vec![];
    if usb {
        for c in [0x02u8, 0x03, 0x02, 0x04] { w.lock().unwrap().send(&[0x80, c]); std::thread::sleep(Duration::from_millis(30)); }
    }
    pending.push((0x03, vec![0x30]));
    pending.push((0x48, vec![0x01]));
    pending.push((0x10, vec![0x3D, 0x60, 0x00, 0x00, 18])); // factory stick calibration
    pending.push((0x30, vec![1 << (player & 3)]));
    pending.reverse();
    let mut waiting: Option<(u8, Instant)> = None;
    let read = |buf: &mut [u8]| -> Option<usize> {
        let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
        let mut n = 0u32;
        unsafe {
            let _ = windows::Win32::System::Threading::ResetEvent(ev);
            match ReadFile(h, Some(buf), None, Some(&mut ov)) {
                Ok(()) => {}
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {}
                Err(_) => return None,
            }
            loop {
                if WaitForSingleObject(ev, 100) == WAIT_OBJECT_0 { break; }
                if stop.load(Ordering::Acquire) { let _ = CancelIoEx(h, Some(&ov)); let _ = GetOverlappedResult(h, &ov, &mut n, true); return Some(0); }
            }
            GetOverlappedResult(h, &ov, &mut n, false).ok()?;
        }
        Some(n as usize)
    };
    while !stop.load(Ordering::Acquire) {
        if waiting.is_none_or(|(_, t)| t.elapsed() > Duration::from_millis(300)) {
            if let Some((id, args)) = pending.pop() { w.lock().unwrap().subcmd(id, &args); waiting = Some((id, Instant::now())); }
            else { waiting = None; }
        }
        let Some(n) = read(&mut buf) else { break };
        if n == 0 { continue; }
        let r = &buf[..n];
        match r[0] {
            0x21 if n > 20 => {
                if waiting.is_some_and(|(id, _)| id == r[14]) { waiting = None; }
                if r[14] == 0x10 && n >= 20 + 18 {
                    let d = &r[20..20 + 18];
                    // left stick: max-above, centre, min-below; right stick: centre, min-below, max-above
                    let ((lxa, lya), (lxc, lyc), (lxb, lyb)) = (pair12(&d[0..3]), pair12(&d[3..6]), pair12(&d[6..9]));
                    let ((rxc, ryc), (rxb, ryb), (rxa, rya)) = (pair12(&d[9..12]), pair12(&d[12..15]), pair12(&d[15..18]));
                    let ok = |c: i32, a: i32, b: i32| c > 500 && c < 3600 && a > 300 && b > 300;
                    if ok(lxc, lxa, lxb) && ok(lyc, lya, lyb) && ok(rxc, rxa, rxb) && ok(ryc, rya, ryb) {
                        cal = [Axis { center: lxc, plus: lxa, minus: lxb }, Axis { center: lyc, plus: lya, minus: lyb },
                               Axis { center: rxc, plus: rxa, minus: rxb }, Axis { center: ryc, plus: rya, minus: ryb }];
                    }
                }
                parse_input(r, &cal, &state);
            }
            0x30 if n >= 12 => parse_input(r, &cal, &state),
            _ => {}
        }
    }
    alive.store(false, Ordering::Release);
    unsafe { let _ = CloseHandle(h); let _ = CloseHandle(ev); }
}

/// Battery byte of an input report: (percent, charging). The level is 0, 2, 4, 6 or 8 (full).
fn battery(b: u8) -> (u8, bool) { ((((b >> 4) & 0x0E).min(8) as u32 * 100 / 8) as u8, b & 0x10 != 0) }

/// Standard input report (0x30, and the input part of 0x21 replies).
fn parse_input(r: &[u8], cal: &[Axis; 4], state: &Mutex<Pad>) {
    let (right, shared, left) = (r[3], r[4], r[5]);
    let bit = |b: u8, m: u8| b & m != 0;
    let mut f = 0;
    // face buttons by label here; the layout swap happens in the gamepad manager
    if bit(right, 0x08) { f |= A_FLAG; }
    if bit(right, 0x04) { f |= B_FLAG; }
    if bit(right, 0x02) { f |= X_FLAG; }
    if bit(right, 0x01) { f |= Y_FLAG; }
    if bit(right, 0x40) { f |= RB_FLAG; }
    if bit(left, 0x40) { f |= LB_FLAG; }
    if bit(left, 0x01) { f |= DOWN_FLAG; }
    if bit(left, 0x02) { f |= UP_FLAG; }
    if bit(left, 0x04) { f |= RIGHT_FLAG; }
    if bit(left, 0x08) { f |= LEFT_FLAG; }
    if bit(shared, 0x01) { f |= BACK_FLAG; }
    if bit(shared, 0x02) { f |= PLAY_FLAG; }
    if bit(shared, 0x04) { f |= RS_CLK_FLAG; }
    if bit(shared, 0x08) { f |= LS_CLK_FLAG; }
    if bit(shared, 0x10) { f |= SPECIAL_FLAG; }
    if bit(shared, 0x20) { f |= MISC_FLAG; }
    let (lx, ly) = pair12(&r[6..9]);
    let (rx, ry) = pair12(&r[9..12]);
    let mut p = state.lock().unwrap();
    p.buttons = f;
    p.lt = if bit(left, 0x80) { 255 } else { 0 };
    p.rt = if bit(right, 0x80) { 255 } else { 0 };
    p.lx = cal[0].norm(lx);
    p.ly = cal[1].norm(ly);
    p.rx = cal[2].norm(rx);
    p.ry = cal[3].norm(ry);
    p.battery = Some(battery(r[2]));
}

#[cfg(test)]
mod tests {
    #[test]
    fn battery_levels() {
        let pct = [0x00, 0x20, 0x40, 0x60, 0x80].map(|b| super::battery(b).0);
        assert_eq!(pct, [0, 25, 50, 75, 100]);
        assert_eq!(super::battery(0x90), (100, true));
    }
}
