//! Cosmos Suite palettes (TRUE BLACK + BLUE by default) and the suite-wide theme file
//! %LOCALAPPDATA%\GalaxyStudio\suite.json, shared by every Cosmos app.
use crate::util::suite_dir;

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,       // window + title bar
    pub card: u32,     // tabs, panels
    pub item: u32,     // active tab, inner items
    pub hover: u32,
    pub line: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub accent_bg: u32,
    pub on_accent: u32,
    pub text: u32,
    pub muted: u32,
}

pub const PALETTE_NAMES: [&str; 3] = ["Orange", "Windows 11 (black & blue)", "Windows 11 × One UI"];
pub const PALETTES: [Palette; 3] = [
    Palette { bg: 0x0F0F11, card: 0x18181C, item: 0x222227, hover: 0x34343B, line: 0x2A2A30, accent: 0xF07A3E, accent_text: 0xFFB08A, accent_bg: 0x3A2A21, on_accent: 0x17110D, text: 0xE7E7EB, muted: 0x9C9CA6 },
    Palette { bg: 0x060608, card: 0x111114, item: 0x202024, hover: 0x323238, line: 0x26262B, accent: 0x4CC2FF, accent_text: 0x99EBFF, accent_bg: 0x0C2A3C, on_accent: 0x000000, text: 0xE7E7EB, muted: 0x9C9CA6 },
    // Windows 11 × One UI 9 — the suite default: One UI dark tokens (true black, #171717 cards,
    // #1F1F1F raised items, #2A2A2A pressed, #2E2E2E dividers, #FAFAFA / #A6A6AB text) with the
    // accent of Samsung Messages, One UI blue (accent bg = accent at 18 % over #171717,
    // accent text = accent lightened ~35 %).
    Palette { bg: 0x000000, card: 0x171717, item: 0x1F1F1F, hover: 0x2A2A2A, line: 0x2E2E2E, accent: 0x3E91FF, accent_text: 0x81B7FF, accent_bg: 0x1E2D41, on_accent: 0xFFFFFF, text: 0xFAFAFA, muted: 0xA6A6AB },
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backdrop { Solid, Mica, Acrylic }
impl Backdrop {
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    pub fn parse(s: &str) -> Backdrop { match s { "Mica" => Backdrop::Mica, "Acrylic" => Backdrop::Acrylic, _ => Backdrop::Solid } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Theme { pub backdrop: Backdrop, pub palette: usize }
impl Default for Theme { fn default() -> Self { Theme { backdrop: Backdrop::Solid, palette: 2 } } }
impl Theme {
    pub fn pal(&self) -> &'static Palette { &PALETTES[self.palette.min(2)] }
}

fn palette_index(name: &str) -> usize {
    if let Some(i) = PALETTE_NAMES.iter().position(|n| *n == name) { return i; }
    let l = name.to_lowercase();
    if l.contains("one ui") { 2 } else if l.contains("orange") || l.contains("splice") { 0 } else if l.contains("black") { 1 } else { 2 }
}

pub fn load_suite() -> Theme {
    let Ok(text) = std::fs::read_to_string(suite_dir().join("suite.json")) else { return Theme::default() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return Theme::default() };
    Theme {
        backdrop: Backdrop::parse(v.get("backdrop").and_then(|b| b.as_str()).unwrap_or("Solid")),
        palette: palette_index(v.get("palette").and_then(|p| p.as_str()).unwrap_or("Windows 11 × One UI")),
    }
}

/// Writes the theme back, keeping any keys other Cosmos apps added to suite.json.
pub fn save_suite(t: Theme) {
    let path = suite_dir().join("suite.json");
    let mut v = std::fs::read_to_string(&path).ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    v["backdrop"] = t.backdrop.name().into();
    v["palette"] = PALETTE_NAMES[t.palette.min(2)].into();
    let _ = std::fs::create_dir_all(suite_dir());
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// One UI destructive red (same in every palette).
pub const DANGER: u32 = 0xFF5A52;
/// Frosted menus: tint over the acrylic blur, and the 1 px edge (white 8 % over the tint).
pub const MENU_TINT: u32 = 0x141416;
pub const MENU_EDGE: u32 = 0x2E2E31;

pub fn hex(c: u32) -> String { format!("#{:06X}", c & 0xFFFFFF) }

/// Account colours offered in Settings (One UI-ish, all readable on true black).
pub const ACCOUNT_COLORS: [u32; 8] = [0x3E91FF, 0x3DD68C, 0xFF8A3D, 0xB18CFF, 0xFF5FA2, 0x2EC4C6, 0xFFC83D, 0xFF5A5F];
