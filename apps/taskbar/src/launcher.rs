//! Data behind the launcher (the Search button): every app from the Start menu's Apps folder
//! (desktop apps and Store apps alike, launched through `shell:AppsFolder\<id>`), plus Galaxy
//! Index results for photos ("cat on a tree") and PDFs over its named pipe. Both are fetched on
//! an EcoQoS worker; the UI debounces typing by 250 ms.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AppEntry { pub name: String, pub id: String }

pub use galaxy_index_client::{Hit, Kind};
pub use galaxy_find_client::{Answer as Files, Error as FindError};

/// Offer to switch the file search on (Cosmos Find's service, an administrator's question).
pub const OFFER_FIND: bool = true;
/// Files asked for: more than fit the list, since the ones Cosmos Index shows too are left out there.
const FILES: usize = 8;

enum Job { Apps, Warm, Search(u64, String) }

/// For the file search's own thread: it answers in milliseconds, Cosmos Index can take seconds.
enum FindJob { Warm, Search(u64, String) }

#[derive(Default)]
pub struct Shared {
    pub apps: Option<Vec<AppEntry>>,
    /// (query generation, results or error text)
    pub results: Option<(u64, Result<Vec<Hit>, String>)>,
    /// Files by their name, with a query generation of their own.
    pub files: Option<(u64, Result<Files, FindError>)>,
    /// The file search was switched on, or not.
    pub find_on: Option<Result<(), FindError>>,
}

pub struct Launcher {
    tx: Sender<Job>,
    find: Sender<FindJob>,
    find_generation: u64,
    notify: (isize, u32),
    pub shared: Arc<Mutex<Shared>>,
    pub index_exe: Option<std::path::PathBuf>,
    generation: u64,
    /// When the app list was last refreshed (it is refreshed in the background when the search
    /// opens and it's older than a minute, so new installs show up).
    refreshed: Option<std::time::Instant>,
}

/// %LOCALAPPDATA%\GalaxyStudio\Taskbar\apps.json: the last app list, shown at once at start.
fn cache_path() -> std::path::PathBuf { crate::config::suite_dir().join("Taskbar").join("apps.json") }

/// The per-user pipe name of a Cosmos service: `\\.\pipe\<base>-<user SID>`.
pub fn user_pipe(base: &str) -> String { format!(r"\\.\pipe\{base}-{}", user_sid().unwrap_or_default()) }

pub fn user_sid() -> Option<String> {
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = Default::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut n = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, None, 0, &mut n);
        let mut buf = vec![0u8; n as usize];
        GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as _), n, &mut n).ok()?;
        let _ = windows::Win32::Foundation::CloseHandle(tok);
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = windows::core::PWSTR::null();
        if !crate::ffi::ConvertSidToStringSidW(tu.User.Sid.0, &mut s).as_bool() { return None; }
        let out = s.to_string().ok();
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(s.0 as _)));
        out
    }
}

impl Launcher {
    pub fn new(notify: HWND, msg: u32) -> Self {
        let (tx, rx) = channel::<Job>();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let sh = shared.clone();
        let index_exe = galaxy_index_client::index_exe().or_else(|| crate::config::sibling_exe("GalaxyIndex"));
        let target = notify.0 as isize;
        // the cached list right away (the fresh one replaces it in the background)
        if let Some(a) = std::fs::read(cache_path()).ok().and_then(|b| serde_json::from_slice::<Vec<AppEntry>>(&b).ok()) {
            let a = a.into_iter().map(|e| AppEntry { name: crate::config::shown_name(&e.name), ..e }).collect();
            shared.lock().unwrap().apps = Some(a);
        }
        std::thread::Builder::new().name("launcher".into()).spawn(move || {
            crate::power::eco_thread();
            unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
            let post = || unsafe { let _ = PostMessageW(Some(HWND(target as _)), msg, WPARAM(0), LPARAM(0)); };
            while let Ok(job) = rx.recv() {
                let (mut apps, mut warm, mut newest) = (false, false, None);
                for j in std::iter::once(job).chain(rx.try_iter()) {
                    match j {
                        Job::Apps => apps = true,
                        Job::Warm => warm = true,
                        // only the newest search matters while typing
                        Job::Search(g, q) => newest = Some((g, q)),
                    }
                }
                if let Some((g, q)) = newest {
                    let r = galaxy_index_client::search(&q, &[], 24).map_err(|e| e.to_string());
                    sh.lock().unwrap().results = Some((g, r));
                    post();
                }
                if apps { let a = enumerate_apps(); sh.lock().unwrap().apps = Some(a); post(); }
                // start the Index query server while the user is still typing
                if warm { let _ = galaxy_index_client::ensure_server(); }
            }
        }).ok();
        let (find, rx) = channel::<FindJob>();
        let sh = shared.clone();
        std::thread::Builder::new().name("file-search".into()).stack_size(256 << 10).spawn(move || {
            while let Ok(job) = rx.recv() {
                // only the newest search matters while typing
                let job = rx.try_iter().fold(job, |old, new| if matches!(new, FindJob::Search(..)) { new } else { old });
                let FindJob::Search(g, q) = job else { let _ = galaxy_find_client::warm(); continue };
                let r = galaxy_find_client::search(&galaxy_find_client::Query { text: &q, root: None, hidden: false, limit: FILES });
                sh.lock().unwrap().files = Some((g, r));
                unsafe { let _ = PostMessageW(Some(HWND(target as _)), msg, WPARAM(0), LPARAM(0)); }
            }
        }).ok();
        Launcher { tx, find, find_generation: 0, notify: (target, msg), shared, index_exe, generation: 0, refreshed: None }
    }

    /// Refresh the app list in the background when it's missing or older than a minute.
    fn refresh_apps(&mut self) {
        if self.refreshed.is_some_and(|t| t.elapsed().as_secs() < 60) { return; }
        self.refreshed = Some(std::time::Instant::now());
        let _ = self.tx.send(Job::Apps);
    }

    /// On open: a fresh app list and the Index server up (both off the UI thread).
    pub fn load_apps(&mut self) {
        self.refresh_apps();
        if self.index_exe.is_some() && !crate::modules::safe() { let _ = self.tx.send(Job::Warm); }
        if !crate::modules::safe() { let _ = self.find.send(FindJob::Warm); }
    }

    /// A Start menu folder changed (an app was installed or removed): read the list again now.
    pub fn apps_changed(&mut self) {
        self.refreshed = Some(std::time::Instant::now());
        let _ = self.tx.send(Job::Apps);
    }

    /// Load the app list only (start-up, off the UI thread), without waking Cosmos Index.
    pub fn load_apps_only(&mut self) { self.refresh_apps(); }

    /// Look for files by name; returns the search's generation (older results are ignored).
    pub fn search_files(&mut self, q: &str) -> u64 {
        self.find_generation += 1;
        if !crate::modules::safe() && !q.trim().is_empty() { let _ = self.find.send(FindJob::Search(self.find_generation, q.trim().to_string())); }
        self.find_generation
    }

    /// Switch the file search on: Windows asks for an administrator. The answer comes in `find_on`.
    pub fn turn_on_find(&self) {
        let (sh, (target, msg)) = (self.shared.clone(), self.notify);
        let _ = std::thread::Builder::new().name("file-search-on".into()).spawn(move || {
            let r = galaxy_find_client::turn_on();
            sh.lock().unwrap().find_on = Some(r);
            unsafe { let _ = PostMessageW(Some(HWND(target as _)), msg, WPARAM(0), LPARAM(0)); }
        });
    }

    /// Start an index search; returns its generation (older results are ignored).
    pub fn search(&mut self, q: &str) -> u64 {
        self.generation += 1;
        if self.index_exe.is_some() && !crate::modules::safe() && !q.trim().is_empty() { let _ = self.tx.send(Job::Search(self.generation, q.to_string())); }
        self.generation
    }
}

/// Every app: the Start menu's Apps folder (shortcuts from ProgramData and the user's folder,
/// Store/packaged apps, apps with an AppUserModelID) plus the Cosmos Studio apps, which live in
/// Downloads\Galaxy Studio and usually have no Start-menu entry. Cached in apps.json.
fn enumerate_apps() -> Vec<AppEntry> {
    let t0 = std::time::Instant::now();
    let mut out = apps_folder();
    let a = out.len();
    let suite = suite_apps();
    let s = suite.len();
    for e in suite {
        // a Start-menu entry with the same name wins (it has the proper AUMID)
        if !out.iter().any(|o| o.name.eq_ignore_ascii_case(&e.name)) { out.push(e); }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.name == b.name);
    crate::modules::log(&format!("search: apps indexed {} (appsfolder {a}, suite {s}) in {} ms", out.len(), t0.elapsed().as_millis()));
    if let Ok(b) = serde_json::to_vec(&out) {
        let p = cache_path();
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, b).is_ok() { let _ = std::fs::rename(&tmp, &p); }
    }
    out
}

fn apps_folder() -> Vec<AppEntry> {
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return out };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut items = [None, None, None, None, None, None, None, None, None, None, None, None, None, None, None, None];
            let mut n = 0u32;
            let r = en.Next(&mut items, Some(&mut n));
            if n == 0 { break; }
            for it in items.iter_mut().take(n as usize).filter_map(|i| i.take()) {
                let get = |k| it.GetDisplayName(k).ok().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s });
                if let (Some(name), Some(id)) = (get(SIGDN_NORMALDISPLAY), get(SIGDN_PARENTRELATIVEPARSING)) {
                    // skip uninstallers and help files that desktop apps drop into the Start menu
                    let l = name.to_lowercase();
                    if l.contains("uninstall") || l.contains("deinstall") || l.ends_with(" readme") || id.to_lowercase().ends_with(".url") { continue; }
                    out.push(AppEntry { name: crate::config::shown_name(&name), id });
                }
            }
            if r.is_err() { break; }
        }
    }
    out
}

/// Cosmos Studio apps next to this one or in Downloads\Cosmos Studio (not *.new.exe / *.old).
fn suite_apps() -> Vec<AppEntry> {
    let mut out: Vec<AppEntry> = Vec::new();
    let roots = [crate::config::exe_dir().parent().map(|p| p.to_path_buf()),
        std::env::var_os("USERPROFILE").map(|u| std::path::PathBuf::from(u).join("Downloads").join("Galaxy Studio"))];
    for root in roots.into_iter().flatten() {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for d in rd.flatten() {
            let stem = d.file_name().to_string_lossy().to_string();
            if !stem.starts_with("Galaxy") || stem.len() <= 6 { continue; }
            let exe = d.path().join(format!("{stem}.exe"));
            if !exe.is_file() { continue; }
            // "GalaxyFiles" → "Cosmos Files"
            let mut name = String::new();
            for (i, c) in stem.chars().enumerate() { if i > 0 && c.is_uppercase() { name.push(' '); } name.push(c); }
            let name = crate::config::shown_name(&name);
            if out.iter().any(|o| o.name == name) { continue; }
            out.push(AppEntry { name, id: exe.to_string_lossy().trim_start_matches(r"\\?\").to_string() });
        }
    }
    out
}

/// Lower case without accents (ä → a, ß → ss …), for matching.
pub fn fold(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.to_lowercase().chars() {
        match c {
            'ä' | 'à' | 'á' | 'â' | 'ã' | 'å' => o.push('a'), 'ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ø' => o.push('o'),
            'ü' | 'ù' | 'ú' | 'û' => o.push('u'), 'é' | 'è' | 'ê' | 'ë' => o.push('e'), 'í' | 'ì' | 'î' | 'ï' => o.push('i'),
            'ß' => o.push_str("ss"), 'ç' => o.push('c'), 'ñ' => o.push('n'),
            c => o.push(c),
        }
    }
    o
}

/// German ↔ English names of common Windows apps (either side typed finds the other).
const SYNONYMS: [(&str, &str); 16] = [
    ("rechner", "calculator"), ("einstellungen", "settings"), ("editor", "notepad"), ("explorer", "file explorer"),
    ("dateien", "files"), ("uhr", "clock"), ("kamera", "camera"), ("fotos", "photos"), ("kalender", "calendar"),
    ("aufgabenplanung", "task scheduler"), ("task-manager", "task manager"), ("eingabeaufforderung", "command prompt"),
    ("systemsteuerung", "control panel"), ("zeichentabelle", "character map"), ("bildschirm", "display"), ("wetter", "weather"),
];

/// Ranking (lower is better), None when it doesn't match: name prefix 0, word prefix 1, initials
/// ("gs" → Cosmos Studio) 2, anywhere 3, through a German/English synonym 4. Case- and accent-blind.
pub fn score(name: &str, q: &str) -> Option<u32> {
    let (n, q) = (fold(name), fold(q.trim()));
    if q.is_empty() { return Some(0); }
    let direct = |q: &str| -> Option<u32> {
        if n.starts_with(q) { return Some(0); }
        let words: Vec<&str> = n.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        if words.iter().any(|w| w.starts_with(q)) { return Some(1); }
        let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
        if q.len() >= 2 && !q.contains(' ') && initials.starts_with(q) { return Some(2); }
        n.contains(q).then_some(3)
    };
    // the names from before the suite was called Cosmos still find the apps
    if let Some(app) = n.strip_prefix("cosmos ") && direct(&q).is_none() {
        let old = match app { "ai" => "chat", "studio" => "video", a => a };
        if let Some(s) = score(&format!("Galaxy {app}"), &q).or_else(|| score(&format!("Galaxy {old}"), &q)) { return Some(s); } // COSMOS-KEEP
        return None;
    }
    direct(&q).or_else(|| {
        SYNONYMS.iter().find_map(|(de, en)| {
            if de.starts_with(&q) || q.starts_with(de) { direct(en).map(|_| 4) }
            else if en.starts_with(&q) || q.starts_with(en) { direct(de).map(|_| 4) }
            else { None }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching() {
        assert_eq!(score("Cosmos Video", "video"), Some(1));
        assert_eq!(score("Cosmos Video", "gv"), Some(2));
        assert_eq!(score("Cosmos Studio", "video"), Some(1));
        assert_eq!(score("Cosmos Studio", "galaxy video"), Some(0)); // COSMOS-KEEP
        assert_eq!(score("Cosmos Files", "galaxy files"), Some(0)); // COSMOS-KEEP
        assert_eq!(crate::config::shown_name("Galaxy Video"), "Cosmos Studio"); // COSMOS-KEEP
        assert_eq!(crate::config::shown_name("galaxy files"), "Cosmos Files"); // COSMOS-KEEP
        assert_eq!(crate::config::shown_name("Galaxy Buds"), "Galaxy Buds"); // COSMOS-KEEP
        assert_eq!(score("Cosmos Studio", "stud"), Some(1));
        assert_eq!(score("Cosmos AI", "chat"), Some(1));
        assert_eq!(score("Cosmos AI", "ai"), Some(1));
        assert_eq!(score("Cosmos Studio", "mail"), None);
        assert_eq!(score("Cosmos Video", "Gal"), Some(0));
        assert_eq!(score("Calculator", "Rechner"), Some(4));
        assert_eq!(score("Rechner", "calc"), Some(4));
        assert_eq!(score("Einstellungen", "settings"), Some(4));
        assert_eq!(score("Größe", "grosse"), Some(0));
        assert_eq!(score("Notepad", "zzz"), None);
    }
}
