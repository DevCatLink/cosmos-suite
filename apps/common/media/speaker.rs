//! Sound output through XAudio2, in small chunks that the app mixes. Taken in by an app's sound module.

use windows::Win32::Media::Audio::XAudio2::*;
use windows::Win32::Media::Audio::{AudioCategory_Media, WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::core::PCWSTR;

pub const RATE: u32 = 48_000;
const CHUNK: usize = 1024; // ~21 ms
const QUEUE: u32 = 4;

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

    /// Keep a few chunks queued ahead of the play position. `mix` gets a time, a number of frames and
    /// where to put them (stereo, as loud as i16).
    pub fn pump(&mut self, mut mix: impl FnMut(f64, usize, &mut [f32])) {
        if !self.playing { return; }
        let Some(v) = &self.voice else { return };
        // never more than the queue holds: on a lost device nothing gets queued, and waiting for it
        // to fill up would freeze the app
        for _ in 0..QUEUE {
            let mut st = XAUDIO2_VOICE_STATE::default();
            unsafe { v.GetState(&mut st, XAUDIO2_VOICE_NOSAMPLESPLAYED) };
            if st.BuffersQueued >= QUEUE { break; }
            mix(self.write_t, CHUNK, &mut self.mixbuf);
            let b = &mut self.bufs[self.next_buf];
            to_i16(&self.mixbuf, b);
            let xb = XAUDIO2_BUFFER { AudioBytes: (CHUNK * 4) as u32, pAudioData: b.as_ptr() as *const u8, ..Default::default() };
            if unsafe { v.SubmitSourceBuffer(&xb, None) }.is_err() { self.lost = true; return; }
            self.next_buf = (self.next_buf + 1) % self.bufs.len();
            self.write_t += CHUNK as f64 / RATE as f64;
        }
    }

    #[allow(dead_code)] // not every app asks
    pub fn playing(&self) -> bool { self.playing }

    #[allow(dead_code)]
    /// Audio scrub while skimming: ~40 ms of the mix at `t`, faded in and out so it doesn't
    /// click. Skipped while the previous blip is still queued (only the latest position plays).
    pub fn blip(&mut self, mut mix: impl FnMut(f64, usize, &mut [f32]), t: f64) {
        if self.playing { return; }
        let Some(v) = &self.voice else { return };
        let mut st = XAUDIO2_VOICE_STATE::default();
        unsafe { v.GetState(&mut st, XAUDIO2_VOICE_NOSAMPLESPLAYED) };
        if st.BuffersQueued > 0 { return; }
        for k in 0..2 {
            mix(t + (k * CHUNK) as f64 / RATE as f64, CHUNK, &mut self.mixbuf);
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
