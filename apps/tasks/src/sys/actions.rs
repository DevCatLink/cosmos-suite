//! What you can do to a process: end it (or its whole tree), efficiency mode, priority, restart.
//! Each action opens its own short-lived handle with exactly the rights it needs; the sampler's
//! cached handles are query-only.
//!
//! Efficiency mode is what Windows 11 Task Manager does: EcoQoS (ProcessPowerThrottling with
//! execution-speed throttling on, so Windows schedules it on the efficiency cores, if there are any, at low clocks)
//! plus IDLE priority class. Turning it off clears the throttling and sets Normal priority.

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::*;

use super::procs::Proc;

/// What `end` answers when there is nothing left to end.
pub const GONE: &str = "The process already ended.";

struct H(HANDLE);
impl Drop for H { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<H, String> {
    unsafe { OpenProcess(access, false, pid) }.map(H).map_err(|e| {
        let code = e.code().0 as u32 & 0xFFFF;
        if code == 87 { GONE.into() } // no process has this number any more
        else if code == 5 { "Access denied: it runs as admin or as a system service. Start Cosmos Tasks as administrator to change it.".into() }
        else { e.message() }
    })
}

/// Same process still? (pid reuse guard: compare creation time)
fn same(h: &H, create: i64) -> bool {
    use windows::Win32::Foundation::FILETIME;
    let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    if unsafe { GetProcessTimes(h.0, &mut c, &mut x, &mut k, &mut u) }.is_err() { return false; }
    ((c.dwHighDateTime as i64) << 32 | c.dwLowDateTime as i64) == create
}

fn exited(h: &H) -> bool {
    let mut code = 0u32;
    unsafe { GetExitCodeProcess(h.0, &mut code) }.is_ok() && code != windows::Win32::Foundation::STILL_ACTIVE.0 as u32
}

/// Why this process may not be ended / changed, or Ok.
pub fn protected(p: &Proc) -> Result<(), String> {
    if p.critical || p.pid <= 4 { return Err("Windows marks this process as critical: ending it would crash the PC (blue screen).".into()); }
    if p.pid == std::process::id() { return Err("This is Cosmos Tasks itself. Close the window instead.".into()); }
    if p.group == galaxy_procinfo::Group::Essential {
        let what = if p.what.is_empty() { p.name.to_string() } else { p.what.to_string() };
        return Err(format!("Essential: {what}. Windows or your {} needs it; ending it can break the desktop, sign-in, sound{}.", crate::device_name(), if galaxy_device_info::device().samsung() { " or the Fn keys" } else { "" }));
    }
    Ok(())
}

pub fn end(pid: u32, create: i64) -> Result<(), String> {
    let h = open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION)?;
    if !same(&h, create) || exited(&h) { return Err(GONE.into()); }
    // Windows says "access denied" for a process that is just ending
    unsafe { TerminateProcess(h.0, 1) }.map_err(|e| if exited(&h) { GONE.into() } else { e.message() })
}

/// End a process and everything it started (children first). `all` is the current list.
pub fn end_tree(root: &Proc, all: &[Proc]) -> Result<usize, String> {
    let mut order = vec![(root.pid, root.create)];
    let mut i = 0;
    while i < order.len() {
        let (pid, create) = order[i];
        for c in all.iter().filter(|c| c.ppid == pid && c.create >= create) {
            if !order.iter().any(|o| o.0 == c.pid) { order.push((c.pid, c.create)); }
        }
        i += 1;
    }
    let mut errors = vec![];
    let mut n = 0;
    for (pid, create) in order.iter().rev() {
        let p = all.iter().find(|p| p.pid == *pid);
        if let Some(p) = p && let Err(e) = protected(p) { errors.push(format!("{}: skipped ({})", p.name, e.split(':').next().unwrap_or(""))); continue; }
        match end(*pid, *create) { Ok(()) => n += 1, Err(e) => if e != GONE { errors.push(e) } }
    }
    errors.dedup();
    if n == 0 && !errors.is_empty() { Err(errors.join("\n")) } else { Ok(n) }
}

pub fn set_efficiency(pid: u32, create: i64, on: bool) -> Result<(), String> {
    let h = open(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    if !same(&h, create) { return Err(GONE.into()); }
    let s = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    unsafe {
        SetProcessInformation(h.0, ProcessPowerThrottling, &s as *const _ as _, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32).map_err(|e| e.message())?;
        SetPriorityClass(h.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }).map_err(|e| e.message())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Priority { Low, BelowNormal, Normal, AboveNormal, High }

impl Priority {
    pub const ALL: [Priority; 5] = [Priority::Low, Priority::BelowNormal, Priority::Normal, Priority::AboveNormal, Priority::High];
    pub fn name(self) -> &'static str {
        match self { Priority::Low => "Low", Priority::BelowNormal => "Below normal", Priority::Normal => "Normal", Priority::AboveNormal => "Above normal", Priority::High => "High" }
    }
    fn class(self) -> PROCESS_CREATION_FLAGS {
        match self { Priority::Low => IDLE_PRIORITY_CLASS, Priority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS, Priority::Normal => NORMAL_PRIORITY_CLASS,
            Priority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS, Priority::High => HIGH_PRIORITY_CLASS }
    }
    /// From the kernel's base priority (4 idle, 6 below normal, 8 normal, 10 above normal, 13 high).
    pub fn from_base(b: i32) -> Option<Priority> {
        match b { 4 => Some(Priority::Low), 6 => Some(Priority::BelowNormal), 8 => Some(Priority::Normal), 10 => Some(Priority::AboveNormal), 13 => Some(Priority::High), _ => None }
    }
}

pub fn set_priority(pid: u32, create: i64, p: Priority) -> Result<(), String> {
    let h = open(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    if !same(&h, create) { return Err(GONE.into()); }
    unsafe { SetPriorityClass(h.0, p.class()) }.map_err(|e| e.message())
}

/// The cores a process may use, and those the PC has (one bit each).
pub fn affinity(pid: u32, create: i64) -> Result<(usize, usize), String> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    if !same(&h, create) { return Err(GONE.into()); }
    let (mut now, mut all) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(h.0, &mut now, &mut all) }.map_err(|e| e.message())?;
    Ok((now, all))
}

/// Every core of this PC.
pub fn all_cores() -> usize {
    let (mut now, mut all) = (0usize, 0usize);
    unsafe { let _ = GetProcessAffinityMask(GetCurrentProcess(), &mut now, &mut all); }
    all
}

/// Let a process use only these cores. Lasts until it ends; what it starts from now on gets the same.
pub fn set_affinity(pid: u32, create: i64, mask: usize) -> Result<(), String> {
    let h = open(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    if !same(&h, create) { return Err(GONE.into()); }
    unsafe { SetProcessAffinityMask(h.0, mask) }.map_err(|e| e.message())
}

/// Full command line (for Properties and Restart).
pub fn command_line(pid: u32) -> Option<String> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    super::nt::command_line(h.0)
}

/// Split a command line the way the C runtime does (CommandLineToArgvW).
pub fn split_args(cmd: &str) -> Vec<String> {
    use windows::Win32::UI::Shell::CommandLineToArgvW;
    let w = windows::core::HSTRING::from(cmd);
    let mut n = 0i32;
    unsafe {
        let p = CommandLineToArgvW(&w, &mut n);
        if p.is_null() { return vec![]; }
        let out = (0..n as usize).map(|i| (*p.add(i)).to_string().unwrap_or_default()).collect();
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(p as _)));
        out
    }
}

/// Close an app nicely, wait up to 3 s, then start it again with the same arguments. If it went to the
/// tray or has no window it is ended first. If its window is still open it is probably asking about
/// unsaved work: then nothing is ended, unless it hangs. Blocking: call from a worker thread.
pub fn restart(p: &Proc) -> Result<(), String> {
    let path = p.path.as_ref().ok_or("Can't read where this app is installed.")?.to_string();
    let args: Vec<String> = command_line(p.pid).map(|c| split_args(&c).into_iter().skip(1).collect()).unwrap_or_default();
    let h = open(p.pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION)?;
    if !same(&h, p.create) { return Err("The app already ended.".into()); }
    let asked = super::wins::close_windows(p.pid);
    let done = asked && unsafe { WaitForSingleObject(h.0, 3000) } == windows::Win32::Foundation::WAIT_OBJECT_0;
    if !done {
        if super::wins::window_open(p.pid) { return Err(format!("{} is still open. If it asks about unsaved work, answer that first, or use End task.", p.label())); }
        unsafe { TerminateProcess(h.0, 1) }.map_err(|e| e.message())?;
        unsafe { WaitForSingleObject(h.0, 3000); }
    }
    std::process::Command::new(&path).args(&args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cores_of_a_process() {
        let mut c = std::process::Command::new("cmd").args(["/c", "pause"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let pid = c.id();
        let create = {
            use windows::Win32::Foundation::FILETIME;
            let (mut t, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            unsafe { GetProcessTimes(open(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap().0, &mut t, &mut x, &mut k, &mut u) }.unwrap();
            (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64
        };
        let all = all_cores();
        assert_eq!(affinity(pid, create), Ok((all, all)));
        assert_eq!(set_affinity(pid, create, 1), Ok(()));
        assert_eq!(affinity(pid, create), Ok((1, all)));
        assert_eq!(set_affinity(pid, create + 1, all), Err(GONE.to_string()));
        c.kill().unwrap();
        c.wait().unwrap();
    }
    /// A process that ended by itself in the meantime (helpers follow their app) isn't an error.
    #[test]
    fn ending_what_already_ended() {
        use windows::Win32::Foundation::FILETIME;
        let mut c = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        let pid = c.id();
        c.wait().unwrap();
        let (mut t, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
        unsafe { GetProcessTimes(h.0, &mut t, &mut x, &mut k, &mut u) }.unwrap();
        drop(h);
        let create = (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64;
        assert_eq!(end(pid, create), Err(GONE.to_string())); // still held open by `c`
        drop(c);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(end(pid, create), Err(GONE.to_string()));
    }
}
