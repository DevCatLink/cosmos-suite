//! One row per Cosmos Studio app: what's installed, what the server offers, what's downloaded or
//! side-loaded, and the resulting status. Read from the files the updater keeps (cheap), so the
//! window recomputes it after every job and when it regains focus.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use galaxy_update::lifecycle::{self, LastApply};
use galaxy_update::manifest::{Manifest, PLATFORM_WINDOWS, Release};
use galaxy_update::paths::{self, Paths};
use galaxy_update::sideload::{self, SideLoad};
use galaxy_update::stage;
use galaxy_update::status::{self, StatusApp, StatusFile};
use galaxy_update::suite::{self, RowInput, Status};

// the command-line-only build (no "gui" feature) only needs the status, not what the window shows
#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
#[derive(Clone, Debug)]
pub struct Row {
    pub app: &'static str,
    /// Index into suite::APPS (and the icon strip).
    pub index: usize,
    pub name: String,
    pub installed: Option<String>,
    pub exe: PathBuf,
    pub exe_exists: bool,
    /// The app has the updater built in: it has reported "started fine" at least once (last_good.json,
    /// written only by the app itself). Then a download installs by itself when it closes, and a
    /// restart after installing is watched (automatic rollback if the new version doesn't start).
    pub integrated: bool,
    pub running: bool,
    pub release: Option<Release>,
    pub staged: Option<Release>,
    pub sideload: Option<SideLoad>,
    /// The side-loaded file is exactly a signed release's exe: its version.
    pub sideload_version: Option<String>,
    /// "Go back to previous version" is possible.
    pub previous: Option<LastApply>,
    pub status: Status,
}

#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
impl Row {
    /// Release notes for "What's new" (the version it would go to).
    pub fn notes(&self) -> &str {
        let pick = match &self.status {
            Status::Downloaded { version } => self.staged.as_ref().filter(|r| &r.version == version).or(self.release.as_ref()),
            Status::ReadyToInstall => self.release.as_ref().filter(|r| Some(&r.version) == self.sideload_version.as_ref()),
            _ => self.release.as_ref(),
        };
        pick.map(|r| r.notes.as_str()).unwrap_or("")
    }
    pub fn dir(&self) -> PathBuf { self.exe.parent().map(Path::to_path_buf).unwrap_or_default() }
}

/// Side-loaded builds that were found to match a signed release: (app → (size, modified, version)).
pub type Verified = HashMap<String, (u64, u64, Option<String>)>;

pub struct Inputs<'a> {
    pub manifest: Option<&'a Manifest>,
    pub checked: bool,
    pub signature_failed: bool,
    pub verified: &'a Verified,
    /// Lower-case exe paths of running Cosmos apps (None = don't know / don't care).
    pub running: Option<&'a HashSet<String>>,
}

/// `…\Galaxy Studio\` (where this exe's folder is).
pub fn root() -> PathBuf {
    suite::install_root(&std::env::current_exe().unwrap_or_default()).unwrap_or_default()
}

pub fn compute(p: &Paths, root: &Path, i: &Inputs) -> Vec<Row> {
    let mut rows: Vec<Row> = suite::APPS.iter().enumerate().filter_map(|(index, a)| {
        let app = a.id;
        sideload::settle(p, app);
        let inst = lifecycle::installed(p, app);
        let mut exe = suite::exe_path(p, root, app);
        if app == suite::SELF { exe = std::env::current_exe().unwrap_or(exe); }
        let exe_exists = exe.is_file();
        if a.optional && !exe_exists { return None; }
        let release = i.manifest.and_then(|m| m.find(app, PLATFORM_WINDOWS)).cloned();
        let staged = stage::staged_in(p, app);
        let sl = sideload::detect(app, &exe, std::time::SystemTime::now());
        let sideload_version = sl.as_ref().and_then(|s| i.verified.get(app).filter(|v| v.0 == s.size && v.1 == s.modified)).and_then(|v| v.2.clone());
        let mut installed = inst.as_ref().map(|x| x.version.clone()).filter(|v| !v.is_empty());
        if app == suite::SELF {
            // Cosmos Update replaces itself while running: the new version is recorded as "good"
            // right away, installed.json only at its next start
            let good = lifecycle::last_good(p, app).map(|g| g.version);
            let cur = installed.take().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            installed = Some(match good { Some(g) if galaxy_update::version::newer(&g, &cur) => g, _ => cur });
        }
        let skipped = stage::skipped(p, app);
        let status = suite::status(&RowInput {
            installed: installed.as_deref(), exe_exists, release: release.as_ref(), staged: staged.as_ref(), skipped: &skipped,
            sideload: sl.is_some(), checked: i.checked, signature_failed: i.signature_failed,
        });
        let running = exe_exists && app != suite::SELF && i.running.is_some_and(|r| r.contains(&exe.to_string_lossy().to_lowercase()));
        let previous = if app == suite::SELF { None } else { lifecycle::previous_kept(p, app) };
        Some(Row {
            app, index, name: suite::display_name(app), installed, integrated: lifecycle::last_good(p, app).is_some(), exe, exe_exists, running,
            release, staged, sideload: sl, sideload_version, previous, status,
        })
    }).collect();
    rows.sort_by_key(|r| (suite::order(&r.status), r.index));
    rows
}

/// Correct installed.json from the exes themselves (builds swapped in by hand leave it stale until
/// the app's next start). Reads each exe once per change; call off the UI thread.
pub fn reconcile_versions(p: &Paths, root: &Path, m: Option<&Manifest>) {
    for a in suite::APPS.iter().filter(|a| a.id != suite::SELF) {
        let exe = suite::exe_path(p, root, a.id);
        if !exe.is_file() { continue; }
        let staged = stage::staged_in(p, a.id);
        let rels: Vec<&Release> = m.and_then(|m| m.find(a.id, PLATFORM_WINDOWS)).into_iter().chain(staged.as_ref()).collect();
        galaxy_update::exe_version::reconcile(p, a.id, &exe, &rels);
    }
}

// ---------------------------------------------------------------- last verified list (display only)

fn cache_path(p: &Paths) -> PathBuf { status::dir(p).join("last_manifest.json") }

/// Remember the last verified update list, so the window shows what's available at once and
/// status.json can be rebuilt offline. Used for display only: downloads always use a freshly
/// verified list.
pub fn cache_manifest(p: &Paths, m: &Manifest) { let _ = paths::write_json(&cache_path(p), m); }
pub fn cached_manifest(p: &Paths) -> Option<Manifest> { paths::read_json(&cache_path(p)) }

// ---------------------------------------------------------------- status.json

pub fn galaxy_status(rows: &[Row]) -> Vec<StatusApp> {
    rows.iter().filter(|r| r.status.actionable()).map(|r| StatusApp {
        kind: "galaxy".into(), id: r.app.into(), name: r.name.clone(),
        installed: r.installed.clone().unwrap_or_default(),
        available: r.status.target().map(str::to_string).or_else(|| r.sideload_version.clone()).unwrap_or_default(),
        state: match r.status { Status::Downloaded { .. } => "downloaded", Status::ReadyToInstall => "ready_to_install", _ => "available" }.into(),
    }).collect()
}

/// Write status.json from the Cosmos rows; `other` None keeps the last winget result.
pub fn write_status(p: &Paths, rows: &[Row], other: Option<Vec<StatusApp>>, other_at: Option<u64>, error: Option<String>) -> StatusFile {
    let prev = status::read(p);
    let checked_at = galaxy_update::State::load_from(p).last_check;
    let mut s = StatusFile::new(galaxy_status(rows), other, checked_at, other_at, prev.as_ref());
    s.error = error.unwrap_or_default();
    let _ = status::write(p, &s);
    s
}

/// After `--check-all`: rebuild status.json from local files and the last verified list.
pub fn refresh_status_file(p: &Paths, error: Option<String>) {
    let m = cached_manifest(p);
    reconcile_versions(p, &root(), m.as_ref());
    let rows = compute(p, &root(), &Inputs { manifest: m.as_ref(), checked: m.is_some() && error.is_none(), signature_failed: false, verified: &Verified::new(), running: None });
    write_status(p, &rows, None, None, error);
}
