//! Windows Firewall, the right way: read the rules through the firewall COM API (no elevation,
//! not affected by the Windows display language), and change them only with one UAC-elevated
//! `netsh` run for this exe's rules. The firewall itself is never turned off.
//!
//! Cosmos Share's rules: inbound TCP 47820 (Cosmos Link) + 47821 (Quick Share) and UDP 5353
//! (mDNS), for this program only, from the local subnet only, on Private and Public networks
//! (home Wi-Fi is often marked Public, and so is a phone hotspot).

use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::NetworkManagement::WindowsFirewall::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, IDispatch};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::System::Variant::{VariantClear, VARIANT};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

pub const RULE: &str = "Galaxy Share";
pub const QS_PORT: u16 = 47821;

fn exe() -> String { std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default() }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// An enabled allow rule for this exe covers the current network type.
    Allowed,
    /// No allow rule for the current network type (`public`: the network is marked Public).
    Missing { public: bool },
    /// An enabled block rule for this exe (e.g. someone clicked Cancel on Windows' prompt).
    Blocked,
    /// The firewall API didn't answer (assume nothing).
    Unknown,
}

/// Check this exe's inbound rules against the current network profile. Call off the UI thread.
pub fn status() -> Status {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let Ok(p): windows::core::Result<INetFwPolicy2> = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) else { return Status::Unknown };
        let current = p.CurrentProfileTypes().unwrap_or(0);
        let public = current & NET_FW_PROFILE2_PUBLIC.0 != 0;
        let Ok(rules) = p.Rules() else { return Status::Unknown };
        let Ok(e) = rules._NewEnum().and_then(|u| u.cast::<IEnumVARIANT>()) else { return Status::Unknown };
        let me = exe().to_lowercase();
        let (mut allowed, mut blocked) = (false, false);
        loop {
            let mut v = [VARIANT::default()];
            let mut n = 0u32;
            if e.Next(&mut v, &mut n).is_err() || n == 0 { break; }
            let rule = { let d: &Option<IDispatch> = &v[0].Anonymous.Anonymous.Anonymous.pdispVal; d.as_ref().and_then(|d| d.cast::<INetFwRule>().ok()) };
            let _ = VariantClear(&mut v[0]);
            let Some(r) = rule else { continue };
            let app = r.ApplicationName().map(|b| String::from_utf16_lossy(&b).to_lowercase()).unwrap_or_default();
            if app != me || r.Direction().ok() != Some(NET_FW_RULE_DIR_IN) || !r.Enabled().map(|b| b.as_bool()).unwrap_or(false) { continue; }
            if r.Profiles().unwrap_or(0) & current == 0 { continue; }
            match r.Action() { Ok(a) if a == NET_FW_ACTION_BLOCK => blocked = true, Ok(a) if a == NET_FW_ACTION_ALLOW => allowed = true, _ => {} }
        }
        // a block rule wins over allow rules in Windows Firewall
        if blocked { Status::Blocked } else if allowed { Status::Allowed } else { Status::Missing { public } }
    }
}

/// Run a program elevated (one UAC prompt) and wait. Ok when it exited with 0.
fn elevated(program: &str, args: &str) -> Result<(), String> {
    let verb = HSTRING::from("runas");
    let file = HSTRING::from(program);
    let params = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|_| "Windows didn't allow the change (the permission prompt was declined).".to_string())?;
        if info.hProcess.is_invalid() { return Ok(()); }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if code == 0 { Ok(()) } else { Err(format!("netsh failed (exit code {code})")) }
    }
}

/// Replace this exe's rules (including block rules Windows created) with Cosmos Share's allow rules.
pub fn add() -> Result<(), String> {
    let e = exe();
    let common = format!("dir=in action=allow program=\"{e}\" enable=yes profile=private,public,domain remoteip=localsubnet");
    elevated("cmd.exe", &format!(
        "/c netsh advfirewall firewall delete rule name=all program=\"{e}\" >nul 2>&1 & \
         netsh advfirewall firewall add rule name=\"{RULE} (TCP)\" {common} protocol=TCP localport={},{QS_PORT} \
         description=\"Cosmos Share: phone transfers and Cosmos Link\" && \
         netsh advfirewall firewall add rule name=\"{RULE} (mDNS)\" {common} protocol=UDP localport=5353 \
         description=\"Cosmos Share: lets phones find this laptop\"",
        galaxy_link_proto::DEFAULT_PORT))
}

/// Remove every inbound rule for this exe.
pub fn remove() -> Result<(), String> {
    elevated("netsh.exe", &format!("advfirewall firewall delete rule name=all program=\"{}\"", exe()))
}
