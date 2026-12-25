//! User settings and pinned apps: %LOCALAPPDATA%\GalaxyStudio\Taskbar\settings.json.
//! The look (material + palette) is suite-wide: %LOCALAPPDATA%\GalaxyStudio\suite.json is read at
//! start and whenever it changes on disk, and written when the look is changed here, so every
//! Cosmos Studio app follows the same choice.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Align { #[default] Center, Left }

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Shape { Floating, #[default] Docked,
    /// Floating, split into islands (apps in the middle, status and clock on the right), solid
    Islands }

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum SearchAction { #[default] Launcher, WindowsSearch }

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum NowBarPos { #[default] Left, Status }

/// The bar on monitors other than the primary one: a simple bar (that monitor's windows and a
/// clock) or none.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum OtherScreens { #[default] Simple, Off }

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum TrayAction { #[default] Overflow, QuickSettings }

/// The battery next to the clock, as One UI 9 has it: a pill with the number in it, or only the number.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum BatteryStyle { #[default] Pill, Number }

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Recent { pub id: String, pub name: String, pub at_ms: i64 }

/// A pinned app: launched through its AppUserModelID (`shell:AppsFolder\<AUMID>`) or its exe.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Pin {
    pub name: String,
    #[serde(default)] pub aumid: Option<String>,
    #[serde(default)] pub path: Option<String>,
    /// Part of the Cosmos Studio group (drawn together in one pill).
    #[serde(default)] pub suite: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Config {
    #[serde(default)] pub align: Align,
    #[serde(default)] pub shape: Shape,
    /// Bar height in device-independent pixels (40 / 48 / 56).
    #[serde(default = "d_size")] pub size: u32,
    #[serde(default)] pub autohide: bool,
    #[serde(default = "yes")] pub hide_windows_taskbar: bool,
    #[serde(default)] pub tray_action: TrayAction,
    /// The number in the pill (the "Number" style always has it).
    #[serde(default = "yes")] pub show_battery_percent: bool,
    #[serde(default)] pub battery_style: BatteryStyle,
    #[serde(default)] pub search_action: SearchAction,
    /// Tapping Right Ctrl on its own starts Cosmos Select.
    #[serde(default = "yes")] pub rctrl_select: bool,
    /// Print on its own starts Cosmos Select instead of Windows' Snipping Tool.
    #[serde(default = "yes")] pub print_select: bool,
    /// Bar buttons for Cosmos Select and the touch keyboard (off since 0.2.2: Right Ctrl and the
    /// Control Center tiles do the same). Older settings files lack them, so they go off once.
    #[serde(default)] pub show_select_button: bool,
    #[serde(default)] pub show_keyboard_button: bool,
    /// The connected phone's battery in the status area (off since 0.3.1; the Control Center's
    /// Cosmos Link card shows it). New field, so older settings files get it off too.
    #[serde(default)] pub show_phone_battery: bool,
    /// Now Bar position: the left edge (default, where Windows has its widgets) or next to the
    /// status icons.
    #[serde(default)] pub now_bar_pos: NowBarPos,
    /// "Performance" in the Now Bar (off until switched on), and the values on the pill
    /// (sysload::Kind ids, at most three).
    #[serde(default)] pub now_perf: bool,
    #[serde(default = "d_perf_pins")] pub now_perf_pins: Vec<String>,
    /// "Taskbar on other screens": Simple (default) or Off.
    #[serde(default)] pub other_screens: OtherScreens,
    /// Highlights, sliders and active toggles: "White" (One UI 9 quick panel, default) or "Blue".
    #[serde(default = "d_accent")] pub accent: String,
    /// Cosmos Start menu on the Win key and the Start button (off: Windows' own).
    #[serde(default = "yes")] pub galaxy_start: bool,
    /// The Start menu's "Recommended" section.
    #[serde(default = "yes")] pub start_recommended: bool,
    #[serde(default)] pub start_pins: Vec<crate::startmenu::StartPin>,
    /// The default Start pins were added once.
    #[serde(default)] pub start_seeded: bool,
    /// Cosmos Settings can switch Cosmos Shell with this (None = not asked).
    #[serde(default)] pub galaxy_shell: Option<bool>,
    /// Spotify app Client ID (developer.spotify.com) for the heart on the Now Bar card.
    #[serde(default)] pub spotify_client_id: String,
    /// Windows 11-style search box in the bar (off: the magnifier button).
    #[serde(default = "yes")] pub search_box: bool,
    /// Window previews when pointing at an app (off: only its name as a tooltip).
    #[serde(default = "yes")] pub window_previews: bool,
    /// Icon motion after OpenTaskbar (magnify, hop, bounce, swing …), see ui/motion.rs.
    #[serde(default)] pub motion: Motion,
    /// Left Alt+Space opens the search (takes the window-menu shortcut while the bar runs).
    #[serde(default = "yes")] pub alt_space: bool,
    /// 0.3.1 fixed plain Space opening the search; "alt_space" is switched back on once (the
    /// "Turn off Alt+Space.bat" had to turn it off on 0.3.0).
    #[serde(default)] pub alt_space_fix_v1: bool,
    /// Remember what was opened from the search (search_recent.json).
    #[serde(default = "yes")] pub search_history: bool,
    /// The clock opens the Cosmos notification panel (off: Windows' own via Win+N).
    #[serde(default = "yes")] pub notification_panel: bool,
    /// Our banners and list replace Windows' own (applies once our panel can read
    /// Windows notifications).
    #[serde(default = "yes")] pub disable_windows_center: bool,
    #[serde(default)] pub pins: Vec<Pin>,
    /// Settings generation: 1 = edge-to-edge, always shown (the default since 21.12.);
    /// 2 = glass_popup "accent" migrated to "auto" (0.3.1).
    #[serde(default)] pub layout_v: u8,
    /// Clock and status icons open one combined panel.
    #[serde(default)] pub combine_panels: bool,
    /// Control Center toggle order and hidden toggles.
    #[serde(default)] pub cc_order: Vec<String>,
    #[serde(default)] pub cc_hidden: Vec<String>,
    /// Control Center shows all toggle rows (else the first two).
    #[serde(default)] pub cc_expanded: bool,
    /// The notification center's calendar shows only the current week (else the whole month).
    /// (Cosmos Settings' key, SUITE.md "Settings change contract".)
    #[serde(default = "yes")] pub calendar_collapsed: bool,
    /// Ctrl+Alt+A opens the Control Center.
    #[serde(default = "yes")] pub cc_hotkey: bool,
    /// Cosmos Select / Cosmos Share hosted in this process (off = "Run separately").
    #[serde(default = "yes")] pub host_select: bool,
    #[serde(default = "yes")] pub host_share: bool,
    #[serde(default = "yes")] pub host_record: bool,
    /// Safe mode (also `--safe`): Share, Select, Record, Control Center radios, the update check,
    /// window previews and Index search stay off, to find a misbehaving part.
    #[serde(default)] pub safe_mode: bool,
    /// One UI 9 frosted glass on the bar and everything it opens (solid #121214 when off).
    #[serde(default = "yes")] pub frosted: bool,
    /// How the bar gets its blur: "auto" (docked: window acrylic accent, floating: composition
    /// backdrop), "accent" or "backdrop". Only for testing on new Windows builds.
    #[serde(default = "d_glass_bar")] pub glass_bar: String,
    /// How popups (Control Center, notifications, menus, previews, search, banners) are blurred:
    /// "auto" (default: blur on panels that take the focus, solid tooltips/previews/banners),
    /// "accent", "blurbehind" or "hostbackdrop".
    #[serde(default = "d_glass_popup")] pub glass_popup: String,
    /// Tint of every glass surface, 0.0–1.0 (unset: panels 0.34, menus 0.40, bar 0.42 + up to
    /// 0.12 over bright wallpapers). For A/B tests on the laptop; restart the taskbar after editing.
    #[serde(default)] pub glass_tint: Option<f32>,
    /// Recently launched apps (search panel, empty query).
    #[serde(default)] pub recent: Vec<Recent>,
    /// Set once the default pins (File Explorer, Edge, Cosmos Studio apps) were added.
    #[serde(default)] pub seeded: bool,
    /// Cosmos Studio apps already pinned once (normalised exe paths): a suite app installed later
    /// is pinned once, and one the user unpinned stays unpinned.
    #[serde(default)] pub suite_offered: Vec<String>,
    /// settings.json exists but couldn't be read this run: never overwrite it with defaults.
    #[serde(skip)] pub read_failed: bool,
    /// The file as last read or written (JSON object): saving merges three ways against it, so a
    /// change Cosmos Settings made meanwhile (and keys this version doesn't know) survive.
    #[serde(skip)] pub base: std::cell::RefCell<serde_json::Map<String, serde_json::Value>>,
}
fn d_size() -> u32 { 48 }
fn d_perf_pins() -> Vec<String> { vec!["cpu".into(), "memory".into()] }
fn d_accent() -> String { "White".into() }
fn d_glass_bar() -> String { "auto".into() }
fn d_glass_popup() -> String { "auto".into() }
fn yes() -> bool { true }

/// One kind of icon effect (names as in OpenTaskbar's settings).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum IconEffect { None, #[default] Hop, Bounce, Pulse, Swing, Spin, Jelly, Shake, Blink }

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum AppearEffect { None, #[default] GrowRise, Fade, Pop, Spin }

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum VanishEffect { None, #[default] ShrinkFade, Fade, Drop, Spin }

/// An effect played on an event: strength in %, one play in ms, how many plays.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct EventAnim { pub effect: IconEffect, pub strength: u32, pub duration_ms: u32, pub repeat: u32 }

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppearAnim { pub effect: AppearEffect, pub strength: u32, pub duration_ms: u32 }

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct VanishAnim { pub effect: VanishEffect, pub strength: u32, pub duration_ms: u32 }

/// Icon motion. Off until switched on; the values are a tuned set of OpenTaskbar's effects.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Motion {
    pub enabled: bool,
    pub magnify: bool,
    /// Peak size in % (100 = off), reach in % of the stock radius, speed in %, lift in points.
    pub magnify_size: u32,
    pub magnify_range: u32,
    pub magnify_speed: u32,
    pub magnify_lift: u32,
    /// How far a clicked icon squishes, in % (0 = off).
    pub press_depth: u32,
    pub mouseover: EventAnim,
    pub launch: EventAnim,
    pub restore: EventAnim,
    pub attention: EventAnim,
    pub appear: AppearAnim,
    pub vanish: VanishAnim,
}

impl Default for EventAnim { fn default() -> Self { EventAnim { effect: IconEffect::Hop, strength: 100, duration_ms: 500, repeat: 1 } } }

impl Default for AppearAnim { fn default() -> Self { AppearAnim { effect: AppearEffect::GrowRise, strength: 100, duration_ms: 220 } } }

impl Default for VanishAnim { fn default() -> Self { VanishAnim { effect: VanishEffect::ShrinkFade, strength: 100, duration_ms: 240 } } }

impl Default for Motion {
    fn default() -> Self {
        Motion {
            enabled: false, magnify: true,
            magnify_size: 130, magnify_range: 80, magnify_speed: 120, magnify_lift: 6, press_depth: 14,
            mouseover: EventAnim { effect: IconEffect::Hop, strength: 150, duration_ms: 600, repeat: 2 },
            launch: EventAnim { effect: IconEffect::Bounce, strength: 100, duration_ms: 680, repeat: 1 },
            restore: EventAnim { effect: IconEffect::Hop, strength: 100, duration_ms: 260, repeat: 1 },
            attention: EventAnim { effect: IconEffect::Swing, strength: 100, duration_ms: 550, repeat: 3 },
            appear: AppearAnim { effect: AppearEffect::GrowRise, strength: 100, duration_ms: 220 },
            vanish: VanishAnim { effect: VanishEffect::ShrinkFade, strength: 100, duration_ms: 240 },
        }
    }
}

impl Default for Config {
    fn default() -> Self { serde_json::from_str("{}").unwrap() }
}

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio")
}

/// Write `tmp`, then put it in `dst`'s place. On the disk before it replaces the old file: after a
/// power cut there is the old file or the new one, never an empty one.
pub fn replace_file(tmp: &Path, dst: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, dst)
}

fn dir() -> PathBuf { suite_dir().join("Taskbar") }

/// The suite-wide look shared by every Cosmos Studio app (suite.json).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SuiteLook {
    #[serde(default)] pub backdrop: Backdrop,
    #[serde(default = "d_palette")] pub palette: String,
    /// Keys other apps may add are kept when we write the file.
    #[serde(flatten)] pub other: serde_json::Map<String, serde_json::Value>,
}
fn d_palette() -> String { crate::ui::PALETTES[0].name.into() }

impl Default for SuiteLook {
    fn default() -> Self { SuiteLook { backdrop: Backdrop::default(), palette: d_palette(), other: Default::default() } }
}

impl SuiteLook {
    pub fn load() -> Self {
        let mut l = Self::load_raw();
        if !crate::ui::win11() { l.backdrop = Backdrop::Solid; }
        l
    }
    fn load_raw() -> Self {
        std::fs::read(suite_dir().join("suite.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let d = suite_dir();
        let _ = std::fs::create_dir_all(&d);
        let tmp = d.join("suite.json.taskbar.tmp");
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = replace_file(&tmp, &d.join("suite.json"), &b);
        }
    }
    /// Palette index for the name (unknown names fall back to the suite default).
    pub fn palette_index(&self) -> usize {
        crate::ui::PALETTES.iter().position(|p| p.name.eq_ignore_ascii_case(&self.palette)).unwrap_or(0)
    }
}

impl Config {
    pub fn path() -> PathBuf { dir().join("settings.json") }

    /// Read settings.json. Pins are never thrown away: a file that doesn't parse is kept as
    /// `settings.json.bak` and its pins are rescued on their own; defaults are seeded only when
    /// there is no file at all.
    pub fn load() -> Self {
        let path = Self::path();
        let (mut c, how): (Config, String) = match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), "no file yet".into()),
            Err(e) => {
                crate::modules::log(&format!("settings: can't read {} ({e}); using defaults for this run without seeding", path.display()));
                (Config { seeded: true, read_failed: true, ..Config::default() }, format!("read error {e}"))
            }
            Ok(b) => match serde_json::from_slice::<Config>(&b) {
                Ok(c) => { *c.base.borrow_mut() = serde_json::from_slice(&b).unwrap_or_default(); (c, "ok".into()) }
                Err(e) => {
                    let bak = dir().join("settings.json.bak");
                    let _ = std::fs::write(&bak, &b);
                    // rescue the pins (and the rest of what still parses field by field)
                    let v: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
                    let mut c = Config { seeded: true, ..Config::default() };
                    if let Some(p) = v.get("pins").and_then(|p| serde_json::from_value::<Vec<Pin>>(p.clone()).ok()) { c.pins = p; }
                    if let Some(o) = v.get("suite_offered").and_then(|p| serde_json::from_value::<Vec<String>>(p.clone()).ok()) { c.suite_offered = o; }
                    crate::modules::log(&format!("settings: {} didn't parse ({e}); kept a copy as settings.json.bak and rescued {} pins", path.display(), c.pins.len()));
                    let how = format!("parse error, {} pins rescued", c.pins.len());
                    (c, how)
                }
            },
        };
        let fresh = how == "no file yet";
        c.size = c.size.clamp(36, 64);
        for p in &mut c.pins { p.name = shown_name(&p.name); }
        for p in &mut c.start_pins { p.name = shown_name(&p.name); }
        for r in &mut c.recent { r.name = shown_name(&r.name); }
        if c.layout_v < 1 {
            // the bar is edge to edge and always shown by default now
            c.shape = Shape::Docked;
            c.autohide = false;
            c.layout_v = 1;
            c.save();
        }
        if !c.alt_space_fix_v1 {
            if !c.alt_space { crate::modules::log("settings: Left Alt+Space switched back on (fixed in 0.3.1)"); }
            c.alt_space = true;
            c.alt_space_fix_v1 = true;
            c.save();
        }
        if c.layout_v < 2 {
            // 0.2.1 saved "glass_popup": "accent" explicitly, so 0.3.0's "auto" default never
            // applied and the accent blurred the whole popup rectangle (the dark square box)
            if c.glass_popup.eq_ignore_ascii_case("accent") {
                c.glass_popup = "auto".into();
                crate::modules::log("settings: glass_popup \"accent\" (saved by 0.2.1) changed to \"auto\" once");
            }
            c.layout_v = 2;
            c.save();
        }
        let suite = suite_pins();
        if fresh {
            c.pins = default_pins();
            c.seeded = true;
            c.suite_offered = suite.iter().filter_map(|p| p.path.as_deref().map(norm)).collect();
            c.save();
        } else {
            c.seeded = true;
            if c.suite_offered.is_empty() {
                // first run of this version: whatever suite apps are installed now count as offered,
                // so the ones the user unpinned don't come back (older builds re-added them every start)
                c.suite_offered = suite.iter().filter_map(|p| p.path.as_deref().map(norm)).collect();
                c.save();
            } else {
                // a Cosmos app installed since: pin it once
                let mut added = false;
                for p in suite {
                    let Some(n) = p.path.as_deref().map(norm) else { continue };
                    if c.suite_offered.contains(&n) { continue; }
                    c.suite_offered.push(n);
                    if !c.pins.iter().any(|q| same_path(q.path.as_deref(), p.path.as_deref())) { c.pins.push(p); }
                    added = true;
                }
                if added { c.save(); }
            }
        }
        crate::modules::log(&format!("settings: {} ({how}), {} pins; exe {}{}", path.display(), c.pins.len(),
            std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(), crate::modules::package_note()));
        c
    }

    /// Cosmos Settings changed settings.json (it broadcasts "GalaxyStudio.SettingsChanged"): the
    /// file as it is now, or None when it can't be read (then nothing changes).
    pub fn reload() -> Option<Config> {
        let b = std::fs::read(Self::path()).ok()?;
        let mut c: Config = serde_json::from_slice(&b).map_err(|e| crate::modules::log(&format!("settings: changed file didn't parse ({e}); kept the current settings"))).ok()?;
        c.size = c.size.clamp(36, 64);
        for p in &mut c.pins { p.name = shown_name(&p.name); }
        for p in &mut c.start_pins { p.name = shown_name(&p.name); }
        for r in &mut c.recent { r.name = shown_name(&r.name); }
        *c.base.borrow_mut() = serde_json::from_slice(&b).unwrap_or_default();
        Some(c)
    }

    /// Write settings.json atomically (temp file + replace), retrying briefly when another
    /// process has the file open, and say in taskbar.log when it can't (it used to fail silently).
    /// Three-way merge with the file on disk: keys we changed since we last read/wrote it win,
    /// everything else (a newer change by Cosmos Settings, unknown keys) is kept as it is on disk.
    pub fn save(&self) {
        if self.read_failed { crate::modules::log("settings: not saved (the file couldn't be read at start, so saving would replace your pins)"); return; }
        let d = dir();
        let _ = std::fs::create_dir_all(&d);
        let (tmp, dst) = (d.join("settings.json.tmp"), d.join("settings.json"));
        let ours = match serde_json::to_value(self) { Ok(serde_json::Value::Object(m)) => m, Ok(_) => return, Err(e) => { crate::modules::log(&format!("settings: can't serialise ({e})")); return } };
        let theirs: serde_json::Map<String, serde_json::Value> = std::fs::read(&dst).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let merged = {
            let base = self.base.borrow();
            let mut m = theirs.clone();
            for (k, v) in &ours {
                if base.get(k) != Some(v) || !theirs.contains_key(k) { m.insert(k.clone(), v.clone()); }
            }
            m
        };
        let b = match serde_json::to_vec_pretty(&merged) { Ok(b) => b, Err(e) => { crate::modules::log(&format!("settings: can't serialise ({e})")); return } };
        let mut last = String::new();
        for attempt in 0..5 {
            if attempt > 0 { std::thread::sleep(std::time::Duration::from_millis(40 * attempt)); }
            match replace_file(&tmp, &dst, &b) {
                Ok(()) => { *self.base.borrow_mut() = merged; return; }
                Err(e) => last = e.to_string(),
            }
        }
        // still refused (e.g. a handle without delete sharing): overwrite in place
        match std::fs::write(&dst, &b) {
            Ok(()) => { *self.base.borrow_mut() = merged; crate::modules::log(&format!("settings: replacing {} failed ({last}); wrote it in place", dst.display())); }
            Err(e) => crate::modules::log(&format!("settings: COULD NOT SAVE {} ({last}; {e}) — pins will be lost at the next start", dst.display())),
        }
    }

    /// Settings → "Import Windows taskbar pins": add the apps pinned to Windows' own taskbar
    /// (its .lnk files) that aren't pinned here yet. Returns how many were added.
    pub fn import_windows_pins(&mut self) -> usize {
        let Some(dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")) else { return 0 };
        let Ok(rd) = std::fs::read_dir(&dir) else { return 0 };
        let mut n = 0;
        for e in rd.flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) { continue; }
            let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let Some((target, aumid)) = resolve_lnk(&p) else { continue };
            let pin = Pin { name, aumid, path: target, suite: false };
            if pin.path.is_none() && pin.aumid.is_none() { continue; }
            let dup = self.pins.iter().any(|q| (pin.path.is_some() && same_path(q.path.as_deref(), pin.path.as_deref()))
                || (pin.aumid.is_some() && q.aumid.as_deref().is_some_and(|a| Some(a.to_lowercase()) == pin.aumid.as_ref().map(|b| b.to_lowercase()))));
            if !dup { self.pins.push(pin); n += 1; }
        }
        n
    }
}

/// A shortcut's target path (any file or folder), if it has one.
pub fn lnk_target(p: &Path) -> Option<String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        pf.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
        (!s.is_empty()).then_some(s)
    }
}

/// PKEY_AppUserModel_ID
pub const PKEY_AUMID: windows::Win32::Foundation::PROPERTYKEY = windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };

/// A shortcut's target exe and/or explicit AppUserModelID (Store apps' pins have only the latter).
fn resolve_lnk(p: &Path) -> Option<(Option<String>, Option<String>)> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, PropertiesSystem::IPropertyStore};
    use windows::core::{HSTRING, Interface};
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        pf.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        let target = link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()
            .map(|_| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]))
            .filter(|s| s.to_lowercase().ends_with(".exe"));
        let aumid = link.cast::<IPropertyStore>().ok().and_then(|st| {
            let v = st.GetValue(&PKEY_AUMID).ok()?;
            let s = windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&v).ok()?;
            let out = s.to_string().ok();
            CoTaskMemFree(Some(s.0 as _));
            out.filter(|s| !s.is_empty())
        });
        Some((target, aumid))
    }
}

/// Case-insensitive path comparison (Windows paths).
pub fn same_path(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) { (Some(a), Some(b)) => norm(a) == norm(b), _ => false }
}

pub fn norm(p: &str) -> String { p.trim_start_matches(r"\\?\").replace('/', "\\").to_lowercase() }

/// Directory this exe runs from.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}

/// A Cosmos Studio app installed next to this one (`<exe dir>\..\<App>\<App>.exe`) or in
/// Downloads\Galaxy Studio.
pub fn sibling_exe(stem: &str) -> Option<PathBuf> {
    let parent = exe_dir().parent().map(Path::to_path_buf);
    let downloads = std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Downloads").join("Galaxy Studio"));
    [parent, downloads].into_iter().flatten().map(|d| d.join(stem).join(format!("{stem}.exe"))).find(|p| p.is_file())
}

/// The name an app is shown with: the suite was called Cosmos before, and exes, older shortcuts and
/// saved pins still carry those names. Names of other makers ("Galaxy Buds") stay.
pub fn shown_name(name: &str) -> String {
    const OURS: &[&str] = &["AI", "Desktop", "Display", "Files", "Gallery", "Index", "Lounge", "Mail", "Messenger", "Motion", "Move", "Music",
        "Photo", "Play", "Record", "Select", "Settings", "Share", "Studio", "Taskbar", "Tasks", "Update", "Write"];
    let Some((suite, app)) = name.split_once(' ') else { return name.into() };
    if !suite.eq_ignore_ascii_case("Galaxy") && !suite.eq_ignore_ascii_case("Cosmos") { return name.into(); }
    let app = if app.eq_ignore_ascii_case("Video") { "Studio" } else if app.eq_ignore_ascii_case("Chat") { "AI" } else { app };
    OURS.iter().find(|a| a.eq_ignore_ascii_case(app)).map_or_else(|| name.into(), |a| format!("Cosmos {a}"))
}

/// Every installed Cosmos Studio app, pinned by default. Cosmos Select is a bar button instead
/// (`--now` starts a screen search).
pub fn suite_pins() -> Vec<Pin> {
    let mut out = Vec::new();
    for (name, exe) in [
        ("Cosmos Files", "GalaxyFiles"),
        ("Cosmos Gallery", "GalaxyGallery"),
        ("Cosmos Photo", "GalaxyPhoto"),
        ("Cosmos Studio", "GalaxyVideo"),
        ("Cosmos Motion", "GalaxyMotion"),
        ("Cosmos AI", "GalaxyChat"),
        ("Cosmos Mail", "GalaxyMail"),
        ("Cosmos Share", "GalaxyShare"),
        ("Cosmos Settings", "GalaxySettings"),
    ] {
        if let Some(p) = sibling_exe(exe) {
            let path = std::fs::canonicalize(&p).unwrap_or(p).to_string_lossy().trim_start_matches(r"\\?\").to_string();
            out.push(Pin { name: name.into(), aumid: None, path: Some(path), suite: true });
        }
    }
    out
}

fn default_pins() -> Vec<Pin> {
    let mut v = suite_pins();
    let win = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    v.push(Pin { name: "File Explorer".into(), aumid: Some("Microsoft.Windows.Explorer".into()), path: Some(format!(r"{win}\explorer.exe")), suite: false });
    for edge in [r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"] {
        if Path::new(edge).is_file() {
            v.push(Pin { name: "Microsoft Edge".into(), aumid: Some("MSEdge".into()), path: Some(edge.into()), suite: false });
            break;
        }
    }
    v
}
