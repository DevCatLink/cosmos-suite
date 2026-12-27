//! The Cosmos apps this setup offers on a desktop PC, in the order and groups the Apps page shows.
//! The ids match Cosmos Update's (`suite::APPS`), so folders, exes and Start menu names line up:
//! `<install>\Galaxy<Id>\Galaxy<Id>.exe`.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group { Shell, Media, Productivity, Connectivity }

impl Group {
    pub const ALL: [Group; 4] = [Group::Shell, Group::Media, Group::Productivity, Group::Connectivity];
    pub fn name(self) -> &'static str {
        match self { Group::Shell => "Shell", Group::Media => "Media", Group::Productivity => "Productivity", Group::Connectivity => "Connectivity" }
    }
}

pub struct AppDef {
    pub id: &'static str,
    pub group: Group,
    pub about: &'static str,
    /// Ticked on a fresh install.
    pub default: bool,
    /// Always installed (the update system itself).
    pub required: bool,
    /// Shown under the row in amber.
    pub note: Option<&'static str>,
    /// Gets a Start menu entry (Cosmos Index is a worker without a window).
    pub start_entry: bool,
    /// Sets an AppUserModelID of its own (Cosmos Update's NO_AUMID list: Video, Index, Relay don't).
    pub aumid: bool,
    /// Offered as a desktop shortcut when "Desktop shortcuts" is on (not the shell parts).
    pub desktop_icon: bool,
}

const fn app(id: &'static str, group: Group, about: &'static str) -> AppDef {
    AppDef { id, group, about, default: true, required: false, note: None, start_entry: true, aumid: true, desktop_icon: true }
}

pub const APPS: &[AppDef] = &[
    AppDef { desktop_icon: false, ..app("Taskbar", Group::Shell, "Taskbar with the Now Bar, Control Center, notifications and search") },
    AppDef { desktop_icon: false, ..app("Desktop", Group::Shell, "Widgets on the main screen, wallpaper on both screens") },
    app("Settings", Group::Shell, "One place for Windows and Cosmos app settings"),
    app("Tasks", Group::Shell, "A light task manager: what's slow and why"),
    AppDef { required: true, ..app("Update", Group::Shell, "Keeps every app up to date from GitHub (always installed)") },
    AppDef { aumid: false, ..app("Video", Group::Media, "Video editor; exports with the graphics chip's H.264, HEVC and AV1 encoders") },
    app("Gallery", Group::Media, "Photos and videos, with on-device search"),
    app("Photo", Group::Media, "Photo editor with RAW support"),
    app("Motion", Group::Media, "Motion graphics and titles"),
    app("Record", Group::Media, "Screen recorder and screenshots"),
    app("Play", Group::Media, "Game streaming client for Sunshine / GameStream hosts"),
    app("Files", Group::Productivity, "File explorer"),
    app("Mail", Group::Productivity, "Email for all your accounts"),
    app("Chat", Group::Productivity, "claude.ai in tabs, an AI that runs on this PC, and a writing helper on a hotkey"),
    app("Messenger", Group::Productivity, "WhatsApp Web in its own window (unofficial)"),
    app("Notes", Group::Productivity, "Documents and handwriting on one page; opens and saves Word files"),
    app("Trade", Group::Productivity, "Paper trading: real prices, play money"),
    app("Write", Group::Productivity, "Checks your grammar and spelling while you type"),
    app("Select", Group::Productivity, "Search anything on the screen"),
    AppDef { start_entry: false, aumid: false, desktop_icon: false,
        ..app("Index", Group::Productivity, "On-device AI search for photos and PDFs (works in the background, uses the GPU)") },
    app("Share", Group::Connectivity, "Quick Share and Cosmos Link: your phone's files, notifications and calls, also through your relay server"),
    AppDef { default: false, note: Some("The x64 virtual display driver isn't included: \"Mirror\" and one-window mode work, \"Second screen\" needs the x64 Virtual Display Driver installed by hand."),
        ..app("Display", Group::Connectivity, "Use your tablet as an extra screen") },
];

pub fn stem(id: &str) -> String { format!("Galaxy{id}") }
/// The name people see. Two apps were renamed: "Video" is shown as Cosmos Studio, "Chat" as Cosmos AI.
/// Their ids, folders and exes stay.
pub fn display_name(id: &str) -> String {
    match id { "Video" => "Cosmos Studio".into(), "Chat" => "Cosmos AI".into(), _ => format!("Cosmos {id}") }
}
/// The names an app's shortcuts had before the suite was called Cosmos, newest first.
pub fn old_names(id: &str) -> Vec<String> { galaxy_update::suite::old_names(id) }

/// Extras installed with an app (packed like apps; `dest` is below %LOCALAPPDATA%\GalaxyStudio).
pub struct ExtraDef { pub id: &'static str, pub app: &'static str, pub label: &'static str, pub dest: &'static str }

/// None right now (the int8 photo model was rejected for accuracy; Cosmos Index fetches its own models).
pub const EXTRAS: &[ExtraDef] = &[];
