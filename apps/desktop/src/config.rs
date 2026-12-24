//! Settings and layout: %LOCALAPPDATA%\GalaxyStudio\Desktop\desktop.json.
//! The look (material + palette) is suite-wide: %LOCALAPPDATA%\GalaxyStudio\suite.json is read at
//! start and whenever it changes on disk, and written when the look is changed here.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::util::{data_dir, read_retry, suite_dir, write_atomic};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Clock, Weather, Battery, Phone, Media, System, Notes, Photo, Toggles, Apps, Mail, Agenda, Recent, Search, WeatherClock,
    Month, Timer, Todo, Clipboard, Downloads, Countdown, Internet, Calc, Links }

impl Kind {
    pub const ALL: [Kind; 24] = [Kind::WeatherClock, Kind::Clock, Kind::Weather, Kind::Battery, Kind::Phone, Kind::Media, Kind::System, Kind::Notes,
        Kind::Photo, Kind::Toggles, Kind::Apps, Kind::Agenda, Kind::Mail, Kind::Recent, Kind::Search,
        Kind::Month, Kind::Timer, Kind::Todo, Kind::Countdown, Kind::Calc, Kind::Links, Kind::Internet, Kind::Downloads, Kind::Clipboard];
    pub fn name(self) -> &'static str {
        match self {
            Kind::Clock => "Clock", Kind::Weather => "Weather", Kind::Battery => "Battery", Kind::Phone => "Phone",
            Kind::Media => "Now playing", Kind::System => "System monitor", Kind::Notes => "Notes", Kind::Photo => "Photo frame",
            Kind::Toggles => "Quick toggles", Kind::Apps => "Cosmos apps", Kind::Mail => "Mail", Kind::Agenda => "Calendar",
            Kind::Recent => "Recent files", Kind::Search => "Search", Kind::WeatherClock => "Weather and clock",
            Kind::Calc => "Calculator", Kind::Links => "Quick links", Kind::Month => "Month", Kind::Timer => "Focus timer", Kind::Todo => "To-do",
            Kind::Clipboard => "Clipboard", Kind::Downloads => "Downloads", Kind::Countdown => "Countdown",
            Kind::Internet => "Internet",
        }
    }
    /// It shows the weather, so the forecast has to be fetched.
    pub fn has_weather(self) -> bool { matches!(self, Kind::Weather | Kind::WeatherClock) }
    /// Drawn on a card (else straight on the wallpaper).
    pub fn has_card(self) -> bool { self != Kind::WeatherClock }
    /// Not known to 0.2.4 and older, which would reset the whole layout over it.
    fn is_new(self) -> bool {
        matches!(self, Kind::Search | Kind::WeatherClock | Kind::Month | Kind::Timer | Kind::Todo
            | Kind::Clipboard | Kind::Downloads | Kind::Countdown | Kind::Internet | Kind::Calc | Kind::Links)
    }
    /// Default size in grid cells.
    pub fn default_size(self) -> (u8, u8) {
        match self {
            Kind::Clock | Kind::Weather | Kind::Media | Kind::Apps | Kind::Agenda | Kind::Recent | Kind::System | Kind::Search | Kind::WeatherClock
            | Kind::Timer | Kind::Internet | Kind::Calc | Kind::Links => (4, 2),
            Kind::Month | Kind::Todo | Kind::Clipboard | Kind::Downloads => (4, 3),
            _ => (2, 2),
        }
    }
    /// Smallest and largest size in cells (w, h).
    pub fn size_range(self) -> ((u8, u8), (u8, u8)) {
        match self {
            Kind::Clock => ((2, 1), (6, 3)),
            Kind::Weather => ((2, 2), (6, 4)),
            Kind::Media => ((2, 2), (6, 3)),
            Kind::Photo => ((2, 2), (8, 6)),
            Kind::Notes => ((2, 2), (6, 6)),
            Kind::Agenda | Kind::Recent => ((2, 2), (6, 6)),
            Kind::Search => ((3, 2), (6, 6)),
            Kind::WeatherClock => ((3, 2), (8, 4)),
            Kind::Apps => ((2, 1), (8, 4)),
            Kind::Month | Kind::Todo | Kind::Clipboard | Kind::Downloads => ((2, 2), (6, 6)),
            Kind::Links => ((2, 1), (8, 4)),
            Kind::Timer | Kind::Countdown | Kind::Internet | Kind::Calc => ((2, 2), (6, 4)),
            _ => ((2, 1), (6, 4)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum ClockStyle { #[default] OneUi, Digital, Analog }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum PhotoSource { #[default] Gallery, Folder }

/// Per-widget options (only the ones its kind uses matter).
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Opts {
    #[serde(default)] pub clock_style: ClockStyle,
    #[serde(default)] pub seconds: bool,
    /// Second time zone: Windows time-zone key name ("Pacific Standard Time"), empty = none.
    #[serde(default)] pub tz2: String,
    #[serde(default)] pub text: String,
    /// Sticky-note colour index.
    #[serde(default)] pub tint: u8,
    #[serde(default)] pub photo_source: PhotoSource,
    #[serde(default)] pub folder: String,
    /// Minutes between photos (0 = only on tap).
    #[serde(default = "d_interval")] pub interval_min: u32,
    /// Countdown target "YYYY-MM-DD".
    #[serde(default, skip_serializing_if = "String::is_empty")] pub date: String,
    /// Focus timer state (absolute end time, survives restarts).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub timer: Option<crate::widgets::timer::TimerState>,
    /// To-do items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub todos: Vec<crate::widgets::todo::Todo>,
    /// Quick links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub links: Vec<crate::widgets::links::Link>,
}
fn d_interval() -> u32 { 15 }

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WidgetCfg {
    pub id: u32,
    pub kind: Kind,
    /// Grid cell of the top-left corner (column, row) on its monitor's cell grid. None = an old
    /// layout saved as x/y, migrated to the nearest free cell on first draw.
    #[serde(default)] pub cell: Option<[i32; 2]>,
    /// Old free position in DIP (read for migration only).
    #[serde(default, skip_serializing)] pub x: f32,
    #[serde(default, skip_serializing)] pub y: f32,
    /// Size in grid cells.
    pub w: u8,
    pub h: u8,
    /// Display the widget lives on (`Monitor::key`); unknown/missing → the primary display.
    #[serde(default)] pub monitor: String,
    #[serde(default)] pub opts: Opts,
    /// Its own cell and size while its display is away (or has another resolution) and it is shown
    /// on the primary one meanwhile: this is what gets saved, and where it goes back to.
    #[serde(skip)] pub home: Option<([i32; 2], u8, u8)>,
}

impl WidgetCfg {
    /// Back to its own cell and size. True when it was somewhere else.
    pub fn go_home(&mut self) -> bool {
        let Some((cell, w, h)) = self.home.take() else { return false };
        let moved = (self.cell, self.w, self.h) != (Some(cell), w, h);
        (self.cell, self.w, self.h) = (Some(cell), w, h);
        moved
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct WeatherCfg {
    /// The place shown ("Berlin, Germany").
    #[serde(default)] pub place: String,
    #[serde(default)] pub lat: f64,
    #[serde(default)] pub lon: f64,
    #[serde(default)] pub fahrenheit: bool,
    /// Ask Windows location instead of the typed city (off by default; needs Windows location on).
    #[serde(default)] pub use_windows_location: bool,
}

/// Order of the desktop icons when auto-arranged.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum SortBy { #[default] Name, Type, Date, Size }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum WallMode { #[default] Windows, Gradient, Video }

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WallCfg {
    #[serde(default)] pub mode: WallMode,
    #[serde(default)] pub gradient: u8,
    #[serde(default)] pub video: String,
    #[serde(default = "yes")] pub pause_on_battery: bool,
}
impl Default for WallCfg { fn default() -> Self { serde_json::from_str("{}").unwrap() } }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    /// "Replace desktop icons": hide Explorer's icons and draw our own grid (off by default).
    #[serde(default)] pub icon_grid: bool,
    #[serde(default = "yes")] pub auto_arrange: bool,
    #[serde(default)] pub sort: SortBy,
    /// Icon size in DIP (32 / 48 / 64).
    #[serde(default = "d_icon")] pub icon_size: u32,
    /// Free icon positions per display configuration → item key → [column, row].
    #[serde(default)] pub icon_cells: HashMap<String, HashMap<String, [i32; 2]>>,
    /// Cell size of the home-screen grid.
    #[serde(default)] pub density: crate::cells::Density,
    /// Show the cells while editing.
    #[serde(default = "yes")] pub show_grid: bool,
    /// Widgets of a kind this version doesn't know (written by a newer one) are left out, instead
    /// of the whole file failing to load.
    #[serde(default, deserialize_with = "known_widgets")] pub widgets: Vec<WidgetCfg>,
    /// File only (see `save`): kinds added after 0.2.4, which refuses a whole desktop.json with an
    /// unknown kind in `widgets`. Kept apart, a rollback only loses these widgets, not the layout and notes.
    #[serde(default, deserialize_with = "known_widgets")] widgets_new: Vec<WidgetCfg>,
    #[serde(default)] pub weather: WeatherCfg,
    #[serde(default)] pub wallpaper: WallCfg,
    /// Small pencil button bottom-right that starts edit mode.
    #[serde(default = "yes")] pub edit_button: bool,
    #[serde(default)] pub seeded: bool,
}
fn yes() -> bool { true }

fn known_widgets<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<WidgetCfg>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(all.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}
fn d_icon() -> u32 { 48 }

impl Default for Config { fn default() -> Self { serde_json::from_str("{}").unwrap() } }

fn path() -> PathBuf { data_dir().join("desktop.json") }

/// desktop.json is there but couldn't be opened at the start: it is copied before we replace it.
static UNREAD: AtomicBool = AtomicBool::new(false);

impl Config {
    /// At the start: the saved desktop, or a fresh one.
    pub fn load() -> Self {
        match read_retry(&path()) {
            Ok(b) => Self::parse(&b).unwrap_or_else(|e| {
                // unreadable: start fresh, but keep the notes and layout in it for a manual rescue
                crate::util::log(&format!("desktop.json can't be read ({e}); kept as desktop.json.broken"));
                let _ = std::fs::write(path().with_extension("json.broken"), &b);
                Config::default()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    crate::util::log(&format!("desktop.json can't be opened ({e})"));
                    UNREAD.store(true, Ordering::Relaxed);
                }
                Config::default()
            }
        }
    }
    /// While running: the file as another app left it. None = it can't be read, keep what we have.
    pub fn reload() -> Option<Self> {
        let r = read_retry(&path()).map_err(|e| e.to_string()).and_then(|b| Self::parse(&b).map_err(|e| e.to_string()));
        if let Err(e) = &r { crate::util::log(&format!("desktop.json can't be read ({e}); nothing changed")); }
        r.ok()
    }
    fn parse(b: &[u8]) -> serde_json::Result<Self> {
        let mut c: Config = serde_json::from_slice(b)?;
        c.merge_new();
        c.icon_size = c.icon_size.clamp(32, 96);
        Ok(c)
    }
    /// False when it couldn't be written (disk full…): the old file is still there.
    pub fn save(&self) -> bool {
        if UNREAD.load(Ordering::Relaxed) {
            if let Err(e) = std::fs::copy(path(), path().with_extension("json.broken")) && e.kind() != std::io::ErrorKind::NotFound {
                crate::util::log(&format!("desktop.json still can't be opened ({e}); not saved"));
                return false;
            }
            UNREAD.store(false, Ordering::Relaxed);
        }
        match write_atomic(&path(), &self.to_file()) {
            Ok(()) => true,
            Err(e) => { crate::util::log(&format!("desktop.json can't be saved: {e}")); false }
        }
    }
    fn to_file(&self) -> Vec<u8> {
        let mut f = self.clone();
        for w in &mut f.widgets { w.go_home(); }
        (f.widgets_new, f.widgets) = f.widgets.into_iter().partition(|w| w.kind.is_new());
        serde_json::to_vec_pretty(&f).unwrap_or_default()
    }
    /// Put `widgets_new` back into the one list the app works with. Cosmos Settings numbers added
    /// widgets by `widgets` alone, so an id can be taken twice: the second one gets a new id.
    fn merge_new(&mut self) {
        for mut w in std::mem::take(&mut self.widgets_new) {
            if self.widgets.iter().any(|x| x.id == w.id) { w.id = self.next_id(); }
            self.widgets.push(w);
        }
    }
    pub fn next_id(&self) -> u32 { self.widgets.iter().map(|w| w.id).max().unwrap_or(0) + 1 }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }

/// The suite-wide look shared by every Cosmos Suite app (suite.json).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SuiteLook {
    #[serde(default)] pub backdrop: Backdrop,
    #[serde(default = "d_palette")] pub palette: String,
    /// Keys other apps may add are kept when we write the file.
    #[serde(flatten)] pub other: serde_json::Map<String, serde_json::Value>,
}
fn d_palette() -> String { crate::theme::PALETTES[0].name.into() }

impl Default for SuiteLook {
    fn default() -> Self { SuiteLook { backdrop: Backdrop::default(), palette: d_palette(), other: Default::default() } }
}

impl SuiteLook {
    /// None = there is a file but it can't be read (another app is writing it, say).
    pub fn load() -> Option<Self> {
        match read_retry(&suite_dir().join("suite.json")) {
            Ok(b) => serde_json::from_slice(&b).ok(),
            Err(e) => (e.kind() == std::io::ErrorKind::NotFound).then(Self::default),
        }
    }
    pub fn save(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(self) { let _ = write_atomic(&suite_dir().join("suite.json"), &b); }
    }
    pub fn palette_index(&self) -> usize {
        crate::theme::PALETTES.iter().position(|p| p.name.eq_ignore_ascii_case(&self.palette)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_places_are_not_saved() {
        let mut c = Config::parse(br#"{"widgets":[{"id":1,"kind":"notes","cell":[7,2],"w":4,"h":3,"monitor":"B","opts":{"text":"hi"}}]}"#).unwrap();
        (c.widgets[0].home, c.widgets[0].cell, c.widgets[0].w, c.widgets[0].h) = (Some(([7, 2], 4, 3)), Some([0, 0]), 1, 1);
        let f = Config::parse(&c.to_file()).unwrap();
        let w = &f.widgets[0];
        assert_eq!((w.cell, w.w, w.h, w.opts.text.as_str(), w.home), (Some([7, 2]), 4, 3, "hi", None));
        assert_eq!(c.widgets[0].cell, Some([0, 0]), "the shown place stays");
    }

    #[test]
    fn search_widgets_are_kept_apart_and_come_back() {
        let c = Config::parse(br#"{"widgets":[{"id":1,"kind":"clock","w":4,"h":2}],"widgets_new":[{"id":1,"kind":"search","w":4,"h":2}]}"#).unwrap();
        assert_eq!(c.widgets.iter().map(|w| (w.id, w.kind)).collect::<Vec<_>>(), [(1, Kind::Clock), (2, Kind::Search)]);
        let v: serde_json::Value = serde_json::from_slice(&c.to_file()).unwrap();
        assert_eq!((v["widgets"].as_array().unwrap().len(), v["widgets_new"][0]["kind"].as_str()), (1, Some("search")));
    }

    #[test]
    fn weather_clock_is_kept_apart_too() {
        let c = Config::parse(br#"{"widgets_new":[{"id":3,"kind":"weatherclock","w":4,"h":2}]}"#).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&c.to_file()).unwrap();
        assert_eq!((v["widgets"].as_array().unwrap().len(), v["widgets_new"][0]["kind"].as_str()), (0, Some("weatherclock")));
    }

    #[test]
    fn damaged_file_is_an_error_not_an_empty_desktop() {
        assert!(Config::parse(b"").is_err());
        assert!(Config::parse(&[0; 300]).is_err());
        assert!(Config::parse(br#"{"widgets":[{"id":1"#).is_err());
    }
    #[test]
    fn new_kinds_are_kept_apart() {
        // the nine new kinds, then two unknown ones
        let names = ["month", "timer", "todo", "clipboard", "downloads", "countdown", "internet", "calc", "links", "drives", "busy"];
        let list: Vec<String> = names.iter().enumerate().map(|(i, k)| format!(r#"{{"id":{},"kind":"{k}","w":2,"h":2}}"#, i + 1)).collect();
        let c = Config::parse(format!(r#"{{"widgets_new":[{}]}}"#, list.join(",")).as_bytes()).unwrap();
        assert_eq!(c.widgets.len(), 9, "the nine known, the unknown two skipped");
        let v: serde_json::Value = serde_json::from_slice(&c.to_file()).unwrap();
        let kept: Vec<&str> = v["widgets_new"].as_array().unwrap().iter().map(|w| w["kind"].as_str().unwrap()).collect();
        assert_eq!(kept, names[..9]);
        assert_eq!((v["widgets"].as_array().unwrap().len(), v["widgets_new"].as_array().unwrap().len()), (0, 9));
        for k in Kind::ALL { let (min, max) = k.size_range(); let d = k.default_size(); assert!(d.0 >= min.0 && d.1 >= min.1 && d.0 <= max.0 && d.1 <= max.1, "{k:?}"); }
        assert_eq!(Kind::ALL.len(), 24);
    }
}