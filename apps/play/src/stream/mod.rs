//! A streaming session: launch/resume on the host, then moonlight-common-c (RTSP handshake, ENet
//! control stream, RTP video/audio with FEC, input) with our decoder, audio and input callbacks.
//!
//! moonlight-common-c's callbacks are plain C functions without a user pointer, so the live
//! session's shared state sits in one global (only one stream runs at a time).

pub mod audio;
pub mod crypto;
pub mod ffi;
pub mod gamepad;
pub mod input;
pub mod stats;
pub mod video;

use std::collections::VecDeque;
use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::IMFSample;

use crate::config::{self, Audio, Codec};
use crate::gfx::video::Colorimetry;
use crate::nv::cert::Identity;
use crate::nv::host::{LaunchParams, Target};
use crate::sys::shell::log;
use ffi::*;

pub enum Event {
    Stage(String),
    Started,
    Failed(String),
    /// The connection ended by itself (host quit, network); the text says why.
    Terminated(String),
    Poor(bool),
    /// The session thread finished (after stop or failure).
    Stopped,
}

/// A decoded frame waiting to be shown (the sample keeps its texture out of the decoder's pool).
pub struct Frame {
    _sample: IMFSample,
    pub tex: ID3D11Texture2D,
    pub slice: u32,
    pub width: u32,
    pub height: u32,
    pub receive_us: u64,
    pub color: Colorimetry,
}

struct Shared {
    device: ID3D11Device,
    events: Mutex<Sender<Event>>,
    wake: Box<dyn Fn() + Send + Sync>,
    rumble: Box<dyn Fn(u16, u16, u16) + Send + Sync>,
    /// Decoded frames waiting for the screen: 1 (always the newest) or up to 3 with frame pacing.
    frames: Mutex<VecDeque<Frame>>,
    max_frames: usize,
    decoder: Mutex<Option<video::Decoder>>,
    audio: Mutex<Option<audio::AudioOut>>,
    stats: stats::Stats,
    color: Mutex<Colorimetry>,
    buf: Mutex<Vec<u8>>,
    decoder_name: Mutex<String>,
    stage_error: Mutex<Option<String>>,
}

// COM pointers inside are free-threaded (MTA / multithread-protected D3D11 device).
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

static SHARED: Mutex<Option<Arc<Shared>>> = Mutex::new(None);
fn shared() -> Option<Arc<Shared>> { SHARED.lock().unwrap().clone() }
fn send(sh: &Shared, e: Event) { let _ = sh.events.lock().unwrap().send(e); (sh.wake)(); }

thread_local! { static THREAD_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// First call on a moonlight-common-c thread: COM (MTA) and a high priority.
fn thread_init() {
    THREAD_SET.with(|t| if !t.get() {
        t.set(true);
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        crate::sys::gaming::thread_priority(true);
    });
}

// ----------------------------------------------------------------------------------------- video

unsafe extern "C" fn dr_setup(format: c_int, w: c_int, h: c_int, fps: c_int, _ctx: *mut c_void, _flags: c_int) -> c_int {
    let Some(sh) = shared() else { return -1 };
    thread_init();
    match video::Decoder::new(&sh.device, format, w as u32, h as u32, fps as u32) {
        Ok(d) => {
            let ten = format & VIDEO_FORMAT_MASK_10BIT != 0;
            let codec = if format & VIDEO_FORMAT_MASK_AV1 != 0 { if ten { "AV1 10-bit" } else { "AV1" } }
                else if format & VIDEO_FORMAT_MASK_H265 != 0 { if ten { "HEVC Main10" } else { "HEVC" } } else { "H.264" };
            log(&format!("video: {codec} {w}x{h}@{fps} via {}", d.name));
            *sh.decoder_name.lock().unwrap() = format!("{codec} · {}", d.name);
            sh.color.lock().unwrap().hdr = false;
            *sh.decoder.lock().unwrap() = Some(d);
            0
        }
        Err(e) => {
            log(&format!("video: {e}"));
            *sh.stage_error.lock().unwrap() = Some(e);
            -1
        }
    }
}

unsafe extern "C" fn dr_cleanup() {
    if let Some(sh) = shared() {
        sh.frames.lock().unwrap().clear();
        *sh.decoder.lock().unwrap() = None;
    }
}

unsafe extern "C" fn dr_submit(du: *mut DECODE_UNIT) -> c_int {
    let Some(sh) = shared() else { return DR_OK };
    thread_init();
    let du = unsafe { &*du };
    let c = &sh.stats.c;
    c.received.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    c.bytes.fetch_add(du.fullLength.max(0) as u64, std::sync::atomic::Ordering::Relaxed);
    sh.stats.frame_number(du.frameNumber);
    if du.frameHostProcessingLatency > 0 {
        c.host_lat.fetch_add(du.frameHostProcessingLatency as u64, std::sync::atomic::Ordering::Relaxed);
        c.host_lat_n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    // the decode unit arrives as a list of NAL buffers: one contiguous access unit for the decoder
    let mut buf = sh.buf.lock().unwrap();
    buf.clear();
    let mut e = du.bufferList;
    while !e.is_null() {
        let en = unsafe { &*e };
        if en.length > 0 { buf.extend_from_slice(unsafe { std::slice::from_raw_parts(en.data as *const u8, en.length as usize) }); }
        e = en.next;
    }
    {
        let mut col = sh.color.lock().unwrap();
        col.space = du.colorspace;
        col.hdr = du.hdrActive;
    }
    let t0 = Instant::now();
    let mut dec = sh.decoder.lock().unwrap();
    let Some(d) = dec.as_mut() else { return DR_NEED_IDR };
    let out = d.decode(&buf, du.frameType == FRAME_TYPE_IDR);
    let (w, h) = (d.width, d.height);
    drop(dec);
    drop(buf);
    let samples = match out {
        Ok(s) => s,
        Err(e) => {
            log(&format!("video: decode failed: {e}"));
            c.decode_errors.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return DR_NEED_IDR;
        }
    };
    stats::Stats::push(&c.decode_us, t0.elapsed().as_micros() as u32);
    let color = *sh.color.lock().unwrap();
    for s in samples {
        let Some((tex, slice)) = video::texture(&s) else { continue };
        c.decoded.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let f = Frame { _sample: s, tex, slice, width: w, height: h, receive_us: du.receiveTimeUs, color };
        // without pacing only the newest frame matters: an unshown older one is dropped (counted)
        let mut q = sh.frames.lock().unwrap();
        q.push_back(f);
        while q.len() > sh.max_frames { q.pop_front(); c.pacing_dropped.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
    }
    (sh.wake)();
    DR_OK
}

// ----------------------------------------------------------------------------------------- audio

unsafe extern "C" fn ar_init(_cfg: c_int, opus: *const OPUS_MULTISTREAM_CONFIGURATION, _ctx: *mut c_void, _flags: c_int) -> c_int {
    let Some(sh) = shared() else { return -1 };
    let o = unsafe { &*opus };
    match audio::AudioOut::new(o) {
        Ok(a) => { log(&format!("audio: Opus {} ch, {} streams", o.channelCount, o.streams)); *sh.audio.lock().unwrap() = Some(a); 0 }
        Err(e) => { log(&format!("audio: {e}")); -1 }
    }
}

unsafe extern "C" fn ar_cleanup() { if let Some(sh) = shared() { *sh.audio.lock().unwrap() = None; } }

unsafe extern "C" fn ar_play(data: *mut c_char, len: c_int) {
    let Some(sh) = shared() else { return };
    thread_init();
    let d = if data.is_null() || len <= 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(data as *const u8, len as usize) } };
    if let Some(a) = sh.audio.lock().unwrap().as_mut() { a.play(d); }
}

// ------------------------------------------------------------------------------------ connection

unsafe extern "C" fn cl_stage_starting(stage: c_int) {
    if let Some(sh) = shared() { send(&sh, Event::Stage(cstr(unsafe { LiGetStageName(stage) }))); }
}

unsafe extern "C" fn cl_stage_failed(stage: c_int, err: c_int) {
    let Some(sh) = shared() else { return };
    let name = cstr(unsafe { LiGetStageName(stage) });
    let ports = ports_text(unsafe { LiGetPortFlagsFromStage(stage) });
    let mut g = sh.stage_error.lock().unwrap();
    if g.is_none() {
        *g = Some(format!("{name} failed (error {err}).{}", if ports.is_empty() { String::new() } else { format!(" Check that the host's firewall allows {ports}.") }));
    }
}

unsafe extern "C" fn cl_terminated(err: c_int) {
    let Some(sh) = shared() else { return };
    let ports = ports_text(unsafe { LiGetPortFlagsFromTerminationErrorCode(err) });
    let msg = match err {
        ML_ERROR_GRACEFUL_TERMINATION => "The host ended the stream.".to_string(),
        ML_ERROR_NO_VIDEO_TRAFFIC => format!("No video arrived from the host.{}", if ports.is_empty() { String::new() } else { format!(" Its firewall may block {ports}.") }),
        ML_ERROR_NO_VIDEO_FRAME => "The network is too poor to keep the picture going. Try a lower bitrate (Battery preset) or move closer to the router.".into(),
        ML_ERROR_PROTECTED_CONTENT => "The host is showing protected (DRM) content, which can't be streamed.".into(),
        ML_ERROR_UNEXPECTED_EARLY_TERMINATION => "The stream stopped right after it started. Check the host (Sunshine log) and try again.".into(),
        e => format!("The connection was lost (error {e})."),
    };
    send(&sh, Event::Terminated(msg));
}

unsafe extern "C" fn cl_rumble(n: u16, low: u16, high: u16) { if let Some(sh) = shared() { (sh.rumble)(n, low, high); } }

unsafe extern "C" fn cl_status(status: c_int) { if let Some(sh) = shared() { send(&sh, Event::Poor(status == CONN_STATUS_POOR)); } }

unsafe extern "C" fn cl_hdr(on: bool) { if let Some(sh) = shared() { sh.color.lock().unwrap().hdr = on; } }

fn ports_text(flags: u32) -> String {
    if flags == 0 { return String::new(); }
    let mut buf = [0 as c_char; 256];
    unsafe { LiStringifyPortFlags(flags, c", ".as_ptr(), buf.as_mut_ptr(), buf.len() as c_int) };
    cstr(buf.as_ptr())
}

// --------------------------------------------------------------------------------------- session

/// Everything needed to start a stream.
pub struct Start {
    pub address: String,
    pub cert: Vec<u8>,
    pub https_port: u16,
    pub id: Arc<Identity>,
    pub app_id: u32,
    pub resume: bool,
    pub s: config::Stream,
    pub app_version: String,
    pub gfe_version: String,
    pub codec_support: i32,
    pub hevc_ok: bool,
    pub gamepad_mask: u16,
    /// Refresh rate × 100 of the monitor the window is on.
    pub refresh_x100: i32,
}

pub struct Session {
    pub rx: Receiver<Event>,
    shared: Arc<Shared>,
    stop_tx: Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub started: bool,
    pub stopping: bool,
}

impl Session {
    pub fn start(p: Start, device: ID3D11Device, wake: impl Fn() + Send + Sync + 'static, rumble: impl Fn(u16, u16, u16) + Send + Sync + 'static) -> Session {
        let (tx, rx) = channel();
        let sh = Arc::new(Shared {
            device, events: Mutex::new(tx), wake: Box::new(wake), rumble: Box::new(rumble), frames: Mutex::new(VecDeque::new()),
            max_frames: if p.s.frame_pacing { 3 } else { 1 }, decoder: Mutex::new(None),
            audio: Mutex::new(None), stats: stats::Stats::new(), color: Mutex::new(Colorimetry { space: COLORSPACE_REC_709 as u8, full_range: false, hdr: false }),
            buf: Mutex::new(Vec::with_capacity(1 << 20)), decoder_name: Mutex::new(String::new()), stage_error: Mutex::new(None),
        });
        *SHARED.lock().unwrap() = Some(sh.clone());
        let (stop_tx, stop_rx) = channel::<bool>();
        let sh2 = sh.clone();
        let thread = std::thread::Builder::new().name("session".into()).spawn(move || run(p, sh2, stop_rx)).ok();
        Session { rx, shared: sh, stop_tx, thread, started: false, stopping: false }
    }

    /// Next decoded frame to show (the newest one unless frame pacing queues them).
    pub fn take_frame(&self) -> Option<Frame> { self.shared.frames.lock().unwrap().pop_front() }
    pub fn pending_frames(&self) -> usize { self.shared.frames.lock().unwrap().len() }

    pub fn stats(&self) -> &stats::Counters { &self.shared.stats.c }
    pub fn tick_stats(&self) -> stats::Snapshot {
        let mut s = self.shared.stats.tick();
        if let Some(a) = self.shared.audio.lock().unwrap().as_ref() {
            s.audio_dropped_ms = a.stats.dropped_ms.load(std::sync::atomic::Ordering::Relaxed);
            s.audio_underruns = a.stats.underruns.load(std::sync::atomic::Ordering::Relaxed);
        }
        s
    }
    pub fn decoder_name(&self) -> String { self.shared.decoder_name.lock().unwrap().clone() }

    /// End the stream (non-blocking; `Event::Stopped` follows). `quit_app` also quits the game.
    pub fn stop(&mut self, quit_app: bool) {
        if self.stopping { return; }
        self.stopping = true;
        if !self.started { unsafe { LiInterruptConnection() }; }
        let _ = self.stop_tx.send(quit_app);
    }

    /// Wait for the session thread (after `Event::Stopped`).
    pub fn join(&mut self) { if let Some(t) = self.thread.take() { let _ = t.join(); } }
}

fn run(p: Start, sh: Arc<Shared>, stop: Receiver<bool>) {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let target = Target { address: &p.address, id: &p.id, server_cert: &p.cert, https_port: p.https_port };
    let quit = connect(&p, &target, &sh, &stop);
    if let Some(true) = quit {
        if let Err(e) = target.quit_app() { log(&format!("quit app: {e}")); }
    }
    *SHARED.lock().unwrap() = None;
    send(&sh, Event::Stopped);
}

/// Returns Some(quit_app) once stopped by the user, None after a failure.
fn connect(p: &Start, target: &Target, sh: &Arc<Shared>, stop: &Receiver<bool>) -> Option<bool> {
    let s = &p.s;
    let mut sc: STREAM_CONFIGURATION = unsafe { std::mem::zeroed() };
    unsafe { LiInitializeStreamConfiguration(&mut sc) };
    sc.width = s.width as c_int;
    sc.height = s.height as c_int;
    sc.fps = s.fps as c_int;
    sc.bitrate = s.bitrate_kbps as c_int;
    sc.packetSize = 1392;
    sc.streamingRemotely = STREAM_CFG_AUTO;
    sc.audioConfiguration = if s.audio == Audio::Surround51 { AUDIO_CONFIGURATION_51_SURROUND } else { AUDIO_CONFIGURATION_STEREO };
    // AV1 also lists HEVC/H.264, so a host without an AV1 encoder falls back by itself
    let av1 = s.codec == Codec::Av1 && video::av1_ok();
    let hevc = (s.codec == Codec::Hevc || av1) && p.hevc_ok;
    sc.supportedVideoFormats = VIDEO_FORMAT_H264 | if hevc { VIDEO_FORMAT_H265 | if s.hdr { VIDEO_FORMAT_H265_MAIN10 } else { 0 } } else { 0 }
        | if av1 { VIDEO_FORMAT_AV1_MAIN8 | if s.hdr { VIDEO_FORMAT_AV1_MAIN10 } else { 0 } } else { 0 };
    // the host paces frames for this display: the real refresh rate (144 Hz monitors on the desktop)
    sc.clientRefreshRateX100 = p.refresh_x100;
    sc.colorSpace = COLORSPACE_REC_709;
    sc.colorRange = COLOR_RANGE_LIMITED;
    sc.encryptionFlags = ENCFLG_AUDIO;
    let _ = getrandom::getrandom(&mut sc.remoteInputAesKey);
    let _ = getrandom::getrandom(&mut sc.remoteInputAesIv);
    let ri_key_id = i32::from_be_bytes([sc.remoteInputAesIv[0], sc.remoteInputAesIv[1], sc.remoteInputAesIv[2], sc.remoteInputAesIv[3]]);
    let surround_info = {
        let a = sc.audioConfiguration;
        (((a >> 16) & 0xFFFF) << 16) | ((a >> 8) & 0xFF)
    };
    send(sh, Event::Stage(if p.resume { "Resuming the app".into() } else { "Starting the app on the host".into() }));
    let lp = LaunchParams { width: s.width, height: s.height, fps: s.fps, sops: s.sops, ri_key: sc.remoteInputAesKey, ri_key_id,
        local_audio: s.audio_on_host, surround_info, gamepad_mask: p.gamepad_mask, hdr: hevc && s.hdr,
        core_params: cstr(unsafe { LiGetLaunchUrlQueryParameters() }) };
    let url = match target.launch(p.app_id, p.resume, &lp) {
        Ok(u) => u,
        Err(e) => { send(sh, Event::Failed(e)); return None; }
    };
    if let Ok(q) = stop.try_recv() { return Some(q); }

    let c_addr = CString::new(p.address.trim_matches(|c| c == '[' || c == ']')).unwrap_or_default();
    let c_app = CString::new(p.app_version.as_str()).unwrap_or_default();
    let c_gfe = CString::new(p.gfe_version.as_str()).unwrap_or_default();
    let c_url = url.and_then(|u| CString::new(u).ok());
    let mut si: SERVER_INFORMATION = unsafe { std::mem::zeroed() };
    unsafe { LiInitializeServerInformation(&mut si) };
    si.address = c_addr.as_ptr();
    si.serverInfoAppVersion = c_app.as_ptr();
    si.serverInfoGfeVersion = if p.gfe_version.is_empty() { std::ptr::null() } else { c_gfe.as_ptr() };
    si.rtspSessionUrl = c_url.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
    si.serverCodecModeSupport = p.codec_support;

    let mut cl: CONNECTION_LISTENER_CALLBACKS = unsafe { std::mem::zeroed() };
    unsafe { LiInitializeConnectionCallbacks(&mut cl) };
    cl.stageStarting = Some(cl_stage_starting);
    cl.stageFailed = Some(cl_stage_failed);
    cl.connectionTerminated = Some(cl_terminated);
    cl.rumble = Some(cl_rumble);
    cl.connectionStatusUpdate = Some(cl_status);
    cl.setHdrMode = Some(cl_hdr);
    let mut dr: DECODER_RENDERER_CALLBACKS = unsafe { std::mem::zeroed() };
    unsafe { LiInitializeVideoCallbacks(&mut dr) };
    dr.setup = Some(dr_setup);
    dr.cleanup = Some(dr_cleanup);
    dr.submitDecodeUnit = Some(dr_submit);
    let mut ar: AUDIO_RENDERER_CALLBACKS = unsafe { std::mem::zeroed() };
    unsafe { LiInitializeAudioCallbacks(&mut ar) };
    ar.init = Some(ar_init);
    ar.cleanup = Some(ar_cleanup);
    ar.decodeAndPlaySample = Some(ar_play);

    let r = unsafe { LiStartConnection(&mut si, &mut sc, &mut cl, &mut dr, &mut ar, std::ptr::null_mut(), 0, std::ptr::null_mut(), 0) };
    if r != 0 {
        if let Ok(q) = stop.try_recv() { return Some(q); } // cancelled by the user
        let why = sh.stage_error.lock().unwrap().take().unwrap_or_else(|| format!("Couldn't connect (error {r})."));
        send(sh, Event::Failed(why));
        return None;
    }
    send(sh, Event::Started);
    let quit = stop.recv().unwrap_or(false);
    unsafe { LiStopConnection() };
    Some(quit)
}
