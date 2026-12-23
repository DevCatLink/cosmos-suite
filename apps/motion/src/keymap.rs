//! Rebindable keyboard shortcuts. Defaults follow After Effects; user changes are stored in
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

/// Every action that can have a shortcut: (id, label, category, After Effects-style defaults).
pub const ACTIONS: &[(&str, &str, &str, &[&str])] = &[
    ("tool_select", "Selection tool", "Tools", &["V"]),
    ("tool_hand", "Hand tool (pan the viewer)", "Tools", &["H"]),
    ("tool_anchor", "Pan Behind tool (move the anchor point)", "Tools", &["Y"]),
    ("tool_shape", "Shape tool (press again: next shape)", "Tools", &["Q"]),
    ("tool_pen", "Pen tool (draw masks)", "Tools", &["G"]),
    ("tool_text", "Text tool", "Tools", &["Ctrl+T"]),
    ("play", "Play / stop", "Playback", &["Space"]),
    ("ram_preview", "RAM preview (work area)", "Playback", &["0"]),
    ("prev_frame", "Previous frame", "Playback", &["PageUp", "Ctrl+Left"]),
    ("next_frame", "Next frame", "Playback", &["PageDown", "Ctrl+Right"]),
    ("back_10", "Back 10 frames", "Playback", &["Shift+PageUp", "Ctrl+Shift+Left"]),
    ("fwd_10", "Forward 10 frames", "Playback", &["Shift+PageDown", "Ctrl+Shift+Right"]),
    ("go_start", "Go to start", "Playback", &["Home"]),
    ("go_end", "Go to end", "Playback", &["End"]),
    ("prev_key", "Previous keyframe", "Playback", &["J"]),
    ("next_key", "Next keyframe", "Playback", &["K"]),
    ("work_start", "Set work area start", "Playback", &["B"]),
    ("work_end", "Set work area end", "Playback", &["N"]),
    ("reveal_pos", "Reveal Position", "Timeline", &["P"]),
    ("reveal_scale", "Reveal Scale", "Timeline", &["S"]),
    ("reveal_rot", "Reveal Rotation", "Timeline", &["R"]),
    ("reveal_opacity", "Reveal Opacity", "Timeline", &["T"]),
    ("reveal_anchor", "Reveal Anchor Point", "Timeline", &["A"]),
    ("reveal_keys", "Reveal animated properties", "Timeline", &["U"]),
    ("reveal_masks", "Reveal masks", "Timeline", &["M"]),
    ("reveal_fx", "Reveal effects", "Timeline", &["E"]),
    ("graph", "Graph editor on/off", "Timeline", &["Shift+F3"]),
    ("snapping", "Snapping on/off", "Timeline", &["Ctrl+Shift+;"]),
    ("tl_zoom_in", "Zoom timeline in", "Timeline", &["="]),
    ("tl_zoom_out", "Zoom timeline out", "Timeline", &["-"]),
    ("easy_ease", "Easy ease", "Keyframes", &["F9"]),
    ("ease_in", "Easy ease in", "Keyframes", &["Shift+F9"]),
    ("ease_out", "Easy ease out", "Keyframes", &["Ctrl+Shift+F9"]),
    ("hold", "Toggle hold keyframe", "Keyframes", &["Ctrl+Alt+H"]),
    ("linear", "Linear keyframe", "Keyframes", &["Ctrl+Alt+L"]),
    ("duplicate", "Duplicate", "Layer", &["Ctrl+D"]),
    ("split", "Split layer at the playhead", "Layer", &["Ctrl+Shift+D"]),
    ("delete", "Delete", "Layer", &["Delete", "Backspace"]),
    ("trim_in", "Trim in point to playhead", "Layer", &["Alt+["]),
    ("trim_out", "Trim out point to playhead", "Layer", &["Alt+]"]),
    ("move_in", "Move layer in point to playhead", "Layer", &["["]),
    ("move_out", "Move layer out point to playhead", "Layer", &["]"]),
    ("precompose", "Pre-compose", "Layer", &["Ctrl+Shift+C"]),
    ("new_solid", "New solid", "Layer", &["Ctrl+Y"]),
    ("new_null", "New null object", "Layer", &["Ctrl+Alt+Shift+Y"]),
    ("new_adjust", "New adjustment layer", "Layer", &["Ctrl+Alt+Y"]),
    ("nudge_left", "Nudge left", "Layer", &["Left"]),
    ("nudge_right", "Nudge right", "Layer", &["Right"]),
    ("nudge_up", "Nudge up", "Layer", &["Up"]),
    ("nudge_down", "Nudge down", "Layer", &["Down"]),
    ("nudge_left10", "Nudge left 10 px", "Layer", &["Shift+Left"]),
    ("nudge_right10", "Nudge right 10 px", "Layer", &["Shift+Right"]),
    ("nudge_up10", "Nudge up 10 px", "Layer", &["Shift+Up"]),
    ("nudge_down10", "Nudge down 10 px", "Layer", &["Shift+Down"]),
    ("select_all", "Select all", "Edit", &["Ctrl+A"]),
    ("deselect", "Deselect all", "Edit", &["F2"]),
    ("copy", "Copy (keyframes or layers)", "Edit", &["Ctrl+C"]),
    ("cut", "Cut", "Edit", &["Ctrl+X"]),
    ("paste", "Paste at the playhead", "Edit", &["Ctrl+V"]),
    ("undo", "Undo", "Edit", &["Ctrl+Z"]),
    ("redo", "Redo", "Edit", &["Ctrl+Shift+Z"]),
    ("new_comp", "New composition", "Composition", &["Ctrl+N"]),
    ("comp_settings", "Composition settings", "Composition", &["Ctrl+K"]),
    ("render_queue", "Add to render queue", "Composition", &["Ctrl+M"]),
    ("res_full", "Resolution: full", "Composition", &["Ctrl+J"]),
    ("res_half", "Resolution: half", "Composition", &["Ctrl+Shift+J"]),
    ("res_quarter", "Resolution: quarter", "Composition", &["Ctrl+Alt+Shift+J"]),
    ("fit", "Fit composition in the viewer", "Composition", &["Shift+/"]),
    ("zoom_in", "Zoom viewer in", "Composition", &["."]),
    ("zoom_out", "Zoom viewer out", "Composition", &[","]),
    ("transparency", "Transparency grid on/off", "Composition", &["Ctrl+Shift+G"]),
    ("guides", "Guides (thirds and safe areas) on/off", "Composition", &["Ctrl+'"]),
    ("perf_hud", "Performance overlay", "Composition", &["Ctrl+Shift+P"]),
    ("import", "Import footage", "File", &["Ctrl+I"]),
    ("open", "Open project", "File", &["Ctrl+O"]),
    ("save", "Save project", "File", &["Ctrl+S"]),
    ("save_as", "Save project as", "File", &["Ctrl+Shift+S"]),
    ("settings", "Settings", "File", &["Ctrl+,"]),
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
