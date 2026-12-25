//! The list of taskbar buttons: top-level windows filtered the way the Windows taskbar does it,
//! grouped by AppUserModelID (falling back to the process path) and merged with the pinned apps.
//! Rebuilt only when a window event arrives (see hooks.rs); a rebuild is a single EnumWindows
//! pass with per-window facts (AUMID, exe) cached, well under a millisecond.

use std::collections::{HashMap, HashSet};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR};

use crate::config::{Pin, norm, same_path};

#[derive(Clone, Debug)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    pub minimized: bool,
    pub flashing: bool,
}

#[derive(Clone, Debug)]
pub struct Group {
    /// Stable identity: "pin:<n>" style keys are avoided so reordering pins keeps icons cached.
    pub key: String,
    pub name: String,
    pub aumid: Option<String>,
    pub exe: Option<String>,
    /// Index into Config::pins.
    pub pin: Option<usize>,
    pub suite: bool,
    pub windows: Vec<Win>,
}

impl Group {
    pub fn hwnds(&self) -> impl Iterator<Item = HWND> + '_ { self.windows.iter().map(|w| HWND(w.hwnd as _)) }
}

#[derive(Clone, Default)]
struct Info { aumid: Option<String>, exe: Option<String>, tries: u8 }

#[derive(Default)]
pub struct Tasks {
    pub groups: Vec<Group>,
    /// Root window of the foreground window (0 when the desktop / our bar is in front).
    pub active: isize,
    info: HashMap<isize, Info>,
    /// Session order of unpinned groups (first seen first; drag-and-drop changes it).
    order: Vec<String>,
    /// Window order inside groups (creation order, like Windows).
    seen: Vec<isize>,
    pub flashing: HashSet<isize>,
    /// Most recently active windows first (for clicks on multi-window groups).
    mru: Vec<isize>,
    /// Friendly names from the icon loader (AUMID display names, exe FileDescription).
    pub names: HashMap<String, String>,
}

pub fn pin_key(p: &Pin) -> String {
    match (&p.aumid, &p.path) {
        (Some(a), _) => format!("aumid:{}", a.to_lowercase()),
        (None, Some(path)) => format!("exe:{}", norm(path)),
        _ => format!("name:{}", p.name.to_lowercase()),
    }
}

fn pin_matches(p: &Pin, aumid: Option<&str>, exe: Option<&str>) -> bool {
    if let (Some(pa), Some(wa)) = (p.aumid.as_deref(), aumid)
        && pa.eq_ignore_ascii_case(wa) { return true; }
    // path match only when the AUMIDs can't disagree (one side has none)
    same_path(p.path.as_deref(), exe) && (p.aumid.is_none() || aumid.is_none())
}

fn wstr(buf: &[u16]) -> String { String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]) }

pub fn title(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn class(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as _, 4) }.is_ok() && c != 0
}

/// Would the Windows taskbar show a button for this window?
fn is_task_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() { return false; }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
        if !ex.contains(WS_EX_APPWINDOW)
            && (ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) || !owner.is_invalid()) { return false; }
        if cloaked(h) { return false; }
        // the desktop and the shell's own bars
        !matches!(class(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
    }
}

/// The program a running file belongs to: an update renames the running exe out of the way
/// ("GalaxyFiles.exe.old"), and Windows shows such a file as a blank page.
fn installed_exe(path: String, is_file: impl Fn(&str) -> bool) -> String {
    let name = path.rfind('\\').map_or(0, |i| i + 1);
    match path[name..].to_ascii_lowercase().find(".exe.") {
        Some(i) if is_file(&path[..name + i + 4]) => path[..name + i + 4].to_string(),
        _ => path,
    }
}

pub fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        ok.then(|| installed_exe(String::from_utf16_lossy(&buf[..n as usize]), |p| std::path::Path::new(p).is_file()))
    }
}

/// AUMID of a packaged process (UWP and packaged Win32 apps such as WinUI 3 apps).
fn package_aumid(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        let r = crate::ffi::GetApplicationUserModelId(p, &mut n, PWSTR(buf.as_mut_ptr()));
        let _ = CloseHandle(p);
        (r == 0).then(|| wstr(&buf)).filter(|s| !s.is_empty())
    }
}

/// The window's explicit AUMID (PKEY_AppUserModel_ID in its property store).
fn window_aumid(h: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        // PKEY_AppUserModel_ID
        let key = windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
        let v = store.GetValue(&key).ok()?;
        let s = PropVariantToStringAlloc(&v).ok()?;
        let out = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as _));
        out.filter(|s| !s.is_empty())
    }
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    pid
}

/// The processes "End task" ends for these windows. Never Explorer (it is the desktop), the frame
/// host that all Store apps share, this process (it hosts Share, Record and Select windows), or a
/// process Windows can't live without.
pub fn endable(hwnds: impl Iterator<Item = HWND>) -> Vec<u32> {
    let mut v: Vec<u32> = Vec::new();
    for h in hwnds {
        let mut pid = pid_of(h);
        if class(h) == "ApplicationFrameWindow" {
            // a Store app: the app itself, not the frame around it (gone from it while suspended)
            let core = unsafe { FindWindowExW(Some(h), None, windows::core::w!("Windows.UI.Core.CoreWindow"), None) }.unwrap_or_default();
            if core.is_invalid() { continue; }
            pid = pid_of(core);
        }
        if pid == 0 || pid == std::process::id() || v.contains(&pid) { continue; }
        // (no path: a protected process, ending it would be refused anyway)
        let Some(path) = process_path(pid) else { continue };
        if ["explorer", "applicationframehost", "shellexperiencehost", "startmenuexperiencehost", "sihost", "dwm"].contains(&exe_stem(&path).to_lowercase().as_str()) || critical(pid) { continue; }
        v.push(pid);
    }
    v
}

fn critical(pid: u32) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true };
        let mut c = BOOL(0);
        let ok = IsProcessCritical(p, &mut c).is_ok();
        let _ = CloseHandle(p);
        !ok || c.as_bool()
    }
}

/// End a process at once. False: Windows refused (it runs as administrator).
pub fn end(pid: u32) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) else { return false };
        let ok = TerminateProcess(p, 1).is_ok();
        let _ = CloseHandle(p);
        ok
    }
}

fn lookup(h: HWND) -> Info {
    let pid = pid_of(h);
    let mut exe = process_path(pid);
    let mut aumid = window_aumid(h).or_else(|| package_aumid(pid));
    if class(h) == "ApplicationFrameWindow" {
        // UWP: the frame belongs to ApplicationFrameHost; the app lives in a CoreWindow child
        let core = unsafe { FindWindowExW(Some(h), None, windows::core::w!("Windows.UI.Core.CoreWindow"), None) }.unwrap_or_default();
        if !core.is_invalid() {
            let cpid = pid_of(core);
            if aumid.is_none() { aumid = package_aumid(cpid); }
            exe = process_path(cpid).or(exe);
        }
    }
    Info { aumid, exe, tries: 0 }
}

fn exe_stem(p: &str) -> String {
    std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

impl Tasks {
    /// Rebuild the group list. `own` are our own windows (never shown).
    pub fn rebuild(&mut self, pins: &[Pin], own: &[HWND]) {
        let mut wins: Vec<HWND> = Vec::with_capacity(64);
        unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h); }
            BOOL(1)
        }
        unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut wins as *mut _ as isize)); }
        wins.retain(|h| !own.contains(h) && is_task_window(*h));
        let alive: HashSet<isize> = wins.iter().map(|h| h.0 as isize).collect();
        self.info.retain(|k, _| alive.contains(k));
        self.seen.retain(|k| alive.contains(k));
        self.flashing.retain(|k| alive.contains(k));
        for h in &wins {
            let k = h.0 as isize;
            if !self.seen.contains(&k) { self.seen.push(k); }
            // apps may set their AUMID just after creating the window: look again a few times
            let tries = self.info.get(&k).map(|i| if i.aumid.is_some() { u8::MAX } else { i.tries }).unwrap_or(0);
            if tries < 4 {
                let mut i = lookup(*h);
                i.tries = tries + 1;
                self.info.insert(k, i);
            }
        }

        let mut groups: Vec<Group> = pins.iter().enumerate().map(|(i, p)| Group {
            key: pin_key(p), name: p.name.clone(), aumid: p.aumid.clone(), exe: p.path.clone(), pin: Some(i), suite: p.suite, windows: Vec::new(),
        }).collect();
        let mut by_key: HashMap<String, usize> = groups.iter().enumerate().map(|(i, g)| (g.key.clone(), i)).collect();
        for &k in &self.seen {
            let h = HWND(k as _);
            let info = self.info.get(&k).cloned().unwrap_or_default();
            let win = Win { hwnd: k, title: title(h), minimized: unsafe { IsIconic(h).as_bool() }, flashing: self.flashing.contains(&k) };
            let gi = match pins.iter().position(|p| pin_matches(p, info.aumid.as_deref(), info.exe.as_deref())) {
                Some(pi) => pi,
                None => {
                    let key = match (&info.aumid, &info.exe) {
                        (Some(a), _) => format!("aumid:{}", a.to_lowercase()),
                        (None, Some(e)) => format!("exe:{}", norm(e)),
                        _ => format!("hwnd:{k}"),
                    };
                    *by_key.entry(key.clone()).or_insert_with(|| {
                        let name = self.names.get(&key).cloned()
                            .or_else(|| info.exe.as_deref().map(exe_stem))
                            .unwrap_or_else(|| win.title.clone());
                        groups.push(Group { key, name, aumid: info.aumid.clone(), exe: info.exe.clone(), pin: None, suite: false, windows: Vec::new() });
                        groups.len() - 1
                    })
                }
            };
            groups[gi].windows.push(win);
        }
        // unpinned groups keep their place across rebuilds; new ones go to the end
        for g in groups.iter().filter(|g| g.pin.is_none()) {
            if !self.order.contains(&g.key) { self.order.push(g.key.clone()); }
        }
        let live: HashSet<&str> = groups.iter().map(|g| g.key.as_str()).collect();
        self.order.retain(|k| live.contains(k.as_str()));
        let order = &self.order;
        groups.sort_by_key(|g| match g.pin {
            Some(i) => (0usize, i),
            None => (1, order.iter().position(|k| *k == g.key).unwrap_or(usize::MAX)),
        });
        self.groups = groups;
        self.update_active();
    }

    pub fn update_active(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        let root = unsafe { GetAncestor(fg, GA_ROOTOWNER) };
        self.active = if root.is_invalid() { fg.0 as isize } else { root.0 as isize };
        self.mru.retain(|&h| h != self.active);
        self.mru.insert(0, self.active);
        self.mru.truncate(64);
        if self.flashing.remove(&self.active) {
            for g in &mut self.groups { for w in &mut g.windows { if w.hwnd == self.active { w.flashing = false; } } }
        }
        for g in &mut self.groups { for w in &mut g.windows { w.minimized = unsafe { IsIconic(HWND(w.hwnd as _)).as_bool() }; } }
    }

    /// Titles changed (EVENT_OBJECT_NAMECHANGE): cheap refresh without a rebuild.
    pub fn update_titles(&mut self) {
        for g in &mut self.groups { for w in &mut g.windows { w.title = title(HWND(w.hwnd as _)); } }
    }

    pub fn set_flashing(&mut self, hwnd: isize, on: bool) {
        if on && hwnd != self.active { self.flashing.insert(hwnd); } else { self.flashing.remove(&hwnd); }
        for g in &mut self.groups { for w in &mut g.windows { if w.hwnd == hwnd { w.flashing = self.flashing.contains(&hwnd); } } }
    }

    pub fn tracked(&self) -> impl Iterator<Item = isize> + '_ { self.groups.iter().flat_map(|g| g.windows.iter().map(|w| w.hwnd)) }

    pub fn group(&self, key: &str) -> Option<&Group> { self.groups.iter().find(|g| g.key == key) }

    /// The window of a group that was used last.
    pub fn mru_in(&self, g: &Group) -> Option<isize> { self.mru.iter().copied().find(|h| g.windows.iter().any(|w| w.hwnd == *h)) }

    /// Drag and drop of an unpinned group: it takes `target`'s place in the session order.
    pub fn move_unpinned(&mut self, key: &str, target: &str) {
        let (Some(from), Some(to)) = (self.order.iter().position(|k| k == key), self.order.iter().position(|k| k == target)) else { return };
        let k = self.order.remove(from);
        self.order.insert(to, k);
        let order = &self.order;
        self.groups.sort_by_key(|g| match g.pin { Some(i) => (0usize, i), None => (1, order.iter().position(|x| *x == g.key).unwrap_or(usize::MAX)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_running_exe_is_still_its_app() {
        let new = |p: &str| p == r"C:\c\GalaxyFiles.exe";
        for p in [r"C:\c\GalaxyFiles.exe.old", r"C:\c\GalaxyFiles.exe.before-2", r"C:\c\GalaxyFiles.exe"] { assert_eq!(installed_exe(p.into(), new), r"C:\c\GalaxyFiles.exe"); }
        // nothing took its place, or another name altogether
        for p in [r"C:\c\Other.exe.old", r"C:\a.exe.d\tool.bin", r"C:\c\tool.com"] { assert_eq!(installed_exe(p.into(), new), p); }
    }
}
