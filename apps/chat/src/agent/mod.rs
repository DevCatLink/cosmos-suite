//! The local AI in the main window: a chat with the model on this PC, which can also use the PC with a set of tools.
//!
//! - `page.rs`: the chat page, our own HTML like Settings (never claude.ai)
//! - `run.rs`: its thread, with the model's process and the steps of a task
//! - `prompt.rs`: how the model is asked and how its tool calls are read
//! - `tools.rs`, `screen.rs`: what the tools do
//! - `programs.rs`: getting programs through winget, and using command line tools from there
//! - `compile.rs`: makes a program (.exe) out of C# files the model wrote
//! - `pictures.rs`, `draw.rs`: pictures in the chat for models that see them, and drawing new ones
//! - `web.rs`: searching the internet and reading its pages
//! - `sight.rs`: reads a window from a picture when the program doesn't say what is in it
//! - `rules.rs`: what needs the user's permission and what is off limits
//! - `nowbar.rs`: the current step in Cosmos Taskbar's Now Bar while other programs are in front
//! - `chats.rs`, `side.rs`: chats that are kept, projects, notes, summaries, and the list at the side of the page
//! - `folders.rs`, `more.rs`: connected folders, and the tools for them and for the notes
//! - `ask.rs`, `field.rs`: the small window of the Copilot key, and the text box in it
//! - `panel.rs`: the small window that asks, and shows the step when there is no Now Bar to see
//!
//! Only search words and the addresses of web pages leave the PC, and the user can switch that off. Chats are saved on this PC (`../local`), and go to the user's other PCs only if they connect them.
#[path = "../../../common/brightness/brightness.rs"]
mod brightness;
mod charts;
pub mod ask;
mod compile;
mod draw;
mod field;
mod find;
mod folders;
pub mod nowbar;
pub mod page;
pub mod panel;
mod pictures;
mod programs;
pub mod prompt;
mod rules;
mod run;
mod screen;
mod sight;
pub mod side;
mod tools;
mod web;

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{App, Page};
use ask::{AskWindow, Part, Question, View};
use nowbar::NowBar;
use panel::{Panel, Press, Show};
use run::{Choice, In, Mode, Out, Waiter, Worker};

/// Posted by the agent's thread: there is something to fetch.
pub const WM_AGENT: u32 = WM_APP + 2;

pub struct Agent {
    tx: Sender<In>,
    stop: Waiter,
    queue: Arc<Mutex<VecDeque<Value>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// The chat as the page shows it: questions, answers and steps.
    items: Vec<Value>,
    /// Which chat it is, see `side.rs`.
    chat: Value,
    status: Value,
    /// The question the user has to answer now.
    /// How much of the question or the last result the model has read, while it reads.
    reading: Option<f32>,
    /// What it writes at the moment.
    doing: Option<String>,
    ask: Option<Value>,
    busy: bool,
    panel: Option<Panel>,
    now: NowBar,
    /// The closing words for someone in another program, and until when they stay.
    done: Option<(String, Instant)>,
}

/// How long the chat of the small window is kept when the main window was never opened.
const STAYS: u32 = 10 * 60 * 1000;

fn icon(name: &str) -> &'static str {
    match name { "look" => "\u{E7B3}", "click" => "\u{E962}", "type" => "\u{E765}", "file" => "\u{E7C3}", "folder" => "\u{E8B7}", "find" => "\u{E721}", "web" => "\u{E774}", "delete" => "\u{E74D}", "close" => "\u{E711}", "sum" => "\u{E8EF}", "get" => "\u{E896}", "build" => "\u{E90F}", "picture" => "\u{E8B9}", "chart" => "\u{E9D2}", "note" => "\u{E7BA}", "keep" => "\u{E70B}", _ => "\u{E71D}" }
}

/// How far a picture is: "Drawing… 40 %".
fn drawn(doing: &str) -> Option<f32> { doing.strip_prefix("Drawing… ")?.strip_suffix(" %")?.parse::<f32>().ok().map(|p| p / 100.0) }

impl Agent {
    fn start(hwnd: HWND) -> Agent {
        let (tx, rx) = channel();
        let (stop, queue) = (Waiter::default(), Arc::new(Mutex::new(VecDeque::new())));
        let (tx2, stop2, queue2, h) = (tx.clone(), stop.clone(), queue.clone(), hwnd.0 as isize);
        let thread = std::thread::Builder::new().name("agent".into()).spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let wake = Box::new(move || unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_AGENT, WPARAM(0), LPARAM(0)); });
            crate::assist::npu::check_restart();
            Worker::new(rx, tx2, Out { queue: queue2, wake }, stop2).run();
        }).ok();
        Agent { tx, stop, queue, thread, items: vec![], chat: Value::Null, status: json!({ "model": "ready", "engine": "off" }), reading: None, doing: None, ask: None, busy: false, panel: None, now: NowBar::default(), done: None }
    }

    fn tell(&self, m: In) { let _ = self.tx.send(m); }
    fn stop(&self) { self.stop.0.store(true, Ordering::Relaxed); self.tell(In::Stop); }

    /// Ends the model's process with the window.
    pub fn quit(&mut self) {
        self.stop();
        self.tell(In::Quit);
        self.panel = None;
        self.now.clear();
        if let Some(t) = self.thread.take() {
            for _ in 0..100 { if t.is_finished() { let _ = t.join(); return; } std::thread::sleep(std::time::Duration::from_millis(20)); }
        }
    }

    fn apply(&mut self, v: &Value) {
        let i = v["i"].as_u64().unwrap_or(0) as usize;
        // everything but the status is a sign that it goes on after reading
        if v["t"] != "status" { self.reading = (v["t"] == "reading").then(|| v["p"].as_f64().unwrap_or(0.0) as f32).filter(|p| *p < 1.0); }
        if !matches!(v["t"].as_str(), Some("status" | "doing")) { self.doing = None; }
        match v["t"].as_str().unwrap_or("") {
            "add" => self.items.push(v["item"].clone()),
            "set" => if let Some(x) = self.items.get_mut(i) { *x = v["item"].clone(); },
            "more" => if let Some(x) = self.items.get_mut(i) { x["text"] = format!("{}{}", x["text"].as_str().unwrap_or(""), v["text"].as_str().unwrap_or("")).into(); },
            "doing" => self.doing = Some(v["text"].as_str().unwrap_or("").into()),
            "clear" => self.items.clear(),
            "cut" => self.items.truncate(v["n"].as_u64().unwrap_or(0) as usize),
            "load" => self.items = v["items"].as_array().cloned().unwrap_or_default(),
            "chat" => self.chat = v.clone(),
            "status" => self.status = v.clone(),
            "busy" => { self.busy = v["on"] == true; if !self.busy { self.ask = None; } }
            "ask" => self.ask = Some(v.clone()),
            "asked" => self.ask = None,
            _ => {}
        }
    }

    /// The user's answer to the question on screen; an old one is ignored.
    fn answer(&mut self, id: u64, c: Choice) {
        if self.ask.as_ref().is_some_and(|a| a["id"] == id) { self.ask = None; self.tell(In::Answer(id, c)); }
    }

    /// For the small window: the last question and what came of it.
    fn view(&self) -> View {
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        let st = &self.status;
        let from = self.items.iter().rposition(|i| i["k"] == "user");
        let parts = self.items[from.map_or(0, |i| i + 1)..].iter().map(|i| match i["k"].as_str() {
            Some("step") => {
                let bad = i["state"] == "error";
                let state = match i["state"].as_str() { Some("running") => "…", Some("asking") => "Waiting for you", Some("denied") => "Not done", Some("error") => "Didn’t work", _ => "Done" };
                Part::Step { icon: icon(i["icon"].as_str().unwrap_or("")), text: s(&i["text"]), state, bad }
            }
            Some("ai") => Part::Answer(s(&i["text"])),
            k => Part::Note { text: s(&i["text"]), bad: k == Some("error") },
        }).collect::<Vec<_>>();
        let (note, engine) = (s(&st["note"]), st["engine"].as_str().unwrap_or("off"));
        let read = st["read"].as_f64().unwrap_or(0.0) as f32;
        let model = if st["coder"] == true { "Qwen4 35B" } else if st["large"] == true { "Gemma 4 26B" } else if st["mode"] == "fast" { "Fast" } else { "Thinks first" };
        let state = match engine {
            _ if !note.is_empty() => note.clone(),
            _ if st["model"] != "ready" => String::new(),
            "loading" => format!("{model} · loading…"),
            "preparing" => format!("{model} · preparing, only once: {:.0} %", read * 100.0),
            "reading" => format!("{model} · getting ready, {:.0} %", read * 100.0),
            _ if st["npu"] == true => format!("{model} · on the NPU"),
            _ if st["card"] == true => format!("{model} · on the graphics card"),
            _ => model.into(),
        };
        let wait = (self.busy && self.ask.is_none() && !matches!(parts.last(), Some(Part::Answer(_)))).then(|| match engine {
            "loading" => ("Loading the model…".into(), None),
            "preparing" => ("Preparing Large, only once…".into(), Some(read)),
            "reading" => ("Getting ready, only this first time…".into(), Some(read)),
            _ => match self.reading { Some(p) => ("Reading…".into(), Some(p)), None => (self.doing.clone().unwrap_or("Thinking…".into()), None) },
        });
        let ask = self.ask.as_ref().map(|q| Question { id: q["id"].as_u64().unwrap_or(0), title: s(&q["title"]), detail: s(&q["detail"]) });
        View { question: from.map_or(String::new(), |i| s(&self.items[i]["text"])), parts, ask, busy: self.busy, wait, state, bad: !note.is_empty(), ready: st["model"] == "ready" }
    }

    fn last(&self, kinds: &[&str]) -> Option<&Value> { self.items.iter().rev().find(|i| kinds.iter().any(|k| i["k"] == *k)) }
}

impl App {
    /// The page was opened or left, or the window was minimised or restored.
    pub fn agent_shown(&mut self) {
        let on = self.page == Page::Agent && !self.minimized && self.hidden.is_none() || self.asking();
        if self.agent.is_none() && on { self.agent = Some(Agent::start(self.hwnd)); }
        if on == self.agent_on { return; }
        self.agent_on = on;
        if let Some(a) = &self.agent { a.tell(In::Shown(on)); }
        self.agent_panel();
    }

    /// The small window is open.
    fn asking(&self) -> bool { self.ask.as_ref().is_some_and(|a| a.visible()) }

    /// The Copilot key: opens the small window, or closes it.
    pub fn ask_toggle(&mut self) {
        if self.asking() { return self.ask_close(); }
        if self.ask.is_none() { self.ask = AskWindow::new(self.hwnd); }
        if self.agent.is_none() { self.agent = Some(Agent::start(self.hwnd)); }
        let pal = crate::theme::load_suite().pal();
        let (Some(w), Some(a)) = (self.ask.as_mut(), self.agent.as_mut()) else { return self.agent_front() };
        a.done = None;
        w.open(a.view(), pal);
        unsafe { let _ = KillTimer(Some(self.hwnd), crate::app::TIMER_LEFT); }
        self.agent_shown();
        self.agent_panel();
    }

    fn ask_close(&mut self) {
        if let Some(w) = &self.ask { w.close(); }
        self.agent_shown();
        self.agent_panel();
        // the chat stays for a while; without a main window nobody could end the program
        if self.hidden.is_some() { unsafe { SetTimer(Some(self.hwnd), crate::app::TIMER_LEFT, STAYS, None); } }
    }

    /// `update`: a new version waits for it. A download then goes on where it was after the next start.
    pub fn leave_when_idle(&mut self, update: bool) {
        if !update && self.agent.as_ref().is_some_and(|a| a.status["getLarge"] == true || matches!(a.status["model"].as_str(), Some("loading" | "checking"))) { return; }
        if self.asking() || self.agent.as_ref().is_some_and(|a| a.busy || a.done.is_some()) { return; }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), crate::app::TIMER_LEFT);
            if self.hidden.is_some() { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
        }
    }

    /// Shows the chat page in the main window.
    fn agent_front(&mut self) {
        self.set_page(Page::Agent, true);
        unsafe { let _ = PostMessageW(Some(self.hwnd), crate::WM_FRONT, WPARAM(0), LPARAM(0)); }
    }

    /// The writing helper needs the memory.
    pub fn agent_free(&self) { if let Some(a) = &self.agent { a.tell(In::Free); } }

    /// Everything the page shows, for a page that was just opened.
    pub fn push_agent_state(&self) {
        let (Some(w), Some(a)) = (&self.page_web, &self.agent) else { return };
        if self.page != Page::Agent { return; }
        crate::web::post_json(w, &json!({ "t": "all", "items": a.items, "status": a.status, "ask": a.ask, "busy": a.busy, "web": web::allowed(), "pal": crate::settings_page::palette(self.theme.pal()) }).to_string());
        self.push_side();
    }

    /// News from the agent's thread.
    pub fn agent_news(&mut self) {
        let Some(a) = self.agent.as_mut() else { return };
        let was = a.busy;
        let mut chat = false;
        loop {
            let Some(v) = a.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front() else { break };
            a.apply(&v);
            chat |= v["t"] == "chat";
            if self.page == Page::Agent && let Some(w) = &self.page_web { crate::web::post_json(w, &v.to_string()); }
        }
        if was && !a.busy {
            // the user may be in another program: say there how it ended
            let text = a.items.last().and_then(|i| i["text"].as_str()).unwrap_or("Done.").to_string();
            a.done = Some((text, Instant::now() + Duration::from_secs(12)));
        }
        if chat { self.push_side(); }
        self.agent_panel();
    }

    /// Says what the agent does while the chat isn't what the user is looking at: in the Now Bar, or in the small panel
    /// if the Now Bar can't be seen. Questions always get the panel. Called on every change and once a second meanwhile.
    pub fn agent_panel(&mut self) {
        let asking = self.asking();
        let looking = asking || self.window_active && self.agent_on;
        let (hwnd, pal) = (self.hwnd, self.theme.pal());
        let Some(a) = self.agent.as_mut() else { return };
        if asking && let Some(w) = &mut self.ask { w.show(a.view()); }
        if looking || a.busy || a.done.as_ref().is_some_and(|d| d.1 <= Instant::now()) { a.done = None; }
        let show = if looking { None } else if !a.busy { a.done.as_ref().map(|d| Show::Done { text: d.0.clone() }) } else if let Some(q) = &a.ask {
            let s = |k: &str| q[k].as_str().unwrap_or("").to_string();
            Some(Show::Ask { id: q["id"].as_u64().unwrap_or(0), title: s("title"), detail: s("detail") })
        } else {
            let step = a.last(&["step", "user"]).filter(|i| i["k"] == "step").and_then(|i| i["text"].as_str());
            let part = |k: &str| a.status[k].as_f64().unwrap_or(0.0) as f32;
            Some(match a.status["engine"].as_str() {
                Some("loading") => Show::Step { text: "Getting ready…".into(), progress: None },
                Some("preparing" | "reading") => Show::Step { text: "Getting ready…".into(), progress: Some(part("read")) },
                _ => Show::Step { text: a.doing.as_deref().filter(|d| d.starts_with("Writing")).or(step).unwrap_or("Thinking…").into(), progress: a.doing.as_deref().and_then(drawn).or(a.reading) },
            })
        };
        let Some(show) = show else {
            if let Some(p) = &a.panel { p.hide(); }
            a.now.clear();
            unsafe { let _ = KillTimer(Some(hwnd), crate::app::TIMER_AGENT); }
            return;
        };
        a.now.say(&show);
        if a.now.shows_it() && !matches!(show, Show::Ask { .. }) {
            if let Some(p) = &a.panel { p.hide(); }
        } else {
            if a.panel.is_none() { a.panel = Panel::new(hwnd); }
            if let Some(p) = &mut a.panel { p.show(show, pal); }
        }
        unsafe { SetTimer(Some(hwnd), crate::app::TIMER_AGENT, 1000, None); }
    }

    /// A button of the panel or of the Now Bar was pressed.
    pub fn agent_press(&mut self, b: Press) {
        let Some(a) = self.agent.as_mut() else { return };
        match b {
            Press::Allow(id) => a.answer(id, Choice::Allow),
            Press::Deny(id) => a.answer(id, Choice::Deny),
            Press::Stop => if a.busy { a.stop(); },
            Press::Close => a.done = None,
            Press::Open => {
                a.done = None;
                // back to where it was asked
                if self.asked_there { if !self.asking() { self.ask_toggle(); } } else { self.agent_front(); }
                return;
            }
            Press::Sent => if let Some(t) = self.ask.as_mut().and_then(|w| w.sent()) && !a.busy {
                (a.busy, a.reading) = (true, None);
                a.tell(In::Ask(t, vec![]));
                self.asked_there = true;
            },
            Press::Left => return self.ask_close(),
            Press::Full => { self.asked_there = false; self.ask_close(); return self.agent_front(); }
            Press::New => a.tell(In::Side(json!({ "t": "chatNew" }))),
            Press::Copy => if let Some(t) = a.last(&["ai"]).and_then(|i| i["text"].as_str()) { crate::util::copy_text(self.hwnd, t); },
        }
        self.agent_panel();
        self.push_agent_state();
    }

    /// Messages of the chat page.
    pub fn agent_msg(&mut self, v: &Value) {
        let Some(a) = self.agent.as_mut() else { return };
        match v["t"].as_str().unwrap_or("") {
            "ready" => self.push_agent_state(),
            "ask" => if !a.busy {
                a.busy = true;
                self.asked_there = false;
                let given = v["pics"].as_array().into_iter().flatten().filter_map(|p| pictures::from_base64(p.as_str()?)).take(pictures::MAX).collect();
                a.tell(In::Ask(v["text"].as_str().unwrap_or("").chars().take(20_000).collect(), given));
            },
            // only what the chat shows
            "picture" => if let Some(p) = v["path"].as_str().filter(|p| a.items.iter().any(|i| i["pics"].as_array().into_iter().flatten().any(|x| x["path"] == *p))).map(std::path::PathBuf::from) {
                if !p.is_file() || !pictures::is_picture(&p) { self.show_toast("The picture isn’t there any more"); }
                else if v["do"] == "folder" { crate::util::reveal(&p.to_string_lossy()); }
                else { crate::util::open_folder(&p); }
            },
            "stop" => a.stop(),
            "answer" => {
                let c = if v["c"] == "allow" { Choice::Allow } else { Choice::Deny };
                a.answer(v["id"].as_u64().unwrap_or(0), c);
                self.agent_panel();
            }
            "new" => { if a.busy { a.stop(); } a.tell(In::New); }
            "download" => a.tell(In::Download(run::Get::from(v["m"].as_str().unwrap_or("")))),
            "uncensored" => if !a.busy { a.tell(In::Uncensored(v["on"] == true)); },
            "mode" => if !a.busy && let Some(m) = v["m"].as_str().and_then(Mode::from) { a.tell(In::Use(m)); },
            // takes effect at once, also in the middle of a task
            "web" => { web::allow(v["on"] == true); self.push_agent_state(); }
            "copy" => { let ok = crate::util::copy_text(self.hwnd, v["text"].as_str().unwrap_or("")); if ok { self.show_toast("Copied"); } }
            "close" => { self.run_cmd(crate::events::Cmd::Agent); }
            _ => self.side_msg(v),
        }
    }
}

#[cfg(test)]
mod live;
