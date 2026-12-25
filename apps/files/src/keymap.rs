//! Rebindable keyboard shortcuts. Defaults are File Explorer's; user changes are stored in
//! settings.json as overrides (action id → list of bindings like "Ctrl+Shift+N").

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
            Key::Backslash => "\\", Key::Equals => "=", Key::Minus => "-", Key::Plus => "+", Key::Comma => ",",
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
            "\\" => Key::Backslash, "=" => Key::Equals, "-" => Key::Minus, "+" => Key::Plus, "," => Key::Comma,
            k => Key::from_name(k)?,
        };
        Some(Binding { mods, key })
    }

    fn weight(&self) -> u8 { (self.mods.command || self.mods.ctrl) as u8 + self.mods.shift as u8 + self.mods.alt as u8 }
}

/// Every action that can have a shortcut: (id, label, category, Explorer-compatible defaults).
pub const ACTIONS: &[(&str, &str, &str, &[&str])] = &[
    ("copy", "Copy", "Files", &["Ctrl+C"]),
    ("cut", "Cut", "Files", &["Ctrl+X"]),
    ("paste", "Paste", "Files", &["Ctrl+V"]),
    ("undo", "Undo", "Files", &["Ctrl+Z"]),
    ("redo", "Redo", "Files", &["Ctrl+Y", "Ctrl+Shift+Z"]),
    ("rename", "Rename", "Files", &["F2"]),
    ("delete", "Delete (to Recycle Bin)", "Files", &["Delete", "Ctrl+D"]),
    ("delete_perm", "Delete permanently", "Files", &["Shift+Delete"]),
    ("new_folder", "New folder", "Files", &["Ctrl+Shift+N"]),
    ("invert", "Invert selection", "Files", &[]),
    ("paste_link", "Paste shortcut", "Files", &[]),
    ("select_all", "Select all", "Files", &["Ctrl+A"]),
    ("open", "Open", "Files", &["Enter"]),
    ("properties", "Properties", "Files", &["Alt+Enter"]),
    ("context_menu", "Context menu", "Files", &["Shift+F10"]),
    ("copy_path", "Copy as path", "Files", &["Ctrl+Shift+C"]),
    ("back", "Back", "Navigate", &["Alt+Left", "Backspace"]),
    ("forward", "Forward", "Navigate", &["Alt+Right"]),
    ("up", "Up one level", "Navigate", &["Alt+Up"]),
    ("address", "Go to the address bar", "Navigate", &["Ctrl+L", "Alt+D", "F4"]),
    ("search", "Search", "Navigate", &["Ctrl+F", "Ctrl+E"]),
    ("refresh", "Refresh", "Navigate", &["F5", "Ctrl+R"]),
    ("home", "Home", "Navigate", &["Alt+Home"]),
    ("new_tab", "New tab", "Tabs & windows", &["Ctrl+T"]),
    ("close_tab", "Close tab", "Tabs & windows", &["Ctrl+W"]),
    ("reopen_tab", "Reopen closed tab", "Tabs & windows", &["Ctrl+Shift+T"]),
    ("next_tab", "Next tab", "Tabs & windows", &["Ctrl+Tab"]),
    ("prev_tab", "Previous tab", "Tabs & windows", &["Ctrl+Shift+Tab"]),
    ("new_window", "New window", "Tabs & windows", &["Ctrl+N"]),
    ("fullscreen", "Full screen", "Tabs & windows", &["F11"]),
    ("dual_pane", "Dual pane on/off", "Tabs & windows", &["F3"]),
    ("switch_pane", "Switch pane", "Tabs & windows", &["F6"]),
    ("view_details", "Details view", "View", &["Ctrl+Shift+6"]),
    ("view_list", "List view", "View", &["Ctrl+Shift+5"]),
    ("view_icons", "Icons view", "View", &["Ctrl+Shift+2"]),
    ("preview", "Preview pane", "View", &["Alt+P"]),
    ("hidden", "Show hidden files", "View", &["Ctrl+H"]),
    ("zoom_in", "Bigger icons", "View", &["Ctrl+="]),
    ("zoom_out", "Smaller icons", "View", &["Ctrl+-"]),
    ("settings", "Settings", "View", &["Ctrl+,"]),
    ("perf_hud", "Performance overlay", "View", &["Ctrl+Shift+P"]),
];

/// Actions that still work while a text box (address bar, search, rename) has the keyboard.
pub const WHILE_TYPING: &[&str] = &["new_tab", "close_tab", "reopen_tab", "fullscreen", "next_tab", "prev_tab", "new_window", "dual_pane", "switch_pane", "refresh", "address", "search", "settings", "perf_hud", "preview"];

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
    /// so Ctrl+Shift+Z isn't eaten by Ctrl+Z.
    pub fn triggered(&self, ctx: &egui::Context, typing: bool) -> Vec<&'static str> {
        let mut all: Vec<(Binding, &'static str)> = self.map.iter().flat_map(|(id, v)| v.iter().map(move |b| (*b, *id))).collect();
        all.sort_by_key(|(b, _)| std::cmp::Reverse(b.weight()));
        let mut out = Vec::new();
        ctx.input_mut(|i| {
            for (b, id) in all {
                if typing && !WHILE_TYPING.contains(&id) { continue; }
                if i.consume_key(b.mods, b.key) && !out.contains(&id) { out.push(id); }
            }
        });
        out
    }
}
