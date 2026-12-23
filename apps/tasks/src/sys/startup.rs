//! Startup apps: HKCU/HKLM Run keys, the user and all-users Startup folders, and Store app startup
//! tasks, with the same on/off switch Task Manager uses (StartupApproved bytes; Store apps: the
//! task's State value). Turning an item off never deletes it, so it is always reversible.
//! Per-user items change directly; all-users items go through the elevated helper (one UAC prompt).
//!
//! Startup impact: Windows keeps its own boot measurements in a folder only admins can read, so
//! Cosmos Tasks estimates it from this session: the CPU time and memory of the item's process if it
//! started within 5 minutes of boot. Items that aren't running show "Not running".

use std::path::PathBuf;

use super::procs::Proc;
use super::reg::{self, Hive, Val};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const TASKS: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

/// All-users lists whose StartupApproved state lives in HKLM (admin).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MachineList { Run, Run32, StartupFolder }

impl MachineList {
    pub fn id(self) -> &'static str { match self { MachineList::Run => "Run", MachineList::Run32 => "Run32", MachineList::StartupFolder => "StartupFolder" } }
    pub fn parse(s: &str) -> Option<Self> { [MachineList::Run, MachineList::Run32, MachineList::StartupFolder].into_iter().find(|l| l.id() == s) }
    pub fn approved_key(self) -> String { format!("{APPROVED}\\{}", self.id()) }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source { UserRun, UserFolder, Machine(MachineList), Packaged { family: String, task: String } }

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Impact { High, Medium, Low, NotRunning, NotMeasured }

impl Impact {
    pub fn name(self) -> &'static str {
        match self { Impact::High => "High", Impact::Medium => "Medium", Impact::Low => "Low", Impact::NotRunning => "Not running", Impact::NotMeasured => "Not measured" }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    /// Command line, shortcut path or package family.
    pub detail: String,
    pub source: Source,
    pub enabled: bool,
    /// Store app task set by policy: can't be changed.
    pub locked: bool,
    /// Exe file name to match against running processes (lower case).
    pub exe: String,
}

/// Tells items apart after the list was read again (its order changes when one is switched).
pub type Key = (Source, String, String);

impl Item {
    pub fn key(&self) -> Key { (self.source.clone(), self.name.clone(), self.detail.clone()) }
    pub fn admin(&self) -> bool { matches!(self.source, Source::Machine(_)) }
    pub fn scope(&self) -> &'static str {
        match self.source { Source::UserRun | Source::UserFolder => "This user", Source::Machine(_) => "All users", Source::Packaged { .. } => "Store app" }
    }
    /// File to show in Cosmos Files (exe of a Run entry, or the shortcut).
    pub fn file(&self) -> Option<String> {
        match self.source {
            Source::Packaged { .. } => None,
            Source::UserFolder | Source::Machine(MachineList::StartupFolder) => Some(self.detail.clone()),
            _ => Some(exe_of(&self.detail)),
        }
    }
}

/// The exe path at the start of a command line ("\"C:\x\y.exe\" --a" or "C:\x\y.exe --a"), env vars expanded.
fn exe_of(cmd: &str) -> String {
    let c = cmd.trim();
    let raw = if let Some(rest) = c.strip_prefix('"') { rest.split('"').next().unwrap_or("").to_string() }
        else {
            let l = c.to_ascii_lowercase();
            match l.find(".exe") { Some(i) => c[..i + 4].to_string(), None => c.split(' ').next().unwrap_or("").to_string() }
        };
    expand(&raw)
}

pub fn expand(s: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    let src = windows::core::HSTRING::from(s);
    let mut buf = vec![0u16; 1024];
    let n = unsafe { ExpandEnvironmentStringsW(&src, Some(&mut buf)) } as usize;
    if n == 0 || n > buf.len() { return s.to_string(); }
    String::from_utf16_lossy(&buf[..n - 1])
}

fn file_name(p: &str) -> String { p.rsplit('\\').next().unwrap_or(p).to_ascii_lowercase() }

fn common_startup() -> PathBuf {
    PathBuf::from(std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into())).join(r"Microsoft\Windows\Start Menu\Programs\StartUp")
}
fn user_startup() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs\Startup")
}

fn folder_items(dir: &PathBuf) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    rd.flatten().filter_map(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        (!n.eq_ignore_ascii_case("desktop.ini") && e.file_type().map(|t| t.is_file()).unwrap_or(false)).then(|| (n, e.path().display().to_string()))
    }).collect()
}

/// StartupApproved: even first byte (02/06) = enabled, odd (03/07) = disabled; no value = enabled.
fn approved(hive: Hive, list: &str, name: &str) -> bool {
    match reg::get(hive, &format!("{APPROVED}\\{list}"), name) { Val::Bin(b) if !b.is_empty() => b[0] & 1 == 0, _ => true }
}

/// Bytes Task Manager writes: enabled = 02 + zeros; disabled = 03 00 00 00 + FILETIME of the change.
pub fn approved_bytes(enabled: bool) -> Vec<u8> {
    let mut b = vec![0u8; 12];
    if enabled { b[0] = 2; } else {
        b[0] = 3;
        let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
        b[4..8].copy_from_slice(&ft.dwLowDateTime.to_le_bytes());
        b[8..12].copy_from_slice(&ft.dwHighDateTime.to_le_bytes());
    }
    b
}

/// Is `name` an existing all-users item of that list? (validation in the elevated helper)
pub fn machine_item_exists(list: MachineList, name: &str) -> bool {
    match list {
        MachineList::Run => reg::values(Hive::Hklm, RUN).iter().any(|v| v == name),
        MachineList::Run32 => reg::values(Hive::Hklm, RUN32).iter().any(|v| v == name),
        MachineList::StartupFolder => folder_items(&common_startup()).iter().any(|(n, _)| n == name),
    }
}

/// Resolve "@{…ms-resource…}" strings to text.
fn indirect(s: &str) -> String {
    if !s.starts_with('@') { return s.to_string(); }
    let src = windows::core::HSTRING::from(s);
    let mut buf = [0u16; 512];
    match unsafe { windows::Win32::UI::Shell::SHLoadIndirectString(&src, &mut buf, None) } {
        Ok(()) => { let n = buf.iter().position(|&c| c == 0).unwrap_or(0); String::from_utf16_lossy(&buf[..n]) }
        Err(_) => String::new(),
    }
}

/// Friendly name of a Store app from its package family name.
fn package_name(pfn: &str) -> String {
    if let Some((name, publisher)) = pfn.rsplit_once('_') {
        for full in reg::subkeys(Hive::Hkcu, PACKAGES).into_iter().filter(|k| k.starts_with(&format!("{name}_")) && k.ends_with(&format!("_{publisher}"))) {
            if let Some(d) = reg::string(Hive::Hkcu, &format!("{PACKAGES}\\{full}"), "DisplayName") {
                let d = indirect(&d);
                if !d.is_empty() && !d.starts_with("ms-resource") { return d; }
            }
        }
    }
    let base = pfn.split('_').next().unwrap_or(pfn);
    base.rsplit('.').next().unwrap_or(base).to_string()
}

/// Every startup item (blocking: registry and folders; call from a worker).
pub fn list() -> Vec<Item> {
    let mut out = vec![];
    let s = |v: Val| match v { Val::Sz(s) => s, _ => String::new() };
    for n in reg::values(Hive::Hkcu, RUN) {
        let detail = s(reg::get(Hive::Hkcu, RUN, &n));
        out.push(Item { enabled: approved(Hive::Hkcu, "Run", &n), exe: file_name(&exe_of(&detail)), name: n, detail, source: Source::UserRun, locked: false });
    }
    for (n, p) in folder_items(&user_startup()) {
        let exe = file_name(&n).trim_end_matches(".lnk").to_string() + ".exe";
        out.push(Item { enabled: approved(Hive::Hkcu, "StartupFolder", &n), name: n.trim_end_matches(".lnk").to_string(), detail: p, source: Source::UserFolder, locked: false, exe });
    }
    for (list, key) in [(MachineList::Run, RUN), (MachineList::Run32, RUN32)] {
        for n in reg::values(Hive::Hklm, key) {
            let detail = s(reg::get(Hive::Hklm, key, &n));
            out.push(Item { enabled: approved(Hive::Hklm, list.id(), &n), exe: file_name(&exe_of(&detail)), name: n, detail, source: Source::Machine(list), locked: false });
        }
    }
    for (n, p) in folder_items(&common_startup()) {
        let exe = file_name(&n).trim_end_matches(".lnk").to_string() + ".exe";
        out.push(Item { enabled: approved(Hive::Hklm, "StartupFolder", &n), name: n.trim_end_matches(".lnk").to_string(), detail: p, source: Source::Machine(MachineList::StartupFolder), locked: false, exe });
    }
    for family in reg::subkeys(Hive::Hkcu, TASKS) {
        for task in reg::subkeys(Hive::Hkcu, &format!("{TASKS}\\{family}")) {
            let Some(state) = reg::dword(Hive::Hkcu, &format!("{TASKS}\\{family}\\{task}"), "State") else { continue };
            out.push(Item { name: package_name(&family), detail: family.clone(), enabled: state == 2 || state == 4, locked: state >= 3,
                exe: String::new(), source: Source::Packaged { family: family.clone(), task } });
        }
    }
    out.sort_by_key(|i| (!i.enabled, i.name.to_lowercase()));
    out
}

/// Per-user switch: writes HKCU directly. Returns Err for all-users items (use the admin helper).
pub fn set_user(i: &Item, on: bool) -> Result<(), String> {
    match &i.source {
        Source::UserRun => reg::set(Hive::Hkcu, &format!("{APPROVED}\\Run"), &i.name, &Val::Bin(approved_bytes(on))),
        Source::UserFolder => {
            let n = i.detail.rsplit('\\').next().unwrap_or(&i.name).to_string();
            reg::set(Hive::Hkcu, &format!("{APPROVED}\\StartupFolder"), &n, &Val::Bin(approved_bytes(on)))
        }
        Source::Packaged { family, task } => reg::set(Hive::Hkcu, &format!("{TASKS}\\{family}\\{task}"), "State", &Val::Dword(if on { 2 } else { 1 })),
        Source::Machine(_) => Err("needs admin".into()),
    }
}

/// Arguments for the elevated helper for an all-users item: ("startup.<list>", "<name>|<on|off>").
pub fn machine_args(i: &Item, on: bool) -> Option<(String, String)> {
    let Source::Machine(list) = i.source else { return None };
    let name = if list == MachineList::StartupFolder { i.detail.rsplit('\\').next().unwrap_or(&i.name).to_string() } else { i.name.clone() };
    Some((format!("startup.{}", list.id()), format!("{name}|{}", if on { "on" } else { "off" })))
}

/// Estimated startup impact from the running process (see the module comment).
pub fn impact(i: &Item, procs: &[Proc], boot_ticks: i64) -> (Impact, String) {
    if i.exe.is_empty() { return (Impact::NotMeasured, String::new()); }
    let ps: Vec<&Proc> = procs.iter().filter(|p| p.name.eq_ignore_ascii_case(&i.exe)).collect();
    let Some(first) = ps.iter().min_by_key(|p| p.create) else { return (Impact::NotRunning, String::new()) };
    if first.create - boot_ticks > 5 * 60 * 10_000_000 { return (Impact::NotMeasured, "started later, not at sign-in".into()); }
    let cpu_s = ps.iter().map(|p| p.cpu_time).sum::<u64>() as f32 / 1e7;
    let ram: u64 = ps.iter().map(|p| p.private_ws).sum();
    let mb = ram as f32 / 1048576.0;
    let level = if cpu_s > 3.0 || mb > 150.0 { Impact::High } else if cpu_s > 0.8 || mb > 60.0 { Impact::Medium } else { Impact::Low };
    (level, format!("{cpu_s:.1} s CPU, {mb:.0} MB now"))
}
