//! The old laptop's look around: which files move, where they belong on the new one, and which
//! stay behind (Windows' own, caches, anything OneDrive already holds).

use std::path::{Path, PathBuf};

use crate::model::*;
use crate::sys::{self, Entry};

/// An item and where it is on this laptop.
pub struct Found { pub item: Item, pub path: PathBuf }

#[derive(Default)]
pub struct Scan { pub found: Vec<Found>, pub sealed: Vec<String>, pub summary: Summary }

/// Settings folders under Roaming that work when they are simply put in place before the program is installed.
const PORTABLE: &[&str] = &[".minecraft", "ATLauncher", "Audacity", "Blackmagic Design", "Blender Foundation", "GIMP", "HandBrake", "inkscape", "krita",
    "MuseScore", "Notepad++", "obs-studio", "PrismLauncher", "qBittorrent", "StardewValley", "Terraria", "vlc", "XnViewMP"];
/// Windows' own, or rebuilt by programs, or useless on another PC.
const NOT_ROAMING: &[&str] = &["Microsoft", "Google", "BraveSoftware", "Opera Software", "Vivaldi", "discord", "Slack", "Spotify", "Claude", "NVIDIA", "Adobe", "Samsung", "npm-cache"];
const CACHES: &[&str] = &["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "ShaderCache", "GrShaderCache", "CachedData", "CachedExtensionVSIXs", "Crashpad", "Service Worker", "logs", "Temp"];
const NOT_DRIVE: &[&str] = &["Windows", "Windows.old", "Program Files", "Program Files (x86)", "Program Files (Arm)", "ProgramData", "Users", "Benutzer", "Programme", "Recovery", "PerfLogs", "System Volume Information",
    "Config.Msi", "MSOCache", "Documents and Settings", "Dokumente und Einstellungen", "Intel", "AMD", "Drivers", "SWSetup", "Samsung", "ESD", "OneDriveTemp", "inetpub", "WinREAgent", "Boot", "EFI"];
const JUNK: &[&str] = &["desktop.ini", "thumbs.db", ".ds_store"];

fn any(list: &[&str], n: &str) -> bool { list.iter().any(|x| x.eq_ignore_ascii_case(n)) }

/// What stays behind below `GalaxyStudio`: rebuilt by the apps, tied to the old laptop's hardware,
/// or a web sign-in (the sites want a fresh one; copying a WhatsApp session breaks both).
pub fn suite_skip(rel: &str) -> bool {
    let l = rel.to_lowercase();
    let last = l.rsplit('\\').next().unwrap_or("");
    // Share: only its settings, identity and pairing; unfinished transfers stay where they started
    if l.starts_with(r"share\relay\") { return l != r"share\relay\config.json"; }
    if l.starts_with(r"settings\undo.damaged") { return true; }
    matches!(l.as_str(), "live" | "updates" | "gaming.flag" | r"settings\undo.json" | r"update\status.json" | r"display\monitor-on" | r"display\status.json" | r"share\view.json" | r"share\window.json" | r"publish\publishing.lock" | r"index\bench.json" | r"index\qnn"
        | r"taskbar\undo.json" | r"taskbar\tray_icons.json" | r"taskbar\apps.json" | r"taskbar\hang-restarts.json" | r"taskbar\unread_apps.json")
        || matches!(last, "webview2" | "shaders" | "perf.jsonl" | "busy.lock" | "partial") || last.ends_with(".log")
}

/// The keys nobody could replace: shown on their own and read back after copying.
pub fn is_key(root: Root, rel: &str) -> bool {
    let l = rel.to_lowercase();
    match root {
        Root::Home => l.starts_with(r".ssh\") || l.starts_with(r".gnupg\") || l.contains(r"\galaxy studio key\"),
        // (update.json: the server's address and login name, which publishing needs too)
        Root::Data => l.starts_with(r"publish\") || l == "update.json",
        _ => l.starts_with(r"galaxy studio key\") || l.contains(r"\galaxy studio key\"),
    }
}

struct Walk<'a> { scan: Scan, shared: &'a Shared, bytes: u64, shown: std::time::Instant }

impl Walk<'_> {
    fn tell(&mut self) {
        if self.shown.elapsed().as_millis() < 150 { return; }
        self.shown = std::time::Instant::now();
        let (f, b) = (self.scan.found.len() as u64, self.bytes);
        self.shared.with(|s| { s.found_files = f; s.found_bytes = b; });
    }

    /// Everything below `dir`. `keep(relative, entry)` says whether to go on with an entry.
    fn tree(&mut self, dir: &Path, cat: Cat, root: Root, prefix: &str, keep: &mut dyn FnMut(&mut Scan, &str, &Path, &Entry) -> bool) {
        let mut todo = vec![(dir.to_path_buf(), prefix.to_string(), 0usize)];
        while let Some((d, rel, depth)) = todo.pop() {
            let entries = match sys::list(&d) {
                Ok(e) => e,
                Err(e) => { self.scan.summary.notes.push(format!("Couldn't open {}: {e}", d.display())); continue; }
            };
            // an empty folder is something you made: keep it (links and left out files don't count)
            if entries.is_empty() && depth > 0 { self.push(Item { cat, root, rel, size: 0, mtime: 0, ctime: 0, attrs: 0, dir: true }, d); continue; }
            for e in entries {
                // a name that isn't valid Unicode can't be sent as text
                let Some(name) = e.name.to_str() else { self.scan.summary.notes.push(format!("Left out, unusual name: {}", d.join(&e.name).display())); continue };
                if e.is_link() || any(JUNK, name) { continue; }
                let r = if rel.is_empty() { name.to_string() } else { format!("{rel}\\{name}") };
                let p = d.join(name);
                if !keep(&mut self.scan, &r, &p, &e) { continue; }
                if e.is_dir() { todo.push((p, r, depth + 1)); continue; }
                if e.is_cloud_only() { self.scan.summary.onedrive_files += 1; self.scan.summary.onedrive_bytes += e.size; continue; }
                let cat = if is_key(root, &r) { Cat::Keys } else { cat };
                self.push(Item { cat, root, rel: r, size: e.size, mtime: e.mtime, ctime: e.ctime, attrs: e.attrs & 7, dir: false }, p);
            }
            self.tell();
        }
    }
    fn push(&mut self, item: Item, path: PathBuf) { self.bytes += item.size; self.scan.found.push(Found { item, path }); }
}

pub fn scan(shared: &Shared) -> Scan {
    let mut w = Walk { scan: Scan::default(), shared, bytes: 0, shown: std::time::Instant::now() };
    let home = sys::folder(Root::Home);
    w.scan.summary.home = home.display().to_string();
    w.scan.summary.computer = sys::computer();

    // OneDrive's folders: from its own variables, and by name (it keeps the folder after signing out)
    let mut clouds: Vec<PathBuf> = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().map(|v| sys::env_dir(v)).filter(|p| p.is_absolute()).collect();
    for e in sys::list(&home).unwrap_or_default() {
        let n = e.name.to_string_lossy().to_string();
        if e.is_dir() && !e.is_link() && n.to_lowercase().starts_with("onedrive") { clouds.push(home.join(n)); }
    }
    clouds.sort(); clouds.dedup_by(|a, b| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()));
    let in_cloud = |p: &Path, clouds: &[PathBuf]| clouds.iter().any(|c| sys::inside(p, c));

    let known: Vec<(Root, Cat, PathBuf)> = [(Root::Desktop, Cat::Desktop), (Root::Documents, Cat::Documents), (Root::Pictures, Cat::Pictures), (Root::Downloads, Cat::Downloads), (Root::Videos, Cat::Videos), (Root::Music, Cat::Music)]
        .into_iter().map(|(r, c)| (r, c, sys::folder(r))).filter(|(_, _, p)| !in_cloud(p, &clouds) && *p != home).collect();

    // the Cosmos apps' own folder, wherever the update checker or taskbar starts from, or its usual place
    let suite = suite_root();
    w.scan.summary.suite_root = suite.as_ref().map(|p| p.display().to_string());

    for (root, cat, dir) in &known {
        let others: Vec<PathBuf> = known.iter().map(|k| k.2.clone()).filter(|p| p != dir && sys::inside(p, dir)).chain(clouds.iter().cloned()).collect();
        let s = suite.clone();
        w.tree(dir, *cat, *root, "", &mut |_, rel, p, _| !others.iter().any(|o| o == p) && s.as_deref() != Some(p)
            && !(*root == Root::Desktop && rel.eq_ignore_ascii_case("Restore Windows shell.lnk"))); // (Cosmos Shell's way back, for the old laptop only)
    }
    if let Some(s) = &suite {
        // (work files of tests on the old laptop, gigabytes of them)
        w.tree(s, Cat::Suite, Root::Suite, "", &mut |_, rel, _, e| !(e.is_dir() && rel.rsplit('\\').next() == Some("_test")));
    }
    let data = sys::data_root();
    w.tree(&data, Cat::Suite, Root::Data, "", &mut |scan, rel, p, e| {
        if suite_skip(rel) { return false; }
        // sealed for this Windows account: goes over opened, with the sign-ins
        if !e.is_dir() && (21..65536).contains(&e.size) && std::fs::read(sys::long(p)).is_ok_and(|b| sys::is_sealed(&b)) { scan.sealed.push(rel.to_string()); return false; }
        true
    });

    for c in &clouds {
        let name = c.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        w.tree(c, Cat::OneDrive, Root::Hold, &format!("{name} (not uploaded)"), &mut |scan, _, _, e| {
            // PLACEHOLDER and IN_SYNC: OneDrive has this very version
            let st = placeholder_state(e.attrs, e.tag);
            if !e.is_dir() && st & 1 != 0 && st & 8 != 0 && !e.is_cloud_only() { scan.summary.onedrive_files += 1; scan.summary.onedrive_bytes += e.size; return false; }
            true
        });
    }
    // empty folders inside OneDrive come back by themselves
    w.scan.found.retain(|f| !(f.item.cat == Cat::OneDrive && f.item.dir));

    // the rest of the user folder: .ssh, projects, a local Documents next to OneDrive's, game saves, …
    let skip: Vec<PathBuf> = known.iter().map(|k| k.2.clone()).chain(clouds.iter().cloned()).chain(suite.clone()).chain([home.join("AppData")]).collect();
    w.tree(&home, Cat::Home, Root::Home, "", &mut |_, rel, p, _| !(rel.to_lowercase().starts_with("ntuser.") || skip.iter().any(|s| s.as_os_str().eq_ignore_ascii_case(p.as_os_str()))));
    let public = sys::folder(Root::Public);
    if public.is_absolute() {
        w.tree(&public, Cat::Home, Root::Public, "", &mut |_, rel, _, _| !(any(&["Libraries", "AccountPictures"], rel) || rel.to_lowercase().ends_with(".lnk")));
        w.scan.found.retain(|f| !(f.item.root == Root::Public && f.item.dir)); // Windows' own empty folders
    }

    // other programs: known ones in place, the rest into the holding folder
    let mut left = vec![];
    for (root, dir) in [(Root::Roaming, sys::folder(Root::Roaming)), (Root::LocalLow, sys::folder(Root::LocalLow))] {
        for e in sys::list(&dir).unwrap_or_default() {
            let Some(n) = e.name.to_str().map(str::to_string) else { continue };
            if !e.is_dir() || e.is_link() { continue; }
            if any(NOT_ROAMING, &n) || n == "GalaxyStudio" { if n != "Microsoft" { left.push(n); } continue; }
            let (r, prefix) = if root == Root::LocalLow { (root, n.clone()) } else if any(PORTABLE, &n) { (root, n.clone()) } else { (Root::Hold, format!("Program settings\\{n}")) };
            w.tree(&dir.join(&n), Cat::Programs, r, &prefix, &mut |_, rel, _, e| !(e.is_dir() && any(CACHES, rel.rsplit('\\').next().unwrap_or(""))));
        }
    }
    let code = sys::folder(Root::Roaming).join(r"Code\User");
    if code.is_dir() { w.scan.summary.notes.push("VS Code's settings are in \"Program settings\"; signing in to Settings Sync brings them back by itself.".into()); }
    if !left.is_empty() { w.scan.summary.notes.push(format!("Settings left behind because these programs bring them back after signing in: {}.", left.join(", "))); }

    // folders you made next to Windows on the system drive
    let drive = sys::folder(Root::Drive);
    for e in sys::list(&drive).unwrap_or_default() {
        let Some(n) = e.name.to_str().map(str::to_string) else { continue };
        let p = drive.join(&n);
        if !e.is_dir() || e.is_link() || e.attrs & 6 == 6 || n.starts_with('$') || any(NOT_DRIVE, &n) || sys::inside(&home, &p) { continue; }
        if skip.iter().any(|s| sys::inside(s, &p)) { continue; }
        w.tree(&p, Cat::Drive, Root::Drive, &n, &mut |_, _, _, _| true);
    }

    // keys and the suite first (the order of Cat), so the ones that matter most are over quickly
    w.scan.found.sort_by_key(|f| f.item.cat);
    let (f, b) = (w.scan.found.len() as u64, w.bytes);
    shared.with(|s| { s.found_files = f; s.found_bytes = b; });
    w.scan
}

/// The Cosmos apps' folder: where one of them starts with Windows from, or one of its usual places.
pub fn suite_root() -> Option<PathBuf> {
    let run = sys::user_values(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let from_run = run.iter().filter(|v| sys::is_text(v.kind)).find_map(|v| {
        let t = sys::reg_text(v);
        let exe = PathBuf::from(crate::suite::run_target(&t)?);
        let dir = exe.parent()?;
        (dir.file_name()?.to_str()?.starts_with("Galaxy") && exe.is_file()).then(|| dir.parent().map(Path::to_path_buf)).flatten()
    });
    let usual = [sys::folder(Root::Downloads).join("Galaxy Studio"), sys::folder(Root::Drive).join("Galaxy Suite"), sys::env_dir("LOCALAPPDATA").join(r"Programs\Galaxy Studio")];
    // never a whole drive or user folder
    from_run.into_iter().chain(usual).find(|p| p.is_dir() && p.parent().is_some() && *p != sys::folder(Root::Home) && *p != sys::folder(Root::Downloads))
}

/// Looked up at run time: cldapi.dll only exists where Windows has cloud files.
fn placeholder_state(attrs: u32, tag: u32) -> u32 {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    static F: std::sync::OnceLock<Option<unsafe extern "system" fn(u32, u32) -> u32>> = std::sync::OnceLock::new();
    if attrs & 0x400 == 0 { return 0; }
    let f = F.get_or_init(|| unsafe {
        let m = LoadLibraryExW(windows::core::w!("cldapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        GetProcAddress(m, windows::core::s!("CfGetPlaceholderStateFromAttributeTag")).map(|p| std::mem::transmute(p))
    });
    match f { Some(f) => match unsafe { f(attrs, tag) } { u32::MAX => 0, s => s }, None => 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_are_found_and_suite_leftovers_are_not() {
        assert!(is_key(Root::Home, r".ssh\id_x") && is_key(Root::Home, r"Documents\Galaxy Studio Key\key.jks") && is_key(Root::Documents, r"Galaxy Studio Key\key.jks") && is_key(Root::Data, r"Publish\signing.key") && is_key(Root::Data, "update.json"));
        assert!(!is_key(Root::Home, r"projects\a.txt") && !is_key(Root::Data, r"Mail\settings.json"));
        for s in ["live", r"Chat\WebView2", r"Photo\perf.jsonl", r"Settings\undo.json", r"Share\relay\queue.json", r"Settings\undo.damaged-1.json"] { assert!(suite_skip(s), "{s}"); }
        for s in ["suite.json", r"Share\trust.json", r"Share\relay", r"Share\relay\config.json", r"Gallery\index.jsonl", r"Update"] { assert!(!suite_skip(s), "{s}"); }
    }
}
