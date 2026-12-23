//! "Second screen" in the Control Center: Cosmos Display (a tablet as a second screen), which stays
//! its own program and reports in `Display\status.json`, and Windows' own Win+P choices for real
//! monitors.

use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------- Cosmos Display

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Tablet {
    pub id: String,
    pub name: String,
    /// "Galaxy Tab S9 · Wi-Fi", whatever of it is known.
    pub line: String,
    pub connected: bool,
    /// The one that shows the screen now.
    pub showing: bool,
}

/// Cosmos Display's `status.json` (0.2.7 and newer).
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Status {
    /// "off", "waiting", "starting" (tablet there, picture being set up), "connected" or "streaming".
    pub state: String,
    pub title: String,
    pub text: String,
    /// (text, it is an error)
    pub message: Option<(String, bool)>,
    pub tablets: Vec<Tablet>,
    pub mode: String,
    pub arrange: String,
    pub preset: String,
    pub input: bool,
    /// The driver "Extend" needs is missing; it can be installed from here; that is happening now.
    pub driver_missing: bool,
    pub driver_can_install: bool,
    pub driver_busy: bool,
    pub driver_url: String,
}

impl Status {
    /// The switch stands on "on": showing, or on the way there.
    pub fn on(&self) -> bool { matches!(self.state.as_str(), "waiting" | "starting" | "streaming") }
}

fn status_file() -> std::path::PathBuf { crate::config::suite_dir().join("Display").join("status.json") }

/// None: Cosmos Display is too old to report (or never ran since its update).
pub fn status() -> Option<Status> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(status_file()).ok()?).ok()?;
    // after a crash the file still says "running": only its process tells
    let alive = v["running"].as_bool().unwrap_or(false)
        && v["pid"].as_u64().and_then(|p| crate::tasks::process_path(p as u32)).is_some_and(|p| p.to_lowercase().ends_with("galaxydisplay.exe"));
    Some(parse(&v, alive))
}

fn parse(v: &serde_json::Value, alive: bool) -> Status {
    let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().trim().to_string();
    let state = match (alive, s(&v["state"]).as_str()) { (true, x @ ("waiting" | "starting" | "connected" | "streaming")) => x.to_string(), _ => "off".to_string() };
    let tablets = v["tablets"].as_array().into_iter().flatten().filter_map(|t| {
        let (id, name, model) = (s(&t["id"]), s(&t["name"]), s(&t["model"]));
        if !valid_id(&id) { return None; }
        let connected = alive && t["connected"].as_bool().unwrap_or(false);
        let link = match s(&t["link"]).to_lowercase().as_str() { "usb" => "USB".to_string(), "wifi" | "wi-fi" | "lan" => "Wi-Fi".to_string(), _ => s(&t["link"]) };
        let mut line: Vec<String> = Vec::new();
        if !model.is_empty() && model != name { line.push(model.clone()); }
        if connected && !link.is_empty() { line.push(link); }
        Some(Tablet { // one tablet at a time: the connected one is the one that shows
            showing: connected && matches!(state.as_str(), "starting" | "streaming"), connected, line: line.join(" · "), name: if name.is_empty() { if model.is_empty() { "Tablet".into() } else { model } } else { name }, id })
    }).collect();
    Status {
        // what a program that isn't running last said is out of date
        title: if alive { s(&v["title"]) } else { String::new() },
        text: if alive { s(&v["text"]) } else { String::new() },
        message: v["message"]["text"].as_str().filter(|t| alive && !t.trim().is_empty()).map(|t| (t.trim().to_string(), v["message"]["error"].as_bool().unwrap_or(false))),
        tablets, state,
        mode: s(&v["mode"]).to_lowercase(), arrange: s(&v["arrange"]).to_lowercase(), preset: s(&v["preset"]).to_lowercase(), input: v["input"].as_bool().unwrap_or(true),
        driver_missing: v["driver"].as_str() == Some("missing"),
        driver_can_install: v["driver_can_install"].as_bool().unwrap_or(false),
        driver_busy: alive && v["driver_busy"].as_bool().unwrap_or(false),
        driver_url: Some(s(&v["driver_url"])).filter(|u| u.starts_with("https://")).unwrap_or_default(),
    }
}

/// The id goes on a command line: only what an id is made of.
fn valid_id(id: &str) -> bool { !id.is_empty() && !id.starts_with('-') && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c)) }

/// Run Cosmos Display with these arguments (it hands them to the one that is running).
pub fn run(args: &str) {
    if let Some(e) = crate::config::sibling_exe("GalaxyDisplay") { crate::shell::run(&e.to_string_lossy(), args); }
}

/// Have Cosmos Display write a fresh status. A version without `--status` would open its window
/// instead, so the first time its version is read from the file.
pub fn refresh() {
    if status_file().exists() { return run("--status"); }
    let Some(exe) = crate::config::sibling_exe("GalaxyDisplay") else { return };
    std::thread::spawn(move || {
        let Ok(b) = std::fs::read(&exe) else { return };
        use galaxy_update::exe_version::{from_resource, from_text};
        if from_resource(&b).or_else(|| from_text("Display", &b)).is_some_and(|v| v == "0.2.7" || galaxy_update::version::newer(&v, "0.2.7")) { run("--status"); }
    });
}

// ------------------------------------------------------------------------------- Windows' monitors

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Topology { Internal, Clone, Extend, External }

/// The connected real monitors and how Windows uses them.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Monitors {
    /// Their names; empty where Windows knows none.
    pub names: Vec<String>,
    /// None while Windows can't say (a tablet's virtual screen is part of it, or a mix).
    pub now: Option<Topology>,
    /// A virtual screen (Cosmos Display extending to a tablet) is in use.
    pub tablet: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Path { src_adapter: [u32; 2], src_id: u32, src_mode: u32, src_status: u32, adapter: [u32; 2], id: u32, mode: u32, tech: i32, rotation: u32, scaling: u32, rate: [u32; 2], scan: u32, available: i32, status: u32, flags: u32 }
const _: () = assert!(size_of::<Path>() == 72);
/// DISPLAYCONFIG_MODE_INFO; nothing of it is read.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Mode([u8; 64]);
#[repr(C)]
struct TargetName { kind: u32, size: u32, adapter: [u32; 2], id: u32, flags: u32, tech: i32, edid: [u16; 2], connector: u32, name: [u16; 64], path: [u16; 128] }
const _: () = assert!(size_of::<TargetName>() == 420);

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(flags: u32, n_paths: *mut u32, paths: *mut Path, n_modes: *mut u32, modes: *mut Mode, topology: *mut i32) -> i32;
    fn SetDisplayConfig(n_paths: u32, paths: *const c_void, n_modes: u32, modes: *const c_void, flags: u32) -> i32;
    fn DisplayConfigGetDeviceInfo(p: *mut TargetName) -> i32;
}
const QDC_ALL_PATHS: u32 = 1;
const QDC_ONLY_ACTIVE_PATHS: u32 = 2;
const QDC_DATABASE_CURRENT: u32 = 4;
const SDC_APPLY: u32 = 0x80;
const PATH_ACTIVE: u32 = 1;

fn query(flags: u32) -> Option<(Vec<Path>, i32)> {
    // a monitor plugged in between the two calls makes the buffers too small: once more then
    for _ in 0..3 {
        let (mut np, mut nm, mut topo) = (0u32, 0u32, 0i32);
        unsafe {
            if GetDisplayConfigBufferSizes(flags, &mut np, &mut nm) != 0 { return None; }
            let mut paths = vec![Path::default(); np as usize];
            let mut modes = vec![Mode([0; 64]); nm as usize];
            let t = if flags & QDC_DATABASE_CURRENT != 0 { &mut topo as *mut i32 } else { std::ptr::null_mut() };
            match QueryDisplayConfig(flags, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), t) {
                0 => { paths.truncate(np as usize); return Some((paths, topo)); }
                122 => continue, // ERROR_INSUFFICIENT_BUFFER
                _ => return None,
            }
        }
    }
    None
}

/// 16 / 17 = indirect displays: virtual screens such as Cosmos Display's, and some USB docks. The
/// docks are real monitors, but Windows reports both the same way, so only the name tells.
fn is_virtual(tech: i32, name: &str) -> bool { tech == 17 || (tech == 16 && (name.is_empty() || ["galaxy", "virtual", "idd", "vdd", "mttvdd"].iter().any(|v| name.to_lowercase().contains(v)))) }

fn target_name(p: &Path) -> String {
    let mut t = TargetName { kind: 2, size: size_of::<TargetName>() as u32, adapter: p.adapter, id: p.id, flags: 0, tech: 0, edid: [0; 2], connector: 0, name: [0; 64], path: [0; 128] };
    if unsafe { DisplayConfigGetDeviceInfo(&mut t) } != 0 { return String::new(); }
    String::from_utf16_lossy(&t.name[..t.name.iter().position(|&c| c == 0).unwrap_or(64)]).trim().to_string()
}

pub fn monitors() -> Monitors {
    let mut m = Monitors::default();
    let mut seen: Vec<([u32; 2], u32)> = Vec::new();
    for p in query(QDC_ALL_PATHS).map(|q| q.0).unwrap_or_default() {
        if p.available == 0 || seen.contains(&(p.adapter, p.id)) { continue; }
        seen.push((p.adapter, p.id));
        let name = target_name(&p);
        if is_virtual(p.tech, &name) { continue; }
        // laptop panels: internal, LVDS, embedded DisplayPort, embedded UDI
        m.names.push(if matches!(p.tech, i32::MIN | 6 | 11 | 13) { "Built-in screen".into() } else { name });
    }
    m.tablet = query(QDC_ONLY_ACTIVE_PATHS).is_some_and(|q| q.0.iter().any(|p| p.flags & PATH_ACTIVE != 0 && is_virtual(p.tech, &target_name(p))));
    if !m.tablet { m.now = query(QDC_DATABASE_CURRENT).and_then(|q| match q.1 { 1 => Some(Topology::Internal), 2 => Some(Topology::Clone), 4 => Some(Topology::Extend), 8 => Some(Topology::External), _ => None }); }
    m
}

static FAILED: Mutex<Option<String>> = Mutex::new(None);
static BUSY: Mutex<Option<Instant>> = Mutex::new(None);

/// What Win+P does. Windows takes a second or more for it, so it runs beside the bar.
pub fn set_topology(t: Topology) {
    { let mut b = BUSY.lock().unwrap(); if b.is_some_and(|b| b.elapsed() < Duration::from_secs(15)) { return; } *b = Some(Instant::now()); }
    std::thread::spawn(move || {
        let flag = match t { Topology::Internal => 1, Topology::Clone => 2, Topology::Extend => 4, Topology::External => 8 };
        let r = unsafe { SetDisplayConfig(0, std::ptr::null(), 0, std::ptr::null(), SDC_APPLY | flag) };
        crate::modules::log(&format!("display: monitors set to {t:?}: {r}"));
        *BUSY.lock().unwrap() = None;
        if r != 0 { *FAILED.lock().unwrap() = Some("Windows couldn't switch the monitors".into()); }
    });
}

/// The switch didn't work: said once.
pub fn failed() -> Option<String> { FAILED.lock().unwrap().take() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_file_is_read() {
        let v = serde_json::json!({"v":1,"running":true,"pid":1,"state":"streaming","title":"Showing on Tab","text":"18 ms delay","message":null,
            "tablets":[{"id":"ab-12","name":"Tab","model":"SM-X710","connected":true,"link":"usb"},{"id":"cd","name":"","model":"SM-T870","connected":false},{"id":"x y & z","name":"bad"}],
            "mode":"extend","showing":"extend","arrange":"Left","preset":"balanced","input":false,"driver":"ready","driver_url":"http://no"});
        let s = parse(&v, true);
        assert_eq!((s.state.as_str(), s.arrange.as_str(), s.input, s.driver_missing, s.driver_url.as_str()), ("streaming", "left", false, false, ""));
        assert_eq!(s.tablets.len(), 2);
        assert_eq!((s.tablets[0].line.as_str(), s.tablets[0].showing), ("SM-X710 · USB", true));
        assert_eq!((s.tablets[1].name.as_str(), s.tablets[1].connected), ("SM-T870", false));
        // the program is gone: nothing it last said about a connection counts
        let s = parse(&v, false);
        assert_eq!((s.state.as_str(), s.title.as_str(), s.tablets[0].connected, s.tablets[0].showing), ("off", "", false, false));
        assert_eq!(parse(&serde_json::json!([]), true).state, "off");
    }

    #[test]
    fn ids_are_safe_arguments() {
        for bad in ["", "-x", "a b", "a\"b", "a&b"] { assert!(!valid_id(bad), "{bad}"); }
        assert!(valid_id("3f2a-99:1_b.c"));
    }
}
