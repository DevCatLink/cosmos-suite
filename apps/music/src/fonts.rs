//! Windows' own fonts, memory-mapped (no copy in our memory). Song titles come in every script, so the
//! large Japanese, Chinese and Korean fonts are added the first time a title needs one.

use std::sync::atomic::{AtomicU8, Ordering};

const JAPANESE: u8 = 1;
const CHINESE: u8 = 2;
const KOREAN: u8 = 4;
const SYMBOLS: u8 = 8;
const THAI: u8 = 16;

static NEEDED: AtomicU8 = AtomicU8::new(0);
static LOADED: AtomicU8 = AtomicU8::new(0);

/// Look for scripts Segoe UI can't show. Called for every name that arrives (any thread).
pub fn note(s: &str) {
    if s.is_ascii() { return; }
    let mut need = 0;
    for c in s.chars() {
        need |= match c as u32 {
            0x3040..=0x30FF | 0xFF00..=0xFFEF => JAPANESE,
            0x3000..=0x303F | 0x3400..=0x9FFF | 0xF900..=0xFAFF => CHINESE,
            0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => KOREAN,
            0x0E00..=0x0E7F => THAI,
            0x2100..=0x2BFF | 0x1F000..=0x1FAFF => SYMBOLS,
            _ => 0,
        };
    }
    if need != 0 { NEEDED.fetch_or(need, Ordering::Relaxed); }
}

/// A title needs a font that isn't loaded yet: the caller installs the fonts again.
pub fn pending() -> bool { NEEDED.load(Ordering::Relaxed) & !LOADED.load(Ordering::Relaxed) != 0 }

fn mapped(names: &[&str]) -> Option<egui::FontData> {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    names.iter().find_map(|n| {
        let f = std::fs::File::open(dir.join(n)).ok()?;
        // Windows' font files don't change while they are in use; the mapping lives as long as the app
        let m: &'static memmap2::Mmap = Box::leak(Box::new(unsafe { memmap2::Mmap::map(&f) }.ok()?));
        Some(egui::FontData::from_static(m))
    })
}

pub fn install(ctx: &egui::Context) {
    let need = NEEDED.load(Ordering::Relaxed);
    let mut fonts = egui::FontDefinitions::default();
    let mut first = Vec::new();
    let mut last = Vec::new();
    let mut add = |key: &str, names: &[&str]| -> bool {
        match mapped(names) { Some(d) => { fonts.font_data.insert(key.into(), d.into()); true } None => false }
    };
    if add("segoe", &["SegUIVar.ttf", "segoeui.ttf"]) { first.push("segoe"); }
    let bold = add("segoe-bold", &["segoeuib.ttf"]);
    if add("icons", &["SegoeIcons.ttf", "segmdl2.ttf"]) { last.push("icons"); }
    // Kana and Han share a font per language: Japanese first when kana was seen, so Han looks Japanese there too
    if need & JAPANESE != 0 && add("ja", &["YuGothM.ttc", "msgothic.ttc"]) { last.push("ja"); }
    if need & CHINESE != 0 && add("zh", &["msyh.ttc", "simsun.ttc", "YuGothM.ttc", "msgothic.ttc"]) { last.push("zh"); }
    if need & KOREAN != 0 && add("ko", &["malgun.ttf"]) { last.push("ko"); }
    if need & THAI != 0 && add("th", &["LeelawUI.ttf", "tahoma.ttf"]) { last.push("th"); }
    if need & SYMBOLS != 0 && add("sym", &["seguisym.ttf"]) { last.push("sym"); }
    let prop = fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap();
    for (i, k) in first.iter().enumerate() { prop.insert(i, k.to_string()); }
    prop.extend(last.iter().map(|k| k.to_string()));
    let mut b = if bold { vec!["segoe-bold".to_string()] } else { Vec::new() };
    b.extend(prop.clone());
    fonts.families.insert(egui::FontFamily::Name("bold".into()), b);
    ctx.set_fonts(fonts);
    LOADED.store(need, Ordering::Relaxed);
}
