//! The Start menu's shortcut files, read by ourselves. Windows' own list (the Apps folder) is only
//! kept up to date while Explorer is the shell: with Cosmos as the shell, a program installed or
//! removed since then is missing from it, or still there. Store apps have no shortcut file and come
//! from Windows' list only.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::config::norm;
use crate::launcher::AppEntry;

/// An entry of Windows' list; `path` is the file its id names, if it names one.
#[derive(Clone, Debug, PartialEq)]
pub struct WinApp { pub name: String, pub id: String, pub path: Option<String> }

/// A shortcut in a Start menu folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    /// As Windows shows it (translated: "Notepad.lnk" is "Editor").
    pub name: String,
    pub file: String,
    pub target: Option<String>,
    pub args: bool,
    pub aumid: Option<String>,
    /// Never listed on its own (an uninstaller, a web link, a target that is gone).
    pub hidden: bool,
}

impl Link {
    /// What starts it: its program, or the shortcut itself when it says more than that.
    fn id(&self) -> String {
        match &self.target {
            // (Windows Installer's shortcuts name an icon file there, not the program)
            Some(t) if !self.args && t.to_lowercase().ends_with(".exe") && !norm(t).contains(r"\windows\installer\") => t.clone(),
            _ => self.file.clone(),
        }
    }
}

/// One list from Windows' entries, the shortcut files and the Cosmos apps next to this one.
/// `same`: both paths are the same file (the suite's folder can be reached by two names).
pub fn merge(win: Vec<WinApp>, links: &[Link], suite: Vec<AppEntry>, same: &dyn Fn(&str, &str) -> bool) -> Vec<AppEntry> {
    /// An entry with what it starts, if that is a program without arguments.
    struct Item { name: String, id: String, low: String, exe: Option<String> }
    let item = |name: String, id: String, exe: Option<&str>| Item { low: name.to_lowercase(), exe: exe.map(norm), name, id };
    // (lower-case name, program) of every shortcut, once instead of for every pair
    let keys: Vec<(String, Option<String>)> = links.iter().map(|l| (l.name.to_lowercase(), l.target.as_deref().filter(|_| !l.args).map(norm))).collect();
    let mut out: Vec<Item> = Vec::with_capacity(win.len() + links.len());
    for w in win {
        // Store apps have no shortcut file; with no shortcut at all the folders couldn't be read
        if w.id.contains('!') || links.is_empty() { out.push(item(w.name, w.id, w.path.as_deref())); continue; }
        let (low, exe) = (w.name.to_lowercase(), w.path.as_deref().map(norm));
        let named: Vec<usize> = (0..links.len()).filter(|&i| keys[i].0 == low).collect();
        let by_id = links.iter().position(|l| l.aumid.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&w.id)));
        if named.is_empty() && by_id.is_none() && (exe.is_none() || !keys.iter().any(|k| k.1 == exe)) { continue; } // its shortcut is gone
        // the shortcut says another program now
        let moved = named.iter().map(|&i| &links[i]).find(|l| !l.hidden && l.id() != l.file)
            .filter(|_| exe.is_some() && !named.iter().any(|&i| keys[i].1 == exe));
        if let Some(l) = moved { out.push(item(w.name, l.id(), Some(&l.id()))); continue; }
        let target = w.path.or_else(|| by_id.or(named.first().copied()).map(|i| &links[i]).filter(|l| !l.args).and_then(|l| l.target.clone()));
        out.push(item(w.name, w.id, target.as_deref()));
    }
    for (l, (low, exe)) in links.iter().zip(&keys) {
        if l.hidden || out.iter().any(|o| o.low == *low || (exe.is_some() && o.exe == *exe) || l.aumid.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&o.id))) { continue; }
        out.push(item(l.name.clone(), l.id(), l.target.as_deref().filter(|_| !l.args)));
    }
    // a Cosmos app is the one in the suite's folder, whatever an old entry or shortcut says
    for e in suite {
        let low = e.name.to_lowercase();
        if let Some(o) = out.iter_mut().find(|o| o.low == low) {
            if o.exe.as_deref().is_some_and(|x| !same(x, &e.id)) { o.id = e.id; }
        } else if !out.iter().any(|o| o.exe.as_deref() == Some(&norm(&e.id))) { out.push(item(e.name, e.id.clone(), Some(&e.id))); }
    }
    out.into_iter().map(|o| AppEntry { name: o.name, id: o.id }).collect()
}

/// An uninstaller, by its name or by its program (`programs`: Windows' own list of those).
pub fn uninstaller(name: &str, target: Option<&str>, programs: &[String]) -> bool {
    let l = name.to_lowercase();
    if l.contains("uninstall") || l.contains("deinstall") { return true; }
    let file = target.and_then(|t| Path::new(t).file_name()).map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    programs.iter().any(|p| p.eq_ignore_ascii_case(&file))
}

/// The programs Windows leaves out of its list ("UNINS000.EXE;SETUP.EXE;…").
fn uninstall_programs() -> Vec<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let mut buf = [0u16; 4096];
    let mut n = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\FileAssociation"), w!("AddRemoveApps"),
        RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) };
    let s = if r.is_ok() { String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]) } else { "UNINS000.EXE;UNINST.EXE;UNINSTALL.EXE;SETUP.EXE".into() };
    s.split(';').filter(|p| !p.is_empty()).map(str::to_string).collect()
}

/// The Start menu folders, everybody's and this user's.
pub fn folders() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"].iter().filter_map(std::env::var_os).map(|b| PathBuf::from(b).join(r"Microsoft\Windows\Start Menu")).collect()
}

/// Shortcuts read before, by path: only new and changed files are opened again.
static READ: Mutex<Option<HashMap<PathBuf, (SystemTime, u64, Link)>>> = Mutex::new(None);

/// Every shortcut in these folders, without what starts with Windows. Needs COM on this thread.
pub fn scan(dirs: &[PathBuf]) -> Vec<Link> {
    let mut files = Vec::new();
    for d in dirs { walk(d, 0, &mut files); }
    let old = READ.lock().unwrap().take().unwrap_or_default();
    let mut programs: Option<Vec<String>> = None;
    let (mut keep, mut out) = (HashMap::new(), Vec::with_capacity(files.len()));
    for (p, time, len) in files {
        let link = match old.get(&p) {
            Some((t, n, l)) if (*t, *n) == (time, len) => l.clone(),
            _ => {
                let mut l = read(&p);
                let gone = l.target.as_deref().is_some_and(|t| Path::new(t).is_absolute() && !Path::new(t).exists());
                let web = [Some(p.as_path()), l.target.as_deref().map(Path::new)].into_iter().flatten().any(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("url")));
                l.hidden = gone || web || l.name.to_lowercase().ends_with(" readme")
                    || uninstaller(&l.name, l.target.as_deref(), programs.get_or_insert_with(uninstall_programs));
                // (its drive may only be away for now: look again next time)
                if gone { out.push(l); continue; }
                l
            }
        };
        keep.insert(p, (time, len, link.clone()));
        out.push(link);
    }
    *READ.lock().unwrap() = Some(keep);
    out
}

fn walk(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, SystemTime, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let (p, Ok(m)) = (e.path(), e.metadata()) else { continue };
        if m.is_dir() {
            if depth < 6 && !e.file_name().eq_ignore_ascii_case("Startup") { walk(&p, depth + 1, out); }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk") || x.eq_ignore_ascii_case("url")) {
            out.push((p, m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
        }
    }
}

fn read(p: &Path) -> Link {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellItem, IShellLinkW, PropertiesSystem::IPropertyStore, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY, ShellLink};
    use windows::core::{HSTRING, Interface};
    let file = HSTRING::from(p.as_os_str());
    let text = |b: &[u16]| Some(String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)])).filter(|s| !s.is_empty());
    let mut l = Link { file: p.to_string_lossy().into(), name: p.file_stem().unwrap_or_default().to_string_lossy().into(), ..Default::default() };
    unsafe {
        if let Ok(n) = SHCreateItemFromParsingName::<_, _, IShellItem>(&file, None).and_then(|i| i.GetDisplayName(SIGDN_NORMALDISPLAY)) {
            if let Ok(s) = n.to_string() { l.name = s; }
            CoTaskMemFree(Some(n.0 as _));
        }
        l.name = crate::config::shown_name(&l.name);
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) { return l; }
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return l };
        if link.cast::<IPersistFile>().and_then(|f| f.Load(&file, STGM_READ)).is_err() { return l; }
        let mut buf = [0u16; 1024];
        if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_ok() { l.target = text(&buf); }
        let mut buf = [0u16; 1024];
        // (arguments that don't fit are arguments all the same)
        l.args = link.GetArguments(&mut buf).is_err() || text(&buf).is_some_and(|a| !a.trim().is_empty());
        l.aumid = link.cast::<IPropertyStore>().and_then(|s| s.GetValue(&crate::config::PKEY_AUMID)).ok().map(|v| v.to_string()).filter(|s| !s.is_empty());
    }
    l
}

/// App ID (lower case) → program, from the shortcuts.
static BY_ID: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// Keep which program belongs to which app ID, for `exe_of`.
pub fn remember(links: &[Link]) {
    let m = links.iter().filter(|l| !l.hidden && l.id() != l.file).filter_map(|l| Some((l.aumid.as_ref()?.to_lowercase(), l.id()))).collect();
    *BY_ID.lock().unwrap() = Some(m);
}

/// The program behind an app ID that Windows' list may not know. The Cosmos apps next to this one
/// are known without a shortcut.
pub fn exe_of(aumid: &str) -> Option<String> {
    let low = aumid.to_lowercase();
    let ours = low.strip_prefix("galaxystudio.").filter(|a| !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric())); // COSMOS-KEEP
    let ours = ours.and_then(|a| crate::config::sibling_exe(&format!("Galaxy{}", if a == "ai" { "Chat" } else { &aumid[aumid.len() - a.len()..] }))); // COSMOS-KEEP
    ours.map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string()).or_else(|| BY_ID.lock().unwrap().as_ref()?.get(&low).cloned())
}

/// The file an id of Windows' list names: a path, or one below a known folder ("{1AC14E77-…}\cmd.exe").
pub fn path_of(id: &str) -> Option<String> {
    use windows::Win32::System::Com::{CLSIDFromString, CoTaskMemFree};
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    if Path::new(id).is_absolute() { return Some(id.into()); }
    let (guid, rest) = id.split_once('\\').filter(|(g, _)| g.starts_with('{') && g.ends_with('}'))?;
    unsafe {
        let guid = CLSIDFromString(&windows::core::HSTRING::from(guid)).ok()?;
        let p = SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        Some(format!(r"{}\{rest}", s?.trim_end_matches('\\')))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::same_path;

    const TASKS: &str = r"C:\Cosmos\GalaxyTasks\GalaxyTasks.exe";
    const OLD: &str = r"D:\old\GalaxyTasks\GalaxyTasks.exe";

    fn win(name: &str, id: &str) -> WinApp { WinApp { name: name.into(), id: id.into(), path: Path::new(id).is_absolute().then(|| id.into()) } }
    fn link(name: &str, target: &str) -> Link { Link { name: name.into(), file: format!(r"C:\Start\{name}.lnk"), target: Some(target.into()), ..Default::default() } }
    fn app(name: &str, id: &str) -> AppEntry { AppEntry { name: name.into(), id: id.into() } }
    fn list(w: Vec<WinApp>, l: &[Link], s: Vec<AppEntry>) -> Vec<(String, String)> {
        let mut v: Vec<_> = merge(w, l, s, &|a, b| same_path(Some(a), Some(b))).into_iter().map(|e| (e.name, e.id)).collect();
        v.sort();
        v
    }
    fn p(name: &str, id: &str) -> (String, String) { (name.into(), id.into()) }

    #[test]
    fn a_new_shortcut_is_listed_without_windows() {
        assert_eq!(list(vec![win("Rechner", "Calc_8we!App")], &[link("New tool", r"D:\T\newtool.exe")], vec![]),
            [p("New tool", r"D:\T\newtool.exe"), p("Rechner", "Calc_8we!App")]);
    }

    #[test]
    fn a_removed_shortcut_goes_but_store_apps_stay() {
        assert_eq!(list(vec![win("Rechner", "Calc_8we!App"), win("Gone", r"C:\G\gone.exe"), win("Gone too", "Some.Id")], &[link("Kept", r"C:\K\k.exe")], vec![]),
            [p("Kept", r"C:\K\k.exe"), p("Rechner", "Calc_8we!App")]);
        // the folders couldn't be read: Windows' list as it is
        assert_eq!(list(vec![win("Gone", r"C:\G\gone.exe")], &[], vec![]), [p("Gone", r"C:\G\gone.exe")]);
    }

    #[test]
    fn nothing_is_listed_twice() {
        let notepad = WinApp { name: "Editor".into(), id: r"{1AC14E77}\notepad.exe".into(), path: Some(r"C:\Windows\System32\notepad.exe".into()) };
        // the same name, the same program under another name, the same app ID
        let id = Link { aumid: Some("md.obsidian".into()), ..link("Obsidian 1.8", r"C:\O\Obsidian.exe") };
        assert_eq!(list(vec![notepad, win("Discord", "com.squirrel.Discord"), win("Obsidian", "md.obsidian")],
            &[link("Notepad", r"C:\Windows\system32\NOTEPAD.EXE"), Link { args: true, ..link("discord", r"C:\D\Update.exe") }, id], vec![]),
            [p("Discord", "com.squirrel.Discord"), p("Editor", r"{1AC14E77}\notepad.exe"), p("Obsidian", "md.obsidian")]);
        assert_eq!(list(vec![], &[link("A", r"C:\a.exe"), link("a", r"C:\b.exe"), link("Other", r"C:\A.EXE")], vec![]), [p("A", r"C:\a.exe")]);
    }

    #[test]
    fn a_shortcut_that_moved_wins_over_windows_old_target() {
        assert_eq!(list(vec![win("Tool", r"C:\old\tool.exe")], &[link("Tool", r"C:\new\tool.exe")], vec![]), [p("Tool", r"C:\new\tool.exe")]);
        // two shortcuts with that name, one still says the same as Windows
        assert_eq!(list(vec![win("Tool", r"C:\old\tool.exe")], &[link("Tool", r"C:\new\tool.exe"), link("Tool", r"C:\old\tool.exe")], vec![]), [p("Tool", r"C:\old\tool.exe")]);
    }

    #[test]
    fn a_cosmos_app_starts_from_the_suite_folder() {
        let suite = || vec![app("Cosmos Tasks", TASKS)];
        // Windows' list, the shortcut, or both still name an old copy
        for (w, l) in [(OLD, OLD), (OLD, TASKS), (TASKS, OLD), ("GalaxyStudio.Tasks", OLD)] {
            assert_eq!(list(vec![win("Cosmos Tasks", w)], &[link("Cosmos Tasks", l)], suite()), [p("Cosmos Tasks", TASKS)], "{w} {l}");
        }
        assert_eq!(list(vec![], &[], suite()), [p("Cosmos Tasks", TASKS)]);
        // the right one keeps Windows' entry with its app ID
        assert_eq!(list(vec![win("Cosmos Tasks", "GalaxyStudio.Tasks")], &[link("Cosmos Tasks", TASKS)], suite()), [p("Cosmos Tasks", "GalaxyStudio.Tasks")]);
    }

    #[test]
    fn shortcuts_that_say_more_are_started_themselves() {
        let l = [Link { args: true, ..link("Shell", r"C:\W\cmd.exe") }, link("Manual", r"C:\M\index.html"),
            Link { target: None, ..link("Panel", "") }, link("Advertised", r"C:\Windows\Installer\{1}\app.exe")];
        assert_eq!(list(vec![], &l, vec![]), ["Advertised", "Manual", "Panel", "Shell"].map(|n| p(n, &format!(r"C:\Start\{n}.lnk"))));
    }

    #[test]
    fn hidden_shortcuts_are_not_added_but_keep_what_windows_lists() {
        let l = [Link { hidden: true, ..link("Uninstall X", r"C:\X\unins000.exe") }, Link { hidden: true, target: None, ..link("FAQ", "") }];
        assert_eq!(list(vec![win("FAQ", "https://x.example/faq")], &l, vec![]), [p("FAQ", "https://x.example/faq")]);
    }

    #[test]
    fn uninstallers_by_name_or_program() {
        let w = ["UNINS000.EXE".to_string(), "SETUP.EXE".to_string()];
        assert!(uninstaller("Uninstall Chat", None, &w));
        assert!(uninstaller("X deinstallieren", None, &w));
        assert!(uninstaller("Remove Meter", Some(r"D:\Meter\unins000.exe"), &w));
        assert!(!uninstaller("Meter", Some(r"D:\Meter\Meter.exe"), &w));
    }

    /// Real shortcut files in a folder of our own.
    #[test]
    fn reads_shortcut_files_and_notices_changes() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let d = std::env::temp_dir().join(format!("cosmos-startlinks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Tools")).unwrap();
        std::fs::create_dir_all(d.join("Startup")).unwrap();
        let sys = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let (cmd, ping) = (sys.join("cmd.exe"), sys.join("ping.exe"));
        write_link(&d.join("One.lnk"), &cmd, "", Some("Test.One"));
        write_link(&d.join(r"Tools\Two.lnk"), &cmd, "/k", None);
        write_link(&d.join("Dead.lnk"), &d.join("gone.exe"), "", None);
        write_link(&d.join(r"Startup\Auto.lnk"), &cmd, "", None);
        std::fs::write(d.join("Web.url"), "[InternetShortcut]\r\nURL=https://x.example/\r\n").unwrap();
        write_link(&d.join("Web too.lnk"), &d.join("Web.url"), "", None);
        std::fs::write(d.join("desktop.ini"), "").unwrap();
        let get = || { let mut v = scan(std::slice::from_ref(&d)); v.sort_by(|a, b| a.name.cmp(&b.name)); v };
        let v = get();
        assert_eq!(v.iter().map(|l| (l.name.as_str(), l.args, l.hidden)).collect::<Vec<_>>(), [("Dead", false, true), ("One", false, false), ("Two", true, false), ("Web", false, true), ("Web too", false, true)]);
        assert!(same_path(v[1].target.as_deref(), cmd.to_str()));
        assert_eq!(v[1].aumid.as_deref(), Some("Test.One"));
        remember(&v);
        assert!(same_path(exe_of("test.ONE").as_deref(), cmd.to_str()));
        assert_eq!(exe_of("Test.Two"), None);

        // edited in place, and one removed
        std::thread::sleep(std::time::Duration::from_millis(30));
        write_link(&d.join("One.lnk"), &ping, "", None);
        std::fs::remove_file(d.join(r"Tools\Two.lnk")).unwrap();
        let v = get();
        assert_eq!(v.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Dead", "One", "Web", "Web too"]);
        assert!(same_path(v[1].target.as_deref(), ping.to_str()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ids_below_a_known_folder_are_paths() {
        let sys = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        assert!(same_path(path_of(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe").as_deref(), sys.to_str()));
        assert_eq!(path_of(r"C:\a.exe").as_deref(), Some(r"C:\a.exe"));
        for id in ["Chrome", "Calc_8we!App", r"{nonsense}\a.exe"] { assert_eq!(path_of(id), None, "{id}"); }
    }

    /// What changes against Windows' list on this computer (reads only): `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn compare_with_windows() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let before = crate::launcher::windows_apps();
        for _ in 0..2 { let t = std::time::Instant::now(); let n = scan(&folders()).len(); println!("{n} shortcuts in {:?}", t.elapsed()); }
        let suite = std::env::var("COSMOS_SUITE").map(|r| crate::launcher::suite_in(&[PathBuf::from(r)])).unwrap_or_default();
        let t = std::time::Instant::now();
        let after = crate::launcher::merged(before.clone(), &scan(&folders()), suite);
        println!("merged {} + files -> {} in {:?}", before.len(), after.len(), t.elapsed());
        for b in &before { if !after.iter().any(|a| a.name == b.name) { println!("- {} | {}", b.name, b.id); } }
        for a in &after { match before.iter().find(|b| b.name == a.name) { None => println!("+ {} | {}", a.name, a.id), Some(b) if b.id != a.id => println!("~ {} | {} -> {}", a.name, b.id, a.id), _ => {} } }
    }

    fn write_link(p: &Path, target: &Path, args: &str, aumid: Option<&str>) {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, StructuredStorage::PROPVARIANT};
        use windows::Win32::UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, ShellLink};
        use windows::core::{HSTRING, Interface};
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            l.SetPath(&HSTRING::from(target.as_os_str())).unwrap();
            l.SetArguments(&HSTRING::from(args)).unwrap();
            if let Some(a) = aumid {
                let s: IPropertyStore = l.cast().unwrap();
                s.SetValue(&crate::config::PKEY_AUMID, &PROPVARIANT::from(a)).unwrap();
                s.Commit().unwrap();
            }
            l.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(p.as_os_str()), true).unwrap();
        }
    }
}
