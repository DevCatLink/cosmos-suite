//! One UI 9 dark tokens (SUITE.md "One UI 9 colour theme per app") with Cosmos Messenger's accent:
//! One UI green #3DDC84 (deliberately not WhatsApp's brand green). The page itself uses WhatsApp Web's
//! own dark theme; these colours are only for our native chrome.

/// The menu module's palette shape (shared with Cosmos Chat's menu code).
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub card: u32,
    pub item: u32,
    pub hover: u32,
    pub line: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub accent_bg: u32,
    pub on_accent: u32,
    pub text: u32,
    pub muted: u32,
}

/// accent bg = accent at 18 % over #171717, accent text = accent lightened ~35 %; black on the accent
/// reads better than white on this light green.
pub const PAL: Palette = Palette {
    bg: 0x000000, card: 0x171717, item: 0x1F1F1F, hover: 0x2A2A2A, line: 0x2E2E2E,
    accent: 0x3DDC84, accent_text: 0x81E8AF, accent_bg: 0x1E3A2B, on_accent: 0x000000,
    text: 0xFAFAFA, muted: 0xA6A6AB,
};

pub const DISABLED: u32 = 0x5C5C60;
/// One UI destructive red.
pub const DANGER: u32 = 0xFF5A52;
/// Windows 11 close-button hover red (the caption buttons should feel like Windows' own).
pub const CLOSE_HOVER: u32 = 0xC42B1C;
pub const CLOSE_PRESSED: u32 = 0x94251A;
/// Frosted menus and the settings sheet: tint over the acrylic blur, and the 1 px edge.
pub const MENU_TINT: u32 = 0x141416;
pub const MENU_EDGE: u32 = 0x2E2E31;

pub fn colorref(c: u32) -> u32 { ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF) }
