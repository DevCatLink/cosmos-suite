//! The process list. Each tick is one NtQuerySystemInformation call parsed into rows with deltas
//! against the previous tick (CPU %, I/O bytes/s, hard faults/s). Per-process handles are opened
//! once when a process first appears and cached until it exits; they are used for the image path,
//! IsProcessCritical and (spread over 5 ticks) the efficiency-mode state. Exe descriptions come from
//! the version resource, read a few per tick on this same background thread and cached by path.
//!
//! Grouping (Task Manager's Apps / Background / Windows processes): a process that owns a visible
//! window is an app; its helper children (same exe, same install folder, console hosts, WebView2)
//! are listed under it. Everything else in the user's session is a background process; session 0,
//! anything under C:\Windows and Essential processes are Windows processes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::*;
use windows::core::PWSTR;

use galaxy_procinfo::Group;

use super::nt::ProcBuf;
use super::pdh::GpuValues;
use super::wins::{self, AppWindow};
use crate::ring::Ring;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Kind { App, Background, Windows }

impl Kind {
    pub fn name(self) -> &'static str { match self { Kind::App => "Apps", Kind::Background => "Background processes", Kind::Windows => "Windows processes" } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Power { VeryLow, Low, Moderate, High, VeryHigh }

impl Power {
    pub fn name(self) -> &'static str {
        match self { Power::VeryLow => "Very low", Power::Low => "Low", Power::Moderate => "Moderate", Power::High => "High", Power::VeryHigh => "Very high" }
    }
    /// Rough power model of a small laptop chip: whole CPU busy ≈ 4.5 W, GPU or AI chip busy ≈ 2 W, storage
    /// ≈ 30 mW per MB/s. Good enough to rank processes and give them a level on any PC. The number
    /// itself is right for no particular chip, so it's never shown.
    pub fn estimate_mw(cpu_pct: f32, gpu_pct: f32, io_bps: f32) -> f32 {
        cpu_pct / 100.0 * 4500.0 + gpu_pct / 100.0 * 2000.0 + io_bps / 1048576.0 * 30.0
    }
    pub fn level(mw: f32) -> Power {
        if mw < 25.0 { Power::VeryLow } else if mw < 120.0 { Power::Low } else if mw < 450.0 { Power::Moderate } else if mw < 1400.0 { Power::High } else { Power::VeryHigh }
    }
}

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// Creation time (FILETIME ticks): pid + create identifies a process even after pid reuse.
    pub create: i64,
    pub session: u32,
    pub name: Arc<str>,
    pub path: Option<Arc<str>>,
    /// FileDescription of the exe (e.g. "Microsoft Edge").
    pub desc: Option<Arc<str>>,
    pub window: Option<Arc<AppWindow>>,
    /// % of the whole CPU (all 8 cores = 100 %).
    pub cpu: f32,
    /// CPU time used since it started (100 ns units).
    pub cpu_time: u64,
    pub private_ws: u64,
    pub commit: u64,
    /// Read + write bytes/s (file, disk and device I/O).
    pub io: f32,
    pub hard_faults: f32,
    pub gpu: f32,
    /// AI chip %.
    pub npu: f32,
    pub conns: u16,
    pub power_mw: f32,
    pub threads: u32,
    pub handles: u32,
    pub base_priority: i32,
    /// EcoQoS + idle priority (Windows' efficiency mode), or EcoQoS the app chose itself.
    pub eco: bool,
    pub critical: bool,
    pub group: Group,
    pub what: &'static str,
    pub kind: Kind,
    /// pid of the app this process belongs to (its own pid when it is a root).
    pub root: u32,
    pub galaxy: bool,
    /// Averages over the last 60 s.
    pub avg_cpu: f32,
    pub avg_io: f32,
    pub avg_gpu: f32,
}

impl Proc {
    /// Display name: description, else window title, else exe name.
    pub fn label(&self) -> &str {
        if let Some(d) = &self.desc && !d.is_empty() { return d; }
        self.name.trim_end_matches(".exe")
    }
}

/// An app (or a lone process) with its member processes, totals summed.
#[derive(Clone, Debug)]
pub struct Group2 {
    pub root: usize,
    pub members: Vec<usize>,
    pub kind: Kind,
    pub cpu: f32,
    pub ram: u64,
    pub io: f32,
    pub gpu: f32,
    /// AI chip %.
    pub npu: f32,
    pub conns: u32,
    pub power_mw: f32,
    pub eco: bool,
}

struct Cached {
    create: i64,
    handle: Option<HANDLE>,
    name: Arc<str>,
    path: Option<Arc<str>>,
    desc_done: bool,
    critical: bool,
    eco: bool,
    prev_cpu: u64,
    prev_io: u64,
    prev_faults: u32,
    hist_cpu: Ring,
    hist_io: Ring,
    hist_gpu: Ring,
}

impl Drop for Cached { fn drop(&mut self) { if let Some(h) = self.handle { unsafe { let _ = CloseHandle(h); } } } }

pub struct Sampler {
    buf: ProcBuf,
    cache: HashMap<u32, Cached>,
    descs: HashMap<Arc<str>, Option<Arc<str>>>,
    windows: HashMap<u32, Arc<AppWindow>>,
    at: Option<std::time::Instant>,
    tick: u64,
    /// The process handles were closed while nobody looks (see `rest`).
    resting: bool,
    cores: f32,
    windir: String,
}

fn open(pid: u32) -> Option<HANDLE> {
    unsafe {
        OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .or_else(|_| OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)).ok()
    }
}

pub fn image_path(h: HANDLE) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n) }.ok()?;
    Some(String::from_utf16_lossy(&buf[..n as usize]))
}

/// Is the process in EcoQoS (execution-speed throttling on)?
pub fn eco_state(h: HANDLE) -> Option<bool> {
    let mut s = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    unsafe { GetProcessInformation(h, ProcessPowerThrottling, &mut s as *mut _ as _, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32) }.ok()?;
    Some(s.ControlMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0 && s.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0)
}

/// FileDescription from the exe's version resource.
pub fn file_description(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::*;
    let p = windows::core::HSTRING::from(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(&p, None);
        if n == 0 { return None; }
        let mut buf = vec![0u8; n as usize];
        GetFileVersionInfoW(&p, None, n, buf.as_mut_ptr() as _).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let mut lang = (0x0409u16, 0x04B0u16);
        if VerQueryValueW(buf.as_ptr() as _, windows::core::w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
            let t = std::slice::from_raw_parts(ptr as *const u16, 2);
            lang = (t[0], t[1]);
        }
        let key = windows::core::HSTRING::from(format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang.0, lang.1));
        if !VerQueryValueW(buf.as_ptr() as _, &key, &mut ptr, &mut len).as_bool() || len == 0 { return None; }
        let s = std::slice::from_raw_parts(ptr as *const u16, len as usize);
        let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        let d = String::from_utf16_lossy(&s[..n]).trim().to_string();
        (!d.is_empty()).then_some(d)
    }
}

/// Parent processes that launch unrelated apps: never group a child under these.
const LAUNCHERS: &[&str] = &["explorer.exe", "svchost.exe", "services.exe", "sihost.exe", "userinit.exe", "winlogon.exe",
    "applicationframehost.exe", "runtimebroker.exe", "galaxytaskbar.exe", "galaxydesktop.exe", "cmd.exe", "powershell.exe",
    "pwsh.exe", "windowsterminal.exe", "taskhostw.exe", "galaxytasks.exe", "dllhost.exe", "wininit.exe"];
/// Helpers that belong to whatever started them.
const HELPERS: &[&str] = &["conhost.exe", "openconsole.exe", "msedgewebview2.exe", "crashpad_handler.exe", "werfault.exe"];

impl Sampler {
    pub fn new() -> Self {
        Sampler {
            buf: ProcBuf::default(), cache: HashMap::new(), descs: HashMap::new(), windows: HashMap::new(), at: None, tick: 0, resting: false,
            cores: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f32,
            windir: std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase(),
        }
    }

    /// Nobody is looking: let go of every process. A process we hold open can't disappear completely
    /// after it ended, and the window may stay minimised for days.
    pub fn rest(&mut self) {
        self.resting = true;
        for c in self.cache.values_mut() { if let Some(h) = c.handle.take() { unsafe { let _ = CloseHandle(h); } } }
    }

    /// One tick. Returns the rows and the time the timed core (kernel call + deltas) took in ms;
    /// `gpu` = graphics and AI chip % per pid from PDH (may be empty), `conns` = pid → TCP connections.
    pub fn sample(&mut self, gpu: &GpuValues, conns: &HashMap<u32, u16>) -> (Vec<Proc>, f32) {
        let t0 = std::time::Instant::now();
        let dt = self.at.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
        self.at = Some(t0);
        self.tick += 1;
        let mut rows: Vec<Proc> = Vec::with_capacity(self.cache.len() + 16);
        let mut fresh: Vec<u32> = vec![];
        let cores = self.cores;
        let cache = &mut self.cache;
        let ok = self.buf.snapshot(|r, name| {
            if r.pid == 0 { return; } // the Idle pseudo-process
            if cache.get(&r.pid).is_none_or(|c| c.create != r.create) {
                fresh.push(r.pid);
                let name: Arc<str> = if name.is_empty() { "System".into() } else { String::from_utf16_lossy(name).into() };
                cache.insert(r.pid, Cached { create: r.create, handle: None, name, path: None, desc_done: false, critical: r.pid <= 4, eco: false,
                    prev_cpu: r.cpu_time, prev_io: r.io_read + r.io_write, prev_faults: r.hard_faults,
                    hist_cpu: Ring::default(), hist_io: Ring::default(), hist_gpu: Ring::default() });
            }
            let c = cache.get_mut(&r.pid).unwrap();
            let (cpu, io, faults) = if dt > 0.0 {
                ((r.cpu_time.saturating_sub(c.prev_cpu)) as f32 / 1e7 / dt / cores * 100.0,
                 (r.io_read + r.io_write).saturating_sub(c.prev_io) as f32 / dt,
                 r.hard_faults.saturating_sub(c.prev_faults) as f32 / dt)
            } else { (0.0, 0.0, 0.0) };
            c.prev_cpu = r.cpu_time;
            c.prev_io = r.io_read + r.io_write;
            c.prev_faults = r.hard_faults;
            let cpu = cpu.min(100.0);
            let g = gpu.by_pid.get(&r.pid).copied().unwrap_or(0.0);
            let npu = gpu.npu_by_pid.get(&r.pid).copied().unwrap_or(0.0);
            c.hist_cpu.push(cpu);
            c.hist_io.push(io);
            c.hist_gpu.push(g);
            rows.push(Proc {
                pid: r.pid, ppid: r.ppid, create: r.create, session: r.session, name: c.name.clone(), path: c.path.clone(), desc: None, window: None,
                cpu, cpu_time: r.cpu_time, private_ws: r.private_ws, commit: r.commit, io, hard_faults: faults, gpu: g, npu, conns: conns.get(&r.pid).copied().unwrap_or(0),
                power_mw: Power::estimate_mw(cpu, g.max(npu), io), threads: r.threads, handles: r.handles, base_priority: r.base_priority,
                eco: c.eco, critical: c.critical, group: Group::Optional, what: "", kind: Kind::Background, root: r.pid,
                galaxy: false, avg_cpu: c.hist_cpu.avg(), avg_io: c.hist_io.avg(), avg_gpu: c.hist_gpu.avg(),
            });
        });
        let core_ms = t0.elapsed().as_secs_f32() * 1000.0;
        if !ok { return (rows, core_ms); }
        // forget exited processes (closes their handles)
        let alive: HashSet<u32> = rows.iter().map(|p| p.pid).collect();
        self.cache.retain(|pid, _| alive.contains(pid));
        self.enrich(&mut rows, &fresh);
        self.classify(&mut rows);
        (rows, core_ms)
    }

    /// Handles, paths, criticality for new processes; efficiency state (1/5 per tick); descriptions (a few per tick).
    fn enrich(&mut self, rows: &mut [Proc], fresh: &[u32]) {
        for pid in fresh {
            let Some(c) = self.cache.get_mut(pid) else { continue };
            c.handle = open(*pid);
            if let Some(h) = c.handle {
                c.path = image_path(h).map(Into::into);
                let mut crit = windows::core::BOOL(0);
                if unsafe { IsProcessCritical(h, &mut crit) }.is_ok() && crit.as_bool() { c.critical = true; }
                c.eco = eco_state(h).unwrap_or(false);
            }
        }
        if std::mem::take(&mut self.resting) {
            for (pid, c) in &mut self.cache { if c.handle.is_none() { c.handle = open(*pid); } }
        }
        let slot = self.tick % 5;
        let mut budget = 12;
        for p in rows.iter_mut() {
            let Some(c) = self.cache.get_mut(&p.pid) else { continue };
            if p.pid as u64 % 5 == slot && let Some(h) = c.handle { c.eco = eco_state(h).unwrap_or(false); }
            if !c.desc_done && budget > 0 {
                if let Some(path) = &c.path
                    && !self.descs.contains_key(path) {
                        budget -= 1;
                        self.descs.insert(path.clone(), file_description(path).map(Into::into));
                    }
                c.desc_done = c.path.is_none() || self.descs.contains_key(c.path.as_ref().unwrap());
            }
            p.path = c.path.clone();
            p.eco = c.eco;
            p.critical = c.critical;
            p.desc = p.path.as_ref().and_then(|x| self.descs.get(x).cloned().flatten());
        }
        if self.tick % 2 == 1 || self.windows.is_empty() {
            self.windows = wins::app_windows().into_iter().map(|(k, v)| (k, Arc::new(v))).collect();
        }
        for p in rows.iter_mut() { p.window = self.windows.get(&p.pid).cloned(); }
    }

    fn classify(&self, rows: &mut [Proc]) {
        let index: HashMap<u32, usize> = rows.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
        let own_session = rows.iter().find(|p| p.pid == std::process::id()).map(|p| p.session).unwrap_or(1);
        for p in rows.iter_mut() {
            let (group, what) = galaxy_procinfo::describe(&p.name);
            p.group = if p.critical { Group::Essential } else { group };
            p.what = what;
            let lname = p.name.to_ascii_lowercase();
            p.galaxy = lname.starts_with("galaxy") && lname.ends_with(".exe");
            let in_windir = p.path.as_ref().is_some_and(|x| x.to_lowercase().starts_with(&self.windir));
            p.kind = if p.window.is_some() && p.session == own_session { Kind::App }
                else if p.session == 0 || p.session != own_session || in_windir || p.group == Group::Essential || p.pid <= 4 { Kind::Windows }
                else { Kind::Background };
        }
        // attach helpers to their app: walk up the parent chain while the step is a "helper" step
        for i in 0..rows.len() {
            if rows[i].kind == Kind::App { continue; }
            let mut cur = i;
            let mut root = None;
            for _ in 0..8 {
                let Some(&pi) = index.get(&rows[cur].ppid) else { break };
                let (child, parent) = (&rows[cur], &rows[pi]);
                if parent.create > child.create || !self.joinable(child, parent) { break; }
                if parent.kind == Kind::App { root = Some(pi); break; }
                cur = pi;
            }
            if let Some(r) = root { rows[i].root = rows[r].pid; }
        }
    }

    fn joinable(&self, child: &Proc, parent: &Proc) -> bool {
        let pn = parent.name.to_ascii_lowercase();
        if LAUNCHERS.contains(&pn.as_str()) { return false; }
        let cn = child.name.to_ascii_lowercase();
        if cn == pn || HELPERS.contains(&cn.as_str()) { return true; }
        let dir = |p: &Proc| p.path.as_ref().and_then(|x| x.rsplit_once('\\').map(|d| d.0.to_lowercase()));
        match (dir(child), dir(parent)) {
            (Some(a), Some(b)) => !b.starts_with(&self.windir) && (a == b || a.starts_with(&format!("{b}\\"))),
            _ => false,
        }
    }
}

/// Group rows into apps / lone processes with summed totals.
pub fn groups(rows: &[Proc]) -> Vec<Group2> {
    let index: HashMap<u32, usize> = rows.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, p) in rows.iter().enumerate() {
        let r = index.get(&p.root).copied().unwrap_or(i);
        by_root.entry(r).or_default().push(i);
    }
    by_root.into_iter().map(|(root, mut members)| {
        members.sort_by_key(|&i| (i != root, rows[i].pid));
        let mut g = Group2 { root, kind: rows[root].kind, members, cpu: 0.0, ram: 0, io: 0.0, gpu: 0.0, npu: 0.0, conns: 0, power_mw: 0.0, eco: rows[root].eco };
        for &i in &g.members {
            let p = &rows[i];
            g.cpu += p.cpu; g.ram += p.private_ws; g.io += p.io; g.gpu = g.gpu.max(p.gpu); g.npu = g.npu.max(p.npu); g.conns += p.conns as u32; g.power_mw += p.power_mw;
        }
        g
    }).collect()
}
