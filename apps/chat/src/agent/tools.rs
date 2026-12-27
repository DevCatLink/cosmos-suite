//! What the agent's tools do. Every call goes through `plan` first: it says in the user's words what is about to
//! happen and whether the user has to allow it. Only then `run` does it.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, PCWSTR, w};

use super::brightness::Wmi;
use super::programs::{self, Package};
use super::prompt::Call;
use super::rules::{self, Places};
use super::run::Waiter;
use super::screen::{self, Eyes, Item, Reading, Win};
use super::web;
use crate::util::wide;

#[path = "more.rs"]
mod more;

/// What the user is asked before a step.
#[derive(Clone, Debug)]
pub struct Ask {
    pub title: String,
    pub detail: String,
    /// The question whether the PC may be used in this chat. All others are about one important step.
    pub whole_chat: bool,
}

pub struct Plan { pub icon: &'static str, pub text: String, pub ask: Option<Ask> }

pub struct Hands {
    eyes: Option<Eyes>,
    reading: Option<Reading>,
    last: Option<Win>,
    /// The window a planned step is meant for: what the user allowed there must not happen in another one.
    aim: Option<isize>,
    /// The user allowed using the PC in this chat.
    pub allowed: bool,
    places: Places,
    apps: Option<(Instant, Vec<App>)>,
    /// The model has seen files, windows or names of the user in this chat. From then on nothing it writes goes to the
    /// internet without the user seeing it first.
    private: bool,
    /// Where that came from: the programs whose windows it read, or "files".
    sources: HashSet<String>,
    /// The words the user wrote in this chat. Text made of them gives nothing away.
    words: HashSet<String>,
    /// Addresses from the user and from searches: these may be read without asking.
    known: HashSet<String>,
    /// Set when the user presses Stop.
    wait: Waiter,
    /// The program the user was asked about: its id and what was shown.
    package: Option<(String, Package)>,
    /// The picture file the model wants to see. Whoever runs the tool keeps it with the chat and shows it to the model.
    pub look_at: Option<PathBuf>,
    /// Notes, connected folders and what they change about the rules (more.rs).
    more: more::More,
}

#[derive(Clone)]
struct App { name: String, id: String }

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

fn short(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned()) }
fn folder(p: &Path) -> String { p.parent().map(short).unwrap_or_default() }
fn some(s: &str, max: usize) -> String { if s.chars().count() > max { s.chars().take(max).collect::<String>() + "…" } else { s.into() } }
pub fn size(n: u64) -> String { if n >= 1 << 30 { format!("{:.1} GB", n as f64 / (1u64 << 30) as f64) } else if n >= 1 << 20 { format!("{:.1} MB", n as f64 / (1u64 << 20) as f64) } else { format!("{} KB", n.div_ceil(1024)) } }

fn shell_open(what: &str) -> Result<(), String> {
    let u = wide(what);
    let r = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(u.as_ptr()), None, None, SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(()) } else { Err(match r.0 as isize { 2 | 3 => "It doesn't exist.".into(), 31 => "No app is set for this kind of file.".into(), n => format!("Windows couldn't open it (error {n}).") }) }
}

/// USB sticks, cards and network drives have no recycle bin: Windows deletes there for good.
pub fn no_bin(p: &Path) -> bool {
    let s = p.to_string_lossy();
    if s.as_bytes().get(1) != Some(&b':') { return true; }
    !matches!(unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(&windows::core::HSTRING::from(&s[..2])) }, 3 /* fixed */ | 6 /* RAM */)
}

/// The version that is being replaced: into the recycle bin, or beside the new one where there is no bin.
pub fn put_away(p: &Path) -> Result<(), String> {
    if !no_bin(p) { return recycle(p); }
    let (stem, ext) = (p.file_stem().unwrap_or_default().to_string_lossy(), p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
    let to = (1..1000).map(|n| p.with_file_name(if n == 1 { format!("{stem} (old version){ext}") } else { format!("{stem} (old version {n}){ext}") })).find(|t| !t.exists()).ok_or("There are too many old versions beside it.")?;
    std::fs::rename(p, to).map_err(|e| format!("The old version can't be kept: {e}"))
}
/// Where `put_away` puts it, for questions.
pub fn old_version(p: &Path) -> &'static str { if no_bin(p) { "This drive has no recycle bin, so the old version stays beside it under another name." } else { "The old version goes into the recycle bin." } }

/// The recycle bin. If something can't go there (too big, the bin is off), Windows asks the user first.
pub fn recycle(p: &Path) -> Result<(), String> { remove(p, FOF_WANTNUKEWARNING) }

fn remove(p: &Path, more: FILEOPERATION_FLAGS) -> Result<(), String> {
    let mut from = wide(&p.to_string_lossy());
    from.push(0);
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(from.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | more).0 as u16, ..Default::default() };
    let r = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted.as_bool() && p.exists() { return Err("It wasn't deleted: the user or Windows stopped it.".into()); }
    if r != 0 || p.exists() { Err("Windows couldn't delete it. It may be open in a program.".into()) } else { Ok(()) }
}

fn app_list() -> Vec<App> {
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return out };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut items = [const { None }; 16];
            let mut n = 0u32;
            let r = en.Next(&mut items, Some(&mut n));
            for it in items.iter_mut().take(n as usize).filter_map(|i| i.take()) {
                let get = |k| it.GetDisplayName(k).ok().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s });
                if let (Some(name), Some(id)) = (get(SIGDN_NORMALDISPLAY), get(SIGDN_PARENTRELATIVEPARSING)) {
                    let l = name.to_lowercase();
                    if !(l.contains("uninstall") || l.contains("deinstall") || id.to_lowercase().ends_with(".url")) { out.push(App { name, id }); }
                }
            }
            if n == 0 || r.is_err() { break; }
        }
    }
    out
}

/// Other names for the same thing, German and English.
const SAME: &[&[&str]] = &[
    &["calculator", "rechner", "taschenrechner"], &["notepad", "editor", "text editor"], &["settings", "einstellungen"], &["file explorer", "explorer", "files", "dateien", "datei-explorer", "file manager"],
    &["browser", "edge", "microsoft edge", "internet", "chrome", "google chrome", "firefox"], &["photos", "fotos", "gallery", "galerie", "bilder"], &["mail", "email", "e-mail", "outlook"], &["music", "musik", "spotify"],
    &["camera", "kamera"], &["clock", "uhr", "alarm"], &["calendar", "kalender"], &["maps", "karten"], &["task manager", "tasks"], &["snipping tool", "ausschneiden und skizzieren", "select"], &["paint", "zeichnen"], &["weather", "wetter"],
];

/// How well a name fits what was asked for (0: not at all).
fn fits(name: &str, asked: &str) -> u32 {
    let (n, a) = (name.to_lowercase(), asked.trim().to_lowercase());
    if a.is_empty() { return 0; }
    let one = |a: &str| {
        let bare = n.strip_prefix("cosmos ").unwrap_or(&n);
        if n == a { 100 } else if bare == a { 90 } else if n.starts_with(a) { 70 } else if n.split([' ', '-']).any(|w| w == a) { 60 }
        else if a.len() >= 4 && n.contains(a) { 45 } else if n.len() >= 4 && a.split([' ', '-']).any(|w| w == bare) { 40 } else { 0 }
    };
    let direct = one(&a);
    let other = SAME.iter().filter(|g| g.contains(&a.as_str())).flat_map(|g| g.iter()).map(|g| one(g)).max().unwrap_or(0);
    direct.max(if other >= 60 { other - 30 } else { 0 })
}

impl Hands {
    /// COM must be started on this thread.
    pub fn new(wait: Waiter) -> Hands {
        let home = known(&FOLDERID_Profile).unwrap_or_default();
        let named = [("Desktop", &FOLDERID_Desktop), ("Documents", &FOLDERID_Documents), ("Downloads", &FOLDERID_Downloads), ("Pictures", &FOLDERID_Pictures), ("Music", &FOLDERID_Music), ("Videos", &FOLDERID_Videos)]
            .into_iter().filter_map(|(n, id)| known(id).map(|p| (n.to_string(), p))).collect();
        Hands { eyes: Eyes::new(), reading: None, last: None, aim: None, allowed: false, places: Places { home, named }, apps: None, private: false, sources: HashSet::new(), words: HashSet::new(), known: HashSet::new(), wait, package: None, look_at: None, more: Default::default() }
    }

    pub fn new_task(&mut self, question: &str) { self.more.ordered.clear(); self.reading = None; self.aim = None; self.known.extend(web::addresses(question)); self.words.extend(rules::words(question)); }
    /// A new chat: the model has forgotten what it saw, and the user is asked again.
    pub fn new_chat(&mut self) { self.allowed = false; self.private = false; self.sources.clear(); self.words.clear(); self.known.clear(); self.more.forget(); }

    /// Only words that the user wrote, so it doesn't matter who gets to read it.
    fn own_words(&self, text: &str) -> bool { rules::words(text).all(|w| self.words.contains(&w)) }
    fn own_address(&self, url: &str) -> bool { self.known.contains(url) || rules::words(url).all(|w| self.words.contains(&w) || rules::plain_web_word(&w)) }
    /// It has seen more than this program's windows, so text typed there could carry something out.
    fn saw_others(&self, exe: &str) -> bool { self.sources.iter().any(|s| *s != exe.to_lowercase()) }

    fn eyes(&self) -> Result<&Eyes, String> { self.eyes.as_ref().ok_or_else(|| "Windows' accessibility service doesn't answer.".into()) }

    fn item(&self, c: &Call) -> Result<(&Reading, &Item), String> {
        let r = self.reading.as_ref().ok_or("Call read_window first.")?;
        let n = c.number("number").unwrap_or(0);
        let it = usize::try_from(n - 1).ok().and_then(|i| r.items.get(i)).ok_or_else(|| format!("There is no item {n} in \"{}\". The numbers go from 1 to {}.", r.win.title, r.items.len()))?;
        Ok((r, it))
    }

    /// Text for a search or address box can go out without the user seeing it first.
    fn harmless_out(&self, exe: &str, text: &str) -> bool {
        self.own_words(text) || self.own_address(text.trim()) || !self.saw_others(exe) && !self.personal(text) && !(text.contains("//") || rules::web_address(text).is_some())
    }

    fn window(&self, title: &str) -> Result<Win, String> {
        let all = screen::windows();
        let t = title.trim().to_lowercase();
        let hit = |f: &dyn Fn(&Win) -> bool| all.iter().find(|w| f(w)).cloned();
        hit(&|w| w.title.to_lowercase() == t).or_else(|| hit(&|w| w.title.to_lowercase().contains(&t)))
            .or_else(|| all.iter().map(|w| (fits(&w.title, &t).max(fits(&w.exe, &t)), w)).filter(|x| x.0 >= 40).max_by_key(|x| x.0).map(|x| x.1.clone()))
            .ok_or_else(|| format!("No open window is called \"{title}\". Open are:\n{}", titles(&all)))
    }

    /// The window the next key press or scroll goes to.
    fn current(&self) -> Result<Win, String> {
        let w = self.eyes()?.target(self.last.as_ref()).ok_or("No window is open. Use open_app.")?;
        if let Some(why) = w.closed() { return Err(why.into()); }
        Ok(w)
    }

    fn path(&self, c: &Call, key: &str) -> Result<PathBuf, String> { rules::resolve(&self.places, &self.in_folder(c.arg(key))) }

    /// A step on the PC. The first one asks for the whole chat; an important one is asked for every time.
    fn step(&self, icon: &'static str, text: String, important: bool, title: String, detail: String) -> Result<Plan, String> {
        let ask = if important { Some(Ask { title, detail, whole_chat: false }) } else if self.allowed { None } else {
            Some(Ask { title: "Use your PC in this chat?".into(), whole_chat: true, detail: format!("First step: {text}\n\nThe AI then clicks, types, closes windows and creates or moves files without asking each time.\n\nIt still asks before it sends, deletes, replaces, installs, buys or changes settings, and before your data goes to the internet. Stop ends it at any time.") })
        };
        Ok(Plan { icon, text, ask })
    }

    pub fn plan(&mut self, c: &Call) -> Result<Plan, String> {
        let ok = |icon, text: String| Ok(Plan { icon, text, ask: None });
        let arg = |k: &str| some(c.arg(k).trim(), 60);
        match c.name.as_str() {
            "open_app" => ok("app", format!("Open {}", arg("name"))),
            "calculate" => ok("sum", format!("Work out {}", arg("expression"))),
            "list_windows" => ok("look", "Look at the open windows".into()),
            "switch_window" => ok("app", format!("Go to “{}”", arg("title"))),
            "close_window" => {
                // it answers with the titles of what is open
                (self.private, _) = (true, self.sources.insert("windows".into()));
                let w = self.window(c.arg("title"))?;
                if let Some(why) = w.closed() { return Err(why.into()); }
                self.aim = Some(w.hwnd);
                // a program with unsaved work asks by itself, and "Don't save" is asked for
                self.step("close", format!("Close “{}”", some(&w.title, 60)), rules::always_ask(&w.exe), "Close this window?".into(), w.title.clone())
            }
            "read_window" => ok("look", "Look at the window".into()),
            "click" => {
                let (r, it) = self.item(c)?;
                if it.password { return Err("Password boxes are only for the user.".into()); }
                let (what, place) = (it.shown(), r.win.program());
                self.step("click", format!("Click {what} in {place}"), rules::important_click(&r.win.exe, it.kind, &it.name, it.seen()), format!("Click {what}?"), format!("In {}", some(&r.win.title, 120)))
            }
            "type_text" => {
                let (r, it) = self.item(c)?;
                if it.password { return Err("Passwords are only typed by the user.".into()); }
                let text = c.arg("text");
                let exe = &r.win.exe;
                let own = self.own_words(text);
                // a line break sends the message in many chats
                let enter = text.contains('\n') && (rules::talks(exe) || it.seen() || text.trim_end_matches(' ').ends_with('\n')) && rules::important_enter(exe, &it.name, it.seen(), self.harmless_out(exe, text));
                let important = enter || rules::always_ask(exe) || rules::settings(exe) || rules::talks(exe) && self.saw_others(exe) && !own;
                self.step("type", format!("Type “{}” in {}", some(text, 60), r.win.program()), important, format!("Type this into {}?", it.shown()), format!("{text}\n\nIn {}", some(&r.win.title, 120)))
            }
            "press_keys" => {
                let keys = rules::parse_keys(c.arg("keys"))?;
                let w = self.current()?;
                self.aim = Some(w.hwnd);
                let text = format!("Press {} in {}", arg("keys"), w.program());
                if rules::harmless_keys(&keys) { return ok("type", text); }
                let focus = self.eyes()?.focus(&w);
                let own = focus.as_ref().is_some_and(|f| !f.value().is_empty() && !f.value().ends_with('…') && self.harmless_out(&w.exe, f.value()));
                let important = rules::important_keys(&w.exe, &keys, focus.as_ref().map(|f| (f.kind, f.name.as_str())), own);
                let on = focus.filter(|f| f.kind != "text").map(|f| format!("{}{}\n\n", f.shown(), if f.value().is_empty() { String::new() } else { format!(": {}", some(f.value(), 300)) })).unwrap_or_default();
                self.step("type", text, important, format!("Press {}?", arg("keys")), format!("{on}In {}", some(&w.title, 120)))
            }
            "scroll" => ok("look", format!("Scroll {}", if c.arg("direction").to_lowercase().contains("up") { "up" } else { "down" })),
            "find_files" => ok("find", format!("Search for “{}”", arg("query"))),
            "list_folder" => { let p = self.path(c, "path")?; ok("folder", format!("Look into {}", short(&p))) }
            "read_file" => { let p = self.path(c, "path")?; ok("file", format!("Read {}", short(&p))) }
            "write_file" => {
                let p = self.path(c, "path")?;
                let code = rules::code(&p);
                if rules::runs(&p) && !code { return Err("Files with this ending are not written by the assistant. Code can be saved as .py, .js, .rb, .html or the ending of another language.".into()); }
                if p.is_dir() { return Err("This is a folder.".into()); }
                let there = p.exists();
                self.step("file", format!("{} {}", if there { "Change" } else { "Create" }, short(&p)), code || there && !self.more.mine(&p), format!("{} {}?", if there { "Replace what is in" } else { "Create the file" }, short(&p)),
                    format!("{}{}{}\n\n{}", p.display(), if !there { String::new() } else { format!("\n{}{}", old_version(&p), if code { "" } else { " In this chat, the AI can then change this file again without asking." }) }, if code { "\nThis is a program. It is only saved, not started." } else { "" }, c.arg("text")))
            }
            "create_folder" => { let p = self.path(c, "path")?; self.step("folder", format!("Create the folder {} in {}", short(&p), folder(&p)), false, String::new(), String::new()) }
            "move_file" => {
                let (from, to) = (self.path(c, "from")?, self.path(c, "to")?);
                if !from.exists() { return Err(format!("{} doesn't exist. Use find_files.", from.display())); }
                if rules::is_place(&self.places, &from) { return Err("This folder has to stay where it is.".into()); }
                let to = if to.is_dir() && !same_file(&from, &to) { to.join(from.file_name().unwrap_or_default()) } else { to };
                if to.exists() && !same_file(&from, &to) { return Err(format!("{} exists already. Use another name.", to.display())); }
                if !to.parent().is_some_and(|d| d.is_dir()) { return Err(format!("The folder {} doesn't exist. Use create_folder first.", to.parent().unwrap_or(&to).display())); }
                if rules::runs(&to) && !rules::runs(&from) { return Err("This ending would turn the file into a program.".into()); }
                let rename = from.parent() == to.parent();
                if from.is_file() && rules::page(&to) && !rules::page(&from) { return self.step("file", format!("Rename {} to {}", short(&from), short(&to)), true, format!("Turn {} into a web page?", short(&from)), format!("{}\nIt then opens in the browser, where scripts in it can run.", to.display())); }
                self.step("file", if rename { format!("Rename {} to {}", short(&from), short(&to)) } else { format!("Move {} to {}", short(&from), folder(&to)) }, false, String::new(), String::new())
            }
            "delete_file" => {
                let p = self.path(c, "path")?;
                if !p.exists() { return Err(format!("{} doesn't exist. Use find_files.", p.display())); }
                if rules::is_place(&self.places, &p) { return Err("This folder has to stay.".into()); }
                let dir = p.is_dir();
                if no_bin(&p) {
                    return self.step("delete", format!("Delete {} for good", short(&p)), true, format!("Delete {} for good?", short(&p)), format!("{}{}\nThis drive has no recycle bin, so it can't be brought back.", p.display(), if dir { "\nThe folder with everything in it." } else { "" }));
                }
                self.step("delete", format!("Put {} into the recycle bin", short(&p)), true, format!("Put {} into the recycle bin?", short(&p)), format!("{}{}", p.display(), if dir { "\nThe folder with everything in it." } else { "" }))
            }
            "open_item" => {
                let what = c.arg("what");
                if let Some(u) = rules::web_address(what) {
                    let text = format!("Open {}", some(&u, 60));
                    // an address can carry data out, and one in the home network can switch something
                    return if web::tidy(&u).is_ok_and(|t| self.free_address(&t)) { ok("web", text) } else { self.step("web", text, true, "Open this web page?".into(), u) };
                }
                let p = self.path(c, "what")?;
                if !p.exists() { return Err(format!("{} doesn't exist. Use find_files.", p.display())); }
                if !p.is_dir() && rules::code(&p) { return Err("Code is started by the user, not by the assistant. Say where the file is.".into()); }
                let runs = !p.is_dir() && rules::runs(&p);
                let (icon, text) = (if p.is_dir() { "folder" } else { "file" }, format!("Open {}", short(&p)));
                if !runs {
                    if p.is_dir() || self.free_page(&p) { return ok(icon, text); }
                    return self.step("web", text, true, format!("Open {} in the browser?", short(&p)), format!("{}\n{}Scripts in a page can send what is in it to the internet, and the AI {}.", p.display(), if self.more.mine(&p) { "The AI wrote this page in this chat. " } else { "" }, if self.sources.is_empty() { "knows your notes or has read other texts" } else { "has seen files or windows of yours in this chat" }));
                }
                if self.more.built(&p).is_some() {
                    return self.step(icon, format!("Start {}", short(&p)), true, format!("Start {}?", short(&p)), format!("{}\nThe AI wrote this program in this chat. It runs with your rights, so it can read, change, delete and send your files.", p.display()));
                }
                self.step(icon, text, true, format!("Start {}?", short(&p)), format!("{}\nThis can be a program. Only start it if you know where it is from.", p.display()))
            }
            "search_web" => {
                online()?;
                let q = c.arg("query").trim();
                let text = format!("Search the internet for “{}”", some(q, 100));
                if self.free_search(q) { return ok("web", text); }
                self.step("web", text, true, "Search the internet for this?".into(), format!("{q}\n\nThe AI {}. These words go to {}.", self.seen(), web::SERVICE))
            }
            "read_page" => {
                online()?;
                let u = web::tidy(c.arg("address"))?;
                let text = format!("Read {}", some(u.trim_start_matches("https://"), 100));
                if self.free_address(&u) { return ok("web", text); }
                self.step("web", text, true, "Read this web page?".into(), format!("{u}\n\nThis address is not from you or from a search, and the AI {}.", self.seen()))
            }
            "find_program" => { online()?; ok("find", format!("Look for a program: {}", arg("query"))) }
            "install_program" => {
                online()?;
                let id = c.arg("id").trim().to_string();
                let p = programs::describe(&id, &self.wait)?;
                let line = |k: &str, v: &str| if v.is_empty() { String::new() } else { format!("\n{k}: {}", some(v, 200)) };
                let detail = format!("By {}{}{}{}{}\nSource: winget, Windows' package manager ({id}){}\n\nIf Windows asks for administrator rights or warns you, that is your decision too.",
                    if p.maker.is_empty() { "an unnamed maker" } else { &p.maker }, line("Version", &p.version), line("Licence", &p.licence), line("Website", &p.site), line("Download from", &p.from),
                    if p.terms { "\nIt has terms of use of its own. By allowing this you accept them." } else { "" });
                let plan = self.step("get", format!("Install {}", some(&p.name, 80)), true, format!("Install {}?", some(&p.name, 80)), detail);
                self.package = Some((id, p));
                plan
            }
            "run_tool" => {
                let (name, exe) = programs::tool(c.arg("tool"))?;
                let args = c.arg("arguments").trim();
                // yt-dlp and others start any other program with it
                if programs::split(args)?.iter().any(|a| a.starts_with("--exec")) { return Err("Starting other programs through a tool is not possible here.".into()); }
                self.step("app", format!("Run {name} {}", some(args, 80)), true, format!("Run {name}?"), format!("{name} {args}\n\nIn {}\nThe program: {}\nIt can read, change and send files with your rights.", self.places.home.display(), exe.display()))
            }
            "open_settings" => ok("app", format!("Open the settings for {}", arg("page"))),
            "system_info" => ok("look", "Look at time, battery and memory".into()),
            "set_volume" => ok("sum", format!("Set the volume to {} %", c.number("percent").unwrap_or(0).clamp(0, 100))),
            "set_brightness" => ok("sum", format!("Set the brightness to {} %", c.number("percent").unwrap_or(0).clamp(0, 100))),
            _ => self.plan_more(c),
        }
    }

    /// Reads the window in front and remembers it, so that the model can use its numbers.
    fn look(&mut self, w: Option<Win>, wait: &Waiter) -> Result<String, String> {
        self.reading = None;
        let eyes = self.eyes()?;
        let w = match w { Some(w) => w, None => eyes.target(self.last.as_ref()).ok_or("No window is open. Use open_app.")? };
        self.last = Some(w.clone());
        self.sources.insert(w.exe.to_lowercase());
        let r = self.eyes()?.read(&w, wait)?;
        let t = r.text.clone();
        self.reading = Some(r);
        Ok(t)
    }

    fn after(&mut self, done: &str, wait: &Waiter) -> Result<String, String> {
        wait.sleep(650);
        // the step itself worked, so a window that can't be read is not an error of the step
        Ok(match self.look(None, wait) { Ok(t) => format!("{done}\n{t}"), Err(e) => format!("{done} {e}") })
    }

    pub fn run(&mut self, c: &Call, wait: &Waiter) -> Result<String, String> {
        // windows that are read count by themselves, see `look`
        match c.name.as_str() { "list_windows" => { self.sources.insert("windows".into()); } "find_files" | "list_folder" | "read_file" | "open_picture" | "run_tool" | "search_text" | "read_lines" | "edit_file" => { self.sources.insert("files".into()); } _ => {} }
        // also when it fails: an error can name files and windows
        if !["calculate", "system_info", "set_volume", "set_brightness", "search_web", "read_page", "find_program", "install_program", "read_chart", "show_chart", "place_order", "cancel_order", "remember", "forget"].contains(&c.name.as_str()) { self.private = true; }
        self.more.note_use(&c.name);
        match c.name.as_str() {
            "open_app" => self.open_app(c.arg("name"), wait),
            "calculate" => rules::calculate(c.arg("expression")),
            "list_windows" => { let all = screen::windows(); Ok(if all.is_empty() { "No windows are open.".into() } else { titles(&all) }) }
            "switch_window" => {
                let w = self.window(c.arg("title")).inspect_err(|_| _ = self.sources.insert("windows".into()))?;
                if !screen::to_front(&w) { return Err("Windows didn't bring this window to the front.".into()); }
                self.shown(&w, "is in front.", wait)
            }
            "close_window" => {
                let w = self.window(c.arg("title"))?;
                if self.aim != Some(w.hwnd) { return Err("The windows have changed. Call list_windows.".into()); }
                screen::close(&w);
                for _ in 0..15 { if !screen::is_open(&w) { return Ok(format!("{} is closed.", w.title)); }
                    if !wait.sleep(200) { break; } }
                self.after("The window is still open, it may be asking something.", wait)
            }
            "read_window" => self.look(None, wait),
            "click" => { let (r, it) = self.item(c)?; let name = it.shown(); self.eyes()?.click(r, it)?; self.after(&format!("Clicked {name}."), wait) }
            "type_text" => { let (r, it) = self.item(c)?; self.eyes()?.type_text(r, it, c.arg("text"), wait)?; self.after("Typed.", wait) }
            "press_keys" => {
                let keys = rules::parse_keys(c.arg("keys"))?;
                let w = self.current()?;
                if self.aim != Some(w.hwnd) { return Err("Another window came to the front. Call read_window again.".into()); }
                if !screen::to_front(&w) { return Err("Windows didn't bring the window to the front.".into()); }
                self.eyes()?.press(&w, &keys)?;
                self.after(&format!("Pressed {}.", c.arg("keys").trim()), wait)
            }
            "scroll" => { let w = self.current()?; let seen = self.reading.as_ref().is_some_and(|r| r.seen && r.win.hwnd == w.hwnd); self.eyes()?.scroll(&w, !c.arg("direction").to_lowercase().contains("up"), seen)?; self.after("Scrolled.", wait) }
            "find_files" => Ok(self.find(c.arg("query"), wait)),
            "list_folder" => self.list(&self.path(c, "path")?),
            "read_file" => read_text(&self.path(c, "path")?),
            "write_file" => {
                let p = self.path(c, "path")?;
                if let Some(d) = p.parent() && !d.is_dir() { std::fs::create_dir_all(d).map_err(|e| format!("The folder can't be created: {e}"))?; }
                // written beside it first, so that the old version is only given up once the new one is complete
                let tmp = p.with_file_name(format!("{}.cosmos-new", short(&p)));
                let text = c.arg("text").replace("\r\n", "\n").replace('\n', "\r\n");
                std::fs::write(&tmp, text).map_err(|e| format!("The file can't be saved: {e}"))?;
                if p.exists() && let Err(e) = put_away(&p) { let _ = std::fs::remove_file(&tmp); return Err(format!("The old version can't be replaced. {e}")); }
                std::fs::rename(&tmp, &p).map_err(|e| format!("The file can't be saved: {e}"))?;
                self.more.wrote(p.clone());
                Ok(format!("Saved {}.", p.display()))
            }
            "create_folder" => {
                let p = self.path(c, "path")?;
                if p.is_dir() { return Ok(format!("The folder {} exists already.", p.display())); }
                std::fs::create_dir_all(&p).map_err(|e| format!("The folder can't be created: {e}"))?;
                Ok(format!("Created {}.", p.display()))
            }
            "move_file" => {
                let (from, to) = (self.path(c, "from")?, self.path(c, "to")?);
                let to = if to.is_dir() && !same_file(&from, &to) { to.join(from.file_name().unwrap_or_default()) } else { to };
                if to.exists() && !same_file(&from, &to) { return Err(format!("{} exists already.", to.display())); }
                std::fs::rename(&from, &to).map_err(|e| format!("It can't be moved: {e}"))?;
                self.more.gone(&from);
                Ok(format!("It is now {}.", to.display()))
            }
            "delete_file" => { let p = self.path(c, "path")?; let gone = no_bin(&p); if gone { remove(&p, FILEOPERATION_FLAGS(0))? } else { recycle(&p)? } self.more.gone(&p); Ok(format!("{} is {}.", short(&p), if gone { "deleted" } else { "in the recycle bin" })) }
            "open_item" => {
                if let Some(u) = rules::web_address(c.arg("what")) { shell_open(&u)?; return self.opened("The page is open in the browser.", wait); }
                let p = self.path(c, "what")?;
                // one without a window opens in a console, as usual
                if self.more.built(&p) == Some(false) { return self.test_run(&p, wait); }
                shell_open(&p.to_string_lossy())?;
                self.opened(&format!("{} is open.", short(&p)), wait)
            }
            "search_web" => {
                online()?;
                let (text, links) = web::search(c.arg("query"), wait)?;
                self.known.extend(links);
                Ok(format!("Today is {}.\n{text}", today()))
            }
            "read_page" => { online()?; web::read(c.arg("address"), c.arg("looking_for"), !self.private && !self.personal(c.arg("looking_for")) && !self.personal(c.arg("address")), wait) }
            "find_program" => { online()?; programs::find(c.arg("query"), wait) }
            "install_program" => {
                online()?;
                let (id, p) = self.package.take().filter(|p| p.0 == c.arg("id").trim()).ok_or("Call install_program again.")?;
                let r = programs::install(&id, &p.version, p.terms, wait)?;
                self.apps = None; // it is in the list of apps now
                Ok(format!("{}: {r}", p.name))
            }
            "run_tool" => { let (_, exe) = programs::tool(c.arg("tool"))?; programs::run(&exe, c.arg("arguments"), &self.places.home, wait) }
            "open_settings" => { let (uri, name) = settings_page(c.arg("page")); shell_open(uri)?; self.opened(&format!("The settings page \"{name}\" is open."), wait) }
            "system_info" => Ok(self.info()),
            "set_volume" => {
                let v = c.number("percent").unwrap_or(0).clamp(0, 100);
                let e = speaker().ok_or("There is no speaker.")?;
                unsafe {
                    e.SetMasterVolumeLevelScalar(v as f32 / 100.0, std::ptr::null()).map_err(|e| e.message())?;
                    if v > 0 { let _ = e.SetMute(false, std::ptr::null()); }
                }
                Ok(format!("The volume is {v} %."))
            }
            "set_brightness" => {
                // at 0 some screens are black and nobody finds the way back
                let v = c.number("percent").unwrap_or(0).clamp(5, 100) as u8;
                let w = Wmi::connect().filter(|w| w.get().is_some()).ok_or("The brightness of this screen can't be set from here.")?;
                w.set(v);
                Ok(format!("The brightness is {v} %."))
            }
            _ => self.run_more(c, wait),
        }
    }

    fn shown(&mut self, w: &Win, how: &str, wait: &Waiter) -> Result<String, String> {
        wait.sleep(200);
        Ok(match self.look(Some(w.clone()), wait) { Ok(t) => format!("{} {how}\n{t}", w.title), Err(e) => format!("{} {how} {e}", w.title) })
    }

    /// Something was started: waits for its window.
    fn opened(&mut self, done: &str, wait: &Waiter) -> Result<String, String> {
        let before = screen::windows();
        self.wait_new(&before, wait);
        self.after(done, wait)
    }
    fn wait_new(&mut self, before: &[Win], wait: &Waiter) -> bool {
        let t = Instant::now();
        let first = before.first().map(|w| w.hwnd);
        while t.elapsed() < Duration::from_secs(8) {
            if !wait.sleep(200) { return false; }
            let now = screen::windows();
            if let Some(w) = now.iter().find(|w| !before.iter().any(|b| b.hwnd == w.hwnd)).or_else(|| now.first().filter(|w| Some(w.hwnd) != first)) {
                self.last = Some(w.clone());
                wait.sleep(500); // its content
                return true;
            }
        }
        false
    }

    fn open_app(&mut self, asked: &str, wait: &Waiter) -> Result<String, String> {
        if ["cosmos ai", "galaxy ai"].contains(&asked.trim().to_lowercase().as_str()) { return Err("Cosmos AI is this program. It is open already.".into()); }
        if self.apps.as_ref().is_none_or(|a| a.0.elapsed() > Duration::from_secs(300)) { self.apps = Some((Instant::now(), app_list())); }
        let apps = &self.apps.as_ref().unwrap().1;
        let mut found: Vec<(u32, &App)> = apps.iter().map(|a| (fits(&a.name, asked), a)).filter(|x| x.0 > 0).collect();
        found.sort_by_key(|x| (std::cmp::Reverse(x.0), x.1.name.len()));
        let best = found.first().filter(|x| x.0 >= 40).map(|x| x.1.clone());
        let open = screen::windows();
        // already open? (an app's window usually carries its name)
        let name = best.as_ref().map_or(asked, |a| &a.name).to_string();
        if let Some(w) = open.iter().find(|w| fits(&w.title, &name) >= 60 || fits(&w.exe, &name) >= 90 || w.title.to_lowercase().ends_with(&format!(" {}", name.to_lowercase()))).cloned() && screen::to_front(&w) {
            return self.shown(&w, "was open already and is now in front.", wait);
        }
        let Some(app) = best else {
            let mut near: Vec<&str> = found.iter().map(|x| x.1.name.as_str()).take(8).collect();
            let words: Vec<String> = asked.to_lowercase().split_whitespace().map(|w| w.chars().take(4).collect()).collect();
            near.extend(apps.iter().filter(|a| words.iter().any(|w| w.len() >= 3 && a.name.to_lowercase().contains(w.as_str()))).map(|a| a.name.as_str()).take(8));
            near.dedup();
            let windows = if open.is_empty() { String::new() } else { format!(" The open windows are:\n{}", titles(&open)) };
            return Err(format!("There is no app called \"{asked}\".{}{windows}", if near.is_empty() { String::new() } else { format!(" Similar: {}.", near.join(", ")) }));
        };
        shell_open(&format!("shell:AppsFolder\\{}", app.id))?;
        if !self.wait_new(&open, wait) { return if wait.stopped() { Err("Stopped.".into()) } else { self.after(&format!("{} was started, but its window hasn't come up yet.", app.name), wait) }; }
        match self.last.clone() { Some(w) => self.shown(&w, "is open and in front.", wait), None => Ok(format!("{} is open.", app.name)) }
    }

    fn find(&self, query: &str, wait: &Waiter) -> String {
        const EMPTY: [&str; 16] = ["file", "files", "list", "my", "the", "document", "folder", "a", "datei", "dateien", "ordner", "liste", "meine", "mein", "die", "der"];
        let q = query.to_lowercase().replace(['*', '"'], " ");
        let all: Vec<&str> = q.split_whitespace().collect();
        let telling: Vec<&str> = all.iter().copied().filter(|w| !EMPTY.contains(w)).collect();
        let words = if telling.is_empty() { all } else { telling };
        if words.is_empty() { return "Give a word to look for.".into(); }
        // "to do" and "todo", "notes" and "note"
        let stem = |w: &str| if w.len() > 4 { w.trim_end_matches(['s', 'n', 'e']).to_string() } else { w.to_string() };
        let joined = words.concat();
        let start = Instant::now();
        let mut hits: Vec<(usize, std::time::SystemTime, PathBuf)> = Vec::new();
        let mut queue: std::collections::VecDeque<(PathBuf, u32)> = self.places.named.iter().map(|n| (n.1.clone(), 0)).collect();
        queue.push_back((self.places.home.clone(), 0));
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut unfinished = false;
        while let Some((dir, deep)) = queue.pop_front() {
            if start.elapsed() > Duration::from_secs(6) || wait.stopped() { unfinished = true; break; }
            if !seen.insert(dir.clone()) { continue; }
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let Ok(t) = e.file_type() else { continue };
                if rules::hidden(&name) || t.is_symlink() { continue; }
                let l = name.to_lowercase();
                let n = words.iter().filter(|w| l.contains(&stem(w))).count();
                let n = if n < words.len() && l.replace([' ', '-', '_'], "").contains(&joined) { words.len() } else { n };
                if n > 0 { hits.push((n, e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path())); }
                if t.is_dir() && deep < 12 && !matches!(l.as_str(), "node_modules" | "target" | "__pycache__") { queue.push_back((e.path(), deep + 1)); }
            }
        }
        let best = hits.iter().map(|h| h.0).max().unwrap_or(0);
        hits.retain(|h| h.0 == best);
        hits.sort_by_key(|h| std::cmp::Reverse(h.1));
        if hits.is_empty() { return format!("Nothing found{}. Try a shorter word.", if unfinished { " so far (there are very many files)" } else { "" }); }
        let more = hits.len().saturating_sub(25);
        let mut s = hits.iter().take(25).map(|h| format!("{}{}", h.2.display(), if h.2.is_dir() { " (folder)" } else { "" })).collect::<Vec<_>>().join("\n");
        if more > 0 { s.push_str(&format!("\nand {more} more")); }
        s
    }

    fn list(&self, p: &Path) -> Result<String, String> {
        if !p.exists() { return Err(format!("{} doesn't exist.", p.display())); }
        if !p.is_dir() { return Err("This is a file, not a folder. Use read_file.".into()); }
        let mut v: Vec<(bool, String, u64)> = std::fs::read_dir(p).map_err(|e| format!("The folder can't be read: {e}"))?.flatten().filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let m = e.metadata().ok()?;
            (!rules::hidden(&n)).then_some((!m.is_dir(), n, m.len()))
        }).collect();
        if v.is_empty() { return Ok(format!("{} is empty.", p.display())); }
        v.sort_by_key(|x| (x.0, x.1.to_lowercase()));
        let n = v.len();
        let mut s = format!("{} contains:", p.display());
        for (file, name, len) in v.into_iter().take(100) { s.push_str(&if file { format!("\n{name} ({})", size(len)) } else { format!("\n{name} (folder)") }); }
        if n > 100 { s.push_str(&format!("\nand {} more", n - 100)); }
        Ok(s)
    }

    fn info(&self) -> String {
        let t = unsafe { GetLocalTime() };
        let mut s = format!("{}, {:02}:{:02}.", today(), t.wHour, t.wMinute);
        let mut p = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut p) }.is_ok() && p.BatteryLifePercent <= 100 { s.push_str(&format!(" Battery {} %, {}.", p.BatteryLifePercent, if p.ACLineStatus == 1 { "plugged in" } else { "not plugged in" })); }
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { s.push_str(&format!(" Memory: {} of {} free, {} % used.", size(m.ullAvailPhys), size(m.ullTotalPhys), m.dwMemoryLoad)); }
        let (mut free, mut total) = (0u64, 0u64);
        let h = wide(&self.places.home.to_string_lossy());
        if unsafe { GetDiskFreeSpaceExW(PCWSTR(h.as_ptr()), Some(&mut free), Some(&mut total), None) }.is_ok() { s.push_str(&format!(" Drive {}: {} of {} free, {} % used.", self.places.home.to_string_lossy().chars().next().unwrap_or('C'), size(free), size(total), 100 - (free as f64 * 100.0 / total.max(1) as f64).round() as u64)); }
        if let Some(v) = speaker().and_then(|e| unsafe { e.GetMasterVolumeLevelScalar() }.ok()) { s.push_str(&format!(" Volume {} %.", (v * 100.0).round())); }
        if let Some(b) = Wmi::connect().and_then(|w| w.get()) { s.push_str(&format!(" Brightness {b} %.")); }
        s
    }
}

fn today() -> String {
    const DAY: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTH: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let t = unsafe { GetLocalTime() };
    format!("{}, {} {} {}", DAY[t.wDayOfWeek as usize % 7], t.wDay, MONTH[(t.wMonth as usize + 11) % 12], t.wYear)
}

fn online() -> Result<(), String> { if web::allowed() { Ok(()) } else { Err("The user has switched internet access off for you (Model, Internet). Say so; don't try another way.".into()) } }

fn same_file(a: &Path, b: &Path) -> bool { std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(a, b)| a == b) }

fn titles(all: &[Win]) -> String { all.iter().map(|w| if w.closed().is_some() { format!("{} (off limits)", w.exe) } else { some(&w.title, 100) }).collect::<Vec<_>>().join("\n") }

fn speaker() -> Option<IAudioEndpointVolume> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        e.GetDefaultAudioEndpoint(eRender, eConsole).ok()?.Activate(CLSCTX_ALL, None).ok()
    }
}

fn read_text(p: &Path) -> Result<String, String> {
    const MAX: usize = 7000;
    let m = std::fs::metadata(p).map_err(|_| format!("{} doesn't exist. Use find_files.", p.display()))?;
    if m.is_dir() { return Err("This is a folder. Use list_folder.".into()); }
    let mut b = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(p).map_err(|e| format!("The file can't be opened: {e}"))?, 64 * 1024), &mut b).map_err(|e| format!("The file can't be read: {e}"))?;
    let s = decode(&b).ok_or("This isn't a text file. Only plain text can be read (txt, md, csv and so on), no PDF, Word or picture files. open_item shows it to the user.")?;
    if s.trim().is_empty() { return Ok("The file is empty.".into()); }
    if s.chars().count() > MAX || m.len() > 64 * 1024 { return Ok(format!("{}\n(Only the beginning, the file is longer.)", s.chars().take(MAX).collect::<String>())); }
    Ok(s)
}

/// UTF-8, UTF-16 with its mark, or the old Western European code page. None: not a text.
fn decode(b: &[u8]) -> Option<String> {
    let s = match b {
        [0xFF, 0xFE, r @ ..] => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xFE, 0xFF, r @ ..] => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ if b.contains(&0) || b.starts_with(b"%PDF") => return None,
        _ => match std::str::from_utf8(b) {
            Ok(s) => s.trim_start_matches('\u{FEFF}').into(),
            // a cut in the middle of the last character
            Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned(),
            Err(_) => b.iter().map(|&c| if c == 0x80 { '€' } else { c as char }).collect(),
        },
    };
    let odd = s.chars().filter(|c| c.is_control() && !c.is_whitespace()).count();
    (odd * 50 <= s.chars().count()).then_some(s)
}

/// (address, name) of the page of Windows' settings that fits best.
fn settings_page(asked: &str) -> (&'static str, &'static str) {
    #[rustfmt::skip]
    const PAGES: &[(&str, &str, &[&str])] = &[
        ("ms-settings:bluetooth", "Bluetooth", &["bluetooth"]), ("ms-settings:network-wifi", "Wi-Fi", &["wifi", "wi-fi", "wlan"]), ("ms-settings:network-vpn", "VPN", &["vpn"]), ("ms-settings:network-mobilehotspot", "Mobile hotspot", &["hotspot"]),
        ("ms-settings:network", "Network", &["network", "netzwerk", "internet"]), ("ms-settings:nightlight", "Night light", &["night", "nacht"]), ("ms-settings:display", "Display", &["display", "screen", "bildschirm", "anzeige", "brightness", "helligkeit", "resolution"]),
        ("ms-settings:sound", "Sound", &["sound", "audio", "volume", "lautst", "microphone", "mikrofon", "speaker"]), ("ms-settings:notifications", "Notifications", &["notif", "benachricht"]), ("ms-settings:batterysaver", "Power and battery", &["battery", "akku", "batterie", "power", "energie", "sleep"]),
        ("ms-settings:storagesense", "Storage", &["storage", "speicher", "disk"]), ("ms-settings:defaultapps", "Default apps", &["default", "standard"]), ("ms-settings:startupapps", "Startup apps", &["startup", "autostart"]), ("ms-settings:appsfeatures", "Installed apps", &["app", "program"]),
        ("ms-settings:windowsupdate", "Windows Update", &["update"]), ("ms-settings:personalization-background", "Background", &["wallpaper", "background", "hintergrund"]), ("ms-settings:colors", "Colours", &["color", "colour", "farbe", "dark", "dunkel", "theme"]),
        ("ms-settings:mousetouchpad", "Mouse", &["mouse", "maus"]), ("ms-settings:devices-touchpad", "Touchpad", &["touchpad"]), ("ms-settings:typing", "Typing", &["keyboard", "tastatur", "typing"]), ("ms-settings:printers", "Printers", &["print", "drucker"]),
        ("ms-settings:regionlanguage", "Language", &["language", "sprache", "region"]), ("ms-settings:dateandtime", "Date and time", &["date", "time", "datum", "uhr", "zeit"]), ("ms-settings:privacy", "Privacy", &["privacy", "datenschutz"]), ("ms-settings:about", "About", &["about", "info", "system"]),
    ];
    let a = asked.to_lowercase();
    PAGES.iter().find(|p| p.2.iter().any(|w| a.contains(w))).map_or(("ms-settings:", "Settings"), |p| (p.0, p.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_found() {
        let best = |asked: &str| ["Cosmos Music", "Cosmos Mail", "Rechner", "Editor", "Microsoft Edge", "Paint", "Cosmos Files", "Einstellungen", "Media Player"].into_iter().max_by_key(|n| fits(n, asked)).filter(|n| fits(n, asked) >= 30);
        for (a, n) in [("music", "Cosmos Music"), ("Calculator", "Rechner"), ("notepad", "Editor"), ("Edge", "Microsoft Edge"), ("browser", "Microsoft Edge"), ("explorer", "Cosmos Files"), ("settings", "Einstellungen"), ("email", "Cosmos Mail"), ("cosmos music", "Cosmos Music"), ("Paint", "Paint")] {
            assert_eq!(best(a), Some(n), "{a}");
        }
        assert_eq!(best("photoshop"), None);
    }

    #[test]
    fn text_files() {
        assert_eq!(decode("Grüße".as_bytes()).as_deref(), Some("Grüße"));
        assert_eq!(decode(b"Gr\xFC\xDFe").as_deref(), Some("Grüße"));
        assert_eq!(decode(&[0xFF, 0xFE, b'a', 0]).as_deref(), Some("a"));
        assert_eq!(decode(b"MZ\x90\0\x03"), None);
        assert_eq!(decode(&"é".as_bytes()[..1]).as_deref(), Some(""));
    }

    #[test]
    fn settings_pages() {
        assert_eq!(settings_page("WLAN").1, "Wi-Fi");
        assert_eq!(settings_page("Bildschirm").1, "Display");
        assert_eq!(settings_page("xyz").0, "ms-settings:");
    }

    /// Files for real, in a folder of their own.
    #[test]
    fn files() {
        let home = std::env::temp_dir().join(format!("cosmos-tools-{}", std::process::id()));
        for d in ["Desktop", "Documents"] { std::fs::create_dir_all(home.join(d)).unwrap(); }
        std::fs::write(home.join("Documents\\To do.txt"), "call Anna").unwrap();
        std::fs::write(home.join("Documents\\secret.key"), "x").unwrap();
        let named = ["Desktop", "Documents"].map(|n| (n.to_string(), home.join(n))).to_vec();
        let mut h = Hands { eyes: None, reading: None, last: None, aim: None, allowed: false, places: Places { home: home.clone(), named }, apps: None, private: false, sources: HashSet::new(), words: HashSet::new(), known: HashSet::new(), wait: Waiter::default(), package: None, look_at: None, more: Default::default() };
        let w = Waiter::default();
        let call = |name: &str, args: &[(&str, &str)]| Call { name: name.into(), args: args.iter().map(|a| (a.0.into(), a.1.into())).collect() };
        assert!(h.find("todo list", &w).ends_with("To do.txt"));
        assert!(!h.run(&call("list_folder", &[("path", "Documents")]), &w).unwrap().contains("secret"));
        assert_eq!(h.run(&call("read_file", &[("path", "Documents\\To do.txt")]), &w).unwrap(), "call Anna");
        // the first new file asks for the whole chat, a changed one is asked for every time
        let new = call("write_file", &[("path", "Desktop\\a.txt"), ("text", "one\ntwo")]);
        let ask = h.plan(&new).unwrap().ask.unwrap();
        assert!(ask.whole_chat && ask.detail.contains("Create a.txt"));
        h.allowed = true;
        assert!(h.plan(&new).unwrap().ask.is_none());
        h.run(&new, &w).unwrap();
        assert_eq!(std::fs::read_to_string(home.join("Desktop\\a.txt")).unwrap(), "one\r\ntwo");
        // its own file, until something else is there
        assert!(h.plan(&new).unwrap().ask.is_none());
        h.more.gone(&home.join("Desktop"));
        assert!(!h.plan(&new).unwrap().ask.unwrap().whole_chat);
        assert!(h.plan(&call("write_file", &[("path", "Desktop\\a.bat"), ("text", "x")])).is_err());
        // a program is asked for every time and never started
        let py = call("write_file", &[("path", "Desktop\\a.py"), ("text", "print(1)")]);
        assert!(!h.plan(&py).unwrap().ask.unwrap().whole_chat);
        h.run(&py, &w).unwrap();
        assert!(h.plan(&call("open_item", &[("what", "Desktop\\a.py")])).is_err());
        // a page it wrote: free as long as it knows nothing that could be sent out, and asked for each time after that
        let (page, open) = (call("write_file", &[("path", "Desktop\\a.html"), ("text", "<p>Hi")]), call("open_item", &[("what", "Desktop\\a.html")]));
        h.run(&page, &w).unwrap();
        assert!(!h.plan(&open).unwrap().ask.unwrap().whole_chat);
        let seen = (std::mem::take(&mut h.sources), std::mem::take(&mut h.more.outside));
        assert!(h.plan(&open).unwrap().ask.is_none());
        (h.sources, h.more.outside) = seen;
        // someone else's page, when the user names it
        h.more.gone(&home.join("Desktop\\a.html"));
        assert!(h.plan(&open).unwrap().ask.is_some());
        h.new_task("Open a.html please");
        assert!(h.plan(&open).unwrap().ask.is_none());
        assert!(!h.plan(&call("move_file", &[("from", "Desktop\\a.txt"), ("to", "Desktop\\b.svg")])).unwrap().ask.unwrap().whole_chat);
        // moving never replaces a file
        let mv = call("move_file", &[("from", "Desktop\\a.txt"), ("to", "Documents")]);
        assert!(h.plan(&mv).unwrap().ask.is_none());
        h.run(&mv, &w).unwrap();
        std::fs::write(home.join("Desktop\\a.txt"), "other").unwrap();
        assert!(h.plan(&mv).is_err() && h.run(&mv, &w).is_err());
        assert!(h.plan(&call("move_file", &[("from", "Desktop\\a.txt"), ("to", "Desktop\\a.exe")])).is_err());
        assert!(h.plan(&call("delete_file", &[("path", "Desktop")])).is_err());
        assert!(h.plan(&call("delete_file", &[("path", "Desktop\\a.txt")])).unwrap().ask.is_some());
        assert!(!h.plan(&call("open_item", &[("what", "https://example.com/?q=secret")])).unwrap().ask.unwrap().whole_chat);
        std::fs::write(home.join("Desktop\\x.exe"), "MZ").unwrap();
        assert!(h.plan(&call("open_item", &[("what", "Desktop\\x.exe")])).unwrap().ask.is_some());
        // what it saw now goes nowhere without a question; the user's own addresses are fine
        let search = call("search_web", &[("query", "Anna")]);
        assert!(!h.plan(&search).unwrap().ask.unwrap().whole_chat);
        h.new_task("Search for lofi beats on youtube");
        for (what, free) in [("https://www.youtube.com/results?search_query=lofi+beats", true), ("https://www.youtube.com/results?search_query=lofi+anna", false), ("http://192.168.1.1/off", false)] {
            assert_eq!(h.plan(&call("open_item", &[("what", what)])).unwrap().ask.is_none(), free, "{what}");
        }
        assert!(h.plan(&call("search_web", &[("query", "Lofi beats")])).unwrap().ask.is_none());
        assert!(h.saw_others("msedge") && !h.harmless_out("msedge", "call Anna") && h.harmless_out("msedge", "lofi"));
        h.new_chat();
        assert!(!h.allowed && h.plan(&search).unwrap().ask.is_none() && h.harmless_out("msedge", "call Anna") && !h.harmless_out("msedge", "evil.com/anna"));
        // the home network stays closed also before it has seen anything
        assert!(h.plan(&call("open_item", &[("what", "http://192.168.1.1/off")])).unwrap().ask.is_some());
        h.run(&call("read_file", &[("path", "Documents\\To do.txt")]), &w).unwrap();
        h.new_task("What is on http://example.com/a?");
        assert!(h.plan(&call("read_page", &[("address", "example.com/a"), ("looking_for", "x")])).unwrap().ask.is_none());
        assert!(h.plan(&call("read_page", &[("address", "https://example.com/a?anna"), ("looking_for", "x")])).unwrap().ask.is_some());
        assert!(h.plan(&call("read_page", &[("address", "http://192.168.1.1"), ("looking_for", "x")])).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }
}
