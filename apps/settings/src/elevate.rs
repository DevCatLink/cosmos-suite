//! Admin actions. The UI process never runs elevated: for each admin change it re-launches its own
//! exe through UAC (`ShellExecuteExW` verb "runas") as
//!   GalaxySettings.exe --apply <action-id> <value> [<action-id> <value> …]
//! That process validates *every* pair against the allow-list below before touching anything,
//! performs exactly those writes, and exits. Several pairs are only passed together when one
//! user action needs them (a preset, or "Restore all"), so it is still one UAC prompt per click.
//!
//! Allow-list (nothing else can be done elevated):
//!   power.<setting>.<ac|dc>  <number>[@<power plan>]
//!                                         a value of that (or the active) power scheme (sys/powercfg.rs table, range-checked)
//!   startup.<Run|Run32|StartupFolder>  <name>|<hex bytes or ->
//!                                         HKLM StartupApproved state of an existing all-users startup item
//!   hklm.<id>  <number or ->              one policy value from diet.json "machine_values" (exact key/name)
//!   service.<name>  <auto|delayed|manual|disabled>
//!                                         start type of a service on diet.json's curated list (never one on "never_services")
//!   task.<index>  <on|off>                a scheduled task from diet.json "tasks"
//!   restorepoint  1                       create a System Restore point
//!   taskmgr.restore  1                    remove Cosmos Tasks' Task Manager replacement (only if it points at GalaxyTasks.exe)
//!   defender.<pref>  <value>              one of the Defender efficiency preferences in sys/defender.rs
//!   defender.exclude  <add|remove>|<id>   one of the Cosmos cache folders in sys/defender.rs
//!   defender.scan  <quick|full|update>    start a scan / signature update
//!   tzauto  <on|off>                      "Set time zone automatically" (tzautoupdate service: manual / disabled)
//!   autotime  <NTP|NoSync|NT5DS|AllSync>  "Set time automatically" (W32Time Parameters\Type)
//!   wu.active  <start>-<end> or -         Windows Update active hours (0–23, at most 18 h apart; - = not set)
//!   wu.smart  <0|1 or ->                  let Windows adjust active hours by itself
//!   pc.rename  <name>                     the computer name (1–15 letters/digits/hyphens; applies after a restart)
//! Never: real-time/cloud/tamper protection, SmartScreen, firewall, UAC, pausing or turning off
//! Windows Update, boot settings, files.

use crate::reg::{self, Hive, Val};
use crate::sys::{defender, diet, powercfg, services, startup, tasks};

enum Action {
    Power(&'static powercfg::Setting, powercfg::Source, u32, Option<windows::core::GUID>),
    Startup(startup::MachineList, String, Val),
    Machine(&'static diet::MachineValue, Val),
    Service(String, services::Start),
    Task(String, bool),
    RestorePoint,
    TaskmgrRestore,
    Defender(defender::Request),
    TzAuto(bool),
    AutoTime(String),
    ActiveHours(Option<(u32, u32)>),
    SmartHours(Val),
    Rename(String),
}

pub const W32TIME: &str = r"SYSTEM\CurrentControlSet\Services\W32Time\Parameters";
pub const TZAUTO: &str = r"SYSTEM\CurrentControlSet\Services\tzautoupdate";
pub const WU_UX: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";

fn parse(id: &str, value: &str) -> Result<Action, String> {
    let parts: Vec<&str> = id.split('.').collect();
    match parts.as_slice() {
        ["power", key, src] => {
            let s = powercfg::setting(key).ok_or_else(|| format!("unknown power setting {key}"))?;
            let src = powercfg::Source::parse(src).ok_or("source must be ac or dc")?;
            let (v, scheme) = match value.split_once('@') { Some((v, g)) => (v, Some(powercfg::parse_guid(g).ok_or("bad power plan")?)), None => (value, None) };
            let v: u32 = v.parse().map_err(|_| format!("{v} is not a number"))?;
            if !s.valid(v) { return Err(format!("{key}: {v} is out of range")); }
            Ok(Action::Power(s, src, v, scheme))
        }
        ["startup", list] => {
            let list = startup::MachineList::parse(list).ok_or("unknown startup list")?;
            let (name, data) = value.rsplit_once('|').ok_or("expected name|state")?;
            if !startup::machine_item_exists(list, name) { return Err(format!("{name} is not an all-users startup item")); }
            let v = if data == "-" { Val::None } else {
                let b = hex(data).ok_or("bad state bytes")?;
                if b.len() != 12 { return Err("state must be 12 bytes".into()); }
                Val::Bin(b)
            };
            Ok(Action::Startup(list, name.to_string(), v))
        }
        ["hklm", key] => {
            let m = diet::table().machine_values.iter().find(|m| m.id == *key).ok_or("unknown policy value")?;
            let v = if value == "-" { Val::None } else { Val::Dword(value.parse().map_err(|_| "not a number")?) };
            Ok(Action::Machine(m, v))
        }
        ["service", name] => {
            let t = diet::table();
            if diet::protected_service(name) || !t.services.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
                return Err(format!("{name} is not on the curated service list"));
            }
            Ok(Action::Service(name.to_string(), services::Start::parse(value).ok_or("bad start type")?))
        }
        ["task", idx] => {
            let i: usize = idx.parse().map_err(|_| "bad task index")?;
            let t = diet::table().tasks.get(i).ok_or("unknown task")?;
            let on = match value { "on" => true, "off" => false, _ => return Err("on or off".into()) };
            Ok(Action::Task(t.path.clone(), on))
        }
        ["restorepoint"] => Ok(Action::RestorePoint),
        ["taskmgr", "restore"] if value == "1" => Ok(Action::TaskmgrRestore),
        ["defender", what] => Ok(Action::Defender(defender::Request::parse(what, value)?)),
        ["tzauto"] => match value { "on" => Ok(Action::TzAuto(true)), "off" => Ok(Action::TzAuto(false)), _ => Err("on or off".into()) },
        ["autotime"] if ["NTP", "NoSync", "NT5DS", "AllSync"].contains(&value) => Ok(Action::AutoTime(value.into())),
        ["wu", "active" | "smart"] if value == "-" => Ok(if parts[1] == "active" { Action::ActiveHours(None) } else { Action::SmartHours(Val::None) }),
        ["wu", "active"] => crate::pure::cmdline::parse_hours(value).map(|h| Action::ActiveHours(Some(h))).ok_or_else(|| "bad active hours".into()),
        ["wu", "smart"] if value == "0" || value == "1" => Ok(Action::SmartHours(Val::Dword((value == "1") as u32))),
        ["pc", "rename"] if crate::pure::cmdline::valid_pc_name(value) => Ok(Action::Rename(value.into())),
        _ => Err(format!("{id} is not an allowed action")),
    }
}

pub fn hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

pub fn to_hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

/// The elevated helper: `--apply` mode. Returns the process exit code
/// (0 = done, 2 = refused because a pair isn't allowed, 3 = a write failed,
/// 4 = the restore point failed and nothing else was done).
pub fn run_cli(args: &[String]) -> i32 {
    if args.is_empty() || !args.len().is_multiple_of(2) { return 2; }
    let mut actions = vec![];
    for p in args.chunks(2) {
        match parse(&p[0], &p[1]) { Ok(a) => actions.push(a), Err(_) => return 2 }
    }
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut code = 0;
    for a in actions {
        let r = match a {
            Action::Power(s, src, v, scheme) => powercfg::write(s, src, v, scheme),
            Action::Startup(list, name, v) => reg::set(Hive::Hklm, list.approved_key(), &name, &v),
            Action::Machine(m, v) => reg::set(Hive::Hklm, &m.key, &m.name, &v),
            Action::Service(name, start) => services::set(&name, start),
            Action::Task(path, on) => tasks::set_enabled(&path, on),
            // a failed restore point stops the whole request: nothing after it may run without it
            Action::RestorePoint => match crate::sys::restore_point() { Ok(()) => Ok(()), Err(_) => return 4 },
            Action::TaskmgrRestore => crate::sys::taskmgr::restore(),
            Action::Defender(r) => r.run(),
            Action::TzAuto(on) => services::set("tzautoupdate", if on { services::Start::Manual } else { services::Start::Disabled }),
            Action::AutoTime(t) => reg::set(Hive::Hklm, W32TIME, "Type", &Val::Sz(t)),
            Action::ActiveHours(h) => {
                let (a, b) = hours(h);
                reg::set(Hive::Hklm, WU_UX, "ActiveHoursStart", &a).and_then(|_| reg::set(Hive::Hklm, WU_UX, "ActiveHoursEnd", &b))
            }
            Action::SmartHours(v) => reg::set(Hive::Hklm, WU_UX, "SmartActiveHoursState", &v),
            Action::Rename(n) => unsafe {
                windows::Win32::System::SystemInformation::SetComputerNameExW(windows::Win32::System::SystemInformation::ComputerNamePhysicalDnsHostname, &windows::core::HSTRING::from(n)).map_err(|e| e.message())
            },
        };
        if r.is_err() { code = 3; }
    }
    code
}

fn hours(h: Option<(u32, u32)>) -> (Val, Val) { h.map_or((Val::None, Val::None), |(a, b)| (Val::Dword(a), Val::Dword(b))) }

/// Does the system already say what this pair asks for? None = can't be told.
fn is_applied(a: Action) -> Option<bool> {
    let is = |key: &str, name: &str, v: &Val| Some(reg::get(Hive::Hklm, key, name) == *v);
    match a {
        Action::Power(s, src, v, scheme) => powercfg::read_in(&scheme.or_else(powercfg::active_scheme)?, s, src).map(|x| x == v),
        Action::Startup(list, name, v) => is(list.approved_key(), &name, &v),
        Action::Machine(m, v) => is(&m.key, &m.name, &v),
        Action::Service(name, start) => services::query(&name).map(|i| i.start == start),
        Action::TzAuto(on) => services::query("tzautoupdate").map(|i| (i.start != services::Start::Disabled) == on),
        Action::Task(path, on) => tasks::enabled(&path).map(|x| x == on),
        Action::AutoTime(t) => is(W32TIME, "Type", &Val::Sz(t)),
        Action::ActiveHours(h) => {
            let (a, b) = hours(h);
            (is(WU_UX, "ActiveHoursStart", &a)? && is(WU_UX, "ActiveHoursEnd", &b)?).then_some(true)
        }
        Action::SmartHours(v) => is(WU_UX, "SmartActiveHoursState", &v),
        Action::Defender(defender::Request::Pref(p, v)) => defender::status().prefs.iter().find(|x| x.0 == p.id).map(|x| x.1 == v),
        Action::Defender(_) | Action::RestorePoint | Action::TaskmgrRestore | Action::Rename(_) => None,
    }
}

/// Is the thing this pair would change certainly not on this PC any more (its app was uninstalled, the
/// power plan deleted)? Then there is nothing left to put back.
pub fn gone(id: &str, value: &str) -> bool {
    match id.split('.').collect::<Vec<_>>().as_slice() {
        ["startup", list] => value.rsplit_once('|').is_some_and(|(n, _)| startup::MachineList::parse(list).is_some_and(|l| startup::machine_item_gone(l, n))),
        ["service", name] => services::gone(name),
        ["task", i] => i.parse::<usize>().ok().and_then(|i| diet::table().tasks.get(i)).is_some_and(|t| tasks::gone(&t.path)),
        ["power", ..] => value.split_once('@').and_then(|(_, g)| powercfg::parse_guid(g)).is_some_and(|g| powercfg::scheme_gone(&g)),
        _ => false,
    }
}

fn quote(s: &str) -> String {
    // CommandLineToArgv rules: backslashes before a quote are doubled. Values never contain quotes.
    let trailing = s.chars().rev().take_while(|&c| c == '\\').count();
    format!("\"{s}{}\"", "\\".repeat(trailing))
}

/// The user said No in the UAC prompt.
pub const CANCELLED: &str = "cancelled";

/// Why a change wasn't made. `untouched` = the system is certainly as it was before.
#[derive(Clone, Debug)]
pub struct Refused { pub why: String, pub untouched: bool }

/// Run pairs in the elevated helper, with one UAC prompt, and wait for it (blocking: worker threads
/// only). One result per pair: a pair that isn't allowed doesn't hold up the others, and when a write
/// failed the system is asked which ones went through. A restore point comes first and has to succeed.
pub fn run(pairs: &[(String, String)], owner: isize) -> Vec<Result<(), Refused>> {
    let mut out: Vec<Result<(), Refused>> = pairs.iter().map(|(a, v)| {
        let bad = if a.contains('"') || v.contains('"') { Some("invalid value".to_string()) } else { parse(a, v).err() };
        match bad { Some(why) => Err(Refused { why, untouched: true }), None => Ok(()) }
    }).collect();
    let ok: Vec<usize> = (0..pairs.len()).filter(|&i| out[i].is_ok()).collect();
    if ok.is_empty() { return out; }
    let send: Vec<&(String, String)> = ok.iter().map(|&i| &pairs[i]).collect();
    if let Err(r) = launch(&send, owner) {
        for i in ok {
            let applied = if r.untouched { Some(false) } else { parse(&pairs[i].0, &pairs[i].1).ok().and_then(is_applied) };
            out[i] = match applied { Some(true) => Ok(()), x => Err(Refused { why: r.why.clone(), untouched: x == Some(false) }) };
        }
    }
    out
}

fn launch(pairs: &[&(String, String)], owner: isize) -> Result<(), Refused> {
    use windows::Win32::Foundation::{CloseHandle, HWND, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::*;
    use windows::core::{HSTRING, w};
    let no = |why: &str| Err(Refused { why: why.into(), untouched: true });
    let maybe = |why: &str| Err(Refused { why: why.into(), untouched: false });
    let mut params = String::from("--apply");
    for (a, v) in pairs { params += &format!(" {} {}", quote(a), quote(v)); }
    let file = HSTRING::from(crate::sys::shell::exe_path().as_os_str());
    let params = HSTRING::from(params);
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            hwnd: HWND(owner as _),
            lpVerb: w!("runas"),
            lpFile: windows::core::PCWSTR(file.as_ptr()),
            lpParameters: windows::core::PCWSTR(params.as_ptr()),
            nShow: windows::Win32::UI::WindowsAndMessaging::SW_HIDE.0,
            ..Default::default()
        };
        if let Err(e) = ShellExecuteExW(&mut info) {
            // ERROR_CANCELLED (1223) = the user chose "No" in the UAC prompt
            return no(if e.code().0 as u32 & 0xFFFF == 1223 { CANCELLED.to_string() } else { e.message() }.as_str());
        }
        if info.hProcess.is_invalid() { return no("the admin helper didn't start"); }
        // a restore point can take minutes; a helper that hangs must not block every later change
        let ended = WaitForSingleObject(info.hProcess, 15 * 60 * 1000) == WAIT_OBJECT_0;
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        match code {
            _ if !ended => maybe("the admin helper is taking very long"),
            0 => Ok(()),
            2 => no("the admin helper refused the request (not on its allow-list)"),
            4 => no("the restore point couldn't be created (is System Protection on for C:?), so nothing was changed"),
            _ => maybe("Windows refused one of the changes"),
        }
    }
}
