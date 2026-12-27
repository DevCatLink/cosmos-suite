//! System helpers: where files go, disk space, sibling Cosmos Studio apps, the Recycle Bin, power
//! and thermal state, thread QoS, the QPC clock and hiding our own windows from screen capture.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use crate::shell::*;
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNORMAL, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};
use windows::core::{HSTRING, PCWSTR, w};

// ---------- clock ----------

/// QueryPerformanceCounter in 100 ns units: the clock Windows.Graphics.Capture
/// (SystemRelativeTime) and WASAPI (qpc position) stamp their frames and packets with.
pub fn qpc_100ns() -> i64 {
    static FREQ: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let f = *FREQ.get_or_init(|| { let mut f = 0i64; unsafe { let _ = QueryPerformanceFrequency(&mut f); } f.max(1) });
    let mut c = 0i64;
    unsafe { let _ = QueryPerformanceCounter(&mut c); }
    ((c as i128 * 10_000_000) / f as i128) as i64
}

// ---------- files ----------

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let mut p = windows::core::PWSTR::null();
        SHGetKnownFolderPath(id, 0, HANDLE::default(), &mut p).ok().ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

fn home(sub: &str) -> PathBuf { PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(sub) }

/// Videos\Galaxy Record
pub fn videos_dir() -> PathBuf { known_folder(&FOLDERID_VIDEOS).unwrap_or_else(|| home("Videos")).join("Galaxy Record") }

/// Pictures\Screenshots\Galaxy Record (next to the Windows screenshots, which Cosmos Gallery shows).
pub fn shots_dir() -> PathBuf {
    known_folder(&FOLDERID_SCREENSHOTS).unwrap_or_else(|| home("Pictures").join("Screenshots")).join("Galaxy Record")
}

/// "2026-12-21 04-41-05": file-name safe local time.
pub fn stamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// A new "Cosmos Record <stamp>[ (n)].<ext>" in `dir` (the folder is created).
pub fn new_file(dir: &Path, prefix: &str, ext: &str) -> PathBuf {
    let _ = std::fs::create_dir_all(dir);
    let base = format!("{prefix} {}", stamp());
    let mut p = dir.join(format!("{base}.{ext}"));
    let mut i = 2;
    while p.exists() { p = dir.join(format!("{base} ({i}).{ext}")); i += 1; }
    p
}

/// Free bytes for this user on the drive holding `dir` (walks up to an existing folder).
pub fn free_bytes(dir: &Path) -> Option<u64> {
    let mut d = dir;
    while !d.exists() { d = d.parent()?; }
    let mut free = 0u64;
    let path = HSTRING::from(d.as_os_str());
    let ok = unsafe { GetDiskFreeSpaceExW(PCWSTR(path.as_ptr()), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    if !ok.as_bool() { return None; }
    Some(free)
}

pub const GB: u64 = 1024 * 1024 * 1024;

/// Move a file to the Recycle Bin (never a permanent delete; the owner can restore it).
pub fn recycle(file: &Path) -> bool {
    let from: Vec<u16> = file.as_os_str().to_string_lossy().encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING,
        fAnyOperationsAborted: Default::default(),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

// ---------- other apps ----------

/// A Cosmos Studio app installed next to us: `<own exe dir>\..\<Name>\<Name>.exe`.
pub fn sibling(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.parent().map(|p| p.join(name).join(format!("{name}.exe"))), Some(dir.join(format!("{name}.exe")))]
        .into_iter().flatten().find(|p| p.is_file())
}

pub fn quote(p: &Path) -> String { format!("\"{}\"", p.display()) }

/// Start a program with already-quoted arguments.
pub fn launch(exe: &Path, args: &str) -> bool {
    let dir = exe.parent().map(|d| HSTRING::from(d.as_os_str())).unwrap_or_default();
    let (e, a) = (HSTRING::from(exe.as_os_str()), HSTRING::from(args));
    let r = unsafe { ShellExecuteW(HWND::default(), w!("open"), PCWSTR(e.as_ptr()), PCWSTR(a.as_ptr()), PCWSTR(dir.as_ptr()), SW_SHOWNORMAL.0) };
    r > 32
}

/// Open a file or folder with its default handler.
pub fn open(target: &Path) -> bool {
    let t = HSTRING::from(target.as_os_str());
    let r = unsafe { ShellExecuteW(HWND::default(), w!("open"), PCWSTR(t.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL.0) };
    r > 32
}

/// Show a file in Cosmos Files (selected), else in File Explorer.
pub fn reveal(file: &Path) {
    if let Some(files) = sibling("GalaxyFiles")
        && launch(&files, &format!("--select {}", quote(file))) { return; }
    let explorer = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join("explorer.exe");
    launch(&explorer, &format!("/select,{}", quote(file)));
}

// ---------- threads, windows ----------

/// EcoQoS for the UI thread: the scheduler may run it on the efficiency cores, where there are any, at low
/// clocks. The pill and cards redraw only on input, so this costs nothing noticeable, and it keeps
/// the fast cores free for the capture/encode thread.
pub fn eco_qos_current_thread() {
    unsafe {
        let st = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &st as *const _ as _, std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32);
    }
}

/// Explicitly *not* EcoQoS (the process default may be throttled while in the background).
pub fn high_qos_current_thread() {
    unsafe {
        let st = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: 0,
        };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &st as *const _ as _, std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32);
    }
}

/// Register the calling thread with MMCSS ("Audio") so audio capture keeps its deadline while the
/// encoder is busy (for the thread's whole life; Windows reverts it when the thread ends).
pub fn mmcss_audio() {
    let mut idx = 0u32;
    unsafe { let _ = AvSetMmThreadCharacteristicsW(w!("Audio"), &mut idx); }
}

/// Our toolbars and cards must never end up in the video or screenshot (Windows 10 2004+).
pub fn exclude_from_capture(hwnd: HWND) {
    unsafe { let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE); }
}

// ---------- power and heat ----------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Power { pub on_ac: bool, pub percent: Option<u8>, pub saver: bool }

pub fn power() -> Power {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() { return Power { on_ac: true, ..Default::default() }; }
    Power { on_ac: s.ACLineStatus != 0, percent: (s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent), saver: s.SystemStatusFlag == 1 }
}

/// How far Windows currently limits the CPU clock, as a percentage of the maximum (100 = no
/// limit). On a laptop, a falling limit is the visible sign of heat (or a power
/// cap); a normal user process cannot read the thermal zone temperatures directly.
pub fn cpu_clock_limit_pct() -> Option<f32> {
    use windows::Win32::System::Power::{CallNtPowerInformation, PROCESSOR_POWER_INFORMATION, ProcessorInformation};
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8);
    let mut info = vec![PROCESSOR_POWER_INFORMATION::default(); n];
    let bytes = (n * std::mem::size_of::<PROCESSOR_POWER_INFORMATION>()) as u32;
    let st = unsafe { CallNtPowerInformation(ProcessorInformation, None, 0, Some(info.as_mut_ptr() as _), bytes) };
    if st.0 != 0 { return None; }
    let (lim, max): (u64, u64) = info.iter().fold((0, 0), |(l, m), p| (l + p.MhzLimit as u64, m + p.MaxMhz as u64));
    (max > 0).then(|| (lim as f32 / max as f32 * 100.0).min(100.0))
}

/// %LOCALAPPDATA%\GalaxyStudio\Record\record.log: which encoder a recording used and why. Never
/// file names, window titles or anything else about what was recorded.
pub fn log(line: &str) {
    use std::io::Write;
    let f = crate::config::dir().join("record.log");
    if std::fs::metadata(&f).is_ok_and(|m| m.len() > 200_000) { let _ = std::fs::rename(&f, f.with_extension("old.log")); }
    let _ = std::fs::create_dir_all(crate::config::dir());
    if let Ok(mut o) = std::fs::OpenOptions::new().create(true).append(true).open(&f) { let _ = writeln!(o, "{}  {line}", stamp()); }
}
