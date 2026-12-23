//! Lock-out protection for Cosmos Tasks' Task Manager replacement (contract: Cosmos Tasks'
//! HOW TO USE.md). If the IFEO Debugger for taskmgr.exe points at GalaxyTasks.exe and that exe is
//! gone, or Cosmos Tasks failed to start 3 times, Ctrl+Shift+Esc must open Windows Task Manager again.

use std::path::PathBuf;

use crate::reg::{self, Hive, Val};

pub const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
const BACKUP: &str = "GalaxyTasksPreviousDebugger";

fn ours(v: &str) -> bool { v.to_ascii_lowercase().contains("galaxytasks.exe") }

/// The exe path in the Debugger value (quoted or first token).
fn exe_of(v: &str) -> PathBuf {
    let v = v.trim();
    let p = match v.strip_prefix('"') { Some(r) => r.split('"').next().unwrap_or(""), None => v.split_whitespace().next().unwrap_or("") };
    PathBuf::from(p)
}

fn fails() -> u64 {
    let p = super::shell::suite_dir().join("Tasks").join("started.json");
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("fails").and_then(|f| f.as_u64())).unwrap_or(0)
}

pub enum Fix {
    /// Cosmos Tasks exists: let it switch itself off.
    RunTasks(PathBuf),
    /// Cosmos Tasks is gone: remove the value with our elevated helper.
    Elevated(String),
}

/// What needs fixing right now, if anything (cheap: one registry read, one small file).
pub fn check() -> Option<Fix> {
    let dbg = reg::string(Hive::Hklm, KEY, "Debugger")?;
    if !ours(&dbg) { return None; }
    let exe = exe_of(&dbg);
    let exists = exe.exists();
    if exists && fails() < 3 { return None; }
    Some(if exists { Fix::RunTasks(exe) } else { Fix::Elevated(dbg) })
}

/// Elevated helper: remove our Debugger value (or put back the one it replaced). Only acts when
/// the value still points at GalaxyTasks.exe.
pub fn restore() -> Result<(), String> {
    let Some(dbg) = reg::string(Hive::Hklm, KEY, "Debugger") else { return Ok(()) };
    if !ours(&dbg) { return Ok(()); }
    match reg::string(Hive::Hklm, KEY, BACKUP) {
        Some(prev) => { reg::set(Hive::Hklm, KEY, "Debugger", &Val::Sz(prev))?; reg::set(Hive::Hklm, KEY, BACKUP, &Val::None) }
        None => reg::set(Hive::Hklm, KEY, "Debugger", &Val::None),
    }
}
