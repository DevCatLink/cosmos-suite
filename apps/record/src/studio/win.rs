//! The big window itself: a normal Windows window with an opaque swap chain, drawn with egui. It
//! edits a `Studio`, hands every change to the engine and shows the engine's preview texture. It
//! draws only when something changed: input, a new preview picture, a status change or a level.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::{ID3D11ShaderResourceView, ID3D11Texture2D};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::Threading::{CreateMutexW, INFINITE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, PWSTR, w};

use super::engine::{Cmd, Engine, News, RecPhase, chip};
use super::model::{Kind, Scene, Studio, first_rect};
use super::rtmp::Phase;
use super::ui::{self, Act, Lists, View};
use super::{find, secret};
use galaxy_gfx::Device;
use crate::surface::Surface;
use crate::live::{Live, Look, Mode, Who};
use crate::{config, shell, sys};

const CLASS: PCWSTR = w!("GalaxyStudio.Record.Studio");
const WM_ENGINE: u32 = WM_APP + 1;
const WM_LISTS: u32 = WM_APP + 2;
const WM_TOGGLE: u32 = WM_APP + 3;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const TIMER_METER: usize = 1;
const TIMER_SECOND: usize = 2;
const COPY_ACTION: usize = 0x6A1A_5E20;
const UNDO_STEPS: usize = 100;

struct Win {
    hwnd: HWND,
    dev: Device,
    surf: Surface,
    view: View,
    engine: Engine,
    /// What the engine and the disk have.
    sent: Studio,
    save_at: Option<Instant>,
    /// The scenes as they were before the change that is being made now.
    base: (Vec<Scene>, usize),
    undo: Vec<(Vec<Scene>, usize)>,
    redo: Vec<(Vec<Scene>, usize)>,
    tex: HashMap<u64, ID3D11ShaderResourceView>,
    preview: Option<(isize, u32, u32)>,
    asked: (u32, u32),
    lists: (Sender<Lists>, Receiver<Lists>),
    live: Option<Live>,
    cursor: egui::CursorIcon,
    before_full: Option<WINDOWPLACEMENT>,
    hidden: Option<bool>,
}

thread_local! { static WIN: RefCell<Option<Win>> = const { RefCell::new(None) }; }

fn with<R>(f: impl FnOnce(&mut Win) -> R) -> Option<R> { WIN.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f))) }

fn running() -> Option<HWND> { unsafe { FindWindowW(CLASS, PCWSTR::null()) }.ok().filter(|h| !h.is_invalid()) }

// ---------- called from the small recorder and the command line ----------

/// Start the big window (or bring it to the front). False when that isn't possible.
pub fn open() -> bool { crate::rec::client::engine_exe().is_some_and(|exe| sys::launch(&exe, "--studio")) }

/// Back to the small recorder, wherever its controls run. False when it can't be started.
fn open_small() -> bool {
    config::set_last_mode(false);
    crate::rec::client::engine_exe().is_some_and(|exe| sys::launch(&exe, "--small"))
}

/// The recording shortcut: true when the big window is open and took it.
pub fn toggle_recording() -> bool { running().is_some_and(|h| unsafe { PostMessageW(Some(h), WM_TOGGLE, WPARAM(0), LPARAM(0)) }.is_ok()) }

/// A button in the Now Bar.
pub fn live_action(id: &str, action: &str) {
    // nobody there any more: take the leftover away
    let Some(h) = running() else { crate::live::clear(Who::Studio); return };
    let text: Vec<u16> = format!("{id}\n{action}").encode_utf16().collect();
    let cds = COPYDATASTRUCT { dwData: COPY_ACTION, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as _ };
    unsafe { SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 3000, None); }
}

// ---------- the window ----------

pub fn main() {
    unsafe {
        // up to 3 s: the open window may still be starting, or just be closing (then we take over)
        let mut mutex = None;
        for _ in 0..60 {
            let m = CreateMutexW(None, false, w!("Local\\GalaxyStudio.Record.Studio"));
            if GetLastError() != ERROR_ALREADY_EXISTS { mutex = Some(m); break; }
            if let Ok(m) = m { let _ = CloseHandle(m); }
            if let Some(h) = running() {
                if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
                let _ = SetForegroundWindow(h);
                config::set_last_mode(true);
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let Some(mutex) = mutex else { return };
        let _ = shell::SetCurrentProcessExplicitAppUserModelID(w!("GalaxyStudio.Record"));
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
        crate::ui::set_palette(crate::config::SuiteLook::load().palette_index());
        crate::ui::set_glass(false);
        crate::live::clear(Who::Studio);
        if let Err(e) = create() {
            let t: Vec<u16> = format!("Cosmos Record could not open the big window.\n{e}").encode_utf16().chain([0]).collect();
            MessageBoxW(None, PCWSTR(t.as_ptr()), w!("Cosmos Record"), MB_ICONERROR);
        } else {
            config::set_last_mode(true);
            pump();
        }
        let _ = MFShutdown();
        drop(mutex);
    }
}

fn create() -> Result<(), String> {
    let text = |e: windows::core::Error| e.message().to_string();
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: inst,
            hIcon: LoadIconW(Some(inst), PCWSTR(1 as _)).unwrap_or_default(), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), lpszClassName: CLASS, ..Default::default()
        };
        RegisterClassExW(&wc);
        galaxy_gfx::shader_cache::init(crate::config::dir().join("shaders"));
        let dev = Device::new(crate::GRAPHICS).map_err(text)?;
        let displays = find::displays();
        let main = displays.iter().find(|d| d.main).or(displays.first());
        let (tier, tall) = (chip(&dev.dxgi).1, main.is_some_and(|d| d.h >= 1440));
        let set = Studio::load().map(|s| s.moved_to(tier, tall)).unwrap_or_else(|| Studio::new(tier, main.map(|d| d.device.clone()), tall));
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Cosmos Record"), WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, 1360, 820, None, None, Some(inst), None).map_err(text)?;
        let on = 1i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
        let black = 0u32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &black as *const _ as _, 4);
        let mut surf = Surface::new(&dev, hwnd)?;
        surf.opaque = true;
        surf.attach(hwnd);
        let engine = Engine::start(set.clone(), Some((hwnd, WM_ENGINE)));
        let mut view = View::new(set.clone());
        view.edit_app = sys::sibling("GalaxyVideo").is_some();
        view.has_key = secret::has(set.service);
        let base = (set.scenes.clone(), set.current);
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let win = Win {
            hwnd, dev, surf, view, engine, sent: set, save_at: None, base, undo: Vec::new(), redo: Vec::new(), tex: HashMap::new(), preview: None, asked: (0, 0),
            lists: channel(), live: None, cursor: egui::CursorIcon::Default, before_full: None, hidden: None,
        };
        win.look_around();
        WIN.with(|w| *w.borrow_mut() = Some(win));
        let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        let _ = SetForegroundWindow(hwnd);
        SetTimer(Some(hwnd), TIMER_METER, 66, None);
        SetTimer(Some(hwnd), TIMER_SECOND, 1000, None);
    }
    Ok(())
}

fn pump() {
    unsafe {
        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    let w = WIN.with(|w| w.borrow_mut().take());
                    if let Some(mut w) = w { w.engine.quit(); w.save(); }
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            // things that open a window of their own run without holding `WIN`
            for a in with(|w| w.frame_if_due()).unwrap_or_default() { outside(a); }
            let wait = with(|w| {
                [w.surf.repaint_at, w.save_at].into_iter().flatten().min().map(|t| t.saturating_duration_since(Instant::now()).as_millis() as u32)
            }).flatten().unwrap_or(INFINITE);
            if wait > 0 { MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE); }
        }
    }
}

/// Windows' "open a picture" window.
fn pick_image(owner: HWND) -> Option<PathBuf> {
    let mut buf = vec![0u16; 4096];
    let filter: Vec<u16> = "Pictures\0*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.tif;*.tiff;*.heic\0All files\0*.*\0\0".encode_utf16().collect();
    let mut o: shell::OPENFILENAMEW = unsafe { std::mem::zeroed() };
    o.lStructSize = std::mem::size_of::<shell::OPENFILENAMEW>() as u32;
    o.hwndOwner = owner;
    o.lpstrFilter = PCWSTR(filter.as_ptr());
    o.lpstrFile = PWSTR(buf.as_mut_ptr());
    o.nMaxFile = buf.len() as u32;
    o.Flags = shell::OFN_FILEMUSTEXIST | shell::OFN_NOCHANGEDIR | shell::OFN_HIDEREADONLY;
    if !unsafe { shell::GetOpenFileNameW(&mut o) }.as_bool() { return None; }
    let n = buf.iter().position(|c| *c == 0)?;
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

fn outside(a: Act) {
    let Some(hwnd) = with(|w| w.hwnd) else { return };
    let replace = match a {
        Act::PickImage => None,
        Act::ReplaceImage(id) => Some(id),
        Act::Fullscreen => { fullscreen(hwnd); return; }
        Act::Small => {
            if open_small() { unsafe { let _ = DestroyWindow(hwnd); } } else { with(|w| w.trouble("The small recorder could not be started.")); }
            return;
        }
        Act::Close => { unsafe { let _ = DestroyWindow(hwnd); } return; }
        _ => return,
    };
    let Some(path) = pick_image(hwnd) else { return };
    with(|w| {
        match replace {
            Some(id) => if let Some(s) = w.view.set.source_mut(id) { s.kind = Kind::Image { path }; },
            None => {
                let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Picture".into());
                w.view.sel = Some(w.view.set.add_source(name, Kind::Image { path }));
            }
        }
        w.surf.request();
    });
}

fn fullscreen(hwnd: HWND) {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let back = with(|w| { let b = w.before_full.take(); w.view.full = b.is_none(); b }).flatten();
        if let Some(p) = back {
            SetWindowLongW(hwnd, GWL_STYLE, (style | WS_OVERLAPPEDWINDOW.0) as i32);
            let _ = SetWindowPlacement(hwnd, &p);
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        } else {
            let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(hwnd, &mut p);
            with(|w| w.before_full = Some(p));
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
            let r = mi.rcMonitor;
            SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW.0) as i32);
            let _ = SetWindowPos(hwnd, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED);
        }
    }
    with(|w| w.surf.request());
}

impl Win {
    /// Displays, windows, cameras and microphones for the menus. Cameras can take a while to
    /// answer, so this never runs on the window's thread.
    fn look_around(&self) {
        let (tx, h) = (self.lists.0.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let _ = tx.send(Lists { displays: find::displays(), windows: find::windows(), cams: crate::rec::cameras(), mics: crate::rec::audio::microphones() });
            unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_LISTS, WPARAM(0), LPARAM(0)); }
        });
    }

    fn save(&mut self) { self.save_at = None; self.sent.save(); }

    fn frame_if_due(&mut self) -> Vec<Act> {
        if self.save_at.is_some_and(|t| t <= Instant::now()) { self.save(); }
        if !self.surf.due() { return Vec::new(); }
        if unsafe { IsIconic(self.hwnd) }.as_bool() { self.surf.repaint_at = None; return Vec::new(); }
        self.check_device();
        self.take_status();
        self.shortcuts();
        let mut acts = Vec::new();
        let (dev, tex) = (self.dev.clone(), std::mem::take(&mut self.tex));
        let v = &mut self.view;
        let out = self.surf.frame(&dev, &tex, |ui| acts = ui::ui(ui, v));
        self.tex = tex;
        self.cursor = out.cursor_icon;
        for c in out.commands { if let egui::OutputCommand::CopyText(t) = c { crate::clip::set_text(self.hwnd, &t); } }
        let left: Vec<Act> = acts.into_iter().filter_map(|a| self.act(a)).collect();
        self.changed();
        left
    }

    /// The graphics driver restarted: this window needs a new device too, not only the engine.
    fn check_device(&mut self) {
        if !self.dev.lost() { return; }
        let Ok(dev) = Device::hardware(crate::GRAPHICS) else { return };
        if self.surf.renew(&dev).is_err() { return; }
        self.dev = dev;
        self.tex.clear();
        // the engine makes a new shared picture as well
        self.preview = None;
    }

    fn take_status(&mut self) {
        let news = std::mem::take(&mut self.engine.status.lock().unwrap().news);
        self.view.st = self.engine.status();
        for n in news { self.view.toast = Some((n, Instant::now())); }
        if self.view.st.preview != self.preview {
            self.preview = self.view.st.preview;
            self.tex.remove(&ui::PREVIEW);
            if let Some((h, _, _)) = self.preview {
                let v = unsafe {
                    let mut t: Option<ID3D11Texture2D> = None;
                    self.dev.device.OpenSharedResource(HANDLE(h as _), &mut t).ok().and(t).and_then(|t| {
                        let mut v = None;
                        self.dev.device.CreateShaderResourceView(&t, None, Some(&mut v)).ok().and(v)
                    })
                };
                match v { Some(v) => { self.tex.insert(ui::PREVIEW, v); } None => self.view.st.preview = None }
            }
        }
        if !self.tex.contains_key(&ui::PREVIEW) { self.view.st.preview = None; }
        // a new source gets its place once its real size is known; that isn't a step to undo
        let canvas = self.view.set.size.px();
        for list in [&mut self.view.set.scenes, &mut self.base.0] {
            for s in list.iter_mut().flat_map(|s| s.sources.iter_mut()).filter(|s| !s.placed) {
                if let Some(px) = self.view.st.sizes.get(&s.id) { s.rect = first_rect(&s.kind, *px, canvas); s.placed = true; }
            }
        }
    }

    fn shortcuts(&mut self) {
        if self.surf.ctx.egui_wants_keyboard_input() { return; }
        // looked at before the frame, so a text box that has the focus keeps its own undo
        let (z, y) = self.surf.peek_ctrl();
        if z { self.step(true); }
        if y { self.step(false); }
    }

    fn step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(s) = from.pop() else { return };
        to.push((self.view.set.scenes.clone(), self.view.set.current));
        (self.view.set.scenes, self.view.set.current) = s.clone();
        self.view.sel = self.view.sel.filter(|id| self.view.set.source(*id).is_some());
        self.base = s;
    }

    /// Whatever the last frame changed goes to the engine now, to the undo list when the mouse is
    /// let go, and to the disk a second later.
    fn changed(&mut self) {
        let s = &mut self.view.set;
        if self.surf.ctx.input(|i| !i.pointer.any_down()) && s.scenes != self.base.0 {
            self.undo.push(std::mem::replace(&mut self.base, (s.scenes.clone(), s.current)));
            if self.undo.len() > UNDO_STEPS { self.undo.remove(0); }
            self.redo.clear();
        }
        self.base.1 = s.current;
        if *s != self.sent {
            if s.service != self.sent.service { self.view.has_key = secret::has(s.service); }
            self.sent = s.clone();
            self.engine.send(Cmd::Setup(Box::new(s.clone())));
            self.save_at = Some(Instant::now() + Duration::from_secs(1));
            self.surf.request();
        }
        if self.hidden != Some(self.sent.hide_window) {
            self.hidden = Some(self.sent.hide_window);
            unsafe { let _ = SetWindowDisplayAffinity(self.hwnd, if self.sent.hide_window { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }); }
        }
        let r = self.view.preview;
        let k = self.surf.scale;
        let want = ((r.width() * k).round().max(0.0) as u32, (r.height() * k).round().max(0.0) as u32);
        if want != self.asked { self.asked = want; self.engine.send(Cmd::Preview(want.0, want.1)); }
        self.now_bar();
    }

    /// What Cosmos Taskbar's Now Bar shows.
    fn now_bar(&mut self) {
        let s = &self.view.st;
        let rec = matches!(s.rec, RecPhase::On | RecPhase::Paused);
        let mode = match (rec, s.live.is_some()) { (true, true) => Mode::Both, (true, false) => Mode::Recording, (false, true) => Mode::Streaming, _ => { self.live = None; return; } };
        let (_, h) = if rec { self.sent.size } else { self.sent.stream().size }.px();
        let mut detail = format!("{h}p{}", if rec { self.sent.fps } else { self.sent.stream().fps });
        if s.live.is_some() { detail = format!("{detail} · {}", self.sent.service.name()); }
        let secs = if rec { s.rec_secs } else { s.live_secs };
        let look = Look { mode, detail, paused: s.rec == RecPhase::Paused, held: s.live.as_ref().is_some_and(|p| *p != Phase::Live) && !rec, mic: Some(!self.sent.mic.muted), pen: None, cam: None };
        self.live.get_or_insert_with(|| Live::new(Who::Studio)).publish((secs, Instant::now()), &look);
    }

    fn live_action(&mut self, id: &str, action: &str) {
        if self.live.as_ref().is_none_or(|l| l.id != id) { return; }
        match action {
            "pause" => self.engine.send(Cmd::Pause(true)),
            "resume" => self.engine.send(Cmd::Pause(false)),
            "mic_on" => self.view.set.mic.muted = false,
            "mic_off" => self.view.set.mic.muted = true,
            "stop" => { self.engine.send(Cmd::Record(false)); self.engine.send(Cmd::Live(None)); }
            _ => {}
        }
        // also without a frame (minimized) the engine hears about the microphone
        self.changed();
        self.surf.request();
    }

    fn trouble(&mut self, t: &str) { self.view.toast = Some((News::Trouble(t.into()), Instant::now())); self.surf.request(); }

    /// Returns what has to run without holding the window's state.
    fn act(&mut self, a: Act) -> Option<Act> {
        match a {
            Act::Record(on) => self.engine.send(Cmd::Record(on)),
            Act::Pause(on) => self.engine.send(Cmd::Pause(on)),
            Act::Live(false) => self.engine.send(Cmd::Live(None)),
            Act::Live(true) => match secret::load(self.view.set.service) {
                Some(k) => {
                    // the engine must have the last change (server, quality) before it starts
                    self.changed();
                    self.engine.send(Cmd::Live(Some(k)));
                }
                None => { self.view.has_key = false; self.trouble("The saved stream key can't be read. Enter it again."); }
            },
            Act::SaveKey => {
                let ok = secret::save(self.view.set.service, &self.view.key);
                wipe(&mut self.view.key);
                self.view.has_key = ok;
                if !ok { self.trouble("The stream key could not be saved."); }
            }
            Act::ForgetKey => { secret::forget(self.view.set.service); self.view.has_key = false; }
            Act::Lists => { self.look_around(); }
            Act::Open(p) => { sys::open(&p); }
            Act::Reveal(p) => sys::reveal(&p),
            Act::Edit(p) => { if let Some(e) = sys::sibling("GalaxyVideo") { sys::launch(&e, &format!("--import {}", sys::quote(&p))); } }
            Act::Videos => { let d = sys::videos_dir(); let _ = std::fs::create_dir_all(&d); sys::open(&d); }
            other => return Some(other),
        }
        self.surf.request();
        None
    }

    fn meters(&mut self) {
        if unsafe { IsIconic(self.hwnd) }.as_bool() { return; }
        let l = self.engine.levels.take();
        let mut moved = false;
        for (m, v) in self.view.meters.iter_mut().zip(l) {
            let db = if v > 0.001 { 20.0 * v.log10() } else { -60.0 };
            let n = db.max(*m - 2.0).clamp(-60.0, 0.0);
            moved |= (n - *m).abs() > 0.4;
            *m = n;
        }
        if moved { self.surf.request(); }
    }

    fn handle(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_ENGINE => {
                self.engine.told.store(false, Ordering::SeqCst);
                if unsafe { IsIconic(self.hwnd) }.as_bool() { self.take_status(); self.now_bar(); } else { self.surf.request(); }
            }
            WM_LISTS => { while let Ok(x) = self.lists.1.try_recv() { self.view.lists = x; } self.surf.request(); }
            WM_TOGGLE => { let on = self.view.st.rec == RecPhase::Off; self.engine.send(Cmd::Record(on)); }
            WM_TIMER if w.0 == TIMER_METER => self.meters(),
            WM_TIMER if w.0 == TIMER_SECOND => self.now_bar(),
            WM_COPYDATA => {
                let cds = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
                if cds.dwData != COPY_ACTION || cds.lpData.is_null() || cds.cbData > 1024 { return None; }
                let t = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) });
                if let Some((id, a)) = t.split_once('\n') { self.live_action(id, a); }
                return Some(LRESULT(1));
            }
            WM_SIZE => {
                // minimized: no preview, so the engine rests unless it records or streams
                if w.0 as u32 == SIZE_MINIMIZED { self.asked = (0, 0); self.engine.send(Cmd::Preview(0, 0)); } else { self.surf.request(); }
            }
            WM_SETCURSOR if (l.0 & 0xffff) as u32 == HTCLIENT => {
                use egui::CursorIcon as C;
                let id = match self.cursor {
                    C::Move => IDC_SIZEALL, C::ResizeVertical => IDC_SIZENS, C::ResizeHorizontal => IDC_SIZEWE, C::ResizeNwSe => IDC_SIZENWSE, C::ResizeNeSw => IDC_SIZENESW,
                    C::Text => IDC_IBEAM, C::PointingHand => IDC_HAND, _ => IDC_ARROW,
                };
                unsafe { SetCursor(LoadCursorW(None, id).ok()); }
                return Some(LRESULT(1));
            }
            WM_GETMINMAXINFO => {
                let mmi = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                let s = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i32;
                mmi.ptMinTrackSize = POINT { x: 1000 * s / 96, y: 640 * s / 96 };
            }
            WM_WTSSESSION_CHANGE => match w.0 { 7 => self.engine.send(Cmd::Locked(true)), 8 => self.engine.send(Cmd::Locked(false)), _ => {} },
            WM_CLOSE => {
                self.take_status();
                if !self.view.busy() { return None; }
                self.view.closing = true;
                self.surf.request();
                unsafe { if IsIconic(self.hwnd).as_bool() { let _ = PostMessageW(Some(self.hwnd), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0)); } }
            }
            // Windows shuts down: finish the file first
            WM_ENDSESSION if w.0 != 0 => { self.engine.quit(); self.save(); self.live = None; }
            WM_PAINT => { self.surf.request(); return None; }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            _ => return self.surf.on_message(msg, w, l).then_some(LRESULT(0)),
        }
        Some(LRESULT(0))
    }
}

/// Overwrite a secret before its memory is given back.
fn wipe(s: &mut String) { let mut b = std::mem::take(s).into_bytes(); for x in b.iter_mut() { unsafe { std::ptr::write_volatile(x, 0); } } }

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_DESTROY => { unsafe { PostQuitMessage(0); } return LRESULT(0); }
        WM_DPICHANGED => {
            let r = unsafe { &*(l.0 as *const RECT) };
            unsafe { let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); }
            with(|w| w.surf.request());
            return LRESULT(0);
        }
        _ => {}
    }
    let r = with(|a| a.handle(msg, w, l)).flatten();
    // while the edge is dragged Windows runs its own loop: draw from here
    if msg == WM_SIZE { for a in with(|a| a.frame_if_due()).unwrap_or_default() { outside(a); } }
    r.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) })
}
