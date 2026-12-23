//! Time & language for this user: clock and date formats (HKCU Control Panel\International, then
//! the "intl" broadcast, see visual::broadcast_change), the language list and keyboard layouts
//! (read only: adding them happens in Windows Settings).

use crate::reg::{self, Hive, Val};

pub const INTL: &str = r"Control Panel\International";

pub fn get(name: &str) -> String { reg::string(Hive::Hkcu, INTL, name).unwrap_or_default() }

/// The clock shows 24 hours (no AM/PM).
pub fn clock24() -> bool { let t = get("sShortTime"); t.is_empty() || t.contains('H') }

/// The values "24-hour clock" writes (on / off).
pub fn clock_values(on: bool) -> [(&'static str, String); 4] {
    if on { [("sShortTime", "HH:mm".into()), ("sTimeFormat", "HH:mm:ss".into()), ("iTime", "1".into()), ("iTLZero", "1".into())] }
    else { [("sShortTime", "h:mm tt".into()), ("sTimeFormat", "h:mm:ss tt".into()), ("iTime", "0".into()), ("iTLZero", "0".into())] }
}

pub const SHORT_DATES: [(&str, &str); 5] = [("dd.MM.yyyy", "21.12.2026"), ("dd.MM.yy", "21.12.26"), ("yyyy-MM-dd", "2026-12-21"), ("dd/MM/yyyy", "21/12/2026"), ("M/d/yyyy", "12/21/2026")];
pub const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

fn display_name(locale: &str) -> String {
    use windows::Win32::Globalization::*;
    let mut buf = [0u16; 128];
    let n = unsafe { GetLocaleInfoEx(&windows::core::HSTRING::from(locale), LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut buf)) };
    if n > 1 { String::from_utf16_lossy(&buf[..n as usize - 1]) } else { locale.to_string() }
}

/// Your languages, in order ("de-DE" → "German (Germany)").
pub fn languages() -> Vec<String> {
    match reg::get(Hive::Hkcu, &format!(r"{INTL}\User Profile"), "Languages") {
        Val::Raw(_, b) => { // REG_MULTI_SZ
            let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&w).split('\0').filter(|s| !s.is_empty()).map(display_name).collect()
        }
        Val::Sz(s) | Val::Expand(s) => vec![display_name(&s)],
        _ => vec![],
    }
}

/// Languages of the keyboard layouts loaded for this user ("German (Germany)").
pub fn keyboards() -> Vec<String> {
    use windows::Win32::Globalization::LCIDToLocaleName;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayoutList, HKL};
    let mut list = [HKL::default(); 32];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut list)) }.max(0) as usize;
    let mut out: Vec<String> = vec![];
    for h in &list[..n] {
        let lang = (h.0 as usize & 0xFFFF) as u32;
        let mut buf = [0u16; 86];
        let m = unsafe { LCIDToLocaleName(lang, Some(&mut buf), 0) };
        let name = if m > 1 { display_name(&String::from_utf16_lossy(&buf[..m as usize - 1])) } else { format!("Language {lang:04X}") };
        if !out.contains(&name) { out.push(name); }
    }
    out
}
