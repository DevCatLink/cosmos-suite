//! Process snapshot (Toolhelp + per-process memory and CPU time) and "End task".

use std::collections::HashMap;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    /// Working set (RAM in use), bytes.
    pub ram: u64,
    /// % of the whole CPU (8 cores = 100 %).
    pub cpu: f32,
    pub session: u32,
    pub critical: bool,
}

/// Keeps the previous CPU times so each snapshot can report CPU % since the last one.
#[derive(Default)]
pub struct Sampler { prev: HashMap<u32, u64>, at: Option<std::time::Instant> }

fn ft(f: FILETIME) -> u64 { (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64 }

impl Sampler {
    pub fn snapshot(&mut self) -> Vec<Proc> {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f32;
        let dt = self.at.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
        self.at = Some(std::time::Instant::now());
        let mut next = HashMap::new();
        let mut out = vec![];
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&e.szExeFile[..n]);
                let pid = e.th32ProcessID;
                let mut p = Proc { pid, name, ram: 0, cpu: 0.0, session: 0, critical: pid <= 4, };
                let _ = ProcessIdToSessionId(pid, &mut p.session);
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
                    if GetProcessMemoryInfo(h, &mut m as *mut _ as *mut PROCESS_MEMORY_COUNTERS, std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32).is_ok() {
                        p.ram = m.WorkingSetSize as u64;
                    }
                    let (mut c, mut x, mut k, mut u) = Default::default();
                    if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() {
                        let t = ft(k) + ft(u);
                        if let (Some(&old), true) = (self.prev.get(&pid), dt > 0.0) {
                            p.cpu = ((t.saturating_sub(old)) as f32 / 1e7 / dt / cores * 100.0).min(100.0);
                        }
                        next.insert(pid, t);
                    }
                    let mut crit = windows::core::BOOL(0);
                    if IsProcessCritical(h, &mut crit).is_ok() && crit.as_bool() { p.critical = true; }
                    let _ = CloseHandle(h);
                }
                out.push(p);
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        self.prev = next;
        out
    }
}

/// End a process (like Task Manager's End task). The caller has already checked `can_end` and asked.
pub fn end(pid: u32) -> Result<(), String> {
    unsafe {
        let h: HANDLE = OpenProcess(PROCESS_TERMINATE, false, pid).map_err(|e| e.message())?;
        let r = TerminateProcess(h, 1).map_err(|e| e.message());
        let _ = CloseHandle(h);
        r
    }
}

/// May this process be ended from here? Never system-critical ones, other sessions' processes,
/// Explorer (the shell) or Cosmos Settings itself. Returns why not.
pub fn can_end(p: &Proc, essential: bool) -> Result<(), &'static str> {
    let mut own = 0u32;
    unsafe { let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut own); }
    if p.critical || p.pid <= 4 { return Err("system-critical process"); }
    if p.session != own { return Err("runs as a system service"); }
    if p.pid == unsafe { GetCurrentProcessId() } { return Err("this is Cosmos Settings"); }
    if p.name.eq_ignore_ascii_case("explorer.exe") { return Err("Explorer is the Windows shell"); }
    if essential { return Err("Windows needs it"); }
    Ok(())
}
