//! Internet speed test for the Wi-Fi popup: ping, download and upload against Cloudflare's public
//! speed test servers (the endpoints its own open-source client uses by default).
//!
//! It runs only when asked, stops when the popup or the panel closes, and nothing is reported
//! anywhere: the numbers stay in this process. On a metered network (phone hotspot) it asks
//! first and moves far less data.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

const HOST: PCWSTR = w!("speed.cloudflare.com");
const PHASE_S: f32 = 6.0;
/// The first second (TCP ramp-up) doesn't count.
const RAMP_S: f32 = 1.0;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Phase { #[default] Idle, Confirm, Ping, Download, Upload, Done }

#[derive(Clone, Default)]
pub struct View {
    pub phase: Phase,
    pub ping_ms: f32,
    /// Mbit/s (live while that phase runs).
    pub down: f32,
    pub up: f32,
    pub error: Option<String>,
}
impl View {
    pub fn running(&self) -> bool { matches!(self.phase, Phase::Ping | Phase::Download | Phase::Upload) }
}

static STATE: Mutex<View> = Mutex::new(View { phase: Phase::Idle, ping_ms: 0.0, down: 0.0, up: 0.0, error: None });
/// Bumped by every start and stop: a run whose number is no longer current ends itself.
static RUN: AtomicU32 = AtomicU32::new(0);

struct Limits { conns: usize, down_total: u64, up_total: u64, down_req: u64, up_req: u64 }
const FULL: Limits = Limits { conns: 4, down_total: 400_000_000, up_total: 150_000_000, down_req: 25_000_000, up_req: 10_000_000 };
/// 35 MB at most, plus what is already on its way when a phase stops.
const METERED: Limits = Limits { conns: 3, down_total: 25_000_000, up_total: 10_000_000, down_req: 5_000_000, up_req: 2_000_000 };

fn state() -> std::sync::MutexGuard<'static, View> { STATE.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn view() -> View { state().clone() }

/// Start a test. `confirmed` = the user accepted the data use on a metered network.
pub fn start(confirmed: bool) {
    let run = RUN.fetch_add(1, Relaxed) + 1;
    *state() = View { phase: Phase::Ping, ..Default::default() };
    std::thread::spawn(move || {
        let metered = galaxy_update::sys::metered();
        if metered && !confirmed { set(run, |s| s.phase = Phase::Confirm); return; }
        match test(run, if metered { &METERED } else { &FULL }) {
            Ok(()) => set(run, |s| s.phase = Phase::Done),
            Err(e) => {
                crate::modules::log(&format!("speed test: {e}"));
                set(run, |s| *s = View { error: Some(e), ..Default::default() });
            }
        }
    });
}

/// Stop a running test (the popup or the panel closed). Finished results stay.
pub fn stop() {
    let mut s = state();
    if !s.running() && s.phase != Phase::Confirm { return; }
    RUN.fetch_add(1, Relaxed);
    *s = View::default();
}

fn current(run: u32) -> bool { RUN.load(Relaxed) == run }

/// Change the shown state, unless this run was stopped or replaced meanwhile.
fn set(run: u32, f: impl FnOnce(&mut View)) {
    let mut s = state();
    if !current(run) { return; }
    f(&mut s);
    drop(s);
    crate::modules::post(crate::app::WM_CONTROL, 0); // redraws the panel
}

fn test(run: u32, l: &'static Limits) -> Result<(), String> {
    // ping: the time to the answer of an empty download, on one warm connection
    let c = Conn::new()?;
    let mut ms = Vec::new();
    for i in 0..6 {
        let t = Instant::now();
        let mut r = c.get(0)?;
        let took = t.elapsed().as_secs_f32() * 1000.0;
        r.drain();
        if !current(run) { return Ok(()); }
        if i > 0 { ms.push(took); } // the first one includes the TLS handshake
    }
    ms.sort_by(f32::total_cmp);
    set(run, |s| { s.ping_ms = ms[ms.len() / 2]; s.phase = Phase::Download; });

    let down = phase(run, l.conns, l.down_total, |v| set(run, |s| s.down = v), move |stop, bytes| {
        let c = Conn::new()?;
        let mut buf = vec![0u8; 64 * 1024];
        while !stop.load(Relaxed) {
            let mut r = c.get(l.down_req)?;
            while !stop.load(Relaxed) {
                let n = r.read(&mut buf)?;
                if n == 0 { break; }
                bytes.fetch_add(n as u64, Relaxed);
            }
        }
        Ok(())
    })?;
    set(run, |s| { s.down = down; s.phase = Phase::Upload; });

    let up = phase(run, l.conns, l.up_total, |v| set(run, |s| s.up = v), move |stop, bytes| {
        let c = Conn::new()?;
        // not all zeros, so nothing on the way can compress it
        let mut x = 0x9E37_79B9u32;
        let buf: Vec<u8> = (0..64 * 1024).map(|_| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as u8 }).collect();
        while !stop.load(Relaxed) { c.post(l.up_req, &buf, stop, bytes)?; }
        Ok(())
    })?;
    set(run, |s| s.up = up);
    Ok(())
}

/// Run `work` on `conns` threads until the time or the data budget is used up, reporting the live
/// speed; returns the speed after the ramp-up in Mbit/s.
fn phase(run: u32, conns: usize, budget: u64, live: impl Fn(f32), work: impl Fn(&AtomicBool, &AtomicU64) -> Result<(), String> + Send + Sync + 'static) -> Result<f32, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let bytes = Arc::new(AtomicU64::new(0));
    let error: Arc<Mutex<Option<String>>> = Default::default();
    let work = Arc::new(work);
    let threads: Vec<_> = (0..conns).map(|_| {
        let (stop, bytes, error, work) = (stop.clone(), bytes.clone(), error.clone(), work.clone());
        std::thread::spawn(move || if let Err(e) = work(&stop, &bytes) { *error.lock().unwrap() = Some(e); })
    }).collect();
    let t0 = Instant::now();
    let mut samples: Vec<(f32, u64)> = vec![(0.0, 0)];
    loop {
        std::thread::sleep(Duration::from_millis(125));
        let now = (t0.elapsed().as_secs_f32(), bytes.load(Relaxed));
        samples.push(now);
        // live: the last second
        let from = samples.iter().rev().find(|s| now.0 - s.0 >= 1.0).copied().unwrap_or(samples[0]);
        live(mbit(from, now));
        if !current(run) || now.0 >= PHASE_S || now.1 >= budget || threads.iter().all(|t| t.is_finished()) { break; }
    }
    // the threads see this after their current 64 KB; nothing waits for them
    stop.store(true, Relaxed);
    let last = *samples.last().unwrap();
    if last.1 == 0 && current(run) {
        return Err(error.lock().unwrap().take().unwrap_or_else(|| "No answer from the test server".into()));
    }
    // a budget used up within the ramp-up leaves nothing after it: then the whole time counts
    let from = samples.iter().find(|s| s.0 >= RAMP_S && last.0 - s.0 >= 0.5).copied().unwrap_or(samples[0]);
    Ok(mbit(from, last))
}

fn mbit(a: (f32, u64), b: (f32, u64)) -> f32 { ((b.1 - a.1) as f64 * 8.0 / 1e6 / (b.0 - a.0).max(0.001) as f64) as f32 }

// ------------------------------------------------------------------ WinHTTP

struct H(*mut core::ffi::c_void);
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

/// One connection (kept alive between its requests). Fields drop in order: connection, session.
struct Conn { c: H, _s: H }
struct Resp(H);

fn net_error(e: windows::core::Error) -> String {
    match (e.code().0 as u32) & 0xFFFF {
        12007 | 12029 => "No internet connection".into(),
        12002 => "The test server took too long to answer".into(),
        c => format!("The connection to the test server failed ({c})"),
    }
}

impl Conn {
    fn new() -> Result<Conn, String> {
        unsafe {
            let s = H(WinHttpOpen(w!("GalaxyTaskbar"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
            if s.0.is_null() { return Err("Windows' web client isn't available".into()); }
            let _ = WinHttpSetTimeouts(s.0, 5000, 5000, 5000, 8000);
            let c = H(WinHttpConnect(s.0, HOST, INTERNET_DEFAULT_HTTPS_PORT, 0));
            if c.0.is_null() { return Err("No internet connection".into()); }
            Ok(Conn { c, _s: s })
        }
    }

    fn request(&self, verb: PCWSTR, path: &str) -> Result<H, String> {
        let r = H(unsafe { WinHttpOpenRequest(self.c.0, verb, &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE) });
        if r.0.is_null() { Err("No internet connection".into()) } else { Ok(r) }
    }

    fn get(&self, bytes: u64) -> Result<Resp, String> {
        let r = self.request(w!("GET"), &format!("/__down?bytes={bytes}"))?;
        unsafe { WinHttpSendRequest(r.0, None, None, 0, 0, 0) }.map_err(net_error)?;
        finish(&r)?;
        Ok(Resp(r))
    }

    fn post(&self, len: u64, buf: &[u8], stop: &AtomicBool, bytes: &AtomicU64) -> Result<(), String> {
        let r = self.request(w!("POST"), &format!("/__up?bytes={len}"))?;
        let head: Vec<u16> = "Content-Type: application/octet-stream".encode_utf16().collect();
        unsafe { WinHttpSendRequest(r.0, Some(&head), None, 0, len as u32, 0) }.map_err(net_error)?;
        let mut left = len;
        while left > 0 {
            if stop.load(Relaxed) { return Ok(()); } // dropping the request closes it
            let n = left.min(buf.len() as u64) as u32;
            let mut wrote = 0u32;
            unsafe { WinHttpWriteData(r.0, Some(buf.as_ptr() as _), n, &mut wrote) }.map_err(net_error)?;
            if wrote == 0 { return Err("The upload was interrupted".into()); }
            bytes.fetch_add(wrote as u64, Relaxed);
            left -= wrote as u64;
        }
        finish(&r)?;
        Resp(r).drain();
        Ok(())
    }
}

/// Wait for the answer and check its status.
fn finish(r: &H) -> Result<(), String> {
    unsafe { WinHttpReceiveResponse(r.0, std::ptr::null_mut()) }.map_err(net_error)?;
    let mut buf = [0u16; 16];
    let mut len = std::mem::size_of_val(&buf) as u32;
    unsafe { WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE, PCWSTR::null(), Some(buf.as_mut_ptr() as _), &mut len, std::ptr::null_mut()) }.map_err(net_error)?;
    match String::from_utf16_lossy(&buf[..(len as usize / 2).min(16)]).trim().parse::<u32>() {
        Ok(200) => Ok(()),
        Ok(429) => Err("Too many tests in a short time. Try again later".into()),
        Ok(s) => Err(format!("The test server answered {s}")),
        Err(_) => Err("The test server gave no valid answer".into()),
    }
}

impl Resp {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        let mut n = 0u32;
        unsafe { WinHttpReadData(self.0.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) }.map_err(net_error)?;
        Ok(n as usize)
    }
    /// Read to the end, so the connection can be used again.
    fn drain(&mut self) {
        let mut b = [0u8; 1024];
        while self.read(&mut b).is_ok_and(|n| n > 0) {}
    }
}
