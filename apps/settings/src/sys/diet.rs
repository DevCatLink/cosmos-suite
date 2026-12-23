//! Process diet: the data-driven table (assets/diet.json, built into the exe), live inventory of
//! processes/services grouped Essential / Optional / Bloat, the presets (Light, Strong, Max, Explorer
//! lite) as lists of individual reversible tweaks, and before/after measurements.
//!
//! Process descriptions and Essential/Optional/Bloat groups come from the shared crate
//! galaxy-procinfo (also used by Cosmos Tasks), so both apps describe and protect the same things.
//! The elevated helper only accepts services, tasks and policy values that are listed in this
//! table, so editing diet.json (and rebuilding) is how the lists are tuned after testing.
//! Samsung platform parts (Fn keys, OSD, Samsung Settings) are always Essential.

use std::sync::OnceLock;

use serde::Deserialize;

use crate::actions::{Op, Plan};
use crate::reg::{self, Hive, Val};
use crate::undo::Change;
use super::{appx, procs, services, startup, suite, tasks, visual};

#[derive(Deserialize)]
pub struct SvcSpec { pub name: String, pub title: String, pub set: String, pub preset: String, pub default: bool, pub requires: Option<String>, pub tradeoff: String }

#[derive(Deserialize)]
pub struct Spec {
    pub id: String,
    pub title: String,
    pub tradeoff: String,
    pub default: bool,
    #[serde(default)] pub requires: Option<String>,
    /// [key, value name, number or string]
    #[serde(default)] pub user: Vec<(String, String, serde_json::Value)>,
    #[serde(default)] pub machine: Vec<String>,
    #[serde(default)] pub special: Option<String>,
}

#[derive(Deserialize)]
pub struct MachineValue { pub id: String, pub key: String, pub name: String, pub value: u32 }

#[derive(Deserialize)]
pub struct AppxSpec { pub family: String, pub title: String, pub what: String, pub default: bool, pub requires: Option<String> }

#[derive(Deserialize)]
pub struct TaskSpec { pub path: String, pub title: String, pub tradeoff: String }

#[derive(Deserialize)]
pub struct Table {
    pub services: Vec<SvcSpec>,
    pub never_services: Vec<String>,
    pub light: Vec<Spec>,
    pub explorer: Vec<Spec>,
    pub machine_values: Vec<MachineValue>,
    pub startup_bloat: Vec<String>,
    pub appx: Vec<AppxSpec>,
    pub never_appx: Vec<String>,
    pub tasks: Vec<TaskSpec>,
}

pub fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../../assets/diet.json")).expect("diet.json"))
}

// ---- conditions ("requires")

fn dir_has(app: &str, words: &[&str]) -> bool {
    std::fs::read_dir(super::shell::suite_dir().join(app)).map(|rd| rd.flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        words.iter().any(|w| n.contains(w))
    })).unwrap_or(false)
}

pub fn insider() -> bool {
    reg::string(Hive::Hklm, r"SOFTWARE\Microsoft\WindowsSelfHost\Applicability", "BranchName").is_some()
}

/// Ok(()) when the condition holds, else the reason shown next to the tweak.
pub fn condition(name: &str) -> Result<(), &'static str> {
    let ok = match name {
        "galaxy_files_installed" => suite::app("GalaxyFiles").is_some_and(suite::installed),
        // Cosmos Files keeps its own index in its data folder (index*.*)
        "galaxy_files_index" => dir_has("Files", &["index"]),
        "galaxy_mail_setup" => dir_has("Mail", &["account"]),
        "galaxy_link_paired" => dir_has("Share", &["paired", "device"]) || dir_has("Link", &["paired", "device"]),
        "galaxy_gallery_default" => reg::string(Hive::Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.jpg\UserChoice", "ProgId")
            .is_some_and(|p| p.starts_with("GalaxyStudio.Gallery")),
        "not_insider" => !insider(),
        _ => false,
    };
    if ok { return Ok(()); }
    Err(match name {
        "galaxy_files_installed" => "needs Cosmos Files installed",
        "galaxy_files_index" => "turn on Cosmos Files' own search index first",
        "galaxy_mail_setup" => "set up Cosmos Mail first",
        "galaxy_link_paired" => "pair your phone in Cosmos Share first",
        "galaxy_gallery_default" => "make Cosmos Gallery your default photo app first",
        "not_insider" => "you're on an Insider build and use Feedback Hub",
        _ => "condition not met",
    })
}

// ---- inventory

pub use galaxy_procinfo::Group;

/// Group and plain-words description (shared table; unknown Samsung parts count as Essential).
pub fn describe(exe: &str) -> (Group, String) {
    let (g, w) = galaxy_procinfo::describe(exe);
    (g, w.to_string())
}

/// Must this service never be stopped or disabled? (shared list + Samsung + this table's list)
pub fn protected_service(name: &str) -> bool {
    galaxy_procinfo::essential_service(name) || table().never_services.iter().any(|n| n.eq_ignore_ascii_case(name))
}

#[derive(Clone, Debug)]
pub struct Row { pub p: procs::Proc, pub group: Group, pub what: String, pub services: Vec<String> }

/// Processes with descriptions and the services each one hosts.
pub fn inventory(list: &[procs::Proc], running: &[services::Running]) -> Vec<Row> {
    let mut rows: Vec<Row> = list.iter().filter(|p| p.pid != 0).map(|p| {
        let (mut group, what) = describe(&p.name);
        let hosted: Vec<&services::Running> = running.iter().filter(|s| s.pid == p.pid).collect();
        if p.critical || hosted.iter().any(|s| protected_service(&s.name)) {
            group = Group::Essential;
        }
        let services = hosted.iter().map(|s| if s.display.is_empty() { s.name.clone() } else { s.display.clone() }).collect();
        Row { p: p.clone(), group, what, services }
    }).collect();
    rows.sort_by(|a, b| a.group.cmp(&b.group).then(b.p.ram.cmp(&a.p.ram)));
    rows
}

// ---- presets

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset { Light, Strong, Max, Explorer }

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::Light, Preset::Strong, Preset::Max, Preset::Explorer];
    pub fn name(self) -> &'static str { match self { Preset::Light => "Light", Preset::Strong => "Strong", Preset::Max => "Max", Preset::Explorer => "Explorer lite" } }
    pub fn help(self) -> &'static str {
        match self {
            Preset::Light => "Per-user: startup apps, background apps, Widgets, Copilot, Game Bar, tips. A few policy items ask for admin.",
            Preset::Strong => "Light + non-essential services (admin) + preinstalled Store apps you don't use.",
            Preset::Max => "Strong + telemetry scheduled tasks (admin), printing if you opt in, Cosmos Taskbar at sign-in.",
            Preset::Explorer => "Make explorer.exe load and track less. Shows its memory before and after.",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Tweak {
    pub group: &'static str,
    pub title: String,
    pub tradeoff: String,
    pub plan: Plan,
    pub checked: bool,
    /// Why it can't be selected (condition not met / not on this PC).
    pub blocked: Option<String>,
    /// Already in the wanted state.
    pub done: bool,
}

fn json_val(v: &serde_json::Value) -> Val {
    match v { serde_json::Value::String(s) => Val::Sz(s.clone()), v => Val::Dword(v.as_u64().unwrap_or(0) as u32) }
}

/// A policy value as the helper takes it; None = something it couldn't put back.
fn val_text(v: &Val) -> Option<String> { match v { Val::Dword(d) => Some(d.to_string()), Val::None => Some("-".into()), _ => None } }

/// Plan for a table entry with HKCU values, HKLM policy values and specials.
fn spec_tweak(s: &Spec, group: &'static str) -> Tweak {
    let mut plan = Plan { key: format!("diet:{}", s.id), page: "Process diet", label: s.title.clone(), changes: vec![], ops: vec![] };
    let mut done = true;
    let mut odd = None;
    for (k, n, v) in &s.user {
        let want = json_val(v);
        let cur = reg::get(Hive::Hkcu, k, n);
        if cur != want { done = false; }
        plan.changes.push(Change::Reg { hive: Hive::Hkcu, key: k.clone(), name: n.clone(), prev: cur });
        plan.ops.push(Op::Reg { key: k.clone(), name: n.clone(), val: want });
    }
    for id in &s.machine {
        let Some(m) = table().machine_values.iter().find(|m| &m.id == id) else { continue };
        let cur = reg::get(Hive::Hklm, &m.key, &m.name);
        if cur != Val::Dword(m.value) { done = false; }
        let Some(prev) = val_text(&cur) else { odd = Some("this policy has a value of an unusual type, which Undo couldn't put back".to_string()); continue };
        plan.changes.push(Change::Admin { action: format!("hklm.{id}"), prev });
        plan.ops.push(Op::Admin { action: format!("hklm.{id}"), value: m.value.to_string() });
    }
    match s.special.as_deref() {
        Some("clean_thumbs") => { done = false; plan.ops.push(Op::CleanThumbnails); }
        Some("snappy") => {
            for e in visual::EFFECTS.iter().filter(|e| e.snappy == 0 || e.ms) {
                let cur = visual::get(e.id).unwrap_or(e.snappy);
                if cur != e.snappy { done = false; }
                plan.changes.push(Change::Visual { id: e.id.into(), prev: cur });
                plan.ops.push(Op::Visual { id: e.id.into(), value: e.snappy });
            }
        }
        _ => {}
    }
    let blocked = odd.or_else(|| s.requires.as_deref().and_then(|r| condition(r).err()).map(String::from));
    Tweak { group, title: s.title.clone(), tradeoff: s.tradeoff.clone(), checked: s.default && blocked.is_none() && !done, blocked, done, plan }
}

fn is_protected(text: &str) -> bool {
    let l = text.to_lowercase();
    l.contains("galaxystudio") || l.contains("samsung") || suite::APPS.iter().any(|a| l.contains(&a.stem.to_lowercase()))
        || l.contains("securityhealth") || l.contains("windowsdefender")
}

fn startup_tweaks(out: &mut Vec<Tweak>) {
    let bloat = &table().startup_bloat;
    for i in startup::list().into_iter().filter(|i| i.enabled && !i.locked && !is_protected(&i.detail) && !is_protected(&i.name)) {
        let label = format!("Startup: {} off", i.name);
        let plan = if let Some((k, n, v)) = startup::user_toggle(&i, false) {
            Plan::reg(&i.key(), "Process diet", label, &[(&k, &n, v)])
        } else if let Some((list, name, cur)) = startup::machine_state(&i) {
            let prev = match cur { Val::Bin(b) => format!("{name}|{}", crate::elevate::to_hex(&b)), _ => format!("{name}|-") };
            Plan::admin_one(&i.key(), "Process diet", label, format!("startup.{}", list.id()),
                format!("{name}|{}", crate::elevate::to_hex(&startup::approved_bytes(false))), prev)
        } else { continue };
        let hit = bloat.iter().any(|b| i.name.to_lowercase().contains(&b.to_lowercase()) || i.detail.to_lowercase().contains(&b.to_lowercase()));
        out.push(Tweak { group: "Startup apps", title: format!("{} ({})", i.name, i.scope()), tradeoff: format!("Won't start with Windows; open it yourself when needed. {}", i.detail),
            plan, checked: hit, blocked: None, done: false });
    }
}

fn background_tweaks(out: &mut Vec<Tweak>) {
    for a in startup::background_apps().into_iter().filter(|a| a.allowed) {
        let k = format!(r"{}\{}", startup::BACKGROUND, a.family);
        let lower = a.family.to_lowercase();
        let phone_link = lower.starts_with("microsoft.yourphone");
        let keep = is_protected(&lower) || lower.contains("windowsstore") || phone_link;
        let blocked = if lower.contains("samsung") { Some("Samsung component (Fn keys and platform)".to_string()) }
            else if phone_link { condition("galaxy_link_paired").err().map(String::from) } else { None };
        let plan = Plan::reg(&format!("bg:{}", a.family), "Process diet", format!("Background: {} never", a.name),
            &[(&k, "Disabled", Val::Dword(1)), (&k, "DisabledByUser", Val::Dword(1))]);
        out.push(Tweak { group: "Background apps", title: a.name.clone(), tradeoff: "No background sync or notifications from this app while it's closed.".into(),
            checked: !keep && blocked.is_none(), blocked, done: false, plan });
    }
}

fn service_tweaks(out: &mut Vec<Tweak>, presets: &[&str]) {
    for s in table().services.iter().filter(|s| presets.contains(&s.preset.as_str())) {
        if protected_service(&s.name) { continue; }
        let Some(info) = services::query(&s.name) else { continue };
        let Some(want) = services::Start::parse(&s.set) else { continue };
        let done = info.start == want || (want == services::Start::Manual && info.start == services::Start::Disabled);
        let blocked = if info.start == services::Start::Boot { Some("system driver".to_string()) } else { s.requires.as_deref().and_then(|r| condition(r).err()).map(String::from) };
        let plan = Plan::admin_one(&format!("svc:{}", s.name), "Process diet", format!("Service {}: {} → {}", s.title, info.start.label(), want.label()),
            format!("service.{}", s.name), want.id().into(), info.start.id().into());
        out.push(Tweak { group: "Services (admin)", title: format!("{} — {}", s.title, want.label()), tradeoff: s.tradeoff.clone(),
            checked: s.default && blocked.is_none() && !done, blocked, done, plan });
    }
}

fn appx_tweaks(out: &mut Vec<Tweak>) {
    let never = &table().never_appx;
    for a in &table().appx {
        if never.iter().any(|n| a.family.to_lowercase().starts_with(&n.to_lowercase())) || !appx::installed(&a.family) { continue; }
        let blocked = a.requires.as_deref().and_then(|r| condition(r).err()).map(String::from);
        let plan = Plan { key: format!("appx:{}", a.family), page: "Process diet", label: format!("Removed {}", a.title),
            changes: vec![Change::Appx { family: a.family.clone() }], ops: vec![Op::AppxRemove(a.family.clone())] };
        out.push(Tweak { group: "Preinstalled apps (this user)", title: a.title.clone(), tradeoff: format!("{}. Undo puts it back (or opens its Store page).", a.what),
            checked: a.default && blocked.is_none(), blocked, done: false, plan });
    }
}

fn task_tweaks(out: &mut Vec<Tweak>) {
    for (i, t) in table().tasks.iter().enumerate() {
        let Some(on) = tasks::enabled(&t.path) else { continue };
        let plan = Plan::admin_one(&format!("task:{}", t.path), "Process diet", format!("Scheduled task off: {}", t.title),
            format!("task.{i}"), "off".into(), if on { "on".into() } else { "off".into() });
        out.push(Tweak { group: "Scheduled tasks (admin)", title: t.title.clone(), tradeoff: t.tradeoff.clone(), checked: on, blocked: None, done: !on, plan });
    }
}

fn taskbar_tweak(out: &mut Vec<Tweak>) {
    let Some(a) = suite::app("GalaxyTaskbar") else { return };
    if !suite::installed(a) { return; }
    let on = suite::autostart_value(a).is_some();
    let (name, data) = suite::autostart_entry(a).unwrap();
    let plan = Plan::reg("autostart:GalaxyTaskbar", "Process diet", "Cosmos Taskbar starts at sign-in".into(), &[(suite::RUN, &name, Val::Sz(data))]);
    out.push(Tweak { group: "Taskbar", title: "Use Cosmos Taskbar at sign-in".into(),
        tradeoff: "Cosmos Taskbar takes the Windows taskbar's place (AppBar; Explorer keeps running and the stock bar comes back if it quits).".into(),
        checked: false, blocked: None, done: on, plan });
}

/// Build a preset's tweak list from the live system (blocking: worker thread).
pub fn plan(p: Preset) -> Vec<Tweak> {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut out = vec![];
    if p == Preset::Explorer {
        for s in &table().explorer { out.push(spec_tweak(s, "Explorer")); }
        return out;
    }
    for s in &table().light { out.push(spec_tweak(s, "Windows features")); }
    startup_tweaks(&mut out);
    background_tweaks(&mut out);
    if matches!(p, Preset::Strong | Preset::Max) {
        service_tweaks(&mut out, if p == Preset::Max { &["strong", "max"] } else { &["strong"] });
        appx_tweaks(&mut out);
    }
    if p == Preset::Max {
        task_tweaks(&mut out);
        taskbar_tweak(&mut out);
    }
    out
}

// ---- measurements

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Measure {
    pub when: String,
    pub processes: usize,
    pub ram_used_mb: u64,
    pub idle_cpu: f32,
    pub boot_ms: Option<u64>,
    pub explorer_mb: f32,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Measures { pub before: Option<Measure>, pub after: Option<Measure> }

fn measures_path() -> std::path::PathBuf { super::shell::data_dir().join("diet-measure.json") }

pub fn load_measures() -> Measures { std::fs::read(measures_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

pub fn save_measures(m: &Measures) {
    let _ = std::fs::create_dir_all(super::shell::data_dir());
    if let Ok(b) = serde_json::to_vec_pretty(m) { let _ = std::fs::write(measures_path(), b); }
}

pub fn explorer_mb(list: &[procs::Proc]) -> f32 {
    list.iter().filter(|p| p.name.eq_ignore_ascii_case("explorer.exe")).map(|p| p.ram).sum::<u64>() as f32 / 1048576.0
}

/// Measure now (blocking ~5 s: samples idle CPU while Cosmos Settings itself waits).
pub fn measure() -> Measure {
    let list = procs::Sampler::default().snapshot();
    let cpu = super::monitor::idle_cpu(5);
    Measure {
        when: suite::date(std::time::SystemTime::now()),
        processes: list.len(),
        ram_used_mb: super::monitor::ram().0 >> 20,
        idle_cpu: cpu,
        boot_ms: super::eventlog::last_boot().map(|b| b.0),
        explorer_mb: explorer_mb(&list),
    }
}

/// Restart Explorer the standard way (Restart Manager asks it to close, then restarts it).
pub fn restart_explorer() -> Result<(), String> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::RestartManager::*;
    use windows::Win32::System::Threading::*;
    let list = procs::Sampler::default().snapshot();
    let mut ids = vec![];
    for p in list.iter().filter(|p| p.name.eq_ignore_ascii_case("explorer.exe")) {
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid) else { continue };
            let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() { ids.push(RM_UNIQUE_PROCESS { dwProcessId: p.pid, ProcessStartTime: c }); }
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
    }
    if ids.is_empty() { return Err("Explorer isn't running".into()); }
    unsafe {
        let mut session = 0u32;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        let r = RmStartSession(&mut session, None, windows::core::PWSTR(key.as_mut_ptr()));
        if r.0 != 0 { return Err(format!("Restart Manager error {}", r.0)); }
        let mut res = RmRegisterResources(session, None, Some(&ids), None);
        if res.0 == 0 { res = RmShutdown(session, 0, None); }
        if res.0 == 0 { res = RmRestart(session, None, None); }
        let _ = RmEndSession(session);
        if res.0 != 0 { return Err(format!("Explorer didn't restart (error {}); sign out and in to apply.", res.0)); }
    }
    Ok(())
}
