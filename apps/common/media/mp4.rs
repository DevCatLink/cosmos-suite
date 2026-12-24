//! Edit lists of MP4 / MOV files: where on the film's own time line each track starts.
//!
//! Windows' reader gives every picture and sound the time it has inside its track and ignores the
//! edit list, which says what to skip at the start (reordered first pictures, the encoder's run-in,
//! a trim without re-encoding) and how much later than the film a track begins. Without it the two
//! tracks are out of step: 45 ms in an ordinary ffmpeg or OBS file, any amount in a trimmed one.

use std::io::{Read, Seek, SeekFrom};

/// One track: film time of its first picture / sound in seconds (negative: starts inside what is skipped).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Starts { pub video: Option<f64>, pub audio: Option<f64> }

type Span = (u64, u64);

/// Next box in `at`: (type, content), moving `at.0` behind it.
fn next(f: &mut (impl Read + Seek), at: &mut Span) -> Option<([u8; 4], Span)> {
    if at.0 + 8 > at.1 { return None; }
    f.seek(SeekFrom::Start(at.0)).ok()?;
    let mut h = [0u8; 16];
    f.read_exact(&mut h[..8]).ok()?;
    let (mut len, mut head) = (u32::from_be_bytes(h[..4].try_into().ok()?) as u64, 8);
    if len == 1 {
        f.read_exact(&mut h[8..]).ok()?;
        (len, head) = (u64::from_be_bytes(h[8..].try_into().ok()?), 16);
    }
    if len == 0 { len = at.1 - at.0; } // to the end of the file
    if len < head { return None; }
    let end = at.0.checked_add(len).filter(|e| *e <= at.1)?;
    let inside = (at.0 + head, end);
    at.0 = end;
    Some((h[4..8].try_into().ok()?, inside))
}

fn find(f: &mut (impl Read + Seek), mut at: Span, path: &[&[u8; 4]]) -> Option<Span> {
    let Some((want, rest)) = path.split_first() else { return Some(at) };
    while let Some((kind, inside)) = next(f, &mut at) {
        if kind == **want { return find(f, inside, rest); }
    }
    None
}

/// The first `N` bytes of a box.
fn bytes<const N: usize>(f: &mut (impl Read + Seek), at: Span) -> Option<[u8; N]> {
    if at.1 - at.0 < N as u64 { return None; }
    f.seek(SeekFrom::Start(at.0)).ok()?;
    let mut b = [0u8; N];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

fn u32_at(b: &[u8], i: usize) -> u32 { u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) }

/// Ticks per second in a `mvhd` or `mdhd` box.
fn timescale(f: &mut (impl Read + Seek), at: Span) -> Option<f64> {
    let b: [u8; 24] = bytes(f, at)?;
    let v = u32_at(&b, if b[0] == 1 { 20 } else { 12 });
    (v > 0).then_some(v as f64)
}

/// None for a track without an edit list: its own times are the film's.
fn track_start(f: &mut (impl Read + Seek), trak: Span, film: f64) -> Option<f64> {
    let elst = find(f, trak, &[b"edts", b"elst"])?;
    let mdhd = find(f, trak, &[b"mdia", b"mdhd"])?;
    let scale = timescale(f, mdhd)?;
    let head: [u8; 8] = bytes(f, elst)?;
    let long = head[0] == 1;
    let size = if long { 20 } else { 12 };
    let (mut empty, mut skip) = (0.0, None);
    for i in 0..u32_at(&head, 4).min(64) as u64 {
        let at = (elst.0 + 8 + i * size, elst.1);
        if at.0 >= at.1 { break; }
        let (len, from) = if long {
            let b: [u8; 16] = bytes(f, at)?;
            (u64::from_be_bytes(b[..8].try_into().ok()?) as f64, i64::from_be_bytes(b[8..].try_into().ok()?) as f64)
        } else {
            let b: [u8; 8] = bytes(f, at)?;
            (u32_at(&b, 0) as f64, u32_at(&b, 4) as i32 as f64)
        };
        // "-1" is a pause before the track begins; the first real entry says where in the track to begin
        if from < 0.0 { empty += len / film; } else { skip = Some(from / scale); break; }
    }
    // time of the first sample inside the track: not 0 when pictures are reordered
    let first = find(f, trak, &[b"mdia", b"minf", b"stbl", b"ctts"]).and_then(|c| bytes::<16>(f, c)).filter(|b| u32_at(b, 4) > 0)
        .map_or(0.0, |b| u32_at(&b, 12) as i32 as f64 / scale);
    Some(first - skip? + empty)
}

/// Where the first video and audio track begin; None where the file doesn't say (or isn't an MP4).
pub fn starts(f: &mut (impl Read + Seek)) -> Starts {
    let mut out = Starts::default();
    let Ok(len) = f.seek(SeekFrom::End(0)) else { return out };
    let Some(mut moov) = find(f, (0, len), &[b"moov"]) else { return out };
    let Some(film) = find(f, moov, &[b"mvhd"]).and_then(|b| timescale(f, b)) else { return out };
    // recorded in pieces: the pieces' own times aren't in `ctts`
    if find(f, moov, &[b"mvex"]).is_some() { return out; }
    let (mut video, mut audio) = (false, false);
    while let Some((kind, trak)) = next(f, &mut moov) {
        if &kind != b"trak" { continue; }
        let Some(h) = find(f, trak, &[b"mdia", b"hdlr"]).and_then(|b| bytes::<12>(f, b)) else { continue };
        match &h[8..] {
            b"vide" if !video => { video = true; out.video = track_start(f, trak, film); }
            b"soun" if !audio => { audio = true; out.audio = track_start(f, trak, film); }
            _ => {}
        }
    }
    out
}

pub fn starts_of(path: &std::path::Path) -> Starts {
    std::fs::File::open(path).map(|f| starts(&mut std::io::BufReader::new(f))).unwrap_or_default()
}

/// How many pictures the first video track has.
pub fn pictures(path: &std::path::Path) -> Option<u32> {
    let mut f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let len = f.seek(SeekFrom::End(0)).ok()?;
    let mut moov = find(&mut f, (0, len), &[b"moov"])?;
    while let Some((kind, trak)) = next(&mut f, &mut moov) {
        if &kind != b"trak" { continue; }
        let h: [u8; 12] = find(&mut f, trak, &[b"mdia", b"hdlr"]).and_then(|b| bytes(&mut f, b))?;
        if &h[8..] != b"vide" { continue; }
        let b: [u8; 12] = find(&mut f, trak, &[b"mdia", b"minf", b"stbl", b"stsz"]).and_then(|b| bytes(&mut f, b))?;
        return Some(u32_at(&b, 8));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn b(kind: &[u8; 4], inside: &[Vec<u8>]) -> Vec<u8> {
        let c = inside.concat();
        [&(c.len() as u32 + 8).to_be_bytes()[..], kind, &c].concat()
    }
    fn w(v: &[i32]) -> Vec<u8> { v.iter().flat_map(|x| x.to_be_bytes()).collect() }
    fn track(kind: &[u8; 4], scale: i32, edits: &[i32], first: i32) -> Vec<u8> {
        let elst = [w(&[0, edits.len() as i32 / 3]), w(edits)].concat();
        let stbl = b(b"stbl", &[b(b"ctts", &[w(&[0, 1, 1, first])])]);
        b(b"trak", &[b(b"edts", &[b(b"elst", &[elst])]), b(b"mdia", &[b(b"mdhd", &[w(&[0, 0, 0, scale, 0, 0])]), b(b"hdlr", &[w(&[0, 0]), kind.to_vec(), w(&[0])]), b(b"minf", &[stbl])])])
    }
    fn film(tracks: &[Vec<u8>]) -> Starts {
        let moov = b(b"moov", &[&[b(b"mvhd", &[w(&[0, 0, 0, 1000, 0, 0])])], tracks].concat());
        starts(&mut Cursor::new([b(b"ftyp", &[w(&[0])]), b(b"mdat", &[vec![7; 99]]), moov].concat()))
    }

    #[test]
    fn edit_lists_say_where_a_track_begins() {
        let one = 65536;
        // reordered pictures (starts at 0) and the sound encoder's run-in of 1024 samples
        let s = film(&[track(b"vide", 15360, &[4000, 1024, one], 1024), track(b"soun", 48000, &[4000, 1024, one], 0)]);
        assert_eq!(s, Starts { video: Some(0.0), audio: Some(-1024.0 / 48000.0) });
        // the sound begins half a second later; cut without re-encoding
        let s = film(&[track(b"soun", 48000, &[500, -1, one, 4000, 0, one], 0), track(b"vide", 1000, &[3500, 2500, one], 0)]);
        assert_eq!(s, Starts { video: Some(-2.5), audio: Some(0.5) });
    }

    #[test]
    fn damaged_files_are_no_problem() {
        assert_eq!(starts(&mut Cursor::new(b"RIFF....".to_vec())), Starts::default());
        let whole = [b(b"moov", &[b(b"mvhd", &[w(&[0, 0, 0, 1000, 0, 0])]), track(b"vide", 1000, &[1, 2, 3], 5)])].concat();
        for n in 0..whole.len() { let _ = starts(&mut Cursor::new(whole[..n].to_vec())); }
        for i in 0..whole.len() { let mut x = whole.clone(); x[i] ^= 0xff; let _ = starts(&mut Cursor::new(x)); }
    }
}
