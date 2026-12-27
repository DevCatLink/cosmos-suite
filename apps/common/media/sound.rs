//! The sound of a file as plain samples in a cache file, so that it can be mixed from any place without
//! decoding again. Taken in by an app's `media` module, next to its `mp4`, `mp3` and `probe`.

use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::E_ABORT;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::Result;

const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const AUDIO_STREAM: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
pub const SAMPLE_RATE: u32 = 48_000;
/// Waveform peaks per second (1 byte each: tiny, stays in RAM).
pub const PEAKS_PER_SEC: usize = 100;

/// Decoded audio: 48 kHz stereo i16, memory-mapped from the cache file so Windows can page it.
pub struct AudioData { map: memmap2::Mmap }

impl AudioData {
    pub fn open(cache: &Path) -> std::io::Result<AudioData> { Ok(AudioData { map: unsafe { memmap2::Mmap::map(&std::fs::File::open(cache)?)? } }) }
    pub fn samples(&self) -> &[i16] {
        let b = &self.map[..];
        unsafe { std::slice::from_raw_parts(b.as_ptr() as *const i16, b.len() / 2) }
    }
    pub fn frames(&self) -> usize { self.map.len() / 4 }
}

/// Names a cache file: another one as soon as the file changes.
pub fn cache_key(path: &Path) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    if let Ok(m) = std::fs::metadata(path) {
        m.len().hash(&mut h);
        if let Ok(t) = m.modified() { t.hash(&mut h); }
    }
    format!("{:016x}", h.finish())
}

/// Part of the name of unfinished cache files: two jobs (or two windows) that read the same file
/// must not write into the same one.
pub fn part_tag() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// A finished cache file takes its place. If that is in use, somebody else finished it first.
pub fn keep_part(part: &Path, done: &Path) -> std::io::Result<()> {
    std::fs::rename(part, done).or_else(|e| { let _ = std::fs::remove_file(part); if done.exists() { Ok(()) } else { Err(e) } })
}

/// Decode all audio to 48 kHz stereo i16 into `cache` (a file), returning the waveform peaks.
/// Memory stays flat: samples stream to disk and are memory-mapped later. Stops when `wanted` says no.
pub fn decode_audio(path: &Path, cache: &Path, wanted: impl Fn() -> bool) -> Result<Vec<u8>> {
    let part = cache.with_extension(format!("{}.part", part_tag()));
    let r = decode_audio_to(path, &part, &wanted).and_then(|peaks| {
        keep_part(&part, cache)?;
        std::fs::write(cache.with_extension("peaks"), &peaks)?;
        Ok(peaks)
    });
    // a full disk or a closed project must not leave half a file behind
    if r.is_err() { let _ = std::fs::remove_file(&part); }
    r
}

fn decode_audio_to(path: &Path, part: &Path, wanted: &impl Fn() -> bool) -> Result<Vec<u8>> {
    unsafe {
        let r = super::probe::open_reader(path, None)?;
        r.SetStreamSelection(ALL_STREAMS, false)?;
        r.SetStreamSelection(AUDIO_STREAM, true)?;
        let mt = MFCreateMediaType()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
        mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        mt.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        mt.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, SAMPLE_RATE * 4)?;
        let direct = r.SetCurrentMediaType(AUDIO_STREAM, None, &mt).is_ok();
        let (src_rate, src_ch) = if direct {
            (SAMPLE_RATE, 2u32)
        } else {
            // fall back to native PCM and convert ourselves
            let mt2 = MFCreateMediaType()?;
            mt2.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            mt2.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            mt2.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            r.SetCurrentMediaType(AUDIO_STREAM, None, &mt2)?;
            let cur = r.GetCurrentMediaType(AUDIO_STREAM)?;
            (cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?, cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?.max(1))
        };
        if let Some(dir) = part.parent() { let _ = std::fs::create_dir_all(dir); }
        let film_start = super::mp4::starts_of(path).audio.or_else(|| super::mp3::start(path));
        let mut shift = None; // film time minus the reader's time, known with the first sound
        let longest = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok().and_then(|v| u64::try_from(&v).ok()).unwrap_or(0) as f64 / 1e7 + 5.0;
        let mut written = 0i64;
        let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(part)?);
        let mut peaks: Vec<u8> = Vec::new();
        let per_peak = (SAMPLE_RATE as usize) / PEAKS_PER_SEC;
        let (mut peak_acc, mut peak_n) = (0u16, 0usize);
        let mut frame_buf: Vec<i16> = Vec::with_capacity(1 << 16);
        let mut resample_pos = 0.0f64;
        let step = src_rate as f64 / SAMPLE_RATE as f64;
        let mut carry: Vec<[i16; 2]> = Vec::new();
        loop {
            if !wanted() { return Err(E_ABORT.into()); }
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample = None;
            if r.ReadSample(AUDIO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)).is_err() { break; }
            if let Some(s) = sample {
                let buf = s.ConvertToContiguousBuffer()?;
                let mut p = std::ptr::null_mut();
                let mut len = 0u32;
                buf.Lock(&mut p, None, Some(&mut len))?;
                let data = std::slice::from_raw_parts(p as *const i16, len as usize / 2);
                frame_buf.clear();
                if direct {
                    frame_buf.extend_from_slice(data);
                } else {
                    // down/up-mix to stereo, then linear resample to 48 kHz
                    for fr in data.chunks_exact(src_ch as usize) {
                        let l = fr[0];
                        let rr = if src_ch > 1 { fr[1] } else { fr[0] };
                        carry.push([l, rr]);
                    }
                    while resample_pos + 1.0 < carry.len() as f64 {
                        let i = resample_pos as usize;
                        let f = (resample_pos - i as f64) as f32;
                        for c in 0..2 {
                            let a = carry[i][c] as f32;
                            let b = carry[i + 1][c] as f32;
                            frame_buf.push((a + (b - a) * f) as i16);
                        }
                        resample_pos += step;
                    }
                    let used = resample_pos as usize;
                    carry.drain(..used.min(carry.len()));
                    resample_pos -= used as f64;
                }
                let _ = buf.Unlock();
                // put it where the film has it: skip what lies before the start, silence for what is missing
                let ts = ts as f64 / 1e7;
                let at = ts + *shift.get_or_insert_with(|| film_start.map_or(0.0, |s| s - ts));
                match place(at, written, frame_buf.len() / 2, longest) {
                    Place::Skip(n) => { frame_buf.drain(..n * 2); }
                    Place::Pad(mut n) => {
                        written += n as i64;
                        peaks.resize(peaks.len() + (peak_n + n) / per_peak, 0); // (the sound right before a gap may lose its last peak)
                        peak_n = (peak_n + n) % per_peak;
                        let zeros = [0u8; 4096];
                        while n > 0 { let k = n.min(1024); out.write_all(&zeros[..k * 4])?; n -= k; }
                    }
                    Place::Keep => {}
                }
                written += (frame_buf.len() / 2) as i64;
                for fr in frame_buf.chunks_exact(2) {
                    let m = fr[0].unsigned_abs().max(fr[1].unsigned_abs());
                    peak_acc = peak_acc.max(m);
                    peak_n += 1;
                    if peak_n == per_peak {
                        peaks.push(((peak_acc as u32 * 255) / 32768).min(255) as u8);
                        peak_acc = 0;
                        peak_n = 0;
                    }
                }
                let bytes = std::slice::from_raw_parts(frame_buf.as_ptr() as *const u8, frame_buf.len() * 2);
                out.write_all(bytes)?;
            }
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 { break; }
        }
        out.flush()?;
        Ok(peaks)
    }
}

#[derive(Debug, PartialEq)]
enum Place { Keep, Skip(usize), Pad(usize) }

/// Where a block of `len` frames that belongs at film time `at` goes after `written` frames. Only
/// clear gaps count: stored times are often rounded to milliseconds.
fn place(at: f64, written: i64, len: usize, longest: f64) -> Place {
    if at.is_nan() || at >= longest { return Place::Keep; }
    let late = (at * SAMPLE_RATE as f64).round() as i64 - written;
    if written == 0 && late < 0 { return Place::Skip(((-late) as usize).min(len)); }
    if (written == 0 && late > 0) || late > SAMPLE_RATE as i64 * 15 / 1000 { return Place::Pad(late as usize); }
    Place::Keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_goes_where_the_film_has_it() {
        assert_eq!(place(-1024.0 / 48000.0, 0, 1024, 9.0), Place::Skip(1024)); // the encoder's run-in
        assert_eq!(place(0.0, 0, 1024, 9.0), Place::Keep);
        assert_eq!(place(-0.01, 0, 1024, 9.0), Place::Skip(480));
        assert_eq!(place(0.5, 0, 1024, 9.0), Place::Pad(24000)); // begins later
        assert_eq!(place(1.001, 48000, 1024, 9.0), Place::Keep); // rounded time
        assert_eq!(place(1.045, 48000, 1024, 9.0), Place::Pad(2160)); // a gap
        assert_eq!(place(0.0, 48000, 1024, 9.0), Place::Keep); // a file whose times never move
        assert_eq!(place(f64::MAX, 48000, 1024, 9.0), Place::Keep);
    }
}
