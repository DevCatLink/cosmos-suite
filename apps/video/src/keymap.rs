//! Rebindable keyboard shortcuts. Defaults follow DaVinci Resolve; user changes are stored in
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

/// Every action that can have a shortcut: (id, label, category, Resolve default bindings).
pub const ACTIONS: &[(&str, &str, &str, &[&str])] = &[
    ("play_pause", "Play / Stop", "Playback", &["Space"]),
    // K belongs to "Add / remove keyframe", which also stops playback while playing (Resolve's J/K/L)
    ("stop", "Stop", "Playback", &[]),
    ("forward", "Play forward (press again = faster)", "Playback", &["L"]),
    ("reverse", "Play reverse (press again = faster)", "Playback", &["J"]),
    // held keys repeat (Windows key repeat); the viewer shows the exact frame each step
    ("prev_frame", "Previous frame", "Playback", &["Left"]),
    ("next_frame", "Next frame", "Playback", &["Right"]),
    ("back_1s", "Back one second", "Playback", &["Shift+Left"]),
    ("fwd_1s", "Forward one second", "Playback", &["Shift+Right"]),
    ("prev_edit", "Previous edit point", "Playback", &["Up"]),
    ("next_edit", "Next edit point", "Playback", &["Down"]),
    ("go_start", "Go to start", "Playback", &["Home"]),
    ("go_end", "Go to end", "Playback", &["End"]),
    ("mark_in", "Mark in", "Playback", &["I"]),
    ("mark_out", "Mark out", "Playback", &["O"]),
    ("tool_select", "Selection tool", "Edit", &["A"]),
    ("tool_trim", "Trim tool", "Edit", &["T"]),
    ("tool_blade", "Blade tool", "Edit", &["B"]),
    // S cuts at the skimmer when the mouse is over the timeline, else at the playhead (FCP/Premiere);
    // Resolve's Ctrl+B stays as an alias
    ("split", "Split at mouse / playhead", "Edit", &["S", "Ctrl+B", "Ctrl+\\"]),
    ("snapping", "Snapping on/off", "Edit", &["N"]),
    ("linked", "Linked selection on/off", "Edit", &["Ctrl+Shift+L"]),
    ("ripple_delete", "Ripple delete", "Edit", &["Shift+Backspace", "Delete"]),
    ("delete", "Delete (leave gap)", "Edit", &["Backspace"]),
    ("enable", "Enable / disable clip", "Edit", &["D"]),
    ("dissolve", "Add cross dissolve", "Edit", &["Ctrl+T"]),
    ("select_all", "Select all", "Edit", &["Ctrl+A"]),
    ("deselect", "Deselect all", "Edit", &["Ctrl+Shift+A"]),
    ("copy", "Copy clips or keyframes", "Edit", &["Ctrl+C"]),
    ("cut", "Cut clips", "Edit", &["Ctrl+X"]),
    ("paste", "Paste at playhead", "Edit", &["Ctrl+V"]),
    ("paste_attributes", "Paste attributes (effects, position, volume)", "Edit", &["Alt+V"]),
    ("marker", "Add marker / edit the one here", "Markers", &["M"]),
    ("prev_marker", "Previous marker", "Markers", &["Shift+Up"]),
    ("next_marker", "Next marker", "Markers", &["Shift+Down"]),
    ("undo", "Undo", "Edit", &["Ctrl+Z"]),
    ("redo", "Redo", "Edit", &["Ctrl+Shift+Z", "Ctrl+Y"]),
    ("overwrite", "Overwrite newest clip at playhead", "Edit", &["F10"]),
    ("append", "Append newest clip at end", "Edit", &["Shift+F12"]),
    ("keyframe", "Add / remove keyframe (stops while playing)", "Keyframes", &["K"]),
    ("next_key", "Next keyframe", "Keyframes", &["Shift+K"]),
    ("prev_key", "Previous keyframe", "Keyframes", &["Alt+K"]),
    ("skim", "Hover skimming on/off", "View", &["P"]),
    ("fit", "Zoom timeline to fit", "View", &["Shift+Z"]),
    ("zoom_in", "Zoom timeline in", "View", &["Ctrl+=", "Ctrl++"]),
    ("zoom_out", "Zoom timeline out", "View", &["Ctrl+-"]),
    ("page_media", "Media page", "View", &["Shift+2"]),
    ("page_edit", "Edit page", "View", &["Shift+4"]),
    ("page_deliver", "Deliver page", "View", &["Shift+8"]),
    ("perf_hud", "Performance overlay", "View", &["Ctrl+Shift+P"]),
    ("settings", "Settings", "View", &["Ctrl+,"]),
    ("import", "Import media", "File", &["Ctrl+I"]),
    ("open", "Open project", "File", &["Ctrl+O"]),
    ("save", "Save project", "File", &["Ctrl+S"]),
    ("save_as", "Save project as", "File", &["Ctrl+Shift+S"]),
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
    /// so Ctrl+Shift+Z isn't eaten by Ctrl+Z.
    pub fn triggered(&self, ctx: &egui::Context) -> Vec<&'static str> {
        let mut all: Vec<(Binding, &'static str)> = self.map.iter().flat_map(|(id, v)| v.iter().map(move |b| (*b, *id))).collect();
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
