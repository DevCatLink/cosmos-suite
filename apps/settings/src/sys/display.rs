//! Display: brightness (WMI WmiMonitorBrightness, on its own worker thread), and resolution,
//! refresh rate and scale of the built-in screen.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::Arc;

use super::wmi::{self, Wmi};

fn com() { unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); } }

fn read(w: &Wmi) -> Option<u8> {
    let o = w.first("SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE")?;
    wmi::get_u32(&o, "CurrentBrightness").map(|v| v.min(100) as u8)
}

fn write(w: &Wmi, v: u8) -> Result<(), String> {
    let o = w.first("SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE").ok_or("this screen has no software brightness control")?;
    let path = wmi::get_string(&o, "__PATH").ok_or("no WMI path")?;
    w.call("WmiMonitorBrightnessMethods", &path, "WmiSetBrightness", &[("Timeout", wmi::V::Int(0)), ("Brightness", wmi::V::U8(v))])
        .map(|_| ()).map_err(|e| e.message())
}

/// Blocking one-off set (used by Undo on a worker thread).
pub fn set_brightness_now(v: u8) -> Result<(), String> {
    com();
    let w = Wmi::connect("ROOT\\WMI").map_err(|e| e.message())?;
    write(&w, v)
}

/// Brightness worker: keeps the WMI connection; slider moves are coalesced to the latest value.
pub struct Brightness { tx: Sender<u8>, pub current: Arc<AtomicU8>, missing: Arc<AtomicBool> }

/// 255 = not known yet / not supported.
pub const UNKNOWN: u8 = 255;

impl Brightness {
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, rx) = channel::<u8>();
        let current = Arc::new(AtomicU8::new(UNKNOWN));
        let cur = current.clone();
        let missing = Arc::new(AtomicBool::new(false));
        let miss = missing.clone();
        crate::power::spawn("brightness", move || {
            com();
            let Ok(w) = Wmi::connect("ROOT\\WMI") else { miss.store(true, Ordering::Relaxed); ctx.request_repaint(); return };
            let get = || {
                let v = read(&w);
                if let Some(v) = v { cur.store(v, Ordering::Relaxed); }
                miss.store(v.is_none(), Ordering::Relaxed);
                ctx.request_repaint();
            };
            get();
            while let Ok(mut v) = rx.recv() {
                while let Ok(n) = rx.try_recv() { v = n; }
                if v == UNKNOWN { get(); continue; }
                if write(&w, v).is_ok() { cur.store(v, Ordering::Relaxed); }
            }
        });
        Brightness { tx, current, missing }
    }
    pub fn set(&self, v: u8) { let _ = self.tx.send(v.min(100)); }
    /// Re-read from the system (page open).
    pub fn refresh(&self) { let _ = self.tx.send(UNKNOWN); }
    /// Asked, but no screen answers (monitors on a desktop PC have no WMI brightness).
    pub fn missing(&self) -> bool { self.missing.load(Ordering::Relaxed) }
    pub fn get(&self) -> Option<u8> { let v = self.current.load(Ordering::Relaxed); (v != UNKNOWN).then_some(v) }
}

#[derive(Clone, Debug, Default)]
pub struct Screen { pub width: u32, pub height: u32, pub hz: u32, pub scale: u32 }

pub fn screen(hwnd: windows::Win32::Foundation::HWND) -> Screen {
    use windows::Win32::Graphics::Gdi::*;
    let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    let mut s = Screen::default();
    unsafe {
        if EnumDisplaySettingsW(windows::core::PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut dm).as_bool() {
            s.width = dm.dmPelsWidth; s.height = dm.dmPelsHeight; s.hz = dm.dmDisplayFrequency;
        }
        s.scale = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) * 100 / 96;
    }
    s
}
