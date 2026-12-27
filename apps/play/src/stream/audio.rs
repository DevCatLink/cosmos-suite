//! Stream audio: Opus (libopus multistream decoder, stereo or 5.1) → WASAPI shared mode at low
//! latency. IAudioClient3 with the engine's smallest period when the device allows our format,
//! otherwise a classic 10 ms shared stream with Windows' converter (e.g. 5.1 → stereo speakers).
//!
//! moonlight-common-c hands us 5–10 ms Opus packets on its audio thread; they are decoded there
//! into a small ring buffer. A render thread (MMCSS "Pro Audio") fills the device whenever WASAPI
//! signals, from that ring. The ring is kept short: if it grows past ~40 ms (network burst,
//! clock drift) the oldest audio is dropped so latency doesn't creep up.

use std::collections::VecDeque;
use std::ffi::c_int;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use super::ffi::*;
use crate::sys::shell::log;

const RATE: u32 = 48_000;
/// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT (32-bit float samples).
const SUBTYPE_FLOAT: windows::core::GUID = windows::core::GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// IMMDevice::Activate through the vtable (slot 3), so the PROPVARIANT-dependent bindings aren't needed.
unsafe fn activate<T: Interface>(dev: &IMMDevice) -> windows::core::Result<T> {
    unsafe {
        let vt = *(dev.as_raw() as *const *const usize);
        let f: extern "system" fn(*mut core::ffi::c_void, *const windows::core::GUID, u32, *const core::ffi::c_void, *mut *mut core::ffi::c_void) -> windows::core::HRESULT
            = std::mem::transmute(*vt.add(3));
        let mut out = std::ptr::null_mut();
        f(dev.as_raw(), &T::IID, CLSCTX_ALL.0, std::ptr::null(), &mut out).ok()?;
        Ok(T::from_raw(out))
    }
}

struct Ring { buf: VecDeque<f32>, channels: usize }

pub struct AudioOut {
    dec: *mut OpusMSDecoder,
    channels: usize,
    frame: usize,
    pcm: Vec<f32>,
    ring: Arc<Mutex<Ring>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub stats: Arc<AudioStats>,
}

#[derive(Default)]
pub struct AudioStats { pub dropped_ms: AtomicU64, pub underruns: AtomicU64, pub device_ms: AtomicU64 }

// The decoder state is only touched from moonlight-common-c's audio thread.
unsafe impl Send for AudioOut {}

impl AudioOut {
    pub fn new(cfg: &OPUS_MULTISTREAM_CONFIGURATION) -> Result<AudioOut, String> {
        let mut e: c_int = 0;
        let dec = unsafe { opus_multistream_decoder_create(cfg.sampleRate, cfg.channelCount, cfg.streams, cfg.coupledStreams, cfg.mapping.as_ptr(), &mut e) };
        if dec.is_null() || e != 0 { return Err(format!("Opus decoder error {e}")); }
        let channels = cfg.channelCount.max(1) as usize;
        let ring = Arc::new(Mutex::new(Ring { buf: VecDeque::with_capacity(RATE as usize / 10 * channels), channels }));
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(AudioStats::default());
        let (r, s, st) = (ring.clone(), stop.clone(), stats.clone());
        let thread = std::thread::Builder::new().name("audio-out".into()).spawn(move || render_thread(r, s, st, channels)).ok();
        Ok(AudioOut { dec, channels, frame: cfg.samplesPerFrame.max(240) as usize, pcm: vec![0.0; 5760 * channels], ring, stop, thread, stats })
    }

    /// One Opus packet from the host (or a lost one: `data` empty → packet-loss concealment).
    pub fn play(&mut self, data: &[u8]) {
        let n = unsafe {
            opus_multistream_decode_float(self.dec, if data.is_empty() { std::ptr::null() } else { data.as_ptr() }, data.len() as i32,
                self.pcm.as_mut_ptr(), (self.pcm.len() / self.channels) as c_int, 0)
        };
        if n <= 0 { return; }
        let samples = &self.pcm[..n as usize * self.channels];
        let mut r = self.ring.lock().unwrap();
        r.buf.extend(samples.iter().copied());
        // keep at most ~40 ms (plus one packet) queued
        let max = (RATE as usize / 25 + self.frame) * self.channels;
        if r.buf.len() > max {
            let extra = r.buf.len() - max / 2;
            let extra = extra - extra % self.channels;
            r.buf.drain(..extra);
            self.stats.dropped_ms.fetch_add((extra / self.channels) as u64 * 1000 / RATE as u64, Ordering::Relaxed);
        }
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
        unsafe { opus_multistream_decoder_destroy(self.dec) };
    }
}

/// The event WASAPI signals; closed again also when opening the device fails half-way.
struct Event(HANDLE);
impl Drop for Event { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

struct Device { client: IAudioClient, render: IAudioRenderClient, frames: u32, event: Event, id: String }

impl Drop for Device {
    fn drop(&mut self) { unsafe { let _ = self.client.Stop(); } }
}

/// The endpoint id of Windows' current output device.
fn default_id() -> Option<String> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        device_id(&en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?)
    }
}

unsafe fn device_id(dev: &IMMDevice) -> Option<String> {
    unsafe {
        let p = dev.GetId().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn open(channels: usize) -> Result<Device, String> {
    let e = |x: windows::core::Error| format!("{} (0x{:08X})", x.message(), x.code().0);
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(e)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(e)?;
        let mask = if channels == 6 { 0x3F } else { 0x3 }; // FL FR (FC LFE BL BR)
        let fmt = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX { wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16, nChannels: channels as u16, nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 4 * channels as u32, nBlockAlign: 4 * channels as u16, wBitsPerSample: 32, cbSize: 22 },
            Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: 32 },
            dwChannelMask: mask,
            SubFormat: SUBTYPE_FLOAT,
        };
        let pf = &fmt.Format as *const WAVEFORMATEX;
        let event = Event(CreateEventW(None, false, false, None).map_err(e)?);
        // 1. IAudioClient3: smallest engine period (often 2.5–5 ms instead of 10 ms)
        let mut client: Option<IAudioClient> = None;
        if let Ok(c3) = activate::<IAudioClient3>(&dev) {
            let (mut def, mut fund, mut min, mut max) = (0u32, 0u32, 0u32, 0u32);
            if c3.GetSharedModeEnginePeriod(pf, &mut def, &mut fund, &mut min, &mut max).is_ok()
                && c3.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, min, pf, None).is_ok() {
                log(&format!("audio: IAudioClient3, period {min} frames ({:.1} ms)", min as f32 * 1000.0 / RATE as f32));
                client = Some(c3.cast().map_err(e)?);
            }
        }
        // 2. classic shared stream, Windows converts the format (channels, rate) if needed
        let client = match client {
            Some(c) => c,
            None => {
                let c = activate::<IAudioClient>(&dev).map_err(e)?;
                c.Initialize(AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    100_000, 0, pf, None).map_err(e)?;
                log("audio: shared stream, 10 ms");
                c
            }
        };
        client.SetEventHandle(event.0).map_err(e)?;
        let frames = client.GetBufferSize().map_err(e)?;
        let render: IAudioRenderClient = client.GetService().map_err(e)?;
        Ok(Device { client, render, frames, event, id: device_id(&dev).unwrap_or_default() })
    }
}

use windows::core::Interface;

fn render_thread(ring: Arc<Mutex<Ring>>, stop: Arc<AtomicBool>, stats: Arc<AudioStats>, channels: usize) {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let _mm = crate::sys::gaming::Mmcss::pro_audio();
    let mut dev: Option<Device> = None;
    let mut started = false;
    let mut retry = std::time::Instant::now();
    let mut looked = std::time::Instant::now();
    while !stop.load(Ordering::Acquire) {
        if dev.is_none() {
            if retry > std::time::Instant::now() { std::thread::sleep(std::time::Duration::from_millis(50)); continue; }
            match open(channels) {
                Ok(d) => { dev = Some(d); started = false; }
                Err(e) => { log(&format!("audio: {e}")); retry = std::time::Instant::now() + std::time::Duration::from_secs(2); continue; }
            }
        }
        // another output became Windows' default (earbuds connected, a monitor plugged in): go there
        if looked.elapsed() > std::time::Duration::from_secs(1) {
            looked = std::time::Instant::now();
            if default_id().is_some_and(|id| dev.as_ref().is_some_and(|d| id != d.id)) {
                log("audio: the output device changed");
                dev = None;
                retry = std::time::Instant::now();
                continue;
            }
        }
        let d = dev.as_ref().unwrap();
        // no signal for 100 ms: the device may be gone, which only the padding call below tells
        if started && unsafe { WaitForSingleObject(d.event.0, 100) } != WAIT_OBJECT_0 && unsafe { d.client.GetCurrentPadding() }.is_ok() { continue; }
        let padding = match unsafe { d.client.GetCurrentPadding() } {
            Ok(p) => p,
            Err(_) => { dev = None; retry = std::time::Instant::now() + std::time::Duration::from_secs(1); continue; } // device gone
        };
        stats.device_ms.store(padding as u64 * 1000 / RATE as u64, Ordering::Relaxed);
        let free = d.frames.saturating_sub(padding) as usize;
        if free == 0 { continue; }
        let mut r = ring.lock().unwrap();
        // before the first start, wait for ~10 ms of audio so the device doesn't start starved
        if !started && r.buf.len() < (RATE as usize / 100) * r.channels { drop(r); std::thread::sleep(std::time::Duration::from_millis(2)); continue; }
        let avail = r.buf.len() / r.channels;
        // write what we have; pad with silence only when the device is about to run dry
        let low = (d.frames / 4) as usize;
        let starving = started && (padding as usize) < low;
        let n = free.min(if starving { avail.max(low - padding as usize) } else { avail });
        if n == 0 { continue; }
        unsafe {
            let Ok(p) = d.render.GetBuffer(n as u32) else { dev = None; retry = std::time::Instant::now() + std::time::Duration::from_secs(1); continue };
            let out = std::slice::from_raw_parts_mut(p as *mut f32, n * channels);
            let have = avail.min(n);
            for (o, v) in out.iter_mut().zip(r.buf.drain(..have * channels)) { *o = v; }
            if have < n {
                out[have * channels..].fill(0.0); // underrun: silence
                stats.underruns.fetch_add(1, Ordering::Relaxed);
            }
            let _ = d.render.ReleaseBuffer(n as u32, 0);
        }
        drop(r);
        if !started {
            started = unsafe { d.client.Start() }.is_ok();
            // a full buffer that never plays would spin here: open the device again instead
            if !started { dev = None; retry = std::time::Instant::now() + std::time::Duration::from_secs(1); }
        }
    }
}
