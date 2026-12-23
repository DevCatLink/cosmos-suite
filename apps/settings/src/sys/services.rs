//! Windows services: read start type/state (any user), change start type (elevated helper only).

use windows::Win32::System::Services::*;
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Start { Auto, Delayed, Manual, Disabled, Boot }

impl Start {
    pub fn id(self) -> &'static str {
        match self { Start::Auto => "auto", Start::Delayed => "delayed", Start::Manual => "manual", Start::Disabled => "disabled", Start::Boot => "boot" }
    }
    /// Only these can be set by the helper (never boot/system drivers).
    pub fn parse(s: &str) -> Option<Self> {
        [Start::Auto, Start::Delayed, Start::Manual, Start::Disabled].into_iter().find(|t| t.id() == s)
    }
    pub fn label(self) -> &'static str {
        match self { Start::Auto => "Automatic", Start::Delayed => "Automatic (delayed)", Start::Manual => "Manual", Start::Disabled => "Disabled", Start::Boot => "Boot/system" }
    }
}

struct Handle(SC_HANDLE);
impl Drop for Handle { fn drop(&mut self) { unsafe { let _ = CloseServiceHandle(self.0); } } }

fn open(name: &str, access: u32, scm_access: u32) -> Option<(Handle, Handle)> {
    unsafe {
        let scm = Handle(OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), scm_access).ok()?);
        let svc = Handle(OpenServiceW(scm.0, &HSTRING::from(name), access).ok()?);
        Some((scm, svc))
    }
}

pub struct Info { pub start: Start, pub running: bool }

/// None when the service doesn't exist on this PC.
pub fn query(name: &str) -> Option<Info> {
    let (_scm, s) = open(name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS, SC_MANAGER_CONNECT)?;
    unsafe {
        let mut need = 0u32;
        let _ = QueryServiceConfigW(s.0, None, 0, &mut need);
        let mut buf = vec![0u64; (need as usize / 8) + 1];
        QueryServiceConfigW(s.0, Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW), (buf.len() * 8) as u32, &mut need).ok()?;
        let cfg = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
        let mut start = match cfg.dwStartType {
            SERVICE_AUTO_START => Start::Auto,
            SERVICE_DEMAND_START => Start::Manual,
            SERVICE_DISABLED => Start::Disabled,
            _ => Start::Boot,
        };
        if start == Start::Auto {
            let mut d = SERVICE_DELAYED_AUTO_START_INFO::default();
            let p = std::slice::from_raw_parts_mut(&mut d as *mut _ as *mut u8, std::mem::size_of_val(&d));
            if QueryServiceConfig2W(s.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(p), &mut need).is_ok() && d.fDelayedAutostart.as_bool() { start = Start::Delayed; }
        }
        let mut st = SERVICE_STATUS::default();
        let running = QueryServiceStatus(s.0, &mut st).is_ok() && st.dwCurrentState != SERVICE_STOPPED;
        Some(Info { start, running })
    }
}

/// Is this service certainly not on this PC (any more)?
pub fn gone(name: &str) -> bool {
    use windows::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST;
    unsafe {
        let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) else { return false };
        let scm = Handle(scm);
        match OpenServiceW(scm.0, &HSTRING::from(name), SERVICE_QUERY_CONFIG) { Ok(s) => { drop(Handle(s)); false } Err(e) => e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() }
    }
}

/// Set the start type and stop (Manual/Disabled) or start (Automatic) the service. Elevated helper only.
pub fn set(name: &str, start: Start) -> Result<(), String> {
    let (_scm, s) = open(name, SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS | SERVICE_STOP | SERVICE_START, SC_MANAGER_CONNECT)
        .ok_or_else(|| format!("{name}: can't open the service"))?;
    unsafe {
        let ty = match start { Start::Auto | Start::Delayed => SERVICE_AUTO_START, Start::Manual => SERVICE_DEMAND_START, _ => SERVICE_DISABLED };
        ChangeServiceConfigW(s.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), ty, SERVICE_ERROR(SERVICE_NO_CHANGE), PCWSTR::null(), PCWSTR::null(),
            None, PCWSTR::null(), PCWSTR::null(), PCWSTR::null(), PCWSTR::null()).map_err(|e| format!("{name}: {e}"))?;
        if matches!(start, Start::Auto | Start::Delayed) {
            let d = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: (start == Start::Delayed).into() };
            let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&d as *const _ as _));
            let _ = StartServiceW(s.0, None);
        } else {
            let mut st = SERVICE_STATUS::default();
            let _ = ControlService(s.0, SERVICE_CONTROL_STOP, &mut st);
        }
    }
    Ok(())
}

pub struct Running { pub name: String, pub display: String, pub pid: u32 }

/// Running Win32 services with the process that hosts them.
pub fn running() -> Vec<Running> { list(SERVICE_ACTIVE) }

/// Every installed Win32 service (pid 0 = stopped).
pub fn all() -> Vec<Running> { list(SERVICE_STATE_ALL) }

fn list(state: ENUM_SERVICE_STATE) -> Vec<Running> {
    let mut out = vec![];
    unsafe {
        let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE) else { return out };
        let scm = Handle(scm);
        let mut need = 0u32;
        let mut count = 0u32;
        let mut resume = 0u32;
        let _ = EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, state, None, &mut need, &mut count, Some(&mut resume), PCWSTR::null());
        let mut buf = vec![0u64; need as usize / 8 + 64];
        resume = 0;
        if EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, state,
            Some(std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 8)), &mut need, &mut count, Some(&mut resume), PCWSTR::null()).is_err() { return out; }
        let list = std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize);
        for e in list {
            out.push(Running { name: e.lpServiceName.to_string().unwrap_or_default(), display: e.lpDisplayName.to_string().unwrap_or_default(), pid: e.ServiceStatusProcess.dwProcessId });
        }
    }
    out
}
