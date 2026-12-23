//! Scheduled tasks (Task Scheduler COM). Reading works for any user; enabling/disabling the
//! Microsoft telemetry tasks happens only in the elevated helper.

use windows::Win32::System::Com::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::BSTR;

fn task(path: &str) -> windows::core::Result<IRegisteredTask> {
    let (folder, name) = path.rsplit_once('\\').unwrap_or(("\\", path));
    let folder = if folder.is_empty() { "\\" } else { folder };
    unsafe {
        let svc: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        svc.Connect(&VARIANT::default(), &VARIANT::default(), &VARIANT::default(), &VARIANT::default())?;
        let f = svc.GetFolder(&BSTR::from(folder))?;
        f.GetTask(&BSTR::from(name))
    }
}

/// None when the task doesn't exist (or can't be read).
pub fn enabled(path: &str) -> Option<bool> {
    let t = task(path).ok()?;
    unsafe { t.Enabled().ok().map(|b| b.as_bool()) }
}

/// Is this task certainly not on this PC (any more)?
pub fn gone(path: &str) -> bool {
    // ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND: no such task / folder
    task(path).is_err_and(|e| matches!(e.code().0 as u32, 0x8007_0002 | 0x8007_0003))
}

pub fn set_enabled(path: &str, on: bool) -> Result<(), String> {
    let t = task(path).map_err(|e| format!("{path}: {e}"))?;
    unsafe { t.SetEnabled(on.into()).map_err(|e| format!("{path}: {e}")) }
}
