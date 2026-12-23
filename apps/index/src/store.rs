//! On-disk index, append-only so the worker never rewrites what it already has and a crash loses at
//! most the record being written:
//! - `images.vec` / `docs.vec`: 16-byte header + fixed-size f16 rows (CLIP 512-d / MiniLM 384-d),
//!   memory-mapped by readers.
//! - `images.jsonl` / `docs.jsonl`: one [`Rec`] per row (`row` = index into the .vec file); a later
//!   line for the same path replaces the earlier one, `row: -1` deletes it.
//! - `text.jsonl`: [`TextRec`] per file (OCR text of photos, extracted text + summary of documents).
//!
//! Changed files are detected by path + size + mtime; unchanged files are never processed twice.
//!
//! Made for whole drives: RAM holds one small record per file (and 16 bytes per passage) with the
//! offset of its line. Texts, summaries and snippets stay on the disk and are read when they are
//! shown; keyword search runs over the memory-mapped file. A reader that already has the index only
//! parses the lines added since.

use std::collections::HashMap;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

const MAGIC: &[u8; 8] = b"GIXVEC01";
const HEADER: usize = 16;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Rec {
    pub row: i64,
    pub path: PathBuf,
    #[serde(default)] pub size: u64,
    #[serde(default)] pub mtime: i64,
    /// Gallery thumbnail (images/videos).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub thumb: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub video: bool,
    /// Document chunk number / first characters of that chunk.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub chunk: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub snippet: Option<String>,
    /// CLIP's guess that the photo contains text (0..1); OCR ran when high.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub textiness: Option<f32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TextRec {
    pub path: PathBuf,
    #[serde(default)] pub size: u64,
    #[serde(default)] pub mtime: i64,
    /// "ocr" (photo), "pdf", "file"
    #[serde(default)] pub kind: String,
    #[serde(default)] pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub lang: String,
    #[serde(default)] pub pages: u32,
    #[serde(default)] pub ocr_pages: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub error: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub deleted: bool,
    /// Read by the server for a "summary" request, not by the worker: it has no passages yet, and
    /// it may lie outside the document folders.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub on_demand: bool,
    /// The text's folded words (`lang::fold_words`), searched in place. Filled in by [`TextStore::put`].
    #[serde(default, skip_serializing_if = "String::is_empty")] pub words: String,
}

/// Text stored per file (search + snippets); summaries are made from the full text at index time.
pub const STORED_TEXT: usize = 30_000;

pub fn key(p: &Path) -> String { p.to_string_lossy().to_lowercase() }

/// Where a .jsonl file was read up to, so only added lines are parsed again.
#[derive(Default)]
struct Tail { id: u64, parsed: u64, len: u64 }

impl Tail {
    fn changed(&self, p: &Path) -> bool { let (id, len) = crate::sys::file_id(p); id != self.id || len != self.len }

    /// Call `f(offset, line)` for every complete line not seen yet. `reset` is called first when the
    /// file was replaced (compaction), so everything is read again.
    fn read<S>(&mut self, p: &Path, s: &mut S, reset: impl FnOnce(&mut S), mut f: impl FnMut(&mut S, u64, &[u8])) {
        let (id, len) = crate::sys::file_id(p);
        if id != self.id || len < self.parsed { *self = Tail { id, ..Default::default() }; reset(s); }
        self.len = len;
        let Ok(mut file) = std::fs::File::open(p) else { return };
        if file.seek(SeekFrom::Start(self.parsed)).is_err() { return; }
        let mut r = std::io::BufReader::with_capacity(1 << 20, file.take(len - self.parsed));
        let mut line = Vec::new();
        loop {
            line.clear();
            match r.read_until(b'\n', &mut line) { Ok(n) if n > 0 && line.ends_with(b"\n") => {} _ => break } // half a line: next time
            f(s, self.parsed, &line[..line.len() - 1]);
            self.parsed += line.len() as u64;
        }
    }

    /// We appended `len` bytes at `at` ourselves. If someone else wrote in between, the next refresh reads both.
    fn wrote(&mut self, p: &Path, at: u64, len: u64) {
        if at != self.parsed { return; }
        if at == 0 { self.id = crate::sys::file_id(p).0; }
        self.parsed = at + len;
        self.len = self.parsed;
    }
}

/// Append whole lines; returns the offset they were written at.
fn append_lines(p: &Path, lines: &[u8]) -> std::io::Result<u64> {
    let mut f = std::fs::OpenOptions::new().create(true).read(true).append(true).open(p)?;
    // half a line at the end (full disk, power cut) must not swallow the first new one
    let mut last = *b"\n";
    if f.metadata()?.len() > 0 { f.seek(SeekFrom::End(-1))?; f.read_exact(&mut last)?; }
    if last != *b"\n" { f.write_all(b"\n")?; }
    f.write_all(lines)?;
    let end = f.stream_position()?;
    f.sync_data()?;
    Ok(end - lines.len() as u64)
}

fn line_at(p: &Path, at: u64) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(p).ok()?;
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut line = Vec::new();
    std::io::BufReader::with_capacity(16 << 10, f).read_until(b'\n', &mut line).ok()?;
    Some(line)
}

/// Run `f` over slices of `items` on several threads when there are many, and join the results.
pub fn par<T: Sync, R: Send>(items: &[T], f: impl Fn(&[T]) -> Vec<R> + Sync) -> Vec<R> {
    let n = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2) / 2).clamp(1, 8);
    if items.len() < 5000 || n == 1 { return f(items); }
    std::thread::scope(|s| {
        let f = &f;
        let hs: Vec<_> = items.chunks(items.len().div_ceil(n)).map(|c| s.spawn(move || f(c))).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

/// One vector of a file: its row in the .vec file and where its line starts in the .jsonl file.
#[derive(Clone, Copy, Debug)]
pub struct Row { pub row: u32, pub at: u64 }

/// A file in a [`VecStore`] (a photo has one row, a document one per passage).
#[derive(Clone, Debug)]
pub struct Item { pub path: PathBuf, pub size: u64, pub mtime: i64, pub thumb: Option<PathBuf>, pub rows: Vec<Row> }

/// Vectors + their records.
pub struct VecStore {
    vec_path: PathBuf,
    meta_path: PathBuf,
    pub dim: usize,
    /// Live files by folded path.
    pub live: HashMap<String, Item>,
    pub rows: usize,
    dead: usize,
    map: Option<memmap2::Mmap>,
    tail: Tail,
}

impl VecStore {
    pub fn open(vec_path: PathBuf, meta_path: PathBuf, dim: usize) -> VecStore {
        let mut s = VecStore { vec_path, meta_path, dim, live: HashMap::new(), rows: 0, dead: 0, map: None, tail: Tail::default() };
        s.read();
        s
    }

    /// Read what another process (the worker) added. Cheap when nothing changed.
    pub fn refresh(&mut self) -> bool {
        if !self.tail.changed(&self.meta_path) { return false; }
        self.read();
        true
    }

    fn read(&mut self) {
        self.remap();
        // the records of the old file don't fit the new vectors: better none than wrong ones
        if self.finish_compaction().is_err() { self.rows = 0; }
        let p = self.meta_path.clone();
        let mut tail = std::mem::take(&mut self.tail);
        tail.read(&p, self, |s| { s.live.clear(); s.dead = 0; }, |s, at, line| {
            if let Ok(r) = serde_json::from_slice::<Rec>(line) { s.apply(r, at); }
        });
        self.tail = tail;
    }

    fn apply(&mut self, r: Rec, at: u64) {
        let k = key(&r.path);
        if r.row < 0 {
            if let Some(old) = self.live.remove(&k) { self.dead += old.rows.len(); }
            return;
        }
        if r.row as usize >= self.rows { return; } // vector not written (crash between the two writes)
        let row = Row { row: r.row as u32, at };
        match self.live.get_mut(&k) {
            // the next passage of the same version of the file
            Some(i) if i.size == r.size && i.mtime == r.mtime && r.chunk.unwrap_or(0) != 0 => i.rows.push(row),
            // A new version, a photo's row, or a document's first passage starts afresh: a document whose
            // pass was interrupted is done again, and the first attempt must not stay as duplicates.
            Some(i) => { self.dead += i.rows.len(); *i = Item { path: r.path, size: r.size, mtime: r.mtime, thumb: r.thumb, rows: vec![row] }; }
            None => { self.live.insert(k, Item { path: r.path, size: r.size, mtime: r.mtime, thumb: r.thumb, rows: vec![row] }); }
        }
    }

    pub fn get(&self, path: &Path) -> Option<&Item> { self.live.get(&key(path)) }

    /// Is this exact version of the file indexed?
    pub fn has(&self, path: &Path, size: u64, mtime: i64) -> bool { self.get(path).is_some_and(|r| r.size == size && r.mtime == mtime) }

    /// Best cosine similarity of `q` (normalized) per file: (score, file, its best row).
    pub fn scan(&self, q: &[f32]) -> Vec<(f32, &Item, Row)> {
        let Some(m) = self.map.as_ref() else { return Vec::new() };
        let mut items: Vec<&Item> = self.live.values().collect();
        items.sort_unstable_by_key(|i| i.rows[0].row); // read the file front to back
        par(&items, |items| items.iter().filter_map(|i| {
            i.rows.iter().filter_map(|r| {
                let o = HEADER + r.row as usize * self.dim * 2;
                let b = m.get(o..o + self.dim * 2)?;
                Some((b.chunks_exact(2).zip(q).map(|(c, q)| half::f16::from_le_bytes([c[0], c[1]]).to_f32() * q).sum::<f32>(), *i, *r))
            }).max_by(|a, b| a.0.total_cmp(&b.0))
        }).collect())
    }

    /// First characters of a passage.
    pub fn snippet(&self, r: Row) -> Option<String> { serde_json::from_slice::<Rec>(&line_at(&self.meta_path, r.at)?).ok()?.snippet }

    fn header(&self) -> Vec<u8> {
        let mut h = MAGIC.to_vec();
        h.extend_from_slice(&(self.dim as u32).to_le_bytes());
        h.extend_from_slice(&[0; 4]);
        h
    }

    /// [`compact`](Self::compact) replaces two files. Interrupted in between, only the second new one is
    /// still there, and it belongs to the vectors that are already in place.
    fn finish_compaction(&self) -> std::io::Result<()> {
        let (tv, tm) = (self.vec_path.with_extension("vec.new"), self.meta_path.with_extension("jsonl.new"));
        for i in 0.. {
            if tv.exists() || !tm.exists() { break; }
            // a virus scanner or the server may be reading the old file for a moment
            if let Err(e) = std::fs::rename(&tm, &self.meta_path) {
                if i == 20 { return Err(e); }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        Ok(())
    }

    /// Append rows (`vecs` = recs.len() × dim) and their records. Worker only.
    pub fn append(&mut self, recs: Vec<Rec>, vecs: &[f32]) -> std::io::Result<()> {
        if recs.is_empty() { return Ok(()); }
        self.finish_compaction()?;
        self.map = None; // never hold our own map while growing the file
        // write, not append: Windows only lets a file opened for writing be cut (`set_len`)
        let mut f = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&self.vec_path)?;
        let len = f.metadata()?.len() as usize;
        let mut head = vec![0; HEADER.min(len)];
        f.read_exact(&mut head)?;
        if head != self.header() {
            // new, or damaged by a power cut: nothing in it can be used, so start both files afresh
            if len > 0 { f.set_len(0)?; }
            f.seek(SeekFrom::Start(0))?;
            std::fs::File::create(&self.meta_path)?;
            self.live.clear();
            self.dead = 0;
            self.tail = Tail::default();
            f.write_all(&self.header())?;
        } else {
            // Half a row at the end (full disk, power cut) would shift every later one: fill it up.
            // Cutting it off isn't possible while the server has the file mapped.
            let row = self.dim * 2;
            f.seek(SeekFrom::End(0))?;
            f.write_all(&vec![0; (row - (len - HEADER) % row) % row])?;
        }
        let rows_now = (f.metadata()?.len() as usize - HEADER) / (self.dim * 2);
        let mut buf = Vec::with_capacity(vecs.len() * 2);
        for x in vecs { buf.extend_from_slice(&half::f16::from_f32(*x).to_le_bytes()); }
        f.write_all(&buf)?;
        f.sync_data()?;
        drop(f);
        self.rows = rows_now + vecs.len() / self.dim;
        let mut lines = Vec::new();
        let mut placed = Vec::new();
        for (i, mut r) in recs.into_iter().enumerate() {
            r.row = (rows_now + i) as i64;
            let o = lines.len() as u64;
            serde_json::to_writer(&mut lines, &r)?;
            lines.push(b'\n');
            placed.push((r, o));
        }
        let at = append_lines(&self.meta_path, &lines)?;
        for (r, o) in placed { self.apply(r, at + o); }
        self.tail.wrote(&self.meta_path, at, lines.len() as u64);
        Ok(())
    }

    fn remap(&mut self) {
        self.map = std::fs::File::open(&self.vec_path).ok().and_then(|f| unsafe { memmap2::Mmap::map(&f) }.ok())
            .filter(|m| m.len() >= HEADER && &m[..8] == MAGIC && u32::from_le_bytes(m[8..12].try_into().unwrap()) as usize == self.dim);
        self.rows = self.map.as_ref().map(|m| (m.len() - HEADER) / (self.dim * 2)).unwrap_or(0);
    }

    /// Forget files that no longer exist.
    pub fn remove(&mut self, paths: &[PathBuf]) -> std::io::Result<()> {
        let mut lines = Vec::new();
        for p in paths {
            if let Some(old) = self.live.remove(&key(p)) {
                self.dead += old.rows.len();
                serde_json::to_writer(&mut lines, &Rec { row: -1, path: p.clone(), ..Default::default() })?;
                lines.push(b'\n');
            }
        }
        if !lines.is_empty() { let at = append_lines(&self.meta_path, &lines)?; self.tail.wrote(&self.meta_path, at, lines.len() as u64); }
        Ok(())
    }

    /// Rewrite both files without dead rows when they are > 30 % garbage. Worker only; if the server
    /// has the old file mapped the rename fails and we simply try again next pass.
    pub fn compact(&mut self) {
        let live_rows: usize = self.live.values().map(|v| v.rows.len()).sum();
        if self.dead < 200 || self.dead * 10 < (live_rows + self.dead) * 3 { return; }
        self.remap();
        let res = (|| -> std::io::Result<()> {
            let tv = self.vec_path.with_extension("vec.new");
            let tm = self.meta_path.with_extension("jsonl.new");
            let mut fv = std::io::BufWriter::new(std::fs::File::create(&tv)?);
            let mut fm = std::io::BufWriter::new(std::fs::File::create(&tm)?);
            fv.write_all(&self.header())?;
            let m = self.map.as_ref().ok_or(std::io::ErrorKind::NotFound)?;
            let mut old = std::io::BufReader::new(std::fs::File::open(&self.meta_path)?);
            let mut items: Vec<&Item> = self.live.values().collect();
            items.sort_unstable_by_key(|i| i.rows[0].at);
            let mut n = 0i64;
            let mut line = Vec::new();
            for r in items.iter().flat_map(|i| &i.rows) {
                let o = HEADER + r.row as usize * self.dim * 2;
                line.clear();
                old.seek(SeekFrom::Start(r.at))?;
                old.read_until(b'\n', &mut line)?;
                let mut rec: Rec = serde_json::from_slice(&line)?;
                fv.write_all(&m[o..o + self.dim * 2])?;
                rec.row = n;
                n += 1;
                serde_json::to_writer(&mut fm, &rec)?;
                fm.write_all(b"\n")?;
            }
            // on the disk before they replace anything
            fv.into_inner()?.sync_all()?;
            fm.into_inner()?.sync_all()?;
            drop(old);
            self.map = None;
            std::fs::rename(&tv, &self.vec_path)?;
            self.finish_compaction()
        })();
        if let Err(e) = res { crate::sys::log(&format!("compaction postponed: {e}")); }
        self.tail = Tail::default();
        self.live.clear();
        self.dead = 0;
        self.read();
    }

    pub fn count(&self) -> usize { self.live.len() }
}

/// What [`TextStore`] keeps in RAM of a [`TextRec`].
#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: i64,
    pub kind: String,
    pub error: String,
    pub on_demand: bool,
    pub has_text: bool,
    /// Its line in the file.
    at: u64,
    len: u32,
    /// The folded words inside the line: offset, length.
    words: (u32, u32),
    /// Lines written before 0.5.0 have no words: folded here until the worker rewrites the file.
    old_words: Option<Box<str>>,
}

#[derive(Deserialize)]
struct Line<'a> {
    path: PathBuf,
    #[serde(default)] size: u64,
    #[serde(default)] mtime: i64,
    #[serde(default)] kind: String,
    #[serde(borrow, default)] text: Option<&'a RawValue>,
    #[serde(default)] error: String,
    #[serde(default)] deleted: bool,
    #[serde(default)] on_demand: bool,
    #[serde(borrow, default)] words: Option<&'a RawValue>,
}

/// `text.jsonl` (and `summaries.jsonl`): latest record per path.
pub struct TextStore {
    path: PathBuf,
    pub recs: HashMap<String, Meta>,
    tail: Tail,
    /// Opened for searching: the file is mapped and old lines are folded.
    search: bool,
    map: Option<memmap2::Mmap>,
    /// Lines without folded words.
    old: usize,
}

impl TextStore {
    pub fn open(path: PathBuf, search: bool) -> TextStore {
        let mut s = TextStore { path, recs: HashMap::new(), tail: Tail::default(), search, map: None, old: 0 };
        s.read();
        s
    }

    pub fn refresh(&mut self) -> bool {
        if !self.tail.changed(&self.path) { return false; }
        self.read();
        true
    }

    fn read(&mut self) {
        let p = self.path.clone();
        let mut tail = std::mem::take(&mut self.tail);
        tail.read(&p, self, |s| { s.recs.clear(); s.old = 0; }, |s, at, line| s.apply(at, line));
        self.tail = tail;
        self.remap();
    }

    fn remap(&mut self) {
        if self.search { self.map = std::fs::File::open(&self.path).ok().and_then(|f| unsafe { memmap2::Mmap::map(&f) }.ok()); }
    }

    fn apply(&mut self, at: u64, line: &[u8]) {
        let Ok(l) = serde_json::from_slice::<Line>(line) else { return };
        let k = key(&l.path);
        if l.deleted { self.recs.remove(&k); return; }
        let has_text = l.text.is_some_and(|t| t.get().len() > 2);
        let words = l.words.map(|w| w.get()).filter(|w| w.len() > 2 && !w.contains('\\'))
            .map(|w| ((w.as_ptr() as usize - line.as_ptr() as usize + 1) as u32, w.len() as u32 - 2)).unwrap_or_default();
        let mut old_words = None;
        if has_text && words.1 == 0 {
            self.old += 1;
            if self.search { old_words = l.text.and_then(|t| serde_json::from_str::<String>(t.get()).ok()).map(|t| crate::lang::fold_words(&t).into()); }
        }
        self.recs.insert(k, Meta { path: l.path, size: l.size, mtime: l.mtime, kind: l.kind, error: l.error, on_demand: l.on_demand, has_text,
            at, len: line.len() as u32, words, old_words });
    }

    /// The folded words of a record (only in a store opened for searching).
    pub fn words<'a>(&'a self, m: &'a Meta) -> &'a str {
        if let Some(w) = &m.old_words { return w; }
        let o = m.at as usize + m.words.0 as usize;
        self.map.as_ref().and_then(|b| b.get(o..o + m.words.1 as usize)).and_then(|b| std::str::from_utf8(b).ok()).unwrap_or("")
    }

    pub fn get(&self, p: &Path) -> Option<&Meta> { self.recs.get(&key(p)) }

    pub fn current(&self, p: &Path, size: u64, mtime: i64) -> Option<&Meta> {
        self.get(p).filter(|r| r.size == size && r.mtime == mtime)
    }

    /// The whole record, read from the disk.
    pub fn full(&self, m: &Meta) -> Option<TextRec> {
        let mut f = std::fs::File::open(&self.path).ok()?;
        f.seek(SeekFrom::Start(m.at)).ok()?;
        let mut b = vec![0; m.len as usize];
        f.read_exact(&mut b).ok()?;
        serde_json::from_slice(&b).ok()
    }

    pub fn put(&mut self, mut r: TextRec) -> std::io::Result<()> {
        if r.text.len() > STORED_TEXT {
            let mut cut = STORED_TEXT;
            while !r.text.is_char_boundary(cut) { cut -= 1; }
            r.text.truncate(cut);
        }
        r.words = crate::lang::fold_words(&r.text);
        let mut line = serde_json::to_vec(&r)?;
        line.push(b'\n');
        let at = append_lines(&self.path, &line)?;
        self.apply(at, &line[..line.len() - 1]);
        self.tail.wrote(&self.path, at, line.len() as u64);
        self.remap();
        Ok(())
    }

    pub fn delete(&mut self, paths: &[PathBuf]) -> std::io::Result<()> {
        let mut lines = Vec::new();
        for p in paths {
            if self.recs.remove(&key(p)).is_some() {
                serde_json::to_writer(&mut lines, &TextRec { path: p.clone(), deleted: true, ..Default::default() })?;
                lines.push(b'\n');
            }
        }
        if !lines.is_empty() { let at = append_lines(&self.path, &lines)?; self.tail.wrote(&self.path, at, lines.len() as u64); }
        Ok(())
    }

    /// Rewrite without superseded lines when the file is mostly history, or once to add the folded words.
    /// Worker only; postponed while the server has the file mapped.
    pub fn compact(&mut self) {
        let live: u64 = self.recs.values().map(|r| r.len as u64 + 1).sum();
        if self.old == 0 && (self.tail.parsed < 4 << 20 || self.tail.parsed < live * 2) { return; }
        let tmp = self.path.with_extension("jsonl.new");
        let res = (|| -> std::io::Result<()> {
            let mut w = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
            let mut order: Vec<&Meta> = self.recs.values().collect();
            order.sort_unstable_by_key(|m| m.at);
            for m in order {
                let Some(mut r) = self.full(m) else { continue };
                if r.words.is_empty() { r.words = crate::lang::fold_words(&r.text); }
                serde_json::to_writer(&mut w, &r)?;
                w.write_all(b"\n")?;
            }
            w.into_inner()?.sync_all()?;
            // lines the server added meanwhile would be lost: next pass then
            if self.tail.changed(&self.path) { return Err(std::io::Error::other("the file changed")); }
            self.map = None;
            std::fs::rename(&tmp, &self.path)
        })();
        match res {
            Ok(()) => { self.tail = Tail::default(); self.recs.clear(); self.old = 0; self.read(); }
            Err(e) => { let _ = std::fs::remove_file(&tmp); crate::sys::log(&format!("text compaction postponed: {e}")); }
        }
    }
}

pub fn images() -> VecStore { VecStore::open(crate::paths::images_vec(), crate::paths::images_meta(), crate::models::CLIP_DIM) }
pub fn docs() -> VecStore { VecStore::open(crate::paths::docs_vec(), crate::paths::docs_meta(), crate::models::text::MINILM_DIM) }
/// `search`: opened by the query side ([`TextStore::words`] works).
pub fn texts(search: bool) -> TextStore { TextStore::open(crate::paths::text_file(), search) }
pub fn summaries() -> TextStore { TextStore::open(crate::paths::summaries_file(), false) }

/// `--check-storage`: write, damage, repair and compact a small index in the temp folder, with a second
/// reader like the search server. Real Windows is stricter about open files than the build machine.
pub fn self_check() -> Result<(), String> {
    let d = std::env::temp_dir().join(format!("GalaxyIndex-check-{}", std::process::id()));
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    // with and without a reader when the files are compacted: Windows versions differ in what they allow then
    let r = [true, false].into_iter().try_for_each(|reading| {
        let d = d.join(if reading { "read" } else { "alone" });
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        check_in(&d, reading).map_err(|e| format!("{e} (reader: {reading})"))
    });
    let _ = std::fs::remove_dir_all(&d);
    r
}

fn check_in(d: &Path, reading: bool) -> Result<(), String> {
    fn step<T>(name: &str, r: std::io::Result<T>) -> Result<T, String> { r.map_err(|e| format!("{name}: {e}")) }
    let ok = |name: &str, x: bool| if x { Ok(()) } else { Err(format!("{name}: wrong result")) };
    let (v, m, t) = (d.join("t.vec"), d.join("t.jsonl"), d.join("text.jsonl"));
    let open = || VecStore::open(v.clone(), m.clone(), 4);
    let photo = |p: &str, mtime: i64| vec![Rec { path: p.into(), size: 1, mtime, ..Default::default() }];
    let damage = |p: &Path, b: &[u8]| std::fs::OpenOptions::new().append(true).open(p).and_then(|mut f| f.write_all(b));
    let finds = |s: &VecStore, q: [f32; 4], p: &str| s.scan(&q).into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).is_some_and(|x| x.0 == 1.0 && x.1.path == Path::new(p));
    let (a, b, c) = ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]);

    step("new index", open().append(photo("a.jpg", 1), &a))?;
    step("half a row", damage(&v, &[1, 2, 3]))?;
    step("half a line", damage(&m, b"{\"row\":1,\"pa"))?;
    let mut reader = open(); // has the vectors mapped, like the search server
    let mut s = open();
    step("append while it is read", s.append(photo("b.jpg", 1), &b))?;
    reader.refresh();
    ok("append while it is read", reader.count() == 2 && finds(&reader, a, "a.jpg") && finds(&reader, b, "b.jpg"))?;
    for i in 0..300 { step("many versions", s.append(photo("c.jpg", i), &c))?; }
    let mut reader = Some(reader).filter(|_| reading);
    s.compact(); // postponed or done, depending on the reader; never wrong
    ok("compact while it is read", s.count() == 3 && finds(&open(), c, "c.jpg"))?;
    if let Some(r) = &mut reader { r.refresh(); ok("read after compacting", r.count() == 3 && finds(r, c, "c.jpg"))?; }
    step("append after that", s.append(photo("a.jpg", 2), &a))?;
    drop(reader);
    for i in 1000..1300 { step("many versions", s.append(photo("c.jpg", i), &c))?; }
    s.compact();
    let new = open();
    if s.count() != 3 || new.rows != 3 { return Err(format!("compact: {} files, {} rows", s.count(), new.rows)); }
    ok("compact", finds(&new, a, "a.jpg") && finds(&new, b, "b.jpg") && finds(&new, c, "c.jpg"))?;
    drop(new);
    step("remove", s.remove(&["b.jpg".into()]))?;
    ok("remove", open().count() == 2)?;
    drop(s);
    step("damaged start", std::fs::write(&v, [0; 40]))?;
    step("start again", open().append(photo("d.jpg", 1), &b))?;
    step("empty file left by 0.5.1", std::fs::write(&v, []))?;
    step("start from the empty file", open().append(photo("d.jpg", 1), &b))?;
    ok("start again", open().count() == 1 && finds(&open(), b, "d.jpg"))?;

    let text = |p: &str, x: String| TextRec { path: p.into(), size: 1, mtime: 1, kind: "file".into(), text: x, ..Default::default() };
    let mut w = TextStore::open(t.clone(), false);
    step("new text", w.put(text("a.txt", "eins".into())))?;
    let mut reader = TextStore::open(t.clone(), true);
    for i in 0..300 { step("texts while they are read", w.put(text("b.txt", format!("zwei {i} ") + &"x".repeat(20_000))))?; }
    step("delete", w.put(text("c.txt", "drei".into())).and_then(|_| w.delete(&["c.txt".into()])))?;
    w.compact();
    reader.refresh();
    ok("texts while they are read", w.recs.len() == 2 && reader.recs.len() == 2 && reader.words(&reader.recs["b.txt"]).starts_with("zwei 299"))?;
    drop(reader);
    w.compact();
    let len = step("compact texts", std::fs::metadata(&t))?.len();
    ok("compact texts", len < 1 << 20 && TextStore::open(t.clone(), true).recs.len() == 2)?;
    step("replace a file", crate::sys::write_atomic(&d.join("s.json"), b"1").and_then(|_| crate::sys::write_atomic(&d.join("s.json"), b"2")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gix-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn rec(p: &str, mtime: i64, chunk: Option<u32>) -> Rec { Rec { path: p.into(), size: 1, mtime, chunk, snippet: chunk.map(|c| format!("passage {c}")), ..Default::default() } }

    #[test]
    fn redone_document_has_no_duplicate_passages() {
        let d = dir("vec");
        let open = || VecStore::open(d.join("t.vec"), d.join("t.jsonl"), 4);
        let mut s = open();
        let mut reader = open();
        for (mtime, n) in [(1, 3), (1, 3), (2, 2)] {
            s.append((0..n).map(|i| rec("a.pdf", mtime, Some(i))).collect(), &vec![0.5; n as usize * 4]).unwrap();
            assert_eq!(s.live["a.pdf"].rows.len(), n as usize);
            assert_eq!(open().live["a.pdf"].rows.len(), n as usize); // the same after reading it back
            assert!(reader.refresh()); // and after reading only what was added
            assert_eq!(reader.live["a.pdf"].rows.len(), n as usize);
            assert!(!reader.refresh());
        }
        for _ in 0..2 { s.append(vec![rec("b.jpg", 1, None)], &[0.5; 4]).unwrap(); }
        reader.refresh();
        assert_eq!(reader.live["b.jpg"].rows.len(), 1);
        assert_eq!(reader.scan(&[1.0, 0.0, 0.0, 0.0]).len(), 2);
        assert_eq!(reader.snippet(reader.live["a.pdf"].rows[1]).unwrap(), "passage 1");
        // compaction: the same content, and a reader that knew the old file starts over
        for i in 0..300 { s.append(vec![rec("c.jpg", i, None)], &[0.25; 4]).unwrap(); }
        drop(reader.map.take());
        s.compact();
        assert_eq!((s.rows, s.count()), (4, 3));
        assert!(reader.refresh());
        assert_eq!((reader.rows, reader.count(), reader.live["c.jpg"].mtime), (4, 3, 299));
        assert_eq!(reader.snippet(reader.live["a.pdf"].rows[1]).unwrap(), "passage 1");
        drop((s, reader));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn storage_check_passes() { self_check().unwrap(); }

    #[test]
    fn half_written_files_do_no_harm() {
        let d = dir("half");
        let (v, m) = (d.join("t.vec"), d.join("t.jsonl"));
        let open = || VecStore::open(v.clone(), m.clone(), 4);
        let add = |p: &Path, b: &[u8]| std::fs::OpenOptions::new().append(true).open(p).unwrap().write_all(b).unwrap();
        let one = |i: usize| { let mut q = vec![0.0; 4]; q[i] = 1.0; q };
        let best = |s: &VecStore, i: usize| s.scan(&one(i)).into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).map(|x| (x.0, x.1.path.clone())).unwrap();
        open().append(vec![rec("a.jpg", 1, None)], &one(0)).unwrap();
        // the disk was full in the middle of a row and of a line
        add(&v, &[1, 2, 3]);
        add(&m, b"{\"row\":1,\"path\":\"lost");
        let mut s = open();
        s.append(vec![rec("b.jpg", 1, None)], &one(1)).unwrap();
        s.append(vec![rec("c.jpg", 1, None)], &one(2)).unwrap();
        s.refresh();
        for s in [&s, &open()] {
            assert_eq!(s.count(), 3);
            for (i, p) in ["a.jpg", "b.jpg", "c.jpg"].iter().enumerate() { assert_eq!(best(s, i), (1.0, PathBuf::from(p))); }
        }
        // interrupted between the two renames of a compaction: the second one is made up for
        std::fs::rename(&m, m.with_extension("jsonl.new")).unwrap();
        std::fs::write(&m, b"{\"row\":0,\"path\":\"old.jpg\"}\n").unwrap();
        s = open();
        assert_eq!((s.count(), best(&s, 2).1), (3, PathBuf::from("c.jpg")));
        // the start of the vectors was lost: begin again instead of never finding anything
        drop(s);
        std::fs::write(&v, [0; 40]).unwrap();
        let mut s = open();
        assert_eq!(s.count(), 0);
        s.append(vec![rec("d.jpg", 1, None)], &one(3)).unwrap();
        assert_eq!((open().count(), best(&open(), 3).0), (1, 1.0));
        drop(s);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn texts_stay_on_disk_and_are_searchable() {
        let d = dir("text");
        let p = d.join("text.jsonl");
        // a line of 0.4.x, without words
        std::fs::write(&p, "{\"path\":\"old.txt\",\"size\":1,\"mtime\":1,\"kind\":\"file\",\"text\":\"In D\u{fc}sseldorf\\n\\\"Stra\u{df}e\\\"\"}\n").unwrap();
        let mut w = TextStore::open(p.clone(), false);
        let mut r = TextStore::open(p.clone(), true);
        assert!(r.words(&r.recs["old.txt"]).contains("dusseldorf strasse"));
        let new = |path: &str, text: &str| TextRec { path: path.into(), size: 2, mtime: 2, kind: "file".into(), text: text.into(), summary: "S".into(), ..Default::default() };
        w.put(new("New.md", "Gr\u{fc}\u{df}e,\n\"zitiert\" \\ Ende")).unwrap();
        // two writers at once: neither loses the other's line
        r.put(new("other.md", "vom Server")).unwrap();
        w.put(new("third.md", "vom Worker")).unwrap();
        r.refresh();
        w.refresh();
        assert_eq!((r.recs.len(), w.recs.len()), (4, 4));
        for (k, t) in [("new.md", "grusse zitiert ende"), ("other.md", "vom server"), ("third.md", "vom worker")] { assert_eq!(r.words(&r.recs[k]), t); }
        assert_eq!(r.full(&r.recs["new.md"]).unwrap().text, "Gr\u{fc}\u{df}e,\n\"zitiert\" \\ Ende");
        drop(r);
        w.compact();
        assert_eq!((w.old, w.recs.len()), (0, 4));
        w.delete(&["other.md".into()]).unwrap();
        let r = TextStore::open(p, true);
        assert_eq!(r.recs.len(), 3);
        assert_eq!(r.words(&r.recs["old.txt"]), "in dusseldorf strasse");
        assert_eq!(r.full(&r.recs["new.md"]).unwrap().summary, "S");
        drop((r, w));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Timing by hand: `cargo test --release big_index -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn big_index() {
        let d = dir("big");
        let t = std::time::Instant::now();
        let mut s = VecStore::open(d.join("t.vec"), d.join("t.jsonl"), 384);
        for b in 0..100 {
            let recs: Vec<Rec> = (0..5000u32).map(|i| rec(&format!("D:\\\\Documents\\\\Some folder {b}\\\\Document number {}.pdf", i / 5), 1, Some(i % 5))).collect();
            s.append(recs, &vec![0.05; 5000 * 384]).unwrap();
        }
        eprintln!("write 500k passages of 100k documents: {:?}", t.elapsed());
        drop(s);
        let mb = || crate::sys::memory_mb().0;
        let (t, m) = (std::time::Instant::now(), mb());
        let mut s = VecStore::open(d.join("t.vec"), d.join("t.jsonl"), 384);
        eprintln!("open: {:?}, +{:.0} MB", t.elapsed(), mb() - m);
        for _ in 0..2 { let t = std::time::Instant::now(); assert_eq!(s.scan(&[0.05; 384]).len(), 100_000); eprintln!("search: {:?}", t.elapsed()); }
        let t = std::time::Instant::now();
        assert!(!s.refresh());
        eprintln!("nothing new: {:?}", t.elapsed());
        drop(s);
        let mut s = TextStore::open(d.join("x.jsonl"), true);
        let text = "Die Waschmaschine wurde am zw\u{f6}lften Dezember repariert. ".repeat(80);
        let mut f = std::io::BufWriter::new(std::fs::File::create(d.join("x.jsonl")).unwrap());
        for i in 0..60_000 { let r = TextRec { path: format!("D:\\\\t\\\\{i}.txt").into(), kind: "file".into(), text: text.clone(), words: crate::lang::fold_words(&text), ..Default::default() }; serde_json::to_writer(&mut f, &r).unwrap(); f.write_all(b"\n").unwrap(); }
        drop(f);
        let (t, m) = (std::time::Instant::now(), mb());
        s.refresh();
        eprintln!("open 60k texts, {} MB: {:?}, +{:.0} MB", s.tail.len >> 20, t.elapsed(), mb() - m);
        let recs: Vec<&Meta> = s.recs.values().collect();
        for _ in 0..2 { let t = std::time::Instant::now(); let f = memchr::memmem::Finder::new(b"gibtsnicht"); assert_eq!(par(&recs, |c| c.iter().filter(|m| f.find(s.words(m).as_bytes()).is_some()).map(|_| 1).collect()).len(), 0); eprintln!("keyword search: {:?}", t.elapsed()); }
        drop(s);
        let _ = std::fs::remove_dir_all(&d);
    }
}
