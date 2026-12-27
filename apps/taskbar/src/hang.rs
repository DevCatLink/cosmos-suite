//! Hang watchdog: being hung must never leave the user without a taskbar.
//! A small thread sends the UI thread a WM_NULL every 2 s; three unanswered in a row (≥ 6 s) means
//! the UI thread is stuck: write taskbar.log with what it was doing (phase, the last fine-grained
//! marker and how long ago it was set, the last window message, and the UI thread's call stack as
//! module+offset), give Windows its own taskbar back (the `--restore` path) and start a fresh
//! Cosmos Taskbar, unless that already happened twice in 2 minutes.

use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{SMTO_NORMAL, SendMessageTimeoutW, WM_NULL};

/// What the UI thread is doing right now (written at a few key points, read in the log).
pub static PHASE: AtomicU32 = AtomicU32::new(0);
pub const IDLE: u32 = 0;
pub const MESSAGE: u32 = 1;
pub const DRAW: u32 = 2;
pub const MENU: u32 = 3;
pub const PANEL: u32 = 4;

static BAR: AtomicIsize = AtomicIsize::new(0);
static MARK_PTR: AtomicUsize = AtomicUsize::new(0);
static MARK_LEN: AtomicUsize = AtomicUsize::new(0);
static MARK_MS: AtomicU64 = AtomicU64::new(0);
static LAST_MSG: AtomicU32 = AtomicU32::new(0);
static UI_TID: AtomicU32 = AtomicU32::new(0);
static STACK_LO: AtomicUsize = AtomicUsize::new(0);
static STACK_HI: AtomicUsize = AtomicUsize::new(0);
static ORIGIN: AtomicUsize = AtomicUsize::new(0);
static ORIGIN_LEN: AtomicUsize = AtomicUsize::new(0);

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

fn phase_name(p: u32) -> &'static str {
    match p { IDLE => "idle", MESSAGE => "handling a window message", DRAW => "drawing", MENU => "running a menu command", PANEL => "drawing a panel", _ => "unknown" }
}

pub fn set(p: u32) { PHASE.store(p, Ordering::Relaxed); }
pub fn set_msg(m: u32) { LAST_MSG.store(m, Ordering::Relaxed); }
/// Fine-grained marker ("draw:bar-frame", "appbar:setpos", …), cheap enough for every frame.
pub fn mark(m: &'static str) {
    MARK_LEN.store(0, Ordering::Relaxed);
    MARK_PTR.store(m.as_ptr() as usize, Ordering::Relaxed);
    MARK_LEN.store(m.len(), Ordering::Release);
    MARK_MS.store(now_ms(), Ordering::Relaxed);
}
pub fn set_origin(o: &'static str) { ORIGIN.store(o.as_ptr() as usize, Ordering::Relaxed); ORIGIN_LEN.store(o.len(), Ordering::Relaxed); }
fn static_str(p: usize, n: usize) -> &'static str {
    if p == 0 || n == 0 { return "?"; }
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(p as *const u8, n) }).unwrap_or("?")
}

/// Called on the UI thread: remember it (and its stack range) for the sampler.
pub fn start(bar: HWND) {
    BAR.store(bar.0 as isize, Ordering::Relaxed);
    UI_TID.store(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }, Ordering::Relaxed);
    let (mut lo, mut hi) = (0usize, 0usize);
    unsafe { crate::ffi::GetCurrentThreadStackLimits(&mut lo, &mut hi) };
    STACK_LO.store(lo, Ordering::Relaxed);
    STACK_HI.store(hi, Ordering::Relaxed);
    let _ = std::thread::Builder::new().name("hang-watchdog".into()).spawn(|| {
        crate::power::eco_thread();
        let mut misses = 0u32;
        let mut keys = crate::keywatch::Watch::default();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let h = HWND(BAR.load(Ordering::Relaxed) as _);
            if unsafe { !windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(h)).as_bool() } { return; }
            // A real round trip through the UI thread's message loop. No SMTO_ABORTIFHUNG: Windows
            // marks a thread that idles in MsgWaitForMultipleObjects as "hung" and would fail the
            // call without even delivering it (that caused the false alarms).
            let mut res = 0usize;
            let ok = unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_NORMAL, 2000, Some(&mut res)) };
            if ok.0 != 0 { misses = 0; keys.look(); continue; }
            misses += 1;
            // 3 misses in a row (≥ 6 s without an answer) = really stuck
            if misses >= 3 { recover(); }
        }
    });
}

/// The UI thread's call stack while it is stuck: suspend it, read its registers, collect return
/// addresses from its own stack range (see `walk`), resume it, then name each address as
/// module+offset. Nothing allocates while the thread is suspended (it may hold the heap lock).
fn ui_stack() -> String {
    use windows::Win32::System::Threading::{OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME};
    let tid = UI_TID.load(Ordering::Relaxed);
    let (lo, hi) = (STACK_LO.load(Ordering::Relaxed), STACK_HI.load(Ordering::Relaxed));
    if tid == 0 || hi <= lo { return "no stack (UI thread unknown)".into(); }
    let Ok(th) = (unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, false, tid) }) else { return "no stack (OpenThread failed)".into() };
    let mut pcs = [0u64; 24];
    let mut n = 0usize;
    // everything that allocates or takes a lock comes before the suspension
    let mut ctx: Box<crate::ffi::ThreadContext> = Box::new(unsafe { std::mem::zeroed() });
    ctx.flags = crate::ffi::CONTEXT_FULL;
    let image = own_image();
    unsafe {
        if SuspendThread(th) != u32::MAX {
            if crate::ffi::GetThreadContext(th, &mut *ctx).as_bool() { n = walk(&ctx, (lo, hi), image, &mut pcs); }
            ResumeThread(th);
        }
        let _ = CloseHandle(th);
    }
    if n == 0 { return "no stack (GetThreadContext failed)".into(); }
    pcs[..n].iter().map(|&a| name_addr(a)).collect::<Vec<_>>().join(" <- ")
}

/// Where our own exe lies in memory.
fn own_image() -> (u64, u64) {
    let Ok(m) = (unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }) else { return (0, 0) };
    let base = m.0 as usize;
    // the PE header: SizeOfImage
    let size = unsafe { *((base + *((base + 0x3C) as *const u32) as usize + 0x50) as *const u32) };
    (base as u64, base as u64 + size as u64)
}

/// ARM64: the frame-pointer chain (x29 → {x29, x30}; the Windows ABI keeps it).
#[cfg(target_arch = "aarch64")]
unsafe fn walk(ctx: &crate::ffi::ThreadContext, (lo, hi): (usize, usize), _image: (u64, u64), pcs: &mut [u64]) -> usize {
    pcs[0] = ctx.pc;
    pcs[1] = ctx.x[30]; // lr: the caller, if the current function is a leaf
    let mut n = 2;
    let mut fp = ctx.x[29] as usize;
    while n < pcs.len() && fp >= (ctx.sp as usize).max(lo) && fp % 8 == 0 && fp + 16 <= hi {
        let (next, ret) = unsafe { (*(fp as *const usize), *((fp + 8) as *const u64)) };
        if ret == 0 { break; }
        pcs[n] = ret;
        n += 1;
        if next <= fp { break; }
        fp = next;
    }
    n
}

/// x64 has no such chain: every value on the stack that points into our exe, newest first (most
/// are return addresses, a few may be left over).
#[cfg(target_arch = "x86_64")]
unsafe fn walk(ctx: &crate::ffi::ThreadContext, (lo, hi): (usize, usize), image: (u64, u64), pcs: &mut [u64]) -> usize {
    pcs[0] = ctx.pc;
    let mut n = 1;
    let mut p = (ctx.sp as usize).max(lo).next_multiple_of(8);
    while n < pcs.len() && p + 8 <= hi {
        let v = unsafe { *(p as *const u64) };
        if v >= image.0 && v < image.1 { pcs[n] = v; n += 1; }
        p += 8;
    }
    n
}

fn name_addr(a: u64) -> String {
    use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};
    let a = a & 0x00ff_ffff_ffff_ffff; // drop any pointer-auth bits
    let mut m = windows::Win32::Foundation::HMODULE::default();
    let ok = unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, windows::core::PCWSTR(a as *const u16), &mut m) };
    if ok.is_err() { return format!("{a:#x}"); }
    let mut buf = [0u16; 260];
    let len = unsafe { GetModuleFileNameW(Some(m), &mut buf) } as usize;
    let path = String::from_utf16_lossy(&buf[..len]);
    let name = path.rsplit('\\').next().unwrap_or("?").to_string();
    format!("{name}+{:#x}", a - m.0 as u64)
}

/// Restarts after a hang in the last 2 minutes (kept in a small file, survives the restart).
fn recent_restarts(now: u64) -> Vec<u64> {
    let p = crate::config::suite_dir().join("Taskbar").join("hang-restarts.json");
    let v: Vec<u64> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    v.into_iter().filter(|t| now.saturating_sub(*t) < 120).collect()
}

fn recover() -> ! {
    let phase = PHASE.load(Ordering::Relaxed);
    let mark = static_str(MARK_PTR.load(Ordering::Relaxed), MARK_LEN.load(Ordering::Acquire));
    let mark_age = now_ms().saturating_sub(MARK_MS.load(Ordering::Relaxed));
    let stack = ui_stack();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut restarts = recent_restarts(now);
    // crash-loop brake: more than 2 restarts in 2 minutes → stop, keep Windows' taskbar
    let give_up = restarts.len() >= 2;
    crate::modules::log(&format!("UI thread did not answer for 6 s while {} (pid {}, {}, v{}); last marker \"{mark}\" set {mark_age} ms ago; last message {:#06x}; stack: {stack}",
        phase_name(phase), std::process::id(), static_str(ORIGIN.load(Ordering::Relaxed), ORIGIN_LEN.load(Ordering::Relaxed)), crate::VERSION, LAST_MSG.load(Ordering::Relaxed)));
    crate::modules::log(if give_up { "Restored the Windows taskbar and stopped (3 hangs within 2 minutes). Start Cosmos Taskbar again when ready (try --safe)." } else { "Restored the Windows taskbar and restarted." });
    // on a thread of its own: this talks to Explorer, which may be what we are stuck on
    let (tx, rx) = std::sync::mpsc::channel();
    let helper = std::thread::Builder::new().name("restore".into()).spawn(move || { crate::safety::emergency_restore(); let _ = tx.send(()); });
    if helper.is_ok() && rx.recv_timeout(std::time::Duration::from_secs(5)).is_err() { crate::modules::log("Restoring the Windows taskbar takes too long (Explorer doesn't answer); going on without waiting"); }
    // Cosmos Shell: its own watchdog starts it again, or Explorer after the second time
    if !give_up && !crate::shellmode::active() {
        restarts.push(now);
        let dir = crate::config::suite_dir().join("Taskbar");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("hang-restarts.json"), serde_json::to_vec(&restarts).unwrap_or_default());
        if let Ok(exe) = std::env::current_exe() {
            let mut c = std::process::Command::new(exe);
            c.arg("--after-hang");
            if crate::modules::safe() { c.arg("--safe"); }
            let _ = c.spawn();
        }
    }
    // not a normal exit: that waits for locks the stuck thread may hold
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), 3);
    }
    std::process::exit(3)
}
