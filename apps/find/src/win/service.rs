//! What Windows starts: tells it the state and ends when asked to.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::core::{PCWSTR, PWSTR, w};

use super::server::{Server, data_in};

pub const NAME: PCWSTR = w!("CosmosFind");

static STOP: AtomicIsize = AtomicIsize::new(0);
static STATUS: AtomicIsize = AtomicIsize::new(0);

pub fn run() -> windows::core::Result<()> {
    let table = [SERVICE_TABLE_ENTRYW { lpServiceName: PWSTR(NAME.as_ptr() as _), lpServiceProc: Some(main) }, SERVICE_TABLE_ENTRYW::default()];
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }
}

fn say(state: SERVICE_STATUS_CURRENT_STATE, error: u32) {
    let takes = if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_PRESHUTDOWN } else { 0 };
    let hint = if state == SERVICE_RUNNING || state == SERVICE_STOPPED { 0 } else { 20_000 };
    let s = SERVICE_STATUS { dwServiceType: SERVICE_WIN32_OWN_PROCESS, dwCurrentState: state, dwControlsAccepted: takes, dwWin32ExitCode: error, dwWaitHint: hint, ..Default::default() };
    unsafe { let _ = SetServiceStatus(SERVICE_STATUS_HANDLE(STATUS.load(Ordering::Acquire) as _), &s); }
}

unsafe extern "system" fn control(code: u32, _: u32, _: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    match code {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_PRESHUTDOWN => {
            say(SERVICE_STOP_PENDING, 0);
            unsafe { let _ = SetEvent(HANDLE(STOP.load(Ordering::Acquire) as _)); }
            0
        }
        SERVICE_CONTROL_INTERROGATE => 0,
        _ => ERROR_CALL_NOT_IMPLEMENTED.0,
    }
}

unsafe extern "system" fn main(_: u32, _: *mut PWSTR) {
    unsafe {
        let Ok(stop) = CreateEventW(None, true, false, None) else { return };
        STOP.store(stop.0 as isize, Ordering::Release);
        let Ok(h) = RegisterServiceCtrlHandlerExW(NAME, Some(control), None) else { return };
        STATUS.store(h.0 as isize, Ordering::Release);
        say(SERVICE_RUNNING, 0);
        let data = std::env::current_exe().ok().and_then(|e| data_in(&e));
        let r = Server::new(data, stop).run();
        say(SERVICE_STOPPED, r.map_or_else(|e| WIN32_ERROR::from_error(&e).map_or(1, |w| w.0), |_| 0));
    }
}
