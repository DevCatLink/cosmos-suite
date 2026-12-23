//! `--npu-smoke [--out <name>]`: does this laptop's Hexagon v66 compute DSP run Qualcomm's v66
//! code? Qualcomm ships the v66 skels only in `hexagon-v66/unsigned/`, so the real question is
//! whether the cDSP accepts unsigned code (an unsigned PD) or only signed code, and whether that
//! depends on running elevated (a Surface Pro X, same SC8180X family, only worked "as administrator").
//!
//! Each probe runs in its own child process (`--npu-smoke-step <name>`): FastRPC fixes a process's
//! PD mode (signed/unsigned) at its first session, and a crash inside Qualcomm code must not take
//! the report down. Children print `@@NPU-PART@@{json}` after every sub-step and `@@NPU@@{json}` at
//! the end; the parent keeps the last one it saw, so even a crash shows how far it got.
//!
//! Nothing here changes Windows: it reads the DriverStore, sets environment variables for its own
//! process, loads DLLs from Cosmos Index's qnn folder and the FastRPC driver's libcdsprpc.dll, and
//! writes `npu-smoke*.json/txt` into `%LOCALAPPDATA%\GalaxyStudio\Index\`.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use windows::Win32::Foundation::HMODULE;

use crate::aee;

const CDSP_DOMAIN_ID: c_int = 3;
const DSPRPC_GET_DSP_INFO: u32 = 2;
const DSPRPC_CONTROL_UNSIGNED_MODULE: u32 = 2;
const STEP_TIMEOUT: Duration = Duration::from_secs(90);

/// The Qualcomm files `--install-models npu` puts into `Index\qnn` (QAIRT 2.41.0.251128).
pub const RUNTIME_FILES: &[(&str, bool)] = &[
    ("SNPE.dll", true), ("SnpeDspV66Stub.dll", true), ("libSnpeDspV66Skel.so", true),
    ("QnnDsp.dll", false), ("QnnDspV66Stub.dll", false), ("libQnnDspV66Skel.so", false),
    ("QnnDspV66CalculatorStub.dll", false), ("libCalculator_skel.so", false),
];

// ---------------------------------------------------------------------------------------------
// helpers

/// Partial results of one child step, re-printed after every change.
struct Rec(Map<String, Value>);

impl Rec {
    fn set(&mut self, k: &str, v: impl Into<Value>) {
        self.0.insert(k.into(), v.into());
        self.print("@@NPU-PART@@");
    }
    fn print(&self, tag: &str) {
        use std::io::Write;
        println!("{tag}{}", Value::Object(self.0.clone()));
        let _ = std::io::stdout().flush();
    }
}

fn load(p: &Path) -> Result<HMODULE, String> {
    use windows::Win32::System::LibraryLoader::*;
    unsafe { LoadLibraryExW(&windows::core::HSTRING::from(p.as_os_str()), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) }
        .map_err(|e| format!("LoadLibrary failed: {} (HRESULT {:#010x})", e.message().trim(), e.code().0 as u32))
}

/// Typed export lookup.
unsafe fn sym<T: Copy>(m: HMODULE, name: &str) -> Option<T> {
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<usize>());
    crate::sys::proc_address(m, name).map(|f| unsafe { std::mem::transmute_copy(&f) })
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() { return false; }
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(tok, TokenElevation, Some(&mut e as *mut _ as *mut c_void), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len).is_ok();
        let _ = CloseHandle(tok);
        ok && e.TokenIsElevated != 0
    }
}

/// (TokenElevationType: 1 default = UAC off or no split token, 2 full = elevated, 3 limited;
/// EnableLUA from the UAC policy, read-only).
fn elevation_details() -> (i32, Option<u32>) {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType};
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let t = unsafe {
        let mut tok = HANDLE::default();
        let mut ty = TOKEN_ELEVATION_TYPE(0);
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_ok() {
            let mut len = 0u32;
            let _ = GetTokenInformation(tok, TokenElevationType, Some(&mut ty as *mut _ as *mut c_void), 4, &mut len);
            let _ = CloseHandle(tok);
        }
        ty.0
    };
    let mut v = 0u32;
    let mut l = 4u32;
    let lua = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, windows::core::w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System"),
        windows::core::w!("EnableLUA"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut l)) }.is_ok().then_some(v);
    (t, lua)
}

/// No Windows error dialogs ("entry point not found" etc.) in the probes: loader errors become
/// return codes, crashes become exit codes the parent reports.
fn quiet_errors() {
    use windows::Win32::System::Diagnostics::Debug::*;
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX); }
}

fn last_os_error() -> Value {
    let e = std::io::Error::last_os_error();
    json!({ "code": e.raw_os_error(), "text": e.to_string() })
}

/// Exports of the FastRPC client library the driver ships.
pub fn cdsprpc_export_list() -> Vec<String> { cdsprpc_exports() }

fn cdsprpc_exports() -> Vec<String> {
    cdsprpc_path().and_then(|p| read_pe(&p)).map(|(pe, _)| pe.exports).unwrap_or_default()
}

/// FastRPC functions `dll` imports that this laptop's libcdsprpc.dll doesn't export (None: file missing).
pub fn unresolved_rpc_imports(dll: &Path, exports: &[String]) -> Option<Vec<String>> {
    let (pe, _) = read_pe(dll)?;
    let mut need: Vec<String> = Vec::new();
    for lib in ["libcdsprpc.dll", "libadsprpc.dll"] { need.extend(crate::pe::imports_from(&pe, lib).into_iter().map(str::to_string)); }
    Some(need.into_iter().filter(|f| !exports.contains(f)).collect())
}

fn os_build() -> String {
    use windows::Win32::System::Registry::*;
    let key = windows::core::w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    unsafe {
        let mut buf = [0u16; 128];
        let mut len = (buf.len() * 2) as u32;
        let build = if RegGetValueW(HKEY_LOCAL_MACHINE, key, windows::core::w!("CurrentBuild"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)).is_ok() {
            String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)])
        } else { "?".into() };
        let mut ubr = 0u32;
        let mut l = 4u32;
        let _ = RegGetValueW(HKEY_LOCAL_MACHINE, key, windows::core::w!("UBR"), RRF_RT_REG_DWORD, None, Some(&mut ubr as *mut _ as _), Some(&mut l));
        format!("{build}.{ubr}")
    }
}

fn sha256_short(p: &Path) -> Option<String> {
    use sha2::Digest;
    let b = std::fs::read(p).ok()?;
    Some(sha2::Sha256::digest(&b).iter().take(8).map(|x| format!("{x:02x}")).collect())
}

/// Where the FastRPC client library is: System32 if the driver put it there, else the DriverStore.
fn cdsprpc_path() -> Option<PathBuf> {
    let sys = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("libcdsprpc.dll");
    if sys.exists() { Some(sys) } else { crate::models::snpe::find_cdsprpc() }
}

/// DriverStore packages that look like Qualcomm DSP / FastRPC / subsystem packages.
fn dsp_driver_dirs() -> Vec<PathBuf> {
    let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("DriverStore").join("FileRepository");
    let Ok(rd) = std::fs::read_dir(&root) else { return vec![] };
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        n.starts_with("qc") && ["dsp", "rpc", "subsys", "hexagon", "nsp", "npu"].iter().any(|k| n.contains(k))
    }).collect();
    v.sort();
    v
}

/// Interesting files below those packages (depth ≤ 3): DSP-side libraries, shells, firmware.
fn dsp_inventory() -> (Vec<Value>, Vec<PathBuf>) {
    fn walk(d: &Path, depth: u32, out: &mut Vec<Value>, so_dirs: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { if depth < 3 { walk(&p, depth + 1, out, so_dirs); } continue; }
            let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let interesting = n.ends_with(".so") || n.contains(".so.") || n.ends_with(".mbn") || n.contains("shell") || n.contains("skel")
                || n.contains("fastrpc") || n.ends_with(".dll") || n.ends_with(".sys") || n.ends_with(".inf");
            if interesting && out.len() < 300 {
                out.push(json!({ "path": p.display().to_string(), "bytes": e.metadata().map(|m| m.len()).unwrap_or(0) }));
            }
            if (n.ends_with(".so") || n.contains(".so.") || n.contains("fastrpc_shell")) && !so_dirs.contains(&d.to_path_buf()) { so_dirs.push(d.to_path_buf()); }
        }
    }
    let mut out = Vec::new();
    let mut so_dirs = Vec::new();
    for d in dsp_driver_dirs() { walk(&d, 1, &mut out, &mut so_dirs); }
    let dd = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("drivers").join("DriverData");
    if let Ok(rd) = std::fs::read_dir(&dd) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n.contains("qualcomm") || n.contains("qc") { walk(&e.path(), 1, &mut out, &mut so_dirs); }
        }
    }
    (out, so_dirs)
}

/// Environment for every DSP probe: ADSP_LIBRARY_PATH/DSP_LIBRARY_PATH = "<qnn dir>;" (+ the
/// driver's DSP library folders for the "+sys" variants), the qnn folder on the DLL search path,
/// and libcdsprpc.dll preloaded by full path so the stubs bind to it.
/// The driver package's cDSP folder (the one holding `fastrpc_shell_3`, Samsung's signed DSP
/// libraries and the DSP-side libc++).
pub fn cdsp_driver_dir() -> Option<PathBuf> {
    dsp_inventory().1.into_iter().find(|d| d.join("fastrpc_shell_3").exists())
}

/// Environment for this laptop's (2020) FastRPC client. It looks for the PD shell with
/// fopen_with_env("SHELL_SO_PATH", …, "fastrpc_shell_3") and otherwise only under
/// %DriverData%\Qualcomm\fastRPC\cdsp\, which Samsung's driver package doesn't create; the shell
/// actually lives in the cDSP DriverStore package. Returns (ADSP_LIBRARY_PATH, SHELL_SO_PATH).
pub fn fastrpc_env(qnn: &Path, shell: bool) -> (String, Option<String>) {
    let cdsp = cdsp_driver_dir();
    let mut adsp = format!("{};", qnn.display());
    if let Some(d) = &cdsp { adsp.push_str(&format!("{};", d.display())); }
    let shell = if shell { cdsp.map(|d| format!("{0}\\;{0}", d.display())) } else { None };
    (adsp, shell)
}

static NO_SHELL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DRIVERDATA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The client's built-in default folder is ExpandEnvironmentStrings("%DriverData%") +
/// "\\Qualcomm\\fastRPC\\cdsp\\". `DriverData` is an ordinary environment variable, so for this one
/// process it can point at a mirror under Index\npu-driverdata (copies of the cDSP package's files
/// plus the qnn skels). Nothing outside Cosmos Index's folder is touched.
fn driverdata_mirror(rec: &mut Rec) {
    let root = crate::paths::data_dir().join("npu-driverdata");
    let cdsp = root.join("Qualcomm").join("fastRPC").join("cdsp");
    let _ = std::fs::create_dir_all(&cdsp);
    let mut copied = 0;
    let mut srcs: Vec<PathBuf> = Vec::new();
    if let Some(d) = cdsp_driver_dir() { srcs.extend(std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path())); }
    srcs.extend(std::fs::read_dir(crate::paths::qnn_dir()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "so")));
    for p in srcs {
        let Some(n) = p.file_name() else { continue };
        let dst = cdsp.join(n);
        if p.is_file() && (dst.exists() || std::fs::copy(&p, &dst).is_ok()) { copied += 1; }
    }
    unsafe { std::env::set_var("DriverData", &root); }
    rec.set("driverdata", json!({ "DriverData": root.display().to_string(), "files": copied }));
}

fn setup(rec: &mut Rec, with_sys: bool) -> Option<HMODULE> {
    let qnn = crate::paths::qnn_dir();
    let (mut adsp, shell) = fastrpc_env(&qnn, !NO_SHELL.load(std::sync::atomic::Ordering::Relaxed));
    if with_sys { for d in dsp_inventory().1 { let s = format!("{};", d.display()); if !adsp.contains(&s) { adsp.push_str(&s); } } }
    match &shell {
        Some(sh) => unsafe { std::env::set_var("SHELL_SO_PATH", sh) },
        None => unsafe { std::env::remove_var("SHELL_SO_PATH") },
    }
    rec.set("shell_so_path", json!(shell));
    if DRIVERDATA.load(std::sync::atomic::Ordering::Relaxed) { driverdata_mirror(rec); }
    let rpc = cdsprpc_path();
    let mut path = vec![qnn.display().to_string()];
    if let Some(d) = rpc.as_ref().and_then(|p| p.parent()) { path.push(d.display().to_string()); }
    path.push(std::env::var("PATH").unwrap_or_default());
    // SAFETY: single-threaded at this point (before any Qualcomm code runs).
    unsafe {
        std::env::set_var("ADSP_LIBRARY_PATH", &adsp);
        std::env::set_var("DSP_LIBRARY_PATH", &adsp);
        std::env::set_var("PATH", path.join(";"));
        let _ = windows::Win32::System::LibraryLoader::SetDllDirectoryW(&windows::core::HSTRING::from(qnn.as_os_str()));
    }
    rec.set("adsp_library_path", adsp);
    match &rpc {
        None => { rec.set("cdsprpc", json!({ "found": false, "error": "libcdsprpc.dll not found (System32 or DriverStore qcadsprpc*)" })); None }
        Some(p) => match load(p) {
            Ok(m) => { rec.set("cdsprpc", json!({ "found": true, "path": p.display().to_string(), "loaded": true })); Some(m) }
            Err(e) => { rec.set("cdsprpc", json!({ "found": true, "path": p.display().to_string(), "loaded": false, "error": e })); None }
        },
    }
}

type Ctl = unsafe extern "C" fn(u32, *mut c_void, u32) -> c_int;
type Open64 = unsafe extern "C" fn(*const c_char, *mut u64) -> c_int;
type Close64 = unsafe extern "C" fn(u64) -> c_int;

/// Ask FastRPC for an unsigned PD on the cDSP (must come before the first session is opened).
fn request_unsigned(rpc: HMODULE, rec: &mut Rec) -> bool {
    let Some(ctl) = (unsafe { sym::<Ctl>(rpc, "remote_session_control") }) else {
        rec.set("unsigned_pd_request", "libcdsprpc has no remote_session_control");
        return false;
    };
    #[repr(C)]
    struct Unsigned { domain: c_int, enable: c_int }
    let mut u = Unsigned { domain: CDSP_DOMAIN_ID, enable: 1 };
    let rc = unsafe { ctl(DSPRPC_CONTROL_UNSIGNED_MODULE, &mut u as *mut _ as *mut c_void, std::mem::size_of::<Unsigned>() as u32) };
    rec.set("unsigned_pd_request", json!({ "rc": rc, "meaning": aee::decode(rc as i64) }));
    rc == 0
}

/// Entry-point prefix of the calculator stub (`<p>_open` + `<p>_sum`), and whether it is the
/// handle64 flavour (has `_open`) or the legacy one (only `_sum`).
fn calc_prefix(exports: &[String]) -> Option<(String, bool)> {
    for e in exports {
        if let Some(p) = e.strip_suffix("_open") && exports.iter().any(|x| *x == format!("{p}_sum")) { return Some((p.to_string(), true)); }
    }
    exports.iter().find_map(|e| e.strip_suffix("_sum").map(|p| (p.to_string(), false)))
}

fn read_pe(p: &Path) -> Option<(crate::pe::Pe, Vec<u8>)> {
    let b = std::fs::read(p).ok()?;
    Some((crate::pe::parse(&b).ok()?, b))
}

/// FastRPC URIs to try opening directly: the calculator skel and every `file:///…` URI compiled
/// into Qualcomm's stubs (SNPE's and QNN's), each on the compute DSP.
fn candidate_uris() -> Vec<(String, String)> {
    let qnn = crate::paths::qnn_dir();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |src: &str, uri: String| {
        let uri = if uri.contains("_dom=") { uri } else { format!("{uri}&_dom=cdsp") };
        if !out.iter().any(|(_, u)| *u == uri) { out.push((src.to_string(), uri)); }
    };
    let prefix = read_pe(&qnn.join("QnnDspV66CalculatorStub.dll")).and_then(|(pe, _)| calc_prefix(&pe.exports)).map(|p| p.0).unwrap_or_else(|| "calculator".into());
    add("calculator", format!("file:///libCalculator_skel.so?{prefix}_skel_handle_invoke&_modver=1.0"));
    for stub in ["QnnDspV66CalculatorStub.dll", "SnpeDspV66Stub.dll", "QnnDspV66Stub.dll"] {
        if let Some((_, b)) = read_pe(&qnn.join(stub)) {
            for s in crate::pe::strings_with(&b, "file:///") {
                let Some(i) = s.find("file:///") else { continue };
                let u = s[i..].to_string();
                if !u.contains('%') && u.contains('?') { add(stub, u); }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// child steps

fn step_env(rec: &mut Rec) {
    rec.set("elevated", is_elevated());
    let (ty, lua) = elevation_details();
    rec.set("elevation_type", match ty { 1 => "default (UAC off, or no split token)", 2 => "full (elevated)", 3 => "limited (normal user)", _ => "unknown" });
    rec.set("uac_enable_lua", json!(lua));
    rec.set("windows_build", os_build());
    rec.set("galaxy_index", env!("CARGO_PKG_VERSION"));
    let qnn = crate::paths::qnn_dir();
    let files: Vec<Value> = std::fs::read_dir(&qnn).map(|rd| rd.flatten().filter(|e| e.path().is_file()).map(|e| json!({
        "name": e.file_name().to_string_lossy(), "bytes": e.metadata().map(|m| m.len()).unwrap_or(0), "sha256_64": sha256_short(&e.path()) })).collect()).unwrap_or_default();
    rec.set("qnn_dir", qnn.display().to_string());
    rec.set("qnn_files", files);
    let missing: Vec<&str> = RUNTIME_FILES.iter().filter(|(f, _)| !qnn.join(f).exists()).map(|(f, _)| *f).collect();
    rec.set("missing", json!(missing));
    rec.set("required_present", RUNTIME_FILES.iter().filter(|(_, req)| *req).all(|(f, _)| qnn.join(f).exists()));
    rec.set("dlc", json!({ "path": crate::models::snpe::dlc().display().to_string(), "present": crate::models::snpe::dlc().exists() }));
    let rpc = setup(rec, false);
    // what the driver's FastRPC client offers
    if let Some(p) = cdsprpc_path() && let Some((pe, _)) = read_pe(&p) {
        let ex: Vec<&String> = pe.exports.iter().filter(|e| ["remote", "fastrpc", "rpcmem", "dspqueue", "session"].iter().any(|k| e.to_lowercase().contains(k))).collect();
        rec.set("cdsprpc_exports", json!(ex));
        rec.set("cdsprpc_imports", json!(pe.imports));
    }
    let _ = rpc;
    // dependencies of every Qualcomm DLL (catches a missing Visual C++ runtime)
    let mut deps = Map::new();
    let rpc_dir = cdsprpc_path().and_then(|p| p.parent().map(Path::to_path_buf));
    for (f, _) in RUNTIME_FILES.iter().filter(|(f, _)| f.ends_with(".dll")) {
        let Some((pe, b)) = read_pe(&qnn.join(f)) else { continue };
        let mut list = Vec::new();
        for imp in &pe.imports {
            let name = imp.trim_end_matches(" (delay-load)");
            let low = name.to_lowercase();
            let status = if low.starts_with("api-ms-") || low.starts_with("ext-ms-") { "api set".to_string() }
                else if qnn.join(name).exists() { "qnn folder".into() }
                else if rpc_dir.as_ref().is_some_and(|d| d.join(name).exists()) { "driver folder".into() }
                else {
                    use windows::Win32::System::LibraryLoader::*;
                    match unsafe { LoadLibraryExW(&windows::core::HSTRING::from(name), None, LOAD_LIBRARY_AS_DATAFILE) } {
                        Ok(m) => { unsafe { let _ = windows::Win32::Foundation::FreeLibrary(m); } "found".into() }
                        Err(_) => "MISSING".into(),
                    }
                };
            list.push(json!({ "dll": imp, "status": status }));
        }
        let mut entry = json!({ "machine": format!("{:#06x}", pe.machine), "imports": list, "export_count": pe.exports.len() });
        if f.contains("Stub") || *f == "QnnDsp.dll" {
            entry["exports"] = json!(pe.exports.iter().take(60).collect::<Vec<_>>());
            entry["uris"] = json!(crate::pe::strings_with(&b, "file:///").into_iter().take(20).collect::<Vec<_>>());
            entry["skel_strings"] = json!(crate::pe::strings_with(&b, "skel").into_iter().take(20).collect::<Vec<_>>());
        }
        if *f == "SNPE.dll" {
            entry["exports"] = json!(pe.exports.iter().filter(|e| ["Runtime", "Version", "Logging", "PlatformConfig", "LastError"].iter().any(|k| e.contains(k))).take(60).collect::<Vec<_>>());
        }
        deps.insert(f.to_string(), entry);
    }
    let ex = cdsprpc_exports();
    let mut compat = Map::new();
    for f in ["SnpeDspV66Stub.dll", "QnnDspV66Stub.dll", "QnnDspV66CalculatorStub.dll"] {
        if let Some(u) = unresolved_rpc_imports(&qnn.join(f), &ex) { compat.insert(f.into(), json!({ "missing_in_libcdsprpc": u })); }
    }
    rec.set("stub_vs_libcdsprpc", Value::Object(compat));
    rec.set("cdsprpc_all_exports", json!(ex));
    if let Some(p) = cdsprpc_path() && let Ok(b) = std::fs::read(&p) {
        let mut st: Vec<String> = Vec::new();
        for k in ["path", "librar", "_dom", "shell", "\\\\.\\", "file:", "guest", "staticpd", "unsigned"] {
            for x in crate::pe::strings_with(&b, k) { if !st.contains(&x) && st.len() < 80 { st.push(x); } }
        }
        rec.set("cdsprpc_strings", json!(st));
    }
    let missing_deps: Vec<String> = deps.iter().flat_map(|(f, v)| v["imports"].as_array().cloned().unwrap_or_default().into_iter()
        .filter(|i| i["status"] == "MISSING").map(move |i| format!("{f} needs {}", i["dll"].as_str().unwrap_or("")))).collect();
    rec.set("dll_deps", Value::Object(deps));
    rec.set("missing_dependencies", json!(missing_deps));
    let (inv, so_dirs) = dsp_inventory();
    rec.set("driver_packages", json!(dsp_driver_dirs().iter().map(|d| d.file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>()));
    rec.set("driver_files", json!(inv));
    rec.set("dsp_lib_dirs", json!(so_dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>()));
    rec.set("uri_candidates", json!(candidate_uris().iter().map(|(s, u)| json!({ "from": s, "uri": u })).collect::<Vec<_>>()));
}

fn step_caps(rec: &mut Rec) {
    let Some(rpc) = setup(rec, false) else { return };
    let Some(ctl) = (unsafe { sym::<Ctl>(rpc, "remote_handle_control") }) else { rec.set("error", "libcdsprpc has no remote_handle_control"); return };
    #[repr(C)]
    struct Cap { domain: u32, attr: u32, cap: u32 }
    const NAMES: &[(u32, &str)] = &[(0, "DOMAIN_SUPPORT"), (1, "UNSIGNED_PD_SUPPORT"), (2, "HVX_SUPPORT_64B"), (3, "HVX_SUPPORT_128B"), (4, "VTCM_PAGE"),
        (5, "VTCM_COUNT"), (6, "ARCH_VER"), (7, "HMX_SUPPORT_DEPTH"), (8, "HMX_SUPPORT_SPATIAL"), (9, "ASYNC_FASTRPC_SUPPORT"),
        (10, "STATUS_NOTIFICATION_SUPPORT"), (11, "MCID_MULTICAST"), (14, "DSP_IMAGE_CONFIG")];
    let mut caps = Map::new();
    for (id, name) in NAMES {
        let mut c = Cap { domain: CDSP_DOMAIN_ID as u32, attr: *id, cap: 0xFFFF_FFFF };
        let rc = unsafe { ctl(DSPRPC_GET_DSP_INFO, &mut c as *mut _ as *mut c_void, std::mem::size_of::<Cap>() as u32) };
        caps.insert(name.to_string(), if rc == 0 { json!({ "value": c.cap, "hex": format!("{:#x}", c.cap) }) } else { json!({ "rc": rc, "meaning": aee::decode(rc as i64) }) });
        rec.set("cdsp_caps", Value::Object(caps.clone()));
    }
}

/// Can this process open the FastRPC driver's device nodes at all (what libcdsprpc does first)?
fn step_dev(rec: &mut Rec) {
    use windows::Win32::Storage::FileSystem::*;
    let mut out = Map::new();
    for d in ["cdsprpc-smd", "adsprpc-smd", "sdsprpc-smd", "mdsprpc-smd"] {
        let path = format!("\\\\.\\Dsp\\{d}");
        let c = CString::new(path.clone()).unwrap();
        let r = unsafe { CreateFileA(windows::core::PCSTR(c.as_ptr() as _), 0xC000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) };
        let v = match r {
            Ok(h) => { unsafe { let _ = windows::Win32::Foundation::CloseHandle(h); } json!({ "open": true }) }
            Err(e) => json!({ "open": false, "error": format!("{} ({:#010x})", e.message().trim(), e.code().0 as u32) }),
        };
        out.insert(path, v);
        rec.set("devices", Value::Object(out.clone()));
    }
}

/// Control: open Qualcomm-signed skels that Samsung's driver package installs for the cDSP. If these
/// open, FastRPC itself works and any failure with Qualcomm's SDK skels is about them (signature/path).
fn control_uris() -> Vec<(String, String, bool)> {
    let mut v = Vec::new();
    for x in ["benchmark", "sysmonquery"] {
        v.push((format!("oem lib{x}_skel (handle64, _dom=cdsp)"), format!("file:///lib{x}_skel.so?{x}_skel_handle_invoke&_modver=1.0&_dom=cdsp"), true));
        v.push((format!("oem lib{x}_skel (handle64, no _dom)"), format!("file:///lib{x}_skel.so?{x}_skel_handle_invoke&_modver=1.0"), true));
        v.push((format!("oem lib{x}_skel (legacy handle)"), format!("file:///lib{x}_skel.so?{x}_skel_invoke&_modver=1.0"), false));
    }
    v.push(("sdk libCalculator_skel (legacy handle)".into(), "file:///libCalculator_skel.so?Calculator_skel_invoke&_modver=1.0".into(), false));
    v.push(("sdk libCalculator_skel (handle64, no _dom)".into(), "file:///libCalculator_skel.so?Calculator_skel_handle_invoke&_modver=1.0".into(), true));
    v
}

fn step_rpc(rec: &mut Rec, unsigned: bool, with_sys: bool) {
    let Some(rpc) = setup(rec, with_sys) else { return };
    rec.set("mode", if unsigned { "unsigned PD requested" } else { "default (signed) PD" });
    if unsigned { request_unsigned(rpc, rec); }
    let (Some(open), Some(close)) = (unsafe { sym::<Open64>(rpc, "remote_handle64_open") }, unsafe { sym::<Close64>(rpc, "remote_handle64_close") }) else {
        rec.set("error", "libcdsprpc has no remote_handle64_open/close");
        return;
    };
    // 1) open skels directly through FastRPC: this is where the DSP loads (or refuses) them.
    //    The OEM-signed skels from Samsung's driver package come first as the control.
    type OpenL = unsafe extern "C" fn(*const c_char, *mut u32) -> c_int;
    type CloseL = unsafe extern "C" fn(u32) -> c_int;
    let legacy = unsafe { (sym::<OpenL>(rpc, "remote_handle_open"), sym::<CloseL>(rpc, "remote_handle_close")) };
    let mut list: Vec<(String, String, bool)> = control_uris();
    list.extend(candidate_uris().into_iter().map(|(s, u)| (s, u, true)));
    let mut opens = Vec::new();
    for (src, uri, h64) in list {
        let c = CString::new(uri.clone()).unwrap();
        let t = Instant::now();
        unsafe { windows::Win32::Foundation::SetLastError(windows::Win32::Foundation::WIN32_ERROR(0)); }
        let (rc, close_rc) = if h64 {
            let mut h = 0u64;
            let rc = unsafe { open(c.as_ptr(), &mut h) };
            (rc, if rc == 0 { Some(unsafe { close(h) }) } else { None })
        } else if let (Some(o), Some(cl)) = legacy {
            let mut h = 0u32;
            let rc = unsafe { o(c.as_ptr(), &mut h) };
            (rc, if rc == 0 { Some(unsafe { cl(h) }) } else { None })
        } else { continue };
        let os = last_os_error();
        let ms = t.elapsed().as_millis() as u64;
        opens.push(json!({ "from": src, "uri": uri, "rc": rc, "rc_hex": format!("{:#010x}", rc as u32), "meaning": aee::decode(rc as i64), "name": aee::name(rc as i64),
            "ms": ms, "close_rc": close_rc, "win32_last_error": os }));
        rec.set("opens", json!(opens.clone()));
    }
    // 2) the calculator through Qualcomm's own stub: sum(1..=10) must be 55
    let qnn = crate::paths::qnn_dir();
    let stub = qnn.join("QnnDspV66CalculatorStub.dll");
    let Some((pe, _)) = read_pe(&stub) else { rec.set("calc", json!({ "error": "QnnDspV66CalculatorStub.dll missing" })); return };
    if let Some(u) = unresolved_rpc_imports(&stub, &cdsprpc_exports()) && !u.is_empty() {
        rec.set("calc", json!({ "error": format!("not loaded: it needs {} from libcdsprpc.dll, which this laptop's (older) FastRPC library doesn't have", u.join(", ")) }));
        return;
    }
    let m = match load(&stub) { Ok(m) => m, Err(e) => { rec.set("calc", json!({ "error": e })); return } };
    let vec: Vec<i32> = (1..=10).collect();
    let mut res: i64 = -1;
    match calc_prefix(&pe.exports) {
        Some((p, true)) => {
            type COpen = unsafe extern "C" fn(*const c_char, *mut u64) -> c_int;
            type CSum = unsafe extern "C" fn(u64, *const i32, c_int, *mut i64) -> c_int;
            type CClose = unsafe extern "C" fn(u64) -> c_int;
            let (Some(o), Some(s), Some(c)) = (unsafe { sym::<COpen>(m, &format!("{p}_open")) }, unsafe { sym::<CSum>(m, &format!("{p}_sum")) }, unsafe { sym::<CClose>(m, &format!("{p}_close")) }) else {
                rec.set("calc", json!({ "error": "stub exports incomplete", "exports": pe.exports })); return;
            };
            let uri = format!("file:///libCalculator_skel.so?{p}_skel_handle_invoke&_modver=1.0&_dom=cdsp");
            let cu = CString::new(uri.clone()).unwrap();
            let mut h = 0u64;
            let rc_open = unsafe { o(cu.as_ptr(), &mut h) };
            rec.set("calc", json!({ "api": "handle64", "prefix": p, "uri": uri, "open_rc": rc_open, "open": aee::decode(rc_open as i64) }));
            if rc_open == 0 {
                let rc = unsafe { s(h, vec.as_ptr(), vec.len() as c_int, &mut res) };
                let rc_close = unsafe { c(h) };
                rec.set("calc", json!({ "api": "handle64", "prefix": p, "uri": uri, "open_rc": 0, "sum_rc": rc, "sum": aee::decode(rc as i64),
                    "result": res, "expected": 55, "ok": rc == 0 && res == 55, "close_rc": rc_close }));
            }
        }
        Some((p, false)) => {
            type LSum = unsafe extern "C" fn(*const i32, c_int, *mut i64) -> c_int;
            let Some(s) = (unsafe { sym::<LSum>(m, &format!("{p}_sum")) }) else { return };
            let rc = unsafe { s(vec.as_ptr(), vec.len() as c_int, &mut res) };
            rec.set("calc", json!({ "api": "legacy", "prefix": p, "sum_rc": rc, "sum": aee::decode(rc as i64), "result": res, "expected": 55, "ok": rc == 0 && res == 55 }));
        }
        None => rec.set("calc", json!({ "error": "no calculator entry points", "exports": pe.exports })),
    }
}

fn snpe_load(rec: &mut Rec) -> Option<HMODULE> {
    let p = crate::paths::qnn_dir().join("SNPE.dll");
    match load(&p) {
        Ok(m) => {
            unsafe {
                type V = unsafe extern "C" fn() -> *mut c_void;
                type S = unsafe extern "C" fn(*mut c_void) -> *const c_char;
                if let (Some(gv), Some(ts)) = (sym::<V>(m, "Snpe_Util_GetLibraryVersion"), sym::<S>(m, "Snpe_DlVersion_ToString")) {
                    let h = gv();
                    if !h.is_null() { rec.set("snpe_version", cstr(ts(h))); }
                }
            }
            Some(m)
        }
        Err(e) => { rec.set("snpe_dll", json!({ "loaded": false, "error": e })); None }
    }
}

fn snpe_last_error(m: HMODULE) -> String {
    type E = unsafe extern "C" fn() -> *const c_char;
    unsafe { sym::<E>(m, "Snpe_ErrorHandling_GetLastErrorString").map(|f| cstr(f())).unwrap_or_default() }
}

/// SNPE's own DSP check. `option`: None = plain IsRuntimeAvailable, Some(k) = CheckOption
/// (0 normal, 1 basic, 2 unsigned PD). Runtime 2 = DSP (fixed point), 5 = AIP (HTA + HVX).
fn step_snpe(rec: &mut Rec, option: Option<c_int>, log: bool) {
    let Some(rpc) = setup(rec, false) else { return };
    let _ = rpc;
    if let Some(u) = unresolved_rpc_imports(&crate::paths::qnn_dir().join("SnpeDspV66Stub.dll"), &cdsprpc_exports()) && !u.is_empty() {
        rec.set("stub_note", format!("SnpeDspV66Stub.dll needs {} from libcdsprpc.dll, which is missing here, so SNPE can't reach the DSP", u.join(", ")));
    }
    let Some(m) = snpe_load(rec) else { return };
    if log {
        type L = unsafe extern "C" fn(c_int, *const c_char) -> c_int;
        let dir = crate::paths::data_dir().join("npu-logs");
        let _ = std::fs::create_dir_all(&dir);
        if let Some(f) = unsafe { sym::<L>(m, "Snpe_Util_InitializeLoggingPath") } {
            let c = CString::new(dir.display().to_string()).unwrap();
            let rc = unsafe { f(4, c.as_ptr()) };
            rec.set("snpe_logging", json!({ "dir": dir.display().to_string(), "rc": rc }));
        }
    }
    type A = unsafe extern "C" fn(c_int) -> c_int;
    type AO = unsafe extern "C" fn(c_int, c_int) -> c_int;
    let mut out = Map::new();
    for (rt, name) in [(2, "dsp"), (5, "aip_hta")] {
        let t = Instant::now();
        let r = unsafe {
            match option {
                None => sym::<A>(m, "Snpe_Util_IsRuntimeAvailable").map(|f| f(rt)),
                Some(k) => sym::<AO>(m, "Snpe_Util_IsRuntimeAvailableCheckOption").map(|f| f(rt, k)),
            }
        };
        out.insert(name.into(), json!({ "available": r.map(|v| v != 0), "ms": t.elapsed().as_millis() as u64, "last_error": snpe_last_error(m) }));
        rec.set("snpe", Value::Object(out.clone()));
    }
    rec.set("dsp_available", out["dsp"]["available"].as_bool() == Some(true));
    if log {
        let dir = crate::paths::data_dir().join("npu-logs");
        let mut tail = Vec::new();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if let Ok(t) = std::fs::read_to_string(e.path()) {
                let lines: Vec<&str> = t.lines().collect();
                tail.push(json!({ "file": e.file_name().to_string_lossy(), "tail": lines[lines.len().saturating_sub(40)..].join("\n") }));
            }
        }
        rec.set("snpe_log", json!(tail));
    }
}

// QNN (legacy DSP backend, QnnDsp.dll) --------------------------------------------------------

static QNN_LOG: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

unsafe extern "C" fn qnn_log_cb(fmt: *const c_char, level: u32, _ts: u64, args: *mut c_void) {
    // va_list is a plain pointer on Windows ARM64: format with the UCRT's vsprintf core.
    type Vs = unsafe extern "C" fn(u64, *mut c_char, usize, *const c_char, *mut c_void, *mut c_void) -> c_int;
    static VS: std::sync::OnceLock<Option<Vs>> = std::sync::OnceLock::new();
    let vs = *VS.get_or_init(|| {
        let m = crate::sys::load_library(Path::new("ucrtbase.dll")).or_else(|| {
            let sys = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("ucrtbase.dll");
            crate::sys::load_library(&sys)
        })?;
        unsafe { sym::<Vs>(m, "__stdio_common_vsprintf") }
    });
    let mut buf = [0u8; 1024];
    let text = match vs {
        Some(f) => unsafe {
            let n = f(2, buf.as_mut_ptr() as *mut c_char, buf.len(), fmt, std::ptr::null_mut(), args);
            String::from_utf8_lossy(&buf[..(n.max(0) as usize).min(buf.len() - 1)]).into_owned()
        },
        None => unsafe { cstr(fmt) },
    };
    if let Ok(mut l) = QNN_LOG.lock() && l.len() < 200 { l.push(format!("[{level}] {}", text.trim_end())); }
}

fn qnn_err(e: u64) -> String {
    let c = e & 0xFFFF;
    let n = match c {
        0 => "QNN_SUCCESS", 1000 => "COMMON_ERROR_NOT_SUPPORTED", 1002 => "COMMON_ERROR_MEM_ALLOC", 1003 => "COMMON_ERROR_SYSTEM",
        1004 => "COMMON_ERROR_INVALID_ARGUMENT", 1005 => "COMMON_ERROR_OPERATION_NOT_PERMITTED", 1006 => "COMMON_ERROR_PLATFORM_NOT_SUPPORTED",
        1007 => "COMMON_ERROR_SYSTEM_COMMUNICATION (DSP unreachable / skel refused)", 1008 => "COMMON_ERROR_INCOMPATIBLE_BINARIES",
        1009 => "COMMON_ERROR_LOADING_BINARIES (stub/skel failed to load)", 1010 => "COMMON_ERROR_RESOURCE_UNAVAILABLE", 1100 => "COMMON_ERROR_GENERAL",
        4000 => "BACKEND_ERROR_CANNOT_INITIALIZE", 4002 => "BACKEND_ERROR_TERMINATE_FAILED", 4003 => "BACKEND_ERROR_NOT_SUPPORTED",
        4004 => "BACKEND_ERROR_INVALID_ARGUMENT", 4011 => "BACKEND_ERROR_INVALID_HANDLE", 4012 => "BACKEND_ERROR_INVALID_CONFIG",
        5000..=5999 => "CONTEXT error", 14000 => "DEVICE_ERROR_INVALID_HANDLE", 14001 => "DEVICE_ERROR_INVALID_CONFIG",
        14002 => "DEVICE_ERROR_HARDWARE_UNAVAILABLE", 14003 => "DEVICE_ERROR_ASSOCIATED_TO_CONTEXT",
        _ => "unknown",
    };
    format!("{c} {n}")
}

fn step_qnn(rec: &mut Rec, unsigned: bool) {
    let Some(rpc) = setup(rec, false) else { return };
    if unsigned { request_unsigned(rpc, rec); }
    if let Some(u) = unresolved_rpc_imports(&crate::paths::qnn_dir().join("QnnDspV66Stub.dll"), &cdsprpc_exports()) && !u.is_empty() {
        rec.set("error", format!("skipped: QnnDspV66Stub.dll needs {} from libcdsprpc.dll, which this laptop's FastRPC library doesn't have (QNN would crash)", u.join(", ")));
        return;
    }
    let p = crate::paths::qnn_dir().join("QnnDsp.dll");
    let m = match load(&p) { Ok(m) => m, Err(e) => { rec.set("qnn_dll", json!({ "loaded": false, "error": e })); return } };
    type GetProviders = unsafe extern "C" fn(*mut *const *const u8, *mut u32) -> u64;
    let Some(gp) = (unsafe { sym::<GetProviders>(m, "QnnInterface_getProviders") }) else { rec.set("error", "QnnDsp.dll has no QnnInterface_getProviders"); return };
    let mut list: *const *const u8 = std::ptr::null();
    let mut n = 0u32;
    let rc = unsafe { gp(&mut list, &mut n) };
    if rc != 0 || n == 0 || list.is_null() { rec.set("providers", json!({ "rc": qnn_err(rc), "count": n })); return; }
    // QnnInterface_t: u32 backendId; const char* providerName; Qnn_ApiVersion_t (6 × u32); fn table
    let iface = unsafe { *list };
    let (backend_id, name, api) = unsafe {
        let api = std::slice::from_raw_parts(iface.add(16) as *const u32, 6).to_vec();
        (*(iface as *const u32), cstr(*(iface.add(8) as *const *const c_char)), api)
    };
    rec.set("provider", json!({ "backend_id": backend_id, "name": name, "core_api": format!("{}.{}.{}", api[0], api[1], api[2]), "backend_api": format!("{}.{}.{}", api[3], api[4], api[5]) }));
    let f = |i: usize| unsafe { *(iface.add(40) as *const *const c_void).add(i) };
    // Verify the table layout: entry 3 must be backendGetApiVersion and return the same version.
    type GetVer = unsafe extern "C" fn(*mut u32) -> u64;
    let mut v = [0u32; 6];
    if f(3).is_null() { rec.set("error", "interface entry 3 empty"); return; }
    let rcv = unsafe { std::mem::transmute::<*const c_void, GetVer>(f(3))(v.as_mut_ptr()) };
    if rcv != 0 || v.to_vec() != api { rec.set("error", format!("unknown QNN interface layout (entry 3 gave {v:?}, rc {rcv}); stopping before calling anything else")); return; }
    type BuildId = unsafe extern "C" fn(*mut *const c_char) -> u64;
    let mut id: *const c_char = std::ptr::null();
    if !f(4).is_null() && unsafe { std::mem::transmute::<*const c_void, BuildId>(f(4))(&mut id) } == 0 { rec.set("build_id", unsafe { cstr(id) }); }
    // Indices of QNN API ≥ 2.39 (QnnInterface.h): 1 backendCreate, 8 backendFree, 9 contextCreate,
    // 14 contextFree, 25 logCreate, 27 logFree, 40 deviceCreate, 43 deviceFree. Below 2.39 the later
    // entries moved, so only backend + context (entries < 16, stable) are used there.
    let modern = api[0] == 2 && api[1] >= 39;
    type LogCreate = unsafe extern "C" fn(unsafe extern "C" fn(*const c_char, u32, u64, *mut c_void), u32, *mut *mut c_void) -> u64;
    type Create3 = unsafe extern "C" fn(*mut c_void, *const c_void, *mut *mut c_void) -> u64;
    type CtxCreate = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, *mut *mut c_void) -> u64;
    type Free1 = unsafe extern "C" fn(*mut c_void) -> u64;
    type Free2 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u64;
    unsafe {
        let mut log: *mut c_void = std::ptr::null_mut();
        if modern && !f(25).is_null() {
            let rc = std::mem::transmute::<*const c_void, LogCreate>(f(25))(qnn_log_cb, 5, &mut log);
            rec.set("log_create", qnn_err(rc));
        }
        let mut be: *mut c_void = std::ptr::null_mut();
        let t = Instant::now();
        let rc = std::mem::transmute::<*const c_void, Create3>(f(1))(log, std::ptr::null(), &mut be);
        rec.set("backend_create", json!({ "rc": qnn_err(rc), "ms": t.elapsed().as_millis() as u64 }));
        let mut dev: *mut c_void = std::ptr::null_mut();
        if rc == 0 && modern && !f(40).is_null() {
            let rc = std::mem::transmute::<*const c_void, Create3>(f(40))(log, std::ptr::null(), &mut dev);
            rec.set("device_create", qnn_err(rc));
        }
        if rc == 0 {
            let mut ctx: *mut c_void = std::ptr::null_mut();
            let t = Instant::now();
            let rc = std::mem::transmute::<*const c_void, CtxCreate>(f(9))(be, dev, std::ptr::null(), &mut ctx);
            rec.set("context_create", json!({ "rc": qnn_err(rc), "ms": t.elapsed().as_millis() as u64 }));
            rec.set("dsp_ok", rc == 0);
            if rc == 0 { std::mem::transmute::<*const c_void, Free2>(f(14))(ctx, std::ptr::null_mut()); }
        }
        if !dev.is_null() { std::mem::transmute::<*const c_void, Free1>(f(43))(dev); }
        if !be.is_null() { std::mem::transmute::<*const c_void, Free1>(f(8))(be); }
        if let Ok(l) = QNN_LOG.lock() { rec.set("log", json!(l.clone())); }
        if !log.is_null() { std::mem::transmute::<*const c_void, Free1>(f(27))(log); }
    }
}

fn step_build(rec: &mut Rec, pd: crate::models::snpe::Pd, runtime: &str) {
    let Some(_) = setup(rec, false) else { return };
    match crate::models::snpe::smoke_build(runtime, pd) {
        Ok(v) => { rec.set("build", v); rec.set("dsp_ok", true); }
        Err(e) => rec.set("build", json!({ "error": e })),
    }
}

/// `--npu-smoke-step <name>`: one probe, in this (child) process.
pub fn step_main(name: &str) -> i32 {
    quiet_errors();
    let name = match name.strip_suffix("+driverdata") {
        Some(n) => { DRIVERDATA.store(true, std::sync::atomic::Ordering::Relaxed); n }
        None => name,
    };
    let name = match name.strip_suffix("+noshell") {
        Some(n) => { NO_SHELL.store(true, std::sync::atomic::Ordering::Relaxed); n }
        None => name,
    };
    let mut rec = Rec(Map::new());
    rec.set("step", name);
    if NO_SHELL.load(std::sync::atomic::Ordering::Relaxed) { rec.set("variant", "without SHELL_SO_PATH"); }
    if DRIVERDATA.load(std::sync::atomic::Ordering::Relaxed) { rec.set("variant", "DriverData mirror"); }
    use crate::models::snpe::Pd;
    match name {
        "env" => step_env(&mut rec),
        "caps" => step_caps(&mut rec),
        "dev" => step_dev(&mut rec),
        "rpc-signed" => step_rpc(&mut rec, false, false),
        "rpc-unsigned" => step_rpc(&mut rec, true, false),
        "rpc-unsigned+sys" => step_rpc(&mut rec, true, true),
        "rpc-signed+sys" => step_rpc(&mut rec, false, true),
        "snpe-default" => step_snpe(&mut rec, None, true),
        "snpe-signed" => step_snpe(&mut rec, Some(0), false),
        "snpe-unsigned" => step_snpe(&mut rec, Some(2), false),
        "qnn-signed" => step_qnn(&mut rec, false),
        "qnn-unsigned" => step_qnn(&mut rec, true),
        "build-dsp-unsigned" => step_build(&mut rec, Pd::Unsigned, "snpe-dsp"),
        "build-dsp-signed" => step_build(&mut rec, Pd::Signed, "snpe-dsp"),
        "build-aip-unsigned" => step_build(&mut rec, Pd::Unsigned, "snpe-aip"),
        _ => rec.set("error", "unknown step"),
    }
    rec.print("@@NPU@@");
    0
}

// ---------------------------------------------------------------------------------------------
// parent

fn exit_name(code: u32) -> &'static str {
    match code {
        0xC000_0005 => "access violation inside a DLL", 0xC000_0409 => "fail-fast / abort", 0xC000_0135 => "a DLL dependency is missing",
        0xC000_0139 => "entry point not found", 0xC000_007B => "bad image (wrong architecture)", 0xE06D_7363 => "unhandled C++ exception",
        0xC000_00FD => "stack overflow", 0x8000_0003 => "breakpoint", 0xC000_001D => "illegal instruction",
        _ => "",
    }
}

fn run_child(step: &str) -> Value {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    let exe = match std::env::current_exe() { Ok(e) => e, Err(e) => return json!({ "step": step, "error": e.to_string() }) };
    let child = std::process::Command::new(exe).args(["--npu-smoke-step", step])
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
        .creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).spawn();
    let mut child = match child { Ok(c) => c, Err(e) => return json!({ "step": step, "error": format!("couldn't start: {e}") }) };
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let to = std::thread::spawn(move || { let mut s = String::new(); let _ = so.read_to_string(&mut s); s });
    let te = std::thread::spawn(move || { let mut s = String::new(); let _ = se.read_to_string(&mut s); s });
    let t = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if t.elapsed() > STEP_TIMEOUT => { let _ = child.kill(); let _ = child.wait(); break None; }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break None,
        }
    };
    let out = to.join().unwrap_or_default();
    let err = te.join().unwrap_or_default();
    let last = |tag: &str| out.lines().rev().find_map(|l| l.strip_prefix(tag).and_then(|j| serde_json::from_str::<Value>(j).ok()));
    let mut v = last("@@NPU@@").unwrap_or_else(|| last("@@NPU-PART@@").unwrap_or_else(|| json!({ "step": step })));
    v["seconds"] = json!(crate::perf::round1(t.elapsed().as_secs_f64()));
    match status {
        None => { v["outcome"] = json!(format!("timed out after {} s (a DSP call hung); the step was stopped", STEP_TIMEOUT.as_secs())); }
        Some(s) => {
            let code = s.code().unwrap_or(-1) as u32;
            if out.contains("@@NPU@@") { v["outcome"] = json!("finished"); }
            else { v["outcome"] = json!(format!("crashed: exit code {code:#010x} {}", exit_name(code))); }
        }
    }
    let other: String = out.lines().filter(|l| !l.starts_with("@@NPU")).collect::<Vec<_>>().join("\n");
    let tail = |s: &str| { let s = s.trim(); if s.len() > 3000 { s[s.len() - 3000..].to_string() } else { s.to_string() } };
    if !err.trim().is_empty() { v["stderr"] = json!(tail(&err)); }
    if !other.trim().is_empty() { v["stdout"] = json!(tail(&other)); }
    v
}

fn calc_ok(s: &Value) -> bool { s["calc"]["ok"].as_bool() == Some(true) }
/// One of Qualcomm's SDK skels (not the OEM control skels) opened on the DSP.
fn opens_ok(s: &Value) -> bool { s["opens"].as_array().is_some_and(|a| a.iter().any(|o| o["rc"] == 0 && !o["from"].as_str().unwrap_or("").starts_with("oem"))) }
fn control_ok(s: &Value) -> bool { s["opens"].as_array().is_some_and(|a| a.iter().any(|o| o["rc"] == 0 && o["from"].as_str().unwrap_or("").starts_with("oem"))) }

/// One line per step for the console and the .txt report.
fn summarize(s: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(o) = s["outcome"].as_str() && o != "finished" { parts.push(o.to_string()); }
    if let Some(e) = s["error"].as_str() { parts.push(e.to_string()); }
    if s["cdsprpc"]["loaded"] == false { parts.push(format!("libcdsprpc: {}", s["cdsprpc"]["error"].as_str().unwrap_or("not loaded"))); }
    if let Some(u) = s["unsigned_pd_request"].get("meaning").and_then(Value::as_str) { parts.push(format!("unsigned-PD request: {u}")); }
    if let Some(a) = s["opens"].as_array() {
        for o in a { parts.push(format!("open [{}] → {} (win32 {})", o["from"].as_str().unwrap_or(""), o["meaning"].as_str().unwrap_or(""), o["win32_last_error"]["code"])); }
    }
    if s["calc"].is_object() {
        let c = &s["calc"];
        parts.push(if calc_ok(s) { "calculator sum(1..10) = 55 ON THE DSP".into() }
            else if let Some(e) = c["error"].as_str() { format!("calculator: {e}") }
            else { format!("calculator: open {} / sum {} (result {})", c["open"].as_str().unwrap_or("-"), c["sum"].as_str().unwrap_or("-"), c["result"]) });
    }
    if let Some(m) = s["snpe"].as_object() {
        for (k, v) in m { parts.push(format!("SNPE {k}: {} {}", match v["available"].as_bool() { Some(true) => "available", Some(false) => "NOT available", None => "check missing" }, v["last_error"].as_str().unwrap_or(""))); }
    }
    if let Some(e) = s["snpe_dll"]["error"].as_str() { parts.push(format!("SNPE.dll: {e}")); }
    if let Some(e) = s["qnn_dll"]["error"].as_str() { parts.push(format!("QnnDsp.dll: {e}")); }
    for k in ["backend_create", "device_create", "context_create"] {
        let v = &s[k];
        if let Some(r) = v.as_str().or_else(|| v["rc"].as_str()) { parts.push(format!("QNN {k}: {r}")); }
    }
    if let Some(c) = s["cdsp_caps"].as_object() {
        let g = |k: &str| c.get(k).and_then(|v| v["hex"].as_str().map(str::to_string).or_else(|| v["meaning"].as_str().map(|m| m.split(':').next().unwrap_or("").to_string()))).unwrap_or_default();
        parts.push(format!("cDSP: supported {}, unsigned PD {}, arch {}, HVX128 {}", g("DOMAIN_SUPPORT"), g("UNSIGNED_PD_SUPPORT"), g("ARCH_VER"), g("HVX_SUPPORT_128B")));
    }
    if let Some(b) = s["build"].as_object() {
        parts.push(match b.get("error") { Some(e) => format!("DLC build: {}", e.as_str().unwrap_or("")), None => format!("DLC built and ran: {} ms/image", b.get("ms_per_image").cloned().unwrap_or_default()) });
    }
    if let Some(d) = s["devices"].as_object() {
        for (k, v) in d { parts.push(format!("{k}: {}", if v["open"] == true { "opens".to_string() } else { v["error"].as_str().unwrap_or("").to_string() })); }
    }
    if let Some(n) = s["stub_note"].as_str() { parts.push(n.to_string()); }
    if s["step"] == "env" {
        parts.push(format!("elevated {} ({}), UAC EnableLUA {}, Windows {}, files missing: {}, missing DLL dependencies: {}", s["elevated"], s["elevation_type"].as_str().unwrap_or("?"),
            s["uac_enable_lua"], s["windows_build"].as_str().unwrap_or("?"), s["missing"], s["missing_dependencies"]));
        if let Some(c) = s["stub_vs_libcdsprpc"].as_object() {
            for (k, v) in c { if let Some(a) = v["missing_in_libcdsprpc"].as_array() && !a.is_empty() { parts.push(format!("{k} needs from libcdsprpc: {}", a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))); } }
        }
    }
    parts.join(" | ")
}

/// Verdict over all steps: (dsp works?, PD mode that worked, plain explanation).
fn verdict(env: &Value, steps: &Map<String, Value>, elevated: bool) -> (bool, Option<&'static str>, String) {
    let who = if elevated { "as administrator" } else { "as a normal user" };
    if env["required_present"] != true {
        return (false, None, format!("Qualcomm files missing in Index\\qnn ({}): run GalaxyIndex.exe --install-models npu --accept-qualcomm-licence.", env["missing"]));
    }
    if env["cdsprpc"]["loaded"] != true {
        return (false, None, format!("The FastRPC driver library (libcdsprpc.dll) didn't load: {}. The DSP can't be reached from Windows.", env["cdsprpc"]["error"].as_str().unwrap_or("not found")));
    }
    let worked = |k: &str| steps.get(k).is_some_and(|s| calc_ok(s) || opens_ok(s) || s["dsp_available"] == true || s["dsp_ok"] == true);
    for (k, pd) in [("build-dsp-unsigned", "unsigned"), ("rpc-unsigned", "unsigned"), ("rpc-unsigned+sys", "unsigned"), ("rpc-unsigned+driverdata", "unsigned"), ("snpe-unsigned", "unsigned"),
                    ("qnn-unsigned", "unsigned"), ("build-dsp-signed", "signed"), ("rpc-signed", "signed"), ("rpc-signed+sys", "signed"), ("rpc-signed+driverdata", "signed"),
                    ("snpe-signed", "signed"), ("snpe-default", "default"), ("qnn-signed", "signed")] {
        if worked(k) { return (true, Some(pd), format!("The Hexagon DSP ran Qualcomm's v66 code {who} ({pd} PD, step {k}). The DSP route is open: next is converting CLIP to a DLC.")); }
    }
    // collect the DSP's answers to "load this skel"
    let mut names: Vec<&str> = Vec::new();
    for s in steps.values() {
        for o in s["opens"].as_array().into_iter().flatten() { if let Some(n) = o["name"].as_str() { names.push(n); } }
        if let Some(rc) = s["calc"]["open_rc"].as_i64() && let Some(n) = aee::name(rc) { names.push(n); }
        if let Some(rc) = s["unsigned_pd_request"]["rc"].as_i64() && rc != 0 && let Some(n) = aee::name(rc) { names.push(n); }
    }
    let any = |l: &[&str]| names.iter().any(|n| l.contains(n));
    let control = steps.values().any(control_ok);
    let dev_ok = steps.get("dev").and_then(|d| d["devices"].as_object()).map(|d| d.iter().any(|(k, v)| k.contains("cdsprpc") && v["open"] == true));
    let stub_gap: Vec<String> = env["stub_vs_libcdsprpc"].as_object().map(|c| c.iter().filter_map(|(k, v)| {
        let a = v["missing_in_libcdsprpc"].as_array()?;
        (!a.is_empty()).then(|| format!("{k} needs {}", a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("/")))
    }).collect()).unwrap_or_default();
    let mut facts = Vec::new();
    if dev_ok == Some(false) { facts.push("the FastRPC device \\\\.\\Dsp\\cdsprpc-smd can't be opened".to_string()); }
    if control { facts.push("FastRPC works (Samsung's own signed DSP libraries open)".to_string()); }
    else if dev_ok == Some(true) { facts.push("the device opens, but even Samsung's own signed DSP libraries don't".to_string()); }
    if !stub_gap.is_empty() { facts.push(format!("Qualcomm's QAIRT stubs are newer than this laptop's FastRPC library ({})", stub_gap.join("; "))); }
    let crashed: Vec<&String> = steps.iter().filter(|(_, s)| s["outcome"].as_str().is_some_and(|o| o.starts_with("crashed") || o.starts_with("timed out"))).map(|(k, _)| k).collect();
    let why = if any(&["AEE_EUNSIGNEDMOD", "AEE_EINVALIDHASH", "AEE_EINVALIDSIGNATURE", "AEE_ENOROOTOFTRUST"]) {
        "the DSP's signature check refused Qualcomm's unsigned v66 skel (signed-only DSP image; Qualcomm publishes no signed v66 skel)"
    } else if any(&["AEE_EPRIVLEVEL", "AEE_ENOTALLOWED", "AEE_EBADPERMS"]) {
        "the driver refused this process the DSP (privilege level)"
    } else if any(&["AEE_EUNABLETOLOAD"]) {
        "the DSP couldn't load the skel (AEE_EUNABLETOLOAD: typical for unsigned code outside an unsigned PD, or the file not reachable via ADSP_LIBRARY_PATH)"
    } else if any(&["AEE_ENOSUCHFILE", "AEE_EFOPEN", "AEE_EINVALIDFILENAME", "AEE_ERESOURCENOTFOUND"]) {
        "the DSP's loader didn't find the skel file"
    } else if any(&["AEE_ERPC", "AEE_EINVALIDDEVICE", "AEE_ENOSUCHDEVICE", "AEE_ECONNREFUSED", "AEE_EIOCTL", "AEE_EBADDOMAIN", "AEE_EINVALIDDOMAIN"]) {
        "the FastRPC driver couldn't open a compute-DSP session"
    } else if any(&["AEE_EUNSUPPORTED", "AEE_EUNSUPPORTEDAPI"]) {
        "this DSP image/driver doesn't support the request (e.g. no unsigned PD)"
    } else if control && names.is_empty() {
        "FastRPC works, but the DSP refuses Qualcomm's SDK skels with a generic -1 (this old FastRPC library reports no detail); with only a signed shell (no fastrpc_shell_unsigned_3) that means the unsigned skels are refused"
    } else if !crashed.is_empty() {
        "Qualcomm's code crashed or hung (see the steps marked crashed)"
    } else {
        "no step succeeded; see the codes per step"
    };
    let mut codes: Vec<&str> = names.clone();
    codes.sort();
    codes.dedup();
    (false, None, format!("The DSP did not run Qualcomm's v66 code {who}: {why}. Codes seen: {}. Facts: {}.", if codes.is_empty() { "none".into() } else { codes.join(", ") },
        if facts.is_empty() { "-".into() } else { facts.join("; ") }))
}

/// `--npu-smoke [--out <stem>]`: run every probe, print the report, write `<stem>.json` + `<stem>.txt`.
pub fn run(stem: &str) -> i32 {
    let stem: String = stem.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    let stem = if stem.is_empty() { "npu-smoke".to_string() } else { stem };
    let elevated = is_elevated();
    let mut txt = vec![format!("Cosmos Index {} NPU smoke test ({})", env!("CARGO_PKG_VERSION"), if elevated { "elevated / administrator" } else { "normal user" })];
    println!("{}", txt[0]);
    let mut steps = Map::new();
    let run = |name: &str, txt: &mut Vec<String>, steps: &mut Map<String, Value>| {
        print!("  {name:<20} … ");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let v = run_child(name);
        let line = summarize(&v);
        println!("{line}");
        txt.push(format!("{name}: {line}"));
        steps.insert(name.to_string(), v);
    };
    quiet_errors();
    for s in ["env", "dev", "caps", "rpc-signed", "rpc-unsigned", "rpc-signed+driverdata", "rpc-unsigned+driverdata", "snpe-default", "snpe-unsigned", "snpe-signed", "qnn-unsigned", "qnn-signed"] { run(s, &mut txt, &mut steps); }
    let env = steps["env"].clone();
    // DSP-side system libraries from the driver may be needed by the skels: retry with them on the path
    let nothing_yet = !steps.values().any(|s| calc_ok(s) || opens_ok(s));
    if nothing_yet && env["dsp_lib_dirs"].as_array().is_some_and(|a| !a.is_empty()) {
        for s in ["rpc-unsigned+sys", "rpc-signed+sys"] { run(s, &mut txt, &mut steps); }
    }
    if crate::models::snpe::dlc().exists() {
        for s in ["build-dsp-unsigned", "build-dsp-signed", "build-aip-unsigned"] { run(s, &mut txt, &mut steps); }
    }
    let (ok, pd, why) = verdict(&env, &steps, elevated);
    txt.push(String::new());
    txt.push(format!("RESULT: {why}"));
    println!("\nRESULT: {why}");
    let report = json!({ "t": crate::sys::now_unix(), "galaxy_index": env!("CARGO_PKG_VERSION"), "elevated": elevated, "dsp_ok": ok, "pd": pd,
        "verdict": why, "steps": Value::Object(steps) });
    let dir = crate::paths::data_dir();
    let _ = std::fs::write(dir.join(format!("{stem}.json")), serde_json::to_string_pretty(&report).unwrap());
    let _ = std::fs::write(dir.join(format!("{stem}.txt")), txt.join("\r\n"));
    println!("Saved {}", dir.join(format!("{stem}.json")).display());
    if ok { 0 } else { 3 }
}

/// What the smoke tests found (normal run first): (DSP works for a normal user, PD that worked).
pub fn saved_result() -> Option<(bool, Option<String>)> {
    let v: Value = serde_json::from_slice(&std::fs::read(crate::paths::data_dir().join("npu-smoke.json")).ok()?).ok()?;
    Some((v["dsp_ok"].as_bool()?, v["pd"].as_str().map(str::to_string)))
}
