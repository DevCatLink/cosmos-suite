//! GalaxyShare.exe: the standalone host of the `galaxy_share` library (tray icon, own pop-ups).
//! When Cosmos Taskbar hosts Cosmos Share, starting this exe just forwards its command line
//! (`--send`, `--pair`, `--live-action`, file paths) to the taskbar and exits.

#![windows_subsystem = "windows"]

use galaxy_share::{HostHooks, StartError};

fn fatal(msg: &str) {
    let m = windows::core::HSTRING::from(format!("Cosmos Share couldn't start:\n\n{msg}"));
    unsafe { windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &m, windows::core::w!("Cosmos Share"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR); }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match galaxy_share::start(HostHooks { args: args.clone(), ..Default::default() }) {
        Ok(h) => { if let Some(e) = h.wait() { fatal(&e); } }
        Err(StartError::AlreadyRunning) => { galaxy_share::forward(&args); }
        Err(StartError::Failed(e)) => fatal(&e),
    }
}
