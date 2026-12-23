//! Admin actions. The window never runs elevated on its own: for each admin action Cosmos Tasks
//! re-launches its own exe through UAC ("runas") as
//!   GalaxyTasks.exe --admin <action> <value>
//! That process validates the pair against the allow-list below, does exactly that, and exits.
//!
//! Allow-list (nothing else can be done elevated):
//!   ifeo                  on|off              Task Manager replacement (sys/ifeo.rs)
//!   taskmgr               1                   start the real Windows Task Manager past the redirect
//!   svc.start             <service name>      any installed service
//!   svc.stop|svc.restart  <service name>      only services not on the Essential list
//!   startup.<Run|Run32|StartupFolder>  <name>|on|off   an existing all-users startup item

use super::reg::{self, Hive, Val};
use super::{ifeo, services, startup};

enum Action { Ifeo(bool), Taskmgr, Svc(String, services::Control), Startup(startup::MachineList, String, bool) }

fn parse(id: &str, value: &str) -> Result<Action, String> {
    match id.split_once('.').unwrap_or((id, "")) {
        ("ifeo", "") => match value { "on" => Ok(Action::Ifeo(true)), "off" => Ok(Action::Ifeo(false)), _ => Err("on or off".into()) },
        ("taskmgr", "") => Ok(Action::Taskmgr),
        ("svc", c) => {
            let c = services::Control::parse(c).ok_or("unknown service control")?;
            if !services::exists(value) { return Err(format!("{value} is not a service")); }
            if c != services::Control::Start && galaxy_procinfo::essential_service(value) { return Err(format!("{value} is essential")); }
            Ok(Action::Svc(value.to_string(), c))
        }
        ("startup", list) => {
            let list = startup::MachineList::parse(list).ok_or("unknown startup list")?;
            let (name, on) = value.rsplit_once('|').ok_or("expected name|on|off")?;
            if !startup::machine_item_exists(list, name) { return Err(format!("{name} is not an all-users startup item")); }
            Ok(Action::Startup(list, name.to_string(), on == "on"))
        }
        _ => Err(format!("{id} is not an allowed action")),
    }
}

/// `--admin` mode. Exit code: 0 done, 2 refused (not allowed), 3 failed.
pub fn run_cli(args: &[String]) -> i32 {
    if args.len() != 2 { return 2; }
    let Ok(a) = parse(&args[0], &args[1]) else { return 2 };
    let r = match a {
        Action::Ifeo(on) => ifeo::set(on),
        Action::Taskmgr => ifeo::launch_windows_taskmgr(&[]),
        Action::Svc(name, c) => services::control(&name, c),
        Action::Startup(list, name, on) => reg::set(Hive::Hklm, &list.approved_key(), &name, &Val::Bin(startup::approved_bytes(on))),
    };
    if r.is_ok() { 0 } else { 3 }
}

fn quote(s: &str) -> String {
    // CommandLineToArgv rules: backslashes before a quote are doubled. Values never contain quotes.
    let trailing = s.chars().rev().take_while(|&c| c == '\\').count();
    format!("\"{s}{}\"", "\\".repeat(trailing))
}

/// Run self elevated with `args` and wait (blocking: worker threads only). Exit code or Err.
/// `Err("cancelled")` when the user said No in the UAC prompt.
pub fn run_elevated(args: &[&str], owner: isize, wait: bool) -> Result<u32, String> {
    use windows::Win32::Foundation::{CloseHandle, HWND};
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::*;
    use windows::core::{HSTRING, w};
    if args.iter().any(|a| a.contains('"')) { return Err("invalid value".into()); }
    let params = HSTRING::from(args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
    let file = HSTRING::from(super::shell::exe_path().as_os_str());
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            hwnd: HWND(owner as _),
            lpVerb: w!("runas"),
            lpFile: windows::core::PCWSTR(file.as_ptr()),
            lpParameters: windows::core::PCWSTR(params.as_ptr()),
            nShow: windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if let Err(e) = ShellExecuteExW(&mut info) {
            return Err(if e.code().0 as u32 & 0xFFFF == 1223 { "cancelled".into() } else { e.message() });
        }
        if info.hProcess.is_invalid() { return Err("the admin helper didn't start".into()); }
        let mut code = 0u32;
        if wait {
            WaitForSingleObject(info.hProcess, INFINITE);
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
        }
        let _ = CloseHandle(info.hProcess);
        Ok(code)
    }
}

/// One allow-listed admin action through UAC (blocking).
pub fn admin(id: &str, value: &str, owner: isize) -> Result<(), String> {
    match run_elevated(&["--admin", id, value], owner, true)? {
        0 => Ok(()),
        2 => Err("the admin helper refused the request (not allowed)".into()),
        _ => Err("Windows refused the change".into()),
    }
}
