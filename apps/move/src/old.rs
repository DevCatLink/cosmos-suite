//! The old laptop: looks around, then hands over whatever the new one asks for. It only reads.

use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ring::digest;

use crate::code::Code;
use crate::model::*;
use crate::net;
use crate::proto::{self, *};
use crate::scan::{self, Scan};
use crate::{programs, suite, sys};

pub const SMALL: u64 = 1024 * 1024;
const READERS: usize = 16;
type Small = (std::io::Result<Vec<u8>>, Vec<u8>);

pub fn run(sh: Shared, code: Code, direct: bool, own: Option<std::net::IpAddr>) {
    sys::stay_awake(true);
    let link = code.link();
    // looking around starts at once: it doesn't need the other laptop
    let scan: Arc<Mutex<Option<Arc<Scan>>>> = Arc::default();
    {
        let (sh, scan) = (sh.clone(), scan.clone());
        std::thread::spawn(move || {
            let mut s = scan::scan(&sh);
            s.summary.programs = programs::list();
            *scan.lock().unwrap() = Some(Arc::new(s));
        });
    }
    let scan_id = Instant::now().elapsed().as_nanos() as u64 ^ std::process::id() as u64 ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1;

    let mut guest = None;
    let mut joined_at = Instant::now();
    let mut lost = 0;
    let started = Instant::now();
    loop {
        if sh.with(|s| s.quit) { return; }
        if direct && guest.is_none() && lost % 20 == 0 {
            sh.status("Connecting straight to the new laptop…");
            match net::Guest::join(&link) {
                Ok(g) => { guest = Some(g); joined_at = Instant::now(); }
                Err(e) => sh.with(|s| { if !s.log.contains(&e) { s.log.push(e); } s.status = "No direct link here. Looking on the network both laptops use…".into(); }),
            }
        }
        // give the direct link time before a shared network is good enough
        let found = net::find(&link.tag, own, guest.is_some()).filter(|(_, d)| *d || guest.is_none() || own.is_some() || joined_at.elapsed() > Duration::from_secs(25));
        let Some((sock, is_direct)) = found else {
            lost += 1;
            if started.elapsed() > Duration::from_secs(40) { sh.with(|s| s.hint = !s.connected); }
            if joined_at.elapsed() > Duration::from_secs(12) && lost % 5 == 0 && let Some(g) = &guest { g.connect(); }
            // the usual network has to come back before the laptops can meet there
            if joined_at.elapsed() > Duration::from_secs(60) && guest.is_some() { guest = None; lost = 1; sh.status("The direct link didn't work. Looking on the network both laptops use…"); }
            std::thread::sleep(Duration::from_millis(700));
            continue;
        };
        let hello = Hello { version: env!("CARGO_PKG_VERSION").into(), computer: sys::computer(), model: sys::model(), scan: scan_id };
        match proto::connect(sock, code.secret(), true, &hello) {
            Ok((r, w, peer)) => {
                lost = 0;
                sh.with(|s| { s.connected = true; s.hint = false; s.direct = Some(is_direct); s.peer = peer.computer.clone(); s.status = "Connected".into(); });
                let w: SharedWriter = Arc::new(Mutex::new(w));
                if is_direct { net::watch_link(&w, &sh); }
                let done = serve(&sh, r, w, &scan, peer.scan == scan_id);
                sh.with(|s| s.connected = false);
                if done {
                    drop(guest);
                    sys::stay_awake(false);
                    sh.with(|s| { s.stage = Stage::Done; s.status.clear(); });
                    return;
                }
                sh.status("The connection dropped. Connecting again…");
                joined_at = Instant::now();
                if let Some(g) = &guest { g.connect(); }
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                sh.with(|s| { s.stage = Stage::Failed; s.status = "That code doesn't match the one on the new laptop.".into(); });
                return;
            }
            Err(_) => { lost += 1; std::thread::sleep(Duration::from_millis(500)); }
        }
    }
}

enum Say { Want(Vec<(u32, u64)>), Extras, Finished }

/// One connection. True once the new laptop has everything it wanted.
fn serve(sh: &Shared, mut r: Reader, w: SharedWriter, scan: &Mutex<Option<Arc<Scan>>>, has_scan: bool) -> bool {
    proto::keep_alive(&w);
    let (tx, rx) = sync_channel::<Say>(16);
    std::thread::spawn(move || {
        let mut want = vec![];
        while let Ok((t, b)) = r.next() {
            let say = match t {
                WANT => { want.extend(b.chunks_exact(12).map(|c| (u32::from_be_bytes(c[..4].try_into().unwrap()), u64::from_be_bytes(c[4..].try_into().unwrap())))); continue; }
                WANT_END => Say::Want(std::mem::take(&mut want)),
                GET_EXTRAS => Say::Extras,
                FINISHED => Say::Finished,
                _ => continue,
            };
            if tx.send(say).is_err() { return; }
        }
    });
    let r = (|| -> std::io::Result<bool> {
        let scan = loop {
            if let Some(s) = scan.lock().unwrap().clone() { break s; }
            let (f, b) = sh.with(|s| { s.stage = Stage::Looking; (s.found_files, s.found_bytes) });
            w.lock().unwrap().json(SCANNING, &(f, b))?;
            std::thread::sleep(Duration::from_millis(500));
        };
        if !has_scan {
            for c in scan.found.chunks(4000) { w.lock().unwrap().json(ITEMS, &c.iter().map(|f| &f.item).collect::<Vec<_>>())?; }
        }
        w.lock().unwrap().json(SCAN_DONE, &scan.summary)?;
        sh.with(|s| { s.stage = Stage::Choose; s.status = "Go on with the new laptop".into(); });
        loop {
            match rx.recv() {
                Ok(Say::Want(l)) => {
                    sh.with(|s| { s.stage = Stage::Copying; s.status.clear(); s.total_files = l.len() as u64; s.total_bytes = l.iter().filter_map(|(i, o)| scan.found.get(*i as usize).map(|f| f.item.size.saturating_sub(*o))).sum(); s.done_bytes = 0; s.done_files = 0; s.started = Some(Instant::now()); });
                    send_files(sh, &w, &scan, &l)?;
                    w.lock().unwrap().send(ALL_SENT, &[])?;
                }
                Ok(Say::Extras) => {
                    let x = serde_json::to_vec(&suite::collect(&scan.sealed, scan.summary.suite_root.as_deref()))?;
                    let n = x.chunks(4 << 20).count();
                    for (i, c) in x.chunks(4 << 20).enumerate() { w.lock().unwrap().send2(EXTRAS, &[(i + 1 == n) as u8], c)?; }
                }
                Ok(Say::Finished) => return Ok(true),
                Err(_) => return Ok(false),
            }
        }
    })();
    w.lock().unwrap().close();
    r.unwrap_or(false)
}

/// Shares everything: a file another program has open is still read when that program allows it.
fn open(p: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().read(true).share_mode(7).custom_flags(0x0800_0000 /* sequential */).open(sys::long(p))
}

/// Windows' note that a program or archive came from the internet; it stays with the file.
fn zone(p: &Path) -> Vec<u8> {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "exe" | "msi" | "msix" | "appx" | "bat" | "cmd" | "ps1" | "vbs" | "js" | "jar" | "dll" | "scr" | "lnk" | "url" | "iso" | "img" | "vhdx" | "zip" | "7z" | "rar" | "docm" | "xlsm" | "pptm" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "pdf") { return vec![]; }
    let mut n = sys::long(p).into_os_string();
    n.push(":Zone.Identifier");
    std::fs::read(n).ok().filter(|b| b.len() < 4096).unwrap_or_default()
}

fn send_files(sh: &Shared, w: &SharedWriter, scan: &Arc<Scan>, list: &[(u32, u64)]) -> std::io::Result<()> {
    type Slot = (u32, u64, Option<Receiver<Small>>);
    let (tx, rx) = sync_channel::<Slot>(128);
    // small files are read ahead by a few threads and sent in order; big ones are read while sending
    let (jt, jr) = sync_channel::<(u32, SyncSender<Small>)>(128);
    let jr = Arc::new(Mutex::new(jr));
    // (each file waits for the virus scanner first, so more of them side by side)
    for _ in 0..READERS {
        let (jr, scan) = (jr.clone(), scan.clone());
        std::thread::spawn(move || loop {
            let Ok((id, back)) = ({ let g = jr.lock().unwrap(); g.recv() }) else { return };
            let f = &scan.found[id as usize];
            let read = open(&f.path).and_then(|mut h| { let mut v = Vec::with_capacity(f.item.size as usize + 1); h.read_to_end(&mut v)?; Ok(v) });
            let _ = back.send((read, zone(&f.path)));
        });
    }
    let (l, sc) = (list.to_vec(), scan.clone());
    std::thread::spawn(move || for (id, off) in l {
        let Some(f) = sc.found.get(id as usize) else { continue };
        let slot = if f.item.size <= SMALL && off == 0 {
            let (bt, br) = sync_channel(1);
            if jt.send((id, bt)).is_err() { return; }
            Some(br)
        } else { None };
        if tx.send((id, off, slot)).is_err() { return; }
    });

    let mut buf = vec![0u8; CHUNK];
    while let Ok((id, off, slot)) = rx.recv() {
        if sh.with(|s| s.quit) { return Err(std::io::ErrorKind::Interrupted.into()); }
        let f = &scan.found[id as usize];
        // nothing ready to follow: what has collected goes out now
        let (small, zone) = match slot {
            Some(back) => {
                let v = match back.try_recv() { Ok(v) => Ok(v), Err(_) => { w.lock().unwrap().hold(false)?; back.recv() } };
                let (r, z) = v.unwrap_or_else(|_| (Err(std::io::ErrorKind::Other.into()), vec![]));
                (Some(r), z)
            }
            None => (None, zone(&f.path)),
        };
        w.lock().unwrap().hold(small.is_some())?;
        let head = |size: u64, off: u64| { let mut h = id.to_be_bytes().to_vec(); h.extend(off.to_be_bytes()); h.extend(size.to_be_bytes()); h.extend(&zone); h };
        let fail = |e: std::io::Error| -> std::io::Result<()> { let mut b = id.to_be_bytes().to_vec(); b.extend(e.to_string().as_bytes()); w.lock().unwrap().send(FILE_ERR, &b) };
        sh.with(|s| s.current = f.item.rel.clone());
        if let Some(r) = small {
            match r {
                // it grew meanwhile: the other side keeps small files in memory, so send it as a big one
                Ok(v) if v.len() as u64 <= SMALL => {
                    let mut g = w.lock().unwrap();
                    g.send(FILE, &head(v.len() as u64, 0))?;
                    if !v.is_empty() { g.send(DATA, &v)?; }
                    g.send(FILE_END, digest::digest(&digest::SHA256, &v).as_ref())?;
                    drop(g);
                    sh.with(|s| { s.done_bytes += v.len() as u64; s.done_files += 1; });
                    continue;
                }
                Ok(_) => w.lock().unwrap().hold(false)?,
                Err(e) => { fail(e)?; continue; }
            }
        }
        let mut file = match open(&f.path) { Ok(f) => f, Err(e) => { fail(e)?; continue; } };
        let size = file.metadata().map(|m| m.len()).unwrap_or(f.item.size).max(SMALL + 1);
        let mut h = digest::Context::new(&digest::SHA256);
        // going on after a break: the first part counts for the check, but isn't sent again
        let mut left = off;
        let mut trouble = None;
        while left > 0 {
            let n = buf.len().min(left as usize);
            match file.read(&mut buf[..n]) { Ok(0) => { trouble = Some(std::io::ErrorKind::UnexpectedEof.into()); break; } Ok(n) => { h.update(&buf[..n]); left -= n as u64; } Err(e) => { trouble = Some(e); break; } }
        }
        if let Some(e) = trouble { fail(e)?; continue; }
        w.lock().unwrap().send(FILE, &head(size, off))?;
        let end = loop {
            match file.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => { h.update(&buf[..n]); w.lock().unwrap().send(DATA, &buf[..n])?; sh.with(|s| s.done_bytes += n as u64); }
                Err(e) => break Err(e),
            }
            if sh.with(|s| s.quit) { return Err(std::io::ErrorKind::Interrupted.into()); }
        };
        match end { Ok(()) => { w.lock().unwrap().send(FILE_END, h.finish().as_ref())?; sh.with(|s| s.done_files += 1); } Err(e) => fail(e)? }
    }
    w.lock().unwrap().hold(false)
}
