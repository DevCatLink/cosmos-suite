//! The worker thread: follows the focused text box, asks the engine after each pause in typing and
//! tells the overlay what to mark. The text only lives in this thread's memory and is dropped as
//! soon as another box gets the focus.
//!
//! It sleeps unless a text box is active, and even then only acts after new input (key, mouse,
//! touch), so a PC at rest isn't kept busy.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use galaxy_write::edit::{complete, keep};
use galaxy_write::engine::Issue;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};
use windows::core::Interface;

use super::config::Config;
use super::field::{self, Target};
use super::host::host;
use galaxy_checker::Host;
use super::perf::Perf;

pub enum Cmd {
    /// The keyboard focus or the active window changed.
    Focus,
    Settings,
    Pause(bool),
    /// Replace the marked word.
    Fix { mark: u64, fix: String },
    Ignore { mark: u64 },
    Learn { mark: u64 },
    Quit,
}

#[derive(Clone, PartialEq)]
pub struct Mark { pub id: u64, pub issue: Issue, pub word: String, pub rects: Vec<RECT> }

/// What the overlay shows.
#[derive(Clone, PartialEq, Default)]
pub struct View {
    pub marks: Vec<Mark>,
    pub bounds: RECT,
    pub dpi: u32,
    /// The mark under the resting mouse pointer.
    pub hover: Option<u64>,
    pub counter: bool,
    /// Program of the last text box, for "Don't check in …".
    pub app: String,
    /// Bumped with every change of the text, so an open card closes when typing goes on.
    pub typed: u64,
}

const FAST: Duration = Duration::from_millis(90);
const SLOW: Duration = Duration::from_millis(350);
/// Pause in typing before a check; shorter after a finished word.
const PAUSE: Duration = Duration::from_millis(400);
const PAUSE_WORD: Duration = Duration::from_millis(120);
/// The word at the caret isn't marked until typing rests this long.
const UNFINISHED: Duration = Duration::from_millis(1200);
/// Some programs don't announce the focus: without a text box, look again this often after input.
const LOOK: Duration = Duration::from_millis(1200);
const REST: Duration = Duration::from_millis(200);
const MAX_MARKS: usize = 40;

struct Active {
    t: Target,
    id: Vec<i32>,
    text: String,
    caret: Option<usize>,
    cut: (bool, bool),
    changed: Instant,
    checked: bool,
    issues: Vec<(u64, Issue)>,
}

struct Worker<F: Fn(View)> {
    cfg: Config,
    paused: bool,
    uia: Option<IUIAutomation>,
    host: Host,
    active: Option<Active>,
    ignored: HashSet<String>,
    next_id: u64,
    /// What the overlay was told last.
    view: View,
    /// Program of the last text box, and the number of changes seen (see View).
    app: String,
    typed: u64,
    show: F,
    input: u32,
    input_at: Instant,
    cursor: (POINT, Instant),
}

fn last_input() -> u32 {
    let mut l = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { let _ = GetLastInputInfo(&mut l); }
    l.dwTime
}

pub fn run(rx: Receiver<Cmd>, show: impl Fn(View)) {
    let uia = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()
    };
    // a program that hangs must not hang the checker
    if let Some(u) = uia.as_ref().and_then(|u| u.cast::<IUIAutomation2>().ok()) {
        unsafe { let _ = u.SetConnectionTimeout(1000); let _ = u.SetTransactionTimeout(1000); }
    }
    let mut w = Worker { cfg: Config::load(), paused: false, uia, host: host(), active: None, ignored: HashSet::new(), next_id: 1,
        view: View::default(), app: String::new(), typed: 0, show, input: 0, input_at: Instant::now(), cursor: (POINT::default(), Instant::now()) };
    let mut perf = Perf::new("background");
    let mut focus = true;
    let mut announced: Option<Instant> = None;
    loop {
        let recent = w.input_at.elapsed() < Duration::from_millis(1600);
        let mut wait = if focus { Duration::from_millis(60) } else if w.active.is_some() { if recent { FAST } else { SLOW } } else { LOOK };
        if let Some(d) = w.host.idle() { wait = wait.min(d.max(Duration::from_millis(50))); }
        if perf.is_some() { wait = wait.min(Duration::from_secs(1)); }
        match rx.recv_timeout(wait) {
            // several arrive together: act once it is quiet, but don't let a program that never stops keep us waiting
            Ok(Cmd::Focus) => {
                focus = true;
                if announced.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(500) { continue; }
                (announced, focus) = (None, false);
                w.refocus();
                w.tick();
            }
            Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Cmd::Settings) => { w.cfg.reload(); w.active = None; focus = true; if !w.on() { w.host.stop(); } }
            Ok(Cmd::Pause(p)) => { w.paused = p; w.active = None; focus = true; if p { w.host.stop(); } }
            Ok(Cmd::Fix { mark, fix }) => w.fix(mark, &fix),
            Ok(Cmd::Ignore { mark }) => if let Some(word) = w.word(mark) { w.ignored.insert(word); w.publish(); },
            Ok(Cmd::Learn { mark }) => if let Some(word) = w.word(mark) {
                w.cfg = Config::edit(|c| if !c.check.words.contains(&word) { c.check.words.push(word); c.check.words.sort(); });
                if let Some(a) = &mut w.active { a.checked = false; }
            },
            Err(RecvTimeoutError::Timeout) => {
                announced = None;
                let missed = w.active.is_none() && w.on() && last_input() != w.input;
                if std::mem::take(&mut focus) || missed { w.input = last_input(); w.refocus(); }
                w.tick();
            }
        }
        if let Some(p) = &mut perf { p.tick(serde_json::json!({ "marks": w.view.marks.len(), "check_ms": w.host.last_ms, "active": w.active.is_some() })); }
    }
}

impl<F: Fn(View)> Worker<F> {
    fn on(&self) -> bool { self.cfg.enabled && !self.paused && (self.cfg.check.english || self.cfg.check.german) }

    fn refocus(&mut self) {
        let t = if self.on() { field::focused(self.uia.as_ref(), |e| self.cfg.excludes(e)) } else { None };
        let Some(t) = t else { self.leave(); return };
        let id = t.field.id();
        if self.active.as_ref().is_some_and(|a| !id.is_empty() && a.id == id && a.t.root == t.root) { return; }
        self.leave();
        self.app = t.exe.clone();
        self.active = Some(Active { t, id, text: String::new(), caret: None, cut: (false, false), changed: Instant::now().checked_sub(PAUSE).unwrap_or_else(Instant::now), checked: false, issues: vec![] });
        self.input = 0;
    }

    fn leave(&mut self) {
        self.active = None;
        self.publish();
    }

    fn tick(&mut self) {
        let Some(a) = &mut self.active else { return };
        let now = last_input();
        if now != self.input { self.input = now; self.input_at = Instant::now(); }
        let settling = self.input_at.elapsed() < Duration::from_millis(1600);
        if a.checked && !settling { return; }
        if unsafe { GetForegroundWindow() } != a.t.root { self.leave(); return; }
        let Some(t) = a.t.field.read() else { self.leave(); return };
        a.caret = t.caret;
        if t.text != a.text {
            let (moved, id) = (keep(&a.text, &t.text, &a.issues), a.text.is_empty());
            a.issues = moved;
            a.text = t.text;
            a.cut = t.cut;
            a.changed = if id { Instant::now().checked_sub(PAUSE).unwrap_or_else(Instant::now) } else { Instant::now() };
            a.checked = false;
            a.t.field.reset();
            self.typed += 1;
        }
        // after a finished word the check comes at once, inside a word it waits for a pause
        let before = a.caret.and_then(|c| c.checked_sub(1)).and_then(|c| a.text.chars().nth(c));
        let pause = if before.is_none_or(|c| c.is_alphanumeric()) { PAUSE } else { PAUSE_WORD };
        if !a.checked && a.changed.elapsed() >= pause {
            a.checked = true;
            if a.text.trim().chars().count() < 3 { a.issues.clear(); }
            else if let Some(v) = self.host.check(&a.text, &self.cfg.check) {
                let (from, to) = complete(&a.text, a.cut);
                let old = std::mem::take(&mut a.issues);
                for i in v.into_iter().filter(|i| i.start >= from && i.start + i.len <= to).take(MAX_MARKS) {
                    // the same mistake keeps its id, so its open card stays valid
                    let id = old.iter().find(|(_, o)| *o == i).map(|o| o.0).unwrap_or_else(|| { self.next_id += 1; self.next_id });
                    a.issues.push((id, i));
                }
                a.t.field.reset();
            }
        }
        self.publish();
    }

    fn word(&self, mark: u64) -> Option<String> {
        self.view.marks.iter().find(|m| m.id == mark).map(|m| m.word.clone())
    }

    fn publish(&mut self) {
        let mut v = View { app: self.app.clone(), typed: self.typed, counter: self.cfg.counter, ..View::default() };
        if let Some(a) = &self.active {
            let chars: Vec<char> = a.text.chars().collect();
            v.bounds = a.t.field.bounds();
            v.dpi = a.t.dpi;
            for (id, i) in &a.issues {
                let end = i.start + i.len;
                if end > chars.len() { continue; }
                let word: String = chars[i.start..end].iter().collect();
                if self.ignored.contains(&word) { continue; }
                // still being typed
                if a.changed.elapsed() < UNFINISHED && a.caret == Some(end) && a.caret == Some(chars.len()) { continue; }
                let rects = a.t.field.rects(*id as usize, i.start, i.len, &word).into_iter()
                    .filter(|r| r.left < v.bounds.right && r.right > v.bounds.left && r.bottom <= v.bounds.bottom + 6 && r.top >= v.bounds.top - 6)
                    .map(|r| RECT { left: r.left.max(v.bounds.left), right: r.right.min(v.bounds.right), ..r }).collect();
                v.marks.push(Mark { id: *id, issue: i.clone(), word, rects });
            }
            // the pointer rests on a marked word
            let mut p = POINT::default();
            unsafe { let _ = GetCursorPos(&mut p); }
            if p != self.cursor.0 { self.cursor = (p, Instant::now()); }
            // a pointer left lying on the word while typing goes on doesn't count
            if self.cursor.1.elapsed() >= REST && self.cursor.1 > a.changed {
                v.hover = v.marks.iter().find(|m| m.rects.iter().any(|r| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom + 4)).map(|m| m.id);
            }
        }
        if v != self.view { self.view = v.clone(); (self.show)(v); }
    }

    fn fix(&mut self, mark: u64, fix: &str) {
        let Some(a) = &mut self.active else { return };
        let Some((_, i)) = a.issues.iter().find(|x| x.0 == mark).cloned() else { return };
        if unsafe { GetForegroundWindow() } != a.t.root { return; }
        // the text must still be the one that was marked
        if a.t.field.read().is_none_or(|t| t.text != a.text) { a.checked = false; return; }
        let word: String = a.text.chars().skip(i.start).take(i.len).collect();
        if a.t.field.replace(i.start, &word, fix) { a.issues.retain(|x| x.0 != mark); }
        a.checked = false;
        a.t.field.reset();
        self.input_at = Instant::now();
    }
}
