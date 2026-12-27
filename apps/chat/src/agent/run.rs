//! The agent's own thread: it holds the model's process, asks it, carries out its tool calls and waits for the user
//! where a step needs permission. The window only shows what it reports.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::prompt::{self, Call, Part, Step, Style, Turn};
use super::tools::Hands;
use super::{draw, pictures};
use crate::assist::engine::{Engine, Msg, Place};
use crate::assist::model::{self, B26, B26_EYES, B26_FREE, DRAW, E4B, E4B_EYES, E4B_FREE, Model, QWEN, QWEN_EYES};
use crate::helper;

#[path = "chats.rs"]
mod chats;
use chats::Chat;
pub use chats::as_text;

/// Room for the conversation, in tokens. The model could take more, but long prompts are slow on a laptop.
const CONTEXT: usize = 12288;
/// The same on the graphics card for the coding model, which writes whole programs and thinks before.
const CONTEXT_CODE: usize = 32768;
/// Free memory that Gemma 4 26B needs. Most of its 14 GB stay on the SSD; with less than this it takes minutes per sentence.
const ROOM_LARGE: u64 = 5 << 30;
/// Thoughts count too, and a program needs about 1,000.
const MAX_ANSWER: u32 = 2500;
const MAX_ANSWER_CODE: u32 = 9000;
/// The same while it writes a file: a whole program is longer than any answer should be.
const MAX_FILE: u32 = 8000;
/// The engine reports each part it has read and each word. Silent for this long, it hangs.
const SILENT: Duration = Duration::from_secs(240);
/// Memory of the whole PC that the coding model needs beside the graphics card.
const MEMORY_CODE: u64 = 24 << 30;
/// Free memory for drawing on the processor. With less, the language model is ended first and loaded again afterwards.
const ROOM_DRAW: u64 = 9 << 29;
const MAX_STEPS: usize = 30;
/// How long the model stays loaded after the page was left.
const LINGER: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice { Allow, Deny }

pub enum In {
    /// Starts a download, or stops it.
    Download(Get),
    /// The versions of the models that don't refuse, or the usual ones.
    Uncensored(bool),
    /// The page is on screen (or not any more).
    Shown(bool),
    /// With pictures, as files of any kind that Windows reads.
    Ask(String, Vec<Vec<u8>>),
    Answer(u64, Choice),
    /// Wakes the thread after `stop` was set.
    Stop,
    New,
    /// About chats, projects and notes, see chats.rs.
    Side(Value),
    /// The writing helper loads the model: give the memory back if idle.
    Free,
    Model(model::Step),
    /// How it works from now on. Downloads the larger model if it isn't here.
    Use(Mode),
    Engine(u32, u64, Msg),
    Quit,
}

/// What the page offers to download: the model for `small` and `large`, the part that sees pictures, the one that draws.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Get { Small, Large, Eyes, Draw }
impl Get { pub fn from(s: &str) -> Get { match s { "large" => Get::Large, "eyes" => Get::Eyes, "draw" => Get::Draw, _ => Get::Small } } }

/// Lets a tool wait without missing Stop.
#[derive(Clone, Default)]
pub struct Waiter(pub Arc<AtomicBool>);
impl Waiter {
    pub fn stopped(&self) -> bool { self.0.load(Ordering::Relaxed) }
    /// False: stopped.
    pub fn sleep(&self, ms: u64) -> bool {
        let t = Instant::now();
        while !self.stopped() {
            let left = Duration::from_millis(ms).saturating_sub(t.elapsed());
            if left.is_zero() { return true; }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
        false
    }
}

/// Fast: E4B acts at once. Think: E4B writes down its thoughts before every step. Large: Gemma 4 26B from the SSD. Code:
/// Qwen4 35B, only on the graphics card.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Fast, Think, Large, Code }
impl Mode {
    pub fn from(s: &str) -> Option<Mode> { Some(match s { "fast" => Mode::Fast, "think" => Mode::Think, "large" => Mode::Large, "code" => Mode::Code, _ => return None }) }
    fn name(self) -> &'static str { match self { Mode::Fast => "fast", Mode::Think => "think", Mode::Large => "large", Mode::Code => "code" } }
    fn file() -> std::path::PathBuf { crate::util::data_dir().join("local-ai.txt") }
    /// With whether the uncensored models are on.
    fn load() -> (Mode, bool) {
        let s = std::fs::read_to_string(Mode::file()).unwrap_or_default();
        let mut w = s.split_whitespace();
        (w.next().and_then(Mode::from).unwrap_or(Mode::Think), w.next() == Some("uncensored"))
    }
    fn save(self, uncensored: bool) { let _ = std::fs::write(Mode::file(), format!("{}{}", self.name(), if uncensored { " uncensored" } else { "" })); }
}

/// (free, all of it)
fn memory() -> (u64, u64) {
    #[cfg(test)]
    if std::env::var_os("COSMOS_AGENT_NO_ROOM").is_some() { return (4 << 30, 16 << 30); }
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { (m.ullAvailPhys, m.ullTotalPhys) } else { (u64::MAX, u64::MAX) }
}

/// What the thread tells the window, in order. See `mod.rs` for the messages.
pub struct Out { pub queue: Arc<Mutex<VecDeque<Value>>>, pub wake: Box<dyn Fn() + Send> }
impl Out {
    fn say(&self, v: Value) { self.queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(v); (self.wake)(); }
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum Load { Off, Loading, Preparing, Reading, Ready }

pub struct Worker {
    rx: Receiver<In>,
    tx: Sender<In>,
    out: Out,
    wait: Waiter,
    hands: Hands,
    engine: Option<Engine>,
    generation: u32,
    load: Load,
    next_id: u64,
    /// The request that makes the model read the fixed part of the prompt ahead of time.
    warming: u64,
    /// A question is with the model.
    asking: bool,
    /// The last answer reached its greatest length and has no end.
    cut: bool,
    /// How much of it is read, and when that last changed.
    read: f32,
    moved: Instant,
    head: String,
    turns: Vec<Turn>,
    items: usize,
    chat: Chat,
    /// The model writes something that isn't shown.
    silent: bool,
    shown: bool,
    left_at: Instant,
    download: Option<Arc<AtomicBool>>,
    /// The model that is being downloaded.
    loading: &'static Model,
    mode: Mode,
    uncensored: bool,
    /// The loaded model is an uncensored one.
    free: bool,
    /// The user wants another answer to the same question.
    again: bool,
    /// It was loaded for a chat with pictures: Qualcomm's engine for the smaller models reads none.
    sighted: bool,
    /// The larger model is loaded.
    large: bool,
    /// The coding model is loaded.
    coder: bool,
    /// It didn't work on this graphics card.
    coder_failed: bool,
    /// What computes the loaded model.
    place: Place,
    /// These didn't work, so the processor does it until the next start.
    failed: Vec<Place>,
    /// Why the standard model answers although the larger one was picked.
    hint: &'static str,
    progress: Option<f32>,
    /// Messages that came while waiting for something else.
    later: VecDeque<In>,
    note: String,
    quit: bool,
}

/// How a task ends that the user stopped.
pub const STOPPED: &str = "Stopped.";

/// Changed: another model answers from now on, so the prompt has to be written again.
enum End { Text(String), Stopped, TooLong, Changed, Broken(String) }

/// Does the end of the text repeat what stands there many times already?
fn circles(raw: &str) -> bool {
    let from = raw.char_indices().rev().nth(199).map_or(0, |x| x.0);
    from > 0 && raw.matches(&raw[from..]).count() >= 5
}

impl Worker {
    /// COM must be started on this thread.
    pub fn new(rx: Receiver<In>, tx: Sender<In>, out: Out, wait: Waiter) -> Worker {
        let (mode, uncensored) = Mode::load();
        Worker { rx, tx, out, hands: Hands::new(wait.clone()), wait, engine: None, generation: 0, load: Load::Off, next_id: 0, warming: 0, read: 0.0, moved: Instant::now(), head: String::new(), turns: vec![], items: 0, chat: Chat::new(""), silent: false, shown: false, left_at: Instant::now(),
            download: None, loading: &E4B, mode, uncensored, free: false, again: false, sighted: false, large: false, coder: false, coder_failed: false, place: Place::Processor, failed: vec![], asking: false, cut: false, hint: "", progress: None, later: VecDeque::new(), note: String::new(), quit: false }
    }

    pub fn run(&mut self) {
        pictures::tidy();
        self.forget_old_pictures();
        self.equip();
        self.chat_says();
        while !self.quit {
            let m = match self.later.pop_front() {
                Some(m) => m,
                None if self.engine.is_some() && !self.shown => match self.rx.recv_timeout(LINGER.saturating_sub(self.left_at.elapsed())) {
                    Ok(m) => m,
                    // what it reads the first time is kept for all later starts, so let it finish
                    Err(RecvTimeoutError::Timeout) if matches!(self.load, Load::Preparing | Load::Reading) && self.moved.elapsed() < LINGER => { self.left_at = Instant::now(); continue; }
                    Err(RecvTimeoutError::Timeout) => { self.unload(); continue; }
                    Err(_) => break,
                },
                None => match self.rx.recv() { Ok(m) => m, Err(_) => break },
            };
            self.handle(m);
        }
        if let Some(s) = &self.download { s.store(true, Ordering::Relaxed); }
    }

    fn handle(&mut self, m: In) {
        match m {
            In::Shown(on) => {
                self.shown = on;
                if on { self.wake(); self.status(); } else { self.left_at = Instant::now(); }
            }
            In::Ask(t, p) => self.question(t, p),
            In::New => { let p = self.chat.project.clone(); self.new_chat(&p); }
            In::Side(v) => self.side(v),
            In::Download(g) => { let m = match g { Get::Small => self.small_model(), Get::Large => self.large_model(), Get::Eyes => self.eyes(), Get::Draw => &DRAW }; self.start_download(m) }
            In::Uncensored(on) => {
                self.uncensored = on;
                self.mode.save(on);
                self.again();
            }
            In::Use(m) => self.pick(m),
            In::Free => self.unload(),
            In::Model(s) => self.model_step(s),
            In::Engine(g, id, m) => { self.engine_said(g, id, m); }
            In::Quit => self.quit = true,
            In::Answer(..) | In::Stop => {}
        }
    }

    fn small_model(&self) -> &'static Model { if self.uncensored { &E4B_FREE } else { &E4B } }
    fn large_model(&self) -> &'static Model { if self.uncensored { &B26_FREE } else { &B26 } }
    fn style(&self) -> Style { if self.coder { Style::Qwen } else if self.large { Style::GemmaLarge } else { Style::Gemma } }
    fn context(&self) -> usize { if self.coder { CONTEXT_CODE } else { CONTEXT } }
    fn max_answer(&self) -> u32 { if self.coder { MAX_ANSWER_CODE } else { MAX_ANSWER } }
    /// The graphics card's engine is here and hasn't failed.
    fn has_card(&self) -> bool { Place::Card.files().is_some() && !self.failed.contains(&Place::Card) }
    /// The model that the user picked and that isn't one of the smaller ones.
    fn picked(&self) -> Option<&'static Model> { match self.mode { Mode::Large => Some(self.large_model()), Mode::Code => Some(&QWEN), _ => None } }
    /// One of the smaller models is here, if need be the other one.
    fn small_here(&self) -> bool { model::ready() || self.uncensored && E4B_FREE.here() }

    /// The part that sees pictures for the model that answers, or will answer next.
    fn eyes(&self) -> &'static Model {
        let (large, coder) = if self.engine.is_some() { (self.large, self.coder) } else { (self.mode == Mode::Large && self.large_model().here(), self.mode == Mode::Code && QWEN.here() && self.has_card() && !self.coder_failed) };
        if coder { &QWEN_EYES } else if large { &B26_EYES } else { &E4B_EYES }
    }
    /// Something the model still has before it is a picture.
    fn has_pictures(&self) -> bool { self.turns.iter().any(|t| !t.pictures.is_empty() || t.steps.iter().any(|s| !s.pictures.is_empty())) }

    fn status(&self) {
        let (large, eyes) = (self.large_model(), self.eyes());
        let getting = if self.download.is_none() { "" } else if std::ptr::eq(self.loading, &DRAW) { "draw" } else if [&E4B_EYES, &B26_EYES, &QWEN_EYES].iter().any(|m| std::ptr::eq(*m, self.loading)) { "eyes" } else if std::ptr::eq(self.loading, &QWEN) { "code" } else if [&B26, &B26_FREE].iter().any(|m| std::ptr::eq(*m, self.loading)) { "large" } else { "small" };
        let model = if self.small_here() || self.picked().is_some_and(|m| m.here()) { "ready" } else if self.download.is_some() { if self.progress.is_some() { "loading" } else { "checking" } } else if helper::status() & helper::STATUS_LOADING != 0 { "elsewhere" } else { "missing" };
        let load = match self.load { Load::Off => "off", Load::Loading => "loading", Load::Preparing => "preparing", Load::Reading => "reading", Load::Ready => "ready" };
        self.out.say(json!({ "t": "status", "model": model, "progress": self.progress, "begun": model::begun(), "engine": load, "read": self.read, "small": model::only_small(), "note": self.note,
            "mode": self.mode.name(), "large": self.large, "coder": self.coder, "canCode": self.has_card() && memory().1 >= MEMORY_CODE, "hasCode": QWEN.here(), "begunCode": QWEN.begun(), "free": self.free, "uncensored": self.uncensored, "npu": self.place.npu() && self.engine.is_some(), "card": self.place == Place::Card && self.engine.is_some(), "hasCard": self.has_card(), "hasLarge": large.here(), "begunLarge": large.begun(), "hasSmall": if self.uncensored { E4B_FREE.here() } else { model::ready() }, "begunSmall": self.small_model().begun(), "getting": getting, "hint": self.hint,
            "sees": eyes.here(), "eyesSize": eyes.gb(), "begunEyes": eyes.begun(), "canDraw": draw::engine(true).or(draw::engine(false)).is_some(), "draws": DRAW.here(), "drawSize": DRAW.gb(), "begunDraw": DRAW.begun() }));
    }

    fn pick(&mut self, m: Mode) {
        self.mode = m;
        m.save(self.uncensored);
        self.coder_failed = false; // picked again: another try
        if let Some(p) = self.picked().filter(|p| !p.here()) { if self.download.is_none() { self.start_download(p); } return self.status(); }
        self.again();
    }

    /// Another model was picked than the one that is loaded.
    fn again(&mut self) {
        if self.engine.is_some() { self.unload(); }
        if self.shown { self.wake(); }
        self.status();
    }

    // ---------- the model's process ----------

    /// Loads the model if it isn't, and lets it read the fixed part of the prompt.
    fn wake(&mut self) -> bool {
        if self.engine.is_some() { return true; }
        helper::tell(helper::WM_FREE);
        (self.large, self.coder, self.hint) = (self.mode == Mode::Large && self.large_model().here(), false, "");
        if self.mode == Mode::Code && QWEN.here() {
            self.coder = self.has_card() && !self.coder_failed;
            if !self.coder { self.hint = "Qwen4 doesn’t work on this graphics card now"; }
        }
        if self.large && self.small_here() {
            // when memory runs out, Windows writes to the disk all the time and the whole PC crawls
            let t = Instant::now();
            while memory().0 < ROOM_LARGE && t.elapsed() < Duration::from_millis(4000) { std::thread::sleep(Duration::from_millis(100)); } // the helper is just giving its model back
            if memory().0 < ROOM_LARGE { (self.large, self.hint) = (false, "not enough free memory for 26B now"); }
        }
        if !self.large && !self.coder && !self.small_here() { return false; }
        self.free = self.uncensored && !self.coder && (self.large || E4B_FREE.here());
        if self.uncensored && !self.coder && !self.free { self.hint = "the uncensored one isn’t downloaded yet"; }
        let thinks = self.mode != Mode::Fast && !self.large;
        self.head = prompt::head(self.style(), thinks);
        let ctx = self.context().to_string();
        let file = if self.coder { QWEN.path() } else if self.large { self.large_model().path() } else if self.free { E4B_FREE.path() } else { model::file() };
        self.generation += 1;
        let (tx, g) = (self.tx.clone(), self.generation);
        let tell = move |id, m| { let _ = tx.send(In::Engine(g, id, m)); };
        let (big, experts) = (if self.large { "1" } else { "0" }, if self.large { self.large_model().experts().to_string_lossy().into_owned() } else { String::new() });
        let npu = helper::load().unwrap_or_default().npu;
        self.sighted = self.has_pictures();
        let place = [Place::Card, if self.large { Place::NpuShared } else { Place::Npu }].into_iter()
            .find(|p| !self.failed.contains(p) && (npu || !p.npu()) && !(self.sighted && *p == Place::Npu) && p.files().is_some()).unwrap_or_default();
        let mut args: Vec<&str> = match place {
            Place::Npu | Place::Card => vec!["--ctx", &ctx],
            Place::NpuShared | Place::Processor => vec!["--ctx", &ctx, "--small-kv", big, "--from-disk", big, "--experts", &experts],
        };
        // E2B, the smallest one of old versions, has other eyes
        let eyes = Some(if self.coder { &QWEN_EYES } else if self.large { &B26_EYES } else { &E4B_EYES }).filter(|e| e.here() && (self.coder || self.large || self.free || !model::only_small())).map(|e| e.path().to_string_lossy().into_owned()).unwrap_or_default();
        if place != Place::Npu && !eyes.is_empty() { args.extend(["--mmproj", &eyes]); }
        let started = Engine::start(place, &file, &args, tell);
        match started {
            Ok(mut e) => {
                self.place = place;
                self.next_id += 1;
                self.warming = self.next_id;
                e.read_ahead(self.warming, &self.head, &model::state(&file, thinks));
                self.read = 0.0;
                (self.engine, self.load) = (Some(e), Load::Loading);
                self.note.clear();
            }
            Err(_) if place != Place::Processor => { self.gave_up(place); return self.wake(); }
            Err(e) => { self.note = format!("GalaxyAIEngine.exe could not start: {e}"); self.load = Load::Off; }
        }
        self.status();
        self.engine.is_some()
    }

    fn unload(&mut self) {
        if self.engine.is_none() { return; }
        self.generation += 1; // whatever the old one still says is ignored
        self.engine = None;
        self.load = Load::Off;
        self.status();
    }

    /// Messages about loading. Gives back the ones that belong to a request.
    fn engine_said(&mut self, g: u32, id: u64, m: Msg) -> Option<(u64, Msg)> {
        if g != self.generation { return None; }
        match m {
            Msg::Prepare(p) => { (self.load, self.read, self.moved) = (Load::Preparing, p, Instant::now()); self.status(); None }
            Msg::Ready => { self.read = 0.0; (self.load, self.moved) = (Load::Reading, Instant::now()); self.status(); None }
            Msg::Read(p) if id == self.warming => { (self.read, self.moved) = (p, Instant::now()); self.status(); None }
            Msg::Done { .. } if id == self.warming => { self.load = Load::Ready; if !self.asking { self.rests(); } self.status(); None }
            // the NPU or the graphics card gave up: the processor takes over
            Msg::Fatal(_) | Msg::Gone if self.place != Place::Processor && self.engine.is_some() => { self.step_down(); Some((id, Msg::Gone)) }
            Msg::Fatal(_) | Msg::Gone => {
                let why = match m { Msg::Fatal(w) if w == "memory" => "There is not enough free memory for the model. Close some programs and try again.", Msg::Fatal(w) if w == "model" => "The model file can't be read. Delete it in Settings and download it again.", _ => "The AI engine stopped. This can happen when memory runs out." };
                if self.engine.is_some() { self.engine = None; self.load = Load::Off; self.note = why.into(); self.status(); }
                Some((id, Msg::Gone))
            }
            m if id == self.warming => { let _ = m; None }
            m => Some((id, m)),
        }
    }

    /// The coding model may only be too large for the card, so the smaller ones still try it.
    fn gave_up(&mut self, place: Place) { if self.coder { self.coder_failed = true; } else { self.failed.push(place); } }

    /// Goes on without the NPU or the graphics card.
    fn step_down(&mut self) {
        self.gave_up(self.place);
        self.unload();
        self.wake();
    }

    /// Nothing is being asked: a restart of the PC from now on isn't the NPU's doing.
    fn rests(&mut self) { if let Some(e) = &mut self.engine { e.rests(); } }

    fn start_download(&mut self, which: &'static Model) {
        // the same button stops it; what is there is kept for next time
        if let Some(s) = self.download.take() { s.store(true, Ordering::Relaxed); return self.status(); }
        if which.here() { return self.status(); }
        self.loading = which;
        let stop = Arc::new(AtomicBool::new(false));
        (self.download, self.progress) = (Some(stop.clone()), Some(0.0));
        self.note.clear();
        let tx = self.tx.clone();
        std::thread::spawn(move || model::download(which, stop, |s| { let _ = tx.send(In::Model(s)); }));
        self.status();
    }

    fn model_step(&mut self, s: model::Step) {
        if self.download.is_none() { return; }
        match s {
            model::Step::Progress(p) => { if self.progress.is_some_and(|o| (o - p).abs() < 0.001) { return; } self.progress = Some(p); }
            model::Step::Checking => self.progress = None,
            model::Step::Done => {
                self.download = None;
                let extra = [&E4B_EYES, &B26_EYES, &QWEN_EYES, &DRAW].iter().any(|m| std::ptr::eq(*m, self.loading));
                // it only looks for the part that sees when it starts
                if extra { if !std::ptr::eq(self.loading, &DRAW) { self.unload(); } }
                else if self.mode == Mode::Large && !self.large || self.mode == Mode::Code && !self.coder || self.uncensored && !self.free { self.unload(); }
                if self.shown { self.wake(); }
            }
            model::Step::Failed(why) => { self.download = None; self.note = why; }
        }
        self.status();
    }

    // ---------- a question ----------

    fn add(&mut self, item: Value) -> usize { self.logged(None, &item); self.out.say(json!({ "t": "add", "item": item })); self.items += 1; self.items - 1 }
    fn set(&mut self, i: usize, item: Value) { self.logged(Some(i), &item); self.out.say(json!({ "t": "set", "i": i, "item": item })); }

    fn question(&mut self, text: String, given: Vec<Vec<u8>>) {
        let mut text = text.trim().to_string();
        if text.is_empty() && given.is_empty() { return; }
        let (mut kept, mut shown, mut failed) = (vec![], vec![], None);
        for b in given.iter().take(pictures::MAX) { match pictures::keep_bytes(&self.chat.id, b) { Ok((p, v)) => { kept.push(p); shown.push(v); } Err(e) => failed = Some(e) } }
        self.add(if shown.is_empty() { json!({ "k": "user", "text": text }) } else { json!({ "k": "user", "text": text, "pics": shown }) });
        if let Some(e) = failed { self.add(json!({ "k": "error", "text": e })); }
        if text.is_empty() && kept.is_empty() { return self.out.say(json!({ "t": "busy", "on": false })); }
        if text.is_empty() { text = "What is in this picture?".into(); }
        self.out.say(json!({ "t": "busy", "on": true }));
        self.wait.0.store(false, Ordering::Relaxed);
        self.hands.new_task(&text);
        self.note.clear();
        if !kept.is_empty() { self.hands.saw_picture(); }
        self.answer_to(Turn { user: text, pictures: kept, ..Default::default() });
    }

    /// Works on a question that is on the page already.
    fn answer_to(&mut self, turn: Turn) {
        self.turns.push(turn);
        self.work();
        self.again = false;
        self.save_chat();
        self.wait.0.store(false, Ordering::Relaxed);
        if !self.shown { self.left_at = Instant::now(); }
        self.out.say(json!({ "t": "busy", "on": false }));
    }

    fn turn(&mut self) -> &mut Turn { self.turns.last_mut().expect("a question is being worked on") }

    /// A closing line of our own, which the model also sees as its answer later.
    fn finish(&mut self, text: &str, kind: &str) {
        self.add(json!({ "k": kind, "text": text }));
        self.turn().answer = text.into();
    }

    fn work(&mut self) {
        let (mut denied, mut bad, mut squeezed) = (0, 0, false);
        while self.turn().steps.len() < MAX_STEPS {
            if self.wait.stopped() { return self.finish(STOPPED, "note"); }
            // back to the NPU, but not loaded again where another engine would only do the same as this one
            let back = self.sighted && self.place == Place::Processor && !self.large && !self.failed.contains(&Place::Npu) && Place::Npu.files().is_some() && helper::load().unwrap_or_default().npu;
            if self.place == Place::Npu && self.has_pictures() || back && !self.has_pictures() { self.unload(); }
            self.wake(); // before the prompt is written: it has to be in the form of the model that then answers
            if !squeezed { self.make_room(); }
            if self.wait.stopped() { return self.finish(STOPPED, "note"); }
            let room = self.room();
            prompt::fit(&mut self.turns, if squeezed { room / 2 } else { room });
            let mut parts = prompt::build(self.style(), &self.head, &self.chat.about, &self.turns);
            // made ready after `fit`, which can drop some; and another model may answer now, which has no part that sees
            let sees = self.eyes().here();
            for p in &mut parts { if matches!(p, Part::Picture(f) if !sees || !pictures::ready(f)) { *p = Part::Text("[A picture that you can't see now]".into()); } }
            let (raw, item) = match self.generate(&parts) {
                (End::Text(t), i) => (t, i),
                (End::Stopped, _) => return self.finish(STOPPED, "note"),
                (End::Changed, _) => continue,
                (End::TooLong, _) if !squeezed => { squeezed = true; continue; }
                (End::TooLong, _) => return self.finish("This is too long for the model. Start a new chat or ask for less at once.", "error"),
                (End::Broken(why), _) => return self.finish(&why, "error"),
            };
            let (say, call) = match prompt::parse(self.style(), &raw) {
                Ok(x) => x,
                Err(_) if bad < 2 => {
                    bad += 1;
                    if self.cut { self.add(json!({ "k": "step", "icon": "note", "state": "error", "text": "That got too long, it tries smaller steps", "detail": "" })); }
                    let r = if self.cut { "The call was too long and has no end. Do it in several smaller steps." } else { "The call couldn't be read. Call one tool in the right form." }.to_string(); self.turn().steps.push(Step { thought: String::new(), say: String::new(), call: Call { name: "error".into(), args: vec![] }, result: r, pictures: vec![] });
                    continue;
                }
                Err(_) => return self.finish("The model got stuck. Please ask in other words, or in smaller steps.", "error"),
            };
            let Some(call) = call else {
                if say.is_empty() && self.cut { return self.finish("The model thought about this for too long without an answer. Please ask for a smaller part of it.", "error"); }
                if say.is_empty() {
                    if self.coder && bad < 2 { bad += 1; continue; } // its words are drawn by lot, so the next try is another one
                    // it often says nothing after the last step
                    return if self.turn().steps.is_empty() { self.finish("The model had no answer. Please ask in other words.", "error") } else { self.finish("Done.", "ai") };
                }
                if let Some(i) = item { self.set(i, json!({ "k": "ai", "text": say })); }
                self.turn().answer = say;
                if self.cut { self.add(json!({ "k": "note", "text": "The answer was too long and ends here. Write “go on” for the rest." })); }
                return;
            };
            // the same call with the same result over and over
            let again = self.turn().steps.iter().rev().take_while(|s| s.call == call).count();
            if again >= 3 { return self.finish("I'm not getting any further with this, so I stopped.", "ai"); }
            let mut seen = vec![];
            let result = match prompt::check(&call).and_then(|_| self.has_part(&call)).and_then(|_| self.hands.plan(&call).map_err(|e| self.in_front(&call).unwrap_or(e))) {
                Err(e) => { self.add(json!({ "k": "step", "icon": "note", "state": "error", "text": format!("{} didn't work", call.name.replace('_', " ")), "detail": e })); format!("Error: {e}") }
                Ok(plan) => {
                    let step = |state: &str, detail: &str| json!({ "k": "step", "icon": plan.icon, "text": plan.text, "state": state, "detail": detail });
                    let i = self.add(step(if plan.ask.is_some() { "asking" } else { "running" }, ""));
                    let mut allowed = true;
                    if let Some(ask) = &plan.ask {
                        match self.permission(ask) {
                            None => { self.set(i, step("denied", "")); return self.finish(STOPPED, "note"); }
                            Some(Choice::Deny) => allowed = false,
                            Some(Choice::Allow) => { self.hands.allowed |= ask.whole_chat; self.set(i, step("running", "")); }
                        }
                    }
                    if !allowed {
                        self.set(i, step("denied", ""));
                        denied += 1;
                        if denied >= 2 { return self.finish("Okay, I won't do that.", "ai"); }
                        "The user did not allow this step. Don't try it again in another way. Say what is left to do.".into()
                    } else {
                        let mut shown = Value::Null;
                        let mut r = if call.name == "create_picture" { self.create_picture(&call).map(|(r, v)| { shown = json!([v]); r }) } else { self.hands.run(&call, &self.wait) };
                        if let Some(p) = self.hands.look_at.take() { match pictures::keep_file(&self.chat.id, &p) { Ok((kept, v)) => { seen.push(kept); shown = json!([v]); } Err(e) => r = Err(e) } }
                        let step = |state: &str, detail: &str| { let mut s = step(state, detail); if !shown.is_null() { s["pics"] = shown.clone(); } s };
                        if self.wait.stopped() { self.set(i, step("denied", "")); return self.finish(STOPPED, "note"); }
                        match r { Ok(r) => { self.set(i, step("done", &r)); r } Err(e) => { self.set(i, step("error", &e)); format!("Error: {e}") } }
                    }
                }
            };
            let result = if again >= 1 && self.turn().steps.last().is_some_and(|s| s.result == result) { format!("{result}\n(The same as before. Try something else, or tell the user that it doesn't work.)") } else { result };
            let thought = prompt::thought(self.style(), &raw).0.into();
            self.turn().steps.push(Step { thought, say, call, result, pictures: seen });
        }
        self.finish("This took too many steps, so I stopped. Please ask for a smaller part of it.", "ai");
    }

    /// The model asked for a file, but means the picture that the user has just added.
    fn in_front(&self, call: &Call) -> Option<String> {
        (call.name == "open_picture" && self.turns.last().is_some_and(|t| !t.pictures.is_empty())).then(|| "This file isn't there. The user's picture is in the message itself, and you see it already: answer now, without a tool.".into())
    }

    /// Asks the model; its text appears while it is written. Also gives the number of the item it is shown in.
    fn generate(&mut self, parts: &[Part]) -> (End, Option<usize>) {
        let mut item = None;
        loop {
            self.asking = true;
            let style = self.style();
            let end = self.try_generate(parts, &mut item);
            self.asking = false;
            if self.load == Load::Ready { self.rests(); }
            // once more on the processor, in the same place
            let Some(end) = end else {
                if let Some(i) = item { self.set(i, json!({ "k": "ai", "text": "" })); }
                if self.style() != style { return (End::Changed, item); }
                continue;
            };
            return (end, item);
        }
    }

    /// None: the NPU or the graphics card gave up, and the processor's engine is loading.
    fn try_generate(&mut self, parts: &[Part], item: &mut Option<usize>) -> Option<End> {
        if !self.wake() { let why = if self.note.is_empty() { "The model isn't downloaded yet.".into() } else { self.note.clone() }; return Some(End::Broken(why)); }
        self.next_id += 1;
        let id = self.next_id;
        let (style, most) = (self.style(), self.max_answer());
        let wire: Vec<Value> = parts.iter().map(Part::wire).collect();
        // its makers advise against always taking the likeliest word: it can go round in circles while it thinks
        let temp = if self.coder { 1.0 } else if self.again { 0.8 } else { 0.0 };
        if !self.engine.as_mut().is_some_and(|e| e.ask_parts(id, &wire, style.call_end(), most.max(MAX_FILE), temp)) {
            if self.place != Place::Processor { self.step_down(); return None; }
            self.unload();
            return Some(End::Broken("The AI engine stopped. Please try again.".into()));
        }
        let special = self.place != Place::Processor;
        let (mut raw, mut seen, mut cancelled) = (String::new(), 0, false);
        let (mut words, mut long, mut said, mut heard) = (0, false, None, Instant::now());
        loop {
            if self.wait.stopped() && !cancelled { cancelled = true; if let Some(e) = &mut self.engine { e.cancel(id); if self.load != Load::Ready { e.cancel(self.warming); } } }
            let m = match self.rx.recv_timeout(Duration::from_secs(5)) {
                Ok(m) => m,
                Err(RecvTimeoutError::Disconnected) => return Some(End::Stopped),
                Err(RecvTimeoutError::Timeout) => {
                    if !matches!(self.load, Load::Reading | Load::Ready) { heard = Instant::now(); } // loading has no steps
                    if heard.elapsed() < SILENT { continue; }
                    if self.wait.stopped() { self.unload(); return Some(End::Stopped); }
                    if special { self.step_down(); return None; }
                    self.unload();
                    return Some(End::Broken("The AI engine stood still, so I ended it. Please try again.".into()));
                }
            };
            if matches!(m, In::Engine(..)) { heard = Instant::now(); }
            let In::Engine(g, mid, m) = m else {
                match m { In::Quit => { self.quit = true; return Some(End::Stopped); } In::Stop | In::Answer(..) => {} In::Shown(on) => { self.shown = on; if on { self.status(); } } In::Free => {} m => self.later.push_back(m) }
                continue;
            };
            let Some((mid, m)) = self.engine_said(g, mid, m) else { continue };
            match m {
                Msg::Gone if special => return if self.wait.stopped() { Some(End::Stopped) } else { None },
                Msg::Gone => return Some(End::Broken(self.note.clone())),
                _ if mid != id => {}
                Msg::Text(t) => {
                    raw.push_str(&t);
                    words += 1;
                    let file = prompt::writes(style, &raw);
                    // too long, or it goes round in circles
                    if !long && !cancelled && (words >= most && file.is_none() || words % 200 == 0 && circles(&raw)) { long = true; if let Some(e) = &mut self.engine { e.cancel(id); } }
                    if !self.silent {
                        let now = file.map_or_else(|| if words < 50 { "Thinking…".into() } else { format!("Thinking… {} words", words / 10 * 10) }, |(name, lines)| if lines < 2 { format!("Writing {name}…") } else { format!("Writing {name}… {lines} lines") });
                        if said.as_ref() != Some(&now) { self.out.say(json!({ "t": "doing", "text": now })); said = Some(now); }
                    }
                    let s = prompt::shown(style, &raw);
                    if !self.silent && s.len() > seen && !s.trim().is_empty() {
                        let new = s[seen..].to_string();
                        seen = s.len();
                        match *item { None => *item = Some(self.add(json!({ "k": "ai", "text": new }))), Some(i) => { self.log_more(i, &new); self.out.say(json!({ "t": "more", "i": i, "text": new })) } }
                    }
                }
                Msg::Read(p) => self.out.say(json!({ "t": "reading", "p": p })),
                Msg::Done { ref why, .. } if why == "error" && special => { self.step_down(); return None; }
                Msg::Done { why, .. } => { self.cut = why == "length" || long; return Some(match why.as_str() {
                    "cancel" if long && !self.wait.stopped() => End::Text(raw),
                    "cancel" => End::Stopped,
                    "long" => End::TooLong,
                    "picture" => { self.no_pictures(); End::Broken("The model couldn’t read the picture. Please try another one.".into()) }
                    "error" => End::Broken("The AI engine couldn't finish this. Please try again.".into()),
                    _ => End::Text(raw),
                }) }
                _ => {}
            }
        }
    }

    /// Without them the chat can go on.
    fn no_pictures(&mut self) { for t in &mut self.turns { t.pictures.clear(); for s in &mut t.steps { s.pictures.clear(); } } }

    /// Pictures need something more than the language model. If it isn't here, the page offers it.
    fn has_part(&mut self, c: &Call) -> Result<(), String> {
        let (what, text) = match c.name.as_str() {
            "open_picture" if !self.eyes().here() => ("eyes", "To see pictures, the model needs one more file. Get it under Model, Pictures."),
            "create_picture" if draw::engine(true).or(draw::engine(false)).is_none() => return Err("This PC can't draw pictures. Tell the user.".into()),
            "create_picture" if !DRAW.here() => ("draw", "To draw pictures, Cosmos AI needs one more model. Get it under Model, Pictures."),
            _ => return Ok(()),
        };
        self.add(json!({ "k": "get", "what": what, "text": text }));
        Err("The part for this isn't downloaded yet. The user sees a button for it in the chat. Say only that they can press it and then ask again.".into())
    }

    /// Draws, and says where the picture is and how the page shows it.
    fn create_picture(&mut self, c: &Call) -> Result<(String, Value), String> {
        let text = c.arg("description").trim().to_string();
        let mut card = draw::engine(true).is_some() && !self.failed.contains(&Place::Card);
        let raw = std::env::temp_dir().join(format!("cosmos-picture-{}.ppm", std::process::id()));
        let r = loop {
            // the language model fills most of a graphics card
            if card || memory().0 < ROOM_DRAW { self.unload(); }
            let t = Instant::now();
            while !card && memory().0 < ROOM_DRAW && t.elapsed() < Duration::from_secs(4) { std::thread::sleep(Duration::from_millis(100)); }
            self.out.say(json!({ "t": "doing", "text": "Drawing…" }));
            let (out, wait) = (&self.out, self.wait.clone());
            let r = draw::draw(card, &text, draw::size(c.arg("shape"), card), &raw, &wait, |p| out.say(json!({ "t": "doing", "text": format!("Drawing… {:.0} %", p * 100.0) })));
            if card && matches!(r, Err(draw::Fail::Broken | draw::Fail::Memory)) && draw::engine(false).is_some() { card = false; continue; }
            break r;
        };
        let done = match r {
            Ok(()) => {
                let to = self.hands.new_picture(&draw::name(c.arg("name"), &text));
                pictures::finished(&self.chat.id, &raw, &to).map(|v| (format!("The picture is done, and the user sees it in the chat. It is saved as {}.", to.display()), v))
            }
            Err(draw::Fail::Stopped) => Err(STOPPED.into()),
            Err(draw::Fail::Memory) => Err("There is not enough free memory for drawing. The user can close some programs.".into()),
            Err(draw::Fail::Broken) => Err("The drawing engine stopped.".into()),
        };
        let _ = std::fs::remove_file(raw);
        done
    }

    /// Shows the question and waits. None: stopped.
    fn permission(&mut self, ask: &super::tools::Ask) -> Option<Choice> {
        self.next_id += 1;
        let id = self.next_id;
        self.out.say(json!({ "t": "ask", "id": id, "title": ask.title, "detail": ask.detail }));
        let answer = loop {
            if self.wait.stopped() { break None; }
            match self.rx.recv() {
                Ok(In::Answer(i, c)) if i == id => break Some(c),
                Ok(In::Quit) | Err(_) => { self.quit = true; break None; }
                Ok(In::Shown(on)) => { self.shown = on; if on { self.status(); } }
                Ok(In::Engine(g, i, m)) => { self.engine_said(g, i, m); }
                Ok(In::Answer(..) | In::Stop | In::Free) => {}
                Ok(m) => self.later.push_back(m),
            }
        };
        self.out.say(json!({ "t": "asked" }));
        answer
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn notices_circles() {
        let code: String = (0..120).map(|i| format!("  list.Children.Add(Row(\"Item {i}\", Icon.Delete)); // für {i}\n")).collect();
        assert!(!super::circles(&code) && !super::circles("short"));
        assert!(super::circles(&format!("{code}{}", "I should check the list again. ".repeat(60))));
    }
}
