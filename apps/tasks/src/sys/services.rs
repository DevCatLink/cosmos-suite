//! Windows services: the list (any user can read it) and start / stop / restart, which only the
//! elevated helper does (Windows asks for admin each time). Services on the shared Essential list
//! (galaxy-procinfo) and every Samsung service can't be stopped or restarted from here.

use windows::Win32::System::Services::*;
use windows::core::{HSTRING, PCWSTR};

struct Handle(SC_HANDLE);
impl Drop for Handle { fn drop(&mut self) { unsafe { let _ = CloseServiceHandle(self.0); } } }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State { Running, Stopped, Pending, Paused }

impl State {
    pub fn name(self) -> &'static str { match self { State::Running => "Running", State::Stopped => "Stopped", State::Pending => "Starting/stopping", State::Paused => "Paused" } }
}

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub description: String,
    pub state: State,
    pub pid: u32,
    /// "Automatic", "Automatic (delayed)", "Manual", "Disabled"
    pub start: &'static str,
    pub essential: bool,
    /// Runs inside a shared svchost (stopping it may stop neighbours that depend on it).
    pub shared: bool,
}

fn scm(access: u32) -> Option<Handle> { unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access).ok().map(Handle) } }

fn config(scm: &Handle, name: &str) -> (&'static str, String) {
    unsafe {
        let Ok(s) = OpenServiceW(scm.0, &HSTRING::from(name), SERVICE_QUERY_CONFIG) else { return ("", String::new()) };
        let s = Handle(s);
        let mut need = 0u32;
        let _ = QueryServiceConfigW(s.0, None, 0, &mut need);
        let mut buf = vec![0u64; need as usize / 8 + 1];
        let mut start = "";
        if QueryServiceConfigW(s.0, Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW), (buf.len() * 8) as u32, &mut need).is_ok() {
            let cfg = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
            start = match cfg.dwStartType { SERVICE_AUTO_START => "Automatic", SERVICE_DEMAND_START => "Manual", SERVICE_DISABLED => "Disabled", _ => "System" };
            if start == "Automatic" {
                let mut d = SERVICE_DELAYED_AUTO_START_INFO::default();
                let p = std::slice::from_raw_parts_mut(&mut d as *mut _ as *mut u8, std::mem::size_of_val(&d));
                if QueryServiceConfig2W(s.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(p), &mut need).is_ok() && d.fDelayedAutostart.as_bool() { start = "Automatic (delayed)"; }
            }
        }
        let _ = QueryServiceConfig2W(s.0, SERVICE_CONFIG_DESCRIPTION, None, &mut need);
        let mut desc = String::new();
        if need > 0 {
            let mut buf = vec![0u64; need as usize / 8 + 1];
            let p = std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 8);
            if QueryServiceConfig2W(s.0, SERVICE_CONFIG_DESCRIPTION, Some(p), &mut need).is_ok() {
                let d = &*(buf.as_ptr() as *const SERVICE_DESCRIPTIONW);
                if !d.lpDescription.is_null() { desc = d.lpDescription.to_string().unwrap_or_default(); } // null = no description
                if desc.starts_with('@') { desc.clear(); }
            }
        }
        (start, desc)
    }
}

/// All Win32 services (blocking ~50–150 ms: run on a worker).
pub fn list() -> Vec<Service> {
    let mut out = vec![];
    let Some(scm) = scm(SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT) else { return out };
    unsafe {
        let (mut need, mut count, mut resume) = (0u32, 0u32, 0u32);
        let _ = EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, None, &mut need, &mut count, Some(&mut resume), PCWSTR::null());
        let mut buf = vec![0u64; need as usize / 8 + 64];
        resume = 0;
        if EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL,
            Some(std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 8)), &mut need, &mut count, Some(&mut resume), PCWSTR::null()).is_err() { return out; }
        for e in std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize) {
            let name = e.lpServiceName.to_string().unwrap_or_default();
            let st = e.ServiceStatusProcess;
            let state = match st.dwCurrentState { SERVICE_RUNNING => State::Running, SERVICE_STOPPED => State::Stopped, SERVICE_PAUSED => State::Paused, _ => State::Pending };
            let (start, description) = config(&scm, &name);
            out.push(Service {
                essential: galaxy_procinfo::essential_service(&name),
                display: e.lpDisplayName.to_string().unwrap_or_default(),
                description, state, pid: st.dwProcessId, start,
                shared: st.dwServiceType.0 & SERVICE_WIN32_SHARE_PROCESS.0 != 0,
                name,
            });
        }
    }
    out.sort_by_key(|s| s.display.to_lowercase());
    out
}

pub fn exists(name: &str) -> bool {
    let Some(scm) = scm(SC_MANAGER_CONNECT) else { return false };
    unsafe { OpenServiceW(scm.0, &HSTRING::from(name), SERVICE_QUERY_STATUS).map(|h| { let _ = Handle(h); }).is_ok() }
}

fn wait_state(s: &Handle, want: SERVICE_STATUS_CURRENT_STATE) -> bool {
    for _ in 0..60 {
        let mut st = SERVICE_STATUS::default();
        if unsafe { QueryServiceStatus(s.0, &mut st) }.is_err() { return false; }
        if st.dwCurrentState == want { return true; }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control { Start, Stop, Restart }

impl Control {
    pub fn id(self) -> &'static str { match self { Control::Start => "start", Control::Stop => "stop", Control::Restart => "restart" } }
    pub fn parse(s: &str) -> Option<Self> { [Control::Start, Control::Stop, Control::Restart].into_iter().find(|c| c.id() == s) }
}

/// Start / stop / restart (elevated helper only; waits up to 15 s per step).
pub fn control(name: &str, c: Control) -> Result<(), String> {
    let scm = scm(SC_MANAGER_CONNECT).ok_or("can't open the service manager")?;
    let s = unsafe { OpenServiceW(scm.0, &HSTRING::from(name), SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS) }.map(Handle).map_err(|e| e.message())?;
    if matches!(c, Control::Stop | Control::Restart) {
        let mut st = SERVICE_STATUS::default();
        // refused (it can't be stopped, or others depend on it): say so now instead of after 15 s
        if let Err(e) = unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut st) } && !matches!(e.code().0 as u32 & 0xFFFF, 1061 | 1062) { return Err(e.message()); }
        if !wait_state(&s, SERVICE_STOPPED) { return Err(format!("{name} didn't stop")); }
    }
    if matches!(c, Control::Start | Control::Restart) {
        unsafe { StartServiceW(s.0, None) }.map_err(|e| e.message())?;
        if !wait_state(&s, SERVICE_RUNNING) { return Err(format!("{name} didn't start")); }
    }
    Ok(())
}
