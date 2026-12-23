//! Reads .tar and .tar.gz (.tgz) files: old, POSIX (ustar, pax) and GNU headers. Every size, name
//! and number comes from the archive and is taken for hostile. Written for Cosmos Files.

use std::fs::File;
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::bufread::GzDecoder;

use super::rar::Fail;
use super::unpack::{Ctl, Each, Head, Want, What};

const BLOCK: usize = 512;
/// The longest name (or pax header) that is read into memory.
const MAX_HEADER: u64 = 1 << 20;

/// The archive file; says how far it has been read.
struct Source<'a> { f: File, pos: &'a AtomicU64 }

impl Read for Source<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { let n = self.f.read(b)?; self.pos.fetch_add(n as u64, Ordering::Relaxed); Ok(n) }
}
impl Seek for Source<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> { let n = self.f.seek(to)?; self.pos.store(n, Ordering::Relaxed); Ok(n) }
}

/// A gzip file can hold several compressed pieces in a row; anything else behind them is ignored.
struct Pieces<R: BufRead>(Option<GzDecoder<R>>);

impl<R: BufRead> Read for Pieces<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if b.is_empty() { return Ok(0); }
        while let Some(d) = &mut self.0 {
            let n = d.read(b)?;
            if n > 0 { return Ok(n); }
            let Some(mut rest) = self.0.take().map(GzDecoder::into_inner) else { break };
            if rest.fill_buf()?.first() == Some(&0x1F) { self.0 = Some(GzDecoder::new(rest)); }
        }
        Ok(0)
    }
}

enum Input<'a> { Plain(BufReader<Source<'a>>, u64), Gz(Box<Pieces<BufReader<Source<'a>>>>) }

impl Read for Input<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { match self { Input::Plain(r, _) => r.read(b), Input::Gz(r) => r.read(b) } }
}

impl Input<'_> {
    fn skip(&mut self, n: u64, ctl: &Ctl) -> std::io::Result<()> {
        if let Input::Plain(r, len) = self {
            if r.stream_position()?.checked_add(n).is_none_or(|to| to > *len) { return Err(ErrorKind::UnexpectedEof.into()); }
            return r.seek_relative(n as i64);
        }
        let mut buf = vec![0u8; 256 << 10];
        let mut left = n;
        while left > 0 {
            ctl.go_on()?;
            let want = left.min(buf.len() as u64) as usize;
            let got = self.read(&mut buf[..want])?;
            if got == 0 { return Err(ErrorKind::UnexpectedEof.into()); }
            left -= got as u64;
        }
        Ok(())
    }

    /// The next 512 bytes. None: the file ends here.
    fn block(&mut self) -> std::io::Result<Option<[u8; BLOCK]>> {
        let mut b = [0u8; BLOCK];
        let mut n = 0;
        while n < BLOCK {
            match self.read(&mut b[n..])? { 0 if n == 0 => return Ok(None), 0 => return Err(ErrorKind::UnexpectedEof.into()), k => n += k }
        }
        Ok(Some(b))
    }

    /// The content of a header entry (a long name, pax records).
    fn content(&mut self, size: u64, ctl: &Ctl) -> std::io::Result<Vec<u8>> {
        if size > MAX_HEADER { return Err(ErrorKind::InvalidData.into()); }
        let mut v = vec![0u8; size as usize];
        self.read_exact(&mut v)?;
        self.skip(padding(size), ctl)?;
        Ok(v)
    }
}

fn padding(size: u64) -> u64 { (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64 }

/// A number field: octal text, or binary when the first bit is set.
fn number(b: &[u8]) -> Option<u64> {
    if b[0] & 0x80 != 0 {
        // negative (dates before 1970) is of no use here
        if b[0] & 0x40 != 0 { return Some(0); }
        let mut v = (b[0] & 0x3F) as u64;
        for &x in &b[1..] { v = v.checked_mul(256)?.checked_add(x as u64)?; }
        return Some(v);
    }
    let digits: Vec<u8> = b.iter().copied().skip_while(|c| *c == b' ').take_while(|c| *c != 0 && *c != b' ').collect();
    digits.iter().try_fold(0u64, |v, c| if (b'0'..=b'7').contains(c) { v.checked_mul(8)?.checked_add((c - b'0') as u64) } else { None })
}

fn text(b: &[u8]) -> &[u8] { &b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())] }

/// Does the header's checksum fit? (Some old programs added the bytes up as signed numbers.)
fn valid(h: &[u8; BLOCK]) -> bool {
    let Some(sum) = number(&h[148..156]) else { return false };
    let byte = |i: usize| if (148..156).contains(&i) { b' ' } else { h[i] };
    (0..BLOCK).map(|i| byte(i) as u64).sum::<u64>() == sum || (0..BLOCK).map(|i| byte(i) as i8 as i64).sum::<i64>() == sum as i64
}

/// What a pax header says about the entry behind it.
#[derive(Default)]
struct Pax { path: Option<Vec<u8>>, link: Option<Vec<u8>>, size: Option<u64>, mtime: Option<u64>, sparse: bool }

impl Pax {
    /// Records like "18 path=some/name\n".
    fn read(&mut self, mut b: &[u8]) -> Option<()> {
        while !b.is_empty() {
            let gap = b.iter().take(12).position(|c| *c == b' ')?;
            let len: usize = std::str::from_utf8(&b[..gap]).ok()?.parse().ok()?;
            let record = b.get(gap + 1..len)?.strip_suffix(b"\n")?;
            b = &b[len..];
            let eq = record.iter().position(|c| *c == b'=')?;
            let (key, value) = (&record[..eq], &record[eq + 1..]);
            let num = || std::str::from_utf8(value).ok()?.split('.').next()?.parse::<u64>().ok();
            match key {
                b"path" => self.path = Some(value.to_vec()),
                b"linkpath" => self.link = Some(value.to_vec()),
                b"size" => self.size = Some(num()?),
                b"mtime" => self.mtime = num(),
                k if k.starts_with(b"GNU.sparse.") => self.sparse = true,
                _ => {}
            }
        }
        Some(())
    }
}

fn explain(e: Error) -> Fail {
    match e.kind() {
        ErrorKind::UnexpectedEof => "the archive isn't complete: it ends in the middle of a file.".into(),
        ErrorKind::InvalidData | ErrorKind::InvalidInput => "the archive is damaged.".into(),
        _ => Fail::Text(e.to_string()),
    }
}

pub(super) fn walk(path: &Path, ctl: &Ctl, want: Want, each: Each) -> Result<(), Fail> {
    let mut f = File::open(path).map_err(|e| Fail::Text(e.to_string()))?;
    let len = f.metadata().map_err(explain)?.len();
    ctl.total.store(len.max(1), Ordering::Relaxed);
    // by its first bytes, not by its name: ".tgz" files that aren't compressed do exist
    let mut magic = [0u8; 2];
    let gz = f.read_exact(&mut magic).is_ok() && magic == [0x1F, 0x8B];
    f.seek(SeekFrom::Start(0)).map_err(explain)?;
    let r = BufReader::with_capacity(256 << 10, Source { f, pos: ctl.done });
    let mut input = if gz { Input::Gz(Box::new(Pieces(Some(GzDecoder::new(r))))) } else { Input::Plain(r, len) };

    let (mut long_name, mut long_link, mut pax) = (None, None, Pax::default());
    let (mut first, mut unpacked) = (true, false);
    while let Some(h) = input.block().map_err(|e| if first { NOT_TAR.into() } else { explain(e) })? {
        ctl.go_on().map_err(explain)?;
        if h.iter().all(|b| *b == 0) { first = false; break; }
        if !valid(&h) { return Err(if first { NOT_TAR.into() } else { "the archive is damaged.".into() }); }
        first = false;
        let damaged = || Fail::from("the archive is damaged.");
        let kind = h[156];
        let size = number(&h[124..136]).ok_or_else(damaged)?;
        match kind {
            b'L' => { long_name = Some(input.content(size, ctl).map_err(explain)?); continue; }
            b'K' => { long_link = Some(input.content(size, ctl).map_err(explain)?); continue; }
            b'x' | b'X' => { pax = Pax::default(); pax.read(&input.content(size, ctl).map_err(explain)?).ok_or_else(damaged)?; continue; }
            // for all entries that follow; nothing in it matters here
            b'g' | b'V' => { let all = size.checked_add(padding(size)).ok_or_else(damaged)?; input.skip(all, ctl).map_err(explain)?; continue; }
            _ => {}
        }
        let (over, name, link) = (std::mem::take(&mut pax), long_name.take(), long_link.take());
        let name = over.path.or(name.map(|n| text(&n).to_vec())).unwrap_or_else(|| {
            // ("prefix" belongs to POSIX headers only; GNU ones keep dates there)
            let (name, prefix) = (text(&h[..100]), text(&h[345..500]));
            if &h[257..263] == b"ustar\0" && !prefix.is_empty() { [prefix, b"/", name].concat() } else { name.to_vec() }
        });
        let link = over.link.or(link.map(|n| text(&n).to_vec())).unwrap_or_else(|| text(&h[157..257]).to_vec());
        // links, devices and folders have no content, whatever their size says
        let size = if matches!(kind, b'1'..=b'6') { 0 } else { over.size.unwrap_or(size) };
        if size > i64::MAX as u64 - BLOCK as u64 { return Err(damaged()); }
        let what = match kind {
            b'1' => What::Link(link),
            b'5' | b'D' => What::Dir,
            b'2' | b'3' | b'4' | b'6' | b'S' | b'M' => What::Special,
            _ if over.sparse => What::Special,
            _ if name.ends_with(b"/") => What::Dir,
            _ => What::File,
        };
        // a file with holes goes on with more header blocks
        let mut more = kind == b'S' && h[482] != 0;
        while more { more = input.block().map_err(explain)?.ok_or_else(damaged)?[504] != 0; ctl.go_on().map_err(explain)?; }
        let mtime = over.mtime.or(number(&h[136..148])).filter(|t| *t > 0 && *t < 1 << 40).map_or(0, |t| (t + 11_644_473_600) * 10_000_000);
        let file = matches!(what, What::File);
        let head = Head { name, what, size: if file { size } else { 0 }, mtime };
        let mut left = size;
        if want(&head)? {
            unpacked = true;
            let mut part = (&mut input).take(if file { size } else { 0 });
            each(&head, &mut part)?;
            if file { left = part.limit(); }
        }
        input.skip(left + padding(size), ctl).map_err(explain)?;
    }
    if first { return Err(NOT_TAR.into()); }
    // TAR has no checksums, gzip has one: right at the end
    if unpacked && gz {
        let mut buf = vec![0u8; 64 << 10];
        for _ in 0..1024 { ctl.go_on().map_err(explain)?; if input.read(&mut buf).map_err(explain)? == 0 { break; } }
    }
    Ok(())
}

const NOT_TAR: &str = "this isn't a TAR archive (or it is damaged).";
