//! The helper's window: a prompt line, a text box, a row of buttons and the answer. The three text fields are
//! Windows' own edit boxes (spell check, screen readers, input methods and undo work as everywhere); the rest is
//! painted with Direct2D in the suite's look.
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use super::draw::{col, format, text_width, wtext};
use super::copilot;
use super::engine::{Engine, Msg, Place};
use super::helper::{self, *};
use super::local::sync::{self, Service};
use super::select::{self, Source};
use super::tasks::{self, BUTTONS, Request, Task};
use super::theme::{self, Palette};
use super::util::{copy_text, wide};
use super::{model, npu};

static SYNC: std::sync::OnceLock<Service> = std::sync::OnceLock::new();

/// Something arrived in the channel.
const WM_WAKE: u32 = WM_APP + 1;
const HOTKEY_ID: i32 = 1;
/// Win + Shift + F24, which the Copilot key is turned into.
/// F24 (see copilot.rs) alone, with Win, with Shift and with both: the last one is how the key normally arrives.
const COPILOT_ID: i32 = 2;
const COPILOT_MODS: [HOT_KEY_MODIFIERS; 4] = [HOT_KEY_MODIFIERS(0), MOD_WIN, MOD_SHIFT, HOT_KEY_MODIFIERS(MOD_WIN.0 | MOD_SHIFT.0)];
const COPILOT_TIMER: usize = 1;

const PROMPT: usize = 0;
const TEXT: usize = 1;
const ANSWER: usize = 2;

const WIDTH: f32 = 620.0;
const PAD: f32 = 20.0;
const PILL_H: f32 = 36.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Btn { Close, Go, Stop, Task(Task), Insert, Copy, Again, Reuse, Download }

#[derive(Clone, Copy, Default, Debug)]
struct R { x: f32, y: f32, w: f32, h: f32 }
impl R {
    fn has(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
    fn d2d(&self) -> D2D_RECT_F { D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h } }
}

enum Event { Engine(u32, u64, Msg), Model(model::Step) }

#[derive(PartialEq)]
enum ModelState { Missing, Loading(f32), Checking, Ready }

struct Run { id: u64, task: Task, request: Request, source: String, answer: String, stopping: bool }

struct Gfx {
    factory: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    title: IDWriteTextFormat,
    label: IDWriteTextFormat,
    center: IDWriteTextFormat,
    small: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    /// Width of each task button.
    pills: Vec<f32>,
}

struct App {
    hwnd: HWND,
    edits: [HWND; 3],
    gfx: Gfx,
    pal: &'static Palette,
    dpi: f32,
    font: HFONT,
    buttons: Vec<(Btn, R)>,
    boxes: [R; 3],
    status_at: R,
    card: R,
    hover: Option<Btn>,
    pressed: Option<Btn>,
    tracking: bool,
    /// The answer part of the window is open.
    open: bool,
    height: f32,
    from: Option<Source>,
    run: Option<Run>,
    last: Option<(Task, Request, String)>,
    status: String,
    failed: bool,
    engine: Option<Engine>,
    engine_gen: u32,
    engine_ready: bool,
    /// The NPU didn't work since the helper started: the processor does it.
    gave_up: Vec<Place>,
    next_id: u64,
    model: ModelState,
    stop: Arc<AtomicBool>,
    hotkey_ok: bool,
    copilot_ok: bool,
    /// How often the Copilot key was pressed, and how often its hotkey arrived.
    copilot_presses: (u32, u32),
    config: Config,
    tx: mpsc::Sender<Event>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static EVENTS: RefCell<Option<mpsc::Receiver<Event>>> = const { RefCell::new(None) };
    // The edit boxes ask for their colours while the app is in use: these live on their own.
    static BRUSH: Cell<HBRUSH> = const { Cell::new(HBRUSH(std::ptr::null_mut())) };
    /// The box to go back to when the window becomes active again.
    static LAST_FOCUS: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static COLORS: Cell<(u32, u32, u32)> = const { Cell::new((0, 0, 0)) };
}

fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> { APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f))) }

fn bgr(c: u32) -> COLORREF { COLORREF((c & 0xFF) << 16 | c & 0xFF00 | c >> 16 & 0xFF) }

// ------------------------------------------------------------------------------------------------ the edit boxes

fn send(h: HWND, m: u32, w: usize, l: isize) -> isize { unsafe { SendMessageW(h, m, Some(WPARAM(w)), Some(LPARAM(l))) }.0 }

fn get_text(h: HWND) -> String {
    unsafe {
        let mut b = vec![0u16; GetWindowTextLengthW(h).max(0) as usize + 1];
        let n = GetWindowTextW(h, &mut b).max(0) as usize;
        String::from_utf16_lossy(&b[..n]).replace("\r\n", "\n")
    }
}

/// Edit boxes break lines at \r\n only.
fn crlf(s: &str) -> Vec<u16> { wide(&s.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n")) }

fn set_text(h: HWND, s: &str) { let t = crlf(s); unsafe { let _ = SetWindowTextW(h, PCWSTR(t.as_ptr())); } fit_scrollbar(h); }

fn append(h: HWND, s: &str) {
    let t = crlf(s);
    let end = unsafe { GetWindowTextLengthW(h) }.max(0) as usize;
    send(h, EM_SETSEL, end, end as isize);
    send(h, EM_REPLACESEL, 0, t.as_ptr() as isize);
    fit_scrollbar(h);
}

/// The scroll bar is there only while the text is longer than the box.
fn fit_scrollbar(h: HWND) {
    unsafe {
        let mut rc = RECT::default();
        send(h, EM_GETRECT, 0, &mut rc as *mut _ as isize);
        let line = send(h, EM_POSFROMCHAR, send(h, EM_LINEINDEX, 1, 0).max(0) as usize, 0) >> 16 & 0xFFFF;
        let first = send(h, EM_POSFROMCHAR, 0, 0) >> 16 & 0xFFFF;
        let line = ((line as i16 as i32) - (first as i16 as i32)).max(12);
        let need = send(h, EM_GETLINECOUNT, 0, 0) as i32 * line > rc.bottom - rc.top + line / 2;
        let has = GetWindowLongW(h, GWL_STYLE) as u32 & WS_VSCROLL.0 != 0;
        if need != has { let _ = ShowScrollBar(h, SB_VERT, need); }
    }
}

const HINTS: [&str; 3] = ["Ask for a text, or say what to do with the text below", "Text (select it before you press the hotkey, or paste it here)", ""];

extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, which: usize, _: usize) -> LRESULT {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    unsafe {
        match m {
            WM_KEYDOWN => {
                let vk = VIRTUAL_KEY(wp.0 as u16);
                match vk {
                    VK_ESCAPE => { escape(); return LRESULT(0); }
                    VK_TAB => { next_field(which, down(VK_SHIFT)); return LRESULT(0); }
                    // Enter sends the prompt; in the text box it is a new line, and Ctrl+Enter sends
                    VK_RETURN if down(VK_CONTROL) || which == PROMPT && !down(VK_SHIFT) => { press(Btn::Go); return LRESULT(0); }
                    VK_A if down(VK_CONTROL) && !down(VK_MENU) => { send(h, EM_SETSEL, 0, -1); return LRESULT(0); }
                    _ => {}
                }
            }
            // the characters those keys would type
            WM_CHAR if wp.0 == 27 || wp.0 == 9 || wp.0 == 1 || wp.0 == 10 || wp.0 == 13 && which == PROMPT && !down(VK_SHIFT) => return LRESULT(0),
            WM_PAINT if GetWindowTextLengthW(h) == 0 && !HINTS[which].is_empty() => {
                let r = DefSubclassProc(h, m, wp, lp);
                let dc = GetDC(Some(h));
                let old = SelectObject(dc, HGDIOBJ(send(h, WM_GETFONT, 0, 0) as _));
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, bgr(COLORS.get().2));
                let mut rc = RECT::default();
                send(h, EM_GETRECT, 0, &mut rc as *mut _ as isize);
                DrawTextW(dc, &mut wtext(HINTS[which]), &mut rc, DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX);
                SelectObject(dc, old);
                ReleaseDC(Some(h), dc);
                return r;
            }
            _ => {}
        }
        DefSubclassProc(h, m, wp, lp)
    }
}

fn next_field(from: usize, back: bool) {
    with(|a| {
        let n = if a.open && !matches!(a.model, ModelState::Loading(_) | ModelState::Checking | ModelState::Missing) { 3 } else { 2 };
        let to = if back { (from + n - 1) % n } else { (from + 1) % n };
        a.edits[to]
    }).map(|h| unsafe { SetFocus(Some(h)) });
}

// ------------------------------------------------------------------------------------------------ actions

fn escape() {
    if with(|a| a.run.is_some()).unwrap_or(false) { press(Btn::Stop); } else { hide(); }
}

/// Closing the window also ends what is being written and gives the model's memory back.
fn hide() {
    let Some(h) = with(|a| a.hwnd) else { return };
    unsafe { let _ = ShowWindow(h, SW_HIDE); }
    with(|a| a.unload());
}

fn press(b: Btn) {
    match b {
        Btn::Close => hide(),
        Btn::Stop => { with(|a| a.cancel()); }
        Btn::Go => {
            // Enter with a text but without an instruction: check it, the most common wish
            let Some((e, _)) = with(|a| (a.edits, ())) else { return };
            let empty = get_text(e[PROMPT]).trim().is_empty();
            begin(if empty { Task::Fix } else { Task::Ask });
        }
        Btn::Task(t) => begin(t),
        Btn::Again => { with(|a| if let (None, Some((t, r, s))) = (&a.run, a.last.take()) { a.start(t, r, s); }); }
        Btn::Copy => {
            let Some((h, e)) = with(|a| (a.hwnd, a.edits[ANSWER])) else { return };
            let ok = copy_text(h, &crlf_string(&get_text(e)));
            with(|a| a.say(if ok { "Copied" } else { "Another program is using the clipboard. Please try again." }, !ok));
        }
        Btn::Insert => insert(),
        Btn::Reuse => {
            let Some(e) = with(|a| a.edits) else { return };
            set_text(e[TEXT], &get_text(e[ANSWER]));
            set_text(e[PROMPT], "");
            with(|a| { a.status.clear(); a.set_open(false); });
            unsafe { let _ = SetFocus(Some(e[PROMPT])); }
        }
        Btn::Download => { with(|a| a.download()); }
    }
}

fn crlf_string(s: &str) -> String { s.replace('\n', "\r\n") }

fn insert() {
    let Some((h, e, Some(from))) = with(|a| (a.hwnd, a.edits[ANSWER], a.from.filter(|f| f.editable))) else { return };
    if !copy_text(h, &crlf_string(&get_text(e))) { with(|a| a.say("Another program is using the clipboard. Please try again.", true)); return; }
    // our window has to be gone first, or Windows gives the focus to the next one instead
    let ok = select::paste_into(from);
    if ok { hide(); } else {
        with(|a| a.say("The text couldn't be put in there. It is copied: paste it with Ctrl+V.", true));
    }
}

fn begin(task: Task) {
    let Some(e) = with(|a| a.edits) else { return };
    let (prompt, text) = (get_text(e[PROMPT]), get_text(e[TEXT]));
    with(|a| {
        if a.run.is_some() || !matches!(a.model, ModelState::Ready) { return; }
        if prompt.chars().count() + text.chars().count() > tasks::MAX_CHARS { a.say("The text is too long. Up to about 1,500 words work at once.", true); return; }
        let Some(r) = tasks::request(task, &prompt, &text) else {
            a.say(if task == Task::Ask { "Type what you would like to have written" } else { "Type or paste a text first" }, true);
            return;
        };
        let source = r.user.clone();
        a.start(task, r, source);
    });
}

impl App {
    fn say(&mut self, s: &str, failed: bool) { self.status = s.into(); self.failed = failed; self.repaint(); }
    fn repaint(&self) { unsafe { let _ = InvalidateRect(Some(self.hwnd), None, false); } }

    /// Loads the model if it isn't loaded. Called when the window opens, so that it's ready when the user is; closing the window unloads it.
    /// `chars` is how long the request is or will be: long ones stay away from the NPU (see npu.rs).
    fn wake_engine(&mut self, chars: usize) -> bool {
        let place = [Place::Card, Place::Npu].into_iter()
            .find(|p| !self.gave_up.contains(p) && (!p.npu() || self.config.npu && chars <= npu::MAX_CHARS) && p.files().is_some()).unwrap_or_default();
        // an engine on the processor may stay for short requests too, it is about as fast
        if self.engine.as_ref().is_some_and(|e| e.place == place || !e.place.npu()) { return true; }
        self.engine = None;
        super::race::make_room();
        self.engine_gen += 1;
        self.engine_ready = false;
        let (tx, g, h) = (self.tx.clone(), self.engine_gen, self.hwnd.0 as isize);
        match Engine::start(place, &model::file(), &[], move |id, m| { let _ = tx.send(Event::Engine(g, id, m)); wake(h); }) {
            Ok(e) => {
                self.engine = Some(e);
                // two loaded models would need about 10 GB: an agent that has nothing to do gives its one back
                if let Ok(h) = unsafe { FindWindowW(w!("GalaxyStudio.Chat"), None) } { unsafe { let _ = PostMessageW(Some(h), helper::WM_FREE, WPARAM(0), LPARAM(0)); } }
                true
            }
            Err(_) if place != Place::Processor => { self.gave_up.push(place); self.wake_engine(chars) }
            Err(e) => { self.say(&format!("GalaxyAIEngine.exe could not start: {e}"), true); false }
        }
    }

    fn start(&mut self, task: Task, request: Request, source: String) {
        if !self.wake_engine(request.system.chars().count() + request.user.chars().count()) { return; }
        self.next_id += 1;
        let id = self.next_id;
        let seed = unsafe { windows::Win32::System::SystemInformation::GetTickCount() } ^ id as u32;
        if !self.engine.as_mut().is_some_and(|e| e.ask(id, &request, seed)) {
            if let Some(e) = self.engine.take().filter(|e| e.place != Place::Processor) { self.gave_up.push(e.place); return self.start(task, request, source); }
            self.say("The AI engine stopped. Please try again.", true); return; }
        self.run = Some(Run { id, task, request, source, answer: String::new(), stopping: false });
        self.failed = false;
        self.status = if self.engine_ready { "Thinking…" } else { "Loading the model…" }.into();
        send(self.edits[ANSWER], EM_SETREADONLY, 1, 0);
        set_text(self.edits[ANSWER], "");
        self.set_open(true);
    }

    fn cancel(&mut self) {
        if let (Some(r), Some(e)) = (self.run.as_mut(), self.engine.as_mut()) { r.stopping = true; e.cancel(r.id); }
    }

    fn engine_event(&mut self, generation: u32, id: u64, m: Msg) {
        if generation != self.engine_gen { return; }
        let current = self.run.as_ref().is_some_and(|r| r.id == id);
        match m {
            Msg::Ready => {
                self.engine_ready = true;
                if self.run.is_some() { self.say("Thinking…", false); } else if let Some(e) = &mut self.engine { e.rests(); }
            }
            Msg::Fatal(_) | Msg::Gone if self.engine.as_ref().is_some_and(|e| e.place != Place::Processor) => self.step_down(),
            Msg::Done { ref why, .. } if current && why == "error" && self.engine.as_ref().is_some_and(|e| e.place != Place::Processor) => self.step_down(),
            Msg::Read(p) if current => self.say(&format!("Reading your text… {:.0} %", p * 100.0), false),
            Msg::Text(t) if current => {
                if let Some(r) = self.run.as_mut() {
                    // no empty lines at the start
                    let t = if r.answer.is_empty() { t.trim_start() } else { &t };
                    if t.is_empty() { return; }
                    if r.answer.is_empty() { self.status = "Writing…".into(); unsafe { let _ = InvalidateRect(Some(self.hwnd), None, false); } }
                    r.answer.push_str(t);
                    append(self.edits[ANSWER], t);
                }
            }
            Msg::Done { why, words_s } if current => {
                let Some(r) = self.run.take() else { return };
                if let Some(e) = &mut self.engine { e.rests(); }
                let place = match self.engine.as_ref().map(|e| e.place) { Some(Place::Card) => " on the graphics card", Some(p) if p.npu() => " on the NPU", _ => "" };
                let neat = tasks::tidy(&r.answer, &r.source);
                if neat != r.answer { set_text(self.edits[ANSWER], &neat); }
                send(self.edits[ANSWER], EM_SETREADONLY, 0, 0);
                let unchanged = r.task == Task::Fix && neat == r.source.trim();
                match why.as_str() {
                    "stop" if unchanged => self.say("No mistakes found", false),
                    "stop" => self.say(&format!("Done · {words_s:.0} words per second{place} · please check the text, AI makes mistakes"), false),
                    "cancel" => self.say("Stopped", false),
                    "length" => self.say("The answer was cut off because it got too long", true),
                    "long" => self.say("The text is too long. Up to about 1,500 words work at once.", true),
                    _ => self.say("The AI engine couldn't finish this. Please try again.", true),
                }
                self.last = Some((r.task, r.request, r.source));
                self.relayout();
            }
            Msg::Fatal(what) => {
                self.lost(if what == "memory" { "There isn't enough free memory for the model. Close a few programs and try again." } else { "The model couldn't be loaded. Delete it in Cosmos AI's settings and download it again." });
            }
            Msg::Gone if self.engine.is_some() => self.lost("The AI engine stopped. This can happen when memory runs out. Please try again."),
            _ => {}
        }
    }

    /// The NPU or the graphics card gave up: the processor takes over, with the same request if there is one.
    fn step_down(&mut self) {
        if let Some(e) = &self.engine { self.gave_up.push(e.place); }
        self.engine = None;
        self.engine_ready = false;
        match self.run.take() {
            Some(r) if !r.stopping => self.start(r.task, r.request, r.source),
            Some(r) => {
                self.last = Some((r.task, r.request, r.source));
                send(self.edits[ANSWER], EM_SETREADONLY, 0, 0);
                self.say("Stopped", false);
                self.relayout();
            }
            None => { if unsafe { IsWindowVisible(self.hwnd) }.as_bool() { self.wake_engine(0); } }
        }
    }

    /// Ends the engine process. The text it was writing stays in the window, and "Try again" repeats the request.
    fn unload(&mut self) {
        self.engine_gen += 1; // whatever the old engine still says is ignored
        self.engine = None;
        self.engine_ready = false;
        if let Some(r) = self.run.take() {
            self.last = Some((r.task, r.request, r.source));
            send(self.edits[ANSWER], EM_SETREADONLY, 0, 0);
            self.relayout();
        }
    }

    fn lost(&mut self, why: &str) {
        self.engine = None;
        self.engine_ready = false;
        if let Some(r) = self.run.take() { self.last = Some((r.task, r.request, r.source)); }
        send(self.edits[ANSWER], EM_SETREADONLY, 0, 0);
        self.say(why, true);
        self.relayout();
    }

    fn download(&mut self) {
        if !matches!(self.model, ModelState::Missing) { return; }
        self.model = ModelState::Loading(0.0);
        self.status.clear();
        self.stop = Arc::new(AtomicBool::new(false));
        let (tx, stop, h) = (self.tx.clone(), self.stop.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || model::download(&model::E4B, stop, |s| { let _ = tx.send(Event::Model(s)); wake(h); }));
        self.relayout();
    }

    fn model_event(&mut self, s: model::Step) {
        match s {
            model::Step::Progress(p) => self.model = ModelState::Loading(p),
            model::Step::Checking => self.model = ModelState::Checking,
            model::Step::Done => {
                self.model = ModelState::Ready;
                self.open = false;
                self.say("The model is ready", false);
                if unsafe { IsWindowVisible(self.hwnd) }.as_bool() { self.wake_engine(0); }
            }
            model::Step::Failed(why) => { self.model = ModelState::Missing; self.say(&why, true); }
        }
        self.relayout();
    }

    fn set_open(&mut self, on: bool) { if self.open != on { self.open = on; } self.relayout(); }

    // -------------------------------------------------------------------------------------------- layout and paint

    /// Places everything and gives the window its height.
    fn relayout(&mut self) {
        let need_model = self.model != ModelState::Ready;
        let inner = WIDTH - 2.0 * PAD;
        let mut b = vec![(Btn::Close, R { x: WIDTH - 52.0, y: 8.0, w: 40.0, h: 40.0 })];
        let mut y = 54.0;
        self.boxes[PROMPT] = R { x: PAD, y, w: inner, h: 62.0 };
        b.push((if self.run.is_some() { Btn::Stop } else { Btn::Go }, R { x: PAD + inner - 48.0, y: y + 11.0, w: 40.0, h: 40.0 }));
        y += 62.0 + 10.0;
        self.boxes[TEXT] = R { x: PAD, y, w: inner, h: 122.0 };
        y += 122.0 + 12.0;
        let mut x = PAD;
        for (i, (t, _)) in BUTTONS.iter().enumerate() {
            let w = self.gfx.pills[i];
            if x + w > PAD + inner { x = PAD; y += PILL_H + 8.0; }
            b.push((Btn::Task(*t), R { x, y, w, h: PILL_H }));
            x += w + 8.0;
        }
        y += PILL_H + 10.0;
        self.status_at = R { x: PAD + 4.0, y, w: inner - 8.0, h: 22.0 };
        y += 22.0 + 10.0;
        if self.open || need_model {
            // on a low screen the answer gets what is left
            let room = self.work_height() - y - 72.0;
            let h = if need_model { 128.0 } else { 196.0f32.min(room).max(90.0) };
            self.boxes[ANSWER] = R { x: PAD, y, w: inner, h };
            self.card = self.boxes[ANSWER];
            if need_model {
                if self.model == ModelState::Missing { b.push((Btn::Download, R { x: PAD + 20.0, y: y + 74.0, w: 150.0, h: 38.0 })); }
                y += h + PAD;
            } else {
                y += h + 12.0;
                if self.run.is_none() {
                    let mut x = PAD;
                    for (k, w) in [(Btn::Insert, 118.0), (Btn::Copy, 92.0), (Btn::Again, 112.0), (Btn::Reuse, 158.0)] {
                        if k == Btn::Insert && !self.from.is_some_and(|f| f.editable) { continue; }
                        b.push((k, R { x, y, w, h: 38.0 }));
                        x += w + 8.0;
                    }
                }
                y += 38.0 + PAD;
            }
        } else { y += 4.0; }
        self.buttons = b;
        self.height = y;
        self.place();
    }

    fn work_height(&self) -> f32 {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe { let _ = GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut mi); }
        (mi.rcWork.bottom - mi.rcWork.top) as f32 * 96.0 / self.dpi - 16.0
    }

    fn px(&self, v: f32) -> i32 { (v * self.dpi / 96.0).round() as i32 }

    fn place(&mut self) {
        unsafe {
            let (w, h) = (self.px(WIDTH), self.px(self.height));
            let mut rc = RECT::default();
            let _ = GetWindowRect(self.hwnd, &mut rc);
            if (rc.right - rc.left, rc.bottom - rc.top) != (w, h) {
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
                // grows downwards, and moves up when that would leave the screen
                let y = rc.top.min(mi.rcWork.bottom - h - 8).max(mi.rcWork.top);
                let _ = SetWindowPos(self.hwnd, None, rc.left, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            let show_answer = self.open && self.model == ModelState::Ready;
            for i in 0..3 {
                let b = self.boxes[i];
                let right = if i == PROMPT { 62.0 } else { 8.0 };
                let _ = SetWindowPos(self.edits[i], None, self.px(b.x + 14.0), self.px(b.y + 10.0), self.px(b.w - 14.0 - right), self.px(b.h - 20.0), SWP_NOZORDER | SWP_NOACTIVATE);
                if i == ANSWER { let _ = ShowWindow(self.edits[i], if show_answer { SW_SHOWNA } else { SW_HIDE }); }
                fit_scrollbar(self.edits[i]);
            }
            self.gfx.resize(w, h);
        }
        self.repaint();
    }

    fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi.max(96) as f32;
        unsafe {
            let new = CreateFontW(-self.px(14.5), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI Variable Text"));
            for e in self.edits { send(e, WM_SETFONT, new.0 as usize, 1); }
            if !self.font.is_invalid() { let _ = DeleteObject(self.font.into()); }
            self.font = new;
        }
        self.gfx.rt = None;
        self.relayout();
    }

    fn set_theme(&mut self) {
        self.pal = theme::load_suite().pal();
        let p = self.pal;
        COLORS.set((p.text, p.card, p.muted));
        unsafe {
            let old = BRUSH.replace(CreateSolidBrush(bgr(p.card)));
            if !old.is_invalid() { let _ = DeleteObject(old.into()); }
            for (attr, v) in [(20, 1u32), (33, 2), (34, bgr(p.line).0)] { // dark, round corners, edge colour
                let _ = DwmSetWindowAttribute(self.hwnd, DWMWINDOWATTRIBUTE(attr), &v as *const u32 as _, 4);
            }
            for e in self.edits { let _ = InvalidateRect(Some(e), None, true); }
        }
    }

    fn hit(&self, lp: LPARAM) -> Option<Btn> {
        let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32 * 96.0 / self.dpi, (lp.0 >> 16 & 0xFFFF) as i16 as f32 * 96.0 / self.dpi);
        self.buttons.iter().find(|(_, r)| r.has(x, y)).map(|(b, _)| *b)
    }

    fn paint(&mut self) -> windows::core::Result<bool> {
        let (hwnd, dpi, p) = (self.hwnd, self.dpi, self.pal);
        unsafe {
            let rt = self.gfx.target(hwnd, dpi)?;
            let b = rt.CreateSolidColorBrush(&col(p.text, 1.0), None)?;
            let text = |s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: u32, a: f32| { b.SetColor(&col(c, a)); rt.DrawText(&wtext(s), f, &r, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL); };
            let fill = |r: &R, radius: f32, c: u32| { b.SetColor(&col(c, 1.0)); rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b); };
            rt.BeginDraw();
            rt.Clear(Some(&col(p.bg, 1.0)));
            text("\u{E734}", &self.gfx.icon, D2D_RECT_F { left: PAD - 2.0, top: 14.0, right: PAD + 22.0, bottom: 42.0 }, p.accent, 1.0);
            text("Cosmos AI", &self.gfx.title, D2D_RECT_F { left: PAD + 30.0, top: 14.0, right: 300.0, bottom: 42.0 }, p.text, 1.0);
            let focus = GetFocus();
            let need_model = self.model != ModelState::Ready;
            for i in [PROMPT, TEXT, ANSWER] {
                if i == ANSWER && !self.open && !need_model { continue; }
                fill(&self.boxes[i], 18.0, p.card);
                if self.edits[i] == focus {
                    b.SetColor(&col(p.accent, 1.0));
                    let r = self.boxes[i];
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: r.x + 0.75, top: r.y + 0.75, right: r.x + r.w - 0.75, bottom: r.y + r.h - 0.75 }, radiusX: 17.5, radiusY: 17.5 }, &b, 1.5, None);
                }
            }
            if need_model { self.paint_model(&text, &fill); }
            for (k, r) in &self.buttons {
                let hot = self.hover == Some(*k);
                let off = matches!(k, Btn::Task(_)) && (self.run.is_some() || need_model) || *k == Btn::Go && need_model;
                let (label, icon) = match k {
                    Btn::Close => ("", "\u{E8BB}"),
                    Btn::Go => ("", "\u{E74A}"),
                    Btn::Stop => ("", "\u{E71A}"),
                    Btn::Task(t) => (BUTTONS.iter().find(|x| x.0 == *t).map_or("", |x| x.1), ""),
                    Btn::Insert => ("Insert", ""),
                    Btn::Copy => ("Copy", ""),
                    Btn::Again => ("Try again", ""),
                    Btn::Reuse => ("Work on this text", ""),
                    Btn::Download => (if model::E4B.begun() { "Continue" } else { "Download" }, ""),
                };
                let main = matches!(k, Btn::Go | Btn::Stop | Btn::Insert | Btn::Download) && !off;
                let back = if main { p.accent } else if hot && !off { p.hover } else if *k == Btn::Close { p.bg } else { p.item };
                fill(r, r.h / 2.0, back);
                let c = if main { p.on_accent } else if off { p.muted } else { p.text };
                let (s, f) = if icon.is_empty() { (label, &self.gfx.center) } else { (icon, &self.gfx.icon) };
                text(s, f, r.d2d(), c, if off { 0.6 } else if main && hot { 0.85 } else { 1.0 });
            }
            if !self.status.is_empty() {
                text(&self.status, &self.gfx.small, self.status_at.d2d(), if self.failed { theme::DANGER } else { p.muted }, 1.0);
            } else {
                let copilot = self.copilot_ok && !self.config.copilot_asks;
                let key = if copilot && self.hotkey_ok { format!(" · The Copilot key or {} opens this window", self.config.hotkey) } else if copilot { " · The Copilot key opens this window".into() } else if self.hotkey_ok { format!(" · {} opens this window", self.config.hotkey) } else { String::new() };
                text(&format!("Enter starts · Esc closes{key}"), &self.gfx.small, self.status_at.d2d(), p.muted, 1.0);
            }
            if rt.EndDraw(None, None).is_err() { self.gfx.rt = None; return Ok(false); }
        }
        Ok(true)
    }

    fn paint_model(&self, text: &dyn Fn(&str, &IDWriteTextFormat, D2D_RECT_F, u32, f32), fill: &dyn Fn(&R, f32, u32)) {
        let (c, p) = (self.card, self.pal);
        let line = |y: f32| D2D_RECT_F { left: c.x + 20.0, top: c.y + y, right: c.x + c.w - 20.0, bottom: c.y + y + 22.0 };
        text("The AI model runs on this PC. Your texts never leave it.", &self.gfx.label, line(16.0), p.text, 1.0);
        let progress = |f: f32| {
            let bar = R { x: c.x + 20.0, y: c.y + 86.0, w: c.w - 40.0, h: 8.0 };
            fill(&bar, 4.0, p.hover);
            fill(&R { w: (bar.w * f).max(8.0), ..bar }, 4.0, p.accent);
        };
        match self.model {
            ModelState::Loading(f) => {
                text(&format!("Downloading: {:.2} of 4.22 GB. You can close this window meanwhile.", f * 4.22), &self.gfx.small, line(42.0), p.muted, 1.0);
                progress(f);
            }
            ModelState::Checking => { text("Checking the download…", &self.gfx.small, line(42.0), p.muted, 1.0); progress(1.0); }
            _ => text("Gemma 4 E4B by Google · 4.2 GB download · needs about 5 GB of free memory", &self.gfx.small, line(42.0), p.muted, 1.0),
        }
    }
}

impl Gfx {
    fn new() -> windows::core::Result<Gfx> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let (body, lead, mid) = (w!("Segoe UI Variable Text"), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER);
            let center = format(&dw, body, DWRITE_FONT_WEIGHT_NORMAL, 13.5, mid)?;
            let pills = BUTTONS.iter().map(|(_, l)| (text_width(&dw, &center, l) + 32.0).ceil()).collect();
            Ok(Gfx {
                title: format(&dw, w!("Segoe UI Variable Display"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 18.0, lead)?,
                label: format(&dw, body, DWRITE_FONT_WEIGHT_NORMAL, 14.5, lead)?,
                small: format(&dw, body, DWRITE_FONT_WEIGHT_NORMAL, 12.5, lead)?,
                icon: format(&dw, w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 15.0, mid)?,
                center, pills, factory, rt: None,
            })
        }
    }

    fn resize(&self, w: i32, h: i32) {
        if let Some(rt) = &self.rt { unsafe { let _ = rt.Resize(&D2D_SIZE_U { width: w.max(1) as u32, height: h.max(1) as u32 }); } }
    }

    fn target(&mut self, hwnd: HWND, dpi: f32) -> windows::core::Result<ID2D1HwndRenderTarget> {
        if let Some(rt) = &self.rt { return Ok(rt.clone()); }
        unsafe {
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { dpiX: dpi, dpiY: dpi, ..Default::default() };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: D2D_SIZE_U { width: rc.right.max(1) as u32, height: rc.bottom.max(1) as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            let rt = self.factory.CreateHwndRenderTarget(&props, &hp)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.rt = Some(rt.clone());
            Ok(rt)
        }
    }
}

// ------------------------------------------------------------------------------------------------ the window

fn wake(h: isize) { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_WAKE, WPARAM(0), LPARAM(0)); } }

/// Opens the window, with the text that is selected in the program in front.
fn show(grab: bool) {
    let Some((hwnd, busy)) = with(|a| (a.hwnd, a.run.is_some())) else { return };
    let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    let front = unsafe { GetForegroundWindow() };
    if grab && visible && front == hwnd { hide(); return; }
    let near = unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY) };
    let got = if grab && !busy { select::grab(Duration::from_millis(400)) } else { None };
    let Some(e) = with(|a| {
        a.model = match a.model { ModelState::Missing if model::ready() => ModelState::Ready, ModelState::Ready if !model::ready() => ModelState::Missing, _ => std::mem::replace(&mut a.model, ModelState::Missing) };
        a.set_theme();
        if !busy {
            a.from = got.as_ref().map(|g| g.from);
            a.status.clear();
            a.failed = false;
            // a new selection starts afresh; otherwise the last answer is still there
            if got.is_some() { a.open = false; }
        }
        a.edits
    }) else { return };
    if let Some(g) = &got { set_text(e[TEXT], &g.text); set_text(e[PROMPT], ""); }
    unsafe {
        if !visible {
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(near, &mut mi);
            let r = mi.rcWork;
            // first onto that monitor (its scaling may differ), then into the middle of its upper part
            let _ = SetWindowPos(hwnd, None, r.left + 40, r.top + 40, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            let dpi = GetDpiForWindow(hwnd);
            with(|a| a.set_dpi(dpi));
            let w = with(|a| a.px(WIDTH)).unwrap_or(620);
            let _ = SetWindowPos(hwnd, None, r.left + (r.right - r.left - w) / 2, r.top + (r.bottom - r.top) / 8, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        with(|a| a.relayout());
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(e[PROMPT]));
        send(e[PROMPT], EM_SETSEL, 0, -1);
    }
    let chars = got.map_or(0, |g| g.text.chars().count());
    with(|a| if a.model == ModelState::Ready { a.wake_engine(chars); });
}

fn register_hotkey() {
    with(|a| unsafe {
        let _ = UnregisterHotKey(Some(a.hwnd), HOTKEY_ID);
        a.config = helper::load().unwrap_or_default();
        let (_, mods, vk) = HOTKEYS[a.config.hotkey_index()];
        a.hotkey_ok = RegisterHotKey(Some(a.hwnd), HOTKEY_ID, mods | MOD_NOREPEAT, vk.0 as u32).is_ok();
        for (id, m) in (COPILOT_ID..).zip(COPILOT_MODS) {
            let _ = UnregisterHotKey(Some(a.hwnd), id);
            if a.config.copilot_key { let _ = RegisterHotKey(Some(a.hwnd), id, m | MOD_NOREPEAT, VK_F24.0 as u32); }
        }
        // (without the hotkeys the window still opens, see WM_COPILOT)
        a.copilot_ok = copilot::watch(a.config.copilot_key, a.hwnd) && a.config.copilot_key;
        a.repaint();
    });
}

/// Opens the local AI in the main window (or brings it to the front there), or this window: as set.
fn copilot_pressed() {
    let main = std::env::current_exe().ok().map(|e| e.with_file_name("GalaxyChat.exe")).filter(|p| p.is_file());
    let asks = with(|a| a.config.copilot_asks) == Some(true);
    if !(asks && (helper::hand_over(helper::COPYDATA_ARGS, "--ask") || main.is_some_and(|e| std::process::Command::new(e).arg("--ask").spawn().is_ok()))) { show(true); }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_HOTKEY => {
                if wp.0 as i32 >= COPILOT_ID { with(|a| a.copilot_presses.1 += 1); copilot_pressed(); } else { show(true); }
                LRESULT(0)
            }
            copilot::WM_COPILOT => {
                with(|a| a.copilot_presses.0 += 1);
                SetTimer(Some(hwnd), COPILOT_TIMER, 200, None);
                LRESULT(0)
            }
            WM_TIMER if wp.0 == COPILOT_TIMER => {
                let _ = KillTimer(Some(hwnd), COPILOT_TIMER);
                let missed = with(|a| { let (keys, hotkeys) = a.copilot_presses; a.copilot_presses.1 = keys; hotkeys < keys });
                if missed == Some(true) { copilot_pressed(); }
                LRESULT(0)
            }
            WM_SHOW => { show(false); LRESULT(0) }
            WM_RELOAD => {
                let before = with(|a| a.config.npu);
                register_hotkey();
                with(|a| if before != Some(a.config.npu) {
                    a.gave_up.clear();
                    // a running answer is finished first; the next window uses the new setting
                    if a.run.is_none() && a.engine.is_some() { a.unload(); a.wake_engine(0); }
                });
                LRESULT(0)
            }
            WM_STATUS => LRESULT(with(|a| {
                let mut s = STATUS_RUNNING | version_number() << 8;
                if a.hotkey_ok { s |= STATUS_HOTKEY; }
                if a.copilot_ok { s |= STATUS_COPILOT; }
                if copilot::seen() { s |= STATUS_COPILOT_SEEN; }
                if model::ready() { s |= STATUS_MODEL; }
                if model::only_small() { s |= STATUS_SMALL; }
                if matches!(a.model, ModelState::Loading(_) | ModelState::Checking) { s |= STATUS_LOADING; }
                s
            }).unwrap_or(STATUS_RUNNING | version_number() << 8) as isize),
            helper::WM_RACE => { super::race::check(); LRESULT(0) }
            helper::WM_FREE => { super::race::make_room(); with(|a| if a.run.is_none() { a.unload(); }); LRESULT(0) }
            helper::WM_SYNC => { if let Some(s) = SYNC.get() { s.poke(); } LRESULT(0) }
            WM_FORGET_MODEL => {
                with(|a| {
                    a.stop.store(true, Ordering::Relaxed);
                    a.engine_gen += 1; // whatever the old engine still says is ignored
                    a.engine = None;
                    a.run = None;
                    a.model = ModelState::Missing;
                    a.open = false;
                });
                // a stopped download lets go of the file a moment later
                std::thread::spawn(|| for _ in 0..20 { if model::forget().is_ok() && !model::begun() { break; } std::thread::sleep(Duration::from_millis(200)); });
                with(|a| a.relayout());
                LRESULT(0)
            }
            WM_WAKE => {
                while let Some(e) = EVENTS.with(|r| r.borrow().as_ref().and_then(|r| r.try_recv().ok())) {
                    with(|a| match e { Event::Engine(g, id, m) => a.engine_event(g, id, m), Event::Model(s) => a.model_event(s) });
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                let lost = matches!(with(|a| a.paint()), Some(Ok(false)));
                let _ = EndPaint(hwnd, &ps);
                if lost { let _ = InvalidateRect(Some(hwnd), None, false); std::thread::sleep(Duration::from_millis(30)); }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let (text, back, _) = COLORS.get();
                let dc = HDC(wp.0 as _);
                SetTextColor(dc, bgr(text));
                SetBkColor(dc, bgr(back));
                LRESULT(BRUSH.get().0 as isize)
            }
            WM_COMMAND => {
                let (code, h) = ((wp.0 >> 16) as u32, HWND(lp.0 as _));
                if code == EN_CHANGE { fit_scrollbar(h); let _ = InvalidateRect(Some(h), None, false); }
                if code == EN_SETFOCUS { LAST_FOCUS.set(h); }
                if code == EN_SETFOCUS || code == EN_KILLFOCUS { let _ = InvalidateRect(Some(hwnd), None, false); }
                LRESULT(0)
            }
            // the frame is only there for its shadow and round corners
            WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
            WM_NCHITTEST => {
                let mut p = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: (lp.0 >> 16 & 0xFFFF) as i16 as i32 };
                let _ = ScreenToClient(hwnd, &mut p);
                let on_button = with(|a| a.hit(LPARAM((p.y as isize) << 16 | (p.x as isize & 0xFFFF))).is_some()).unwrap_or(false);
                let head = with(|a| a.px(52.0)).unwrap_or(52);
                LRESULT(if p.y < head && !on_button { HTCAPTION } else { HTCLIENT } as isize)
            }
            WM_MOUSEMOVE => {
                with(|a| {
                    if !a.tracking {
                        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                        a.tracking = TrackMouseEvent(&mut t).is_ok();
                    }
                    let h = a.hit(lp);
                    if h != a.hover { a.hover = h; a.repaint(); }
                });
                LRESULT(0)
            }
            0x02A3 /* WM_MOUSELEAVE */ => { with(|a| { a.tracking = false; a.hover = None; a.repaint(); }); LRESULT(0) }
            WM_LBUTTONDOWN => { with(|a| a.pressed = a.hit(lp)); SetCapture(hwnd); LRESULT(0) }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let hit = with(|a| a.pressed.take().filter(|p| a.hit(lp) == Some(*p))).flatten();
                if let Some(b) = hit { press(b); }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                // back in the box the user was in (Windows forgets it for windows like this one)
                let f = LAST_FOCUS.get();
                if wp.0 & 0xFFFF != 0 && !f.is_invalid() { let _ = SetFocus(Some(f)); }
                LRESULT(0)
            }
            WM_DPICHANGED => { with(|a| a.set_dpi((wp.0 & 0xFFFF) as u32)); LRESULT(0) }
            WM_CLOSE => { let _ = DestroyWindow(hwnd); LRESULT(0) }
            WM_ENDSESSION => { if wp.0 != 0 { with(|a| a.unload()); } LRESULT(0) }
            WM_DESTROY => { PostQuitMessage(0); LRESULT(0) }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub fn run(visible: bool) -> windows::core::Result<()> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let icon = LoadImageW(Some(hinst.into()), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, 32, 32, LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: hinst.into(), hIcon: icon, hCursor: LoadCursorW(None, IDC_ARROW)?, lpszClassName: CLASS, ..Default::default() };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, CLASS, w!("Cosmos AI"), WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN, 0, 0, 620, 400, None, None, Some(hinst.into()), None)?;
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 });
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let mut edits = [HWND::default(); 3];
        for (i, e) in edits.iter_mut().enumerate() {
            let style = WS_CHILD | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | (ES_NOHIDESEL * (i == ANSWER) as i32)) as u32) | if i == ANSWER { WINDOW_STYLE(0) } else { WS_VISIBLE };
            *e = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("EDIT"), PCWSTR::null(), style, 0, 0, 100, 40, Some(hwnd), Some(HMENU((i + 1) as _)), Some(hinst.into()), None)?;
            send(*e, EM_SETLIMITTEXT, 0, 0);
            let _ = SetWindowTheme(*e, w!("DarkMode_Explorer"), PCWSTR::null()); // dark scroll bars
            let _ = SetWindowSubclass(*e, Some(edit_proc), i, 0);
        }
        let (tx, rx) = mpsc::channel();
        EVENTS.with(|r| *r.borrow_mut() = Some(rx));
        let app = App {
            hwnd, edits, gfx: Gfx::new()?, pal: theme::load_suite().pal(), dpi: 96.0, font: HFONT::default(), buttons: vec![], boxes: Default::default(), status_at: R::default(), card: R::default(),
            hover: None, pressed: None, tracking: false, open: false, height: 400.0, from: None, run: None, last: None, status: String::new(), failed: false,
            engine: None, engine_gen: 0, engine_ready: false, gave_up: vec![], next_id: 0, model: if model::ready() { ModelState::Ready } else { ModelState::Missing },
            stop: Arc::default(), hotkey_ok: false, copilot_ok: false, copilot_presses: (0, 0), config: Config::default(), tx,
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        with(|a| { a.set_theme(); a.set_dpi(GetDpiForWindow(hwnd)); });
        npu::check_restart();
        // the chats of the local AI, shared with the user's other PCs if they switched that on
        let _ = SYNC.set(Service::start(crate::util::data_dir().join("local"), sync::PORT, None, || {
            if let Ok(h) = FindWindowW(helper::MAIN, None) { let _ = PostMessageW(Some(h), helper::WM_SYNCED, WPARAM(0), LPARAM(0)); }
        }));
        super::race::check();
        register_hotkey();
        if visible { show(false); }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // ends the engine, stops a download, and releases Direct2D before Windows tears the process down
        if let Some(a) = APP.with(|a| a.borrow_mut().take()) { a.stop.store(true, Ordering::Relaxed); drop(a); }
    }
    Ok(())
}
