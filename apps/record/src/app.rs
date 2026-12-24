//! The Cosmos Record controls: hotkeys, toolbar, region/window picker, countdown, cards, overlays,
//! screenshots, Now Bar item and Settings. Raw Win32 windows drawn with egui on Direct3D 11 +
//! DirectComposition (no winit), all on one UI thread: the main thread of GalaxyRecord.exe, or a
//! thread the library starts inside Cosmos Taskbar (see HOSTING.md). Idle it sleeps in the message
//! loop (no timers, no polling, 0 % CPU) under EcoQoS. Recording itself runs in the engine
//! process (`rec`).
//!
//! Triggers: Ctrl+Shift+R (record/stop), Ctrl+Alt+Shift+S (screenshot), Ctrl+Shift+B (save the
//! instant replay), the tray icon, starting the exe again (shows the toolbar), and
//! `--start [--region|--window|--screen]`, `--stop`, `--toggle`, `--screenshot [...]`,
//! `--save-replay`, `--settings`, `--perf` (Cosmos Taskbar / Cosmos Select quick actions).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::{ID3D11ShaderResourceView, ID3D11Texture2D};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFStartup};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use shell::{NIN_KEYSELECT, NIN_SELECT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

use config::{Config, Hotkey, SuiteLook, TargetMode};
use galaxy_gfx::Device;
use crate::surface::Surface;
use imaging::Bgra;
use crate::rec::{self, Event, Recorder, Target};
use crate::{clip, config, hooks, imaging, live, perf, shell, shot, sys, tray, ui};
use crate::host::{Host, HostCmd, Phase as PubPhase, ToastInfo};
use ui::card::{self, Card};
use ui::picker::{Pick, Picker, Purpose};
use ui::pill::{self, PillState};
use ui::settings::{KeyFor, SettingsState};

pub(crate) const MAIN_CLASS: PCWSTR = w!("GalaxyStudio.Record");
const POPUP_CLASS: PCWSTR = w!("GalaxyStudio.Record.Popup");
const SETTINGS_CLASS: PCWSTR = w!("GalaxyStudio.Record.Settings");

const WM_TRAY: u32 = WM_APP + 10;
const WM_REC: u32 = WM_APP + 11;
const WM_REPLAY: u32 = WM_APP + 12;
const WM_KEYVIS: u32 = WM_APP + 13;
const WM_ARGS: u32 = WM_APP + 14;
/// A command from the host (`RecordHandle`), queued in `Host`.
pub(crate) const WM_HOST: u32 = WM_APP + 15;
/// Cosmos Update finished a check / download (standalone only).
const WM_UPD: u32 = WM_APP + 16;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WTS_SESSION_LOCK: usize = 7;
const WTS_SESSION_UNLOCK: usize = 8;

const PBT_APMPOWERSTATUSCHANGE: usize = 0x0A;

/// Instant replay is restarted by itself this many times in a row before the owner hears about it.
const REPLAY_TRIES: u32 = 3;

const TIMER_COUNT: usize = 1;
const TIMER_PERF: usize = 2;
const TIMER_POWER: usize = 3;
const TIMER_TRAY: usize = 4;
/// Now Bar refresh while recording (1 Hz, as SUITE.md asks).
const TIMER_LIVE: usize = 5;

const HK_RECORD: i32 = 1;
const HK_SHOT: i32 = 2;
const HK_REPLAY: i32 = 3;
/// Only while recording / drawing (Esc also cancels a countdown without the toolbar).
const HK_DRAW: i32 = 4;
const HK_ESC: i32 = 5;
const HK_UNDO: i32 = 6;
/// WM_COPYDATA tag for arguments forwarded by a second instance.
pub(crate) const COPY_ARGS: usize = 0x6A1A_5E1F;

const MENU_RECORD: u32 = 1;
const MENU_REGION: u32 = 2;
const MENU_WINDOW: u32 = 3;
const MENU_SHOT: u32 = 4;
const MENU_STOP: u32 = 5;
const MENU_PAUSE: u32 = 6;
const MENU_REPLAY_SAVE: u32 = 7;
const MENU_REPLAY: u32 = 8;
const MENU_FOLDER: u32 = 9;
const MENU_SETTINGS: u32 = 10;
const MENU_EXIT: u32 = 11;
const MENU_STUDIO: u32 = 12;

/// A window drawn with egui.
struct Win { hwnd: HWND, surf: Surface }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase { Idle, Countdown, Recording, Stopping }

struct App {
    start: Instant,
    cfg: Config,
    look: SuiteLook,
    main: HWND,
    /// Standalone only; hosted, the host's taskbar is the entry point.
    tray: Option<tray::Tray>,
    host: Host,
    /// Asked to hand over to a host: exit once idle.
    exit_when_idle: bool,
    taskbar_created: u32,
    hotkeys: [Option<Hotkey>; 4],
    key_notes: Vec<(KeyFor, String)>,
    dev: Option<Device>,
    user_tex: HashMap<u64, ID3D11ShaderResourceView>,

    pill: Option<Win>,
    ps: PillState,
    picker: Option<(Win, Picker, Bgra, isize, RECT)>,
    card: Option<(Win, Card)>,
    card_img: Option<Bgra>,
    countdown: Option<Win>,
    keys: Option<(Win, ui::hud::Keys)>,
    draw: Option<(Win, ui::hud::Drawing)>,
    bubble: Option<(Win, bool)>,
    settings: Option<(Win, SettingsState)>,

    phase: Phase,
    rec: Option<Recorder>,
    rec_rx: Receiver<Event>,
    rec_tx: Sender<Event>,
    replay: Option<Recorder>,
    replay_rx: Receiver<Event>,
    replay_tx: Sender<Event>,
    /// Failed starts (or crashes) of the replay buffer in a row.
    replay_fails: u32,
    count_left: u32,
    armed: bool,
    /// Where the recording is on screen (for the webcam bubble).
    target_rect: RECT,
    disk_ok: bool,
    pending_target: Option<Target>,
    warned_battery: bool,
    warned_heat: bool,
    hot_ticks: u32,
    locked: bool,
    drag: Option<(POINT, POINT)>,
    perf: Option<perf::Perf>,
    /// The Now Bar activity while recording.
    live: Option<live::Live>,
    pending_args: Vec<(Vec<String>, bool)>,
    /// Cosmos Update for the standalone app (hosted, Record's controls are part of the taskbar
    /// and update with it; the engine exe needs no updater of its own).
    upd: Option<galaxy_update::ui::Updater>,
}

/// Frosted glass like Cosmos Taskbar's pop-ups: its "Frosted glass" switch (on by default), Windows'
/// Transparency effects on, Battery saver off, and composition available on this thread.
fn glass_wanted() -> bool {
    let taskbar_on = std::fs::read(config::suite_dir().join("Taskbar").join("settings.json")).ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("frosted").and_then(|f| f.as_bool())).unwrap_or(true);
    taskbar_on && !crate::glass::broken() && crate::glass::transparency_on() && !crate::glass::battery_saver() && crate::glass::init()
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` on the app unless it is already borrowed (a re-entrant message while we are inside a
/// handler; those get default handling).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn instance() -> HINSTANCE { unsafe { GetModuleHandleW(None).unwrap_or_default().into() } }

fn trim_working_set() { unsafe { let _ = EmptyWorkingSet(GetCurrentProcess()); } }

/// The display scale at a point of the virtual screen. Windows are laid out with the scale of the
/// display they open on (`Surface` draws with it too), which may differ from the main display's.
fn scale_at(x: i32, y: i32) -> f32 {
    let (mut dx, mut dy) = (96u32, 96u32);
    unsafe { let _ = GetDpiForMonitor(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut dx, &mut dy); }
    dx.max(96) as f32 / 96.0
}

fn center(r: &RECT) -> (i32, i32) { ((r.left + r.right) / 2, (r.top + r.bottom) / 2) }

fn cursor() -> POINT { let mut p = POINT::default(); unsafe { let _ = GetCursorPos(&mut p); } p }

fn work_area(mon: HMONITOR) -> RECT {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { let _ = GetMonitorInfoW(mon, &mut mi); }
    mi.rcWork
}

/// Is the app in front covering all of this monitor (so the taskbar is hidden there)?
fn full_screen_app(mon: &RECT) -> bool {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() { return false; }
        let mut c = [0u16; 32];
        let n = GetClassNameW(h, &mut c).max(0) as usize;
        if matches!(String::from_utf16_lossy(&c[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "GalaxyStudio.Desktop" | "GalaxyStudio.Desktop.Wallpaper") { return false; }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        // the host's own windows (the Shell's wallpaper, the taskbar) are not a full-screen app
        if pid == std::process::id() { return false; }
        let r = win_pos(h);
        r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom
    }
}

fn win_pos(h: HWND) -> RECT { let mut r = RECT::default(); unsafe { let _ = GetWindowRect(h, &mut r); } r }

fn destroy(w: Option<Win>) { if let Some(w) = w { unsafe { let _ = DestroyWindow(w.hwnd); } } }

/// Downscaled copy (box filter) for card thumbnails.
fn small(img: &Bgra, max_w: u32) -> Bgra {
    let f = img.w.div_ceil(max_w).max(1);
    let (w, h) = ((img.w / f).max(1), (img.h / f).max(1));
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 3];
            for dy in 0..f { for dx in 0..f {
                let o = (((y * f + dy) * img.w + x * f + dx) * 4) as usize;
                for (a, p) in acc.iter_mut().zip(&img.px[o..o + 3]) { *a += *p as u32; }
            } }
            let o = ((y * w + x) * 4) as usize;
            for c in 0..3 { px[o + c] = (acc[c] / (f * f)) as u8; }
            px[o + 3] = 255;
        }
    }
    Bgra { w, h, px }
}

impl App {
    // ---------- start-up ----------

    fn register_hotkeys(&mut self) {
        let wanted = [(HK_RECORD, self.cfg.hotkey_record, KeyFor::Record, true), (HK_SHOT, self.cfg.hotkey_shot, KeyFor::Shot, true),
                      (HK_REPLAY, self.cfg.hotkey_replay, KeyFor::Replay, self.cfg.replay),
                      (HK_DRAW, self.cfg.hotkey_draw, KeyFor::Draw, self.phase == Phase::Recording)];
        self.key_notes.clear();
        for (i, (id, hk, which, on)) in wanted.into_iter().enumerate() {
            unsafe { let _ = UnregisterHotKey(Some(self.main), id); }
            self.hotkeys[i] = None;
            if !on { continue; }
            if unsafe { RegisterHotKey(Some(self.main), id, HOT_KEY_MODIFIERS(hk.mods | MOD_NOREPEAT.0), hk.vk) }.is_ok() {
                self.hotkeys[i] = Some(hk);
            } else {
                self.key_notes.push((which, format!("{} is used by another app. Pick another shortcut.", hk.label())));
            }
        }
        if let Some(t) = &self.tray { t.set_tip(&self.tip()); }
    }

    fn tip(&self) -> String {
        match self.phase {
            Phase::Recording => "Cosmos Record — recording (click to stop)".into(),
            _ => match self.hotkeys[0] { Some(h) => format!("Cosmos Record — {}", h.label()), None => "Cosmos Record".into() },
        }
    }

    /// The graphics driver restarted: everything drawn with the old device stays black. Give every
    /// open window a new one.
    fn check_device(&mut self) {
        if !self.dev.as_ref().is_some_and(|d| d.lost()) { return; }
        let Ok(dev) = Device::hardware(crate::GRAPHICS) else { return };
        self.user_tex.clear();
        if let Some((_, _, img, ..)) = &self.picker
            && let Some(v) = dev.texture(img.w, img.h, DXGI_FORMAT_B8G8R8A8_UNORM, &img.px) { self.user_tex.insert(ui::picker::SCREEN_TEXTURE, v); }
        if let Some((_, Card::Saved(s))) = &mut self.card { s.thumb = None; }
        if let Some((_, have)) = &mut self.bubble { *have = false; }
        for w in self.windows_mut() { let _ = w.surf.renew(&dev); }
        self.dev = Some(dev);
    }

    fn warm(&mut self) {
        self.check_device();
        if self.dev.is_none() {
            galaxy_gfx::shader_cache::init(crate::config::dir().join("shaders"));
            match Device::new(crate::GRAPHICS) {
                Ok(d) => {
                    self.dev = Some(d);
                }
                Err(e) => {
                    // never take the host down: report and carry on without windows
                    let msg = format!("Cosmos Record could not start its graphics: {e}");
                    if !self.host.toast(&ToastInfo::Info { title: "Cosmos Record".into(), text: msg.clone() })
                        && let Some(t) = &self.tray { t.balloon("Cosmos Record", &msg); }
                }
            }
        }
    }

    fn handle_args(&mut self, args: Vec<String>, forwarded: bool) {
        let lower: Vec<String> = args.iter().map(|a| a.to_ascii_lowercase()).collect();
        let mode = if lower.iter().any(|a| a == "--region") { Some(TargetMode::Region) }
            else if lower.iter().any(|a| a == "--window") { Some(TargetMode::Window) }
            else if lower.iter().any(|a| a == "--screen") { Some(TargetMode::Screen) } else { None };
        let has = |s: &str| lower.iter().any(|a| a == s);
        if has("--perf") { self.enable_perf(); }
        if has("--exit-for-host") {
            // Cosmos Taskbar wants to host the controls: leave now, or after this recording
            if self.phase == Phase::Idle { self.menu_command(MENU_EXIT); } else { self.exit_when_idle = true; }
            return;
        }
        if let Some(i) = lower.iter().position(|a| a == "--live-action") {
            // from the Now Bar: only act on our current activity
            let id = args.get(i + 1).cloned().unwrap_or_default();
            let action = lower.get(i + 2).cloned().unwrap_or_default();
            if self.live.as_ref().is_some_and(|l| l.id == id) {
                match action.as_str() {
                    "stop" => self.stop_recording(),
                    "pause" => self.pill_cmd(pill::Cmd::Pause(true)),
                    "resume" => self.pill_cmd(pill::Cmd::Pause(false)),
                    "mic_on" => self.pill_cmd(pill::Cmd::Mic(true)),
                    "mic_off" => self.pill_cmd(pill::Cmd::Mic(false)),
                    "pen_on" => self.pill_cmd(pill::Cmd::Draw(true)),
                    "pen_off" => self.pill_cmd(pill::Cmd::Draw(false)),
                    "pen_undo" => self.pill_cmd(pill::Cmd::UndoDrawing),
                    "pen_clear" => self.pill_cmd(pill::Cmd::ClearDrawing),
                    "cam_on" => self.pill_cmd(pill::Cmd::Cam(true)),
                    "cam_off" => self.pill_cmd(pill::Cmd::Cam(false)),
                    a => {
                        // a colour also takes the pen in hand
                        if let Some(i) = a.strip_prefix("pen_color:").and_then(|n| n.parse().ok()).filter(|&i: &usize| i < pill::PENS.len()) {
                            self.pill_cmd(pill::Cmd::Pen(i));
                            self.pill_cmd(pill::Cmd::Draw(true));
                        }
                    }
                }
                // our own toolbar shows the same buttons
                if self.live.is_some() { self.resize_pill(); }
            }
            return;
        }
        if has("--start") { self.start_recording(mode); }
        else if has("--stop") { self.stop_recording(); }
        else if has("--toggle") { self.toggle(); }
        else if has("--screenshot") { self.screenshot(mode.unwrap_or(TargetMode::Screen)); }
        else if has("--save-replay") { self.save_replay(); }
        else if has("--settings") { self.open_settings(); }
        else if has("--small") { config::set_last_mode(false); self.show_pill(); }
        else if has("--background") || (has("--perf") && !forwarded) {}
        else { self.open_last(); }
    }

    fn enable_perf(&mut self) {
        if self.perf.is_some() { return; }
        let mut p = perf::Perf::new(self.start);
        p.cold_start_ms = Some(self.start.elapsed().as_secs_f64() * 1000.0);
        self.perf = Some(p);
        unsafe { SetTimer(Some(self.main), TIMER_PERF, 1000, None); }
    }

    // ---------- windows ----------

    /// A borderless, always-on-top popup drawn with egui. `click_through`: input passes to the
    /// windows below. `capture`: false = hidden from screen capture (our own UI).
    fn popup(&mut self, rect: RECT, activate: bool, click_through: bool, capture: bool) -> Option<Win> {
        self.warm();
        let mut ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        if !activate { ex |= WS_EX_NOACTIVATE; }
        if click_through { ex |= WS_EX_LAYERED | WS_EX_TRANSPARENT; }
        let hwnd = unsafe {
            CreateWindowExW(ex, POPUP_CLASS, w!("Cosmos Record"), WS_POPUP, rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top,
                None, None, Some(instance()), None)
        }.ok()?;
        unsafe {
            if click_through { let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA); }
            // no touch ripples or press-and-hold circles on our own windows
            for f in [FEEDBACK_TOUCH_CONTACTVISUALIZATION, FEEDBACK_TOUCH_TAP, FEEDBACK_TOUCH_DOUBLETAP, FEEDBACK_TOUCH_PRESSANDHOLD,
                      FEEDBACK_TOUCH_RIGHTTAP, FEEDBACK_PEN_PRESSANDHOLD, FEEDBACK_PEN_TAP, FEEDBACK_GESTURE_PRESSANDTAP] {
                let off = BOOL(0);
                let _ = SetWindowFeedbackSetting(hwnd, f, 0, std::mem::size_of::<BOOL>() as u32, Some(&off as *const _ as _));
            }
        }
        if !capture { sys::exclude_from_capture(hwnd); }
        let Some(mut surf) = self.dev.as_ref().and_then(|d| Surface::new(d, hwnd).ok()) else {
            unsafe { let _ = DestroyWindow(hwnd); }
            return None;
        };
        surf.attach(hwnd);
        Some(Win { hwnd, surf })
    }

    fn show(w: &Win, activate: bool) {
        if !activate { unsafe { SendMessageW(w.hwnd, WM_NCACTIVATE, Some(WPARAM(1)), Some(LPARAM(0))); } }
        unsafe { let _ = ShowWindow(w.hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE }); }
    }

    // ---------- host ----------

    /// A short message: the host's pop-up (hosted), the tray balloon (standalone) or our card.
    fn notify(&mut self, title: &str, text: &str) {
        if self.host.toast(&ToastInfo::Info { title: title.into(), text: text.into() }) { return; }
        match &self.tray {
            Some(t) => t.balloon(title, text),
            None => self.show_card(Card::Info { title: title.into(), body: text.into(), since: Instant::now() }, None),
        }
    }

    /// Publish the state to the host (`RecordHandle::state`) and tell it.
    fn changed(&mut self) {
        let phase = match self.phase {
            Phase::Idle => PubPhase::Idle,
            Phase::Countdown => PubPhase::Countdown(self.count_left),
            Phase::Recording if self.ps.paused => PubPhase::Paused,
            Phase::Recording => PubPhase::Recording,
            Phase::Stopping => PubPhase::Stopping,
        };
        let elapsed = self.rec.as_ref().map(|r| r.elapsed_secs()).unwrap_or(0.0);
        let preset = self.rec.as_ref().map(|r| r.spec.preset.clone());
        self.host.publish(phase, elapsed, preset, self.replay.is_some());
    }

    fn host_cmd(&mut self, c: HostCmd) {
        match c {
            HostCmd::Start(m) => self.start_recording(m),
            HostCmd::Stop => self.stop_recording(),
            HostCmd::Pause(b) => { if self.phase == Phase::Recording { self.pill_cmd(pill::Cmd::Pause(b)); } }
            HostCmd::Screenshot(m) => self.screenshot(m),
            HostCmd::SaveReplay => self.save_replay(),
            HostCmd::Toolbar => self.open_last(),
            HostCmd::Settings => self.open_settings(),
            HostCmd::Args(a) => self.handle_args(a, true),
            HostCmd::Quit => self.menu_command(MENU_EXIT),
        }
    }

    // ---------- the pill ----------

    fn pill_rect(&self) -> RECT {
        let (w, h) = pill::size(&self.ps);
        let px = |s: f32| ((w * s) as i32, (h * s) as i32);
        if let Some(p) = &self.pill {
            let r = win_pos(p.hwnd);
            let (pw, ph) = px(unsafe { GetDpiForWindow(p.hwnd) }.max(96) as f32 / 96.0);
            return RECT { left: r.left, top: r.top, right: r.left + pw, bottom: r.top + ph };
        }
        let (mon, mr) = shot::monitor_at_cursor();
        let wa = work_area(mon);
        let c = center(&mr);
        let (pw, ph) = px(scale_at(c.0, c.1));
        let (x, y) = self.cfg.pill_pos.filter(|&(x, y)| x >= mr.left - pw / 2 && x < mr.right - 40 && y >= mr.top && y < mr.bottom - 40)
            .unwrap_or((wa.left + ((wa.right - wa.left) - pw) / 2, wa.top));
        RECT { left: x, top: y, right: x + pw, bottom: y + ph }
    }

    /// The recorder was opened: the toolbar or the big window, whichever was used last. While the
    /// small one records, its toolbar is what is wanted.
    fn open_last(&mut self) {
        if self.phase == Phase::Idle && self.pill.is_none() && config::big_was_last() && crate::studio::open() { return; }
        self.show_pill();
    }

    fn show_pill(&mut self) {
        self.ps.replay = self.replay.is_some();
        if let Some(p) = &self.pill {
            unsafe { let _ = SetWindowPos(p.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); }
            self.resize_pill();
            return;
        }
        if self.phase == Phase::Idle {
            self.ps.target = self.cfg.target;
            self.ps.sound = self.cfg.system_audio;
            self.ps.mic = self.cfg.mic;
            self.ps.cam = self.cfg.webcam;
            self.ps.cam_available = self.cfg.webcam;
        }
        let r = self.pill_rect();
        if let Some(w) = self.popup(r, false, false, false) {
            Self::show(&w, false);
            self.pill = Some(w);
        }
    }

    fn resize_pill(&mut self) {
        let r = self.pill_rect();
        if let Some(p) = self.pill.as_mut() {
            unsafe { let _ = SetWindowPos(p.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); }
            p.surf.request();
        }
    }

    fn close_pill(&mut self) {
        if let Some(p) = &self.pill { let r = win_pos(p.hwnd); self.cfg.pill_pos = Some((r.left, r.top)); self.cfg.save(); }
        destroy(self.pill.take());
        trim_working_set();
    }

    fn pill_cmd(&mut self, c: pill::Cmd) {
        use pill::Cmd as C;
        match c {
            C::Studio => { self.close_pill(); let _ = crate::studio::open(); }
            C::Record => self.start_recording(Some(self.ps.target)),
            C::Stop => self.stop_recording(),
            C::Pause(b) => {
                if let Some(r) = &self.rec { r.set_pause(b); }
                self.ps.paused = b;
                self.update_tray();
            }
            C::Mic(b) => {
                self.ps.mic = b;
                match &self.rec {
                    Some(r) if self.phase != Phase::Idle => {
                        r.set_mic(b);
                        self.publish_live();
                        if b && !r.spec.system_audio && !r.spec.mic_on {
                            self.notify("Microphone", "This recording has no sound track. Turn the microphone on before you start next time.");
                        }
                    }
                    _ => { self.cfg.mic = b; self.cfg.save(); }
                }
            }
            C::Sound(b) => { self.ps.sound = b; self.cfg.system_audio = b; self.cfg.save(); }
            C::Cam(b) => {
                self.ps.cam = b;
                match &self.rec {
                    Some(r) if self.phase != Phase::Idle => { r.set_cam(b); if b { self.open_bubble(); } else { destroy(self.bubble.take().map(|b| b.0)); } }
                    _ => { self.cfg.webcam = b; self.cfg.save(); }
                }
            }
            C::Draw(b) => self.set_draw(b),
            C::Pen(i) => { self.ps.pen = i; self.cfg.pen = i; if let Some((_, d)) = self.draw.as_mut() { d.pen = i; } }
            C::UndoDrawing => { if let Some((w, d)) = self.draw.as_mut() { d.undo(); w.surf.request(); } }
            C::ClearDrawing => { if let Some((w, d)) = self.draw.as_mut() { d.clear(); w.surf.request(); } }
            C::Screenshot => self.screenshot(self.ps.target),
            C::Target(t) => { self.ps.target = t; self.cfg.target = t; self.cfg.save(); }
            C::Settings => self.open_settings(),
            C::Close => self.close_pill(),
            C::DragStart => { if let Some(p) = &self.pill { let r = win_pos(p.hwnd); self.drag = Some((cursor(), POINT { x: r.left, y: r.top })); } }
            C::Drag => {
                if let (Some((c0, w0)), Some(p)) = (self.drag, &self.pill) {
                    let c = cursor();
                    let (x, y) = (w0.x + c.x - c0.x, w0.y + c.y - c0.y);
                    unsafe { let _ = SetWindowPos(p.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
                    self.cfg.pill_pos = Some((x, y));
                    // dragged onto a display with another scale: fit the window to its content again
                    let (r, want) = (win_pos(p.hwnd), self.pill_rect());
                    if (r.right, r.bottom) != (want.right, want.bottom) { self.resize_pill(); }
                }
            }
            C::SaveReplay => self.save_replay(),
        }
        self.publish_live();
        if let Some(p) = self.pill.as_mut() { p.surf.request(); }
        if matches!(c, C::Draw(_) | C::Stop | C::Record) { self.resize_pill(); }
    }

    // ---------- recording ----------

    fn toggle(&mut self) {
        // with the big window open the shortcut is for that one
        if self.phase == Phase::Idle && crate::studio::toggle_recording() { return; }
        if self.phase == Phase::Idle { self.start_recording(None); } else { self.stop_recording(); }
    }

    fn start_recording(&mut self, mode: Option<TargetMode>) {
        if self.phase != Phase::Idle || self.picker.is_some() { return; }
        match mode.unwrap_or(self.cfg.target) {
            TargetMode::Screen => { let (m, _) = shot::monitor_at_cursor(); self.begin(Target::Monitor(m.0 as isize)); }
            m => self.open_picker(Purpose::Record, m),
        }
    }

    fn spec(&self, target: Target, output: rec::Output, preset: config::Preset) -> rec::Spec {
        let (fps, kbps, codec) = preset.params();
        let c = &self.cfg;
        rec::Spec {
            target, output, preset: preset.name().to_string(), fps, kbps, codec, cursor: c.cursor, hide_border: c.hide_border,
            system_audio: c.system_audio, app_audio: c.app_audio,
            mic: rec::MicSpec { device: c.mic_device.clone(), gain: c.mic_gain, gate_db: c.noise_gate.then_some(c.gate_db), denoise: c.denoise },
            mic_on: c.mic, mic_track: c.mic_track, taps: c.taps,
            cam: rec::CamSpec { device: c.cam_device.clone(), size: c.cam_size.frac(), mirror: c.cam_mirror },
            cam_on: c.webcam, cam_pos: c.cam_pos,
        }
    }

    fn begin(&mut self, target: Target) {
        if self.phase != Phase::Idle { return; }
        let dir = sys::videos_dir();
        if !self.disk_ok
            && let Some(free) = sys::free_bytes(&dir).filter(|&b| b < 2 * sys::GB) {
                self.pending_target = Some(target);
                self.show_card(Card::Question(card::Question {
                    ask: card::Ask::DiskLow, title: "Little disk space".into(),
                    body: format!("Only {} free. A 10-minute recording at 1080p60 takes about 1.2 GB.", ui::size(free)),
                    yes: "Record anyway".into(), no: "Cancel".into(),
                }), None);
                return;
            }
        self.disk_ok = false;
        // the replay buffer pauses while a recording runs (one capture at a time)
        self.replay = None;
        let pw = sys::power();
        let preset = self.cfg.effective_preset(pw.on_ac);
        let path = sys::new_file(&dir, "Cosmos Record", "mp4");
        self.target_rect = rec::target_rect(&target);
        let spec = self.spec(target, rec::Output::File(path), preset);
        self.ps.note = (preset != self.cfg.preset).then(|| format!("{} fps on battery", preset.params().0));
        self.rec = Some(Recorder::arm(spec, self.rec_tx.clone(), (self.main, WM_REC)));
        self.armed = false;
        self.warned_battery = false;
        self.warned_heat = false;
        self.hot_ticks = 0;
        self.count_left = self.cfg.countdown;
        self.phase = Phase::Countdown;
        self.changed();
        self.ps.mode = pill::Mode::Countdown(self.count_left);
        self.ps.paused = false;
        self.ps.drawing = false;
        self.ps.elapsed = 0.0;
        // inside Cosmos Taskbar the Now Bar has all the buttons: no floating toolbar over the screen
        if self.host.hosted { self.close_pill(); } else { self.show_pill(); self.resize_pill(); }
        if self.count_left > 0 {
            self.esc_key(true);
            let (cx, cy) = center(&self.target_rect);
            let d = (200.0 * scale_at(cx, cy)) as i32;
            if let Some(w) = self.popup(RECT { left: cx - d / 2, top: cy - d / 2, right: cx + d / 2, bottom: cy + d / 2 }, false, true, false) {
                Self::show(&w, false);
                self.countdown = Some(w);
            }
            unsafe { SetTimer(Some(self.main), TIMER_COUNT, 1000, None); }
        }
    }

    fn count_tick(&mut self) {
        self.count_left = self.count_left.saturating_sub(1);
        self.ps.mode = pill::Mode::Countdown(self.count_left);
        if let Some(p) = self.pill.as_mut() { p.surf.request(); }
        if let Some(c) = self.countdown.as_mut() { c.surf.request(); }
        if self.count_left == 0 {
            unsafe { let _ = KillTimer(Some(self.main), TIMER_COUNT); }
            destroy(self.countdown.take());
            self.esc_key(false);
            if self.armed { self.go(); }
        }
    }

    fn go(&mut self) {
        let Some(r) = &self.rec else { return };
        // let the countdown window vanish from the screen first
        unsafe { let _ = DwmFlush(); }
        r.go();
        let window = matches!(r.spec.target, Target::Window(_));
        let (mic_on, cam_on) = (r.spec.mic_on, r.spec.cam_on);
        self.phase = Phase::Recording;
        self.ps.mode = pill::Mode::Recording;
        self.ps.mic = mic_on;
        self.ps.cam = cam_on;
        self.ps.cam_available = self.cfg.webcam || cam_on;
        let keys = self.cfg.keys.then_some((self.main, WM_KEYVIS));
        // tap ripples are watched by the engine (it draws them); only the key overlay lives here
        hooks::start(false, keys);
        if self.cfg.keys && !window { self.open_keys(); }
        if cam_on { self.open_bubble(); }
        self.resize_pill();
        self.update_tray();
        self.live = Some(live::Live::new(live::Who::Recorder));
        self.register_hotkeys();
        self.publish_live();
        unsafe {
            SetTimer(Some(self.main), TIMER_POWER, 10_000, None);
            SetTimer(Some(self.main), TIMER_LIVE, 1000, None);
        }
    }

    fn publish_live(&self) {
        let (Some(l), Some(r)) = (&self.live, &self.rec) else { return };
        let (_, h) = r.out();
        let detail = if h > 0 { format!("{}p{} · {}", h, r.fps(), r.spec.preset) } else { r.spec.preset.clone() };
        // a recording that began without any sound track can't take a microphone later
        let mic = (r.spec.system_audio || r.spec.mic_on).then_some(self.ps.mic);
        l.publish(r.clock(), &live::Look { mode: live::Mode::Recording, detail, paused: self.ps.paused, held: self.locked, mic,
            pen: Some((self.ps.drawing, self.ps.pen)), cam: self.ps.cam_available.then_some(self.ps.cam) });
    }

    fn stop_recording(&mut self) {
        match self.phase {
            Phase::Idle | Phase::Stopping => return,
            _ => {}
        }
        if let Some(r) = &self.rec { r.stop(); }
        self.phase = Phase::Stopping;
        self.end_ui();
        self.changed();
    }

    /// Close everything that belongs to a running recording.
    fn end_ui(&mut self) {
        unsafe { let _ = KillTimer(Some(self.main), TIMER_COUNT); let _ = KillTimer(Some(self.main), TIMER_LIVE); }
        self.live = None;
        hooks::stop();
        unsafe { let _ = UnregisterHotKey(Some(self.main), HK_DRAW); }
        self.hotkeys[3] = None;
        destroy(self.countdown.take());
        destroy(self.keys.take().map(|k| k.0));
        self.set_draw(false);
        self.esc_key(false);
        destroy(self.bubble.take().map(|b| b.0));
        self.user_tex.remove(&ui::hud::CAM_TEXTURE);
        self.ps.mode = pill::Mode::Idle;
        self.close_pill();
        self.update_tray();
        self.cfg.save();
        if self.exit_when_idle && self.phase == Phase::Idle { self.host.push(HostCmd::Quit); }
    }

    fn update_tray(&mut self) {
        let on = matches!(self.phase, Phase::Recording | Phase::Countdown);
        let tip = if self.ps.paused && on { "Cosmos Record — paused".to_string() } else { self.tip() };
        if let Some(t) = &self.tray { t.set_recording(on, &tip); }
        self.changed();
    }

    fn on_rec_event(&mut self, e: Event) {
        match e {
            Event::Armed { notes } => {
                self.armed = true;
                if !notes.is_empty() && notes.iter().any(|n| n.contains("CPU path") || n.contains("HEVC")) {
                    self.notify("Cosmos Record", &notes.join("\n"));
                }
                if self.phase == Phase::Countdown && self.count_left == 0 { self.go(); }
            }
            Event::Failed(msg) => {
                self.rec = None;
                if self.phase != Phase::Idle { self.phase = Phase::Idle; self.end_ui(); }
                self.notify("Could not record", &msg);
                self.resume_replay();
            }
            Event::Cancelled => {
                self.rec = None;
                self.phase = Phase::Idle;
                self.end_ui();
                self.resume_replay();
            }
            Event::Finished { path, thumb, secs, bytes, note } => {
                self.rec = None;
                self.host.set_problem(note.clone());
                if self.phase != Phase::Idle { self.phase = Phase::Idle; self.end_ui(); }
                self.host.set_saved(path.clone());
                self.show_saved(path, card::Kind::Video, secs, bytes, note, thumb);
                self.resume_replay();
            }
            Event::Preview(h) => self.open_preview(h),
            Event::PreviewFrame => { if let Some((b, _)) = self.bubble.as_mut() { b.surf.request(); } }
            Event::Notice(n) => self.notify("Cosmos Record", &n),
            Event::Tick { .. } => self.changed(),
            Event::Crashed { path, secs } => {
                self.rec = None;
                if self.phase != Phase::Idle { self.phase = Phase::Idle; self.end_ui(); }
                let msg = match &path {
                    Some(_) => format!("Recording stopped unexpectedly. The file was saved up to {}.", ui::clock(secs)),
                    None => "Recording stopped unexpectedly and nothing could be saved.".to_string(),
                };
                self.host.set_problem(Some(msg.clone()));
                match path {
                    Some(p) => {
                        let bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        self.show_saved(p, card::Kind::Video, secs, bytes, Some(msg), None);
                    }
                    None => self.notify("Cosmos Record", &msg),
                }
                self.resume_replay();
            }
            Event::ReplaySaved { .. } => {}
        }
    }

    fn open_preview(&mut self, h: isize) {
        let Some(dev) = self.dev.as_ref() else { return };
        let srv = unsafe {
            let mut t: Option<ID3D11Texture2D> = None;
            dev.device.OpenSharedResource(HANDLE(h as _), &mut t).ok().and(t).and_then(|t| {
                let mut v = None;
                dev.device.CreateShaderResourceView(&t, None, Some(&mut v)).ok().and(v)
            })
        };
        if let Some(v) = srv {
            self.user_tex.insert(ui::hud::CAM_TEXTURE, v);
            if let Some((w, have)) = self.bubble.as_mut() { *have = true; w.surf.request(); }
        }
    }

    // ---------- instant replay ----------

    fn start_replay(&mut self) {
        if !self.cfg.replay || self.replay.is_some() || self.phase != Phase::Idle || self.replay_fails >= REPLAY_TRIES { return; }
        let pw = sys::power();
        if !pw.on_ac && !self.cfg.replay_on_battery { return; }
        let (m, _) = shot::monitor_at_cursor();
        let mut spec = self.spec(Target::Monitor(m.0 as isize), rec::Output::Replay { secs: self.cfg.replay_secs, dir: sys::videos_dir() }, config::Preset::BatterySaver);
        // the buffer is plain screen + laptop sound: never the microphone (it would be listening all
        // the time), no camera, ripples or separate tracks
        spec.mic_on = false;
        spec.cam_on = false;
        spec.taps = false;
        spec.mic_track = false;
        spec.hide_border = true;
        spec.system_audio = self.cfg.system_audio;
        self.replay = Some(Recorder::arm(spec, self.replay_tx.clone(), (self.main, WM_REPLAY)));
        if self.locked && let Some(r) = &self.replay { r.set_lock_pause(true); }
        unsafe { SetTimer(Some(self.main), TIMER_POWER, 10_000, None); }
        self.changed();
    }

    fn resume_replay(&mut self) { self.start_replay(); }

    fn save_replay(&mut self) {
        match &self.replay {
            Some(r) => r.save_replay(),
            None => self.notify("Instant replay is off", "Turn on \"Instant replay\" in Cosmos Record Settings."),
        }
    }

    /// The replay buffer ended by itself: `power_tick` starts it again (a display was unplugged, the
    /// graphics driver restarted…). Only when that keeps failing say so, once, and leave it off.
    fn replay_failed(&mut self, msg: &str) {
        self.replay = None;
        self.replay_fails += 1;
        if self.replay_fails == REPLAY_TRIES {
            self.notify("Instant replay stopped", &format!("{msg} Turn instant replay off and on to try again."));
        }
        self.changed();
    }

    fn on_replay_event(&mut self, e: Event) {
        match e {
            Event::Armed { .. } => { if let Some(r) = &self.replay { r.go(); } }
            Event::ReplaySaved { result, thumb } => match result {
                Ok(path) => {
                    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    let secs = self.replay.as_ref().map(|r| r.replay_secs()).unwrap_or(0.0);
                    self.show_saved(path, card::Kind::Replay, secs, bytes, None, thumb);
                }
                Err(e) => self.notify("Could not save the replay", &e),
            },
            Event::Failed(msg) => self.replay_failed(&msg),
            // it runs again: earlier failures no longer count
            Event::Tick { elapsed, .. } if elapsed > 30.0 => self.replay_fails = 0,
            Event::Notice(n) => self.notify("Instant replay", &n),
            Event::Crashed { .. } => self.replay_failed("The recorder stopped unexpectedly."),
            _ => {}
        }
    }

    // ---------- screenshots and the picker ----------

    fn screenshot(&mut self, mode: TargetMode) {
        if self.picker.is_some() { return; }
        match mode {
            TargetMode::Screen => {
                self.warm();
                let t = Instant::now();
                let (mon, rect) = shot::monitor_at_cursor();
                let img = shot::capture(self.dev.as_ref(), mon, rect).map(|s| s.img);
                if let Some(p) = self.perf.as_mut() { p.shot_ms = Some(t.elapsed().as_secs_f64() * 1000.0); }
                match img { Some(img) => self.save_shot(img), None => self.notify("Cosmos Record", "Could not capture the screen.") }
            }
            m => self.open_picker(Purpose::Screenshot, m),
        }
    }

    fn save_shot(&mut self, img: Bgra) {
        let path = sys::new_file(&sys::shots_dir(), "Cosmos Record", "png");
        if imaging::save_png(&img, &path).is_err() {
            self.notify("Cosmos Record", "Could not save the screenshot.");
            return;
        }
        if self.cfg.shot_clipboard { clip::set_image(self.main, &img); }
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let thumb = small(&img, 320);
        self.card_img = Some(img);
        self.show_saved(path, card::Kind::Screenshot, 0.0, bytes, None, Some(thumb));
    }

    fn open_picker(&mut self, purpose: Purpose, mode: TargetMode) {
        self.warm();
        let t = Instant::now();
        let (mon, rect) = shot::monitor_at_cursor();
        let windows = shot::windows_on(rect);
        let Some(shot) = shot::capture(self.dev.as_ref(), mon, rect) else {
            self.notify("Cosmos Record", "Could not capture the screen.");
            return;
        };
        let Some(srv) = self.dev.as_ref().and_then(|d| d.texture(shot.img.w, shot.img.h, DXGI_FORMAT_B8G8R8A8_UNORM, &shot.img.px)) else { return };
        self.user_tex.insert(ui::picker::SCREEN_TEXTURE, srv);
        let Some(w) = self.popup(rect, true, false, false) else {
            self.user_tex.remove(&ui::picker::SCREEN_TEXTURE);
            return;
        };
        let picker = Picker::new(purpose, mode, (shot.img.w, shot.img.h), windows);
        unsafe {
            let _ = ShowWindow(w.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(w.hwnd);
            let _ = SetFocus(Some(w.hwnd));
        }
        self.picker = Some((w, picker, shot.img, mon.0 as isize, rect));
        if let Some(p) = self.perf.as_mut() { p.picker_ms = Some(t.elapsed().as_secs_f64() * 1000.0); }
    }

    fn close_picker(&mut self) {
        destroy(self.picker.take().map(|p| p.0));
        self.user_tex.remove(&ui::picker::SCREEN_TEXTURE);
        trim_working_set();
    }

    fn picked(&mut self, pick: Pick) {
        let Some((w, p, img, mon, _)) = self.picker.take() else { return };
        destroy(Some(w));
        self.user_tex.remove(&ui::picker::SCREEN_TEXTURE);
        match p.purpose {
            Purpose::Record => {
                let t = match pick {
                    Pick::Region([x, y, w, h]) => Target::Region { mon, x, y, w, h },
                    Pick::Window(h, _) => Target::Window(h),
                    Pick::Screen => Target::Monitor(mon),
                };
                self.begin(t);
            }
            Purpose::Screenshot => {
                let r = match pick { Pick::Region(r) | Pick::Window(_, r) => Some(r), Pick::Screen => None };
                let out = match r {
                    Some([x, y, w, h]) => img.crop(imaging::PxRect { x: x.max(0) as u32, y: y.max(0) as u32, w: w.max(1) as u32, h: h.max(1) as u32 }),
                    None => img,
                };
                self.save_shot(out);
            }
        }
        trim_working_set();
    }

    // ---------- cards ----------

    fn show_saved(&mut self, path: PathBuf, kind: card::Kind, secs: f64, bytes: u64, note: Option<String>, thumb: Option<Bgra>) {
        let edit_app = match kind {
            card::Kind::Screenshot => sys::sibling("GalaxyPhoto").map(|_| "Cosmos Photo"),
            _ => sys::sibling("GalaxyVideo").map(|_| "Cosmos Studio"),
        };
        if kind != card::Kind::Screenshot { self.card_img = None; }
        let info = ToastInfo::Saved { path: path.clone(), video: kind != card::Kind::Screenshot, secs, bytes, note: note.clone() };
        if self.host.toast(&info) { return; }
        let c = Card::Saved(card::Saved {
            path, kind, secs, bytes, note, thumb: thumb.as_ref().map(|t| (t.w, t.h)), edit_app,
            files: sys::sibling("GalaxyFiles").is_some(), share: sys::sibling("GalaxyShare").is_some(), confirm_delete: false, since: Instant::now(),
        });
        self.show_card(c, thumb);
    }

    fn show_card(&mut self, c: Card, thumb: Option<Bgra>) {
        destroy(self.card.take().map(|c| c.0));
        self.warm();
        self.user_tex.remove(&card::THUMB_TEXTURE);
        if let (Some(t), Some(dev)) = (thumb, self.dev.as_ref())
            && let Some(v) = dev.texture(t.w, t.h, DXGI_FORMAT_B8G8R8A8_UNORM, &t.px) { self.user_tex.insert(card::THUMB_TEXTURE, v); }
        // hosted: just above the taskbar's corner; else the work area's bottom right (the card window
        // has its own 12 pt shadow margin)
        let (right, bottom) = self.host.anchor().unwrap_or_else(|| {
            let wa = work_area(shot::monitor_at_cursor().0);
            (wa.right, wa.bottom)
        });
        let s = scale_at(right - 1, bottom - 1);
        let (w, h) = card::size(&c);
        let (pw, ph) = ((w * s) as i32, (h * s) as i32);
        let r = RECT { left: right - pw, top: bottom - ph, right, bottom };
        if let Some(win) = self.popup(r, false, false, false) {
            Self::show(&win, false);
            self.card = Some((win, c));
        }
    }

    fn close_card(&mut self) {
        destroy(self.card.take().map(|c| c.0));
        self.user_tex.remove(&card::THUMB_TEXTURE);
        self.card_img = None;
        trim_working_set();
    }

    fn card_cmd(&mut self, c: card::Cmd) {
        use card::Cmd as C;
        let path = match self.card.as_ref() { Some((_, Card::Saved(s))) => Some((s.path.clone(), s.kind)), _ => None };
        match (c, path) {
            (C::Open, Some((p, _))) => {
                match sys::sibling("GalaxyGallery") { Some(g) if sys::launch(&g, &sys::quote(&p)) => {} _ => { sys::open(&p); } }
                self.close_card();
            }
            (C::Edit, Some((p, kind))) => {
                let ok = if kind == card::Kind::Screenshot {
                    sys::sibling("GalaxyPhoto").is_some_and(|e| sys::launch(&e, &sys::quote(&p)))
                } else {
                    sys::sibling("GalaxyVideo").is_some_and(|e| sys::launch(&e, &format!("--import {}", sys::quote(&p))))
                };
                if !ok { sys::open(&p); }
                self.close_card();
            }
            (C::Reveal, Some((p, _))) => { sys::reveal(&p); self.close_card(); }
            (C::Share, Some((p, _))) => {
                if let Some(e) = sys::sibling("GalaxyShare") { sys::launch(&e, &format!("--send {}", sys::quote(&p))); }
                self.close_card();
            }
            (C::Delete, Some((p, _))) => {
                let ok = sys::recycle(&p);
                self.close_card();
                if ok { self.notify("Moved to the Recycle Bin", &p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()); }
                else { self.notify("Could not delete", "The file may be open in another app."); }
            }
            (C::Copy, _) => { if let Some(img) = &self.card_img { clip::set_image(self.main, img); } }
            (C::Yes(card::Ask::DiskLow), _) => {
                self.close_card();
                if let Some(t) = self.pending_target.take() { self.disk_ok = true; self.begin(t); }
            }
            (C::No(card::Ask::DiskLow), _) => { self.pending_target = None; self.close_card(); }
            (C::Yes(_), _) => {
                if let Some(r) = &self.rec { r.set_fps(30); }
                self.ps.note = Some("30 fps".into());
                self.close_card();
            }
            _ => self.close_card(),
        }
    }

    // ---------- webcam bubble, keys, drawing ----------

    fn open_bubble(&mut self) {
        if self.bubble.is_some() { return; }
        let Some(r) = &self.rec else { return };
        self.target_rect = rec::target_rect(&r.spec.target);
        let tr = self.target_rect;
        let th = (tr.bottom - tr.top).max(100) as f32;
        let d = (self.cfg.cam_size.frac() * th).max(64.0) as i32;
        let (fx, fy) = r.cam_pos();
        let cx = tr.left + (fx * (tr.right - tr.left) as f32) as i32;
        let cy = tr.top + (fy * (tr.bottom - tr.top) as f32) as i32;
        let rect = RECT { left: cx - d / 2, top: cy - d / 2, right: cx + d / 2, bottom: cy + d / 2 };
        if let Some(w) = self.popup(rect, false, false, false) {
            Self::show(&w, false);
            let have = self.user_tex.contains_key(&ui::hud::CAM_TEXTURE);
            self.bubble = Some((w, have));
        }
        self.raise_pill();
    }

    fn bubble_cmd(&mut self, c: ui::hud::BubbleCmd) {
        let Some((w, _)) = &self.bubble else { return };
        match c {
            ui::hud::BubbleCmd::DragStart => { let r = win_pos(w.hwnd); self.drag = Some((cursor(), POINT { x: r.left, y: r.top })); }
            ui::hud::BubbleCmd::Drag => {
                let Some((c0, w0)) = self.drag else { return };
                let c = cursor();
                let (x, y) = (w0.x + c.x - c0.x, w0.y + c.y - c0.y);
                unsafe { let _ = SetWindowPos(w.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
                let r = win_pos(w.hwnd);
                if let Some(rc) = &self.rec {
                    let tr = rec::target_rect(&rc.spec.target);
                    let fx = (((r.left + r.right) / 2 - tr.left) as f32 / (tr.right - tr.left).max(1) as f32).clamp(0.0, 1.0);
                    let fy = (((r.top + r.bottom) / 2 - tr.top) as f32 / (tr.bottom - tr.top).max(1) as f32).clamp(0.0, 1.0);
                    rc.set_cam_pos((fx, fy));
                    self.cfg.cam_pos = (fx, fy);
                }
            }
        }
    }

    fn open_keys(&mut self) {
        let tr = self.target_rect;
        let c = center(&tr);
        let s = scale_at(c.0, c.1);
        let (w, h) = (((tr.right - tr.left) as f32 * 0.9).min(900.0 * s) as i32, (84.0 * s) as i32);
        let cx = (tr.left + tr.right) / 2;
        let rect = RECT { left: cx - w / 2, top: tr.bottom - h - (40.0 * s) as i32, right: cx + w / 2, bottom: tr.bottom - (40.0 * s) as i32 };
        // click-through and *captured*: it is meant to be in the video
        if let Some(win) = self.popup(rect, false, true, true) {
            Self::show(&win, false);
            self.keys = Some((win, ui::hud::Keys::new()));
        }
    }

    /// Esc as a shortcut: leaves the pen (also in full screen, where the taskbar is hidden) or
    /// cancels the countdown.
    fn esc_key(&mut self, on: bool) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.main), HK_ESC);
            if on { let _ = RegisterHotKey(Some(self.main), HK_ESC, MOD_NOREPEAT, VK_ESCAPE.0 as u32); }
        }
    }

    fn set_draw(&mut self, on: bool) {
        if !on {
            self.ps.drawing = false;
            if let Some((w, _)) = self.draw.take() {
                destroy(Some(w));
                self.esc_key(false);
                unsafe { let _ = UnregisterHotKey(Some(self.main), HK_UNDO); }
            }
            return;
        }
        if self.draw.is_some() || self.phase != Phase::Recording { return; }
        let Some(r) = self.draw_rect() else { return };
        let Some(w) = self.popup(r, false, false, true) else { return };
        Self::show(&w, false);
        self.draw = Some((w, ui::hud::Drawing::new(self.cfg.pen)));
        self.ps.drawing = true;
        self.esc_key(true);
        unsafe { let _ = RegisterHotKey(Some(self.main), HK_UNDO, MOD_CONTROL | MOD_NOREPEAT, 'Z' as u32); }
        self.raise_pill();
    }

    /// Where to draw: the monitor that holds the recording, but inside Cosmos Taskbar without the
    /// taskbar, whose Now Bar puts the pen away. A full-screen app gets the whole monitor.
    fn draw_rect(&self) -> Option<RECT> {
        let m = match self.rec.as_ref()?.spec.target {
            Target::Monitor(m) | Target::Region { mon: m, .. } => HMONITOR(m as _),
            Target::Window(h) => unsafe { MonitorFromWindow(HWND(h as _), MONITOR_DEFAULTTONEAREST) },
        };
        let full = rec::monitor_rect(m.0 as isize);
        Some(if !self.host.hosted || full_screen_app(&full) { full } else { work_area(m) })
    }

    /// Follow an app that went full screen (or back) while the pen is out.
    fn fit_draw(&mut self) {
        let Some(want) = self.draw_rect() else { return };
        let Some((w, d)) = self.draw.as_mut() else { return };
        let r = win_pos(w.hwnd);
        if r == want { return; }
        let s = unsafe { GetDpiForWindow(w.hwnd) }.max(96) as f32 / 96.0;
        d.shift(egui::vec2((r.left - want.left) as f32 / s, (r.top - want.top) as f32 / s));
        unsafe { let _ = SetWindowPos(w.hwnd, None, want.left, want.top, want.right - want.left, want.bottom - want.top, SWP_NOZORDER | SWP_NOACTIVATE); }
        w.surf.request();
    }

    /// Keep the toolbar (and bubble) above the drawing layer.
    fn raise_pill(&self) {
        for h in [self.bubble.as_ref().map(|b| b.0.hwnd), self.pill.as_ref().map(|p| p.hwnd)].into_iter().flatten() {
            unsafe { let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        }
    }

    // ---------- power, heat, lock ----------

    fn power_tick(&mut self) {
        let pw = sys::power();
        // instant replay pauses on battery unless allowed
        if self.cfg.replay {
            if pw.on_ac || self.cfg.replay_on_battery { self.start_replay(); }
            else if self.replay.take().is_some() { self.changed(); }
        }
        let fps = self.rec.as_ref().map(|r| r.fps()).unwrap_or(0);
        if self.phase == Phase::Recording && fps > 30 {
            if !pw.on_ac && pw.percent.is_some_and(|p| p < 15) && !self.warned_battery {
                self.warned_battery = true;
                self.show_card(Card::Question(card::Question {
                    ask: card::Ask::BatteryLow, title: format!("Battery at {} %", pw.percent.unwrap_or(0)),
                    body: format!("Recording at {fps} fps uses more power. Switch this recording to 30 fps?"),
                    yes: "Switch to 30 fps".into(), no: "Keep".into(),
                }), None);
            }
            match sys::cpu_clock_limit_pct() { Some(l) if l < 75.0 => self.hot_ticks += 1, _ => self.hot_ticks = 0 }
            if self.hot_ticks >= 3 && !self.warned_heat {
                self.warned_heat = true;
                let lim = sys::cpu_clock_limit_pct().unwrap_or(0.0);
                self.show_card(Card::Question(card::Question {
                    ask: card::Ask::Hot, title: "This PC is getting warm".into(),
                    body: format!("Windows limits the processor to {lim:.0} % of its speed. 30 fps halves the work and keeps the recording smooth."),
                    yes: "Switch to 30 fps".into(), no: "Keep".into(),
                }), None);
            }
        }
        if self.phase == Phase::Idle && !self.cfg.replay { unsafe { let _ = KillTimer(Some(self.main), TIMER_POWER); } }
    }

    fn on_session(&mut self, what: usize) {
        let lock = match what { WTS_SESSION_LOCK => true, WTS_SESSION_UNLOCK => false, _ => return };
        self.locked = lock;
        for r in [self.rec.as_ref(), self.replay.as_ref()].into_iter().flatten() { r.set_lock_pause(lock); }
        if self.phase == Phase::Recording {
            let fps = self.rec.as_ref().map(|r| r.fps()).unwrap_or(0);
            let reduced = fps > 0 && fps < self.cfg.preset.params().0;
            self.ps.note = if lock { Some("Paused: screen locked".into()) } else { reduced.then(|| format!("{fps} fps")) };
            if let Some(p) = self.pill.as_mut() { p.surf.request(); }
            self.publish_live();
        }
    }

    // ---------- settings ----------

    fn open_settings(&mut self) {
        if let Some((w, _)) = &self.settings {
            unsafe { let _ = ShowWindow(w.hwnd, SW_RESTORE); let _ = SetForegroundWindow(w.hwnd); }
            return;
        }
        self.warm();
        let Some(dev) = self.dev.as_ref() else { return };
        let (mon, mr) = shot::monitor_at_cursor();
        let c = center(&mr);
        let s = scale_at(c.0, c.1);
        let (w, h) = ((620.0 * s) as i32, (820.0 * s) as i32);
        let wa = work_area(mon);
        let (x, y) = (wa.left + ((wa.right - wa.left) - w) / 2, wa.top + ((wa.bottom - wa.top) - h).max(0) / 2);
        let hwnd = unsafe {
            CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, SETTINGS_CLASS, w!("Cosmos Record Settings"), WS_OVERLAPPEDWINDOW,
                x, y, w, h.min(wa.bottom - wa.top), None, None, Some(instance()), None)
        };
        let Ok(hwnd) = hwnd else { return };
        let Ok(mut surf) = Surface::new(dev, hwnd) else { unsafe { let _ = DestroyWindow(hwnd); } return };
        surf.attach(hwnd);
        apply_backdrop(hwnd, &mut surf, self.look.backdrop);
        let st = SettingsState {
            recording: None, notes: self.key_notes.clone(), mics: rec::audio::microphones(), cams: rec::cameras(),
            autostart: config::autostart(), videos: sys::videos_dir(), shots: sys::shots_dir(), border_note: None, more: false,
            hosted: self.host.hosted, battery: sys::power().percent.is_some(),
        };
        self.settings = Some((Win { hwnd, surf }, st));
        unsafe { let _ = ShowWindow(hwnd, SW_SHOW); let _ = SetForegroundWindow(hwnd); }
    }

    fn apply_settings(&mut self, cfg: Config, look: SuiteLook, autostart: bool) {
        let old = std::mem::replace(&mut self.cfg, cfg);
        let changed = serde_json::to_string(&old).ok() != serde_json::to_string(&self.cfg).ok();
        if !changed && look == self.look && autostart == config::autostart() { return; }
        if old.hotkey_record != self.cfg.hotkey_record || old.hotkey_shot != self.cfg.hotkey_shot
            || old.hotkey_draw != self.cfg.hotkey_draw || old.hotkey_replay != self.cfg.hotkey_replay || old.replay != self.cfg.replay { self.register_hotkeys(); }
        if old.replay != self.cfg.replay || old.replay_secs != self.cfg.replay_secs || old.replay_on_battery != self.cfg.replay_on_battery {
            self.replay = None;
            self.replay_fails = 0;
            self.start_replay();
            self.changed();
        }
        if self.phase == Phase::Idle {
            self.ps.sound = self.cfg.system_audio; self.ps.mic = self.cfg.mic; self.ps.cam = self.cfg.webcam;
            self.ps.cam_available = self.cfg.webcam; self.ps.target = self.cfg.target;
            if let Some(p) = self.pill.as_mut() { p.surf.request(); }
        }
        if changed { self.cfg.save(); }
        if autostart != config::autostart() { config::set_autostart(autostart); }
        if look != self.look {
            self.look = look;
            self.look.save();
            self.apply_look();
        }
    }

    fn apply_look(&mut self) {
        ui::set_palette(self.look.palette_index());
        ui::set_glass(glass_wanted());
        let backdrop = self.look.backdrop;
        for w in self.windows_mut() { ui::apply_visuals(&w.surf.ctx); w.surf.request(); }
        if let Some((w, _)) = self.settings.as_mut() { let h = w.hwnd; apply_backdrop(h, &mut w.surf, backdrop); }
    }

    fn windows_mut(&mut self) -> Vec<&mut Win> {
        let mut v: Vec<&mut Win> = Vec::new();
        if let Some(w) = self.pill.as_mut() { v.push(w); }
        if let Some((w, ..)) = self.picker.as_mut() { v.push(w); }
        if let Some((w, _)) = self.card.as_mut() { v.push(w); }
        if let Some(w) = self.countdown.as_mut() { v.push(w); }
        if let Some((w, _)) = self.keys.as_mut() { v.push(w); }
        if let Some((w, _)) = self.draw.as_mut() { v.push(w); }
        if let Some((w, _)) = self.bubble.as_mut() { v.push(w); }
        if let Some((w, _)) = self.settings.as_mut() { v.push(w); }
        v
    }

    /// A key pressed while a shortcut is being recorded in Settings.
    fn record_key(&mut self, vk: u32) {
        let Some((w, st)) = self.settings.as_mut() else { return };
        let Some(which) = st.recording else { return };
        if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5) { return; }
        st.recording = None;
        w.surf.request();
        if vk == VK_ESCAPE.0 as u32 { self.register_hotkeys(); return; }
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let mut mods = 0;
        if down(VK_LWIN) || down(VK_RWIN) { mods |= config::MOD_WIN; }
        if down(VK_CONTROL) { mods |= config::MOD_CONTROL; }
        if down(VK_MENU) { mods |= config::MOD_ALT; }
        if down(VK_SHIFT) { mods |= config::MOD_SHIFT; }
        // a plain letter would stop that letter from typing anywhere
        if mods == 0 && !matches!(vk, 0x70..=0x87 | 0x2C) {
            self.register_hotkeys();
            self.key_notes.push((which, "Use at least one of Ctrl, Alt, Shift or Win (or an F-key / Print Screen).".into()));
            return;
        }
        let hk = Hotkey { mods, vk };
        match which { KeyFor::Record => self.cfg.hotkey_record = hk, KeyFor::Shot => self.cfg.hotkey_shot = hk, KeyFor::Replay => self.cfg.hotkey_replay = hk, KeyFor::Draw => self.cfg.hotkey_draw = hk }
        self.cfg.save();
        self.register_hotkeys();
    }

    fn close_settings(&mut self) {
        if let Some((w, st)) = self.settings.take() {
            if st.recording.is_some() { self.register_hotkeys(); }
            unsafe { let _ = DestroyWindow(w.hwnd); }
        }
        trim_working_set();
    }

    // ---------- drawing frames ----------

    fn render_due(&mut self) {
        self.check_device();
        let Some(dev) = self.dev.clone() else { return };
        let t = Instant::now();
        let mut drew = false;
        if let Some(e) = self.rec.as_ref().filter(|_| self.phase == Phase::Recording).map(|r| r.elapsed_secs()) { self.ps.elapsed = e; }
        let tex = &self.user_tex;
        if let Some(p) = self.pill.as_mut().filter(|p| p.surf.due()) {
            let mut cmds = Vec::new();
            let st = &self.ps;
            p.surf.frame(&dev, tex, |ui| cmds = pill::ui(ui, st));
            drew = true;
            for c in cmds { self.pill_cmd(c); }
        }
        let tex = &self.user_tex;
        if let Some(c) = self.countdown.as_mut().filter(|c| c.surf.due()) {
            let n = self.count_left.max(1);
            let hint = self.host.hosted.then_some("Esc to cancel");
            c.surf.frame(&dev, tex, |ui| ui::hud::countdown(ui, n, hint));
            drew = true;
        }
        if let Some((w, k)) = self.keys.as_mut().filter(|k| k.0.surf.due()) { w.surf.frame(&dev, tex, |ui| k.ui(ui)); drew = true; }
        if let Some((w, d)) = self.draw.as_mut().filter(|d| d.0.surf.due()) { w.surf.frame(&dev, tex, |ui| d.ui(ui)); drew = true; }
        if let Some((w, have)) = self.bubble.as_mut().filter(|b| b.0.surf.due()) {
            let mut cmds = Vec::new();
            let have = *have;
            w.surf.frame(&dev, tex, |ui| cmds = ui::hud::bubble(ui, have));
            drew = true;
            for c in cmds { self.bubble_cmd(c); }
        }
        let tex = &self.user_tex;
        if let Some((w, c)) = self.card.as_mut().filter(|c| c.0.surf.due()) {
            let mut cmds = Vec::new();
            w.surf.frame(&dev, tex, |ui| cmds = card::ui(ui, c));
            let hovered = w.surf.ctx.input(|i| i.pointer.has_pointer());
            let expired = card::expired(c, hovered);
            drew = true;
            for cmd in cmds { self.card_cmd(cmd); }
            if expired { self.close_card(); }
        }
        let tex = &self.user_tex;
        if let Some((w, p, ..)) = self.picker.as_mut().filter(|p| p.0.surf.due()) {
            let mut cmds = Vec::new();
            w.surf.frame(&dev, tex, |ui| cmds = p.ui(ui));
            drew = true;
            for c in cmds {
                match c { ui::picker::Cmd::Done(pick) => self.picked(pick), ui::picker::Cmd::Cancel => self.close_picker() }
            }
        }
        if self.settings.as_ref().is_some_and(|s| s.0.surf.due()) { self.render_settings(&dev); drew = true; }
        if drew && let Some(p) = self.perf.as_mut() { p.frame(t.elapsed().as_secs_f32() * 1000.0); }
    }

    fn render_settings(&mut self, dev: &Device) {
        let Some((w, st)) = self.settings.as_mut() else { return };
        let mut cfg = self.cfg.clone();
        let mut look = self.look.clone();
        st.notes = self.key_notes.clone();
        let active = self.hotkeys;
        let mut cmds = Vec::new();
        let none = HashMap::new();
        let mut upd = self.upd.as_mut();
        w.surf.frame(dev, &none, |ui| cmds = ui::settings::ui(ui, &mut cfg, &mut look, st, active, upd.as_deref_mut()));
        let autostart = st.autostart;
        self.apply_settings(cfg, look, autostart);
        for c in cmds {
            match c {
                ui::settings::Cmd::Open(dir) => { let _ = std::fs::create_dir_all(&dir); sys::open(&dir); }
                ui::settings::Cmd::RestartToUpdate => {
                    // never in the middle of a recording or a countdown
                    if self.phase == Phase::Idle && self.rec.is_none() { self.menu_command(MENU_EXIT); }
                    else {
                        if let Some(u) = self.upd.as_mut() { u.cancel_exit(); }
                        self.notify("Cosmos Record", "The update installs after this recording.");
                    }
                }
                ui::settings::Cmd::RecordKey(k) => {
                    if let Some((w, st)) = self.settings.as_mut() { st.recording = k; w.surf.request(); }
                    // the current shortcuts must reach the window while recording a new one
                    if k.is_some() { for id in [HK_RECORD, HK_SHOT, HK_REPLAY, HK_DRAW] { unsafe { let _ = UnregisterHotKey(Some(self.main), id); } } } else { self.register_hotkeys(); }
                }
            }
        }
    }

    fn next_wait(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut at: Option<Instant> = None;
        let mut consider = |t: Option<Instant>| if let Some(t) = t { at = Some(at.map_or(t, |a| a.min(t))); };
        consider(self.pill.as_ref().and_then(|w| w.surf.repaint_at));
        consider(self.picker.as_ref().and_then(|w| w.0.surf.repaint_at));
        consider(self.card.as_ref().and_then(|w| w.0.surf.repaint_at));
        consider(self.countdown.as_ref().and_then(|w| w.surf.repaint_at));
        consider(self.keys.as_ref().and_then(|w| w.0.surf.repaint_at));
        consider(self.draw.as_ref().and_then(|w| w.0.surf.repaint_at));
        consider(self.bubble.as_ref().and_then(|w| w.0.surf.repaint_at));
        consider(self.settings.as_ref().and_then(|w| w.0.surf.repaint_at));
        at.map(|t| t.saturating_duration_since(now))
    }

    // ---------- messages ----------

    fn menu_command(&mut self, id: u32) {
        match id {
            MENU_RECORD => self.start_recording(Some(TargetMode::Screen)),
            MENU_REGION => self.start_recording(Some(TargetMode::Region)),
            MENU_WINDOW => self.start_recording(Some(TargetMode::Window)),
            MENU_SHOT => self.screenshot(self.cfg.target),
            MENU_STOP => self.stop_recording(),
            MENU_PAUSE => { let p = !self.ps.paused; self.pill_cmd(pill::Cmd::Pause(p)); }
            MENU_REPLAY_SAVE => self.save_replay(),
            MENU_REPLAY => {
                let mut c = self.cfg.clone();
                c.replay = !c.replay;
                let (look, auto) = (self.look.clone(), config::autostart());
                self.apply_settings(c, look, auto);
            }
            MENU_FOLDER => { let d = sys::videos_dir(); let _ = std::fs::create_dir_all(&d); sys::open(&d); }
            MENU_SETTINGS => self.open_settings(),
            MENU_STUDIO => { let _ = crate::studio::open(); }
            MENU_EXIT => unsafe {
                if let Some(r) = self.rec.take() { r.stop(); }
                self.replay = None;
                self.end_ui();
                self.close_card();
                self.close_settings();
                if let Some(t) = &self.tray { t.remove(); }
                hooks::stop();
                // a running engine finishes the file on its own after Stop
                PostQuitMessage(0);
            },
            _ => {}
        }
    }

    fn tray_menu(&self) -> Vec<(u32, String, bool)> {
        let key = |i: usize| self.hotkeys[i].map(|h| format!("\t{}", h.label())).unwrap_or_default();
        let mut v = Vec::new();
        if matches!(self.phase, Phase::Recording | Phase::Countdown) {
            v.push((MENU_STOP, format!("Stop and save{}", key(0)), false));
            v.push((MENU_PAUSE, if self.ps.paused { "Resume".into() } else { "Pause".into() }, false));
        } else {
            v.push((MENU_RECORD, format!("Record the screen{}", if self.cfg.target == TargetMode::Screen { key(0) } else { String::new() }), false));
            v.push((MENU_REGION, "Record a region…".into(), false));
            v.push((MENU_WINDOW, "Record a window…".into(), false));
            v.push((MENU_STUDIO, "Big picture (scenes, live streaming)…".into(), false));
        }
        v.push((MENU_SHOT, format!("Screenshot{}", key(1)), false));
        v.push((0, String::new(), false));
        if self.replay.is_some() { v.push((MENU_REPLAY_SAVE, format!("Save instant replay{}", key(2)), false)); }
        v.push((MENU_REPLAY, "Instant replay".into(), self.cfg.replay));
        v.push((MENU_FOLDER, "Open the Videos folder".into(), false));
        v.push((MENU_SETTINGS, "Settings".into(), false));
        v.push((0, String::new(), false));
        v.push((MENU_EXIT, "Exit".into(), false));
        v
    }

    fn handle(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if hwnd == self.main { return self.handle_main(msg, w, l); }
        if self.settings.as_ref().is_some_and(|s| s.0.hwnd == hwnd) { return self.handle_settings(hwnd, msg, w, l); }
        let is_picker = self.picker.as_ref().is_some_and(|p| p.0.hwnd == hwnd);
        let is_draw = self.draw.as_ref().is_some_and(|d| d.0.hwnd == hwnd);
        match msg {
            WM_MOUSEACTIVATE => return Some(LRESULT((if is_picker { MA_ACTIVATE } else { MA_NOACTIVATE }) as isize)),
            WM_SETCURSOR if (l.0 & 0xffff) as u32 == HTCLIENT => {
                unsafe { SetCursor(LoadCursorW(None, if is_picker || is_draw { IDC_CROSS } else { IDC_ARROW }).ok()); }
                return Some(LRESULT(1));
            }
            WM_ACTIVATE if is_picker && (w.0 & 0xffff) as u32 == WA_INACTIVE => { self.close_picker(); return Some(LRESULT(0)); }
            WM_CLOSE => return Some(LRESULT(0)),
            _ => {}
        }
        let win = self.windows_mut().into_iter().find(|x| x.hwnd == hwnd)?;
        if win.surf.on_message(msg, w, l) { Some(LRESULT(0)) } else { None }
    }

    fn handle_main(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_HOTKEY => match w.0 as i32 {
                HK_RECORD => self.toggle(),
                HK_SHOT => self.screenshot(if self.phase == Phase::Idle { self.cfg.target } else { TargetMode::Screen }),
                HK_REPLAY => self.save_replay(),
                HK_DRAW => self.pill_cmd(pill::Cmd::Draw(self.draw.is_none())),
                HK_ESC if self.draw.is_some() => self.pill_cmd(pill::Cmd::Draw(false)),
                HK_ESC if self.phase == Phase::Countdown => self.stop_recording(),
                HK_UNDO => self.pill_cmd(pill::Cmd::UndoDrawing),
                _ => {}
            },
            WM_REC => {
                while let Ok(e) = self.rec_rx.try_recv() { self.on_rec_event(e); }
            }
            WM_REPLAY => { while let Ok(e) = self.replay_rx.try_recv() { self.on_replay_event(e); } }
            WM_KEYVIS => {
                if let Some((win, k)) = self.keys.as_mut() { k.push(w.0 as u32, l.0 as u32); win.surf.request(); }
            }
            WM_ARGS => { for (args, fwd) in std::mem::take(&mut self.pending_args) { self.handle_args(args, fwd); } }
            WM_UPD => {
                if let Some(u) = self.upd.as_mut() { u.controller().tick(); }
                if let Some((w, _)) = self.settings.as_mut() { w.surf.request(); }
            }
            WM_TRAY => {
                let ev = (l.0 & 0xffff) as u32;
                if ev == NIN_SELECT || ev == NIN_KEYSELECT { unsafe { SetTimer(Some(self.main), TIMER_TRAY, 120, None); } }
            }
            WM_TIMER => match w.0 {
                TIMER_COUNT => self.count_tick(),
                TIMER_TRAY => {
                    unsafe { let _ = KillTimer(Some(self.main), TIMER_TRAY); }
                    match self.phase {
                        Phase::Recording | Phase::Countdown => self.stop_recording(),
                        _ => if self.pill.is_some() { self.close_pill(); } else { self.open_last(); },
                    }
                }
                TIMER_POWER => self.power_tick(),
                TIMER_LIVE => { self.fit_draw(); self.publish_live(); }
                TIMER_PERF => {
                    let info = match (&self.rec, &self.replay) {
                        (Some(r), _) if self.phase == Phase::Recording => Some(("record", r.spec.preset.as_str(), r.fps(), r.take_stats())),
                        (_, Some(r)) => Some(("replay", r.spec.preset.as_str(), r.fps(), r.take_stats())),
                        _ => None,
                    };
                    if let Some(p) = self.perf.as_mut() { p.tick(info); }
                }
                _ => {}
            },
            // charger plugged in or out: instant replay follows at once, also when it never started
            WM_POWERBROADCAST => {
                if w.0 == PBT_APMPOWERSTATUSCHANGE { self.power_tick(); }
                return Some(LRESULT(1));
            }
            WM_WTSSESSION_CHANGE => self.on_session(w.0),
            WM_COPYDATA => {
                let cds = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
                if cds.dwData != COPY_ARGS || (cds.lpData.is_null() && cds.cbData > 0) { return None; }
                let s = if cds.cbData < 2 { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) }) };
                let args: Vec<String> = s.split('\n').filter(|a| !a.is_empty()).map(String::from).collect();
                self.pending_args.push((args, true));
                unsafe { let _ = PostMessageW(Some(self.main), WM_ARGS, WPARAM(0), LPARAM(0)); }
                return Some(LRESULT(1));
            }
            WM_DISPLAYCHANGE => {
                if self.picker.is_some() { self.close_picker(); }
                // the display with the toolbar is gone: bring it to one that is there
                let off = self.pill.as_ref().is_some_and(|p| {
                    let (x, y) = center(&win_pos(p.hwnd));
                    unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) }.is_invalid()
                });
                if off { self.close_pill(); self.show_pill(); }
            }
            m if m == self.taskbar_created && m != 0 => {
                if let Some(t) = &self.tray { t.add(&self.tip()); }
                self.update_tray();
            }
            WM_HOST => { for c in self.host.take_cmds() { self.host_cmd(c); } }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn handle_settings(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let recording = self.settings.as_ref().is_some_and(|(_, st)| st.recording.is_some());
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN if recording => { self.record_key(w.0 as u32); Some(LRESULT(0)) }
            WM_SYSCHAR | WM_CHAR if recording => Some(LRESULT(0)),
            WM_CLOSE => { self.close_settings(); Some(LRESULT(0)) }
            WM_SIZE | WM_PAINT => {
                if let Some((w, _)) = self.settings.as_mut() { w.surf.request(); }
                if msg == WM_PAINT { unsafe { let _ = ValidateRect(Some(hwnd), None); } }
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                let r = unsafe { &*(l.0 as *const RECT) };
                unsafe { let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); }
                Some(LRESULT(0))
            }
            WM_ACTIVATE if (w.0 & 0xffff) as u32 != WA_INACTIVE => {
                // another Cosmos app may have changed the shared look
                let look = SuiteLook::load();
                if look != self.look { self.look = look; self.apply_look(); }
                if let Some((_, st)) = self.settings.as_mut() { st.mics = rec::audio::microphones(); st.cams = rec::cameras(); }
                None
            }
            WM_GETMINMAXINFO => {
                let mmi = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                let s = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
                mmi.ptMinTrackSize = POINT { x: 460 * s / 96, y: 400 * s / 96 };
                Some(LRESULT(0))
            }
            _ => {
                let (win, _) = self.settings.as_mut()?;
                if win.surf.on_message(msg, w, l) { Some(LRESULT(0)) } else { None }
            }
        }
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
            let m = MARGINS::default();
            let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
            surf.painter.clear = [0.0, 0.0, 0.0, 1.0];
        } else {
            let none: u32 = 0xFFFF_FFFF; // DWMWA_COLOR_DEFAULT
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &none as *const _ as _, 4);
            let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
            surf.painter.clear = [0.0; 4];
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Our pop-ups never take the focus, and Windows shows the blur behind an inactive window flat:
    // their (invisible) frame always counts as active.
    if msg == WM_NCACTIVATE && is_popup(hwnd) { return unsafe { DefWindowProcW(hwnd, msg, WPARAM(1), l) }; }
    // The tray menu runs a modal loop: show it without holding the app borrowed.
    if msg == WM_TRAY && (l.0 & 0xffff) as u32 == WM_CONTEXTMENU {
        let pt = POINT { x: (w.0 & 0xffff) as i16 as i32, y: ((w.0 >> 16) & 0xffff) as i16 as i32 };
        if let Some(items) = with_app(|a| a.tray_menu()) {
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

fn is_popup(hwnd: HWND) -> bool {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut b) }.max(0) as usize;
    unsafe { b[..n] == *POPUP_CLASS.as_wide() }
}

fn register_classes() {
    let inst = instance();
    let icon = unsafe { LoadIconW(Some(inst), PCWSTR(1 as _)).unwrap_or_default() };
    let arrow = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };
    for (name, style) in [(MAIN_CLASS, WNDCLASS_STYLES(0)), (POPUP_CLASS, WNDCLASS_STYLES(0)), (SETTINGS_CLASS, CS_HREDRAW | CS_VREDRAW)] {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style, lpfnWndProc: Some(wndproc), hInstance: inst,
            hIcon: icon, hCursor: arrow, lpszClassName: name, ..Default::default()
        };
        unsafe { RegisterClassExW(&wc); }
    }
}

/// Hand our arguments to the running controls (GalaxyRecord.exe or Cosmos Taskbar). Returns
/// false when none is running.
pub(crate) fn forward(args: &[String]) -> bool {
    let text: Vec<u16> = args.join("\n").encode_utf16().collect();
    for _ in 0..40 {
        if let Ok(h) = unsafe { FindWindowW(MAIN_CLASS, PCWSTR::null()) } {
            let cds = COPYDATASTRUCT { dwData: COPY_ARGS, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as _ };
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 3000, None);
            }
            return true;
        }
        // the first instance may still be starting
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Run the controls on the calling thread until `RecordHandle::stop` / Exit. Standalone
/// (`host.hosted == false`) adds the tray icon and "start with Windows".
pub(crate) fn run_ui(host: Host, args: Vec<String>, start: Instant) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
        // the UI only draws a few small windows: let Windows run it on the efficiency cores
        sys::eco_qos_current_thread();
        register_classes();
        let Ok(main) = CreateWindowExW(WS_EX_TOOLWINDOW, MAIN_CLASS, w!("Cosmos Record"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance()), None) else {
            host.started(None);
            return;
        };
        host.started(Some(main.0 as isize));
        let hosted = host.hosted;
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = ChangeWindowMessageFilterEx(main, taskbar_created, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(main, WM_COPYDATA, MSGFLT_ALLOW, None);
        let _ = WTSRegisterSessionNotification(main, NOTIFY_FOR_THIS_SESSION);

        let mut cfg = Config::load();
        if hosted {
            // the taskbar starts with Windows and hosts us: no separate GalaxyRecord.exe at login
            if config::autostart() { config::set_autostart(false); }
        } else if !cfg.autostart_seeded {
            // a background tool: start with Windows by default (Settings has the switch)
            config::set_autostart(true);
            cfg.autostart_seeded = true;
            cfg.save();
        }
        let look = SuiteLook::load();
        ui::set_palette(look.palette_index());
        ui::set_glass(glass_wanted());
        // a crash or power loss may have left the Now Bar activity behind
        live::clear(live::Who::Recorder);
        let (rec_tx, rec_rx) = channel();
        let (replay_tx, replay_rx) = channel();
        let perf_on = args.iter().any(|a| a.eq_ignore_ascii_case("--perf")) || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1");
        let ps = PillState {
            mode: pill::Mode::Idle, target: cfg.target, sound: cfg.system_audio, mic: cfg.mic, cam: cfg.webcam, cam_available: cfg.webcam,
            paused: false, elapsed: 0.0, drawing: false, pen: cfg.pen, replay: false, note: None,
        };
        let tray = (!hosted).then(|| tray::Tray::new(main, WM_TRAY));
        let app = App {
            start, cfg, look, main, tray, host, exit_when_idle: false, taskbar_created, hotkeys: [None; 4], key_notes: Vec::new(),
            dev: None, user_tex: HashMap::new(), pill: None, ps, picker: None, card: None, card_img: None, countdown: None, keys: None,
            draw: None, bubble: None, settings: None, phase: Phase::Idle, rec: None, rec_rx, rec_tx, replay: None, replay_rx, replay_tx,
            replay_fails: 0, count_left: 0, armed: false, target_rect: RECT::default(), disk_ok: false, pending_target: None, warned_battery: false,
            warned_heat: false, hot_ticks: 0, locked: false, drag: None, perf: None, live: None, pending_args: vec![(args, false)],
            upd: None,
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        with_app(|a| {
            if !hosted {
                let mut u = galaxy_update::ui::Updater::new("Record", env!("CARGO_PKG_VERSION"));
                let m = main.0 as isize; // HWND isn't Send
                u.controller().set_waker(move || { let _ = PostMessageW(Some(HWND(m as _)), WM_UPD, WPARAM(0), LPARAM(0)); });
                u.controller().tick(); // marks this version as started fine (a tray app has no first frame)
                a.upd = Some(u);
            }
            a.register_hotkeys();
            if perf_on { a.enable_perf(); }
            a.start_replay();
            a.changed();
        });
        let _ = PostMessageW(Some(main), WM_ARGS, WPARAM(0), LPARAM(0));

        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    // drop the app (closes windows, unregisters hotkeys with the window)
                    if let Some(a) = APP.with(|a| a.borrow_mut().take()) {
                        // installs a downloaded update once this process is gone (restarts if asked)
                        if let Some(u) = &a.upd { u.on_exit(&[]); }
                        a.host.started(None);
                        drop(a);
                    }
                    let _ = DestroyWindow(main);
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            with_app(|a| a.render_due());
            let wait = with_app(|a| a.next_wait()).flatten();
            let ms = wait.map(|d| d.as_millis().min(u32::MAX as u128) as u32).unwrap_or(windows::Win32::System::Threading::INFINITE);
            if ms > 0 { MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE); }
        }
    }
}
