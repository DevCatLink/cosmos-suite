//! The new laptop: opens the link, shows what the old one has, copies what is ticked, puts the
//! Cosmos apps' sign-ins and entries in place and installs the other programs. Nothing that is
//! already here is replaced or deleted.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::os::windows::fs::FileTimesExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ring::digest;

use crate::code::Code;
use crate::model::*;
use crate::old::SMALL;
use crate::proto::{self, *};
use crate::{net, programs, suite, swap, sys};

/// `rel` below `base`, or None when it could lead anywhere else.
pub fn below(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = base.to_path_buf();
    for part in rel.split('\\') {
        if part.is_empty() || part == "." || part == ".." || part.chars().any(|c| (c as u32) < 32 || r#"<>:"/|?*"#.contains(c)) { return None; }
        p.push(part);
    }
    Some(p)
}

fn hold_dir(old_pc: &str) -> PathBuf {
    let n: String = old_pc.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    sys::folder(Root::Home).join(format!("From {}", if n.trim().is_empty() { "old laptop" } else { n.trim() }))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Do { Copy, Have, Check, KeepOurs, Bad }
#[derive(Clone)]
struct Job { dest: PathBuf, what: Do }

struct Plan { jobs: Vec<Job>, done: Vec<bool>, hold: PathBuf, moves: suite::Moves, local: Vec<(Root, PathBuf)> }

fn ticks(t: SystemTime) -> u64 { t.duration_since(UNIX_EPOCH).map(|d| (d.as_nanos() / 100) as u64 + 116_444_736_000_000_000).unwrap_or(0) }
fn time(t: u64) -> Option<SystemTime> { t.checked_sub(116_444_736_000_000_000).filter(|t| *t > 0).map(|t| UNIX_EPOCH + Duration::from_nanos(t.saturating_mul(100))) }
/// FAT sticks and some tools round to 2 s.
fn same_time(a: u64, b: u64) -> bool { a.abs_diff(b) <= 20_000_000 }

fn make_plan(items: &[Item], sum: &Summary, on: &HashSet<Cat>) -> Plan {
    let home = sys::folder(Root::Home);
    let clouds: Vec<PathBuf> = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().map(|v| sys::env_dir(v)).filter(|p| p.is_absolute()).collect();
    let hold = hold_dir(&sum.computer);
    let mut local = vec![];
    let mut base: HashMap<Root, PathBuf> = HashMap::new();
    for r in [Root::Home, Root::Desktop, Root::Documents, Root::Pictures, Root::Downloads, Root::Videos, Root::Music, Root::Public, Root::Data, Root::Roaming, Root::LocalLow, Root::Drive, Root::Suite] {
        let mut p = sys::folder(r);
        // never pour things into OneDrive that weren't there: it would start uploading all of it
        if clouds.iter().any(|c| sys::inside(&p, c)) { p = home.join(format!("{r:?}")); local.push((r, p.clone())); }
        base.insert(r, p);
    }
    base.insert(Root::Hold, hold.clone());

    // the suite's settings wait in a folder of their own until the apps here are closed (swap.rs)
    let staged = on.contains(&Cat::Suite);
    let settled = sys::data_root().join(swap::MARKER).exists();
    if staged { let _ = std::fs::create_dir_all(swap::arriving()); base.insert(Root::Data, swap::arriving()); }

    let mut moves = vec![];
    if let Some(s) = &sum.suite_root {
        let to = base[&Root::Suite].display().to_string();
        if !s.eq_ignore_ascii_case(&to) { moves.push((s.clone(), to)); }
    }
    let h = home.display().to_string();
    if !sum.home.is_empty() && !sum.home.eq_ignore_ascii_case(&h) { moves.push((sum.home.clone(), h)); }

    let mut taken: HashSet<String> = HashSet::new();
    let mut jobs = Vec::with_capacity(items.len());
    for it in items {
        if !on.contains(&it.cat) { jobs.push(Job { dest: PathBuf::new(), what: Do::KeepOurs }); continue; }
        let Some(dest) = below(&base[&it.root], &it.rel) else { jobs.push(Job { dest: PathBuf::from(&it.rel), what: Do::Bad }); continue };
        let mut job = Job { dest, what: Do::Copy };
        if it.dir { jobs.push(job); continue; }
        let meta = |p: &Path| std::fs::metadata(sys::long(p)).ok();
        let same = |m: &std::fs::Metadata| m.is_file() && m.len() == it.size && same_time(m.modified().map(ticks).unwrap_or(0), it.mtime);
        let free = taken.insert(job.dest.to_string_lossy().to_lowercase());
        if it.root == Root::Data {
            // settings change size when their paths are adapted, but keep their time
            let time = |p: &Path| meta(p).filter(|m| m.is_file()).map(|m| m.modified().map(ticks).unwrap_or(0));
            let here = below(&sys::data_root(), &it.rel).filter(|_| settled || !staged);
            let found = here.and_then(|p| time(&p).map(|t| (p, t)));
            // a key or server entry this laptop made by itself isn't the one the server and the apps know
            let own = it.cat == Cat::Keys && !settled && found.as_ref().is_some_and(|(p, t)| !same_time(*t, it.mtime) && !publishes(p));
            if own && let Some((p, _)) = &found { let mut b = p.clone().into_os_string(); b.push(format!(".before-move-{}", it.mtime % 100_000)); let _ = std::fs::copy(p, b); }
            if let Some((p, t)) = found.filter(|_| !own) && (same_time(t, it.mtime) || t > it.mtime) {
                job = Job { dest: p, what: if same_time(t, it.mtime) { Do::Have } else { Do::KeepOurs } };
            } else if staged && time(&job.dest).is_some_and(|t| same_time(t, it.mtime)) { job.what = Do::Have; }
            if job.what == Do::Have && it.cat == Cat::Keys && it.size <= SMALL { job.what = Do::Check; }
            jobs.push(job);
            continue;
        }
        match meta(&job.dest) {
            None if free => {
                // an update that waited for an app on the old laptop: the app that is here already has its own version
                if it.cat == Cat::Suite && it.rel.to_lowercase().ends_with(".new.exe") {
                    let exe = job.dest.with_file_name(job.dest.file_name().unwrap_or_default().to_string_lossy().to_lowercase().replace(".new.exe", ".exe"));
                    if meta(&exe).is_some() { job.what = Do::KeepOurs; }
                }
            }
            Some(m) if free && same(&m) => job.what = Do::Have,
            Some(_) if it.cat == Cat::Suite => job.what = Do::KeepOurs,
            // the same name with other content: keep both
            _ => {
                let (stem, ext) = (job.dest.file_stem().unwrap_or_default().to_string_lossy().to_string(), job.dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
                let from = hold.file_name().unwrap_or_default().to_string_lossy().replacen("From", "from", 1);
                for n in 1.. {
                    let c = job.dest.with_file_name(if n == 1 { format!("{stem} ({from}){ext}") } else { format!("{stem} ({from}, {n}){ext}") });
                    if !taken.insert(c.to_string_lossy().to_lowercase()) { continue; }
                    match meta(&c) { None => { job.dest = c; break; } Some(m) if same(&m) => { job.dest = c; job.what = Do::Have; break; } _ => {} }
                }
            }
        }
        // a key that is here already is compared with the old laptop's, byte for byte
        if job.what == Do::Have && it.cat == Cat::Keys && it.size <= SMALL { job.what = Do::Check; }
        jobs.push(job);
    }
    let done = jobs.iter().map(|j| !matches!(j.what, Do::Copy | Do::Check)).collect();
    Plan { jobs, done, hold, moves: suite::Moves(moves), local }
}

/// An update.json that already has a server folder: it was moved before, and may have been changed here since.
fn publishes(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("update.json"))
        && std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v.get("folder").and_then(|f| f.as_str()).map(|f| !f.is_empty())).unwrap_or(false)
}

/// The servers this laptop knows, plus those the old one knew: ssh asks nothing and fails on an unknown one.
fn known_servers(desk: &Desk) {
    let main = sys::folder(Root::Home).join(r".ssh\known_hosts");
    for (i, it) in desk.items.iter().enumerate() {
        if it.root != Root::Home || !it.rel.eq_ignore_ascii_case(r".ssh\known_hosts") { continue; }
        let from = desk.target(i);
        if from.as_os_str().is_empty() || from == main { continue; }
        let (Ok(mut have), Ok(more)) = (std::fs::read_to_string(&main), std::fs::read_to_string(&from)) else { continue };
        let missing: Vec<&str> = more.lines().filter(|l| !l.trim().is_empty() && !have.lines().any(|h| h.trim() == l.trim())).collect();
        if missing.is_empty() { continue; }
        if !have.is_empty() && !have.ends_with('\n') { have.push('\n'); }
        for l in &missing { have += l; have.push('\n'); }
        let part = part_of(&main);
        if std::fs::write(&part, have).and_then(|_| std::fs::rename(&part, &main)).is_err() { desk.sh.problem("The old laptop's list of known servers couldn't be added to .ssh\\known_hosts."); }
    }
}

// ---------------------------------------------------------------- writing

fn part_of(p: &Path) -> PathBuf { let mut n = p.as_os_str().to_os_string(); n.push(".gmpart"); PathBuf::from(n) }

fn finish_file(f: std::fs::File, part: &Path, dest: &Path, it: &Item, zone: &[u8]) -> std::io::Result<()> {
    if !zone.is_empty() { let mut z = sys::long(part).into_os_string(); z.push(":Zone.Identifier"); let _ = std::fs::write(z, zone); }
    let mut t = std::fs::FileTimes::new();
    if let Some(m) = time(it.mtime) { t = t.set_modified(m); }
    if let Some(c) = time(it.ctime) { t = t.set_created(c); }
    let _ = f.set_times(t);
    drop(f);
    // (an older settings file of the suite is replaced here; everything else was given a free name)
    std::fs::rename(sys::long(part), sys::long(dest))?;
    if it.attrs != 0 { sys::set_attrs(dest, it.attrs); }
    Ok(())
}

struct Small { id: usize, data: Vec<u8>, zone: Vec<u8> }

/// What the writers need to know, shared by them.
struct Desk { items: Arc<Vec<Item>>, plan: Mutex<Plan>, sum: Summary, keys: Mutex<HashMap<usize, [u8; 32]>>, sh: Shared, full: AtomicBool }

impl Desk {
    fn target(&self, id: usize) -> PathBuf { self.plan.lock().unwrap().jobs[id].dest.clone() }
    fn done(&self, id: usize, n: u64) { self.plan.lock().unwrap().done[id] = true; self.sh.with(|s| { s.done_files += 1; s.done_bytes += n; }); }
    fn trouble(&self, id: usize, e: &std::io::Error) {
        // the disk is full: stop asking instead of failing on every file
        if e.raw_os_error() == Some(112) || e.kind() == std::io::ErrorKind::StorageFull { self.full.store(true, Ordering::Relaxed); }
        self.plan.lock().unwrap().done[id] = true;
        self.sh.with(|s| { s.done_files += 1; });
        self.sh.problem(format!("{}: {e}", self.target(id).display()));
    }
    fn write_small(&self, s: Small) {
        let it = &self.items[s.id];
        let dest = self.target(s.id);
        let n = s.data.len() as u64;
        let data = if it.root == Root::Data { let m = self.plan.lock().unwrap().moves.clone(); suite::adapt(&it.rel, &s.data, &m, &self.sum.computer, &sys::computer()) } else { None };
        // what is checked again later is what was written
        if it.cat == Cat::Keys { self.keys.lock().unwrap().insert(s.id, hash(data.as_ref().unwrap_or(&s.data))); }
        if self.plan.lock().unwrap().jobs[s.id].what == Do::Check { return self.done(s.id, n); }
        let r = (|| {
            if let Some(d) = dest.parent() { std::fs::create_dir_all(sys::long(d))?; }
            let part = part_of(&dest);
            let mut f = std::fs::File::create(sys::long(&part))?;
            f.write_all(data.as_ref().unwrap_or(&s.data))?;
            finish_file(f, &part, &dest, it, &s.zone).inspect_err(|_| { let _ = std::fs::remove_file(sys::long(&part)); })
        })();
        match r { Ok(()) => self.done(s.id, n), Err(e) => self.trouble(s.id, &e) }
    }
}
fn hash(b: &[u8]) -> [u8; 32] { digest::digest(&digest::SHA256, b).as_ref().try_into().unwrap() }

struct Big { id: usize, f: std::fs::File, h: digest::Context, zone: Vec<u8>, from: u64, n: u64 }

// ---------------------------------------------------------------- the move

pub fn run(sh: Shared, code: Code, direct: bool) {
    sys::stay_awake(true);
    sh.with(|s| s.code = code.shown());
    sh.status("Getting ready…");
    let link = code.link();
    let allowed = sys::allow_incoming();
    if !allowed { sh.with(|s| s.log.push("Without that permission Windows may ask once more, or keep the old laptop from connecting.".into())); }
    let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)) {
        Ok(l) => l,
        Err(e) => return sh.with(|s| { s.stage = Stage::Failed; s.status = format!("Another program uses the connection Cosmos Move needs ({e}). Restart this laptop and try again."); }),
    };
    let stop = Arc::new(AtomicBool::new(false));
    net::answer(link.tag.clone(), stop.clone());
    let mut host = None;
    // the fast band first; if the old laptop can't join that, the plain direct link after a while
    let mut fast = true;
    let mut opened = Instant::now();
    let mut met = false;
    if direct {
        match net::Host::open(&link, fast) {
            Ok(h) => host = Some(h),
            Err(e) => sh.with(|s| s.log.push(format!("The direct link couldn't be opened ({e}). Connect both laptops to the same network, or with a network cable."))),
        }
    }
    sh.with(|s| s.direct = Some(host.is_some()));

    let mut items: Arc<Vec<Item>> = Arc::default();
    let mut have_scan = 0u64;
    let mut desk: Option<Arc<Desk>> = None;
    let _ = listener.set_nonblocking(true);
    let mut refused = 0u32;
    loop {
        if sh.with(|s| s.quit) { return; }
        sh.with(|s| if s.stage == Stage::Linking { s.status = "Waiting for the old laptop…".into(); });
        let sock = match listener.accept() {
            Ok((s, _)) => s,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(200));
                if direct && host.as_ref().is_some_and(|h| !h.up()) { host = None; host = net::Host::open(&link, fast).ok().or(host); }
                if !met && fast && opened.elapsed() > Duration::from_secs(180) && host.as_ref().is_some_and(net::Host::is_hotspot) {
                    fast = false;
                    host = None;
                    host = net::Host::open(&link, false).ok().or(host);
                    opened = Instant::now();
                }
                continue;
            }
        };
        let _ = sock.set_nonblocking(false);
        let hello = Hello { version: env!("CARGO_PKG_VERSION").into(), computer: sys::computer(), model: sys::model(), scan: have_scan };
        let (r, w, peer) = match proto::connect(sock, code.secret(), false, &hello) {
            Ok(x) => x,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::PermissionDenied { refused += 1; sh.status("The code typed on the old laptop doesn't match. Try it again there."); std::thread::sleep(Duration::from_secs(refused.min(10) as u64)); }
                continue;
            }
        };
        met = true;
        sh.with(|s| { s.connected = true; s.link = None; s.peer = if peer.model.is_empty() { peer.computer.clone() } else { format!("{} ({})", peer.computer, peer.model) }; });
        // a restarted old laptop numbers its files anew
        if peer.scan != have_scan { items = Arc::default(); desk = None; sh.with(|s| { s.go = false; s.stage = Stage::Looking; }); }
        let mut ses = Session { sh: &sh, w: Arc::new(Mutex::new(w)), rx: reader(r, sh.clone()) };
        proto::keep_alive(&ses.w);
        let r = ses.run(&mut items, &mut have_scan, peer.scan, &mut desk);
        ses.w.lock().unwrap().close();
        sh.with(|s| s.connected = false);
        match r {
            Ok(x) => {
                // the direct link closes before the programs download, in case the Wi-Fi chip can't do both well
                stop.store(true, Ordering::Relaxed);
                drop(host.take());
                drop(listener);
                return finish(&sh, desk.expect("a finished copy has a plan"), x);
            }
            Err(End::Quit) => return,
            Err(End::Full) => return sh.with(|s| { s.stage = Stage::Failed; s.status = "This laptop's drive is full. Free some space, then start Cosmos Move again on both: it goes on where it stopped.".into(); }),
            Err(End::Lost) => sh.status("The connection dropped. It continues by itself as soon as the old laptop is back."),
        }
    }
}

enum End { Lost, Quit, Full }
impl From<std::io::Error> for End { fn from(_: std::io::Error) -> End { End::Lost } }

fn reader(mut r: Reader, sh: Shared) -> std::sync::mpsc::Receiver<(u8, Vec<u8>)> {
    let (tx, rx) = sync_channel(64);
    std::thread::spawn(move || while let Ok((t, b)) = r.next() {
        if t == LINK { if let Ok(l) = serde_json::from_slice(b) { sh.with(|s| s.link = Some(l)); } continue; }
        if t != PING && tx.send((t, b.to_vec())).is_err() { return; }
    });
    rx
}

struct Session<'a> { sh: &'a Shared, w: SharedWriter, rx: std::sync::mpsc::Receiver<(u8, Vec<u8>)> }

impl Session<'_> {
    fn next(&self) -> Result<(u8, Vec<u8>), End> {
        loop {
            match self.rx.recv_timeout(Duration::from_millis(300)) {
                Ok(m) => return Ok(m),
                Err(RecvTimeoutError::Timeout) => if self.sh.with(|s| s.quit) { return Err(End::Quit) },
                Err(_) => return Err(End::Lost),
            }
        }
    }

    fn run(&mut self, items: &mut Arc<Vec<Item>>, have: &mut u64, scan: u64, desk: &mut Option<Arc<Desk>>) -> Result<Extras, End> {
        let sh = self.sh;
        let mut fresh = vec![];
        let sum: Summary = loop {
            let (t, b) = self.next()?;
            match t {
                SCANNING => if let Ok((f, n)) = serde_json::from_slice::<(u64, u64)>(&b) { sh.with(|s| { s.stage = Stage::Looking; s.found_files = f; s.found_bytes = n; s.status = "Looking at what's on the old laptop…".into(); }); },
                ITEMS => fresh.extend(serde_json::from_slice::<Vec<Item>>(&b).map_err(|_| End::Lost)?),
                SCAN_DONE => break serde_json::from_slice(&b).map_err(|_| End::Lost)?,
                _ => {}
            }
        };
        if *have != scan { *items = Arc::new(fresh); *have = scan; }

        if desk.is_none() {
            let mut n: HashMap<Cat, (u64, u64)> = HashMap::new();
            for i in items.iter() { let e = n.entry(i.cat).or_default(); e.0 += !i.dir as u64; e.1 += i.size; }
            // sign-ins travel with the keys, even if there are no key files
            n.entry(Cat::Keys).or_default();
            sh.with(|s| {
                // (switches set before a restart of the old laptop's app stay as they were)
                let was: HashMap<Cat, bool> = s.cats.iter().map(|c| (c.0, c.3)).collect();
                s.cats = Cat::ALL.iter().filter_map(|c| n.get(c).filter(|x| x.0 > 0 || *c == Cat::Keys).map(|(f, b)| (*c, *f, *b, was.get(c).copied().unwrap_or(true)))).collect();
                if s.programs_on.len() != sum.programs.len() { s.programs_on = vec![true; sum.programs.len()]; }
                s.free = sys::free_bytes(&sys::folder(Root::Home));
                s.summary = sum.clone();
                s.stage = Stage::Choose;
                s.status.clear();
            });
            loop {
                if sh.with(|s| s.quit) { return Err(End::Quit); }
                if sh.with(|s| s.go) { break; }
                match self.rx.recv_timeout(Duration::from_millis(150)) { Err(RecvTimeoutError::Disconnected) => return Err(End::Lost), _ => {} }
            }
            let on: HashSet<Cat> = sh.with(|s| { s.stage = Stage::Copying; s.open_apps.clear(); s.status = "Checking what is already here…".into(); s.cats.iter().filter(|c| c.3).map(|c| c.0).collect() });
            let plan = make_plan(items, &sum, &on);
            let mut kept = 0;
            for (j, it) in plan.jobs.iter().zip(items.iter()) {
                if j.what == Do::Bad { sh.problem(format!("Left out, a name this laptop can't use: {}", it.rel)); }
                if j.what == Do::KeepOurs && on.contains(&it.cat) { kept += 1; }
            }
            if kept > 0 { sh.with(|s| { let l = format!("{kept} files of the Cosmos apps were already here and stayed."); if !s.log.contains(&l) { s.log.push(l); } }); }
            for (r, p) in &plan.local { if items.iter().any(|i| i.root == *r) { sh.with(|s| s.log.push(format!("{r:?} belongs to OneDrive on this laptop, so what was only on the old laptop is in {}.", p.display()))); } }
            sh.with(|s| {
                let todo = |f: &dyn Fn(&Item) -> u64| items.iter().zip(&plan.jobs).filter(|(_, j)| matches!(j.what, Do::Copy | Do::Check)).map(|(i, _)| f(i)).sum();
                s.total_files = todo(&|_| 1); s.total_bytes = todo(&|i| i.size);
                s.done_files = 0; s.done_bytes = 0; s.started = Some(Instant::now()); s.start_bytes = 0;
            });
            *desk = Some(Arc::new(Desk { items: items.clone(), plan: Mutex::new(plan), sum, keys: Mutex::default(), sh: sh.clone(), full: AtomicBool::new(false) }));
        }
        let desk = desk.as_ref().unwrap().clone();
        sh.with(|s| { s.stage = Stage::Copying; s.status = "Copying".into(); s.started = Some(Instant::now()); s.start_bytes = s.done_bytes; });
        // empty folders need nothing from the old laptop
        let dirs: Vec<usize> = { let p = desk.plan.lock().unwrap(); (0..desk.items.len()).filter(|i| desk.items[*i].dir && !p.done[*i]).collect() };
        for i in dirs { match std::fs::create_dir_all(sys::long(&desk.target(i))) { Ok(()) => desk.done(i, 0), Err(e) => desk.trouble(i, &e) } }
        // twice: a file whose content didn't match, or that was locked for a moment, gets a second chance
        for round in 0..2 {
            let again = self.copy(&desk, round == 1)?;
            if again == 0 { break; }
        }

        sh.with(|s| { s.stage = Stage::Finishing; s.status = "Putting sign-ins and settings in place…".into(); s.current.clear(); });
        self.w.lock().unwrap().send(GET_EXTRAS, &[])?;
        let mut x = vec![];
        loop {
            let (t, b) = self.next()?;
            if t == EXTRAS && !b.is_empty() { x.extend_from_slice(&b[1..]); if b[0] == 1 { break; } }
        }
        let x = serde_json::from_slice(&x).map_err(|_| End::Lost)?;
        self.w.lock().unwrap().send(FINISHED, &[])?;
        // let it leave before the socket closes
        std::thread::sleep(Duration::from_millis(400));
        Ok(x)
    }

    /// Asks for everything still missing and writes it. Returns how many should be tried once more.
    fn copy(&self, desk: &Arc<Desk>, last: bool) -> Result<usize, End> {
        let list: Vec<(u32, u64)> = {
            let p = desk.plan.lock().unwrap();
            (0..p.jobs.len()).filter(|i| !p.done[*i]).map(|i| {
                let have = if desk.items[i].size > SMALL { std::fs::metadata(sys::long(&part_of(&p.jobs[i].dest))).map(|m| m.len()).unwrap_or(0) } else { 0 };
                (i as u32, if have <= desk.items[i].size { have } else { 0 })
            }).collect()
        };
        if list.is_empty() { return Ok(0); }
        {
            let mut w = self.w.lock().unwrap();
            for c in list.chunks(20_000) { let b: Vec<u8> = c.iter().flat_map(|(i, o)| i.to_be_bytes().into_iter().chain(o.to_be_bytes())).collect(); w.send(WANT, &b)?; }
            w.send(WANT_END, &[])?;
        }
        let (tx, rx) = sync_channel::<Small>(128);
        let rx = Arc::new(Mutex::new(rx));
        let pool: Vec<_> = (0..12).map(|_| { let (rx, d) = (rx.clone(), desk.clone()); std::thread::spawn(move || loop { let Ok(s) = ({ let g = rx.lock().unwrap(); g.recv() }) else { return }; d.write_small(s); }) }).collect();
        let r = self.receive(desk, &tx, last);
        drop(tx);
        for t in pool { let _ = t.join(); }
        if desk.full.load(Ordering::Relaxed) { return Err(End::Full); }
        r
    }

    fn receive(&self, desk: &Arc<Desk>, small: &SyncSender<Small>, last: bool) -> Result<usize, End> {
        let sh = self.sh;
        let mut again = 0;
        let mut mem: Option<Small> = None;
        let mut big: Option<Big> = None;
        loop {
            if desk.full.load(Ordering::Relaxed) { return Err(End::Full); }
            let (t, b) = self.next()?;
            match t {
                FILE if b.len() >= 20 => {
                    (mem, big) = (None, None);
                    let id = u32::from_be_bytes(b[..4].try_into().unwrap()) as usize;
                    let (off, size) = (u64::from_be_bytes(b[4..12].try_into().unwrap()), u64::from_be_bytes(b[12..20].try_into().unwrap()));
                    let zone = b[20..].to_vec();
                    if desk.plan.lock().unwrap().done.get(id) != Some(&false) { continue; }
                    sh.with(|s| s.current = desk.items[id].rel.clone());
                    if size <= SMALL && off == 0 { mem = Some(Small { id, data: Vec::with_capacity(size as usize), zone }); continue; }
                    match start_big(&desk.target(id), id, off, zone) { Ok(f) => { sh.with(|s| s.done_bytes += off); big = Some(f); } Err(e) => desk.trouble(id, &e) }
                }
                DATA => {
                    if let Some(m) = &mut mem { if m.data.len() + b.len() <= 2 * SMALL as usize { m.data.extend_from_slice(&b); } }
                    if let Some(g) = &mut big {
                        g.h.update(&b);
                        g.n += b.len() as u64;
                        let r = g.f.write_all(&b);
                        sh.with(|s| s.done_bytes += b.len() as u64);
                        if let Err(e) = r { let g = big.take().unwrap(); sh.with(|s| s.done_bytes -= g.n + g.from); desk.trouble(g.id, &e); }
                    }
                }
                FILE_END => {
                    if let Some(m) = mem.take() {
                        if hash(&m.data)[..] == b[..] { let _ = small.send(m); } else if last { desk.trouble(m.id, &std::io::Error::other("it arrived damaged")); } else { again += 1; }
                    }
                    if let Some(g) = big.take() {
                        let (dest, it) = (desk.target(g.id), &desk.items[g.id]);
                        let part = part_of(&dest);
                        let d = g.h.finish();
                        if d.as_ref() != &b[..] {
                            // an unfinished piece of an older version of the file: start it over
                            drop(g.f);
                            let _ = std::fs::remove_file(sys::long(&part));
                            sh.with(|s| s.done_bytes -= g.n + g.from);
                            if last { desk.trouble(g.id, &std::io::Error::other("it changed while it was copied")); } else { again += 1; }
                            continue;
                        }
                        if it.cat == Cat::Keys { desk.keys.lock().unwrap().insert(g.id, d.as_ref().try_into().unwrap()); }
                        match finish_file(g.f, &part, &dest, it, &g.zone).and_then(|_| if it.root == Root::Data { adapt_big(desk, it, &dest) } else { Ok(()) }) { Ok(()) => desk.done(g.id, 0), Err(e) => desk.trouble(g.id, &e) }
                    }
                }
                FILE_ERR if b.len() >= 4 => {
                    if let Some(g) = big.take() { sh.with(|s| s.done_bytes -= g.n + g.from); }
                    mem = None;
                    let id = u32::from_be_bytes(b[..4].try_into().unwrap()) as usize;
                    if id >= desk.items.len() { continue; }
                    if last { desk.trouble(id, &std::io::Error::other(format!("the old laptop couldn't read it ({})", String::from_utf8_lossy(&b[4..])))); } else { again += 1; }
                }
                ALL_SENT => return Ok(again),
                _ => {}
            }
        }
    }
}

fn start_big(dest: &Path, id: usize, off: u64, zone: Vec<u8>) -> std::io::Result<Big> {
    if let Some(d) = dest.parent() { std::fs::create_dir_all(sys::long(d))?; }
    let part = sys::long(&part_of(dest));
    let mut h = digest::Context::new(&digest::SHA256);
    let mut f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(off == 0).open(part)?;
    if off > 0 {
        f.set_len(off)?;
        let mut buf = vec![0u8; CHUNK];
        loop { let n = f.read(&mut buf)?; if n == 0 { break; } h.update(&buf[..n]); }
        f.seek(SeekFrom::Start(off))?;
    }
    Ok(Big { id, f, h, zone, from: off, n: 0 })
}

/// Long lists of the suite (the photo index) hold full paths too.
fn adapt_big(desk: &Desk, it: &Item, dest: &Path) -> std::io::Result<()> {
    if it.size > 512 << 20 || !it.rel.to_lowercase().ends_with(".json") && !it.rel.to_lowercase().ends_with(".jsonl") { return Ok(()); }
    let moves = desk.plan.lock().unwrap().moves.clone();
    if moves.none() { return Ok(()); }
    let Some(b) = suite::adapt(&it.rel, &std::fs::read(sys::long(dest))?, &moves, &desk.sum.computer, &sys::computer()) else { return Ok(()) };
    let part = part_of(dest);
    let mut f = std::fs::File::create(sys::long(&part))?;
    f.write_all(&b)?;
    finish_file(f, &part, dest, it, &[])
}

fn finish(sh: &Shared, desk: Arc<Desk>, x: Extras) {
    let on: HashSet<Cat> = sh.with(|s| s.cats.iter().filter(|c| c.3).map(|c| c.0).collect());
    let (hold, moves) = { let p = desk.plan.lock().unwrap(); (p.hold.clone(), p.moves.clone()) };
    let mut problems = vec![];
    let root = sys::folder(Root::Suite);
    let Some(closed) = swap::settle(sh, &desk.sum.computer, on.contains(&Cat::Suite)) else { return };
    for j in &mut desk.plan.lock().unwrap().jobs { if let Ok(r) = j.dest.strip_prefix(swap::arriving()) { j.dest = sys::data_root().join(r); } }
    let mut log = suite::apply(&x, &moves, &hold, on.contains(&Cat::Keys), on.contains(&Cat::Suite), &mut problems);
    if on.contains(&Cat::Suite) { swap::keep_sign_ins(&x.sealed.iter().map(|s| s.0.to_lowercase()).collect()); }
    if on.contains(&Cat::Keys) { known_servers(&desk); }
    // the keys are read back from the disk, including those that were here already
    let mut good = 0;
    for (id, h) in desk.keys.lock().unwrap().iter() {
        let p = desk.target(*id);
        if std::fs::read(sys::long(&p)).is_ok_and(|b| hash(&b) == *h) { good += 1 } else { problems.push(format!("{} didn't arrive intact. Keep the old laptop and run Cosmos Move again.", p.display())); }
    }
    if on.contains(&Cat::Keys) {
        for (name, root, has) in [("Signing key of the phone apps", None, r"galaxy studio key\"), ("Signing key of the updates", Some(Root::Data), r"publish\signing.key"), ("Key for your server", Some(Root::Home), r".ssh\"), ("Server entry of Cosmos Update", Some(Root::Data), "update.json")] {
            let keys = desk.keys.lock().unwrap();
            let mine: Vec<_> = desk.items.iter().enumerate().filter(|(_, i)| i.cat == Cat::Keys && root.is_none_or(|r| r == i.root) && i.rel.to_lowercase().contains(has)).collect();
            let ok = mine.iter().all(|(id, _)| keys.get(id).is_some_and(|h| std::fs::read(sys::long(&desk.target(*id))).is_ok_and(|b| hash(&b) == *h)));
            if mine.is_empty() && name.starts_with("Server entry") { log.push(format!("{name}: not found on the old laptop. Uploading from here needs them typed in once.")); }
            else if mine.is_empty() { problems.push(format!("{name}: not found on the old laptop. Keep the old laptop until it turns up.")); }
            else if ok { log.push(format!("{name}: here, and identical to the old laptop's ({}).", desk.target(mine[0].0).parent().unwrap_or(Path::new("")).display())); }
            else { problems.push(format!("{name}: didn't arrive complete. Keep the old laptop and run Cosmos Move again.")); }
        }
    }
    sh.with(|s| { s.keys_checked = good; s.log.extend(log); s.problems.extend(problems); });
    if on.contains(&Cat::Suite) && let Some(up) = below(&root, r"GalaxyUpdate\GalaxyUpdate.exe").filter(|p| p.is_file()) {
        // its background part writes the Start menu entries for this laptop
        let _ = std::process::Command::new(&up).arg("--tray").current_dir(up.parent().unwrap()).spawn();
    }
    swap::reopen(&closed);
    write_report(sh, &hold);
    let list: Vec<Program> = sh.with(|s| s.summary.programs.iter().zip(&s.programs_on).filter(|(_, on)| **on).map(|(p, _)| p.clone()).collect());
    if !list.is_empty() { sh.with(|s| s.stage = Stage::Programs); programs::install(&list, sh); }
    write_report(sh, &hold);
    sys::stay_awake(false);
    sh.with(|s| { s.stage = Stage::Done; s.status.clear(); });
}

fn write_report(sh: &Shared, hold: &Path) {
    let t = sh.with(|s| {
        let mut t = format!("\u{feff}Cosmos Move: from {} to {}\r\n\r\n{} files, {} copied. {} keys checked twice.\r\n", s.peer, sys::computer(), s.done_files, bytes(s.done_bytes), s.keys_checked);
        if s.summary.onedrive_files > 0 { t += &format!("{} files ({}) are in OneDrive already and come back when you sign in to OneDrive here.\r\n", s.summary.onedrive_files, bytes(s.summary.onedrive_bytes)); }
        for (h, l) in [("What was done", &s.log), ("Good to know", &s.summary.notes), ("Didn't work", &s.problems)] { if !l.is_empty() { t += &format!("\r\n{h}\r\n"); for x in l { t += &format!("- {x}\r\n"); } } }
        t
    });
    let p = hold.join("Move report.txt");
    if std::fs::create_dir_all(hold).is_ok() && std::fs::write(&p, t).is_ok() { sh.with(|s| s.report = Some(p)); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nothing_leaves_its_folder() {
        let b = Path::new(r"C:\Users\x");
        assert_eq!(below(b, r"a\b.txt").unwrap(), Path::new(r"C:\Users\x\a\b.txt"));
        for bad in ["", r"..\x", r"a\..\..\x", r"C:\x", r"\x", "a/b", r"a\\b", "x:stream"] { assert!(below(b, bad).is_none(), "{bad}"); }
    }
    #[test]
    fn times_go_there_and_back() { let t = 134_000_000_000_000_000; assert_eq!(ticks(time(t).unwrap()), t); }
}
