//! Changing the system: a `Plan` is one user-visible change (one undo entry): what to record
//! (previous values) and the operations that apply it. Plans run as one batch on a worker thread:
//! all admin operations of the batch go through a single UAC prompt first (restore point first of
//! all), then the per-user operations run.

use crate::reg::{self, Hive, Val};
use crate::sys;
use crate::elevate::{self, Refused};
use crate::undo::{Change, Entry};

#[derive(Clone, Debug)]
pub enum Op {
    /// Per-user registry value (HKCU).
    Reg { key: String, name: String, val: Val },
    /// An `--apply` pair for the elevated helper.
    Admin { action: String, value: String },
    Visual { id: String, value: u32 },
    Mode(windows::core::GUID),
    Radio { kind: String, on: bool },
    Suite { key: String, value: Option<serde_json::Value> },
    DefaultApp(String),
    AppxRemove(String),
    CleanThumbnails,
    /// Edit keys of another Cosmos app's settings file and tell it (sys/appcfg.rs).
    AppCfg { app: String, edits: Vec<crate::pure::json_merge::Edit> },
    /// Power plan value written as the user; `NEEDS_ADMIN` when Windows wants elevation.
    Power { key: String, src: String, value: u32 },
    Mute { input: bool, on: bool },
    Wallpaper(String),
    WallpaperPos(i32),
    Input { id: String, value: i64 },
    /// The Cosmos mouse pointers: on, or back to what was there before.
    Pointers(bool),
    TimeZone(String),
    Hotspot(bool),
    /// A setting of the connected Galaxy Buds.
    Buds { id: String, value: u8 },
    /// Cosmos Update's background checker: start it, or ask it to stop (its Run value is a Reg op).
    UpdateTray(bool),
    /// Tell an app its settings changed (after registry edits it reads, e.g. start with Windows).
    Notify(u32),
}

/// A per-user write Windows refused with "access denied": retried once through the admin helper.
pub const NEEDS_ADMIN: &str = "needs-admin";

impl Op {
    pub fn admin(&self) -> bool { matches!(self, Op::Admin { .. }) }

    fn run(&self) -> Result<(), String> {
        match self {
            Op::Reg { key, name, val } => { reg::set(Hive::Hkcu, key, name, val)?; sys::visual::broadcast_change(key); Ok(()) }
            Op::Admin { .. } => Ok(()), // done by the elevated helper
            Op::Visual { id, value } => sys::visual::set(id, *value),
            Op::Mode(g) => sys::powercfg::set_mode(*g),
            Op::Radio { kind, on } => sys::network::set_radio_now(kind, *on),
            Op::Suite { key, value } => sys::suite::set_suite_key(key, value.clone()),
            Op::DefaultApp(stem) => sys::suite::register(sys::suite::app(stem).ok_or("unknown app")?),
            Op::AppxRemove(f) => sys::appx::remove(f),
            Op::CleanThumbnails => { let f = sys::storage::find(sys::storage::Junk::Thumbnails); sys::storage::clean(sys::storage::Junk::Thumbnails, &f); Ok(()) }
            Op::AppCfg { app, edits } => sys::appcfg::write(app, edits),
            Op::Power { key, src, value } => sys::powercfg::write_user_key(key, src, *value, None),
            Op::Mute { input, on } => sys::audio::set_mute_now(*input, *on),
            Op::Wallpaper(p) => sys::wallpaper::set_all(p),
            Op::WallpaperPos(p) => sys::wallpaper::set_position(*p),
            Op::Input { id, value } => sys::input::set(id, *value),
            Op::Pointers(on) => sys::pointers::set(*on),
            Op::TimeZone(k) => sys::timezone::set(k),
            Op::Hotspot(on) => sys::wifi::set_hotspot(*on),
            Op::Buds { id, value } => sys::buds::set_now(id, *value),
            Op::UpdateTray(on) => { sys::suite::update_tray(*on); Ok(()) }
            Op::Notify(id) => { sys::appcfg::broadcast(*id); Ok(()) }
        }
    }

    /// An error of this step means that nothing happened (the others may have done a part).
    fn atomic(&self) -> bool {
        matches!(self, Op::Reg { .. } | Op::Visual { .. } | Op::Mode(_) | Op::Suite { .. } | Op::AppCfg { .. } | Op::Power { .. } | Op::Mute { .. }
            | Op::WallpaperPos(_) | Op::Input { .. } | Op::TimeZone(_) | Op::Buds { .. })
    }

    /// The `--apply` pair that does the same write elevated (power values only).
    fn admin_pair(&self) -> Option<(String, String)> {
        match self { Op::Power { key, src, value } => Some((format!("power.{key}.{src}"), value.to_string())), _ => None }
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// Setting key (journal key, Undo button lookup).
    pub key: String,
    pub page: &'static str,
    pub label: String,
    /// Previous values (empty = nothing to undo, e.g. a cache cleanup).
    pub changes: Vec<Change>,
    pub ops: Vec<Op>,
}

impl Plan {
    pub fn admin(&self) -> bool { self.ops.iter().any(Op::admin) }

    /// Simple per-user registry change; the previous value is read now.
    pub fn reg(key: &str, page: &'static str, label: String, values: &[(&str, &str, Val)]) -> Plan {
        let mut p = Plan { key: key.into(), page, label, changes: vec![], ops: vec![] };
        for (k, n, v) in values {
            p.changes.push(Change::Reg { hive: Hive::Hkcu, key: k.to_string(), name: n.to_string(), prev: reg::get(Hive::Hkcu, k, n) });
            p.ops.push(Op::Reg { key: k.to_string(), name: n.to_string(), val: v.clone() });
        }
        p
    }

    /// Edit keys of a Cosmos app's settings file; the previous values are read from the file now.
    /// None when the file can't be read: then Undo wouldn't know what to put back.
    pub fn cfg(key: &str, page: &'static str, label: String, app: &str, edits: &[(&str, Option<serde_json::Value>)]) -> Option<Plan> {
        let cur = sys::appcfg::read_retry(app)?;
        let mut p = Plan { key: key.into(), page, label, changes: vec![], ops: vec![] };
        let mut e = vec![];
        for (k, v) in edits {
            let path = crate::pure::json_merge::path(k);
            p.changes.push(Change::AppCfg { app: app.into(), path: path.clone(), prev: crate::pure::json_merge::get_path(&cur, &path).cloned() });
            e.push((path, v.clone()));
        }
        p.ops.push(Op::AppCfg { app: app.into(), edits: e });
        Some(p)
    }

    /// One power plan value, written as the user (falls back to one UAC prompt).
    pub fn power(page: &'static str, s: &sys::powercfg::Setting, src: sys::powercfg::Source, old: u32, new: u32) -> Plan {
        Plan { key: format!("power:{}:{}", s.key, src.id()), page,
            label: format!("{} ({}): {} → {}", s.title(galaxy_device_info::device().mixed_cores()), src.label().to_lowercase(), sys::powercfg::format(s, old), sys::powercfg::format(s, new)),
            changes: vec![Change::Power { key: s.key.into(), src: src.id().into(), prev: old, scheme: sys::powercfg::active_id() }],
            ops: vec![Op::Power { key: s.key.into(), src: src.id().into(), value: new }] }
    }

    /// Admin change: `action` set to `value`, undone by setting it to `prev`.
    pub fn admin_one(key: &str, page: &'static str, label: String, action: String, value: String, prev: String) -> Plan {
        Plan { key: key.into(), page, label, changes: vec![Change::Admin { action: action.clone(), prev }], ops: vec![Op::Admin { action, value }] }
    }
}

/// What became of one plan: `None` = done.
pub type Outcome = Option<Refused>;

fn com() { unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); } }

/// Several admin pairs of one change: done when all are, untouched only when all are.
fn together(res: &[Result<(), Refused>]) -> Outcome {
    let bad = res.iter().find_map(|r| r.as_ref().err())?;
    Some(Refused { why: bad.why.clone(), untouched: res.iter().all(|r| r.as_ref().is_err_and(|e| e.untouched)) })
}

/// Run a batch (blocking: worker thread). Returns one outcome per plan; `Err` when nothing at all was
/// done because the restore point it asked for wasn't made.
pub fn run_batch(plans: &[Plan], restore_point: bool, owner: isize) -> Result<Vec<Outcome>, String> {
    com();
    let mut pairs = vec![];
    if restore_point { pairs.push(("restorepoint".to_string(), "1".to_string())); }
    // which pairs belong to which plan
    let mut own = vec![];
    for p in plans {
        let first = pairs.len();
        for o in &p.ops { if let Op::Admin { action, value } = o { pairs.push((action.clone(), value.clone())); } }
        own.push(first..pairs.len());
    }
    let admin = if pairs.is_empty() { vec![] } else { elevate::run(&pairs, owner) };
    // no restore point (or no permission for it): leave everything alone
    if let (true, Some(Err(r))) = (restore_point, admin.first()) { if r.untouched { return Err(r.why.clone()); } }
    let mut out: Vec<Outcome> = plans.iter().zip(own).map(|(p, own)| {
        if let Some(r) = together(&admin[own.clone()]) { return Some(r); }
        for (n, o) in p.ops.iter().filter(|o| !o.admin()).enumerate() {
            if let Err(why) = o.run() { return Some(Refused { why, untouched: n == 0 && own.is_empty() && o.atomic() }); }
        }
        None
    }).collect();
    // power values Windows didn't let the user write: one UAC prompt for all of them
    let retry: Vec<usize> = (0..plans.len()).filter(|&i| out[i].as_ref().is_some_and(|r| r.why == NEEDS_ADMIN)).collect();
    if !retry.is_empty() {
        let lists: Vec<Vec<(String, String)>> = retry.iter().map(|&i| plans[i].ops.iter().filter_map(Op::admin_pair).collect()).collect();
        let res = elevate::run(&lists.concat(), owner);
        let mut at = 0;
        for (i, l) in retry.into_iter().zip(&lists) { out[i] = together(&res[at..at + l.len()]); at += l.len(); }
    }
    Ok(out)
}

/// Undo journal entries (blocking: worker thread), newest first. Returns them with what went wrong
/// (`None` = put back). All admin parts go through one UAC prompt.
pub fn run_undo(entries: Vec<Entry>, owner: isize) -> Vec<(Entry, Option<String>)> {
    com();
    let mut err: Vec<Option<String>> = vec![None; entries.len()];
    // (entry, pair) for the helper
    let mut pairs: Vec<(usize, (String, String))> = vec![];
    for (i, e) in entries.iter().enumerate().rev() {
        for c in e.changes.iter().rev() {
            match c {
                // what it changed isn't there any more: nothing to put back
                Change::Admin { action, prev } if elevate::gone(action, prev) => {}
                Change::Admin { action, prev } => pairs.push((i, (action.clone(), prev.clone()))),
                // written as the user where Windows allows it
                Change::Power { key, src, prev, scheme } => {
                    let g = sys::powercfg::parse_guid(scheme);
                    if g.is_some_and(|g| sys::powercfg::scheme_gone(&g)) { continue; }
                    match sys::powercfg::write_user_key(key, src, *prev, g) {
                        Err(x) if x == NEEDS_ADMIN => pairs.push((i, (format!("power.{key}.{src}"), if scheme.is_empty() { prev.to_string() } else { format!("{prev}@{scheme}") }))),
                        r => err[i] = r.err().or(err[i].take()),
                    }
                }
                _ => {}
            }
        }
    }
    if !pairs.is_empty() {
        let list: Vec<(String, String)> = pairs.iter().map(|p| p.1.clone()).collect();
        for ((i, _), r) in pairs.iter().zip(elevate::run(&list, owner)) { if let Err(r) = r { err[*i] = Some(r.why); } }
    }
    for (i, e) in entries.iter().enumerate().rev() {
        if err[i].is_some() { continue; }
        for c in e.changes.iter().rev().filter(|c| !matches!(c, Change::Admin { .. } | Change::Power { .. })) {
            if let Err(x) = crate::undo::revert(c) { err[i] = Some(x); }
        }
    }
    entries.into_iter().zip(err).collect()
}
