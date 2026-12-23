//! Windows plumbing: folders, listing, registry, sealing (DPAPI), Credential Manager, firewall
//! helper, keeping awake, hidden command lines.

use std::ffi::c_void;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Security::Credentials::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR, w};

use crate::model::{RegValue, Root, SignIn};

pub const NO_WINDOW: u32 = 0x0800_0000;

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
pub fn env_dir(v: &str) -> PathBuf { PathBuf::from(std::env::var_os(v).unwrap_or_default()) }
pub fn data_root() -> PathBuf { env_dir("LOCALAPPDATA").join("GalaxyStudio") }
pub fn computer() -> String { std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()) }

pub fn model() -> String {
    let k = r"HARDWARE\DESCRIPTION\System\BIOS";
    let g = |n: &str| reg_get(HKEY_LOCAL_MACHINE, k, n).map(|v| text(&v.1)).unwrap_or_default();
    let (family, name) = (g("SystemFamily"), g("SystemProductName"));
    if family.to_ascii_lowercase().contains("book") && !family.eq_ignore_ascii_case(&name) { format!("{family} {name}").trim().to_string() } else { name }
}

/// `\\?\` form: long paths and names Windows' tools stumble over (trailing dots) work with it.
pub fn long(p: &Path) -> PathBuf {
    let s = p.as_os_str().to_string_lossy();
    if s.starts_with(r"\\") { p.to_path_buf() } else { let mut o = std::ffi::OsString::from(r"\\?\"); o.push(p.as_os_str()); PathBuf::from(o) }
}

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

/// This laptop's folder for a root, as Windows has it.
pub fn folder(r: Root) -> PathBuf {
    let home = env_dir("USERPROFILE");
    let k = |id: &GUID, n: &str| known(id).unwrap_or_else(|| home.join(n));
    match r {
        Root::Home => home,
        Root::Desktop => k(&FOLDERID_Desktop, "Desktop"),
        Root::Documents => k(&FOLDERID_Documents, "Documents"),
        Root::Pictures => k(&FOLDERID_Pictures, "Pictures"),
        Root::Downloads => k(&FOLDERID_Downloads, "Downloads"),
        Root::Videos => k(&FOLDERID_Videos, "Videos"),
        Root::Music => k(&FOLDERID_Music, "Music"),
        Root::Public => env_dir("PUBLIC"),
        Root::Data => data_root(),
        Root::Roaming => env_dir("APPDATA"),
        Root::LocalLow => env_dir("USERPROFILE").join(r"AppData\LocalLow"),
        Root::Drive => PathBuf::from(format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()))),
        Root::Suite => crate::scan::suite_root().unwrap_or_else(|| folder(Root::Drive).join("Galaxy Suite")),
        Root::Hold => home, // the receiver puts its own folder name here
    }
}

pub fn inside(p: &Path, dir: &Path) -> bool {
    let n = |x: &Path| x.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let (p, d) = (n(p), n(dir));
    !d.is_empty() && (p == d || p.strip_prefix(&d).is_some_and(|r| r.starts_with('\\')))
}

// ---------------------------------------------------------------- listing

pub struct Entry { pub name: std::ffi::OsString, pub attrs: u32, pub tag: u32, pub size: u64, pub mtime: u64, pub ctime: u64 }
impl Entry {
    pub fn is_dir(&self) -> bool { self.attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0 }
    /// Junctions and symbolic links: they lead somewhere else, and that place is copied by itself.
    pub fn is_link(&self) -> bool { self.attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && self.tag & 0x2000_0000 != 0 }
    /// Only a stand-in for a file in the cloud: reading it would download it.
    pub fn is_cloud_only(&self) -> bool { self.attrs & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_OFFLINE.0) != 0 }
}

/// Let us see OneDrive's marks on files (Windows hides them from programs by default).
pub fn expose_placeholders() {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe {
        let Ok(m) = GetModuleHandleW(w!("ntdll.dll")) else { return };
        if let Some(f) = GetProcAddress(m, windows::core::s!("RtlSetProcessPlaceholderCompatibilityMode")) {
            std::mem::transmute::<_, unsafe extern "system" fn(i8) -> i8>(f)(2 /* PHCM_EXPOSE_PLACEHOLDERS */);
        }
    }
}

pub fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut pat: Vec<u16> = long(dir).as_os_str().encode_wide().collect();
    if pat.last() != Some(&(b'\\' as u16)) { pat.push(b'\\' as u16); }
    pat.extend([b'*' as u16, 0]);
    let mut d = WIN32_FIND_DATAW::default();
    let mut out = vec![];
    unsafe {
        let h = match FindFirstFileExW(PCWSTR(pat.as_ptr()), FindExInfoBasic, &mut d as *mut _ as *mut c_void, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) {
            Ok(h) => h,
            Err(e) => { let e = std::io::Error::from(e); return if e.kind() == std::io::ErrorKind::NotFound { Ok(out) } else { Err(e) } }
        };
        let t = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        loop {
            let n = &d.cFileName[..d.cFileName.iter().position(|&c| c == 0).unwrap_or(260)];
            if n != [b'.' as u16] && n != [b'.' as u16, b'.' as u16] {
                out.push(Entry { name: std::ffi::OsString::from_wide(n), attrs: d.dwFileAttributes, tag: d.dwReserved0,
                    size: (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64, mtime: t(d.ftLastWriteTime), ctime: t(d.ftCreationTime) });
            }
            if FindNextFileW(h, &mut d).is_err() { break; }
        }
        let err = GetLastError();
        let _ = FindClose(h);
        if err != ERROR_NO_MORE_FILES { return Err(std::io::Error::from_raw_os_error(err.0 as i32)); }
    }
    Ok(out)
}

pub fn set_attrs(p: &Path, attrs: u32) {
    let w: Vec<u16> = long(p).as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { let _ = SetFileAttributesW(PCWSTR(w.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(if attrs == 0 { FILE_ATTRIBUTE_NORMAL.0 } else { attrs })); }
}

pub fn free_bytes(p: &Path) -> u64 {
    let mut n = 0u64;
    unsafe { let _ = GetDiskFreeSpaceExW(&HSTRING::from(p.as_os_str()), Some(&mut n), None, None); }
    n
}

// ---------------------------------------------------------------- registry

fn text(b: &[u8]) -> String {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&w)
}
pub fn is_text(kind: u32) -> bool { kind == REG_SZ.0 || kind == REG_EXPAND_SZ.0 }
pub fn reg_text(v: &RegValue) -> String { text(&v.data) }
pub fn text_bytes(s: &str) -> Vec<u8> { wide(s).iter().flat_map(|c| c.to_le_bytes()).collect() }

fn reg_get(root: HKEY, key: &str, name: &str) -> Option<(u32, Vec<u8>)> {
    let h = open(root, key)?;
    let (mut ty, mut len) = (REG_VALUE_TYPE::default(), 0u32);
    let n = HSTRING::from(name);
    let mut buf = vec![];
    let ok = unsafe {
        let mut r = RegQueryValueExW(h, &n, None, Some(&mut ty), None, Some(&mut len));
        if r.is_ok() { buf.resize(len as usize, 0); r = RegQueryValueExW(h, &n, None, Some(&mut ty), Some(buf.as_mut_ptr()), Some(&mut len)); }
        let _ = RegCloseKey(h);
        r.is_ok()
    };
    buf.truncate(len as usize);
    ok.then_some((ty.0, buf))
}
fn open(root: HKEY, key: &str) -> Option<HKEY> {
    let mut h = HKEY::default();
    unsafe { RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_READ, &mut h).is_ok().then_some(h) }
}
fn values_of(root: HKEY, key: &str) -> Vec<RegValue> {
    let Some(h) = open(root, key) else { return vec![] };
    let mut names = vec![];
    for i in 0.. {
        let mut name = vec![0u16; 16384];
        let mut n = name.len() as u32;
        if unsafe { RegEnumValueW(h, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None) }.is_err() { break; }
        names.push(String::from_utf16_lossy(&name[..n as usize]));
    }
    unsafe { let _ = RegCloseKey(h); }
    names.into_iter().filter_map(|n| reg_get(root, key, &n).map(|(kind, data)| RegValue { key: key.into(), name: n, kind, data })).collect()
}
fn subkeys_of(root: HKEY, key: &str) -> Vec<String> {
    let Some(h) = open(root, key) else { return vec![] };
    let mut out = vec![];
    for i in 0.. {
        let mut name = [0u16; 512];
        let mut n = name.len() as u32;
        if unsafe { RegEnumKeyExW(h, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None) }.is_err() { break; }
        out.push(String::from_utf16_lossy(&name[..n as usize]));
    }
    unsafe { let _ = RegCloseKey(h); }
    out
}
pub fn user_values(key: &str) -> Vec<RegValue> { values_of(HKEY_CURRENT_USER, key) }
pub fn user_subkeys(key: &str) -> Vec<String> { subkeys_of(HKEY_CURRENT_USER, key) }
pub fn user_has(key: &str, name: &str) -> bool { reg_get(HKEY_CURRENT_USER, key, name).is_some() }
pub fn user_set(v: &RegValue) -> bool {
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(v.key.as_str()), &HSTRING::from(v.name.as_str()), v.kind, Some(v.data.as_ptr() as _), v.data.len() as u32).is_ok() }
}
pub fn assoc_changed() { unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); } }

/// (name, version) of every program Windows lists under "Installed apps", Store apps aside.
pub fn installed_programs() -> Vec<(String, String)> {
    let k = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let k32 = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut v = vec![];
    for (root, key) in [(HKEY_LOCAL_MACHINE, k), (HKEY_LOCAL_MACHINE, k32), (HKEY_CURRENT_USER, k)] {
        for s in subkeys_of(root, key) {
            let g = |n: &str| reg_get(root, &format!("{key}\\{s}"), n);
            if g("SystemComponent").is_some_and(|x| x.1.first() == Some(&1)) { continue; }
            let Some(name) = g("DisplayName").map(|x| text(&x.1)).filter(|n| !n.trim().is_empty()) else { continue };
            v.push((name, g("DisplayVersion").map(|x| text(&x.1)).unwrap_or_default()));
        }
    }
    v.sort_by_key(|x| x.0.to_lowercase());
    v.dedup();
    v
}

// ---------------------------------------------------------------- secrets

/// How every blob sealed with CryptProtectData starts (version + the provider's GUID).
const SEAL_HEAD: [u8; 20] = [1, 0, 0, 0, 0xD0, 0x8C, 0x9D, 0xDF, 1, 0x15, 0xD1, 0x11, 0x8C, 0x7A, 0, 0xC0, 0x4F, 0xC2, 0x97, 0xEB];
pub fn is_sealed(b: &[u8]) -> bool { b.starts_with(&SEAL_HEAD) || (cfg!(feature = "selftest") && b.windows(12).any(|w| w == b"Wine Crypt32")) }

fn dpapi(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    let i = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut o = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let r = if seal { CryptProtectData(&i, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o) }
            else { CryptUnprotectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o) };
        if r.is_err() || o.pbData.is_null() { return None; }
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        std::ptr::write_bytes(o.pbData, 0, o.cbData as usize);
        let _ = LocalFree(Some(HLOCAL(o.pbData as _)));
        Some(v)
    }
}
pub fn seal(b: &[u8]) -> Option<Vec<u8>> { dpapi(b, true) }
pub fn unseal(b: &[u8]) -> Option<Vec<u8>> { dpapi(b, false) }

/// Only entries the Cosmos apps made ("GalaxyStudio.…"): no other program's passwords are touched.
pub fn sign_ins() -> Vec<SignIn> {
    let (mut n, mut p) = (0u32, std::ptr::null_mut::<*mut CREDENTIALW>());
    let mut out = vec![];
    unsafe {
        if CredEnumerateW(w!("GalaxyStudio.*"), None, &mut n, &mut p).is_err() { return out; }
        for c in std::slice::from_raw_parts(p, n as usize) {
            let c = &**c;
            if c.Type != CRED_TYPE_GENERIC { continue; }
            let secret = if c.CredentialBlob.is_null() { vec![] } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec() };
            out.push(SignIn { target: c.TargetName.to_string().unwrap_or_default(), user: if c.UserName.is_null() { String::new() } else { c.UserName.to_string().unwrap_or_default() }, secret });
        }
        CredFree(p as _);
    }
    out
}
pub fn save_sign_in(s: &SignIn) -> bool {
    if !s.target.starts_with("GalaxyStudio.") { return false; }
    let (mut t, mut u, mut b) = (wide(&s.target), wide(&s.user), s.secret.clone());
    let c = CREDENTIALW { Type: CRED_TYPE_GENERIC, TargetName: PWSTR(t.as_mut_ptr()), UserName: PWSTR(u.as_mut_ptr()),
        CredentialBlobSize: b.len() as u32, CredentialBlob: b.as_mut_ptr(), Persist: CRED_PERSIST_LOCAL_MACHINE, ..Default::default() };
    let ok = unsafe { CredWriteW(&c, 0).is_ok() };
    b.fill(0);
    ok
}

// ---------------------------------------------------------------- processes, power, firewall

/// Awake with the screen on (these laptops go to standby with the screen), and at full speed even
/// when another window is in front.
pub fn stay_awake(on: bool) {
    let p = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 }, StateMask: 0 };
    unsafe { let _ = SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &p as *const _ as _, std::mem::size_of_val(&p) as u32); }
    unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS }); }
}
/// Room for what a fast wireless link has under way (Windows starts with 64 KB).
pub fn big_send_buffer(s: &std::net::TcpStream) {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Networking::WinSock::*;
    let n = (4i32 << 20).to_ne_bytes();
    unsafe { setsockopt(SOCKET(s.as_raw_socket() as usize), SOL_SOCKET, SO_SNDBUF, Some(&n)); }
}
pub fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).is_ok() && s.ACLineStatus == 0 }
}

/// Runs a hidden command line. None = couldn't start or took too long (then it is stopped).
pub fn run(exe: &Path, args: &[&str], limit: Duration) -> Option<i32> {
    let mut c = std::process::Command::new(exe).args(args).creation_flags(NO_WINDOW)
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().ok()?;
    let end = Instant::now() + limit;
    loop {
        match c.try_wait() { Ok(Some(s)) => return s.code(), Err(_) => return None, _ => {} }
        if Instant::now() > end { let _ = c.kill(); let _ = c.wait(); return None; }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn open_path(p: &Path) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(p.as_os_str()), None, None, SW_SHOWNORMAL); }
}
pub fn message(t: &str) { unsafe { MessageBoxW(None, &HSTRING::from(t), w!("Cosmos Move"), MB_OK | MB_ICONERROR); } }

pub fn single_instance() -> bool {
    unsafe { let h = CreateMutexW(None, true, w!("GalaxyStudio.Move.Instance")); h.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS }
}

fn processes() -> Vec<(u32, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = vec![];
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            out.push((e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|c| *c == 0).unwrap_or(260)])));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}
pub fn runs(exe: &str) -> bool { processes().iter().any(|p| p.1.eq_ignore_ascii_case(exe)) }

fn exe_of(pid: u32) -> Option<PathBuf> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 1024], 1024u32);
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        r.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&b[..n as usize])))
    }
}

/// Running programs from the Cosmos apps' folder, not Cosmos Move itself. Samsung's own programs
/// are called "Galaxy…" too, so the folder counts and not the name.
pub fn galaxy_apps() -> Vec<(u32, PathBuf)> {
    let root = folder(Root::Suite);
    processes().into_iter().filter(|(pid, n)| *pid != std::process::id() && n.to_lowercase().starts_with("galaxy") && !n.to_lowercase().starts_with("galaxymove"))
        .filter_map(|(pid, _)| exe_of(pid).filter(|p| inside(p, &root)).map(|p| (pid, p))).collect()
}
pub fn shown_name(exe: &Path) -> String {
    match exe.file_stem().unwrap_or_default().to_string_lossy().as_ref() { "GalaxyVideo" => "Cosmos Studio".into(), "GalaxyChat" | "GalaxyAI" => "Cosmos AI".into(), n => n.replacen("Galaxy", "Cosmos ", 1) }
}

fn windows_of(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
            let x = &mut *(l.0 as *mut (u32, Vec<HWND>));
            if x.0 == pid { x.1.push(h); }
        }
        true.into()
    }
    let mut x = (pid, vec![]);
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut x as *mut _ as isize)); }
    x.1
}
/// A window you can see and work in (not a tray icon's, a tooltip or a bar).
pub fn main_window(pid: u32) -> bool {
    windows_of(pid).into_iter().any(|h| unsafe { IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0 })
}
/// Asks it to close, as the X does.
pub fn ask_to_close(pid: u32) { for h in windows_of(pid) { unsafe { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); } } }
/// Cosmos Update's background part has no window; it listens for this.
pub fn quit_update_checker() { unsafe { if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\GalaxyStudio.Update.TrayQuit")) { let _ = SetEvent(e); let _ = CloseHandle(e); } } }
pub fn end(pid: u32) {
    unsafe { if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) { let _ = TerminateProcess(p, 1); let _ = CloseHandle(p); } }
}
/// Is Cosmos Shell switched on for this Windows account?
pub fn galaxy_shell_on() -> bool { reg_get(HKEY_CURRENT_USER, r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell").is_some_and(|v| text(&v.1).contains("--shell")) }
pub fn ensure_shell() { if !runs("explorer.exe") { let _ = std::process::Command::new(env_dir("SystemRoot").join("explorer.exe")).spawn(); std::thread::sleep(Duration::from_secs(2)); } }

const RULE: &str = "Galaxy Move (only while it runs)";
fn event_name(pid: u32) -> HSTRING { HSTRING::from(format!("Local\\GalaxyMove.Firewall.{pid}")) }

/// Asks Windows (one admin question) to let the old laptop reach this one. The rule is for this
/// program and its two ports only, and is removed when Cosmos Move closes. False = declined.
pub fn allow_incoming() -> bool {
    unsafe {
        let pid = std::process::id();
        let Ok(ev) = CreateEventW(None, true, false, &event_name(pid)) else { return false };
        let (exe, args) = (HSTRING::from(std::env::current_exe().unwrap_or_default().as_os_str()), HSTRING::from(format!("--allow-incoming {pid}")));
        let mut i = SHELLEXECUTEINFOW { cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS, lpVerb: w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()), lpParameters: PCWSTR(args.as_ptr()), nShow: SW_HIDE.0, ..Default::default() };
        if ShellExecuteExW(&mut i).is_err() || i.hProcess.is_invalid() { let _ = CloseHandle(ev); return false; }
        let r = WaitForMultipleObjects(&[ev, i.hProcess], false, 30_000);
        let _ = CloseHandle(i.hProcess);
        let _ = CloseHandle(ev);
        r == WAIT_OBJECT_0
    }
}

/// The admin half of `allow_incoming`: adds the rules, waits for the app to close, removes them.
pub fn firewall_helper(pid: u32) {
    let netsh = env_dir("SystemRoot").join(r"System32\netsh.exe");
    let exe = std::env::current_exe().unwrap_or_default();
    let (name, program) = (format!("name={RULE}"), format!("program={}", exe.display()));
    let clean = || { run(&netsh, &["advfirewall", "firewall", "delete", "rule", &name], Duration::from_secs(20)); };
    unsafe {
        let Ok(parent) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return };
        clean();
        let mut ok = true;
        for (proto, port) in [("protocol=TCP", crate::proto::PORT), ("protocol=UDP", crate::proto::FIND_PORT)] {
            ok &= run(&netsh, &["advfirewall", "firewall", "add", "rule", &name, "dir=in", "action=allow", &program, proto, &format!("localport={port}"), "profile=any"], Duration::from_secs(20)) == Some(0);
        }
        if ok && let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, &event_name(pid)) { let _ = SetEvent(ev); let _ = CloseHandle(ev); }
        if ok { WaitForSingleObject(parent, INFINITE); }
        clean();
    }
}
