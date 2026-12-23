//! Cosmos Suite shared process table (data + lookup only, no Windows calls).
//!
//! `processes.json` holds plain-words descriptions and an Essential / Optional / Bloat group for
//! common Windows, Qualcomm (Snapdragon) and Samsung processes, and the list of services that must
//! never be stopped. It started as the `processes` + `never_services` part of Cosmos Settings'
//! diet.json; Cosmos Settings ("Process diet") and Cosmos Tasks both use it from here so the two
//! apps always describe and protect the same processes. Edit the JSON and rebuild both apps.
//!
//! Rules that are not in the table itself:
//! - Unknown processes with "samsung" in the name count as Essential (Fn keys, OSD and the
//!   platform services live in many small Samsung exes).
//! - Callers should also treat processes Windows marks as critical (IsProcessCritical / pid ≤ 4)
//!   as Essential; that needs a live handle, so it isn't done here.

use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum Group { Essential, Optional, Bloat }

impl Group {
    pub fn name(self) -> &'static str {
        match self { Group::Essential => "Essential", Group::Optional => "Optional", Group::Bloat => "Bloat" }
    }
}

#[derive(Deserialize)]
struct Entry { exe: String, group: String, what: String }

#[derive(Deserialize)]
struct Raw { processes: Vec<Entry>, essential_services: Vec<String> }

/// One known process.
pub struct Info {
    /// Exe name as Windows reports it (e.g. "svchost.exe"; a few kernel pseudo-processes have no .exe).
    pub exe: String,
    pub group: Group,
    /// What it is, in plain words.
    pub what: String,
}

pub struct Table {
    pub processes: Vec<Info>,
    /// Service names (short names, e.g. "RpcSs") that must never be stopped or disabled.
    pub essential_services: Vec<String>,
}

/// The table, parsed once on first use (~200 entries, about 30 µs).
pub fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let raw: Raw = serde_json::from_str(include_str!("../processes.json")).expect("processes.json");
        let processes = raw.processes.into_iter().map(|e| Info {
            group: match e.group.as_str() { "essential" => Group::Essential, "bloat" => Group::Bloat, _ => Group::Optional },
            exe: e.exe,
            what: e.what,
        }).collect();
        Table { processes, essential_services: raw.essential_services }
    })
}

/// Table entry for an exe name (case-insensitive).
pub fn lookup(exe: &str) -> Option<&'static Info> {
    table().processes.iter().find(|p| p.exe.eq_ignore_ascii_case(exe))
}

/// Group and description for an exe name. Unknown Samsung components count as Essential;
/// any other unknown process is Optional with an empty description.
pub fn describe(exe: &str) -> (Group, &'static str) {
    match lookup(exe) {
        Some(p) => (p.group, p.what.as_str()),
        None if exe.to_ascii_lowercase().contains("samsung") => (Group::Essential, "Samsung component (kept: Fn keys and platform)"),
        None => (Group::Optional, ""),
    }
}

/// Must this service never be stopped? (the table's list, plus every Samsung service)
pub fn essential_service(name: &str) -> bool {
    name.to_ascii_lowercase().contains("samsung") || table().essential_services.iter().any(|s| s.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lookups() {
        assert_eq!(describe("SVCHOST.EXE").0, Group::Essential);
        assert_eq!(describe("SamsungSomethingNew.exe").0, Group::Essential);
        assert_eq!(describe("nothing-known.exe"), (Group::Optional, ""));
        assert!(essential_service("rpcss"));
        assert!(table().processes.len() > 150);
    }
}
