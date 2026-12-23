//! "Find laptop": the paired phone sends `find_phone{stop:false}` and this laptop rings loudly
//! for up to 30 s, even when muted (master volume and mute are restored afterwards).
//! Stops on `find_phone{stop:true}`, the pop-up's Stop, the Now Bar's Stop, or the timeout.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

use crate::hub;

const MAX: Duration = Duration::from_secs(30);
static RINGING: AtomicBool = AtomicBool::new(false);
/// Bumped by `stop`, so the ringing thread notices without a timer per tick.
static GEN: AtomicU64 = AtomicU64::new(0);
static WAV: OnceLock<Vec<u8>> = OnceLock::new();

pub fn ringing() -> bool { RINGING.load(Ordering::Relaxed) }

/// A 1-second two-tone alarm as a 16-bit mono WAV (looped by PlaySound).
fn wav() -> &'static [u8] {
    WAV.get_or_init(|| {
        const RATE: u32 = 22050;
        let mut pcm: Vec<i16> = Vec::with_capacity(RATE as usize);
        let mut tone = |hz: f32, secs: f32, amp: f32| {
            let n = (RATE as f32 * secs) as usize;
            for i in 0..n {
                // short fade in/out so the beeps don't click
                let env = (i.min(n - i) as f32 / 200.0).min(1.0);
                pcm.push(((i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * amp * env * 32767.0) as i16);
            }
        };
        tone(1000.0, 0.22, 0.95);
        tone(0.0, 0.08, 0.0);
        tone(1320.0, 0.22, 0.95);
        tone(0.0, 0.48, 0.0);
        let data_len = (pcm.len() * 2) as u32;
        let mut w = Vec::with_capacity(44 + data_len as usize);
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data_len).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        for v in [1u16, 1] { w.extend_from_slice(&v.to_le_bytes()); } // PCM, mono
        for v in [RATE, RATE * 2] { w.extend_from_slice(&v.to_le_bytes()); }
        for v in [2u16, 16] { w.extend_from_slice(&v.to_le_bytes()); }
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data_len.to_le_bytes());
        for s in pcm { w.extend_from_slice(&s.to_le_bytes()); }
        w
    })
}

fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = e.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

/// Start ringing (no-op if already ringing).
pub fn start() {
    if RINGING.swap(true, Ordering::AcqRel) { return; }
    let my_gen = GEN.load(Ordering::Acquire);
    hub::toast(hub::Toast::FindLaptop);
    crate::live::poke();
    let _ = std::thread::Builder::new().name("ring".into()).spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        // full volume, unmuted; remember what the user had
        let ep = endpoint();
        let saved = ep.as_ref().and_then(|v| unsafe { Some((v.GetMasterVolumeLevelScalar().ok()?, v.GetMute().ok()?.as_bool())) });
        if let Some(v) = &ep { unsafe { let _ = v.SetMute(false, std::ptr::null()); let _ = v.SetMasterVolumeLevelScalar(1.0, std::ptr::null()); } }
        let w = wav();
        unsafe { let _ = PlaySoundW(windows::core::PCWSTR(w.as_ptr() as _), None, SND_MEMORY | SND_ASYNC | SND_LOOP | SND_NODEFAULT); }
        let t0 = Instant::now();
        while GEN.load(Ordering::Acquire) == my_gen && t0.elapsed() < MAX {
            std::thread::sleep(Duration::from_millis(250));
        }
        unsafe { let _ = PlaySoundW(windows::core::PCWSTR::null(), None, SND_FLAGS(0)); }
        if let (Some(v), Some((vol, mute))) = (&ep, saved) {
            unsafe { let _ = v.SetMasterVolumeLevelScalar(vol, std::ptr::null()); let _ = v.SetMute(mute, std::ptr::null()); }
        }
        RINGING.store(false, Ordering::Release);
        hub::with(|s| s.toasts.retain(|t| !matches!(t.toast, hub::Toast::FindLaptop)));
        crate::live::poke();
    });
}

pub fn stop() {
    GEN.fetch_add(1, Ordering::AcqRel);
}
