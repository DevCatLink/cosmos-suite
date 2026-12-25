//! Finds spelling and grammar mistakes, on this PC only. The engine is the one of Cosmos Write, which
//! lies next to this app; without it Windows' own dictionaries find the spelling mistakes.
//! All of it happens on a thread of its own, paragraph by paragraph.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use cosmos_notes_core::proof::{self, Mistake, What};
use cosmos_notes_core::*;
use windows::Win32::Globalization::*;
use windows::Win32::System::Com::*;
use windows::core::HSTRING;

use crate::editor::Editor;

/// A text, and whether German stands around it: "Brot, Eier" alone doesn't say.
type Key = (Arc<str>, bool);
type Found = Arc<[Mistake]>;

enum Job { Check { key: Key, soon: bool }, Add(String), /** Cosmos Write's settings may have changed. */ Look }
enum Answer { Found(Key, Found), /** What was found before doesn't count any more. */ Again, Source(Source) }

/// Where the mistakes come from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source { Unknown, Write, Windows, /** Neither is there. */ None }

/// A mistake in the open document.
#[derive(Clone, PartialEq, Debug)]
pub struct Hit { pub para: usize, pub word: String, pub m: Mistake }
impl Hit { pub fn range(&self) -> (Pos, Pos) { (Pos::new(self.para, self.m.at.start), Pos::new(self.para, self.m.at.end)) } }

pub struct Spell {
    ask: Sender<Job>, got: Receiver<Answer>, ctx: egui::Context,
    known: HashMap<Key, Found>,
    asked: HashSet<Key>,
    /// What was found last in each paragraph (document, paragraph): the marks stay while it is typed in.
    last: HashMap<(u64, Id), (Arc<str>, Found)>,
    ignored: HashSet<String>,
    /// The list for this state of the document: key, change, answers, all of it or only these pages.
    hits: (Option<(u64, u64, u64, Range<usize>)>, Arc<[Hit]>),
    /// Document, change, and which paragraphs are German.
    german: (u64, u64, Vec<bool>),
    pub source: Source,
    /// Counts the answers.
    pub rev: u64,
}

/// Pause in typing before a paragraph is checked; shorter after a finished word.
const PAUSE: Duration = Duration::from_millis(400);
const PAUSE_WORD: Duration = Duration::from_millis(150);
/// The word at the caret isn't marked before typing rests this long.
const UNFINISHED: Duration = Duration::from_millis(1200);
/// The engine takes a lot of memory, so it ends after this long without work.
const REST: Duration = Duration::from_secs(60);

impl Spell {
    pub fn new(ctx: &egui::Context) -> Spell {
        let (ask, jobs) = channel();
        let (out, got) = channel();
        let c = ctx.clone();
        let _ = std::thread::Builder::new().name("spelling".into()).spawn(move || work(jobs, out, c));
        Spell { ask, got, ctx: ctx.clone(), known: HashMap::new(), asked: HashSet::new(), last: HashMap::new(), ignored: HashSet::new(), hits: (None, Arc::from([])), german: (0, 0, Vec::new()), source: Source::Unknown, rev: 0 }
    }

    pub fn poll(&mut self) {
        while let Ok(a) = self.got.try_recv() {
            match a {
                Answer::Found(k, f) => { self.asked.remove(&k); self.known.insert(k, f); }
                Answer::Again => { self.known.clear(); self.asked.clear(); }
                Answer::Source(s) => self.source = s,
            }
            self.rev += 1;
        }
    }
    pub fn busy(&self) -> bool { !self.asked.is_empty() }
    /// The window is in front again: words may have been taught in Cosmos Write.
    pub fn look(&self) { let _ = self.ask.send(Job::Look); }

    /// The mistakes in these paragraphs of a document, as far as they are known. What isn't gets checked.
    pub fn hits(&mut self, e: &Editor, paras: Range<usize>) -> Arc<[Hit]> {
        let key = (e.key, e.rev, self.rev, paras.clone());
        if self.hits.0.as_ref() == Some(&key) { return self.hits.1.clone(); }
        let quiet = e.changed.elapsed();
        // not for every letter in a long document
        let g = &self.german;
        if g.0 != e.key || g.2.len() != e.doc.paras.len() || (g.1 != e.rev && quiet >= PAUSE_WORD) { self.german = (e.key, e.rev, proof::languages(&e.doc, windows_german())); }
        let caret = e.sel.to;
        let mut wait: Option<Duration> = None;
        let mut out = Vec::new();
        for i in paras {
            let Some(p) = e.doc.paras.get(i) else { break };
            if p.style == Style::Code || !p.text.contains(char::is_alphabetic) { continue; }
            let k: Key = (p.text.as_str().into(), self.german.2[i]);
            let found = match self.known.get(&k) {
                Some(f) => { self.last.insert((e.key, p.id), (k.0.clone(), f.clone())); f.clone() }
                None => {
                    // not after every letter
                    let here = i == caret.para && e.rev > 1;
                    let pause = if p.text.get(..caret.off).is_some_and(|t| t.ends_with(char::is_alphanumeric)) { PAUSE } else { PAUSE_WORD };
                    if here && quiet < pause { let d = pause - quiet; wait = Some(wait.map_or(d, |w| w.min(d))); }
                    else if self.asked.insert(k.clone()) { let _ = self.ask.send(Job::Check { key: k.clone(), soon: here }); }
                    match self.last.get(&(e.key, p.id)) { Some((old, f)) => proof::keep(old, &p.text, f).into(), None => continue }
                }
            };
            for m in found.iter() {
                let word = &p.text[m.at.clone()];
                if self.ignored.contains(&mark(m, word, &p.text)) { continue; }
                if i == caret.para && e.sel.empty() && caret.off == m.at.end && quiet < UNFINISHED && e.rev > 1 { let d = UNFINISHED - quiet; wait = Some(wait.map_or(d, |w| w.min(d))); continue; }
                out.push(Hit { para: i, word: word.into(), m: m.clone() });
            }
        }
        if self.known.len() > 2 * e.doc.paras.len() + 4000 { let last: HashSet<Arc<str>> = self.last.values().map(|l| l.0.clone()).collect(); self.known.retain(|k, _| last.contains(&k.0)); }
        let out: Arc<[Hit]> = out.into();
        // something to look at again soon: this list isn't kept
        if let Some(d) = wait { self.ctx.request_repaint_after(d + Duration::from_millis(5)); self.hits.0 = None; } else { self.hits.0 = Some(key); }
        self.hits.1 = out.clone();
        out
    }
    /// A document was closed.
    pub fn forget(&mut self, doc: u64) { self.last.retain(|k, _| k.0 != doc); }

    /// Not a mistake: a word everywhere, anything else only in this place.
    pub fn ignore(&mut self, h: &Hit, text: &str) { self.ignored.insert(mark(&h.m, &h.word, text)); self.rev += 1; }
    pub fn add(&mut self, word: &str) { self.ignored.insert(format!("w {word}")); let _ = self.ask.send(Job::Add(word.into())); self.rev += 1; }
}

fn mark(m: &Mistake, word: &str, text: &str) -> String {
    if m.what == What::Spelling { return format!("w {word}"); }
    let before: String = text[..m.at.start].chars().rev().take(12).collect();
    let after: String = text[m.at.end..].chars().take(12).collect();
    format!("g {before}|{word}|{after}|{}", m.message)
}

fn windows_german() -> bool { locale().starts_with("de") }
fn locale() -> String { unsafe { let mut b = [0u16; 85]; let n = GetUserDefaultLocaleName(&mut b).max(1) as usize - 1; String::from_utf16_lossy(&b[..n]) } }

// ------------------------------------------------------------------------------------------------------ the thread

fn work(jobs: Receiver<Job>, out: Sender<Answer>, ctx: egui::Context) {
    galaxy_power::background_thread();
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let mut queue: VecDeque<Key> = VecDeque::new();
    let mut write: Option<Write> = None;
    let mut windows: Option<Vec<ISpellChecker>> = None;
    let mut told = Source::Unknown;
    loop {
        // sleeps until there is something to do; while the engine runs, it looks once a second whether it should end
        let first = if !queue.is_empty() { jobs.try_recv().map_err(|_| RecvTimeoutError::Timeout) }
            else if write.as_ref().is_some_and(|w| w.busy()) { jobs.recv_timeout(Duration::from_secs(1)) }
            else { jobs.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        if matches!(first, Err(RecvTimeoutError::Disconnected)) { return; }
        let mut look = false;
        for j in first.into_iter().chain(jobs.try_iter()) {
            match j {
                Job::Check { key, soon: true } => queue.push_front(key),
                Job::Check { key, .. } => queue.push_back(key),
                Job::Look => look = true,
                Job::Add(w) => {
                    if write.is_some() { galaxy_checker::add_word(&w); } else { for c in windows.iter().flatten() { unsafe { let _ = c.Add(&HSTRING::from(w.as_str())); } } }
                    look = true;
                }
            }
        }
        // settings and what is installed: at the start, and when something may have changed
        if look || (told == Source::Unknown && !queue.is_empty()) {
            let exe = galaxy_checker::write_exe();
            let was = (write.is_some(), write.as_ref().and_then(|w| w.set));
            match (&mut write, exe) {
                (Some(w), Some(_)) => w.read(),
                (w, Some(exe)) => *w = Some(Write::new(exe)),
                (w, None) => *w = None,
            }
            if told != Source::Unknown && was != (write.is_some(), write.as_ref().and_then(|w| w.set)) { queue.clear(); told = Source::Unknown; let _ = out.send(Answer::Again); ctx.request_repaint(); }
        }
        if let Some(w) = &mut write { w.tick(); }
        let Some((text, german)) = queue.pop_front() else { continue };
        let mut found = write.as_mut().and_then(|w| w.check(&text, german));
        let source = if found.is_some() { Source::Write } else {
            let l = windows.get_or_insert_with(checkers);
            found = l.iter().map(|c| (c, wrong(c, &text))).min_by_key(|w| w.1.len()).map(|(c, w)| w.into_iter().map(|at| { let fixes = suggest(c, &text[at.clone()]); Mistake { at, what: What::Spelling, message: "This word isn't in the dictionary.".into(), fixes } }).collect());
            // one text that the engine can't take doesn't mean that it's gone
            if write.as_ref().is_some_and(|w| w.works) { Source::Write } else if l.is_empty() { Source::None } else { Source::Windows }
        };
        if source != told { told = source; let _ = out.send(Answer::Source(source)); }
        if out.send(Answer::Found((text, german), found.unwrap_or_default().into())).is_err() { return; }
        ctx.request_repaint();
    }
}

// ------------------------------------------------------------------------------------------------------ Cosmos Write

struct Write {
    host: galaxy_checker::Host,
    options: galaxy_checker::Options,
    set: Option<std::time::SystemTime>,
    /// It has answered before.
    works: bool,
    /// Its background part was there when the engine started.
    seen: bool,
    /// It is being updated: the engine stays off until then.
    pause: Option<Instant>,
}

impl Write {
    fn new(exe: std::path::PathBuf) -> Write { let mut w = Write { host: galaxy_checker::Host::new(exe, REST), options: Default::default(), set: None, works: false, seen: false, pause: None }; w.read(); w }
    fn read(&mut self) {
        self.set = galaxy_checker::changed();
        // the leniency for chats isn't meant for documents
        self.options = galaxy_checker::Options { casual: false, ..galaxy_checker::options() };
    }
    fn busy(&self) -> bool { self.host.running() }
    fn tick(&mut self) {
        self.host.idle();
        // its background part ends when Cosmos Write is updated; a running engine would be in the way
        let there = galaxy_checker::write_running();
        if self.seen && !there { self.host.stop(); self.pause = Some(Instant::now() + Duration::from_secs(20)); }
        self.seen = there;
    }

    fn check(&mut self, text: &str, german: bool) -> Option<Vec<Mistake>> {
        if let Some(p) = self.pause.take() { std::thread::sleep(p.saturating_duration_since(Instant::now())); }
        // The second line tells the language of a text that doesn't show it. Pictures and tabs are blanks.
        let more = if german { "\nDas ist gut und sehr schön." } else { "\nThis is good and very nice." };
        let clean: String = text.chars().map(|c| if c == OBJ || c == '\t' { ' ' } else { c }).collect();
        let t0 = Instant::now();
        let v = self.host.check(&(clean + more), &self.options)?;
        crate::perf::op("check_ms", t0.elapsed().as_secs_f32() * 1000.0);
        self.works = true;
        use galaxy_checker::Kind;
        Some(v.into_iter().filter_map(|i| { let mut m = Mistake { at: proof::bytes(text, i.start, i.len)?, what: if i.kind == Kind::Spelling { What::Spelling } else { What::Grammar }, message: i.message, fixes: i.fixes }; m.sort(&text[m.at.clone()]); Some(m) }).collect())
    }
}

// ------------------------------------------------------------------------------------------------------ Windows

/// Dictionaries for the languages of the user. The one with the fewest mistakes is taken for a paragraph's language.
fn checkers() -> Vec<ISpellChecker> {
    unsafe {
        let Ok(f): windows::core::Result<ISpellCheckerFactory> = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) else { return Vec::new() };
        let mut tags = vec![locale()];
        for t in ["de-DE", "en-US"] { if !tags.iter().any(|x| x.get(..2) == t.get(..2)) { tags.push(t.into()); } }
        tags.iter().filter_map(|t| { let t = HSTRING::from(t.as_str()); if f.IsSupported(&t).ok()?.as_bool() { f.CreateSpellChecker(&t).ok() } else { None } }).collect()
    }
}

fn wrong(c: &ISpellChecker, text: &str) -> Vec<Range<usize>> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::new();
    unsafe {
        let Ok(e) = c.Check(&HSTRING::from_wide(&wide)) else { return Vec::new() };
        loop {
            let mut x = None;
            if e.Next(&mut x).0 != 0 { break; }
            let Some(x) = x else { break };
            let (Ok(a), Ok(n)) = (x.StartIndex(), x.Length()) else { break };
            out.push((a as usize, a as usize + n as usize));
        }
    }
    // UTF-16 positions to bytes
    let mut map = Vec::with_capacity(wide.len() + 1);
    for (i, c) in text.char_indices() { for _ in 0..c.len_utf16() { map.push(i); } }
    map.push(text.len());
    out.into_iter().filter_map(|(a, b)| Some(*map.get(a)?..*map.get(b)?)).filter(|r| r.start < r.end).collect()
}

fn suggest(c: &ISpellChecker, word: &str) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(e) = c.Suggest(&HSTRING::from(word)) else { return out };
        for _ in 0..4 {
            let (mut p, mut n) = ([windows::core::PWSTR::null()], 0);
            if e.Next(&mut p, Some(&mut n)).0 != 0 || n == 0 { break; }
            if let Ok(s) = p[0].to_string() && s != word && !out.contains(&s) { out.push(s); }
            CoTaskMemFree(Some(p[0].0 as _));
        }
    }
    out
}
