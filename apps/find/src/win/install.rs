//! Switching the service on and off. Both need an administrator; Windows asks for that once.
//!
//! The service runs with Windows' own rights, so its program must not be one that any other program can
//! replace: it is copied to `Program Files`, where only administrators may write.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::CreateDirectoryW;
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{Error, PCWSTR, PWSTR, Result, w};

use super::service::NAME;
use super::wide;

struct Sc(SC_HANDLE);
impl Drop for Sc { fn drop(&mut self) { unsafe { let _ = CloseServiceHandle(self.0); } } }

fn suite() -> Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None)?;
        let s = p.to_string();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        Ok(PathBuf::from(s.map_err(|_| Error::from(E_FAIL))?).join("Cosmos Suite"))
    }
}
pub fn program() -> Result<PathBuf> { Ok(suite()?.join("Find").join("GalaxyFind.exe")) }

fn io(e: std::io::Error) -> Error { WIN32_ERROR(e.raw_os_error().map_or(ERROR_GEN_FAILURE.0, |c| c as u32)).to_hresult().into() }
fn path(p: &Path) -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() }

/// A folder that only administrators and Windows can change; `open` = everyone may look into it.
fn folder(p: &Path, open: bool) -> Result<()> {
    if p.is_dir() {
        // someone else's link in our place would send the program elsewhere
        return if std::fs::symlink_metadata(p).map_err(io)?.file_type().is_symlink() { Err(E_ACCESSDENIED.into()) } else { Ok(()) };
    }
    let sddl = wide(if open { "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FRFX;;;BU)" } else { "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)" });
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None)?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let r = CreateDirectoryW(PCWSTR(path(p).as_ptr()), Some(&sa));
        LocalFree(Some(HLOCAL(sd.0)));
        r
    }
}

fn state(s: &Sc) -> SERVICE_STATUS_CURRENT_STATE {
    let mut st = SERVICE_STATUS::default();
    if unsafe { QueryServiceStatus(s.0, &mut st) }.is_ok() { st.dwCurrentState } else { SERVICE_STOPPED }
}

fn stop(s: &Sc) -> Result<()> {
    let mut st = SERVICE_STATUS::default();
    if state(s) == SERVICE_STOPPED { return Ok(()); }
    unsafe { let _ = ControlService(s.0, SERVICE_CONTROL_STOP, &mut st); }
    let t = Instant::now();
    while state(s) != SERVICE_STOPPED {
        if t.elapsed() > Duration::from_secs(30) { return Err(ERROR_SERVICE_REQUEST_TIMEOUT.to_hresult().into()); }
        std::thread::sleep(Duration::from_millis(100));
    }
    // the process ends a moment after it said so, and holds its file until then
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}

pub fn install() -> Result<()> {
    let r = set_up();
    // nothing half done stays behind
    if r.is_err() { let _ = uninstall(); }
    r
}

fn set_up() -> Result<()> {
    unsafe {
        let m = Sc(OpenSCManagerW(None, None, SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?);
        let old = OpenServiceW(m.0, NAME, SERVICE_ALL_ACCESS).ok().map(Sc);
        if let Some(s) = &old { stop(s)?; }
        let exe = program()?;
        let dir = exe.parent().expect("has a folder");
        folder(&suite()?, true)?;
        folder(dir, true)?;
        folder(&dir.join("data"), false)?;
        let new = exe.with_extension("new");
        std::fs::copy(std::env::current_exe().map_err(io)?, &new).map_err(io)?;
        std::fs::rename(&new, &exe).map_err(io)?;
        let line = wide(&format!("\"{}\" --service", exe.display()));
        let s = match old {
            Some(s) => {
                ChangeServiceConfigW(s.0, SERVICE_WIN32_OWN_PROCESS, SERVICE_AUTO_START, SERVICE_ERROR_NORMAL, PCWSTR(line.as_ptr()), None, None, None, None, None, None)?;
                s
            }
            None => Sc(CreateServiceW(m.0, NAME, w!("Cosmos file search"), SERVICE_ALL_ACCESS, SERVICE_WIN32_OWN_PROCESS, SERVICE_AUTO_START, SERVICE_ERROR_NORMAL, PCWSTR(line.as_ptr()), None, None, None, None, None)?),
        };
        let mut text = wide("Keeps the names of the files on this PC, so that Cosmos Taskbar and Cosmos Files find them at once. Nothing leaves the PC.");
        let d = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(text.as_mut_ptr()) };
        let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DESCRIPTION, Some(&d as *const _ as _));
        // of all the rights Windows itself has, only these: act as the person asking, pass through folders, read the drive's table
        let mut rights: Vec<u16> = "SeImpersonatePrivilege\0SeChangeNotifyPrivilege\0SeManageVolumePrivilege\0\0".encode_utf16().collect();
        let p = SERVICE_REQUIRED_PRIVILEGES_INFOW { pmszRequiredPrivileges: PWSTR(rights.as_mut_ptr()) };
        match ChangeServiceConfig2W(s.0, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO, Some(&p as *const _ as _)) {
            Err(e) if e.code() != ERROR_INVALID_LEVEL.to_hresult() => return Err(e), // Wine doesn't know this setting
            _ => {}
        }
        // start again after a crash, but not for ever
        let mut again = [SC_ACTION { Type: SC_ACTION_RESTART, Delay: 5_000 }, SC_ACTION { Type: SC_ACTION_RESTART, Delay: 60_000 }, SC_ACTION { Type: SC_ACTION_NONE, Delay: 0 }];
        let f = SERVICE_FAILURE_ACTIONSW { dwResetPeriod: 86_400, cActions: 3, lpsaActions: again.as_mut_ptr(), ..Default::default() };
        let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_FAILURE_ACTIONS, Some(&f as *const _ as _));
        StartServiceW(s.0, None)
    }
}

pub fn uninstall() -> Result<()> {
    unsafe {
        let m = Sc(OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?);
        match OpenServiceW(m.0, NAME, SERVICE_ALL_ACCESS) {
            Ok(s) => { let s = Sc(s); stop(&s)?; DeleteService(s.0)?; }
            Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => {}
            Err(e) => return Err(e),
        }
    }
    let exe = program()?;
    let dir = exe.parent().expect("has a folder");
    // only what we put there ourselves
    for l in 'A'..='Z' { for e in ["list", "new"] { let _ = std::fs::remove_file(dir.join("data").join(format!("{l}.{e}"))); } }
    for f in [exe.clone(), exe.with_extension("new")] { let _ = std::fs::remove_file(f); }
    for d in [dir.join("data").as_path(), dir, &suite()?] { let _ = std::fs::remove_dir(d); }
    Ok(())
}

/// Runs this program again as administrator and waits for it. Windows shows its question.
pub fn as_admin(arg: &str) -> Result<u32> {
    let exe = path(&std::env::current_exe().map_err(io)?);
    let arg = wide(arg);
    let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC, lpVerb: w!("runas"), lpFile: PCWSTR(exe.as_ptr()), lpParameters: PCWSTR(arg.as_ptr()), nShow: SW_HIDE.0, ..Default::default() };
    unsafe {
        ShellExecuteExW(&mut i)?;
        WaitForSingleObject(i.hProcess, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(i.hProcess, &mut code)?;
        let _ = CloseHandle(i.hProcess);
        Ok(code)
    }
}

pub fn is_admin() -> bool { unsafe { IsUserAnAdmin().as_bool() } }
