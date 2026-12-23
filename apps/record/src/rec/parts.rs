//! One recording in several files. The encoders run on, only their packets go to the next file from
//! a keyframe on, so no picture is missing or doubled at the cut. Sound comes in packets that
//! overlap: the one that contains the cut goes into both files, and the new file also gets the one
//! before, which the decoder needs to start with; the file says from where to play.
//!
//! No Windows calls in here, so it is tested on any system.

use std::io::{self, Seek, Write};

use super::fmp4::Mp4;

/// Length of one AAC packet (1024 samples at 48 kHz) in 100 ns.
const AAC: i64 = 1024 * 10_000_000 / 48_000;

struct Next<W: Write + Seek> { mp4: Mp4<W>, after: i64 }
/// The file before the cut, until its last sound has arrived.
struct Old<W: Write + Seek> { mp4: Mp4<W>, start: i64, cut: i64, open: Vec<bool> }

pub struct Parts<W: Write + Seek> {
    cur: Mp4<W>,
    /// Recording time (100 ns) at which `cur` begins.
    start: i64,
    next: Option<Next<W>>,
    /// Sound near a cut whose exact place isn't known yet.
    held: Vec<(usize, Vec<u8>, i64)>,
    old: Option<Old<W>>,
    /// Complete except for the index.
    full: Vec<Mp4<W>>,
    tracks: usize,
    pub cuts: u32,
}

impl<W: Write + Seek> Parts<W> {
    pub fn new(first: Mp4<W>, tracks: usize) -> Self {
        Parts { cur: first, start: 0, next: None, held: Vec::new(), old: None, full: Vec::new(), tracks, cuts: 0 }
    }

    /// Go on in `next` from the first keyframe later than `after`.
    pub fn cut(&mut self, next: Mp4<W>, after: i64) { self.next = Some(Next { mp4: next, after }); }
    /// A cut is asked for or not complete yet.
    pub fn cutting(&self) -> bool { self.next.is_some() || self.old.is_some() }
    /// When the running file began, and how big it is.
    pub fn now(&self) -> (i64, u64) { (self.start, self.cur.bytes()) }
    /// Files that only need their index.
    pub fn take_full(&mut self) -> Vec<Mp4<W>> { std::mem::take(&mut self.full) }

    pub fn video(&mut self, data: &[u8], header: Option<&[u8]>, t: i64, dts: i64, dur: i64, key: bool) -> io::Result<()> {
        if key && let Some(n) = self.next.take_if(|n| t > n.after) {
            let before = std::mem::replace(&mut self.cur, n.mp4);
            let start = std::mem::replace(&mut self.start, t);
            self.cuts += 1;
            // two cuts close together: the one before gets no more sound
            if let Some(o) = self.old.take() { self.full.push(o.mp4); }
            if self.tracks == 0 { self.full.push(before); } else { self.old = Some(Old { mp4: before, start, cut: t, open: vec![true; self.tracks] }); }
            for (track, d, t) in std::mem::take(&mut self.held) { self.audio(track, &d, t); }
        }
        // a picture shown before the cut, but encoded after it
        if let Some(o) = self.old.as_mut().filter(|o| t < o.cut) { return o.mp4.video(data, header, t - o.start, dts - o.start, dur, key); }
        self.cur.video(data, header, t - self.start, dts - self.start, dur, key)
    }

    pub fn audio(&mut self, track: usize, data: &[u8], t: i64) {
        if self.next.as_ref().is_some_and(|n| t + 2 * AAC > n.after) { self.held.push((track, data.to_vec(), t)); return; }
        if let Some(o) = &mut self.old {
            if t < o.cut { o.mp4.audio(track, data, t - o.start); } else if let Some(x) = o.open.get_mut(track) { *x = false; }
            if t + 2 * AAC <= o.cut { return; }
            if !o.open.contains(&true) { self.full.push(self.old.take().unwrap().mp4); }
        }
        self.cur.audio(track, data, t - self.start);
    }

    /// The end of the recording: every file gets its index. The one asked for but never begun is
    /// left alone. Returns the last file.
    pub fn finish(mut self) -> io::Result<Mp4<W>> {
        self.next = None;
        for (track, d, t) in std::mem::take(&mut self.held) { self.audio(track, &d, t); }
        let mut r = Ok(());
        for mut m in self.full.into_iter().chain(self.old.map(|o| o.mp4)) { r = r.and(m.finish()); }
        self.cur.finish().and(r).map(|_| self.cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Codec;
    use crate::rec::fmp4::VideoInfo;
    use std::io::Cursor;

    fn file(tracks: usize) -> Mp4<Cursor<Vec<u8>>> { Mp4::new(Cursor::new(Vec::new()), VideoInfo { codec: Codec::H264, w: 640, h: 360 }, tracks, 160).unwrap() }
    fn picture(key: bool) -> Vec<u8> {
        let mut v = Vec::new();
        if key { v.extend([0, 0, 0, 1, 0x67, 0x64, 0, 0x1f, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80]); }
        v.extend([0, 0, 0, 1, if key { 0x65 } else { 0x41 }, 9, 9, 9]);
        v
    }

    #[test]
    fn every_picture_once_and_sound_over_the_cut() {
        let mut p = Parts::new(file(1), 1);
        let dur = 10_000_000 / 60;
        let mut sound = 0;
        for i in 0..240i64 {
            if i == 100 { p.cut(file(1), 99 * dur); }
            // the encoder needs a moment until the keyframe comes
            p.video(&picture(i % 60 == 0 || i == 103), None, i * dur, i * dur, dur, i % 60 == 0 || i == 103).unwrap();
            // sound runs behind
            while sound * AAC < (i - 6) * dur { p.audio(0, &[1, 2, 3], sound * AAC); sound += 1; }
        }
        assert_eq!((p.cuts, p.cutting(), p.now().0), (1, false, 103 * dur));
        let old = p.take_full().pop().unwrap();
        assert_eq!((old.count(0), p.cur.count(0)), (103, 137));
        // the packet with the cut is in both, the one before it a second time in the new file
        assert_eq!(old.count(1) + p.cur.count(1), sound as usize + 2);
    }

    #[test]
    fn a_cut_that_never_came_changes_nothing() {
        let mut p = Parts::new(file(1), 1);
        for i in 0..50i64 {
            if i == 20 { p.cut(file(1), 19 * 166_667); }
            p.video(&picture(i == 0), None, i * 166_667, i * 166_667, 166_667, i == 0).unwrap();
            p.audio(0, &[1], i * AAC);
        }
        let m = p.finish().unwrap();
        assert_eq!((m.count(0), m.count(1)), (50, 50));
    }
}
