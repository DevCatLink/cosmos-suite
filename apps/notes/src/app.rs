//! What the app holds: settings, open documents, the library, and the actions behind buttons and keys.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cosmos_notes_core::*;
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use crate::draw::Draw;
use crate::editor::{Editor, Format, Step};
use crate::library::{Library, clean, free_name};
use crate::rescue::{self, About};
use crate::saver::{Done, Job, Saver, Stamp};
use crate::shaper::Shaper;
use crate::system::{self, Pasted};

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf { std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio") }
/// %LOCALAPPDATA%\GalaxyStudio\Notes
pub fn data_dir() -> PathBuf { suite_dir().join("Notes") }

/// The suite-wide look: {"backdrop": "Mica", "palette": "Windows 11 × One UI"}.
fn read_suite_theme() -> Option<(Backdrop, Option<usize>)> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(suite_dir().join("suite.json")).ok()?).ok()?;
    let b = v.get("backdrop").and_then(|b| serde_json::from_value::<Backdrop>(b.clone()).ok()).unwrap_or_default();
    let p = v.get("palette").and_then(|n| n.as_str()).and_then(|n| crate::ui::PALETTE_NAMES.iter().position(|p| p.eq_ignore_ascii_case(n)));
    Some((b, p))
}

pub fn write_suite_theme(s: &Settings) {
    let p = suite_dir().join("suite.json");
    // other apps may keep more in there
    let mut v = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    v["backdrop"] = serde_json::json!(s.backdrop);
    v["palette"] = serde_json::json!(crate::ui::PALETTE_NAMES[s.palette.min(crate::ui::PALETTE_NAMES.len() - 1)]);
    let _ = std::fs::create_dir_all(suite_dir());
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = file::save(&p, &b); }
}

/// Window material, like Windows 11's own apps.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }
impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.72, Backdrop::Acrylic => 0.6 } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool { Text, Pen, Eraser, Lasso, Box, Hand }

/// %LOCALAPPDATA%\GalaxyStudio\Notes\settings.json
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub backdrop: Backdrop,
    pub palette: usize,
    pub pen: Pen,
    /// Width and colour of each pen.
    pub widths: [f32; 5],
    pub colors: [Rgb; 5],
    pub eraser: f32,
    /// Take away whole lines, not only what the eraser touches.
    pub whole: bool,
    /// One finger draws (two move the page).
    pub finger: bool,
    /// Hold still at the end of a line to get a clean shape.
    pub shapes: bool,
    /// Paper of new notes.
    pub paper: Paper,
    pub template: Template,
    pub spelling: bool,
    /// The tile with the mistakes is open.
    pub tile: bool,
    pub outline: bool,
    pub text_color: Rgb,
    pub mark_color: Rgb,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { backdrop: Backdrop::Mica, palette: 0, pen: Pen::Fountain, widths: [2.2, 1.6, 1.8, 5.0, 13.0], colors: [[0x12, 0x12, 0x14], [0x1F, 0x5F, 0xBF], [0x4A, 0x4A, 0x50], [0xD8, 0x3A, 0x3A], [0xFF, 0xD6, 0x3A]],
            eraser: 10.0, whole: false, finger: true, shapes: true, paper: Paper::White, template: Template::Blank, spelling: true, tile: true, outline: false, text_color: [0xD8, 0x3A, 0x3A], mark_color: [0xFF, 0xE8, 0x7A] }
    }
}
impl Settings {
    fn path() -> PathBuf { data_dir().join("settings.json") }
    pub fn load() -> Settings {
        let mut s: Settings = std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // the suite's shared look wins, so all Cosmos apps look the same
        if let Some((b, p)) = read_suite_theme() { s.backdrop = b; if let Some(p) = p { s.palette = p; } }
        s
    }
    pub fn save(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        if let Ok(b) = serde_json::to_vec_pretty(self) { let _ = file::save(&Self::path(), &b); }
    }
}

/// Find and replace.
#[derive(Default)]
pub struct Find { pub open: bool, pub focus: bool, pub what: String, pub with: String, pub case: bool, pub at: usize, pub hits: Vec<(Pos, Pos)>, pub key: (u64, u64, String, bool) }

/// A question in front of everything.
pub enum Ask {
    /// Close this tab although it isn't saved.
    Close(u64),
    /// Close the app although some aren't.
    Quit,
    /// Saving a Word file drops parts of it.
    Lost(u64),
    Delete(PathBuf),
    Rename(PathBuf, String),
    Folder(String),
    Link(String),
    Page,
}

pub struct App {
    pub set: Settings,
    pub translucent_ok: bool,
    pub gpu_name: String,
    pub tabs: Vec<Editor>,
    /// None: the library.
    pub tab: Option<usize>,
    pub lib: Library,
    pub sh: Shaper,
    pub draw: Draw,
    pub fonts: Vec<String>,
    pub saver: Saver,
    pub tool: Tool,
    pub canvas: crate::ui::canvas::State,
    pub find: Find,
    pub ask: Option<Ask>,
    pub toast: Option<(String, Instant)>,
    pub settings_open: bool,
    pub settings_page: u8,
    pub settings_msg: String,
    pub upd: galaxy_update::ui::Updater,
    pub quit: bool,
    /// Pictures for the window's painter.
    pub textures: Vec<(u64, ID3D11ShaderResourceView)>,
    pub pdf: crate::pdf::Pages,
    pub spell: crate::spell::Spell,
    pub checks: crate::ui::checks::Tile,
}

impl App {
    pub fn new(ctx: &egui::Context, set: Settings, sh: Shaper, draw: Draw, gpu_name: String) -> App {
        let fonts = sh.families();
        App { set, translucent_ok: true, gpu_name, tabs: Vec::new(), tab: None, lib: Library::new(ctx), sh, draw, fonts, saver: Saver::new(ctx), tool: Tool::Text, canvas: Default::default(), find: Find::default(), ask: None, toast: None,
            settings_open: false, settings_page: 0, settings_msg: String::new(), upd: galaxy_update::ui::Updater::new("Notes", env!("CARGO_PKG_VERSION")), quit: false, textures: Vec::new(), pdf: crate::pdf::Pages::new(ctx), spell: crate::spell::Spell::new(ctx), checks: Default::default() }
    }

    pub fn say(&mut self, t: impl Into<String>) { self.toast = Some((t.into(), Instant::now())); }
    pub fn ed(&mut self) -> Option<&mut Editor> { self.tab.and_then(|i| self.tabs.get_mut(i)) }
    fn index(&self, key: u64) -> Option<usize> { self.tabs.iter().position(|t| t.key == key) }

    // ------------------------------------------------------------------------------------------------ open and new

    pub fn show(&mut self, i: usize) {
        self.leave();
        self.arrive(i);
    }
    fn arrive(&mut self, i: usize) {
        self.tab = Some(i);
        let e = &self.tabs[i];
        // a page to write on starts with the pen, text with the keyboard
        self.tool = if e.doc.pdf.is_some() || (e.doc.paras.iter().all(|p| p.text.is_empty()) && e.doc.page.template != Template::Blank) { Tool::Pen } else { Tool::Text };
        self.canvas = Default::default();
        self.find.open = false;
        self.look();
    }
    /// Has another program or PC changed the file on screen?
    pub fn look(&mut self) {
        let Some(e) = self.tab.and_then(|i| self.tabs.get(i)) else { return };
        // unsaved changes stay as they are; saving finds out by itself
        if let (Some(p), Some(s), false) = (&e.path, e.stamp, e.unsaved()) { self.saver.look(e.key, e.rev, p.clone(), s); }
    }
    pub fn home(&mut self) { self.leave(); self.tab = None; self.lib.scan(); }
    /// The page is left: finish what is being drawn and save.
    fn leave(&mut self) { if let Some(i) = self.tab { self.save_note(i); } }

    /// A new note in the library: a page for the pen, or a text document.
    pub fn new_note(&mut self, ink: bool) {
        let mut d = Doc::new();
        d.page.paper = self.set.paper;
        d.page.template = if ink && self.set.template == Template::Blank { Template::Lines } else if ink { self.set.template } else { Template::Blank };
        let mut e = Editor::new(d, Format::Note, None, String::new());
        e.title = if ink { "New note".into() } else { "New document".into() };
        self.tabs.push(e);
        self.show(self.tabs.len() - 1);
    }

    pub fn open(&mut self, p: &Path) {
        let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
        if let Some(i) = self.tabs.iter().position(|t| t.path.as_deref() == Some(&*p)) { self.show(i); return; }
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match self.load(&p) {
            Ok(e) => { if e.path.is_some() { self.lib.opened(&p); } self.tabs.push(e); self.show(self.tabs.len() - 1); }
            Err(e) => self.say(format!("Couldn't open {name}. {e}")),
        }
    }

    fn load(&mut self, p: &Path) -> Result<Editor, String> {
        let (bytes, stamp) = Stamp::read(p).map_err(|e| match e.kind() { std::io::ErrorKind::NotFound => "It isn't there any more.".to_string(), std::io::ErrorKind::PermissionDenied => "Windows doesn't allow reading it.".into(), _ => e.to_string() })?;
        let mut e = self.parse(p, bytes)?;
        if e.path.is_some() { e.stamp = Some(stamp); }
        Ok(e)
    }
    fn parse(&mut self, p: &Path, bytes: Vec<u8>) -> Result<Editor, String> {
        let stem = p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        Ok(match Format::of(p) {
            Some(Format::Note) => Editor::new(file::read(&bytes)?, Format::Note, Some(p.into()), stem),
            Some(Format::Word) => { let (d, lost) = docx::read(&bytes)?; let mut e = Editor::new(d, Format::Word, Some(p.into()), stem); e.lost = lost; e }
            Some(Format::Markdown) => Editor::new(text::from_markdown(&crate::library::decode_text(&bytes)), Format::Markdown, Some(p.into()), stem),
            Some(Format::Plain) => Editor::new(text::from_plain(&crate::library::decode_text(&bytes)), Format::Plain, Some(p.into()), stem),
            // a PDF becomes a note with its pages as paper; the PDF itself stays as it is
            None if ext == "pdf" => { let mut e = Editor::new(crate::pdf::note(bytes)?, Format::Note, None, stem); e.touched(); e }
            None if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "heic" | "tif" | "tiff") => {
                let mut e = Editor::new(Doc::new(), Format::Note, None, stem);
                self.put_picture(&mut e, bytes, &ext, None).ok_or("Windows can't read this picture.")?;
                e
            }
            None => return Err("Cosmos Notes opens .cosmosnote, .docx, .md, .txt, .pdf and pictures.".into()),
        })
    }

    pub fn open_dialog(&mut self) {
        for p in system::open_files(&[("Documents and notes", "*.cosmosnote;*.docx;*.md;*.markdown;*.txt;*.pdf;*.png;*.jpg;*.jpeg"), ("All files", "*.*")], true) { self.open(&p); }
    }

    // ------------------------------------------------------------------------------------------------ saving

    /// The name a new note gets: its first line, else the date.
    fn auto_name(e: &Editor) -> String {
        if !e.title.is_empty() && !e.title.starts_with("New ") { return clean(&e.title); }
        let t = e.doc.paras.iter().map(|p| p.text.replace([OBJ, '\u{2028}'], " ")).find(|t| !t.trim().is_empty());
        match t { Some(t) => { let w: Vec<&str> = t.split_whitespace().take(8).collect(); clean(&w.join(" ").chars().take(48).collect::<String>()) } None => format!("Note {}", system::stamp()) }
    }

    /// Notes save by themselves.
    fn save_note(&mut self, i: usize) {
        let dir = self.lib.target();
        let Some(e) = self.tabs.get_mut(i) else { return };
        if e.format != Format::Note || e.rev == e.sent || (e.path.is_none() && e.doc.is_empty()) { return; }
        if e.path.is_none() {
            let _ = std::fs::create_dir_all(&dir);
            let p = free_name(&dir, &Self::auto_name(e), file::EXT);
            // taken at once, so that two notes don't choose the same name
            if let Err(x) = std::fs::write(&p, b"") { let t = format!("Couldn't save the note in {}: {x}", dir.display()); e.sent = e.rev; self.say(t); return; }
            e.path = Some(p);
        }
        self.write(i, None);
    }

    /// Hand a document to the thread that writes files; `to` is a copy in another format.
    fn write(&mut self, i: usize, to: Option<(Format, PathBuf)>) {
        let e = &mut self.tabs[i];
        e.fresh(&mut self.sh);
        let (format, path, key) = match to { Some((f, p)) => (f, p, 0), None => match &e.path { Some(p) => (e.format, p.clone(), e.key), None => return } };
        let preview = if format == Format::Note { crate::pdf::preview(e, &mut self.sh, &mut self.draw, 420) } else { None };
        let word = if format == Format::Word { crate::pdf::word(e, &mut self.sh, &mut self.draw) } else { Default::default() };
        let mut doc = e.doc.clone();
        doc.media = doc.used_media();
        if key != 0 { e.sent = e.rev; }
        let (rev, known) = (e.rev, if key != 0 { e.stamp } else { None });
        self.saver.write(Job { key, rev, doc, format, path, preview, word, known });
    }

    /// Ctrl+S. False: a question has to be answered first, or the user didn't choose a file.
    pub fn save(&mut self, i: usize) -> bool {
        let Some(e) = self.tabs.get(i) else { return true };
        if e.format == Format::Note { self.save_note(i); return true; }
        if !e.lost_ok && !e.losing().is_empty() { self.ask = Some(Ask::Lost(e.key)); return false; }
        self.write(i, None);
        true
    }

    /// A copy as another kind of file.
    pub fn export(&mut self, ext: &str) {
        let Some(i) = self.tab else { return };
        let name = { let e = &self.tabs[i]; if e.path.is_some() { e.name() } else { Self::auto_name(e) } };
        let label = match ext { "docx" => "Word document", "pdf" => "PDF", "md" => "Markdown", "txt" => "Text", "png" => "Picture of each page", _ => "Cosmos note" };
        let Some(p) = system::save_file(&name, label, ext) else { return };
        match ext {
            "pdf" | "png" => {
                let e = &mut self.tabs[i];
                e.fresh(&mut self.sh);
                let r = if ext == "pdf" { crate::pdf::export(e, &mut self.sh).and_then(|b| file::save(&p, &b)) } else { crate::pdf::pictures(e, &mut self.sh, &mut self.draw, &self.pdf, &p) };
                match r { Ok(()) => self.say(format!("Saved {}", p.file_name().unwrap_or_default().display())), Err(x) => self.say(format!("Couldn't export: {x}")) }
            }
            _ => { let f = Format::of(&p).unwrap_or(Format::Note); self.write(i, Some((f, p))); }
        }
    }

    pub fn print(&mut self) {
        let Some(i) = self.tab else { return };
        let e = &mut self.tabs[i];
        e.fresh(&mut self.sh);
        match crate::print::print(e, &mut self.sh, &mut self.draw, &self.pdf) { Ok(true) => self.say("Sent to the printer."), Ok(false) => {} Err(x) => self.say(format!("Couldn't print: {x}")) }
    }

    /// Files that were written, notes that are due.
    pub fn tick(&mut self) {
        for d in self.saver.poll() { self.written(d); }
        for i in 0..self.tabs.len() {
            let e = &self.tabs[i];
            if self.canvas.busy() { continue; }
            if e.format == Format::Note { if e.rev != e.sent && e.changed.elapsed() >= AUTOSAVE { self.save_note(i); } }
            else if e.unsaved() && e.rev != e.kept && e.changed.elapsed() >= KEEP { self.keep(i); }
        }
        if self.toast.as_ref().is_some_and(|t| t.1.elapsed() > TOAST) { self.toast = None; }
    }
    fn written(&mut self, d: Done) {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match d {
            Done::Nothing => {}
            Done::Saved { key: 0, path, .. } => self.say(format!("Saved {}", name(&path))),
            Done::Saved { key, rev, path, stamp, beside } => {
                if let Some(i) = self.index(key) {
                    let e = &mut self.tabs[i];
                    // still the same file (it may have been saved under another name meanwhile)
                    if e.path.as_deref() == Some(beside.as_deref().unwrap_or(&path)) { (e.path, e.saved, e.stamp) = (Some(path.clone()), rev, Some(stamp)); }
                    if e.format != Format::Note { self.say(format!("Saved {}", name(&path))); }
                }
                if let Some(old) = beside {
                    let stem = |p: &Path| p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.say(format!("“{}” was changed by another program or PC. Your version is saved beside it as “{}”.", stem(&old), stem(&path)));
                    if self.tab.is_none() { self.lib.scan(); }
                }
                self.lib.opened(&path);
            }
            Done::Failed { key, rev, path, why } => {
                // a note isn't tried again until something changes; other files haven't been sent at all
                if let Some(i) = self.index(key) { let e = &mut self.tabs[i]; e.sent = if e.format == Format::Note { rev } else { e.saved }; }
                self.say(format!("Couldn't save {}: {why}", name(&path)));
            }
            Done::Changed { key, rev, path, bytes, stamp } => {
                // typed into meanwhile: then saving puts our version beside it
                let Some(i) = self.index(key).filter(|&i| self.tabs[i].rev == rev && !self.tabs[i].unsaved() && self.tabs[i].path.as_deref() == Some(&*path)) else { return };
                if self.tab == Some(i) && self.canvas.busy() { return; }
                // half written, or something else now: what is open stays, and is never written over it
                let Ok(mut new) = self.parse(&path, bytes) else { return };
                new.stamp = Some(stamp);
                self.tabs[i].renew(new);
                self.say(format!("“{}” was changed by another program or PC. This is the new version.", self.tabs[i].name()));
            }
        }
    }

    /// A copy of unsaved changes, for a crash or the end of the session.
    fn keep(&mut self, i: usize) {
        let e = &mut self.tabs[i];
        e.kept = e.rev;
        let mut doc = e.doc.clone();
        doc.media = doc.used_media();
        let about = About { path: e.path.clone(), format: e.format, title: e.name(), lost: !e.lost.is_empty(), stamp: e.stamp };
        self.saver.keep(e.key, e.rev, doc, about);
    }

    /// Open what an earlier run couldn't save any more. It counts as unsaved.
    pub fn recover(&mut self) {
        let left = rescue::left(&rescue::folder());
        let mut n = 0;
        for l in &left {
            for (a, d) in &l.docs {
                let mut e = Editor::new(d.clone(), a.format, a.path.clone(), a.title.clone());
                e.stamp = a.stamp;
                // which parts, only the file itself can say
                if a.lost && let Some(Ok(old)) = a.path.as_ref().map(|p| self.load(p)) { e.lost = old.lost; }
                e.touched();
                self.tabs.push(e);
                self.keep(self.tabs.len() - 1);
                n += 1;
            }
        }
        if n == 0 { return; }
        self.show(self.tabs.len() - 1);
        self.say("Your unsaved changes are back. Save to keep them.");
        // the new copies are there before the old ones go
        for d in self.saver.settle(Duration::from_secs(10)) { self.written(d); }
        if self.saver.waiting == 0 { for l in left { let _ = std::fs::remove_dir_all(l.dir); } }
    }

    /// Windows is about to end the session. True: everything is on the disk, in its file or as a copy.
    pub fn session_ends(&mut self) -> bool {
        self.set.save();
        for i in 0..self.tabs.len() { self.save_note(i); if self.tabs[i].format != Format::Note && self.tabs[i].unsaved() && self.tabs[i].rev != self.tabs[i].kept { self.keep(i); } }
        for d in self.saver.settle(Duration::from_secs(4)) { self.written(d); }
        self.saver.waiting == 0
    }

    /// When the next automatic save or message end is due.
    pub fn due(&self) -> Option<Duration> {
        let a = self.tabs.iter().filter(|e| e.format == Format::Note && e.rev != e.sent && !(e.path.is_none() && e.doc.is_empty())).map(|e| AUTOSAVE.saturating_sub(e.changed.elapsed())).min();
        let c = self.tabs.iter().filter(|e| e.format != Format::Note && e.unsaved() && e.rev != e.kept).map(|e| KEEP.saturating_sub(e.changed.elapsed())).min();
        let b = self.toast.as_ref().map(|t| TOAST.saturating_sub(t.1.elapsed()));
        [a, b, c].into_iter().flatten().min().map(|d| d + Duration::from_millis(10))
    }

    // ------------------------------------------------------------------------------------------------ closing

    pub fn close(&mut self, i: usize, sure: bool) {
        let Some(e) = self.tabs.get(i) else { return };
        if e.format == Format::Note { self.save_note(i); } else if e.unsaved() && !sure { self.ask = Some(Ask::Close(e.key)); return; }
        let gone = self.tabs.remove(i);
        self.spell.forget(gone.key);
        // after a save that is still on its way, so that is done first
        // (which removes the copy itself; if it fails, the copy is all there is)
        if gone.format != Format::Note && gone.sent != gone.rev { self.saver.forget(gone.key); }
        match self.tab {
            Some(t) if t == i => if self.tabs.is_empty() { self.tab = None; } else { self.arrive(i.min(self.tabs.len() - 1)); },
            Some(t) if t > i => self.tab = Some(t - 1),
            _ => {}
        }
        if self.tab.is_none() { self.lib.scan(); }
    }
    pub fn close_key(&mut self, key: u64) { if let Some(i) = self.index(key) { self.close(i, true); } }
    pub fn save_key(&mut self, key: u64) -> bool { self.index(key).is_none_or(|i| self.save(i)) }
    pub fn allow_loss(&mut self, key: u64) { if let Some(i) = self.index(key) { self.tabs[i].lost_ok = true; self.save(i); } }

    /// Go on with it as a note; the old file stays as it is.
    pub fn keep_as_note(&mut self, key: u64) {
        let Some(i) = self.index(key) else { return };
        let e = &mut self.tabs[i];
        e.title = e.name();
        (e.format, e.path, e.stamp) = (Format::Note, None, None);
        e.touched();
        self.save_note(i);
        let n = self.tabs[i].name();
        self.say(format!("“{n}” is now a note in your library"));
    }

    /// The window is closing. False: something has to be answered first.
    pub fn may_quit(&mut self) -> bool {
        for i in 0..self.tabs.len() { self.save_note(i); }
        if self.tabs.iter().any(|e| e.format != Format::Note && e.unsaved()) { self.ask = Some(Ask::Quit); return false; }
        true
    }
    pub fn request_quit(&mut self) { if self.may_quit() { self.quit = true; } else { self.upd.cancel_exit(); } }
    pub fn shut(&mut self) -> Vec<String> {
        self.set.save();
        self.saver.finish().into_iter().filter_map(|d| if let Done::Failed { path, why, .. } = d { Some(format!("{}: {why}", path.display())) } else { None }).collect()
    }

    // ------------------------------------------------------------------------------------------------ library

    pub fn rename(&mut self, from: &Path, name: &str) {
        let ext = if from.is_dir() { String::new() } else { from.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default() };
        let (old, new) = (from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), clean(name) + &ext);
        if old == new { return; }
        let dir = from.parent().map(Path::to_path_buf).unwrap_or_default();
        // only capital letters changed: the name that is taken is its own
        let to = dir.join(&new);
        if old.to_lowercase() == new.to_lowercase() || !to.exists() { self.move_file(from, to); }
        else if from.is_dir() { self.say(format!("There is already a folder called “{new}”.")); }
        else { self.move_file(from, free_name(&dir, name, ext.trim_start_matches('.'))); }
    }
    /// A copy beside it, to go on from.
    pub fn duplicate(&mut self, from: &Path) {
        self.arrived();
        let (dir, ext) = (from.parent().map(Path::to_path_buf).unwrap_or_default(), from.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default());
        let stem = from.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        // read and written, so that it is the newest one
        let to = free_name(&dir, &format!("{stem} (copy)"), &ext);
        match std::fs::read(from).map_err(|e| e.to_string()).and_then(|b| file::save(&to, &b)) {
            Ok(()) => { self.say(format!("Copied as “{}”.", to.file_stem().unwrap_or_default().display())); self.lib.scan(); }
            Err(e) => self.say(format!("Couldn't copy it: {e}")),
        }
    }
    pub fn move_to(&mut self, from: &Path, folder: &str) {
        let (dir, ext) = (self.lib.root.join(folder), from.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default());
        if from.parent() == Some(&*dir) { return; }
        let stem = from.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.move_file(from, free_name(&dir, &stem, &ext));
    }
    /// Wait for what is still being written: it has to arrive under the old name first.
    fn arrived(&mut self) {
        if self.saver.waiting > 0 { let until = Instant::now() + Duration::from_secs(5); while self.saver.waiting > 0 && Instant::now() < until { for d in self.saver.poll() { self.written(d); } std::thread::sleep(Duration::from_millis(5)); } }
    }
    fn move_file(&mut self, from: &Path, to: PathBuf) {
        self.arrived();
        match std::fs::rename(from, &to) {
            Ok(()) => { for e in &mut self.tabs { if let Some(p) = e.path.as_ref().and_then(|p| crate::library::moved(p, from, &to)) { e.path = Some(p); } } self.lib.moved(from, &to); self.lib.scan(); }
            Err(e) => self.say(format!("Couldn't rename it: {e}")),
        }
    }
    pub fn delete_file(&mut self, p: &Path) {
        self.arrived();
        match system::recycle(p) {
            Ok(()) => {
                // also those in a deleted folder: saving one would bring the folder back
                while let Some(i) = self.tabs.iter().position(|t| t.path.as_ref().is_some_and(|t| t.starts_with(p))) { let gone = self.tabs.remove(i); self.spell.forget(gone.key); if gone.format != Format::Note { self.saver.forget(gone.key); } self.tab = None; }
                self.lib.deleted(p);
                self.say("Moved to the recycle bin.");
            }
            Err(e) => self.say(format!("Couldn't delete it: {e}")),
        }
        self.lib.scan();
    }

    // ------------------------------------------------------------------------------------------------ clipboard and pictures

    pub fn copy(&mut self, cut: bool) {
        let Some(i) = self.tab else { return };
        let e = &mut self.tabs[i];
        let mut d = Doc { page: e.doc.page.clone(), next: e.doc.next, styles: e.doc.styles.clone(), ..Default::default() };
        d.media = e.doc.media.clone();
        let plain;
        let (mut html, mut png) = (String::new(), None);
        if !e.picked.is_empty() {
            for (mut i, text) in e.picked_items() { i.page = 0; d.items.push(Arc::new(i)); d.paras.extend(text.into_iter().map(Arc::new)); }
            plain = d.paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n");
            png = crate::pdf::picked(e, &mut self.sh, &mut self.draw);
        } else if !e.sel.empty() {
            let (a, b) = e.sel.range();
            let v = e.doc.copy(a, b);
            d.paras = v.into_iter().map(Arc::new).collect();
            let n = d.numbers();
            plain = text::paras_plain(d.paras.iter().map(|p| &**p), &n);
            html = crate::html::write(&d);
        } else { return; }
        // the content is marked, so that pasting doesn't add the empty paragraph every document has
        if let Ok(own) = file::write(&d, None) { system::copy(&plain, &html, &own, png.as_deref()); }
        if cut { if e.picked.is_empty() { e.erase(false, false); } else { e.delete_picked(); } }
    }

    pub fn paste(&mut self, plain: bool) {
        let Some(i) = self.tab else { return };
        let Some(p) = system::paste(plain) else { return };
        match p {
            Pasted::Text(t) => { let e = &mut self.tabs[i]; e.type_text(&t); e.pause(); }
            Pasted::Picture(b, ext) => self.insert_picture(b, ext),
            Pasted::Files(v) => for p in v { self.insert_file(&p); },
            Pasted::Own(b) => {
                let Ok(c) = file::read(&b) else { return };
                let e = &mut self.tabs[i];
                let mut ids = std::collections::HashMap::new();
                let has_items = !c.items.is_empty();
                e.before(Step::Once);
                for (k, m) in &c.media { let id = e.doc.id(); e.doc.media.insert(id, m.clone()); ids.insert(*k, id); }
                let paras = |place: Option<Id>| -> Vec<Para> {
                    c.paras.iter().filter(|p| place.is_none_or(|b| p.place == Place::Box(b))).map(|p| { let mut p = (**p).clone(); for s in &mut p.spans { if let Some(o) = &mut s.fmt.obj { o.media = ids.get(&o.media).copied().unwrap_or(o.media); } } p }).collect()
                };
                if has_items {
                    let items: Vec<(Item, Vec<Para>)> = c.items.iter().map(|i| { let mut j = (**i).clone(); if let Kind::Image { media, .. } = &mut j.kind { *media = ids.get(media).copied().unwrap_or(*media); } (j, paras(Some(i.id))) }).collect();
                    let (page, _) = self.canvas.middle;
                    e.place(page, &items, [14.0, 14.0]);
                    self.tool = Tool::Lasso;
                } else { let v = paras(None); e.paste(&v); }
            }
        }
    }

    fn insert_file(&mut self, p: &Path) {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if Format::of(p).is_some() || ext == "pdf" { self.open(p); return; }
        match std::fs::read(p) { Ok(b) => self.insert_picture(b, &ext), Err(e) => self.say(format!("Couldn't read {}: {e}", p.display())) }
    }

    /// In the text at the caret, or free on the page when a pen or the lasso is in hand.
    pub fn insert_picture(&mut self, bytes: Vec<u8>, ext: &str) {
        let Some(i) = self.tab else { return };
        let free = (self.tool != Tool::Text).then_some(self.canvas.middle);
        let mut e = self.tabs.remove(i);
        let ok = self.put_picture(&mut e, bytes, ext, free).is_some();
        self.tabs.insert(i, e);
        if !ok { self.say("Windows can't read this picture."); } else if free.is_some() { self.tool = Tool::Lasso; }
    }

    fn put_picture(&mut self, e: &mut Editor, bytes: Vec<u8>, ext: &str, free: Option<(u32, [f32; 2])>) -> Option<()> {
        let b = crate::draw::decode(&bytes, 4096)?;
        // Word and the PDF take PNG and JPEG only
        let (bytes, ext) = if matches!(ext, "png" | "jpg" | "jpeg") && bytes.len() < 12 << 20 { (bytes, if ext == "png" { "png" } else { "jpg" }) } else { (crate::draw::png(&b)?, "png") };
        let (mut w, mut h) = (b.w as f32 * 0.75, b.h as f32 * 0.75);
        let pg = &e.doc.page;
        let (mw, mh) = (pg.w - pg.left - pg.right, (pg.h - pg.top - pg.bottom) * 0.8);
        let k = (mw / w).min(mh / h).min(1.0) * if free.is_some() { 0.7 } else { 1.0 };
        (w, h) = (w * k, h * k);
        e.before(Step::Once);
        let m = e.add_media(ext, bytes);
        match free {
            Some((page, c)) => { let id = e.add(page, Kind::Image { media: m, rect: [c[0] - w / 2.0, c[1] - h / 2.0, w, h] }); e.picked = vec![id]; }
            None => { let p = e.sel.to; e.sel = Sel::at(e.doc.insert_picture(p, m, w, h)); e.reveal = true; }
        }
        e.touched();
        Some(())
    }
    pub fn picture_dialog(&mut self) {
        for p in system::open_files(&[("Pictures", "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.heic;*.tif;*.tiff"), ("All files", "*.*")], true) { self.insert_file(&p); }
    }
    pub fn dropped(&mut self, v: Vec<PathBuf>) { for p in v { if self.tab.is_some() { self.insert_file(&p); } else { self.open(&p); } } }

    // ------------------------------------------------------------------------------------------------ find

    pub fn search(&mut self) {
        let Some(i) = self.tab else { return };
        let e = &mut self.tabs[i];
        let key = (e.key, e.rev, self.find.what.clone(), self.find.case);
        if self.find.key == key { return; }
        let typed = self.find.key.2 != key.2;
        self.find.key = key;
        self.find.hits = if self.find.what.is_empty() { Vec::new() } else { e.doc.find(&self.find.what, self.find.case) };
        if typed || self.find.at >= self.find.hits.len() {
            let c = e.sel.range().0;
            self.find.at = self.find.hits.iter().position(|h| h.0 >= c).unwrap_or(0);
            if typed { self.jump(0); }
        }
    }
    /// To the next (1), previous (-1) or current (0) hit.
    pub fn jump(&mut self, d: i32) {
        let n = self.find.hits.len();
        if n == 0 { return; }
        self.find.at = (self.find.at as i32 + d).rem_euclid(n as i32) as usize;
        let (a, b) = self.find.hits[self.find.at];
        if let Some(e) = self.ed() { e.sel = Sel { from: a, to: b }; e.typing = None; e.reveal = true; }
    }
    pub fn replace(&mut self, all: bool) {
        self.search();
        let (what, with, case) = (self.find.what.clone(), self.find.with.clone(), self.find.case);
        if what.is_empty() { return; }
        if all {
            let Some(e) = self.ed() else { return };
            let n = e.edit(Step::Once, |d, _| d.replace_all(&what, case, &with));
            if n == 0 { e.undo(false); }
            self.say(format!("Replaced {n} {}.", if n == 1 { "time" } else { "times" }));
        } else if let Some(&(a, b)) = self.find.hits.get(self.find.at) {
            let Some(e) = self.ed() else { return };
            let end = e.edit(Step::Once, |d, _| d.replace(a, b, &with));
            e.sel = Sel::at(end);
            self.search();
            self.find.at = self.find.hits.iter().position(|h| h.0 >= end).unwrap_or(0);
            self.jump(0);
        }
    }
}

const AUTOSAVE: Duration = Duration::from_millis(1800);
/// Copies of unsaved changes: after a longer pause, they can be big.
const KEEP: Duration = Duration::from_secs(4);
const TOAST: Duration = Duration::from_millis(4500);
