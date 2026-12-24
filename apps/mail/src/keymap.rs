//! Rebindable keyboard shortcuts. Defaults follow Outlook/Windows Mail (Ctrl+N, Ctrl+R, Ctrl+E …); user changes are stored in
//! settings.json as overrides (action id → list of bindings like "Ctrl+Shift+Z").

use std::collections::BTreeMap;

use egui::{Key, Modifiers};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Binding { pub mods: Modifiers, pub key: Key }

impl Binding {
    pub fn new(mods: Modifiers, key: Key) -> Self { Binding { mods, key } }

    pub fn label(&self) -> String {
        let mut s = String::new();
        if self.mods.command || self.mods.ctrl { s += "Ctrl+"; }
        if self.mods.alt { s += "Alt+"; }
        if self.mods.shift { s += "Shift+"; }
        s += match self.key {
            Key::ArrowLeft => "Left", Key::ArrowRight => "Right", Key::ArrowUp => "Up", Key::ArrowDown => "Down",
            Key::Backslash => "\\", Key::Equals => "=", Key::Minus => "-", Key::Plus => "+", Key::Comma => ",", Key::Period => ".",
            k => k.name(),
        };
        s
    }

    pub fn parse(s: &str) -> Option<Self> {
        let mut mods = Modifiers::NONE;
        let mut rest = s;
        loop {
            if let Some(r) = rest.strip_prefix("Ctrl+") { mods.command = true; mods.ctrl = true; rest = r; }
            else if let Some(r) = rest.strip_prefix("Alt+") { mods.alt = true; rest = r; }
            else if let Some(r) = rest.strip_prefix("Shift+") { mods.shift = true; rest = r; }
            else { break; }
        }
        let key = match rest {
            "Left" => Key::ArrowLeft, "Right" => Key::ArrowRight, "Up" => Key::ArrowUp, "Down" => Key::ArrowDown,
            "\\" => Key::Backslash, "=" => Key::Equals, "-" => Key::Minus, "+" => Key::Plus, "," => Key::Comma, "." => Key::Period,
            k => Key::from_name(k)?,
        };
        Some(Binding { mods, key })
    }

    /// Keys a focused text box needs itself: everything without Ctrl/Alt except the F keys, and the usual
    /// editing keys (select all, copy, cut, paste, undo, moving and deleting by words).
    fn for_text(&self) -> bool {
        let function_key = self.key >= Key::F1 && self.key <= Key::F35;
        if self.mods.alt { return false; }
        if !(self.mods.ctrl || self.mods.command) { return !function_key; }
        match self.key {
            Key::A | Key::C | Key::X | Key::V | Key::Y => !self.mods.shift,
            Key::Z | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::Backspace | Key::Delete => true,
            _ => false,
        }
    }

    fn weight(&self) -> u8 { (self.mods.command || self.mods.ctrl) as u8 + self.mods.shift as u8 + self.mods.alt as u8 }
}

/// Every action that can have a shortcut: (id, label, category, default bindings).
/// Single keys without Ctrl (E, Delete, J/K) only act while you're not typing in a text box.
pub const ACTIONS: &[(&str, &str, &str, &[&str])] = &[
    ("new", "New message", "Mail", &["Ctrl+N"]),
    ("reply", "Reply", "Mail", &["Ctrl+R"]),
    ("reply_all", "Reply all", "Mail", &["Ctrl+Shift+R"]),
    ("forward", "Forward", "Mail", &["Ctrl+F"]),
    ("delete", "Delete (to Trash)", "Mail", &["Delete"]),
    ("archive", "Archive", "Mail", &["E"]),
    ("spam", "Mark as spam", "Mail", &["Ctrl+Shift+J"]),
    ("toggle_read", "Mark read / unread", "Mail", &["Ctrl+Q"]),
    ("flag", "Flag / unflag", "Mail", &["Ctrl+Shift+G"]),
    ("move", "Move to folder…", "Mail", &["Ctrl+Shift+V"]),
    ("send", "Send (while writing)", "Compose", &["Ctrl+Enter"]),
    ("save_draft", "Save draft", "Compose", &["Ctrl+S"]),
    ("search", "Search", "Navigate", &["Ctrl+E"]),
    ("next", "Next message", "Navigate", &["Down", "J"]),
    ("prev", "Previous message", "Navigate", &["Up", "K"]),
    ("open", "Open selected", "Navigate", &["Enter"]),
    ("close", "Close / back", "Navigate", &["Escape"]),
    ("select_all", "Select all", "Navigate", &["Ctrl+A"]),
    ("sync", "Sync now", "App", &["F5"]),
    ("settings", "Settings", "App", &["Ctrl+,"]),
    ("perf_hud", "Performance overlay", "App", &["Ctrl+Shift+P"]),
];

/// Current bindings: defaults with the user's overrides applied.
#[derive(Clone, Default)]
pub struct Keymap { pub map: BTreeMap<&'static str, Vec<Binding>> }

impl Keymap {
    pub fn defaults() -> Self {
        let mut map = BTreeMap::new();
        for (id, _, _, d) in ACTIONS { map.insert(*id, d.iter().filter_map(|s| Binding::parse(s)).collect()); }
        Keymap { map }
    }

    pub fn from_overrides(ov: &BTreeMap<String, Vec<String>>) -> Self {
        let mut k = Self::defaults();
        for (id, v) in ov {
            if let Some((sid, ..)) = ACTIONS.iter().find(|a| a.0 == id) {
                k.map.insert(sid, v.iter().filter_map(|s| Binding::parse(s)).collect());
            }
        }
        k
    }

    /// Only what differs from the defaults (keeps settings.json small and future-proof).
    pub fn overrides(&self) -> BTreeMap<String, Vec<String>> {
        let d = Self::defaults();
        self.map.iter().filter(|(id, v)| d.map.get(*id) != Some(*v))
            .map(|(id, v)| (id.to_string(), v.iter().map(|b| b.label()).collect())).collect()
    }

    /// Which action already uses this binding (for conflict warnings).
    pub fn owner(&self, b: &Binding) -> Option<&'static str> {
        self.map.iter().find(|(_, v)| v.contains(b)).map(|(id, _)| *id)
    }

    /// Actions triggered this frame (consumes their keys). Most specific bindings are checked first
    /// so Ctrl+Shift+Z isn't eaten by Ctrl+Z. While `typing`, the text box keeps its keys (only Escape still closes).
    pub fn triggered(&self, ctx: &egui::Context, typing: bool) -> Vec<&'static str> {
        let mut all: Vec<(Binding, &'static str)> = self.map.iter().flat_map(|(id, v)| v.iter().map(move |b| (*b, *id))).collect();
        all.sort_by_key(|(b, _)| std::cmp::Reverse(b.weight()));
        let mut out = Vec::new();
        ctx.input_mut(|i| {
            for (b, id) in all {
                if typing && b.for_text() && id != "close" { continue; }
                if i.consume_key(b.mods, b.key) && !out.contains(&id) { out.push(id); }
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keys: &[(Modifiers, Key)], typing: bool) -> (Vec<&'static str>, usize) {
        let ctx = egui::Context::default();
        let events = keys.iter().map(|&(modifiers, key)| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }).collect();
        let mut r = (Vec::new(), 0);
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| r = (Keymap::defaults().triggered(ui.ctx(), typing), ui.input(|i| i.events.len())));
        out.textures_delta.clear(); // egui insists that someone takes them
        r
    }

    #[test]
    fn text_boxes_keep_their_keys() {
        let keys = [(Modifiers::NONE, Key::Enter), (Modifiers::NONE, Key::ArrowDown), (Modifiers::NONE, Key::Delete), (Modifiers::CTRL | Modifiers::COMMAND, Key::A)];
        assert_eq!(press(&keys, true), (vec![], 4));
        assert_eq!(press(&keys, false).0.len(), 4);
        assert_eq!(press(&[(Modifiers::CTRL | Modifiers::COMMAND, Key::Enter), (Modifiers::NONE, Key::Escape)], true).0.len(), 2);
    }
}
