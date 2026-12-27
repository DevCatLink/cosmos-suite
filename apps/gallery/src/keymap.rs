//! Rebindable keyboard shortcuts. Defaults follow the Windows Photos app; user changes are stored in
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

    fn weight(&self) -> u8 { (self.mods.command || self.mods.ctrl) as u8 + self.mods.shift as u8 + self.mods.alt as u8 }
}

/// Every action that can have a shortcut: (id, label, category, default bindings).
/// Some keys act on what is on screen: Left/Right move between photos, but seek inside a video.
pub const ACTIONS: &[(&str, &str, &str, &[&str])] = &[
    ("prev", "Previous photo / back 5 s in a video", "Viewer", &["Left"]),
    ("next", "Next photo / forward 5 s in a video", "Viewer", &["Right"]),
    ("prev_item", "Previous item (also in videos)", "Viewer", &["PageUp"]),
    ("next_item", "Next item (also in videos)", "Viewer", &["PageDown"]),
    ("close", "Back to the gallery", "Viewer", &["Escape", "Backspace"]),
    ("zoom_in", "Zoom in (thumbnails bigger in the grid)", "Viewer", &["Ctrl+=", "Ctrl++", "="]),
    ("zoom_out", "Zoom out (thumbnails smaller in the grid)", "Viewer", &["Ctrl+-", "-"]),
    ("zoom_fit", "Fit to window", "Viewer", &["0"]),
    ("zoom_100", "Actual size (100 %)", "Viewer", &["1"]),
    ("rotate", "Rotate right", "Viewer", &["Ctrl+R"]),
    ("rotate_left", "Rotate left", "Viewer", &["Ctrl+Shift+R"]),
    ("info", "Show / hide info", "Viewer", &["I"]),
    ("slideshow", "Slideshow", "Viewer", &["F5"]),
    ("fullscreen", "Full screen", "Viewer", &["F11", "F"]),
    ("play_pause", "Play / pause", "Video", &["Space", "K"]),
    ("back_10", "Back 10 s", "Video", &["J"]),
    ("fwd_10", "Forward 10 s", "Video", &["L"]),
    ("frame_back", "Previous frame", "Video", &[","]),
    ("frame_fwd", "Next frame", "Video", &["."]),
    ("vol_up", "Volume up", "Video", &["Up"]),
    ("vol_down", "Volume down", "Video", &["Down"]),
    ("mute", "Mute", "Video", &["M"]),
    ("loop", "Loop on/off", "Video", &["Ctrl+L"]),
    ("slower", "Slower", "Video", &["Shift+,"]),
    ("faster", "Faster", "Video", &["Shift+."]),
    ("favourite", "Add to / remove from favourites", "File", &["H"]),
    ("edit", "Edit in Cosmos Photo / Cosmos Studio", "File", &["E"]),
    ("develop", "Develop RAW photos", "File", &["D"]),
    ("show_in_folder", "Open file location", "File", &["Ctrl+Shift+E"]),
    ("copy", "Copy", "File", &["Ctrl+C"]),
    ("share", "Share", "File", &["Ctrl+Shift+S"]),
    ("delete", "Delete (to Recycle Bin)", "File", &["Delete"]),
    ("open", "Open photos or videos…", "File", &["Ctrl+O"]),
    ("search", "Search", "Gallery", &["Ctrl+F"]),
    ("select_all", "Select all", "Gallery", &["Ctrl+A"]),
    ("rescan", "Scan for new photos now", "Gallery", &["Shift+F5"]),
    ("settings", "Settings", "Gallery", &["Ctrl+,"]),
    ("perf_hud", "Performance overlay", "Gallery", &["Ctrl+Shift+P"]),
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

    /// Actions triggered this frame (consumes their keys). Only actions that `allowed` accepts are looked
    /// at, so the keys of the others stay for the text box that has the focus. Most specific bindings are
    /// checked first so Ctrl+Shift+Z isn't eaten by Ctrl+Z.
    pub fn triggered(&self, ctx: &egui::Context, allowed: impl Fn(&str) -> bool) -> Vec<&'static str> {
        let mut all: Vec<(Binding, &'static str)> = self.map.iter().filter(|(id, _)| allowed(id)).flat_map(|(id, v)| v.iter().map(move |b| (*b, *id))).collect();
        all.sort_by_key(|(b, _)| std::cmp::Reverse(b.weight()));
        let mut out = Vec::new();
        ctx.input_mut(|i| {
            for (b, id) in all {
                if i.consume_key(b.mods, b.key) && !out.contains(&id) { out.push(id); }
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Types "ab", then presses Backspace with the search box focused.
    fn type_with(allowed: impl Fn(&str) -> bool + Copy) -> String {
        let (ctx, k, mut text) = (egui::Context::default(), Keymap::defaults(), String::new());
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        for ev in [vec![], vec![], vec![egui::Event::Text("ab".into())], vec![key(Key::Backspace)]] {
            let mut out = ctx.run_ui(egui::RawInput { events: ev, ..Default::default() }, |ui| {
                k.triggered(ui.ctx(), allowed);
                ui.text_edit_singleline(&mut text).request_focus();
            });
            out.textures_delta.clear(); // egui insists that someone takes them
        }
        text
    }

    #[test]
    fn typing_keeps_its_keys() {
        assert_eq!(type_with(|_| true), "ab"); // what used to happen: "close" swallowed Backspace
        assert_eq!(type_with(|a| a == "settings"), "a");
    }
}
