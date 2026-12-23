//! Quick toggles: Wi-Fi and Bluetooth (Windows.Devices.Radios, the API behind the quick-settings
//! buttons), battery saver, dark mode, Do not disturb and a brightness slider (WMI, the laptop
//! panel). Battery saver and Do not disturb have no public API to switch them, so those buttons
//! open the right Settings page. Radio state changes are pushed by Windows (StateChanged).

use std::sync::Mutex;

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};
use windows::Devices::Radios::*;
use windows::Foundation::TypedEventHandler;

use crate::config::WidgetCfg;
use crate::jobs::{Update, send};
use crate::theme::{self, ic, pal};
use crate::widgets::{Action, Data};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioKind { Wifi, Bluetooth }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Radios { pub wifi: Option<bool>, pub bt: Option<bool> }

#[derive(Default)]
pub struct State {
    pub radios: Radios,
    pub brightness: Option<u8>,
    /// Slider value while dragging (sent when it settles).
    pub drag: Option<f32>,
    pub dark: bool,
}

static RADIOS: Mutex<Vec<Radio>> = Mutex::new(Vec::new());

fn report() {
    let mut r = Radios::default();
    for radio in RADIOS.lock().unwrap().iter() {
        let on = radio.State().is_ok_and(|s| s == RadioState::On);
        match radio.Kind() {
            Ok(k) if k == windows::Devices::Radios::RadioKind::WiFi => r.wifi = Some(on),
            Ok(k) if k == windows::Devices::Radios::RadioKind::Bluetooth => r.bt = Some(on),
            _ => {}
        }
    }
    send(Update::Radios(r));
}

/// Find the radios once and subscribe to their changes (worker thread, MTA).
pub fn init_radios() {
    let _ = Radio::RequestAccessAsync().and_then(|o| o.join());
    if let Ok(list) = Radio::GetRadiosAsync().and_then(|o| o.join()) {
        let mut g = RADIOS.lock().unwrap();
        for r in list {
            let _ = r.StateChanged(&TypedEventHandler::new(|_, _| { report(); Ok(()) }));
            g.push(r);
        }
    }
    report();
}

pub fn set_radio(kind: RadioKind, on: bool) {
    let want = match kind { RadioKind::Wifi => windows::Devices::Radios::RadioKind::WiFi, RadioKind::Bluetooth => windows::Devices::Radios::RadioKind::Bluetooth };
    let radios: Vec<Radio> = RADIOS.lock().unwrap().iter().filter(|r| r.Kind().is_ok_and(|k| k == want)).cloned().collect();
    for r in radios { let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|o| o.join()); }
    report();
}

// ---- brightness (WMI, root\WMI; works without admin on laptop panels)

pub fn read_brightness() -> Option<u8> {
    let w = crate::wmi::Wmi::connect(r"ROOT\WMI").ok()?;
    let o = w.first("SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE")?;
    crate::wmi::get_u32(&o, "CurrentBrightness").map(|v| v.min(100) as u8)
}

pub fn set_brightness(v: u8) {
    let Ok(w) = crate::wmi::Wmi::connect(r"ROOT\WMI") else { return };
    let Some(o) = w.first("SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE") else { return };
    let Some(path) = crate::wmi::get_string(&o, "__PATH") else { return };
    let args = [("Timeout", windows::Win32::System::Variant::VARIANT::from(1u32)), ("Brightness", windows::Win32::System::Variant::VARIANT::from(v))];
    let _ = w.call("WmiMonitorBrightnessMethods", &path, "WmiSetBrightness", &args);
}

// ---- dark mode (HKCU Personalize, then tell every app)

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

pub fn is_dark() -> bool { crate::util::reg_get_dword(PERSONALIZE, "AppsUseLightTheme") == Some(0) }

pub fn set_dark(dark: bool) {
    crate::util::reg_set_dword(PERSONALIZE, "AppsUseLightTheme", (!dark) as u32);
    crate::util::reg_set_dword(PERSONALIZE, "SystemUsesLightTheme", (!dark) as u32);
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    let s = crate::util::wide("ImmersiveColorSet");
    let mut r = 0usize;
    // broadcast from a worker: a hung app must not freeze the desktop
    unsafe { let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(s.as_ptr() as isize), SMTO_ABORTIFHUNG, 2000, Some(&mut r)); }
}

/// One toggle tile: round icon, label below. Returns true when tapped.
fn tile(ui: &mut Ui, rect: Rect, glyph: &str, label: &str, on: Option<bool>) -> egui::Response {
    let p = pal();
    let resp = ui.interact(rect, ui.scope_id().with(("tile", label)), egui::Sense::click());
    let c = pos2(rect.center().x, rect.top() + 22.0);
    let fill = match on { Some(true) => p.accent, _ if resp.hovered() => Color32::from_white_alpha(34), _ => Color32::from_white_alpha(18) };
    ui.painter().circle_filled(c, 21.0, fill);
    let col = if on == Some(true) { p.on_accent } else if on.is_none() { p.muted } else { p.text };
    ui.painter().text(c, Align2::CENTER_CENTER, glyph, theme::font(17.0), col);
    ui.painter().text(pos2(rect.center().x, rect.top() + 48.0), Align2::CENTER_TOP, label, theme::font(11.0), p.muted);
    resp
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &mut Data, out: &mut Vec<Action>) {
    let p = pal();
    let t = &mut d.toggles;
    let cols = if w.w >= 4 { 6 } else { 3 };
    let slider_h = if (w.h >= 3 || (w.w >= 4 && w.h >= 2)) && t.brightness.is_some() { 34.0 } else { 0.0 };
    let rows = if cols == 6 { 1 } else { 2 };
    let tile_h = ((r.height() - slider_h) / rows as f32).min(70.0);
    let tw = r.width() / cols as f32;
    // a PC without a battery has no battery saver: that place opens the display settings
    let battery = d.power.percent.is_some();
    let items: [(&str, &str, Option<bool>); 6] = [
        (ic::WIFI, "Wi-Fi", t.radios.wifi),
        (ic::BLUETOOTH, "Bluetooth", t.radios.bt),
        if battery { (ic::SAVER, "Saver", Some(d.power.saver)) } else { (ic::DISPLAY, "Display", Some(false)) },
        (ic::DARK, "Dark", Some(t.dark)),
        (ic::DND, "Focus", Some(false)),
        (ic::SETTINGS, "Settings", Some(false)),
    ];
    let max_items = if w.h >= 2 { items.len() } else { cols };
    for (i, (g, label, on)) in items.iter().enumerate().take(max_items) {
        let (cx, cy) = (i % cols, i / cols);
        if cy >= rows { break; }
        let rect = Rect::from_min_size(pos2(r.left() + cx as f32 * tw, r.top() + cy as f32 * tile_h), vec2(tw, tile_h));
        let resp = tile(ui, rect, g, label, *on);
        if resp.clicked() {
            match i {
                0 => if let Some(v) = t.radios.wifi { out.push(Action::Radio(RadioKind::Wifi, !v)) },
                1 => if let Some(v) = t.radios.bt { out.push(Action::Radio(RadioKind::Bluetooth, !v)) },
                2 => out.push(Action::Open(if battery { "ms-settings:batterysaver" } else { "ms-settings:display" }.into())),
                3 => out.push(Action::DarkMode(!t.dark)),
                4 => out.push(Action::Open("ms-settings:notifications".into())),
                _ => out.push(Action::Open("ms-settings:".into())),
            }
        }
    }
    if slider_h > 0.0 && let Some(b) = t.brightness {
        let sr = Rect::from_min_max(pos2(r.left(), r.bottom() - 26.0), r.right_bottom());
        let resp = ui.interact(sr, ui.scope_id().with("bright"), egui::Sense::click_and_drag());
        let mut v = t.drag.unwrap_or(b as f32 / 100.0);
        if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked() || resp.is_pointer_button_down_on()) {
            v = ((pos.x - sr.left()) / sr.width()).clamp(0.0, 1.0);
            t.drag = Some(v);
        }
        if (resp.drag_stopped() || resp.clicked()) && let Some(v) = t.drag.take() {
            out.push(Action::Brightness((v * 100.0).round() as u8));
            t.brightness = Some((v * 100.0).round() as u8);
        }
        ui.painter().rect_filled(sr, 13.0, Color32::from_white_alpha(22));
        let fill = Rect::from_min_max(sr.min, pos2(sr.left() + (sr.width() * v).max(26.0), sr.bottom()));
        ui.painter().rect_filled(fill, 13.0, p.accent);
        ui.painter().text(pos2(sr.left() + 13.0, sr.center().y), Align2::CENTER_CENTER, ic::BRIGHT, theme::font(13.0), p.on_accent);
    }
}
