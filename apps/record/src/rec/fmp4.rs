//! Our own MP4 writer for HEVC and AV1. Windows' writer refuses both in a fragmented file
//! (0xC00D36B4), and a plain file is lost when the PC crashes in the middle of a recording.
//!
//! While recording, the file grows in small complete pieces ("fragments"), so everything up to the
//! last one plays whatever happens. At the end the usual index is added and the pieces are folded
//! into one block of media, so the finished file is an ordinary MP4 that seeks at once everywhere:
//!
//! ```text
//! recording: ftyp free   moov(empty) moof mdat moof mdat …
//! finished:  ftyp mdat[  moov(empty) moof mdat moof mdat … ] moov(all pictures)
//! ```
//!
//! No Windows calls in here, so it is tested against other programs' files on any system.

use std::io::{self, Seek, SeekFrom, Write};

use crate::config::Codec;

/// Ticks per second of the video track; sound counts its own samples.
const VIDEO_HZ: i64 = 90_000;
const AUDIO_HZ: i64 = 48_000;
/// Samples in one AAC packet.
const AAC: i64 = 1024;
/// A piece is closed at the next keyframe, or after this long without one.
const PIECE: i64 = 2 * VIDEO_HZ;

#[derive(Clone, Copy)]
pub struct VideoInfo { pub codec: Codec, pub w: u32, pub h: u32 }

#[derive(Clone, Copy)]
struct Sample { at: u64, size: u32, dts: i64, cts: i64, dur: u32, key: bool }

#[derive(Default)]
struct Track {
    hz: i64,
    /// Everything written so far (for the index at the end).
    done: Vec<Sample>,
    /// The piece being collected; `at` counts from the start of `data`.
    open: Vec<Sample>,
    data: Vec<u8>,
    /// Added to every time so the first picture is decoded at zero or later (B-frames).
    shift: i64,
}

impl Track {
    fn new(hz: i64) -> Self { Track { hz, ..Default::default() } }
    fn last(&self) -> Option<&Sample> { self.open.last().or(self.done.last()) }
    fn push(&mut self, data: &[&[u8]], dts: i64, cts: i64, dur: u32, key: bool) {
        // the length of a picture is only known when the next one comes
        if let Some(l) = self.open.last_mut() { l.dur = (dts - l.dts) as u32; }
        let at = self.data.len() as u64;
        for d in data { self.data.extend_from_slice(d); }
        self.open.push(Sample { at, size: (self.data.len() as u64 - at) as u32, dts, cts, dur, key });
    }
    /// Where the last picture ends; with B-frames that is after the last one is decoded.
    fn end(&self) -> i64 { self.done.iter().rev().take(32).map(|s| s.dts + s.cts + s.dur as i64).max().unwrap_or(0) }
    fn len(&self) -> u64 { self.done.last().map(|s| (s.dts + s.dur as i64) as u64).unwrap_or(0) }
}

pub struct Mp4<W: Write + Seek> {
    w: W,
    pos: u64,
    video: VideoInfo,
    /// The codec's configuration box, known with the first keyframe.
    config: Option<Vec<u8>>,
    v: Track,
    a: Vec<Track>,
    audio_kbps: u32,
    piece: u32,
    /// Something could not be written (a full disk): the places noted for the index may be wrong.
    broken: bool,
}

impl<W: Write + Seek> Mp4<W> {
    pub fn new(w: W, video: VideoInfo, tracks: usize, audio_kbps: u32) -> io::Result<Self> {
        let mut m = Mp4 { w, pos: 0, video, config: None, v: Track::new(VIDEO_HZ), a: (0..tracks).map(|_| Track::new(AUDIO_HZ)).collect(), audio_kbps, piece: 0, broken: false };
        let mut b = Vec::new();
        bx(&mut b, b"ftyp", |b| { b.extend(b"isom"); u32_(b, 0x200); b.extend(b"isomiso6mp41"); });
        // becomes the header of the one big media block at the end
        bx(&mut b, b"free", |b| b.extend([0; 8]));
        m.put(&b)?;
        Ok(m)
    }

    pub fn into_inner(self) -> W { self.w }

    /// Size so far, with what is still in memory.
    pub fn bytes(&self) -> u64 { self.pos + std::iter::once(&self.v).chain(&self.a).map(|k| k.data.len() as u64).sum::<u64>() }

    #[cfg(test)]
    pub fn count(&self, track: usize) -> usize { let k = if track == 0 { &self.v } else { &self.a[track - 1] }; k.done.len() + k.open.len() }

    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.w.write_all(b).inspect_err(|_| self.broken = true)?;
        self.pos += b.len() as u64;
        Ok(())
    }

    /// One encoded picture, times in 100 ns. `header`: the encoder's sequence header, if it keeps
    /// that apart from the pictures. Pictures before the first usable keyframe are left out.
    pub fn video(&mut self, data: &[u8], header: Option<&[u8]>, t: i64, dts: i64, dur: i64, key: bool) -> io::Result<()> {
        if self.config.is_none() {
            if !key { return Ok(()); }
            self.config = config(self.video.codec, data).or_else(|| config(self.video.codec, header?));
            if self.config.is_none() { return Ok(()); }
            self.v.shift = (-ticks(dts, VIDEO_HZ)).max(0);
        }
        let pts = ticks(t, VIDEO_HZ) + self.v.shift;
        let mut dts = ticks(dts, VIDEO_HZ) + self.v.shift;
        match self.v.last() { Some(l) => dts = dts.max(l.dts + 1), None => dts = 0 }
        let start = self.v.open.first().map(|s| s.dts);
        if start.is_some_and(|s| key || dts - s >= PIECE) {
            if let Some(l) = self.v.open.last_mut() { l.dur = (dts - l.dts) as u32; }
            self.flush()?;
        }
        let body = sample(self.video.codec, data);
        if body.is_empty() { return Ok(()); }
        let parts: Vec<&[u8]> = body.iter().map(|p| p.as_ref()).collect();
        self.v.push(&parts, dts, (pts - dts).max(0), ticks(dur, VIDEO_HZ).max(1) as u32, key);
        Ok(())
    }

    /// One AAC packet (1024 samples, 48 kHz stereo), time in 100 ns. Packets before zero only help
    /// the decoder to start; players begin at zero.
    pub fn audio(&mut self, track: usize, data: &[u8], t: i64) {
        let Some(k) = self.a.get_mut(track) else { return };
        let next = k.last().map(|l| l.dts + AAC).unwrap_or(0);
        // small differences are only rounding; a real hole makes the packet before it longer
        if k.last().is_none() { k.shift = (-ticks(t, AUDIO_HZ)).max(0); }
        let at = ticks(t, AUDIO_HZ) + k.shift;
        let dts = if at - next > AAC && k.last().is_some() { at } else { next };
        if dts != next && k.open.is_empty() && let Some(l) = k.done.last_mut() { l.dur = (dts - l.dts) as u32; }
        k.push(&[data], dts, 0, AAC as u32, true);
    }

    /// Write the collected piece.
    fn flush(&mut self) -> io::Result<()> {
        if self.v.open.is_empty() { return Ok(()); }
        if self.piece == 0 {
            let mut b = Vec::new();
            self.moov(&mut b, false);
            self.put(&b)?;
        }
        self.piece += 1;
        let build = |base: u64| {
            let mut b = Vec::new();
            let mut at = base;
            bx(&mut b, b"moof", |b| {
                full(b, b"mfhd", 0, 0, |b| u32_(b, self.piece));
                for (id, k) in std::iter::once(&self.v).chain(&self.a).enumerate().filter(|x| !x.1.open.is_empty()) {
                    bx(b, b"traf", |b| {
                        full(b, b"tfhd", 0, 0x2_0000, |b| u32_(b, id as u32 + 1)); // offsets count from the moof
                        full(b, b"tfdt", 1, 0, |b| u64_(b, k.open[0].dts as u64));
                        full(b, b"trun", 0, 0x1 | 0x100 | 0x200 | 0x400 | 0x800, |b| {
                            u32_(b, k.open.len() as u32);
                            u32_(b, at as u32);
                            for s in &k.open {
                                u32_(b, s.dur);
                                u32_(b, s.size);
                                u32_(b, if s.key { 0x0200_0000 } else { 0x0101_0000 });
                                u32_(b, s.cts as u32);
                            }
                        });
                    });
                    at += k.data.len() as u64;
                }
            });
            b
        };
        // its own size decides where the media begins; the numbers don't change its size
        let head = build(0).len() as u64 + 8;
        let mut b = build(head);
        let media: u64 = std::iter::once(&self.v).chain(&self.a).map(|k| k.data.len() as u64).sum();
        u32_(&mut b, (media + 8) as u32);
        b.extend(b"mdat");
        self.put(&b)?;
        for i in 0..=self.a.len() {
            let k = if i == 0 { &mut self.v } else { &mut self.a[i - 1] };
            let data = std::mem::take(&mut k.data);
            let at = self.pos;
            k.done.extend(k.open.drain(..).map(|s| Sample { at: s.at + at, ..s }));
            self.put(&data)?;
            // keep the memory for the next piece
            let k = if i == 0 { &mut self.v } else { &mut self.a[i - 1] };
            k.data = data;
            k.data.clear();
        }
        self.w.flush()
    }

    /// Add the index and turn the pieces into one ordinary file. After a failed write the file stays
    /// as it is: its complete pieces play without the index.
    pub fn finish(&mut self) -> io::Result<()> {
        if self.broken { return Err(io::Error::other("part of the recording could not be written")); }
        self.flush()?;
        if self.v.done.is_empty() { return Ok(()); }
        let end = self.pos;
        let mut b = Vec::new();
        self.moov(&mut b, true);
        self.put(&b)?;
        self.w.flush()?;
        // only now: until here the file is readable as pieces, from here on as a whole
        let start = 28u64;
        let mut h = Vec::new();
        u32_(&mut h, 1);
        h.extend(b"mdat");
        u64_(&mut h, end - start);
        self.w.seek(SeekFrom::Start(start))?;
        self.w.write_all(&h)?;
        self.w.seek(SeekFrom::Start(self.pos))?;
        self.w.flush()
    }

    fn moov(&self, b: &mut Vec<u8>, whole: bool) {
        let ms = |k: &Track| if whole { ((k.end() - k.shift).max(0) * 1000 / k.hz) as u64 } else { 0 };
        let total = std::iter::once(&self.v).chain(&self.a).map(ms).max().unwrap_or(0);
        bx(b, b"moov", |b| {
            full(b, b"mvhd", 1, 0, |b| {
                u64_(b, 0); u64_(b, 0); u32_(b, 1000); u64_(b, total);
                u32_(b, 0x1_0000); u16_(b, 0x100); b.extend([0; 10]);
                matrix(b);
                b.extend([0; 24]);
                u32_(b, self.a.len() as u32 + 2);
            });
            for (i, k) in std::iter::once(&self.v).chain(&self.a).enumerate() { self.trak(b, i, k, ms(k), whole); }
            if !whole {
                bx(b, b"mvex", |b| for i in 0..=self.a.len() {
                    full(b, b"trex", 0, 0, |b| { u32_(b, i as u32 + 1); u32_(b, 1); u32_(b, 0); u32_(b, 0); u32_(b, 0); });
                });
            }
        });
    }

    fn trak(&self, b: &mut Vec<u8>, i: usize, k: &Track, ms: u64, whole: bool) {
        let video = i == 0;
        bx(b, b"trak", |b| {
            // the second sound track is there, but players only play the first by themselves
            full(b, b"tkhd", 1, if i < 2 { 3 } else { 2 }, |b| {
                u64_(b, 0); u64_(b, 0); u32_(b, i as u32 + 1); u32_(b, 0); u64_(b, ms);
                b.extend([0; 8]);
                u16_(b, 0); u16_(b, (!video) as u16); u16_(b, if video { 0 } else { 0x100 }); u16_(b, 0);
                matrix(b);
                u32_(b, if video { self.video.w << 16 } else { 0 });
                u32_(b, if video { self.video.h << 16 } else { 0 });
            });
            if k.shift > 0 {
                bx(b, b"edts", |b| full(b, b"elst", 1, 0, |b| { u32_(b, 1); u64_(b, ms); u64_(b, k.shift as u64); u32_(b, 0x1_0000); }));
            }
            bx(b, b"mdia", |b| {
                full(b, b"mdhd", 1, 0, |b| { u64_(b, 0); u64_(b, 0); u32_(b, k.hz as u32); u64_(b, if whole { k.len() } else { 0 }); u16_(b, 0x55c4); u16_(b, 0); });
                full(b, b"hdlr", 0, 0, |b| {
                    u32_(b, 0);
                    b.extend(if video { b"vide" } else { b"soun" });
                    b.extend([0; 12]);
                    b.extend(match i { 0 => &b"Video\0"[..], 1 => b"Sound\0", _ => b"Microphone\0" });
                });
                bx(b, b"minf", |b| {
                    if video { full(b, b"vmhd", 0, 1, |b| b.extend([0; 8])); } else { full(b, b"smhd", 0, 0, |b| b.extend([0; 4])); }
                    bx(b, b"dinf", |b| full(b, b"dref", 0, 0, |b| { u32_(b, 1); full(b, b"url ", 0, 1, |_| {}); }));
                    bx(b, b"stbl", |b| {
                        full(b, b"stsd", 0, 0, |b| { u32_(b, 1); if video { self.video_entry(b) } else { self.audio_entry(b) } });
                        tables(b, if whole { &k.done } else { &[] }, video);
                    });
                });
            });
        });
    }

    fn video_entry(&self, b: &mut Vec<u8>) {
        let (name, config) = match self.video.codec { Codec::H264 => (b"avc1", b"avcC"), Codec::Hevc => (b"hvc1", b"hvcC"), Codec::Av1 => (b"av01", b"av1C") };
        bx(b, name, |b| {
            b.extend([0; 6]); u16_(b, 1); b.extend([0; 16]);
            u16_(b, self.video.w as u16); u16_(b, self.video.h as u16);
            u32_(b, 0x48_0000); u32_(b, 0x48_0000); u32_(b, 0); u16_(b, 1);
            b.extend([0; 32]);
            u16_(b, 0x18); u16_(b, 0xffff);
            bx(b, config, |b| b.extend(self.config.as_deref().unwrap_or(&[])));
            // BT.709, limited range: what the colour conversion on the graphics chip makes
            bx(b, b"colr", |b| { b.extend(b"nclx"); u16_(b, 1); u16_(b, 1); u16_(b, 1); b.push(0); });
        });
    }

    fn audio_entry(&self, b: &mut Vec<u8>) {
        bx(b, b"mp4a", |b| {
            b.extend([0; 6]); u16_(b, 1); b.extend([0; 8]);
            u16_(b, 2); u16_(b, 16); u32_(b, 0); u32_(b, (AUDIO_HZ as u32) << 16);
            full(b, b"esds", 0, 0, |b| {
                let rate = self.audio_kbps * 1000;
                let mut dc = vec![0x40, 0x15, 0, 0, 0];
                u32_(&mut dc, rate); u32_(&mut dc, rate);
                // AAC-LC, 48 kHz, stereo
                dc.extend([0x05, 2, 0x11, 0x90]);
                b.extend([0x03, (3 + 2 + dc.len() + 3) as u8, 0, 0, 0, 0x04, dc.len() as u8]);
                b.extend(&dc);
                b.extend([0x06, 1, 2]);
            });
        });
    }
}

/// The index: how long, how big and where every sample is.
fn tables(b: &mut Vec<u8>, s: &[Sample], video: bool) {
    let runs = |f: &dyn Fn(&Sample) -> u32| {
        let mut v: Vec<(u32, u32)> = Vec::new();
        for x in s { let y = f(x); match v.last_mut() { Some(l) if l.1 == y => l.0 += 1, _ => v.push((1, y)) } }
        v
    };
    let pairs = |b: &mut Vec<u8>, name: &[u8; 4], v: Vec<(u32, u32)>| full(b, name, 0, 0, |b| { u32_(b, v.len() as u32); for (n, x) in v { u32_(b, n); u32_(b, x); } });
    pairs(b, b"stts", runs(&|x| x.dur));
    if s.iter().any(|x| x.cts != 0) { pairs(b, b"ctts", runs(&|x| x.cts as u32)); }
    if video && s.iter().any(|x| !x.key) {
        let keys: Vec<u32> = s.iter().enumerate().filter(|x| x.1.key).map(|x| x.0 as u32 + 1).collect();
        full(b, b"stss", 0, 0, |b| { u32_(b, keys.len() as u32); for k in keys { u32_(b, k); } });
    }
    // samples that lie next to each other form a chunk
    let mut chunks: Vec<(u64, u32)> = Vec::new();
    let mut end = 0;
    for x in s {
        match chunks.last_mut() { Some(c) if x.at == end => c.1 += 1, _ => chunks.push((x.at, 1)) }
        end = x.at + x.size as u64;
    }
    let mut stsc: Vec<(u32, u32)> = Vec::new();
    for (i, c) in chunks.iter().enumerate() { if stsc.last().is_none_or(|l| l.1 != c.1) { stsc.push((i as u32 + 1, c.1)); } }
    full(b, b"stsc", 0, 0, |b| { u32_(b, stsc.len() as u32); for (i, n) in stsc { u32_(b, i); u32_(b, n); u32_(b, 1); } });
    full(b, b"stsz", 0, 0, |b| { u32_(b, 0); u32_(b, s.len() as u32); for x in s { u32_(b, x.size); } });
    if chunks.last().is_some_and(|c| c.0 > u32::MAX as u64) {
        full(b, b"co64", 0, 0, |b| { u32_(b, chunks.len() as u32); for c in &chunks { u64_(b, c.0); } });
    } else {
        full(b, b"stco", 0, 0, |b| { u32_(b, chunks.len() as u32); for c in &chunks { u32_(b, c.0 as u32); } });
    }
}

// ---------- codecs ----------

/// A picture as it lies in the file: length-prefixed units without the parameter sets (those are
/// in the configuration box), or AV1's units without the delimiter.
fn sample(codec: Codec, data: &[u8]) -> Vec<std::borrow::Cow<'_, [u8]>> {
    let mut out = Vec::new();
    match codec {
        Codec::Av1 => for (kind, whole, _) in obus(data) { if !matches!(kind, 2 | 15) { out.push(whole.into()); } },
        _ => for n in nals(data) {
            let skip = if codec == Codec::Hevc { matches!((n[0] >> 1) & 0x3f, 32..=35) } else { matches!(n[0] & 0x1f, 7..=9) };
            if skip { continue; }
            out.push((n.len() as u32).to_be_bytes().to_vec().into());
            out.push(n.into());
        },
    }
    out
}

fn config(codec: Codec, data: &[u8]) -> Option<Vec<u8>> {
    match codec {
        Codec::H264 => crate::studio::rtmp::avcc(nals(data).into_iter()),
        Codec::Hevc => hvcc(&nals(data)),
        Codec::Av1 => av1c(data),
    }
}

/// The units of an Annex B stream (start codes removed).
fn nals(b: &[u8]) -> Vec<&[u8]> { crate::studio::rtmp::split_nals(b) }

/// HEVC decoder configuration (ISO 14496-15, 8.3.3.1).
fn hvcc(units: &[&[u8]]) -> Option<Vec<u8>> {
    let of = |t: u8| units.iter().copied().filter(move |n| n.len() > 2 && (n[0] >> 1) & 0x3f == t);
    let sps = of(33).next()?;
    of(32).next()?;
    of(34).next()?;
    // the bytes behind the two-byte header, without the 3s that keep start codes out
    let mut r = Vec::with_capacity(sps.len());
    for (i, x) in sps.iter().enumerate().skip(2) { if !(*x == 3 && i >= 4 && sps[i - 1] == 0 && sps[i - 2] == 0) { r.push(*x); } }
    if r.len() < 14 { return None; }
    let layers = (r[0] >> 1) & 7;
    let mut p = Bits { b: &r, at: 13 * 8 };
    if layers > 0 {
        let mut here = Vec::new();
        for _ in 0..layers { here.push((p.get(1)?, p.get(1)?)); }
        for _ in layers..8 { p.get(2)?; }
        for (profile, level) in here { p.at += (profile * 88 + level * 8) as usize; }
    }
    p.ue()?; // id
    let chroma = p.ue()?;
    if chroma == 3 { p.get(1)?; }
    p.ue()?; p.ue()?; // size
    if p.get(1)? == 1 { for _ in 0..4 { p.ue()?; } }
    let (luma, chroma_depth) = (p.ue()?, p.ue()?);
    let mut v = vec![1];
    v.extend(&r[1..13]); // profile, compatibility, constraints, level
    v.extend([0xf0, 0, 0xfc, 0xfc | chroma as u8 & 3, 0xf8 | luma as u8 & 7, 0xf8 | chroma_depth as u8 & 7, 0, 0]);
    v.push(((layers + 1) << 3) | ((r[0] & 1) << 2) | 3);
    v.push(3);
    for t in [32u8, 33, 34] {
        let mut all: Vec<&[u8]> = of(t).collect();
        all.dedup();
        v.push(0x80 | t);
        u16_(&mut v, all.len() as u16);
        for n in all { u16_(&mut v, n.len() as u16); v.extend(n); }
    }
    Some(v)
}

/// AV1's units: (kind, all of it, what is inside).
fn obus(mut b: &[u8]) -> Vec<(u8, &[u8], &[u8])> {
    let mut out = Vec::new();
    while let Some(&h) = b.first() {
        let mut head = 1 + (h >> 2 & 1) as usize;
        let mut len = b.len().saturating_sub(head);
        if h & 2 != 0 {
            len = 0;
            for i in 0..8 {
                let Some(&x) = b.get(head) else { return out };
                head += 1;
                len |= ((x & 0x7f) as usize) << (7 * i);
                if x & 0x80 == 0 { break; }
            }
        }
        let Some(whole) = head.checked_add(len).and_then(|e| b.get(..e)) else { return out };
        out.push((h >> 3 & 15, whole, &whole[head..]));
        b = &b[whole.len()..];
    }
    out
}

/// AV1 configuration (AV1 in ISO BMFF, 2.3.3). We only ever encode 8-bit 4:2:0.
fn av1c(data: &[u8]) -> Option<Vec<u8>> {
    let units = obus(data);
    let (_, whole, body) = units.iter().find(|u| u.0 == 1)?;
    let mut p = Bits { b: body, at: 0 };
    let profile = p.get(3)?;
    p.get(1)?;
    let (mut level, mut tier) = (0, 0);
    if p.get(1)? == 1 { level = p.get(5)?; } else {
        let mut model = 0;
        if p.get(1)? == 1 {
            p.get(32)?; p.get(32)?;
            if p.get(1)? == 1 { let mut z = 0; while p.get(1)? == 0 { z += 1; if z > 32 { return None; } } p.get(z)?; }
            model = p.get(1)?;
            if model == 1 { p.get(5)?; p.get(32)?; p.get(10)?; }
        }
        let _ = model;
        p.get(1)?; p.get(5)?; p.get(12)?;
        level += p.get(5)?;
        if level > 7 { tier = p.get(1)?; }
    }
    let mut v = vec![0x81, (profile as u8) << 5 | level as u8, (tier as u8) << 7 | 0b1100, 0];
    v.extend(*whole);
    Some(v)
}

struct Bits<'a> { b: &'a [u8], at: usize }
impl Bits<'_> {
    fn get(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n { v = v << 1 | (*self.b.get(self.at / 8)? >> (7 - self.at % 8) & 1) as u32; self.at += 1; }
        Some(v)
    }
    fn ue(&mut self) -> Option<u32> {
        let mut z = 0;
        while self.get(1)? == 0 { z += 1; if z > 31 { return None; } }
        Some((1u32 << z) - 1 + self.get(z)?)
    }
}

// ---------- boxes ----------

fn ticks(t: i64, hz: i64) -> i64 { (t as i128 * hz as i128).div_euclid(10_000_000) as i64 }
fn u16_(b: &mut Vec<u8>, v: u16) { b.extend(v.to_be_bytes()); }
fn u32_(b: &mut Vec<u8>, v: u32) { b.extend(v.to_be_bytes()); }
fn u64_(b: &mut Vec<u8>, v: u64) { b.extend(v.to_be_bytes()); }
fn matrix(b: &mut Vec<u8>) { for v in [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000] { u32_(b, v); } }

fn bx(b: &mut Vec<u8>, name: &[u8; 4], f: impl FnOnce(&mut Vec<u8>)) {
    let at = b.len();
    u32_(b, 0);
    b.extend(name);
    f(b);
    let n = (b.len() - at) as u32;
    b[at..at + 4].copy_from_slice(&n.to_be_bytes());
}
fn full(b: &mut Vec<u8>, name: &[u8; 4], version: u8, flags: u32, f: impl FnOnce(&mut Vec<u8>)) {
    bx(b, name, |b| { u32_(b, (version as u32) << 24 | flags); f(b); });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const SPS: &[u8] = &[0x42, 1, 1, 1, 0x60, 0, 0, 3, 0, 0x90, 0, 0, 3, 0, 0, 3, 0, 0x3c, 0xa0, 0x0a, 8, 0x0b, 0x9f, 0x79, 0x65, 0x79];

    fn picture(key: bool, n: usize) -> Vec<u8> {
        let mut v = Vec::new();
        if key { for ps in [&[0x40, 1, 0xc][..], SPS, &[0x44, 1, 0xc1]] { v.extend([0, 0, 0, 1]); v.extend(ps); } }
        v.extend([0, 0, 1, if key { 0x26 } else { 2 }, 1]);
        v.extend(std::iter::repeat_n(0x55, n));
        v
    }

    /// The boxes at the top of a file.
    fn top(b: &[u8]) -> Vec<(String, u64)> {
        let (mut at, mut out) = (0usize, Vec::new());
        while at + 8 <= b.len() {
            let mut n = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as u64;
            if n == 1 { n = u64::from_be_bytes(b[at + 8..at + 16].try_into().unwrap()); }
            out.push((String::from_utf8_lossy(&b[at + 4..at + 8]).into_owned(), n));
            at += n as usize;
        }
        assert_eq!(at, b.len(), "the boxes fill the file exactly");
        out
    }

    fn names(b: &[u8]) -> Vec<String> { top(b).into_iter().map(|x| x.0).collect() }

    #[test]
    fn pieces_first_one_file_at_the_end() {
        let mut m = Mp4::new(Cursor::new(Vec::new()), VideoInfo { codec: Codec::Hevc, w: 1920, h: 1080 }, 1, 160).unwrap();
        // nothing can be shown before the first keyframe
        m.video(&picture(false, 50), None, 0, 0, 1, false).unwrap();
        for i in 0..150i64 {
            let t = i * 333_333;
            m.video(&picture(i % 60 == 0, 50 + i as usize), None, t, t, 333_333, i % 60 == 0).unwrap();
            m.audio(0, &[7; 300], i * 1024 * 10_000_000 / 48_000);
        }
        let half = m.w.get_ref().clone();
        assert_eq!(names(&half), ["ftyp", "free", "moov", "moof", "mdat", "moof", "mdat"]);
        assert!(m.config.as_ref().unwrap().starts_with(&[1, 1, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 0x3c]));
        m.finish().unwrap();
        let end = m.into_inner().into_inner();
        assert_eq!(names(&end), ["ftyp", "mdat", "moov"]);
    }

    /// A disk that is full after so many bytes.
    struct Full(Cursor<Vec<u8>>, usize);
    impl Write for Full {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            let n = b.len().min(self.1.saturating_sub(self.0.position() as usize));
            if n == 0 && !b.is_empty() { return Err(io::ErrorKind::StorageFull.into()); }
            self.0.write(&b[..n])
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    impl Seek for Full { fn seek(&mut self, p: SeekFrom) -> io::Result<u64> { self.0.seek(p) } }

    #[test]
    fn a_full_disk_keeps_the_pieces() {
        let mut m = Mp4::new(Full(Cursor::new(Vec::new()), 20_000), VideoInfo { codec: Codec::Hevc, w: 640, h: 360 }, 0, 160).unwrap();
        let mut failed = false;
        for i in 0..300i64 { failed |= m.video(&picture(i % 60 == 0, 100), None, i * 333_333, i * 333_333, 333_333, i % 60 == 0).is_err(); }
        assert!(failed && m.finish().is_err());
        // still a file in pieces, not one whose first box promises an index that isn't there
        assert_eq!(&m.w.0.get_ref()[32..36], b"free");
    }

    #[test]
    fn b_frames_start_at_zero() {
        let mut m = Mp4::new(Cursor::new(Vec::new()), VideoInfo { codec: Codec::Hevc, w: 640, h: 360 }, 0, 160).unwrap();
        for (i, (t, d)) in [(0, -2), (3, -1), (1, 0), (2, 1), (4, 2)].into_iter().enumerate() {
            m.video(&picture(i == 0, 50), None, t * 100_000, d * 100_000, 100_000, i == 0).unwrap();
        }
        assert_eq!(m.v.shift, 1800);
        assert_eq!(m.v.open.iter().map(|s| s.dts).collect::<Vec<_>>(), [0, 900, 1800, 2700, 3600]);
        assert_eq!(m.v.open.iter().map(|s| (s.dts + s.cts - m.v.shift) / 900).collect::<Vec<_>>(), [0, 3, 1, 2, 4]);
    }

    #[test]
    fn damaged_pictures_do_no_harm() {
        for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
            for seed in 0..200u32 {
                let mut x = seed + 1;
                let junk: Vec<u8> = (0..60).map(|_| { x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345); (x >> 16) as u8 & if seed % 2 == 0 { 0x43 } else { 0xff } }).collect();
                let mut m = Mp4::new(Cursor::new(Vec::new()), VideoInfo { codec, w: 640, h: 360 }, 0, 160).unwrap();
                for i in 0..3 { m.video(&junk, Some(&junk[7..]), i, i, 1, true).unwrap(); }
                m.finish().unwrap();
            }
        }
    }
}
