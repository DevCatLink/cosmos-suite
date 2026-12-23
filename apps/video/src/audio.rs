//! Timeline audio: a mixer (shared by playback and export) and XAudio2 output.
//! Mixing runs on the UI thread in small chunks, so the project is never shared across threads.

use windows::Win32::Media::Audio::XAudio2::*;
use windows::Win32::Media::Audio::{AudioCategory_Media, WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::core::PCWSTR;

use crate::media::Library;
use crate::anim::{Chan, Prop};
use crate::model::*;

pub const RATE: u32 = 48_000;
const CHUNK: usize = 1024; // ~21 ms
const QUEUE: u32 = 4;
/// Samples between volume keyframe evaluations (~1.3 ms).
const VOL_BLOCK: usize = 64;

/// Add timeline audio for [t0, t0 + frames) into `out` (stereo interleaved f32).
pub fn mix(proj: &Project, lib: &Library, t0: f64, frames: usize, out: &mut [f32]) {
    out[..frames * 2].fill(0.0);
    let t1 = t0 + frames as f64 / RATE as f64;
    let solo_none = true;
    for c in &proj.clips {
        if c.kind != ClipKind::Audio || !c.enabled || c.end() <= t0 || c.start >= t1 { continue; }
        let tr = &proj.tracks[c.track];
        if tr.mute && solo_none { continue; }
        let Some(m) = c.media.and_then(|i| lib.items.get(i)) else { continue };
        let Some(a) = &m.audio else { continue };
        let s = a.samples();
        let total = a.frames() as i64;
        let first = (((c.start.max(t0) - t0) * RATE as f64).round() as usize).min(frames);
        let last = (((c.end().min(t1) - t0) * RATE as f64).round() as usize).min(frames);
        let at = c.src_at(t0 + first as f64 / RATE as f64) * RATE as f64;
        let src0 = at.round() as i64;
        // changed speed: read between the samples (the pitch follows the speed, like a tape)
        let rate = c.rate();
        let resample = (rate - 1.0).abs() > 1e-9;
        let fi = c.fade_in.max(0.0) as f64;
        let fo = c.fade_out.max(0.0) as f64;
        // keyframed volume: evaluated every VOL_BLOCK samples and ramped linearly in between
        // (smooth, no zipper noise, a few curve evaluations per chunk; identical in export)
        let vol_keys = c.keys(Chan::Clip(Prop::Volume));
        let fps = proj.fps.max(1.0);
        let vol_at = |i: usize| crate::anim::eval(vol_keys, (t0 + i as f64 / RATE as f64 - c.start) * fps);
        let mut ramp = (usize::MAX, 0.0f32, 0.0f32); // (block start, gain at start, gain step per sample)
        for i in first..last {
            let pos = at + (i - first) as f64 * rate;
            let si = if resample { pos.floor() as i64 } else { src0 + (i - first) as i64 };
            if si < 0 || si >= total { continue; }
            let t = t0 + i as f64 / RATE as f64;
            let mut g = if vol_keys.is_empty() { c.volume } else {
                let b0 = i - (i - first) % VOL_BLOCK;
                if ramp.0 != b0 { let (g0, g1) = (vol_at(b0), vol_at(b0 + VOL_BLOCK)); ramp = (b0, g0, (g1 - g0) / VOL_BLOCK as f32); }
                ramp.1 + ramp.2 * (i - b0) as f32
            };
            if fi > 0.0 && t - c.start < fi { g *= ((t - c.start) / fi) as f32; }
            if fo > 0.0 && c.end() - t < fo { g *= ((c.end() - t) / fo) as f32; }
            let k = si as usize * 2;
            if resample {
                let f = (pos - si as f64) as f32;
                let n = if si + 1 < total { k + 2 } else { k };
                out[i * 2] += (s[k] as f32 * (1.0 - f) + s[n] as f32 * f) * g;
                out[i * 2 + 1] += (s[k + 1] as f32 * (1.0 - f) + s[n + 1] as f32 * f) * g;
                continue;
            }
            out[i * 2] += s[k] as f32 * g;
            out[i * 2 + 1] += s[k + 1] as f32 * g;
        }
    }
}

pub fn to_i16(src: &[f32], dst: &mut [i16]) {
    for (d, s) in dst.iter_mut().zip(src) { *d = s.clamp(-32768.0, 32767.0) as i16; }
}

pub struct AudioOut {
    xa: IXAudio2,
    master: Option<IXAudio2MasteringVoice>,
    voice: Option<IXAudio2SourceVoice>,
    bufs: Vec<Vec<i16>>,
    next_buf: usize,
    mixbuf: Vec<f32>,
    write_t: f64,
    start_t: f64,
    s0: u64,
    playing: bool,
    /// The sound device is gone (standby, unplugged headphones): make a new `AudioOut`.
    pub lost: bool,
}

impl AudioOut {
    pub fn new() -> Option<Self> {
        unsafe {
            let mut xa = None;
            XAudio2CreateWithVersionInfo(&mut xa, 0, XAUDIO2_DEFAULT_PROCESSOR, 0x0A00_0000).ok()?;
            let xa: IXAudio2 = xa?;
            let mut master = None;
            xa.CreateMasteringVoice(&mut master, 2, RATE, 0, PCWSTR::null(), None, AudioCategory_Media).ok()?;
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 4,
                nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0,
            };
            let mut voice = None;
            xa.CreateSourceVoice(&mut voice, &fmt, 0, 2.0, None, None, None).ok()?;
            Some(AudioOut {
                xa, master, voice,
                bufs: (0..QUEUE as usize + 1).map(|_| vec![0i16; CHUNK * 2]).collect(),
                next_buf: 0, mixbuf: vec![0.0; CHUNK * 2], write_t: 0.0, start_t: 0.0, s0: 0, playing: false, lost: false,
            })
        }
    }

    pub fn start(&mut self, t: f64) {
        self.stop();
        self.start_t = t;
        self.write_t = t;
        self.playing = true;
        if let Some(v) = &self.voice {
            let mut st = XAUDIO2_VOICE_STATE::default();
            unsafe {
                v.GetState(&mut st, 0);
                let _ = v.Start(0, XAUDIO2_COMMIT_NOW);
            }
            self.s0 = st.SamplesPlayed;
        }
    }

    pub fn stop(&mut self) {
        if let Some(v) = &self.voice {
            unsafe {
                let _ = v.Stop(0, XAUDIO2_COMMIT_NOW);
                let _ = v.FlushSourceBuffers();
            }
        }
        self.playing = false;
    }

    /// Timeline time currently being heard (the master clock during playback).
    pub fn clock(&self) -> f64 {
        let Some(v) = &self.voice else { return self.start_t };
        let mut st = XAUDIO2_VOICE_STATE::default();
        unsafe { v.GetState(&mut st, 0) };
        // sample-accurate: samples played by the hardware since start()
        self.start_t + st.SamplesPlayed.saturating_sub(self.s0) as f64 / RATE as f64
    }

    /// Keep a few chunks queued ahead of the play position.
    pub fn pump(&mut self, proj: &Project, lib: &Library) {
        if !self.playing { return; }
        let Some(v) = &self.voice else { return };
        // never more than the queue holds: on a lost device nothing gets queued, and waiting for it
        // to fill up would freeze the app
        for _ in 0..QUEUE {
            let mut st = XAUDIO2_VOICE_STATE::default();
            unsafe { v.GetState(&mut st, XAUDIO2_VOICE_NOSAMPLESPLAYED) };
            if st.BuffersQueued >= QUEUE { break; }
            mix(proj, lib, self.write_t, CHUNK, &mut self.mixbuf);
            let b = &mut self.bufs[self.next_buf];
            to_i16(&self.mixbuf, b);
            let xb = XAUDIO2_BUFFER { AudioBytes: (CHUNK * 4) as u32, pAudioData: b.as_ptr() as *const u8, ..Default::default() };
            if unsafe { v.SubmitSourceBuffer(&xb, None) }.is_err() { self.lost = true; return; }
            self.next_buf = (self.next_buf + 1) % self.bufs.len();
            self.write_t += CHUNK as f64 / RATE as f64;
        }
    }

    pub fn playing(&self) -> bool { self.playing }

    /// Audio scrub while skimming: ~40 ms of the mix at `t`, faded in and out so it doesn't
    /// click. Skipped while the previous blip is still queued (only the latest position plays).
    pub fn blip(&mut self, proj: &Project, lib: &Library, t: f64) {
        if self.playing { return; }
        let Some(v) = &self.voice else { return };
        let mut st = XAUDIO2_VOICE_STATE::default();
        unsafe { v.GetState(&mut st, XAUDIO2_VOICE_NOSAMPLESPLAYED) };
        if st.BuffersQueued > 0 { return; }
        for k in 0..2 {
            mix(proj, lib, t + (k * CHUNK) as f64 / RATE as f64, CHUNK, &mut self.mixbuf);
            // 5 ms ramps at the ends of the blip
            let ramp = (RATE / 200) as usize;
            for i in 0..CHUNK {
                let n = k * CHUNK + i;
                let g = (n.min(2 * CHUNK - 1 - n) as f32 / ramp as f32).min(1.0);
                self.mixbuf[i * 2] *= g;
                self.mixbuf[i * 2 + 1] *= g;
            }
            let b = &mut self.bufs[self.next_buf];
            to_i16(&self.mixbuf, b);
            let xb = XAUDIO2_BUFFER { AudioBytes: (CHUNK * 4) as u32, pAudioData: b.as_ptr() as *const u8, ..Default::default() };
            unsafe { let _ = v.SubmitSourceBuffer(&xb, None); }
            self.next_buf = (self.next_buf + 1) % self.bufs.len();
        }
        unsafe { let _ = v.Start(0, XAUDIO2_COMMIT_NOW); }
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        unsafe {
            if let Some(v) = self.voice.take() { v.DestroyVoice(); }
            if let Some(m) = self.master.take() { m.DestroyVoice(); }
            self.xa.StopEngine();
        }
    }
}
