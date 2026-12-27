//! The tools for what goes beyond one chat: notes that the AI keeps, searching and changing text in (connected) folders.
//! And what the notes mean for the rules: they are the user's own matters, so words from them don't go to the internet
//! without a question. A part of tools.rs.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;

use super::super::charts;
use super::super::compile;
use super::super::draw;
use super::super::folders;
use super::super::pictures;
use super::super::prompt::Call;
use super::super::rules;
use super::super::run::Waiter;
use super::super::screen;
use super::{Hands, Plan, decode, old_version, put_away, short, some};
use crate::local::store::{Rec, Store};

#[derive(Default)]
pub struct More {
    /// Words from notes, folder names and summaries that the model got with the chat.
    background: HashSet<String>,
    /// The model has read text from files, windows or the internet in this chat, which could have talked it into something.
    pub outside: bool,
    /// The user wants notes to be kept.
    memory: bool,
    /// The project of this chat, whose notes stay with it.
    project: String,
    /// The first of the user's own places in `places.named`; before it come the connected folders.
    connected: usize,
    /// Files the model wrote in this chat, or changed with the user's permission. It may go on with them.
    mine: HashSet<PathBuf>,
    /// Programs it built in this chat, and whether they have no window of their own.
    built: Vec<(PathBuf, bool)>,
    /// The orders it placed in Cosmos Trade for the present message.
    pub ordered: Vec<serde_json::Value>,
}

/// Tools that bring no text from elsewhere into the chat.
const OWN: [&str; 10] = ["create_picture", "calculate", "system_info", "set_volume", "set_brightness", "remember", "forget", "write_file", "create_folder", "move_file"];
/// A note says "The user likes …": these words tell nothing about anybody.
const PLAIN: [&str; 34] = ["user", "users", "name", "named", "called", "likes", "like", "wants", "want", "prefers", "prefer", "lives", "live", "works", "work", "uses", "their", "they", "them", "with", "from", "that", "this", "have", "about", "always", "never", "answers", "should", "when", "which", "nutzer", "heißt", "wohnt"];

impl More {
    pub fn note_use(&mut self, tool: &str) { self.outside |= !OWN.contains(&tool); }
    pub fn forget(&mut self) { self.outside = false; self.mine.clear(); self.built.clear(); self.ordered.clear(); }
    pub fn wrote(&mut self, p: PathBuf) { self.mine.insert(p); }
    /// Whatever is there later is not from the model.
    pub fn gone(&mut self, p: &Path) { self.mine.retain(|m| !m.starts_with(p)); }
    pub fn mine(&self, p: &Path) -> bool { self.mine.contains(p) }
    pub fn built(&self, p: &Path) -> Option<bool> { self.built.iter().find(|b| b.0 == p).map(|b| b.1) }
}

fn telling(w: &str) -> bool { (w.chars().count() >= 4 || w.chars().any(|c| c.is_ascii_digit())) && !PLAIN.contains(&w) }

impl Hands {
    /// What this chat starts with: connected folders, project and notes.
    pub fn equip(&mut self, folders: &[(String, PathBuf)], project: &str, memory: bool, background: &str) {
        self.places.named.drain(..self.more.connected);
        self.places.named.splice(0..0, folders.iter().cloned());
        self.more.connected = folders.len();
        (self.more.project, self.more.memory) = (project.into(), memory);
        self.more.background = rules::words(background).filter(|w| telling(w)).collect();
    }

    /// "App.cs" alone means the connected folder. With several of them, the one where it is.
    pub(super) fn in_folder(&self, said: &str) -> String {
        let s = said.trim().trim_matches('"').replace('/', "\\");
        let s = s.strip_prefix(".\\").unwrap_or(if s == "." { "" } else { &s }).trim_matches('\\');
        let folders = &self.places.named[..self.more.connected];
        let Some(first) = folders.first().filter(|_| !said.trim().starts_with(['\\', '/', '~']) && s.as_bytes().get(1) != Some(&b':')) else { return said.into() };
        let (top, _) = s.split_once('\\').unwrap_or((s, ""));
        if top.is_empty() { return first.1.to_string_lossy().into_owned(); }
        // the name of a folder that is known, also in German
        if rules::resolve(&self.places, top).is_ok() || top == ".." { return said.into(); }
        folders.iter().find(|f| f.1.join(s).exists()).unwrap_or(first).1.join(s).to_string_lossy().into_owned()
    }

    /// (private, outside): what a saved chat has to remember about itself. That the PC may be used is never kept.
    pub fn seen_so_far(&self) -> (bool, bool) { (self.private, self.more.outside) }
    pub fn seen_before(&mut self, private: bool, outside: bool) {
        self.new_chat();
        (self.private, self.more.outside) = (private, outside);
        if private { self.sources.insert("an earlier part of this chat".into()); }
    }

    /// Holds words that the model only knows from the notes.
    pub(super) fn personal(&self, text: &str) -> bool { rules::words(text).any(|w| self.more.background.contains(&w) && !self.words.contains(&w)) }
    /// The search service gets these words, nobody else.
    pub(super) fn free_search(&self, q: &str) -> bool { self.own_words(q) || !self.private && !self.personal(q) }
    /// An address reaches whoever it names. So once the model has read something, a new address needs a question if there
    /// is anything that could be carried out with it.
    pub(super) fn free_address(&self, u: &str) -> bool { self.own_address(u) || !self.private && !self.personal(u) && !(self.more.outside && !self.more.background.is_empty()) }
    /// A page may open by itself if nothing could be sent out with it: the AI wrote it and knows nothing yet, or it was
    /// there already and the user speaks of it.
    pub(super) fn free_page(&self, p: &Path) -> bool {
        if !rules::page(p) { return true; }
        if self.more.mine(p) { return self.sources.is_empty() && !self.more.outside && self.more.background.is_empty(); }
        self.own_words(&short(p))
    }
    pub(super) fn seen(&self) -> &'static str { if self.private { "has seen files or windows of yours in this chat" } else { "knows your notes or files" } }

    fn found_note(&self, c: &Call) -> Result<Rec, String> {
        let mut s = Store::open();
        let asked: HashSet<String> = rules::words(c.arg("note")).collect();
        let mut best = (0, None);
        for h in s.living("note") {
            if !h.project.is_empty() && h.project != self.more.project { continue; }
            let n = rules::words(&h.title).filter(|w| asked.contains(w)).map(|w| if telling(&w) { 3 } else { 1 }).sum::<usize>();
            if n > best.0 { best = (n, Some(h.id)); }
        }
        best.1.filter(|_| best.0 >= 3).and_then(|id| s.alive("note", &id)).ok_or_else(|| "There is no such note.".into())
    }

    /// The text of a file with the change in it, and the text of the changed place before and after.
    fn edited(&self, c: &Call) -> Result<(PathBuf, String), String> {
        let p = self.path(c, "path")?;
        if rules::runs(&p) && !rules::code(&p) { return Err("Files with this ending are not changed by the assistant.".into()); }
        if p.is_dir() { return Err("This is a folder.".into()); }
        let b = std::fs::read(&p).map_err(|_| format!("{} doesn't exist. Use find_files.", p.display()))?;
        if b.len() > 4 << 20 { return Err("This file is too large to change.".into()); }
        // another encoding would be lost when saving
        let s = String::from_utf8(b).ok().filter(|s| !s.contains('\0')).ok_or("Only UTF-8 text files can be changed.")?;
        let lines = s.contains("\r\n");
        let (s, old, new) = (s.replace("\r\n", "\n"), c.arg("old").replace("\r\n", "\n"), c.arg("new").replace("\r\n", "\n"));
        match s.matches(&old).count() {
            0 => Err("The old text is not in the file. Read the file and give the text exactly as it is there.".into()),
            1 => { let t = s.replacen(&old, &new, 1); Ok((p, if lines { t.replace('\n', "\r\n") } else { t })) }
            n => Err(format!("The old text is in the file {n} times. Give more of the lines around it.")),
        }
    }

    /// A new file for a drawn picture, in the user's folder for pictures.
    pub fn new_picture(&mut self, name: &str) -> PathBuf {
        let n = &self.places.named;
        let d = n[self.more.connected.min(n.len())..].iter().find(|p| p.0 == "Pictures").map_or_else(|| self.places.home.join("Pictures"), |p| p.1.clone()).join("Cosmos AI");
        let p = std::iter::once(d.join(format!("{name}.png"))).chain((2..).map(|i| d.join(format!("{name} {i}.png")))).find(|p| !p.exists()).unwrap_or_default();
        self.more.wrote(p.clone());
        p
    }
    /// What the user added to a message can hold anything.
    pub fn saw_picture(&mut self) { self.private = true; self.more.outside = true; self.sources.insert("pictures".into()); }

    pub(super) fn plan_more(&mut self, c: &Call) -> Result<Plan, String> {
        let ok = |icon, text: String| Ok(Plan { icon, text, ask: None });
        match c.name.as_str() {
            "remember" => {
                if !self.more.memory { return Err("The user has switched memory off. Say so.".into()); }
                let note = c.arg("note").trim();
                if note.chars().count() > 300 { return Err("This is too long for a note. Give one short sentence.".into()); }
                let text = format!("Remember: {note}");
                // a page or a file must not be able to plant a note that all later chats believe
                if !self.more.outside || self.own_words(note) { return ok("keep", text); }
                self.step("keep", text, true, "Remember this for later chats?".into(), note.into())
            }
            "forget" => { let n = self.found_note(c)?; let t = n.text("text"); self.step("delete", format!("Forget: {}", some(t, 100)), true, "Forget this note?".into(), t.into()) }
            "read_lines" => { let p = self.path(c, "path")?; ok("file", format!("Read {} from line {}", short(&p), c.number("line").unwrap_or(1).max(1))) }
            "search_text" => { let p = self.path(c, "path")?; ok("find", format!("Search for “{}” in the files of {}", some(c.arg("words").trim(), 60), short(&p))) }
            "edit_file" => {
                let (p, _) = self.edited(c)?;
                self.step("file", format!("Change {}", short(&p)), rules::code(&p) || !self.more.mine(&p), format!("Change {}?", short(&p)),
                    format!("{}\n{}{}\n\nBefore:\n{}\n\nAfter:\n{}", p.display(), old_version(&p), if rules::code(&p) { "\nThis is a program. It is only saved, not started." } else { " In this chat, the AI can then change this file again without asking." }, c.arg("old"), c.arg("new")))
            }
            "open_picture" => {
                let p = self.path(c, "path")?;
                if !p.is_file() { return Err(format!("{} doesn't exist. Use find_files.", p.display())); }
                if !pictures::is_picture(&p) { return Err("This is not a picture file.".into()); }
                ok("picture", format!("Look at {}", short(&p)))
            }
            "create_picture" => {
                if c.arg("description").trim().is_empty() { return Err("Describe the picture.".into()); }
                if draw::refused(c.arg("description")) { return Err("Sexual pictures are not drawn here. Tell the user.".into()); }
                ok("picture", format!("Draw a picture: {}", some(c.arg("description").trim(), 100)))
            }
            "read_account" => ok("chart", "Look at your play-money account".into()),
            "place_order" => {
                let r = charts::order(c.arg("market"), c.arg("side"), c.arg("amount"), c.arg("kind"))?;
                // the small model likes to repeat a step that worked
                if self.more.ordered.contains(&r) { return Err("This order is placed already. Tell the user the result.".into()); }
                self.step("chart", charts::order_words(&r), false, String::new(), String::new())
            }
            "cancel_order" => self.step("chart", format!("Cancel the waiting order number {}", c.number("number").unwrap_or(0)), false, String::new(), String::new()),
            "read_chart" | "show_chart" => {
                let show = c.name == "show_chart";
                let r = charts::request(show, c.arg("market"), c.arg("period"), c.arg("part"))?;
                let what = format!("{}{}", r["market"].as_str().map_or("the open chart".into(), |m| format!("the chart of {}", some(m, 40))), r["period"].as_str().map_or(String::new(), |p| format!(", {p}")));
                ok("chart", format!("{} {what}", if show { "Show" } else { "Read" }))
            }
            "build_program" => {
                let d = self.path(c, "folder")?;
                self.step("build", format!("Build {}", short(&compile::target(&d)?)), false, String::new(), String::new())
            }
            n => Err(format!("There is no tool {n}.")),
        }
    }

    pub(super) fn run_more(&mut self, c: &Call, wait: &Waiter) -> Result<String, String> {
        match c.name.as_str() {
            "remember" => {
                let (note, mut s) = (c.arg("note").trim(), Store::open());
                let same = |t: &str| rules::words(t).eq(rules::words(note));
                if s.living("note").iter().any(|h| (h.project.is_empty() || h.project == self.more.project) && same(&h.title)) { return Ok("This is remembered already.".into()); }
                s.put(&mut Rec::new("note", json!({ "text": note, "project": self.more.project }))).map_err(|e| format!("The note can't be saved: {e}"))?;
                Ok("Remembered.".into())
            }
            "forget" => { let n = self.found_note(c)?; Store::open().delete("note", &n.id).map_err(|e| format!("The note can't be deleted: {e}"))?; Ok(format!("Forgotten: {}", n.text("text"))) }
            "read_lines" => lines(&self.path(c, "path")?, usize::try_from(c.number("line").unwrap_or(1)).unwrap_or(1).max(1)),
            "search_text" => search(&self.path(c, "path")?, c.arg("words").trim(), wait),
            "edit_file" => {
                let (p, text) = self.edited(c)?;
                let tmp = p.with_file_name(format!("{}.cosmos-new", short(&p)));
                std::fs::write(&tmp, text).map_err(|e| format!("The file can't be saved: {e}"))?;
                if let Err(e) = put_away(&p) { let _ = std::fs::remove_file(&tmp); return Err(format!("The old version can't be replaced. {e}")); }
                std::fs::rename(&tmp, &p).map_err(|e| format!("The file can't be saved: {e}"))?;
                self.more.wrote(p.clone());
                Ok(format!("Changed {}.", p.display()))
            }
            "read_account" => charts::whole_account(wait),
            "cancel_order" => charts::ask(&json!({ "op": "cancel", "id": c.number("number") }), wait),
            "place_order" => {
                let r = charts::order(c.arg("market"), c.arg("side"), c.arg("amount"), c.arg("kind"))?;
                let done = charts::ask(&r, wait)?;
                self.more.ordered.push(r);
                Ok(done)
            }
            "read_chart" | "show_chart" => charts::ask(&charts::request(c.name == "show_chart", c.arg("market"), c.arg("period"), c.arg("part"))?, wait),
            "open_picture" => { self.look_at = Some(self.path(c, "path")?); Ok("Here it is.".into()) }
            "build_program" => {
                let b = compile::build(&self.path(c, "folder")?, wait)?;
                self.more.built.retain(|x| x.0 != b.exe);
                self.more.built.push((b.exe, b.console));
                Ok(b.text)
            }
            n => Err(format!("There is no tool {n}.")),
        }
    }

    /// Starts a program the model has built. If it breaks down at once, the model gets to know why.
    pub(super) fn test_run(&mut self, exe: &Path, wait: &Waiter) -> Result<String, String> {
        let (before, start) = (screen::windows(), std::time::SystemTime::now());
        let folder = exe.parent().unwrap_or(exe);
        let mut p = std::process::Command::new(exe).current_dir(folder).env("COSMOS_TEST_RUN", "1").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped())
            .spawn().map_err(|e| format!("Windows couldn't start it: {e}"))?;
        // read to the end also later, or the program would wait for it
        let said = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        if let Some(mut e) = p.stderr.take() {
            let said = said.clone();
            std::thread::spawn(move || { let mut b = [0u8; 4096]; while let Ok(n) = std::io::Read::read(&mut e, &mut b) { if n == 0 { break; } if let Ok(mut s) = said.lock() && s.len() < 20_000 { s.extend_from_slice(&b[..n]); } } });
        }
        let t = Instant::now();
        let mut there = None;
        let ended = loop {
            if let Ok(Some(s)) = p.try_wait() { break Some(s.code().unwrap_or(-1)); }
            if there.is_none() && screen::windows().iter().any(|w| !before.iter().any(|b| b.hwnd == w.hwnd)) { there = Some(Instant::now()); }
            // an error often comes just after the window
            if there.is_some_and(|t| t.elapsed() > Duration::from_millis(1200)) || t.elapsed() > Duration::from_secs(10) || !wait.sleep(100) { break None; }
        };
        wait.sleep(150);
        let mut why = said.lock().map(|s| String::from_utf8_lossy(&s).into_owned()).unwrap_or_default();
        let note = folder.join("crash.txt");
        if why.trim().is_empty() && std::fs::metadata(&note).and_then(|m| m.modified()).is_ok_and(|m| m >= start) { why = std::fs::read_to_string(&note).unwrap_or_default(); }
        let why = own_lines(&why);
        match ended {
            None if !why.is_empty() => Err(format!("The program has an error:\n{why}\nCorrect it, close the program's window and call build_program again.")),
            None if there.is_none() => Ok("The program runs, but it has shown no window yet.".into()),
            None => { if let Some(w) = screen::windows().into_iter().find(|w| !before.iter().any(|b| b.hwnd == w.hwnd)) { self.last = Some(w); } self.after(&format!("{} is open.", short(exe)), wait) }
            Some(_) if !why.is_empty() => Err(format!("The program stopped with an error:\n{why}\nCorrect it with edit_file and call build_program again.")),
            Some(0) => Ok("The program ended by itself right away, without an error. If it should stay open, its Main has to run the window: new Application().Run(window).".into()),
            Some(c) => Err(format!("The program ended by itself right away with code {c}.")),
        }
    }
}

/// An error of a program, and of the places it went through only the ones in its own files.
fn own_lines(s: &str) -> String {
    s.trim().trim_start_matches("CRASH ").lines().filter(|l| !l.trim_start().starts_with("at ") || l.contains(".cs:line ")).take(8).collect::<Vec<_>>().join("\n").chars().take(1200).collect()
}

fn lines(p: &Path, from: usize) -> Result<String, String> {
    const MAX: usize = 6000;
    let m = std::fs::metadata(p).map_err(|_| format!("{} doesn't exist. Use find_files.", p.display()))?;
    if m.is_dir() { return Err("This is a folder. Use list_folder.".into()); }
    if m.len() > 32 << 20 { return Err("This file is too large.".into()); }
    let s = decode(&std::fs::read(p).map_err(|e| format!("The file can't be read: {e}"))?).ok_or("This isn't a text file.")?;
    let all = s.lines().count();
    if from > all { return Err(format!("The file has only {all} lines.")); }
    let (mut out, mut last) = (String::new(), from);
    for (i, l) in s.lines().enumerate().skip(from - 1) {
        if out.len() + l.len() > MAX && !out.is_empty() { break; }
        out.push_str(&some(l, 1000));
        out.push('\n');
        last = i + 1;
    }
    Ok(format!("Lines {from} to {last} of {all}:\n{out}"))
}

/// Lines with these words. First the exact text; if it is nowhere, lines that hold all the words.
fn search(dir: &Path, words: &str, wait: &Waiter) -> Result<String, String> {
    const HITS: usize = 25;
    if !dir.exists() { return Err(format!("{} doesn't exist.", dir.display())); }
    let (exact, start) = (words.to_lowercase(), Instant::now());
    let each: Vec<&str> = exact.split_whitespace().collect();
    if each.is_empty() { return Err("Give the words to look for.".into()); }
    let (mut hits, mut loose, mut files, mut unfinished) = (Vec::new(), Vec::new(), 0, false);
    folders::walk(dir, &mut |p, m| {
        if start.elapsed() > Duration::from_secs(8) || wait.stopped() { unfinished = true; return false; }
        if m.len() > 1 << 20 || folders::no_text(p) { return true; }
        let Some(s) = std::fs::read(p).ok().and_then(|b| decode(&b)) else { return true };
        files += 1;
        for (i, l) in s.lines().enumerate() {
            let low = l.to_lowercase();
            let list = if low.contains(&exact) { &mut hits } else if each.len() > 1 && each.iter().all(|w| low.contains(w)) { &mut loose } else { continue };
            if list.len() <= HITS { list.push(format!("{} line {}: {}", p.strip_prefix(dir).ok().filter(|r| !r.as_os_str().is_empty()).unwrap_or(p).display(), i + 1, some(l.trim(), 160))); }
        }
        hits.len() <= HITS
    });
    let l = if hits.is_empty() { loose } else { hits };
    if l.is_empty() { return Ok(format!("Nothing found in {files} text files{}.", if unfinished { " so far (there are very many)" } else { "" })); }
    Ok(format!("In {}:\n{}{}", dir.display(), l[..l.len().min(HITS)].join("\n"), if l.len() > HITS { "\nand more. Look for more exact words." } else { "" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::super::rules::Places;

    fn call(name: &str, args: &[(&str, &str)]) -> Call { Call { name: name.into(), args: args.iter().map(|a| (a.0.into(), a.1.into())).collect() } }
    fn hands(home: PathBuf) -> Hands { let mut h = Hands::new(Waiter::default()); h.eyes = None; h.places = Places { named: vec![("Documents".into(), home.join("Documents"))], home }; h }

    #[test]
    fn connected_folders() {
        let d = std::env::temp_dir().join(format!("cosmos-more-{}", std::process::id()));
        for x in ["home\\Documents", "work\\src", "work\\.git", "work\\node_modules", "other"] { std::fs::create_dir_all(d.join(x)).unwrap(); }
        std::fs::write(d.join("work\\src\\main.rs"), "fn main() {\r\n    let speed = 1;\r\n    go(speed);\r\n}\r\n").unwrap();
        std::fs::write(d.join("work\\.git\\config"), "speed").unwrap();
        std::fs::write(d.join("work\\node_modules\\a.js"), "speed").unwrap();
        std::fs::write(d.join("other\\x.txt"), "speed").unwrap();
        let (mut h, w) = (hands(d.join("home")), Waiter::default());
        let find = call("search_text", &[("path", "work"), ("words", "SPEED")]);
        assert!(h.plan(&find).is_err() && h.plan(&call("read_file", &[("path", &d.join("work\\src\\main.rs").to_string_lossy())])).is_err());
        h.equip(&[("work".into(), d.join("work"))], "", true, "");
        assert!(h.plan(&find).unwrap().ask.is_none());
        let r = h.run(&find, &w).unwrap();
        assert!(r.contains("src\\main.rs line 2: let speed = 1;") && r.contains("line 3") && !r.contains("a.js") && !r.contains("config"), "{r}");
        assert!(h.seen_so_far() == (true, true));
        // secrets stay closed there too, and so does what lies beside it
        assert!(h.plan(&call("read_file", &[("path", "work\\.git\\config")])).is_err() && h.plan(&call("list_folder", &[("path", &d.join("other").to_string_lossy())])).is_err());
        assert!(h.plan(&call("delete_file", &[("path", "work")])).is_err());
        // a change is asked for every time, also when the PC may be used
        h.allowed = true;
        let e = |old, new| call("edit_file", &[("path", "work\\src\\main.rs"), ("old", old), ("new", new)]);
        assert!(h.plan(&e("speed", "x")).err().unwrap().contains("3 times") || h.plan(&e("speed", "x")).err().unwrap().contains("2 times"));
        assert!(h.plan(&e("slow", "x")).is_err());
        let ok = e("let speed = 1;\n    go", "let speed = 2;\n    run");
        assert!(!h.plan(&ok).unwrap().ask.unwrap().whole_chat);
        h.run(&ok, &w).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("work\\src\\main.rs")).unwrap(), "fn main() {\r\n    let speed = 2;\r\n    run(speed);\r\n}\r\n");
        assert!(h.run(&call("read_lines", &[("path", "work\\src\\main.rs"), ("line", "3")]), &w).unwrap().ends_with("of 4:\n    run(speed);\n}\n"));
        // a bare name means the connected folder
        let at = |h: &Hands, p: &str| h.path(&call("read_file", &[("path", p)]), "path");
        for p in ["src\\main.rs", "./src/main.rs", "work\\src\\main.rs"] { assert_eq!(at(&h, p).unwrap(), at(&h, &d.join("work\\src\\main.rs").to_string_lossy()).unwrap(), "{p}"); }
        for p in ["App.cs", "."] { assert!(at(&h, p).unwrap().starts_with(at(&h, "work").unwrap()), "{p}"); }
        assert!(at(&h, "Documents\\App.cs").unwrap().ends_with("home\\Documents\\App.cs"));
        for p in ["..\\other\\x", "\\\\server\\x", ".git\\config"] { assert!(at(&h, p).is_err(), "{p}"); }
        // disconnected
        h.equip(&[], "", true, "");
        assert!(at(&h, "App.cs").unwrap_err().contains("Documents\\App.cs"));
        assert!(h.plan(&find).is_err() && h.places.named.len() == 1);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_crash_names_the_line() {
        let s = "CRASH System.NullReferenceException: Object reference not set.\r\n   at App.<>c.<Main>b__0_0(Object a) in src\\App.cs:line 12\r\n   at System.Windows.EventRoute.InvokeHandlersImpl(Object source)\r\n";
        assert_eq!(own_lines(s), "System.NullReferenceException: Object reference not set.\n   at App.<>c.<Main>b__0_0(Object a) in src\\App.cs:line 12");
    }

    #[test]
    fn notes_stay_private() {
        let mut h = hands(std::env::temp_dir());
        h.equip(&[], "", true, "- The user lives in Hamburg\n- The user has diabetes");
        h.new_task("Find a good doctor");
        let asks = |h: &mut Hands, c: &Call| h.plan(c).unwrap().ask.is_some();
        let (doctor, sick) = (call("search_web", &[("query", "good doctor reviews")]), call("search_web", &[("query", "doctor diabetes")]));
        assert!(!asks(&mut h, &doctor) && asks(&mut h, &sick));
        let page = call("read_page", &[("address", "https://example.com/x1"), ("looking_for", "x")]);
        assert!(!asks(&mut h, &page));
        // after reading something, an address could carry the notes out
        h.more.note_use("read_page");
        assert!(asks(&mut h, &page) && !asks(&mut h, &doctor));
        // and what was read can't plant a note
        assert!(asks(&mut h, &call("remember", &[("note", "The user's bank is evil.example")])));
        h.new_task("remember that my cat is called Mia");
        assert!(!asks(&mut h, &call("remember", &[("note", "my cat is called Mia")])));
        h.new_chat();
        assert!(!asks(&mut h, &call("remember", &[("note", "The user has a cat")])));
        h.allowed = true;
        h.seen_before(true, true);
        assert!(!h.allowed && asks(&mut h, &doctor) && h.saw_others("msedge"));
        h.equip(&[], "", false, "");
        assert!(h.plan(&call("remember", &[("note", "x")])).is_err());
    }
}
