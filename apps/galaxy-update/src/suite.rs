//! The Cosmos Studio apps that Cosmos Update looks after, where they live on the laptop, and the
//! plain-language status each one gets in the window. No OS calls: the window, the background
//! checker and the unit tests share this.

use std::path::{Path, PathBuf};

use crate::lifecycle;
use crate::manifest::Release;
use crate::paths::{self, Paths};
use crate::version;

/// App ids in the order the window lists them (id = exe name without "Galaxy", SUITE.md).
/// `optional` apps get a row only when they're installed (Cosmos Relay has no Windows exe of its own yet).
pub struct AppInfo { pub id: &'static str, pub optional: bool }

pub const APPS: &[AppInfo] = &[
    AppInfo { id: "Video", optional: false },
    AppInfo { id: "Gallery", optional: false },
    AppInfo { id: "Photo", optional: false },
    AppInfo { id: "Motion", optional: false },
    AppInfo { id: "Files", optional: false },
    AppInfo { id: "Settings", optional: false },
    AppInfo { id: "Taskbar", optional: false },
    AppInfo { id: "Desktop", optional: false },
    AppInfo { id: "Chat", optional: false },
    AppInfo { id: "Select", optional: false },
    AppInfo { id: "Share", optional: false },
    AppInfo { id: "Mail", optional: false },
    AppInfo { id: "Index", optional: false },
    AppInfo { id: "Record", optional: false },
    AppInfo { id: "Display", optional: false },
    AppInfo { id: "Tasks", optional: false },
    AppInfo { id: "Play", optional: false },
    AppInfo { id: "Update", optional: false },
    AppInfo { id: "Relay", optional: true },
    // newer apps: a row once they're installed
    AppInfo { id: "Messenger", optional: true },
    AppInfo { id: "Lock", optional: true },
    AppInfo { id: "Write", optional: true },
    AppInfo { id: "Music", optional: true },
    AppInfo { id: "Lounge", optional: true },
    AppInfo { id: "Notes", optional: true },
    AppInfo { id: "Trade", optional: true },
];

/// The taskbar replaces the Windows one, so it is closed with `--quit` and given back with
/// `--restore` if anything goes wrong ("GalaxyTaskbar update.bat").
pub const TASKBAR: &str = "Taskbar";
/// Cosmos Update itself: replaced while it runs (Windows lets a running exe be renamed).
pub const SELF: &str = "Update";

/// The name people see. The video editor is called Cosmos Studio and Cosmos Chat became Cosmos AI;
/// their ids, exes and folders stay "Video" and "Chat".
pub fn display_name(app: &str) -> String {
    match app {
        "Video" => "Cosmos Studio".into(),
        "Chat" => "Cosmos AI".into(),
        _ => format!("Cosmos {app}"),
    }
}

/// The names an app was shown with before the suite was called Cosmos, newest first.
pub fn old_names(app: &str) -> Vec<String> {
    let mut v = vec![format!("Galaxy {app}")]; // COSMOS-KEEP
    match app { "Video" => v.insert(0, "Galaxy Studio".into()), "Chat" => v.insert(0, "Galaxy AI".into()), _ => {} } // COSMOS-KEEP
    v
}

/// Programs of an app that keep running when its window is closed, in the app's folder. The first one
/// is started with `--background` and ended with `--quit`; the others are its own child processes.
pub fn helpers(app: &str) -> &'static [&'static str] {
    if app != "Chat" { return &[]; }
    &["GalaxyAI.exe", "GalaxyAIEngine.exe", "GalaxyAIEngineNPU.exe", "GalaxyAIEngineGPU.exe", "GalaxyAIEngineDraw.exe", "GalaxyAIEngineDrawGPU.exe"]
}

/// Programs that only lie in an app's folder until the app needs them: Cosmos Find, which Windows runs
/// from its own copy in Program Files.
pub fn extras(app: &str) -> &'static [&'static str] {
    if app == "Index" { &["GalaxyFind.exe"] } else { &[] }
}

/// Programs of an app that Windows itself starts, in the app's folder. While Cosmos Shell is on,
/// Windows signs in with GalaxyShellGuard.exe and nothing else: without the file the screen stays
/// empty. So it is replaced in one step, never started or ended here, and stays when the app goes
/// back to an older version (any GalaxyTaskbar.exe works with it).
pub fn guards(app: &str) -> &'static [&'static str] {
    if app == "Taskbar" { &["GalaxyShellGuard.exe"] } else { &[] }
}
pub(crate) fn is_guard(app: &str, file: &str) -> bool { guards(app).iter().any(|g| g.eq_ignore_ascii_case(file)) }
pub fn folder_name(app: &str) -> String { format!("Galaxy{app}") }

/// `…\Galaxy Studio\`: the folder that holds GalaxyUpdate's own folder and every other app's.
pub fn install_root(own_exe: &Path) -> Option<PathBuf> { own_exe.parent()?.parent().map(Path::to_path_buf) }

/// The exe is in the app's own folder (`Galaxy<App>`), not in a backup or test folder.
pub fn in_own_folder(app: &str, exe: &Path) -> bool {
    exe.parent().and_then(Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case(folder_name(app)))
}

/// Where the app's exe is: what the app itself recorded at its last start (`installed.json`) if
/// that file still exists, otherwise `<root>\Galaxy<App>\Galaxy<App>.exe`. The latter also wins over a
/// recorded backup or test copy (apps with an updater before 1.3.4 recorded those too).
pub fn exe_path(p: &Paths, root: &Path, app: &str) -> PathBuf {
    let usual = root.join(folder_name(app)).join(paths::exe_name(app));
    match lifecycle::installed(p, app).map(|i| i.exe).filter(|e| e.is_file()) {
        Some(e) if in_own_folder(app, &e) || !usual.is_file() => e,
        _ => usual,
    }
}

/// What a row shows (before any running job: downloading/installing are drawn on top of this).
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Not checked yet (no update list fetched in this session).
    Unknown,
    UpToDate,
    /// What's installed is newer than the server's release (a build swapped in by hand that wasn't
    /// published): never offered as a "downgrade"; the window suggests publishing it.
    NewerThanServer { server: String },
    UpdateAvailable { version: String },
    /// Downloaded and verified, waiting to be installed.
    Downloaded { version: String },
    /// A `Galaxy<App>.new.exe` was copied into the app's folder by hand.
    ReadyToInstall,
    NotInstalled { available: Option<String> },
    /// The update list or a download didn't match its signature/checksum: nothing is installed.
    SignatureFailed,
}

impl Status {
    /// Something the user can install (counts towards "3 updates available").
    pub fn actionable(&self) -> bool {
        matches!(self, Status::UpdateAvailable { .. } | Status::Downloaded { .. } | Status::ReadyToInstall)
    }

    /// The chip text. `restart_installs` = the app has the updater built in, so a downloaded
    /// update installs by itself the next time it closes.
    pub fn label(&self, restart_installs: bool) -> String {
        match self {
            Status::Unknown => "Not checked yet".into(),
            Status::UpToDate => "Up to date".into(),
            Status::NewerThanServer { .. } => "Up to date (newer than published)".into(),
            Status::UpdateAvailable { .. } => "Update available".into(),
            Status::Downloaded { .. } if restart_installs => "Downloaded – installs on restart".into(),
            Status::Downloaded { .. } => "Downloaded".into(),
            Status::ReadyToInstall => "Ready to install".into(),
            Status::NotInstalled { .. } => "Not installed".into(),
            Status::SignatureFailed => "Signature check failed".into(),
        }
    }

    /// The version this row would go to.
    pub fn target(&self) -> Option<&str> {
        match self {
            Status::UpdateAvailable { version } | Status::Downloaded { version } => Some(version),
            Status::NotInstalled { available } => available.as_deref(),
            _ => None,
        }
    }
}

/// Everything `status` looks at, gathered by the caller.
#[derive(Clone, Copy, Debug, Default)]
pub struct RowInput<'a> {
    /// The installed version (`installed.json`); None = unknown (app without the updater built in).
    pub installed: Option<&'a str>,
    pub exe_exists: bool,
    /// This app's entry in the verified update list (any version).
    pub release: Option<&'a Release>,
    /// The newest verified download in `Updates\<App>\`.
    pub staged: Option<&'a Release>,
    /// Versions that were rolled back (never offered again).
    pub skipped: &'a [String],
    pub sideload: bool,
    /// The update list was fetched and verified in this session.
    pub checked: bool,
    pub signature_failed: bool,
}

pub fn status(i: &RowInput) -> Status {
    let cur = i.installed.unwrap_or("");
    let offered = |r: &&Release| version::newer(&r.version, cur) && !i.skipped.contains(&r.version);
    let release = i.release.filter(offered);
    if !i.exe_exists {
        return Status::NotInstalled { available: i.release.map(|r| r.version.clone()) };
    }
    if i.sideload { return Status::ReadyToInstall; }
    let staged = i.staged.filter(offered);
    match (staged, release) {
        // a newer release than the download: fetch that one instead
        (Some(s), Some(r)) if version::newer(&r.version, &s.version) => return Status::UpdateAvailable { version: r.version.clone() },
        (Some(s), _) => return Status::Downloaded { version: s.version.clone() },
        _ => {}
    }
    if i.signature_failed { return Status::SignatureFailed; }
    match release {
        Some(r) => Status::UpdateAvailable { version: r.version.clone() },
        None => match i.release {
            Some(r) if i.installed.is_some_and(|v| version::newer(v, &r.version)) => Status::NewerThanServer { server: r.version.clone() },
            _ if i.checked => Status::UpToDate,
            _ => Status::Unknown,
        },
    }
}

/// Sort key for the list: things to do first, then up to date, then not installed.
pub fn order(s: &Status) -> u8 {
    match s {
        Status::ReadyToInstall | Status::Downloaded { .. } | Status::UpdateAvailable { .. } | Status::SignatureFailed => 0,
        Status::UpToDate | Status::NewerThanServer { .. } | Status::Unknown => 1,
        Status::NotInstalled { .. } => 2,
    }
}
