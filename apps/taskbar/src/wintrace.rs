//! What happens around a press of the Win key, for taskbar.log. It showed why Windows' Start came up
//! although the hook keeps the key from Windows (see `raw_keyboard`). For 1.5 s after a press this notes, in
//! milliseconds, every Win event the hook gets (also injected ones), what we do ourselves, which
//! window comes to the front and when Windows' Start or search window becomes visible.
//! Other keys are only noted as "another key", never which one. Only the first presses of a run.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// Presses recorded per run.
const MAX: u32 = 25;
const SPAN: Duration = Duration::from_millis(1500);

struct Trace { start: Instant, lines: Vec<String> }

static NOW: Mutex<Option<Trace>> = Mutex::new(None);
static COUNT: AtomicU32 = AtomicU32::new(0);
static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();

/// A Win key event in the hook. `down` outside a recording starts one.
pub fn win_key(down: bool, injected: bool, scan: u32, extra: usize, swallowed: bool) {
    let mut g = NOW.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        if !down || COUNT.fetch_add(1, Ordering::Relaxed) >= MAX { return; }
        *g = Some(Trace { start: Instant::now(), lines: Vec::new() });
        THREAD.get_or_init(|| std::thread::Builder::new().name("win-trace".into()).spawn(watch).map(|t| t.thread().clone()).unwrap_or_else(|_| std::thread::current())).unpark();
    }
    let t = g.as_mut().unwrap();
    let ms = t.start.elapsed().as_millis();
    t.lines.push(format!("{ms} Win {}{} scan {scan:#x}{} {}", if down { "down" } else { "up" }, if injected { " INJECTED" } else { "" },
        if extra != 0 { format!(" extra {extra:#x}") } else { String::new() }, if swallowed { "kept" } else { "PASSED ON" }));
}

/// Another key or one of our own steps while a recording runs.
pub fn note(what: &str) {
    let mut g = NOW.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = g.as_mut() && t.lines.len() < 60 { let ms = t.start.elapsed().as_millis(); t.lines.push(format!("{ms} {what}")); }
}

fn running() -> Option<Instant> { NOW.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|t| t.start) }

fn watch() {
    loop {
        let Some(start) = running() else { std::thread::park(); continue };
        let mut front = None;
        let mut stock: Vec<(isize, String, bool)> = stock_windows();
        note(&format!("Windows' own: {}", if stock.is_empty() { "none".into() } else { stock.iter().map(|s| format!("{} {}", s.1, if s.2 { "visible" } else { "hidden" })).collect::<Vec<_>>().join(", ") }));
        while start.elapsed() < SPAN {
            let f = unsafe { GetForegroundWindow() };
            if front != Some(f.0 as isize) {
                front = Some(f.0 as isize);
                note(&format!("in front: {}", describe(f)));
            }
            for s in &mut stock {
                let v = shown(HWND(s.0 as _));
                if v != s.2 { s.2 = v; note(&format!("{} becomes {}", s.1, if v { "VISIBLE" } else { "hidden" })); }
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        let t = NOW.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(t) = t { crate::modules::log(&format!("win-trace ({}{}): {}", if crate::shellmode::active() { "Cosmos Shell" } else { "Explorer" }, if raw_keyboard() { ", RAW KEYBOARD INPUT ON" } else { "" }, t.lines.join(" | "))); }
        if COUNT.load(Ordering::Relaxed) == 1 { crate::modules::log(&format!("win-trace: programs that may handle keys: {}", suspects())); }
    }
}

fn describe(h: HWND) -> String {
    if h.is_invalid() { return "nothing".into(); }
    format!("{} ({})", crate::shell::window_exe(h).rsplit('\\').next().unwrap_or("?"), crate::shell::class_of(h))
}

/// Visible and not cloaked (Windows keeps its Start window around, cloaked, while it's closed).
fn shown(h: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut c = 0u32;
    unsafe {
        IsWindowVisible(h).as_bool() && (DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as _, 4).is_err() || c == 0)
    }
}

/// Windows' Start and search windows: (handle, program, visible).
fn stock_windows() -> Vec<(isize, String, bool)> {
    let mut v = Vec::new();
    let mut prev: Option<HWND> = None;
    for _ in 0..64 {
        let Ok(h) = (unsafe { FindWindowExW(None, prev, w!("Windows.UI.Core.CoreWindow"), None) }) else { break };
        if h.is_invalid() { break; }
        prev = Some(h);
        let exe = crate::shell::window_exe(h).rsplit('\\').next().unwrap_or("").to_string();
        if ["startmenuexperiencehost.exe", "searchhost.exe", "searchapp.exe"].contains(&exe.to_lowercase().as_str()) { v.push((h.0 as isize, exe, shown(h))); }
    }
    v
}

/// Is Windows' Start menu on the screen (not only its search, which Win+S opens)?
pub fn stock_start_shown() -> bool { stock_windows().iter().any(|s| s.2 && s.1.eq_ignore_ascii_case("startmenuexperiencehost.exe")) }

/// Is this window Windows' Start or search?
pub fn is_stock(h: HWND) -> bool {
    if crate::shell::class_of(h) != "Windows.UI.Core.CoreWindow" { return false; }
    let exe = crate::shell::window_exe(h).to_lowercase();
    ["startmenuexperiencehost.exe", "searchhost.exe", "searchapp.exe"].iter().any(|e| exe.ends_with(e))
}

/// Is the keyboard registered for raw input in this process? It must not be: Windows then skips our
/// keyboard hook while one of our own windows is in front (0.3.4.9's log: with Cosmos Start open the
/// second press of Win never reached the hook; winit, which Cosmos Share uses, had registered it).
pub fn raw_keyboard() -> bool {
    use windows::Win32::UI::Input::{GetRegisteredRawInputDevices, RAWINPUTDEVICE};
    let mut list = [RAWINPUTDEVICE::default(); 16];
    let mut n = list.len() as u32;
    let got = unsafe { GetRegisteredRawInputDevices(Some(list.as_mut_ptr()), &mut n, std::mem::size_of::<RAWINPUTDEVICE>() as u32) };
    // generic desktop page, keyboard
    got != u32::MAX && list.iter().take(got as usize).any(|d| d.usUsagePage == 1 && d.usUsage == 6)
}

/// Running programs known to have a keyboard hook or remap keys.
fn suspects() -> String {
    const NAMES: [&str; 22] = ["powertoys.exe", "powertoys.keyboardmanagerengine.exe", "powertoys.powerlauncher.exe", "autohotkey.exe", "autohotkey64.exe", "autohotkeyux.exe", "sharpkeys.exe", "keytweak.exe",
        "startallbackcfg.exe", "startmenu.exe", "windhawk.exe", "explorerpatcher.exe", "rainmeter.exe", "galaxyselect.exe", "galaxytaskbar.exe", "galaxydisplay.exe", "galaxydesktop.exe", "galaxymotion.exe",
        "samsungsettings.exe", "samsungsystemsupportengine.exe", "sechealthui.exe", "textinputhost.exe"];
    NAMES.iter().filter_map(|n| { let c = crate::shellmode::pids_of(&[n]).len(); (c > 0).then(|| format!("{n} x{c}")) }).collect::<Vec<_>>().join(", ")
}
