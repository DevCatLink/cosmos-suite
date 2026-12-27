//! Programs whose sound can be recorded on its own: which ones there are, and which process to listen to.

use std::collections::HashMap;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::core::Interface;

use super::model::Kind;

/// Process, its parent, its file name.
type Proc = (u32, u32, String);

fn processes() -> Vec<Proc> {
    let mut v = Vec::new();
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(s, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            v.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
            more = Process32NextW(s, &mut e).is_ok();
        }
        let _ = CloseHandle(s);
    }
    v
}

/// The process everything else of this program hangs on. Browsers and the like have many with one name.
/// Of several programs with this name, the one with the most processes below it.
fn root(all: &[Proc], exe: &str) -> Option<u32> {
    let same: HashMap<u32, u32> = all.iter().filter(|p| p.2.eq_ignore_ascii_case(exe)).map(|p| (p.0, p.1)).collect();
    let mut count: HashMap<u32, usize> = HashMap::new();
    for &pid in same.keys() {
        let mut at = pid;
        // ids are used again: parents can form a ring
        for _ in 0..32 { match same.get(&at) { Some(p) if same.contains_key(p) && *p != at => at = *p, _ => break } }
        *count.entry(at).or_default() += 1;
    }
    count.into_iter().max_by_key(|(pid, n)| (*n, std::cmp::Reverse(*pid))).map(|x| x.0)
}

/// A running program.
pub struct Running { pub pid: u32, handle: HANDLE }
impl Running {
    pub fn find(exe: &str) -> Option<Running> {
        let pid = root(&processes(), exe)?;
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        Some(Running { pid, handle })
    }
    pub fn alive(&self) -> bool { unsafe { WaitForSingleObject(self.handle, 0) == WAIT_TIMEOUT } }
}
impl Drop for Running { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.handle); } } }

/// Programs that have a sound session on the default device.
fn with_sound() -> Vec<u32> {
    let go = || -> windows::core::Result<Vec<u32>> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let m: IAudioSessionManager2 = en.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
            let list = m.GetSessionEnumerator()?;
            Ok((0..list.GetCount()?).filter_map(|i| list.GetSession(i).ok()?.cast::<IAudioSessionControl2>().ok()?.GetProcessId().ok()).filter(|p| *p != 0).collect())
        }
    };
    go().unwrap_or_default()
}

/// What can be chosen, by file name: programs with sound first, then those with a window.
pub fn list(windows: &[Kind]) -> Vec<String> {
    let all = processes();
    let me = std::process::id();
    let sound = with_sound();
    let names = sound.iter().filter(|p| **p != me).filter_map(|p| all.iter().find(|x| x.0 == *p).map(|x| x.2.clone()));
    let open = windows.iter().filter_map(|k| if let Kind::Window { exe, .. } = k { Some(exe.clone()) } else { None });
    let mut v: Vec<String> = Vec::new();
    for n in names.chain(open) {
        let skip = n.is_empty() || ["explorer.exe", "svchost.exe", "GalaxyRecord.exe", "ShellExperienceHost.exe"].iter().any(|x| x.eq_ignore_ascii_case(&n));
        if !skip && !v.iter().any(|x| x.eq_ignore_ascii_case(&n)) { v.push(n); }
    }
    v
}

/// "discord.exe" as people write it.
pub fn name(exe: &str) -> String {
    let stem = exe.rsplit_once('.').map_or(exe, |x| x.0);
    let mut c = stem.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_main_process() {
        let p = |a, b, n: &str| (a, b, n.to_string());
        let all = [p(4, 0, "System"), p(10, 4, "explorer.exe"), p(20, 10, "Chrome.exe"), p(21, 20, "chrome.exe"), p(22, 21, "chrome.exe"), p(30, 999, "chrome.exe"), p(40, 41, "ring.exe"), p(41, 40, "ring.exe")];
        assert_eq!(root(&all, "chrome.EXE"), Some(20));
        assert_eq!(root(&all, "game.exe"), None);
        assert!(root(&all, "ring.exe").is_some());
        assert_eq!((name("discord.exe"), name("a.b.exe"), name("")), ("Discord".into(), "A.b".into(), "".into()));
    }

    #[test]
    fn finds_itself() {
        let me = std::env::current_exe().unwrap();
        let r = Running::find(&me.file_name().unwrap().to_string_lossy()).unwrap();
        assert!(r.pid == std::process::id() && r.alive());
        assert!(!list(&[Kind::Window { hwnd: 1, exe: "x.exe".into(), class: "".into(), title: "".into() }]).is_empty());
    }
}
