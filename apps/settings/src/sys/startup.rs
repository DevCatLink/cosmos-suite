//! Startup apps (Run keys, Startup folders, Store app startup tasks) with the same on/off state
//! Task Manager uses (StartupApproved), and per-app background permissions for Store apps.

use std::path::PathBuf;

use crate::reg::{self, Hive, Val};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const TASKS: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
pub const BACKGROUND: &str = r"Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications";

/// All-users lists whose StartupApproved state lives in HKLM (admin).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MachineList { Run, Run32, StartupFolder }

impl MachineList {
    pub fn id(self) -> &'static str { match self { MachineList::Run => "Run", MachineList::Run32 => "Run32", MachineList::StartupFolder => "StartupFolder" } }
    pub fn parse(s: &str) -> Option<Self> { [MachineList::Run, MachineList::Run32, MachineList::StartupFolder].into_iter().find(|l| l.id() == s) }
    pub fn approved_key(self) -> &'static str {
        match self {
            MachineList::Run => r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
            MachineList::Run32 => r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32",
            MachineList::StartupFolder => r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// HKCU Run value (state in HKCU StartupApproved\Run).
    UserRun,
    /// Shortcut in the user's Startup folder (HKCU StartupApproved\StartupFolder).
    UserFolder,
    /// All users: HKLM Run / Run32 / common Startup folder (HKLM StartupApproved, admin).
    Machine(MachineList),
    /// Store app startup task: HKCU …\SystemAppData\<family>\<task>\State.
    Packaged { family: String, task: String },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    /// What runs (command line / shortcut path / package).
    pub detail: String,
    pub source: Source,
    pub enabled: bool,
    /// For packaged tasks: set by policy, can't be toggled.
    pub locked: bool,
}

impl Item {
    pub fn admin(&self) -> bool { matches!(self.source, Source::Machine(_)) }
    pub fn key(&self) -> String { format!("startup:{:?}:{}", self.source, self.name) }
    pub fn scope(&self) -> &'static str {
        match self.source {
            Source::UserRun | Source::UserFolder => "This user",
            Source::Machine(_) => "All users",
            Source::Packaged { .. } => "Store app",
        }
    }
}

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

/// StartupApproved state (pure/startup_bits.rs has the format); no value = enabled.
fn approved(hive: Hive, list: &str, name: &str) -> bool {
    match reg::get(hive, &format!("{APPROVED}\\{list}"), name) { Val::Bin(b) => crate::pure::startup_bits::is_enabled(Some(&b)), _ => true }
}

/// Bytes Task Manager writes: enabled = 02 + zeros; disabled = 03 00 00 00 + FILETIME of the change.
pub fn approved_bytes(enabled: bool) -> Vec<u8> {
    let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    crate::pure::startup_bits::encode(enabled, (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64)
}

/// Is this all-users item certainly gone (its app was uninstalled)?
pub fn machine_item_gone(list: MachineList, name: &str) -> bool {
    // a Startup folder that can't be listed says nothing
    !machine_item_exists(list, name) && (list != MachineList::StartupFolder || std::fs::read_dir(common_startup()).is_ok())
}

/// Is `name` (as stored in StartupApproved) an existing all-users item of that list? (the elevated helper's validation)
pub fn machine_item_exists(list: MachineList, name: &str) -> bool {
    match list {
        MachineList::Run => reg::values(Hive::Hklm, RUN).iter().any(|v| v == name),
        MachineList::Run32 => reg::values(Hive::Hklm, RUN32).iter().any(|v| v == name),
        MachineList::StartupFolder => folder_items(&common_startup()).iter().any(|(n, _)| n == name),
    }
}

pub fn list() -> Vec<Item> {
    let mut out = vec![];
    let s = |v: Val| match v { Val::Sz(s) | Val::Expand(s) => s, _ => String::new() };
    for n in reg::values(Hive::Hkcu, RUN) {
        let detail = s(reg::get(Hive::Hkcu, RUN, &n));
        out.push(Item { enabled: approved(Hive::Hkcu, "Run", &n), name: n, detail, source: Source::UserRun, locked: false });
    }
    for (n, p) in folder_items(&user_startup()) {
        out.push(Item { enabled: approved(Hive::Hkcu, "StartupFolder", &n), name: n, detail: p, source: Source::UserFolder, locked: false });
    }
    for (list, key) in [(MachineList::Run, RUN), (MachineList::Run32, RUN32)] {
        for n in reg::values(Hive::Hklm, key) {
            let detail = s(reg::get(Hive::Hklm, key, &n));
            out.push(Item { enabled: approved(Hive::Hklm, list.id(), &n), name: n, detail, source: Source::Machine(list), locked: false });
        }
    }
    for (n, p) in folder_items(&common_startup()) {
        out.push(Item { enabled: approved(Hive::Hklm, "StartupFolder", &n), name: n, detail: p, source: Source::Machine(MachineList::StartupFolder), locked: false });
    }
    for family in reg::subkeys(Hive::Hkcu, TASKS) {
        for task in reg::subkeys(Hive::Hkcu, &format!("{TASKS}\\{family}")) {
            let Some(state) = reg::dword(Hive::Hkcu, &format!("{TASKS}\\{family}\\{task}"), "State") else { continue };
            let name = crate::sys::shell::package_display_name(&family);
            out.push(Item { name, detail: family.clone(), enabled: state == 2 || state == 4, locked: state >= 3,
                source: Source::Packaged { family: family.clone(), task } });
        }
    }
    out.sort_by_key(|i| (!i.enabled, i.name.to_lowercase()));
    out
}

/// For a per-user item: (key, value name, new value) of its on/off state in HKCU.
pub fn user_toggle(i: &Item, on: bool) -> Option<(String, String, Val)> {
    match &i.source {
        Source::UserRun => Some((format!("{APPROVED}\\Run"), i.name.clone(), Val::Bin(approved_bytes(on)))),
        Source::UserFolder => Some((format!("{APPROVED}\\StartupFolder"), i.name.clone(), Val::Bin(approved_bytes(on)))),
        Source::Packaged { family, task } => Some((format!("{TASKS}\\{family}\\{task}"), "State".into(), Val::Dword(if on { 2 } else { 1 }))),
        Source::Machine(_) => None,
    }
}

/// For an all-users item: the list, the value name in HKLM StartupApproved, and its current raw value.
pub fn machine_state(i: &Item) -> Option<(MachineList, String, Val)> {
    let Source::Machine(list) = i.source else { return None };
    Some((list, i.name.clone(), reg::get(Hive::Hklm, list.approved_key(), &i.name)))
}

// ---- background permissions of Store apps

#[derive(Clone, Debug)]
pub struct BgApp { pub family: String, pub name: String, pub allowed: bool }

pub fn background_apps() -> Vec<BgApp> {
    let mut v: Vec<BgApp> = reg::subkeys(Hive::Hkcu, BACKGROUND).into_iter().map(|family| {
        let k = format!("{BACKGROUND}\\{family}");
        let off = reg::dword(Hive::Hkcu, &k, "Disabled") == Some(1) || reg::dword(Hive::Hkcu, &k, "DisabledByUser") == Some(1);
        BgApp { name: crate::sys::shell::package_display_name(&family), family, allowed: !off }
    }).collect();
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

/// Group policy forcing background access (HKLM; read-only here).
pub fn background_policy() -> Option<u32> {
    reg::dword(Hive::Hklm, r"SOFTWARE\Policies\Microsoft\Windows\AppPrivacy", "LetAppsRunInBackground")
}
