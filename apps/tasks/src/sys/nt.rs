//! The two ntdll calls that make the process list cheap: one NtQuerySystemInformation call returns
//! every process with its CPU times, private working set, I/O counters, hard faults, threads and
//! handles (no per-process OpenProcess), and another returns per-core busy times.
//!
//! The structs are the full 64-bit layouts (the windows crate only exposes the reduced documented
//! ones); repr(C) inserts the same padding the kernel uses.

use std::ffi::c_void;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtQueryInformationProcess(h: *mut c_void, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

const SYSTEM_PROCESS_INFORMATION: u32 = 5;
const SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION: u32 = 8;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;

#[repr(C)]
struct UnicodeString { len: u16, max: u16, buf: *const u16 }

#[repr(C)]
#[allow(dead_code)] // layout fields the kernel fills; only some are read
struct ProcInfo {
    next: u32,
    threads: u32,
    private_ws: i64,
    hard_faults: u32,
    threads_peak: u32,
    cycles: u64,
    create: i64,
    user: i64,
    kernel: i64,
    image: UnicodeString,
    base_priority: i32,
    pid: usize,
    ppid: usize,
    handles: u32,
    session: u32,
    key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_ws: usize,
    ws: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_nonpaged: usize,
    quota_nonpaged: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private_pages: usize,
    read_ops: i64,
    write_ops: i64,
    other_ops: i64,
    read_bytes: i64,
    write_bytes: i64,
    other_bytes: i64,
}

// layouts must match the kernel's exactly (64-bit)
const _: () = assert!(std::mem::size_of::<ProcInfo>() == 0x100);

/// One process as the kernel reports it (times in 100 ns units).
#[derive(Clone, Copy, Debug, Default)]
pub struct Raw {
    pub pid: u32,
    pub ppid: u32,
    pub create: i64,
    pub cpu_time: u64,
    pub private_ws: u64,
    pub commit: u64,
    pub hard_faults: u32,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    pub base_priority: i32,
    pub io_read: u64,
    pub io_write: u64,
}

/// Reusable buffer for the process snapshot (grows once, then no allocations per tick).
#[derive(Default)]
pub struct ProcBuf { buf: Vec<u64> }

impl ProcBuf {
    /// Calls `f` for every process with its raw counters and UTF-16 image name.
    pub fn snapshot(&mut self, mut f: impl FnMut(&Raw, &[u16])) -> bool {
        if self.buf.is_empty() { self.buf = vec![0u64; 512 * 1024 / 8]; }
        loop {
            let mut need = 0u32;
            let st = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, self.buf.as_mut_ptr() as _, (self.buf.len() * 8) as u32, &mut need) };
            if st == STATUS_INFO_LENGTH_MISMATCH {
                // processes appear between the two calls: leave headroom
                self.buf = vec![0u64; (need as usize / 8 + 8 * 1024).max(self.buf.len() * 2)];
                continue;
            }
            if st < 0 { return false; }
            break;
        }
        let base = self.buf.as_ptr() as *const u8;
        let mut off = 0usize;
        loop {
            // copied out: nothing promises that every record is 8-byte aligned
            let p = unsafe { std::ptr::read_unaligned(base.add(off) as *const ProcInfo) };
            let name = if p.image.buf.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(p.image.buf, p.image.len as usize / 2) } };
            let r = Raw {
                pid: p.pid as u32,
                ppid: p.ppid as u32,
                create: p.create,
                cpu_time: (p.user + p.kernel) as u64,
                private_ws: p.private_ws as u64,
                commit: p.private_pages as u64,
                hard_faults: p.hard_faults,
                threads: p.threads,
                handles: p.handles,
                session: p.session,
                base_priority: p.base_priority,
                io_read: p.read_bytes as u64,
                io_write: p.write_bytes as u64,
            };
            f(&r, name);
            if p.next == 0 { break; }
            off += p.next as usize;
        }
        true
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CoreTimes { idle: i64, kernel: i64, user: i64, dpc: i64, interrupt: i64, interrupts: u32 }

const _: () = assert!(std::mem::size_of::<CoreTimes>() == 48);

/// Per logical core: (idle, busy) in 100 ns units since boot. Kernel time includes idle time.
pub fn core_times(out: &mut Vec<(u64, u64)>) {
    let mut buf = [CoreTimes::default(); 64];
    let mut need = 0u32;
    let st = unsafe { NtQuerySystemInformation(SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION, buf.as_mut_ptr() as _, std::mem::size_of_val(&buf) as u32, &mut need) };
    out.clear();
    if st < 0 { return; }
    let n = need as usize / std::mem::size_of::<CoreTimes>();
    for c in &buf[..n.min(64)] {
        let total = (c.kernel + c.user) as u64;
        out.push((c.idle as u64, total.saturating_sub(c.idle as u64)));
    }
}

/// The command line of a process (works with a PROCESS_QUERY_LIMITED_INFORMATION handle).
pub fn command_line(h: windows::Win32::Foundation::HANDLE) -> Option<String> {
    let mut buf = vec![0u64; 512];
    loop {
        let mut need = 0u32;
        let st = unsafe { NtQueryInformationProcess(h.0, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr() as _, (buf.len() * 8) as u32, &mut need) };
        if st == STATUS_INFO_LENGTH_MISMATCH && need as usize > buf.len() * 8 && need < 1 << 20 { buf = vec![0u64; need as usize / 8 + 1]; continue; }
        if st < 0 { return None; }
        let us = unsafe { &*(buf.as_ptr() as *const UnicodeString) };
        if us.buf.is_null() { return None; }
        let s = unsafe { std::slice::from_raw_parts(us.buf, us.len as usize / 2) };
        return Some(String::from_utf16_lossy(s));
    }
}
