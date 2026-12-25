//! Keeps the lists and answers questions.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

use super::check::{Acting, Root};
use super::volume::{self, Volume};
use crate::index::{DIR, HIDDEN, Index, ROOT};
use crate::proto::{self, Drive, Found, Request, Status};
use crate::query::{self, Matcher};
use crate::snapshot::{self, Mark};

/// The journal is read this often even without questions, so it never runs over.
const EVERY: Duration = Duration::from_secs(300);
/// The drive is read anew after this time. Another system on the same PC, or a repair of the drive,
/// can change files without a trace in the journal.
const OLD: u64 = 14 * 86_400;
/// Nobody may keep a connection longer than this without sending or taking anything.
const PATIENCE: u32 = 5_000;
const CONNECTIONS: usize = 8;

struct Listed {
    letter: char,
    list: Mutex<Option<(Index, Mark)>>,
    making: AtomicBool,
    /// The last try to read the drive didn't work.
    failed: AtomicBool,
}

pub struct Server {
    drives: Mutex<Vec<Arc<Listed>>>,
    /// Where the lists are kept between two starts; `None` in tests.
    data: Option<PathBuf>,
    #[cfg(feature = "test-source")]
    test: Option<PathBuf>,
    stop: AtomicIsize,
    /// Set when a list was lost, so it is made again at once.
    lost: AtomicIsize,
}

fn lost_event() -> AtomicIsize { AtomicIsize::new(unsafe { CreateEventW(None, false, false, None) }.map_or(0, |h| h.0 as isize)) }

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Server {
    /// `stop`: a manual-reset event that ends `run`.
    pub fn new(data: Option<PathBuf>, stop: HANDLE) -> Arc<Server> {
        Arc::new(Server {
            drives: Mutex::new(Vec::new()), data,
            #[cfg(feature = "test-source")]
            test: None,
            stop: AtomicIsize::new(stop.0 as isize), lost: lost_event(),
        })
    }

    #[cfg(feature = "test-source")]
    pub fn for_test(folder: PathBuf, stop: HANDLE) -> Arc<Server> {
        Arc::new(Server { drives: Mutex::new(Vec::new()), data: None, test: Some(folder), stop: AtomicIsize::new(stop.0 as isize), lost: lost_event() })
    }

    fn stop(&self) -> HANDLE { HANDLE(self.stop.load(Ordering::Relaxed) as _) }
    fn lost(&self) -> HANDLE { HANDLE(self.lost.load(Ordering::Relaxed) as _) }
    fn stopping(&self) -> bool { unsafe { WaitForSingleObject(self.stop(), 0) == WAIT_OBJECT_0 } }

    pub fn run(self: &Arc<Self>) -> windows::core::Result<()> {
        let first = Pipe::create(true)?;
        let me = self.clone();
        let keeper = std::thread::spawn(move || me.keep());
        let mut pipes = vec![first];
        while pipes.len() < CONNECTIONS { pipes.push(Pipe::create(false)?); }
        let servers: Vec<_> = pipes.into_iter().map(|p| { let me = self.clone(); std::thread::spawn(move || me.serve(p)) }).collect();
        for s in servers { let _ = s.join(); }
        let _ = keeper.join();
        for d in lock(&self.drives).clone() { if let Some((x, m)) = &*lock(&d.list) { self.save(d.letter, x, m); } }
        Ok(())
    }

    /// Finds drives that came or went and keeps the lists from falling too far behind.
    fn keep(self: &Arc<Self>) {
        loop {
            #[cfg(feature = "test-source")]
            let letters = match &self.test { Some(f) => f.to_string_lossy().chars().next().into_iter().collect(), None => volume::drives() };
            #[cfg(not(feature = "test-source"))]
            let letters = volume::drives();
            let all = {
                let mut d = lock(&self.drives);
                d.retain(|x| letters.contains(&x.letter));
                for &c in &letters { if !d.iter().any(|x| x.letter == c) { d.push(Arc::new(Listed { letter: c, list: Mutex::new(None), making: AtomicBool::new(false), failed: AtomicBool::new(false) })); } }
                d.clone()
            };
            for d in all {
                if self.stopping() { return; }
                let old = lock(&d.list).as_ref().is_some_and(|(_, m)| m.read_at + OLD < super::now());
                if old || !self.catch_up(&d) { self.make(&d, !old); }
            }
            if unsafe { WaitForMultipleObjects(&[self.stop(), self.lost()], false, EVERY.as_millis() as u32) } == WAIT_OBJECT_0 { return; }
        }
    }

    /// Reads the drive, or the list kept from last time. The old list, if any, answers until then.
    fn make(&self, d: &Listed, kept: bool) {
        if d.making.swap(true, Ordering::AcqRel) { return; }
        let made = self.read(d.letter, kept);
        d.failed.store(made.is_none(), Ordering::Release);
        if let Some((x, m)) = made {
            if !kept || m.read_at + 60 > super::now() { self.save(d.letter, &x, &m); }
            *lock(&d.list) = Some((x, m));
        }
        d.making.store(false, Ordering::Release);
    }

    fn read(&self, letter: char, kept: bool) -> Option<(Index, Mark)> {
        #[cfg(feature = "test-source")]
        if let Some(f) = &self.test { return Some((walk(f), Mark { read_at: super::now(), ..Mark::default() })); }
        let v = Volume::open(letter).ok()?;
        if kept && let Some((mut x, mut m)) = self.load(letter) {
            if v.serial() == Some(m.volume) && m.read_at + OLD > super::now() && v.catch_up(&mut x, &mut m).is_ok() { return Some((x, m)); }
        }
        v.read_all(&|| self.stopping()).ok()
    }

    /// False: there is no list, or it can't be continued.
    fn catch_up(&self, d: &Listed) -> bool {
        let mut list = lock(&d.list);
        let Some((x, m)) = list.as_mut() else { return false };
        #[cfg(feature = "test-source")]
        if let Some(f) = &self.test { *x = walk(f); return true; }
        let ok = Volume::open(d.letter).is_ok_and(|v| v.catch_up(x, m).is_ok());
        if !ok {
            *list = None;
            unsafe { let _ = SetEvent(self.lost()); }
        }
        ok
    }

    fn file(&self, letter: char) -> Option<PathBuf> { self.data.as_ref().map(|d| d.join(format!("{letter}.list"))) }

    fn load(&self, letter: char) -> Option<(Index, Mark)> {
        let f = File::open(self.file(letter)?).ok()?;
        let size = f.metadata().ok()?.len();
        snapshot::read(&mut BufReader::with_capacity(1 << 18, f), size)
    }

    fn save(&self, letter: char, x: &Index, m: &Mark) {
        let Some(to) = self.file(letter) else { return };
        let tmp = to.with_extension("new");
        let done = (|| -> std::io::Result<()> {
            let mut w = BufWriter::with_capacity(1 << 18, File::create(&tmp)?);
            snapshot::write(&mut w, x, m)?;
            w.flush()?;
            std::fs::rename(&tmp, &to)
        })();
        if done.is_err() { let _ = std::fs::remove_file(&tmp); }
    }

    fn serve(self: Arc<Self>, p: Pipe) {
        while !self.stopping() {
            if !p.wait(self.stop()) { continue; }
            if let Some(line) = p.read_line() {
                let answer = self.answer(&line, &p);
                p.write(answer.as_bytes());
            }
            p.hang_up();
        }
    }

    fn answer(&self, line: &[u8], p: &Pipe) -> String {
        let error = |code: &str| format!("{{\"error\":\"{code}\"}}\n");
        let Ok(req) = serde_json::from_slice::<Request>(line) else { return error(proto::BAD_REQUEST) };
        let json = match req {
            Request::Status => {
                let drives = lock(&self.drives).iter().map(|d| {
                    let l = lock(&d.list);
                    let (files, memory) = l.as_ref().map_or((0, 0), |(x, _)| (x.len(), x.memory()));
                    Drive { drive: format!("{}:", d.letter), ready: l.is_some(), failed: d.failed.load(Ordering::Acquire), files, memory }
                }).collect();
                serde_json::to_string(&Status { version: crate::VERSION, drives })
            }
            Request::Warm => {
                for d in lock(&self.drives).clone() { if !d.making.load(Ordering::Acquire) { self.catch_up(&d); } }
                Ok("{}".into())
            }
            Request::Search { q, root, hidden, limit } => match self.search(&q, root.as_deref(), hidden, limit.clamp(1, proto::MAX_HITS), p) {
                Ok(f) => serde_json::to_string(&f),
                Err(code) => return error(code),
            },
        };
        json.map(|j| j + "\n").unwrap_or_else(|_| error(proto::BAD_REQUEST))
    }

    fn search(&self, q: &str, root: Option<&str>, hidden: bool, limit: usize, p: &Pipe) -> Result<Found, &'static str> {
        let m = Matcher::new(q);
        let mut found = Found::default();
        if m.is_empty() { return Ok(found); }
        let mut drives = lock(&self.drives).clone();
        let mut below = "";
        if let Some(r) = root {
            let (letter, rest) = proto::split_root(r).ok_or(proto::NOT_COVERED)?;
            drives.retain(|d| d.letter == letter);
            below = rest;
        }
        if drives.is_empty() { return Err(proto::NOT_COVERED); }
        let (mut dirs, mut ready, mut failed) = (HashMap::new(), false, true);
        for d in drives {
            self.catch_up(&d);
            let list = lock(&d.list);
            let Some((x, _)) = list.as_ref() else { failed &= d.failed.load(Ordering::Acquire); continue };
            ready = true;
            let from = x.find_dir(below).filter(|&f| !x.leads_away(f)).ok_or(proto::NOT_COVERED)?;
            let hits = query::search(x, &m, from, hidden);
            let Ok(mut top) = Root::open(d.letter) else { continue };
            let Ok(them) = Acting::new(p.handle) else { continue };
            // each drive gets the full number; with several, the best of each come first below
            let mut n = 0;
            for rec in hits {
                let e = x.get(rec).expect("found in this list");
                let Some(path) = (if e.parent == ROOT { Some(String::new()) } else { x.path(e.parent) }) else { continue };
                if !top.may_list(&them, e.parent, &path) { continue; }
                if n == limit { found.more = true; break; }
                n += 1;
                let dir = *dirs.entry((d.letter, e.parent)).or_insert_with(|| { found.dirs.push(format!("{}:\\{path}", d.letter)); found.dirs.len() as u32 - 1 });
                found.hits.push((dir, e.name.to_string(), (e.flags & DIR != 0) as u8 | ((e.flags & HIDDEN != 0) as u8) << 1));
            }
        }
        if !ready { return Err(if failed { proto::FAILED } else { proto::BUILDING }); }
        Ok(found)
    }
}

/// A stand-in for a drive: one normal folder, read folder by folder.
#[cfg(feature = "test-source")]
fn walk(folder: &Path) -> Index {
    use std::os::windows::fs::MetadataExt;
    let mut x = Index::new(0);
    let mut next = 20;
    let mut parent = ROOT;
    for part in folder.to_string_lossy()[2..].split('\\').filter(|p| !p.is_empty()) { x.put(next, parent, part, DIR); parent = next; next += 1; }
    let mut todo = vec![(folder.to_path_buf(), parent)];
    while let Some((dir, parent)) = todo.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            let flags = if m.is_dir() { DIR } else { 0 } | if m.file_attributes() & 6 != 0 { HIDDEN } else { 0 };
            x.put(next, parent, &e.file_name().to_string_lossy(), flags);
            if m.is_dir() { todo.push((e.path(), next)); }
            next += 1;
        }
    }
    x
}

struct Pipe { handle: HANDLE, event: HANDLE }
unsafe impl Send for Pipe {}

impl Pipe {
    fn create(first: bool) -> windows::core::Result<Pipe> {
        // Windows itself: everything. People signed in at this PC: read and write, but not open more
        // ends of this pipe (that would be 0x4). Over the network: nobody.
        let sddl = super::wide("D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;0x12019b;;;IU)");
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let name = super::wide(proto::PIPE);
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None)?;
            let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
            let mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
            let handle = CreateNamedPipeW(PCWSTR(name.as_ptr()), mode, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, CONNECTIONS as u32, 1 << 16, 1 << 14, 0, Some(&sa));
            let e = GetLastError();
            LocalFree(Some(HLOCAL(sd.0)));
            if handle.is_invalid() { return Err(e.to_hresult().into()); }
            Ok(Pipe { handle, event: CreateEventW(None, true, false, None)? })
        }
    }

    /// Waits for the end of an overlapped call; the number of bytes, or `None` after cancelling it.
    fn finish(&self, started: windows::core::Result<()>, ov: &OVERLAPPED, or: Option<HANDLE>, wait: u32) -> Option<u32> {
        unsafe {
            if let Err(e) = started {
                if e.code() == ERROR_PIPE_CONNECTED.to_hresult() { return Some(0); }
                if e.code() != ERROR_IO_PENDING.to_hresult() { return None; }
            }
            let handles = [self.event, or.unwrap_or(self.event)];
            let done = WaitForMultipleObjects(&handles[..if or.is_some() { 2 } else { 1 }], false, wait) == WAIT_OBJECT_0;
            if !done { let _ = CancelIoEx(self.handle, Some(ov)); }
            let mut n = 0;
            // also after cancelling: `ov` and the buffer must stay until Windows is through with them
            GetOverlappedResult(self.handle, ov, &mut n, true).is_ok().then_some(n).filter(|_| done)
        }
    }

    fn wait(&self, stop: HANDLE) -> bool {
        let mut ov = OVERLAPPED { hEvent: self.event, ..Default::default() };
        let r = unsafe { ConnectNamedPipe(self.handle, Some(&mut ov)) };
        let ok = self.finish(r, &ov, Some(stop), INFINITE).is_some();
        if !ok && unsafe { WaitForSingleObject(stop, 0) } != WAIT_OBJECT_0 {
            // a client that was gone again before we looked
            self.hang_up();
            std::thread::sleep(Duration::from_millis(20));
        }
        ok
    }

    fn read_line(&self) -> Option<Vec<u8>> {
        let mut line = Vec::new();
        loop {
            let mut buf = [0u8; 4096];
            let mut ov = OVERLAPPED { hEvent: self.event, ..Default::default() };
            let r = unsafe { ReadFile(self.handle, Some(&mut buf), None, Some(&mut ov)) };
            let n = self.finish(r, &ov, None, PATIENCE)? as usize;
            if n == 0 { return None; }
            line.extend_from_slice(&buf[..n]);
            if let Some(end) = line.iter().position(|&b| b == b'\n') { line.truncate(end); return Some(line); }
            if line.len() > proto::MAX_REQUEST { return None; }
        }
    }

    fn write(&self, mut b: &[u8]) {
        while !b.is_empty() {
            let mut ov = OVERLAPPED { hEvent: self.event, ..Default::default() };
            let r = unsafe { WriteFile(self.handle, Some(&b[..b.len().min(1 << 16)]), None, Some(&mut ov)) };
            match self.finish(r, &ov, None, PATIENCE) { Some(n) if n > 0 => b = &b[n as usize..], _ => return }
        }
        // until the other end has read it all; it closes then, or its time is up
        let mut rest = [0u8; 16];
        let mut ov = OVERLAPPED { hEvent: self.event, ..Default::default() };
        let r = unsafe { ReadFile(self.handle, Some(&mut rest), None, Some(&mut ov)) };
        self.finish(r, &ov, None, PATIENCE);
    }

    fn hang_up(&self) { unsafe { let _ = DisconnectNamedPipe(self.handle); } }
}

impl Drop for Pipe { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.handle); let _ = CloseHandle(self.event); } } }

/// Not used in the service itself, but by its tests and `--status`.
pub fn data_in(program: &Path) -> Option<PathBuf> { Some(program.parent()?.join("data")) }
