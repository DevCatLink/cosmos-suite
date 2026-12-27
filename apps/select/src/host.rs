//! Cosmos Select's app (window, tray, overlay, settings). `run` is used by the thin GalaxySelect.exe
//! and, hosted (no tray, no own keyboard hook), by Cosmos Taskbar on its own thread.
//!
//! Cosmos Select — circle anything on the screen to search, copy, translate or share it.
//! Part of Cosmos Suite for the Galaxy Book S (Windows 11 on ARM).
//!
//! A tiny tray app. Idle it sleeps in GetMessage (no timers, no polling, 0 % CPU); the GPU device,
//! shaders and fonts stay warm (their pages are trimmed from the working set) so a trigger shows the
//! frozen screen quickly. Triggers: Print key, global shortcut, Right Ctrl tap, tray icon, edge handle,
//! starting the exe again (pen button, Start, Cosmos Taskbar), `--now`, `--image "<file>"`.

use crate::{actions, capture, clip, config, edge, hook, imaging, ocr, perf, sys, tray, ui};

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Threading::{GetCurrentProcess, INFINITE};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, w};

use galaxy_window_state::WindowState;

use config::{Config, Hotkey, SuiteLook};
use galaxy_gfx::{Device, Options};
use crate::surface::Surface;
use ui::overlay::{Command, Overlay, SCREEN_TEXTURE, Siblings};
use ui::settings::{SettingsCmd, SettingsState};

/// Small windows that redraw on input.
const GRAPHICS: Options = Options { video: false, fast: false, low_latency: true };

const MAIN_CLASS: PCWSTR = w!("GalaxyStudio.Select");
const OVERLAY_CLASS: PCWSTR = w!("GalaxyStudio.Select.Overlay");
const SETTINGS_CLASS: PCWSTR = w!("GalaxyStudio.Select.Settings");
const EDGE_CLASS: PCWSTR = w!("GalaxyStudio.Select.Edge");

const WM_TRAY: u32 = WM_APP + 10;
const WM_WORKER: u32 = WM_APP + 11;
const WM_WARM: u32 = WM_APP + 12;
const WM_RCTRL: u32 = WM_APP + 13;
const WM_ARGS: u32 = WM_APP + 14;
const TIMER_PERF: usize = 2;
const TIMER_TRAY: usize = 3;
/// Shortly after the overlay opened: is it in front?
const TIMER_FRONT: usize = 4;
/// A shortcut pressed again this soon was meant for an overlay that wasn't there yet.
const DOUBLE_PRESS: Duration = Duration::from_millis(700);
const HOTKEY_ID: i32 = 1;
/// WM_COPYDATA tag for arguments forwarded by a second instance.
const COPY_ARGS: usize = 0x6A1A_5E1E;

const MENU_SELECT: u32 = 1;
const MENU_SETTINGS: u32 = 2;
const MENU_EDGE: u32 = 3;
const MENU_RCTRL: u32 = 4;
const MENU_EXIT: u32 = 5;

enum Source { Screen, File(PathBuf) }

struct App {
    start: Instant,
    cfg: Config,
    look: SuiteLook,
    main: HWND,
    tray: tray::Tray,
    taskbar_created: u32,
    /// The shortcut actually registered (None: taken by another app).
    hotkey: Option<Hotkey>,
    hotkey_note: Option<String>,
    dev: Option<Device>,
    /// Warm egui context + painter for the overlay; attached to a window only while selecting.
    ov_surface: Option<Surface>,
    overlay: Option<Overlay>,
    overlay_hwnd: HWND,
    /// When it was shown, whether it has been the front window since, and how often it asked to be.
    overlay_at: Instant,
    overlay_front: bool,
    overlay_tries: u32,
    overlay_cursor: egui::CursorIcon,
    user_tex: HashMap<u64, ID3D11ShaderResourceView>,
    session: u64,
    sink: ocr::Sink,
    rx: Receiver<ocr::Msg>,
    settings: Option<(Surface, SettingsState)>,
    /// Where the Settings window was left (apps/common/window_state); tracked while it is open.
    settings_place: Option<WindowState>,
    /// "GalaxyStudio.SettingsChanged": another Cosmos app wrote a settings file.
    settings_changed: u32,
    edge: Option<edge::Edge>,
    win_event: Option<isize>,
    perf: Option<perf::Perf>,
    /// Arguments to act on once warm (start-up) or forwarded by a second instance.
    pending_args: Vec<(Vec<String>, bool)>,
    warmed: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` on the app unless it is already borrowed (a re-entrant message while we are inside a
/// handler, e.g. WM_ACTIVATE sent by SetForegroundWindow; those get default handling).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

static HOSTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MAIN_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// Hosted: where the tray balloons go instead (the host shows them its own way).
#[allow(clippy::type_complexity)]
pub static HOST_TOAST: std::sync::OnceLock<Box<dyn Fn(&str, &str) + Send + Sync>> = std::sync::OnceLock::new();
/// Hosted: what happened, for the host's log (never what is on the screen).
#[allow(clippy::type_complexity)]
pub static HOST_LOG: std::sync::OnceLock<Box<dyn Fn(&str) + Send + Sync>> = std::sync::OnceLock::new();

pub(crate) fn note(line: &str) {
    static LINES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if let Some(log) = HOST_LOG.get() && LINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 120 { log(line); }
}

/// Hosted: asked to go idle (frees the GPU and memory until the next use).
const WM_HOST_IDLE: u32 = WM_APP + 15;

pub fn hosted() -> bool { HOSTED.load(std::sync::atomic::Ordering::Relaxed) }

/// Host: open the selection overlay now (same as a Right Ctrl tap).
pub fn trigger() -> bool {
    let h = MAIN_HWND.load(std::sync::atomic::Ordering::Relaxed);
    h != 0 && unsafe { PostMessageW(Some(HWND(h as _)), WM_RCTRL, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// Host: quit the module thread if no overlay or settings window is open (it returns from `run`).
pub fn request_idle_exit() {
    let h = MAIN_HWND.load(std::sync::atomic::Ordering::Relaxed);
    if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_HOST_IDLE, WPARAM(0), LPARAM(0)); } }
}

/// Hosted: a module thread is inside `run` (from its first line, before its window exists).
static HOSTED_RUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MUTEX: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Host: after `run` panicked on the module thread, forget its window and release the instance
/// mutex so the next `run` starts cleanly (the thread's windows died with it).
pub fn reset_after_panic() {
    MAIN_HWND.store(0, std::sync::atomic::Ordering::Relaxed);
    let m = MUTEX.swap(0, std::sync::atomic::Ordering::Relaxed);
    if m != 0 { unsafe { let _ = CloseHandle(HANDLE(m as _)); } }
    HOSTED_RUN.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// Is the module's window up (hosted thread running)?
pub fn running() -> bool { MAIN_HWND.load(std::sync::atomic::Ordering::Relaxed) != 0 }

fn instance() -> HINSTANCE { unsafe { GetModuleHandleW(None).unwrap_or_default().into() } }

fn fatal(msg: &str) -> ! {
    // hosted: never take the host process down; the host catches this and disables the module
    if hosted() { panic!("{msg}"); }
    unsafe { MessageBoxW(None, &HSTRING::from(msg), w!("Cosmos Select"), MB_ICONERROR); }
    std::process::exit(1);
}

fn trim_working_set() { unsafe { let _ = EmptyWorkingSet(GetCurrentProcess()); } }

impl App {
    // ---------- start-up ----------

    fn register_hotkey(&mut self, notify: bool) {
        unsafe { let _ = UnregisterHotKey(Some(self.main), HOTKEY_ID); }
        let try_reg = |h: Hotkey| unsafe { RegisterHotKey(Some(self.main), HOTKEY_ID, HOT_KEY_MODIFIERS(h.mods | MOD_NOREPEAT.0), h.vk).is_ok() };
        let want = self.cfg.hotkey;
        if try_reg(want) {
            self.hotkey = Some(want);
            self.hotkey_note = None;
        } else if want == Hotkey::DEFAULT && try_reg(Hotkey::FALLBACK) {
            self.hotkey = Some(Hotkey::FALLBACK);
            let note = format!("{} is used by another app, so Cosmos Select uses {} instead.", want.label(), Hotkey::FALLBACK.label());
            if notify { self.tray.balloon("Shortcut changed", &note); }
            self.hotkey_note = Some(note);
        } else {
            self.hotkey = None;
            self.hotkey_note = Some(format!("{} is used by another app. Pick another shortcut.", want.label()));
        }
        self.tray.set_tip(&self.tip());
    }

    fn tip(&self) -> String {
        match self.hotkey { Some(h) => format!("Cosmos Select — {}", h.label()), None => "Cosmos Select".into() }
    }

    fn apply_keys(&self) {
        // hosted: the host (Cosmos Taskbar) owns the keyboard hook and calls `trigger`
        if hosted() { return; }
        // (Print must reach the window while a new shortcut is recorded)
        let recording = self.settings.as_ref().is_some_and(|(_, st)| st.recording);
        hook::configure(self.main, WM_RCTRL, self.cfg.rctrl_tap, self.cfg.rctrl_tap_ms, self.cfg.print_key && !recording);
    }

    fn apply_edge(&mut self) {
        if !self.cfg.edge_handle {
            if let Some(e) = self.edge.take() { unsafe { let _ = DestroyWindow(e.hwnd); } }
            return;
        }
        if self.edge.is_none() {
            let hwnd = unsafe {
                CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED, EDGE_CLASS, w!("Cosmos Select handle"),
                    WS_POPUP, 0, 0, 1, 1, None, None, Some(instance()), None)
            };
            let Ok(hwnd) = hwnd else { return };
            let mut e = edge::Edge::new(hwnd);
            e.hidden_fullscreen = edge::foreground_is_fullscreen();
            self.edge = Some(e);
        }
        if self.win_event.is_none() {
            // event-driven (no polling): told whenever another window comes to the front
            let h = unsafe { sys::SetWinEventHook(sys::EVENT_SYSTEM_FOREGROUND, sys::EVENT_SYSTEM_FOREGROUND, 0, on_foreground, 0, 0, sys::WINEVENT_OUTOFCONTEXT | sys::WINEVENT_SKIPOWNPROCESS) };
            if h != 0 { self.win_event = Some(h); }
        }
        let (side, pos) = (self.cfg.edge_side, self.cfg.edge_pos);
        if let Some(e) = self.edge.as_mut() { e.place(side, pos); }
    }

    /// Create the GPU device and warm the overlay's egui (fonts, glyph atlas, shaders), again when
    /// the graphics driver was updated or reset since. False when that fails; the next use retries.
    fn warm(&mut self) -> bool {
        if self.dev.as_ref().is_some_and(|d| d.lost()) { self.drop_gpu(); }
        galaxy_gfx::shader_cache::init(crate::config::dir().join("shaders"));
        if self.dev.is_none() { self.dev = Device::new(GRAPHICS).ok(); }
        if self.ov_surface.is_none() && let Some(dev) = &self.dev {
            match Surface::new(dev, HWND::default()) {
                Ok(mut s) => { s.warm(dev, ui::overlay::warm_ui); self.ov_surface = Some(s); }
                Err(_) => self.dev = None,
            }
        }
        if !self.warmed {
            self.warmed = true;
            trim_working_set();
        }
        self.dev.is_some()
    }

    /// Close our windows and forget everything made from the GPU device.
    fn drop_gpu(&mut self) {
        self.close_overlay();
        self.close_settings();
        self.ov_surface = None;
        self.dev = None;
    }

    /// The device died under an open window: close the frozen picture (it is out of date anyway) and
    /// bring Settings back on a new device.
    fn recover_gpu(&mut self) {
        if !self.dev.as_ref().is_some_and(|d| d.lost()) { return; }
        let settings = self.settings.is_some();
        self.drop_gpu();
        if settings { self.open_settings(); }
    }

    fn handle_args(&mut self, args: Vec<String>, forwarded: bool) {
        let mut acted = false;
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.to_ascii_lowercase().as_str() {
                "--now" => { self.trigger(Source::Screen, "cli"); acted = true; }
                "--image" => { if let Some(p) = it.next() { self.trigger(Source::File(PathBuf::from(p)), "image"); acted = true; } }
                "--settings" => { self.open_settings(); acted = true; }
                "--perf" => { self.enable_perf(); acted = forwarded; }
                "--background" => acted = true,
                "--quit" | "--exit" => { self.menu_command(MENU_EXIT); return; }
                other if !other.starts_with("--") && std::path::Path::new(&a).is_file() => {
                    // "Open with" an image
                    self.trigger(Source::File(PathBuf::from(&a)), "image");
                    acted = true;
                }
                _ => {}
            }
        }
        if !acted {
            if forwarded {
                // started again (pen button, Start menu, taskbar): select right away
                self.trigger(Source::Screen, "relaunch");
            } else {
                let how = self.hotkey.map(|h| format!("Press {}", h.label())).unwrap_or_else(|| "Click the tray icon".into());
                let print = if self.cfg.print_key { ", press Print" } else { "" };
                let extra = if self.cfg.rctrl_tap { ", tap Right Ctrl" } else { "" };
                self.tray.balloon("Cosmos Select is ready", &format!("{how}{print}{extra} or use the edge handle to circle anything on screen."));
            }
        }
    }

    fn enable_perf(&mut self) {
        if self.perf.is_some() { return; }
        let mut p = perf::Perf::new(self.start);
        p.cold_start_ms = Some(self.start.elapsed().as_secs_f64() * 1000.0);
        self.perf = Some(p);
        hook::MEASURE.store(true, std::sync::atomic::Ordering::Relaxed);
        unsafe { SetTimer(Some(self.main), TIMER_PERF, 1000, None); }
    }

    // ---------- overlay ----------

    fn trigger(&mut self, source: Source, how: &'static str) {
        if self.overlay.is_some() {
            // the shortcut again (or a second tap) closes it
            if matches!(source, Source::Screen) {
                if self.overlay_at.elapsed() < DOUBLE_PRESS { note("select: pressed again while opening, stays open"); return; }
                note("select: closed by the shortcut");
                self.close_overlay();
            }
            return;
        }
        let t0 = Instant::now();
        if !self.warm() { note("select: no graphics device"); self.no_graphics(); return; }
        // the edge handle must not end up in the picture
        if let Some(e) = self.edge.as_mut() {
            if e.visible() {
                e.hidden_overlay = true;
                e.update_visibility();
                unsafe { let _ = DwmFlush(); }
            } else {
                e.hidden_overlay = true;
            }
        }
        if !self.open_overlay(source, t0, how)
            && let Some(e) = self.edge.as_mut() { e.hidden_overlay = false; e.update_visibility(); }
    }

    fn no_graphics(&self) { self.tray.balloon("Cosmos Select", "Could not start the graphics. Please try again in a moment."); }

    fn siblings() -> Siblings {
        Siblings {
            photo: actions::sibling("GalaxyPhoto"),
            share: actions::sibling("GalaxyShare"),
            mail: actions::sibling("GalaxyMail"),
            chat: actions::sibling("GalaxyChat"),
            record: actions::sibling("GalaxyRecord"),
        }
    }

    fn open_overlay(&mut self, source: Source, t0: Instant, how: &'static str) -> bool {
        let (mon, rect) = capture::monitor_at_cursor();
        let (img, from_file) = match source {
            Source::Screen => {
                let Some(shot) = capture::capture(self.dev.as_ref(), mon, rect) else {
                    note("select: the screen could not be captured");
                    self.tray.balloon("Cosmos Select", "Could not capture the screen.");
                    return false;
                };
                if let Some(p) = self.perf.as_mut() { p.t.capture_ms = Some(shot.ms); p.t.capture_method = Some(shot.method); }
                (shot.img, false)
            }
            Source::File(path) => match imaging::load(&path, 4096) {
                Ok(i) => (i, true),
                Err(_) => {
                    self.tray.balloon("Cosmos Select", &format!("Could not open {}", path.display()));
                    return false;
                }
            },
        };
        let Some(dev) = self.dev.as_ref() else { return false };
        let Some(srv) = dev.texture(img.w, img.h, DXGI_FORMAT_B8G8R8A8_UNORM, &img.px) else { note("select: no texture for the picture"); self.no_graphics(); return false };
        self.user_tex.insert(SCREEN_TEXTURE, srv);
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        let hwnd = unsafe {
            CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, OVERLAY_CLASS, w!("Cosmos Select"), WS_POPUP,
                rect.left, rect.top, w, h, None, None, Some(instance()), None)
        };
        let Ok(hwnd) = hwnd else { note("select: no window"); self.user_tex.remove(&SCREEN_TEXTURE); return false };
        // no touch/pen ripples or press-and-hold circles while drawing
        for f in sys::FEEDBACK_ALL {
            let off = BOOL(0);
            unsafe { let _ = sys::SetWindowFeedbackSetting(hwnd, f, 0, std::mem::size_of::<BOOL>() as u32, &off as *const _ as _); }
        }
        self.overlay_hwnd = hwnd;
        self.session += 1;
        let img = Arc::new(img);
        self.overlay = Some(Overlay::new(self.session, img.clone(), from_file, self.cfg.start_mode, Self::siblings(), self.cfg.default_action));
        if let Some(s) = self.ov_surface.as_mut() { s.attach(hwnd); }
        // draw the first frame before showing, so the window appears with the picture in it
        self.render_overlay();
        if !self.ov_surface.as_ref().is_some_and(|s| s.presented) {
            // never cover the screen with a window that shows nothing and can't react to Esc
            note("select: the first frame did not reach the window");
            self.close_overlay();
            self.no_graphics();
            return false;
        }
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            sys::take_front(hwnd);
            let _ = SetFocus(Some(hwnd));
            self.overlay_at = Instant::now();
            self.overlay_front = GetForegroundWindow() == hwnd;
            self.overlay_tries = 0;
            SetTimer(Some(self.main), TIMER_FRONT, 60, None);
        }
        note(&format!("select: open after {} ms ({how}), {}", t0.elapsed().as_millis(), if self.overlay_front { "in front" } else { "not in front yet" }));
        if let Some(p) = self.perf.as_mut() { p.t.hotkey_to_overlay_ms = Some(t0.elapsed().as_secs_f64() * 1000.0); p.t.trigger = Some(how); }
        // read the whole picture in the background (EcoQoS) for tap-to-select
        ocr::spawn_ocr(self.sink.clone(), img.clone(), img.full(), self.session, 0, true);
        true
    }

    fn close_overlay(&mut self) {
        self.overlay = None;
        self.user_tex.remove(&SCREEN_TEXTURE);
        if let Some(s) = self.ov_surface.as_mut() { s.attach(HWND::default()); }
        if !self.overlay_hwnd.is_invalid() {
            unsafe { let _ = DestroyWindow(self.overlay_hwnd); }
            self.overlay_hwnd = HWND::default();
        }
        if let Some(e) = self.edge.as_mut() { e.hidden_overlay = false; e.update_visibility(); }
        trim_working_set();
    }

    /// Windows can refuse the front to a window opened from the keyboard while another app is in
    /// use, or hand it back to that app at once: ask again a few times.
    fn check_front(&mut self) {
        let h = self.overlay_hwnd;
        if self.overlay.is_none() || h.is_invalid() { return; }
        unsafe {
            if GetForegroundWindow() != h {
                self.overlay_tries += 1;
                if self.overlay_tries > 6 {
                    // (it stays on top of everything: a click gives it the keyboard)
                    note("select: open, but Windows kept the other app in front");
                    return;
                }
                sys::take_front(h);
                let _ = SetFocus(Some(h));
            }
            if GetForegroundWindow() == h {
                self.overlay_front = true;
                if self.overlay_tries > 0 { note(&format!("select: in front after {} more tries", self.overlay_tries)); self.overlay_tries = 0; }
            }
            // looked at until it had time to settle
            if !self.overlay_front || self.overlay_at.elapsed() < DOUBLE_PRESS { SetTimer(Some(self.main), TIMER_FRONT, 80, None); }
        }
    }

    fn render_overlay(&mut self) {
        let (Some(dev), Some(surf), Some(ov)) = (self.dev.as_ref(), self.ov_surface.as_mut(), self.overlay.as_mut()) else { return };
        let (barrel, touch) = (surf.barrel, surf.touch);
        let mut cmds = Vec::new();
        let out = surf.frame(dev, &self.user_tex, |ui| cmds = ov.ui(ui, barrel, touch));
        if let Some(p) = self.perf.as_mut() { p.frame(surf.last_frame_ms); }
        self.overlay_cursor = out.cursor_icon;
        for c in out.commands {
            if let egui::OutputCommand::CopyText(s) = c { clip::set_text(self.main, &s); }
        }
        self.exec(cmds);
    }

    /// The selected part of the picture.
    fn crop(&self) -> Option<imaging::Bgra> {
        let ov = self.overlay.as_ref()?;
        Some(ov.img.crop(ov.sel_px().unwrap_or(ov.img.full())))
    }

    fn toast(&mut self, msg: &str) {
        if let (Some(ov), Some(s)) = (self.overlay.as_mut(), self.ov_surface.as_ref()) { ov.toast(&s.ctx, msg); }
    }

    fn exec(&mut self, cmds: Vec<Command>) {
        for c in cmds {
            match c {
                Command::Close => { note("select: closed"); self.close_overlay(); }
                Command::Read => {
                    let Some(ov) = self.overlay.as_mut() else { continue };
                    let Some(r) = ov.sel_px() else { continue };
                    ov.reading = true;
                    ocr::spawn_ocr(self.sink.clone(), ov.img.clone(), r, ov.session, ov.generation, false);
                    ocr::spawn_qr(self.sink.clone(), ov.img.clone(), r, ov.session, ov.generation);
                    // show "Reading text…" now, not when the result arrives
                    if let Some(s) = self.ov_surface.as_mut() { s.request(); }
                }
                Command::Google(t) => { actions::open(&actions::google_url(&t)); self.close_overlay(); }
                Command::Translate(t) => { actions::open(&actions::translate_url(&t)); self.close_overlay(); }
                Command::Lens => {
                    // Lens has nothing to paste without the picture: stay open so it can be tried again
                    if !self.crop().is_some_and(|img| clip::set_image(self.main, &img)) { self.toast("Could not copy the image"); continue; }
                    actions::open(actions::LENS_URL);
                    self.close_overlay();
                    self.tray.balloon("Image copied for Google Lens", "Press Ctrl+V on the Google Lens page to search it.");
                }
                Command::CopyText(t) => { let ok = clip::set_text(self.main, &t); self.toast(if ok { "Text copied" } else { "Could not copy the text" }); }
                Command::CopyImage => {
                    let ok = self.crop().is_some_and(|img| clip::set_image(self.main, &img));
                    self.toast(if ok { "Image copied" } else { "Could not copy the image" });
                }
                Command::CopyNumber(n) => { let ok = clip::set_text(self.main, &n); self.toast(if ok { "Number copied" } else { "Could not copy the number" }); }
                Command::Save => {
                    let saved = self.crop().and_then(|img| actions::save(&img));
                    self.toast(if saved.is_some() { "Saved to Pictures\\Galaxy Select" } else { "Could not save the picture" });
                }
                Command::Share(text) => {
                    let Some(file) = self.crop().and_then(|img| actions::handoff_file(&img)) else { continue };
                    let share = self.overlay.as_ref().and_then(|o| o.siblings.share.clone());
                    self.close_overlay();
                    match share {
                        Some(exe) => { actions::launch(&exe, &format!("--send {}", actions::quote(&file))); }
                        None => {
                            if actions::share_windows(self.main, &file, &text).is_err() {
                                self.tray.balloon("Sharing is not available", "The picture was saved for sharing; Cosmos Share makes this easier.");
                            }
                        }
                    }
                }
                Command::EditInPhoto => {
                    let photo = self.overlay.as_ref().and_then(|o| o.siblings.photo.clone());
                    if let (Some(exe), Some(file)) = (photo, self.crop().and_then(|img| actions::handoff_file(&img))) {
                        actions::launch(&exe, &actions::quote(&file));
                    }
                    self.close_overlay();
                }
                Command::MailImage => {
                    let mail = self.overlay.as_ref().and_then(|o| o.siblings.mail.clone());
                    if let (Some(exe), Some(file)) = (mail, self.crop().and_then(|img| actions::handoff_file(&img))) {
                        actions::launch(&exe, &format!("--compose --attach {}", actions::quote(&file)));
                    }
                    self.close_overlay();
                }
                Command::AskChat(text) => {
                    let chat = self.overlay.as_ref().and_then(|o| o.siblings.chat.clone());
                    let copied_text = !text.trim().is_empty() && clip::set_text(self.main, &text);
                    let copied = copied_text || self.crop().is_some_and(|img| clip::set_image(self.main, &img));
                    if !copied { self.toast("Could not copy for Cosmos AI"); continue; }
                    if let Some(exe) = chat { actions::launch(&exe, "--new-tab"); }
                    self.close_overlay();
                    let what = if copied_text { "The text" } else { "The picture" };
                    self.tray.balloon("Copied for Cosmos AI", &format!("{what} is on the clipboard: press Ctrl+V in the new chat."));
                }
                Command::RecordScreen => {
                    let record = self.overlay.as_ref().and_then(|o| o.siblings.record.clone());
                    self.close_overlay();
                    if let Some(exe) = record { actions::launch(&exe, "--start --screen"); }
                }
                Command::OpenUrl(u) => { actions::open(&u); self.close_overlay(); }
                Command::Email(addr) => {
                    let mail = self.overlay.as_ref().and_then(|o| o.siblings.mail.clone());
                    let url = format!("mailto:{addr}");
                    match mail { Some(exe) => { actions::launch(&exe, &format!("\"{url}\"")); } None => { actions::open(&url); } }
                    self.close_overlay();
                }
                Command::Calendar(date, title) => {
                    let details = self.overlay.as_ref().map(|o| o.text.clone()).unwrap_or_default();
                    if actions::add_to_calendar(date, &title, &details) { self.close_overlay(); } else { self.toast("No calendar app opened the event"); }
                }
            }
        }
    }

    fn on_worker(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                ocr::Msg::Ocr { session, generation, full, result } => {
                    let Some(ov) = self.overlay.as_mut().filter(|o| o.session == session) else { continue };
                    if full {
                        if let (Some(p), Ok(r)) = (self.perf.as_mut(), &result) { p.t.ocr_full_ms = Some(r.ms); }
                        ov.words = Some(result.map(|o| o.words).unwrap_or_default());
                    } else if generation == ov.generation {
                        match result {
                            Ok(o) => {
                                if let Some(p) = self.perf.as_mut() { p.t.ocr_ms = Some(o.ms); }
                                ov.set_text(o.text);
                            }
                            Err(e) => { ov.reading = false; ov.error = Some(e); }
                        }
                    }
                }
                ocr::Msg::Qr { session, generation, codes, ms } => {
                    let Some(ov) = self.overlay.as_mut().filter(|o| o.session == session && o.generation == generation) else { continue };
                    ov.qr = codes;
                    if let Some(p) = self.perf.as_mut() { p.t.qr_ms = Some(ms); }
                }
            }
            if let Some(s) = self.ov_surface.as_mut() { s.request(); }
        }
    }

    // ---------- settings ----------

    fn open_settings(&mut self) {
        if let Some((s, _)) = &self.settings {
            // (restoring a maximized window would shrink it)
            unsafe { let _ = ShowWindow(s.hwnd, if IsIconic(s.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW }); let _ = SetForegroundWindow(s.hwnd); }
            return;
        }
        if !self.warm() { self.no_graphics(); return; }
        let Some(dev) = self.dev.as_ref() else { return };
        let scale = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
        let (w, h) = ((640.0 * scale) as i32, (780.0 * scale) as i32);
        let (_, mon) = capture::monitor_at_cursor();
        let (x, y) = (mon.left + ((mon.right - mon.left) - w) / 2, mon.top + ((mon.bottom - mon.top) - h) / 2);
        let hwnd = unsafe {
            CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, SETTINGS_CLASS, w!("Cosmos Select Settings"), WS_OVERLAPPEDWINDOW,
                x, y.max(mon.top), w, h.min(mon.bottom - mon.top), None, None, Some(instance()), None)
        };
        let Ok(hwnd) = hwnd else { return };
        let Ok(mut surf) = Surface::new(dev, hwnd) else { unsafe { let _ = DestroyWindow(hwnd); } return };
        surf.attach(hwnd);
        apply_backdrop(hwnd, &mut surf, self.look.backdrop);
        let (ocr_current, ocr_all) = ocr::languages();
        let st = SettingsState { recording: false, hotkey_note: self.hotkey_note.clone(), ocr_current, ocr_all, autostart: config::autostart() };
        self.settings = Some((surf, st));
        // reopen where it was left (still hidden here, so nothing jumps)
        let place = WindowState::load("Select");
        let max = place.place(hwnd, false);
        self.settings_place = Some(place);
        unsafe { let _ = ShowWindow(hwnd, if max { SW_SHOWMAXIMIZED } else { SW_SHOW }); let _ = SetForegroundWindow(hwnd); }
    }

    fn render_settings(&mut self) {
        let (Some(dev), Some((surf, st))) = (self.dev.as_ref(), self.settings.as_mut()) else { return };
        let mut cfg = self.cfg.clone();
        let mut look = self.look.clone();
        let active = self.hotkey;
        st.hotkey_note = self.hotkey_note.clone();
        let mut cmds = Vec::new();
        let none = HashMap::new();
        let autostart_before = st.autostart;
        surf.frame(dev, &none, |ui| cmds = ui::settings::ui(ui, &mut cfg, &mut look, st, active));
        let autostart = (st.autostart != autostart_before).then_some(st.autostart);
        self.apply_settings(cfg, look, autostart);
        for c in cmds {
            match c {
                SettingsCmd::Open(t) => { actions::open(&t); }
                SettingsCmd::Record(on) => {
                    if let Some((s, st)) = self.settings.as_mut() { st.recording = on; s.request(); }
                    // the current shortcut must reach the window while recording
                    if on { unsafe { let _ = UnregisterHotKey(Some(self.main), HOTKEY_ID); } } else { self.register_hotkey(false); }
                    self.apply_keys();
                }
                SettingsCmd::TryIt => self.trigger(Source::Screen, "settings"),
            }
        }
    }

    /// `autostart`: Some(new state) only when the switch was flipped this frame (the registry is
    /// no longer read on every Settings frame).
    fn apply_settings(&mut self, cfg: Config, look: SuiteLook, autostart: Option<bool>) {
        if cfg == self.cfg && look == self.look && autostart.is_none() { return; }
        let old = std::mem::replace(&mut self.cfg, cfg);
        let changed = old != self.cfg;
        if old.hotkey != self.cfg.hotkey { self.register_hotkey(false); }
        if old.edge_handle != self.cfg.edge_handle || old.edge_side != self.cfg.edge_side { self.apply_edge(); }
        if old.rctrl_tap != self.cfg.rctrl_tap || old.print_key != self.cfg.print_key { self.apply_keys(); }
        if old.rctrl_tap_ms != self.cfg.rctrl_tap_ms { hook::set_tap_ms(self.cfg.rctrl_tap_ms); }
        if changed { self.cfg.save(); }
        if let Some(a) = autostart { config::set_autostart(a); }
        if look != self.look {
            self.look = look;
            // 3 = suite.json
            if self.look.save() { unsafe { let _ = PostMessageW(Some(HWND_BROADCAST), self.settings_changed, WPARAM(3), LPARAM(0)); } }
            self.apply_look();
        }
    }

    /// Another Cosmos app may have changed the shared look.
    fn reload_look(&mut self) {
        let look = SuiteLook::load();
        if look != self.look { self.look = look; self.apply_look(); }
    }

    fn apply_look(&mut self) {
        ui::set_palette(self.look.palette_index());
        if let Some(s) = self.ov_surface.as_ref() { ui::apply_visuals(&s.ctx); }
        if let Some((s, _)) = self.settings.as_mut() {
            ui::apply_visuals(&s.ctx);
            let hwnd = s.hwnd;
            apply_backdrop(hwnd, s, self.look.backdrop);
            s.request();
        }
    }

    /// A key pressed while recording a new shortcut.
    fn record_key(&mut self, vk: u32) {
        let Some((s, st)) = self.settings.as_mut() else { return };
        if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5) { return; }
        st.recording = false;
        s.request();
        self.apply_keys();
        if vk == VK_ESCAPE.0 as u32 { self.register_hotkey(false); return; }
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let mut mods = 0;
        if down(VK_LWIN) || down(VK_RWIN) { mods |= config::MOD_WIN; }
        if down(VK_CONTROL) { mods |= config::MOD_CONTROL; }
        if down(VK_MENU) { mods |= config::MOD_ALT; }
        if down(VK_SHIFT) { mods |= config::MOD_SHIFT; }
        if mods == 0 && vk == VK_SNAPSHOT.0 as u32 {
            // Print has its own switch (Windows doesn't deliver it as a registered shortcut)
            self.cfg.print_key = true;
            self.cfg.save();
            self.register_hotkey(false);
            self.apply_keys();
            return;
        }
        // a plain letter would stop that letter from typing anywhere
        let standalone_ok = matches!(vk, 0x70..=0x87);
        if mods == 0 && !standalone_ok {
            self.register_hotkey(false);
            self.hotkey_note = Some("Use at least one of Ctrl, Alt, Shift or Win (or an F-key / Print Screen).".into());
            return;
        }
        self.cfg.hotkey = Hotkey { mods, vk };
        self.cfg.save();
        self.register_hotkey(false);
    }

    fn close_settings(&mut self) {
        if let Some((s, st)) = self.settings.take() {
            if let Some(p) = self.settings_place.take() { p.save_now(); }
            if st.recording { self.register_hotkey(false); self.apply_keys(); }
            unsafe { let _ = DestroyWindow(s.hwnd); }
        }
        trim_working_set();
    }

    // ---------- loop ----------

    fn render_due(&mut self) {
        if self.overlay.is_some() && self.ov_surface.as_ref().is_some_and(|s| s.due()) { self.render_overlay(); }
        if self.settings.as_ref().is_some_and(|(s, _)| s.due()) { self.render_settings(); }
        if self.overlay.is_some() || self.settings.is_some() { self.recover_gpu(); }
    }

    fn next_wait(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut at: Option<Instant> = None;
        if self.overlay.is_some() { at = self.ov_surface.as_ref().and_then(|s| s.repaint_at); }
        if let Some(t) = self.settings.as_ref().and_then(|(s, _)| s.repaint_at) { at = Some(at.map_or(t, |a| a.min(t))); }
        at.map(|t| t.saturating_duration_since(now))
    }

    fn menu_command(&mut self, id: u32) {
        match id {
            MENU_SELECT => self.trigger(Source::Screen, "tray-menu"),
            MENU_SETTINGS => self.open_settings(),
            MENU_EDGE => { self.cfg.edge_handle = !self.cfg.edge_handle; self.cfg.save(); self.apply_edge(); }
            MENU_RCTRL => { self.cfg.rctrl_tap = !self.cfg.rctrl_tap; self.cfg.save(); self.apply_keys(); }
            MENU_EXIT => unsafe {
                self.close_overlay();
                self.close_settings();
                self.tray.remove();
                hook::uninstall();
                PostQuitMessage(0);
            },
            _ => {}
        }
        if let Some((s, _)) = self.settings.as_mut() { s.request(); }
    }

    fn handle(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if hwnd == self.main { return self.handle_main(msg, w, l); }
        if hwnd == self.overlay_hwnd && !hwnd.is_invalid() { return self.handle_overlay(msg, w, l); }
        if self.settings.as_ref().is_some_and(|(s, _)| s.hwnd == hwnd) { return self.handle_settings(hwnd, msg, w, l); }
        if self.edge.as_ref().is_some_and(|e| e.hwnd == hwnd) { return self.handle_edge(msg, w, l); }
        None
    }

    fn handle_main(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_HOTKEY => self.trigger(Source::Screen, "hotkey"),
            WM_RCTRL => self.trigger(Source::Screen, "right-ctrl"),
            WM_HOST_IDLE => { if self.overlay.is_none() && self.settings.is_none() { unsafe { PostQuitMessage(0); } } }
            WM_WORKER => self.on_worker(),
            WM_WARM => {
                // (a failure here, e.g. while signing in, is told and retried at the first use)
                let _ = self.warm();
                for (args, fwd) in std::mem::take(&mut self.pending_args) { self.handle_args(args, fwd); }
            }
            WM_ARGS => {
                for (args, fwd) in std::mem::take(&mut self.pending_args) { self.handle_args(args, fwd); }
            }
            WM_TRAY => {
                let ev = (l.0 & 0xffff) as u32;
                if ev == sys::NIN_SELECT || ev == sys::NIN_KEYSELECT {
                    // let the click (and an open overflow flyout) settle so it is not in the picture
                    unsafe { SetTimer(Some(self.main), TIMER_TRAY, 150, None); }
                }
            }
            WM_TIMER => match w.0 {
                TIMER_TRAY => { unsafe { let _ = KillTimer(Some(self.main), TIMER_TRAY); } self.trigger(Source::Screen, "tray"); }
                TIMER_FRONT => { unsafe { let _ = KillTimer(Some(self.main), TIMER_FRONT); } self.check_front(); }
                TIMER_PERF => { let open = self.overlay.is_some(); if let Some(p) = self.perf.as_mut() { p.tick(open); } }
                _ => {}
            },
            WM_COPYDATA => {
                let cds = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
                if cds.dwData != COPY_ARGS { return None; }
                // started without arguments: no data, and a null pointer
                let words = if cds.lpData.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) } };
                let s = String::from_utf16_lossy(words);
                let args: Vec<String> = s.split('\n').filter(|a| !a.is_empty()).map(String::from).collect();
                self.pending_args.push((args, true));
                unsafe { let _ = PostMessageW(Some(self.main), WM_ARGS, WPARAM(0), LPARAM(0)); }
                return Some(LRESULT(1));
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
                if msg == WM_DISPLAYCHANGE && self.overlay.is_some() { note("select: closed, the display changed"); self.close_overlay(); }
                let (side, pos) = (self.cfg.edge_side, self.cfg.edge_pos);
                if let Some(e) = self.edge.as_mut() { e.place(side, pos); }
            }
            m if m == self.settings_changed && m != 0 => {
                if w.0 == 0 || w.0 == 3 { self.reload_look(); }
            }
            m if m == self.taskbar_created && m != 0 => self.tray.add(&self.tip()),
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn handle_overlay(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SETCURSOR if (l.0 & 0xffff) as u32 == HTCLIENT => {
                let id = match self.overlay_cursor {
                    egui::CursorIcon::PointingHand => IDC_HAND,
                    egui::CursorIcon::Text => IDC_IBEAM,
                    egui::CursorIcon::Crosshair => IDC_CROSS,
                    egui::CursorIcon::Grab | egui::CursorIcon::Grabbing | egui::CursorIcon::Move => IDC_SIZEALL,
                    _ => IDC_ARROW,
                };
                unsafe { SetCursor(LoadCursorW(None, id).ok()); }
                Some(LRESULT(1))
            }
            WM_ACTIVATE if (w.0 & 0xffff) as u32 == WA_INACTIVE => {
                // not used yet: Windows gives the front back to the app before; `check_front` asks again
                if !self.overlay_front || self.overlay_at.elapsed() < DOUBLE_PRESS { note("select: lost the front while opening, stays open"); return Some(LRESULT(0)); }
                // another window came to the front (Alt+Tab, a notification): stop covering the screen
                note("select: closed, another window came to the front");
                self.close_overlay();
                Some(LRESULT(0))
            }
            WM_CLOSE => { self.close_overlay(); Some(LRESULT(0)) }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_ACTIVATE as isize)),
            _ => {
                let s = self.ov_surface.as_mut()?;
                if s.on_message(msg, w, l) { Some(LRESULT(0)) } else { None }
            }
        }
    }

    fn handle_settings(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let recording = self.settings.as_ref().is_some_and(|(_, st)| st.recording);
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN if recording => { self.record_key(w.0 as u32); Some(LRESULT(0)) }
            // Print Screen only ever arrives as a key release
            WM_KEYUP | WM_SYSKEYUP if recording && w.0 == VK_SNAPSHOT.0 as usize => { self.record_key(w.0 as u32); Some(LRESULT(0)) }
            WM_SYSCHAR | WM_CHAR if recording => Some(LRESULT(0)),
            WM_ACTIVATE if recording && (w.0 & 0xffff) as u32 == WA_INACTIVE => {
                // left without pressing a shortcut: the current one works again
                if let Some((s, st)) = self.settings.as_mut() { st.recording = false; s.request(); }
                self.register_hotkey(false);
                self.apply_keys();
                None
            }
            WM_CLOSE => { self.close_settings(); Some(LRESULT(0)) }
            WM_MOVE => { if let Some(p) = &self.settings_place { p.changed(); } None }
            WM_SIZE | WM_PAINT => {
                if msg == WM_SIZE && let Some(p) = &self.settings_place { p.changed(); }
                if let Some((s, _)) = self.settings.as_mut() { s.request(); }
                if msg == WM_PAINT { unsafe { let _ = ValidateRect(Some(hwnd), None); } }
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                let r = unsafe { &*(l.0 as *const RECT) };
                unsafe { let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); }
                Some(LRESULT(0))
            }
            WM_ACTIVATE if (w.0 & 0xffff) as u32 != WA_INACTIVE => {
                // another Cosmos Suite app may have changed the shared look
                self.reload_look();
                None
            }
            WM_GETMINMAXINFO => {
                let mmi = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                let s = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
                mmi.ptMinTrackSize = POINT { x: 420 * s / 96, y: 360 * s / 96 };
                Some(LRESULT(0))
            }
            _ => {
                let (s, _) = self.settings.as_mut()?;
                if s.on_message(msg, w, l) { Some(LRESULT(0)) } else { None }
            }
        }
    }

    fn handle_edge(&mut self, msg: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        let cursor_y = || { let mut p = POINT::default(); unsafe { let _ = GetCursorPos(&mut p); } p.y };
        match msg {
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_LBUTTONDOWN => { let y = cursor_y(); self.edge.as_mut()?.press(y); }
            WM_MOUSEMOVE => { let y = cursor_y(); self.edge.as_mut()?.drag(y); }
            WM_LBUTTONUP => match self.edge.as_mut()?.release() {
                Some(pos) => { self.cfg.edge_pos = pos; self.cfg.save(); }
                None => self.trigger(Source::Screen, "edge"),
            },
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn on_foreground(&mut self) {
        let fs = edge::foreground_is_fullscreen();
        if let Some(e) = self.edge.as_mut()
            && e.hidden_fullscreen != fs { e.hidden_fullscreen = fs; e.update_visibility(); }
    }
}

/// Mica / Acrylic behind the Settings window (transparent egui background), or solid true black.
fn apply_backdrop(hwnd: HWND, surf: &mut Surface, b: config::Backdrop) {
    unsafe {
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let kind: i32 = match b { config::Backdrop::Solid => 1, config::Backdrop::Mica => 2, config::Backdrop::Acrylic => 3 };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as _, 4);
        if b == config::Backdrop::Solid {
            let black: u32 = 0;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &black as *const _ as _, 4);
            let m = sys::MARGINS::default();
            let _ = sys::DwmExtendFrameIntoClientArea(hwnd, &m);
            surf.painter.clear = [0.0, 0.0, 0.0, 1.0];
        } else {
            let none: u32 = 0xFFFF_FFFF; // DWMWA_COLOR_DEFAULT
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &none as *const _ as _, 4);
            let m = sys::MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            let _ = sys::DwmExtendFrameIntoClientArea(hwnd, &m);
            surf.painter.clear = [0.0; 4];
        }
    }
}

unsafe extern "system" fn on_foreground(_: isize, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    with_app(|a| a.on_foreground());
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // The tray menu runs a modal loop: show it without holding the app borrowed.
    if msg == WM_TRAY && (l.0 & 0xffff) as u32 == WM_CONTEXTMENU {
        let pt = POINT { x: (w.0 & 0xffff) as i16 as i32, y: ((w.0 >> 16) & 0xffff) as i16 as i32 };
        let items = with_app(|a| {
            let sel = match a.hotkey { Some(h) => format!("Select now\t{}", h.label()), None => "Select now".into() };
            vec![
                (MENU_SELECT, sel, false),
                (MENU_SETTINGS, "Settings".to_string(), false),
                (0, String::new(), false),
                (MENU_EDGE, "Edge handle".to_string(), a.cfg.edge_handle),
                (MENU_RCTRL, "Right Ctrl tap".to_string(), a.cfg.rctrl_tap),
                (0, String::new(), false),
                (MENU_EXIT, "Exit".to_string(), false),
            ]
        });
        if let Some(items) = items {
            let id = tray::menu(hwnd, pt, &items);
            with_app(|a| a.menu_command(id));
        }
        return LRESULT(0);
    }
    match with_app(|a| a.handle(hwnd, msg, w, l)) {
        Some(Some(r)) => r,
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn register_classes() {
    let inst = instance();
    let icon = unsafe { LoadIconW(Some(inst), PCWSTR(1 as _)).unwrap_or_default() };
    let arrow = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };
    for (name, style) in [(MAIN_CLASS, WNDCLASS_STYLES(0)), (OVERLAY_CLASS, WNDCLASS_STYLES(0)), (SETTINGS_CLASS, CS_HREDRAW | CS_VREDRAW), (EDGE_CLASS, WNDCLASS_STYLES(0))] {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style,
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            hIcon: icon,
            hCursor: arrow,
            lpszClassName: name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc); }
    }
}

/// Hand our arguments to the running instance (it opens the overlay, so the pen button and the
/// Start menu work like the shortcut).
fn forward(args: &[String]) {
    let text: Vec<u16> = args.join("\n").encode_utf16().collect();
    for _ in 0..40 {
        if let Ok(h) = unsafe { FindWindowW(MAIN_CLASS, PCWSTR::null()) } {
            let cds = COPYDATASTRUCT { dwData: COPY_ARGS, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as _ };
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 3000, None);
            }
            return;
        }
        // the first instance may still be starting
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Run Cosmos Select until it quits. `hosted`: inside Cosmos Taskbar (own thread, no tray icon,
/// no autostart seeding, no own Right-Ctrl hook; a running standalone GalaxySelect.exe is asked
/// to quit first). Standalone: a second start forwards its arguments and returns.
pub fn run(args: Vec<String>, hosted_mode: bool, start: Instant) {
    HOSTED.store(hosted_mode, std::sync::atomic::Ordering::Relaxed);
    // a second trigger while the first one is still starting up is a double tap, not another instance
    if hosted_mode && HOSTED_RUN.swap(true, std::sync::atomic::Ordering::Relaxed) { note("select: still starting"); return; }
    unsafe {
        let mut mutex = sys::CreateMutexW(std::ptr::null(), BOOL(0), w!("Local\\GalaxyStudio.Select"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !hosted_mode {
                forward(&args);
                return;
            }
            // a standalone GalaxySelect.exe runs: ask it to quit, then take over
            forward(&["--quit".to_string()]);
            for _ in 0..30 {
                let _ = CloseHandle(mutex);
                std::thread::sleep(Duration::from_millis(100));
                mutex = sys::CreateMutexW(std::ptr::null(), BOOL(0), w!("Local\\GalaxyStudio.Select"));
                if GetLastError() != ERROR_ALREADY_EXISTS { break; }
            }
        }
        MUTEX.store(mutex.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if !hosted_mode { let _ = sys::SetCurrentProcessExplicitAppUserModelID(w!("GalaxyStudio.Select")); }
        register_classes();
        let main = CreateWindowExW(WS_EX_TOOLWINDOW, MAIN_CLASS, w!("Cosmos Select"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance()), None)
            .unwrap_or_else(|_| fatal("Cosmos Select could not create its window."));
        MAIN_HWND.store(main.0 as isize, std::sync::atomic::Ordering::Relaxed);
        note(&format!("select: started after {} ms", start.elapsed().as_millis()));
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let settings_changed = RegisterWindowMessageW(w!("GalaxyStudio.SettingsChanged"));
        // let Explorer's TaskbarCreated broadcast and our second instance's WM_COPYDATA through
        let _ = ChangeWindowMessageFilterEx(main, taskbar_created, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(main, WM_COPYDATA, MSGFLT_ALLOW, None);

        let mut cfg = Config::load();
        if !cfg.autostart_seeded && !hosted_mode {
            // a background tool: start with Windows by default (Settings has the switch)
            config::set_autostart(true);
            cfg.autostart_seeded = true;
            cfg.save();
        }
        let look = SuiteLook::load();
        ui::set_palette(look.palette_index());
        let (tx, rx) = channel();
        let perf_on = args.iter().any(|a| a.eq_ignore_ascii_case("--perf")) || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1");
        let app = App {
            start, cfg, look, main, tray: tray::Tray::new(main, WM_TRAY, !hosted_mode), taskbar_created, hotkey: None, hotkey_note: None,
            dev: None, ov_surface: None, overlay: None, overlay_hwnd: HWND::default(), overlay_at: start, overlay_front: false, overlay_tries: 0, overlay_cursor: egui::CursorIcon::Default,
            user_tex: HashMap::new(), session: 0, sink: ocr::Sink { tx, hwnd: main.0 as isize, msg: WM_WORKER }, rx,
            settings: None, settings_place: None, settings_changed, edge: None, win_event: None, perf: None, pending_args: vec![(args, false)], warmed: false,
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        with_app(|a| {
            a.register_hotkey(true);
            a.apply_keys();
            a.apply_edge();
            if perf_on { a.enable_perf(); }
        });
        std::thread::spawn(actions::prune_handoff);
        // warm up (GPU, fonts) after the tray icon is visible, then act on the arguments
        let _ = PostMessageW(Some(main), WM_WARM, WPARAM(0), LPARAM(0));

        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    // hosted: used again just as the host asked us to go idle
                    if hosted_mode && with_app(|a| a.overlay.is_some()) == Some(true) { continue; }
                    // hosted: free everything on this thread so the host can run us again later
                    with_app(|a| { a.close_overlay(); a.close_settings(); hook::uninstall(); });
                    if let Some(h) = with_app(|a| a.win_event.take()).flatten() { let _ = sys::UnhookWinEvent(h); }
                    APP.with(|a| *a.borrow_mut() = None);
                    note("select: at rest");
                    MAIN_HWND.store(0, std::sync::atomic::Ordering::Relaxed);
                    let _ = DestroyWindow(main);
                    MUTEX.store(0, std::sync::atomic::Ordering::Relaxed);
                    let _ = CloseHandle(mutex);
                    if hosted_mode { HOSTED_RUN.store(false, std::sync::atomic::Ordering::Relaxed); }
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            with_app(|a| a.render_due());
            let wait = with_app(|a| a.next_wait()).flatten();
            let ms = wait.map(|d| d.as_millis().min(u32::MAX as u128) as u32).unwrap_or(INFINITE);
            if ms > 0 { MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE); }
        }
    }
}
