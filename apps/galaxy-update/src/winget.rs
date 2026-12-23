//! "Other apps": apps outside Cosmos Studio that have updates, from Windows' own package manager
//! (`winget upgrade --include-unknown`). This module only parses and builds command lines (pure,
//! unit-tested); the window runs winget, and only when the user presses a button.
//!
//! winget has no machine-readable output for `upgrade`, so its table is parsed by the column
//! positions of its header line (whatever the display language, e.g. German "Verfügbar"/"Quelle"),
//! after removing the progress spinner (`\r` redraws) and terminal colour codes.

/// One row of `winget upgrade`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Package {
    pub name: String,
    pub id: String,
    pub version: String,
    pub available: String,
    /// "winget", "msstore" or "" (no source column).
    pub source: String,
    /// Listed under "require explicit targeting" (pinned): never part of "Update all".
    pub explicit: bool,
}

impl Package {
    /// winget shortened the id ("Microsoft.VCRedist.2015+.x6…"): it can't be targeted with `--id`.
    pub fn truncated(&self) -> bool { self.id.ends_with('…') || self.name.is_empty() }
    pub fn from_store(&self) -> bool { self.source.eq_ignore_ascii_case("msstore") }
    /// The installed version couldn't be determined ("Unknown", "Unbekannt", …).
    pub fn unknown_version(&self) -> bool { !self.version.chars().any(|c| c.is_ascii_digit()) }
    /// Samsung's own apps and services: shown, but only updated one by one when pressed.
    pub fn protected(&self) -> bool { protected(&self.name) }
    /// Can be updated with a press of its own Update button.
    pub fn updatable(&self) -> bool { !self.from_store() && !self.truncated() && valid_id(&self.id) }
    /// Included in "Update all".
    pub fn in_update_all(&self) -> bool { self.updatable() && !self.protected() && !self.explicit }
}

/// Names (substrings, any case) that "Update all" never touches.
pub const PROTECTED: &[&str] = &[
    "Samsung Settings", "Samsung Settings Runtime", "Samsung Internet", "Samsung Notes", "Galaxy Buds",
    "Samsung Account", "Samsung Cloud", "Samsung Pass", "Knox", "Color Engine",
];

pub fn protected(name: &str) -> bool {
    let n = name.to_lowercase();
    PROTECTED.iter().any(|p| n.contains(&p.to_lowercase()))
}

/// Cosmos Studio's own apps are updated in the Cosmos Studio section, never through winget.
pub fn is_galaxy_studio(p: &Package) -> bool {
    let id = p.id.to_lowercase();
    if id.starts_with("galaxystudio") || ["Cosmos Suite", "Galaxy Suite", "Galaxy Studio"].iter().any(|n| p.name.eq_ignore_ascii_case(n)) { return true; } // COSMOS-KEEP
    crate::suite::APPS.iter().any(|a| p.name.eq_ignore_ascii_case(&crate::suite::display_name(a.id)))
}

/// Plain package ids only (`Microsoft.Edge`, `9NBLGGH4NNS1`): nothing that could look like an option.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.starts_with('-')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
}

pub fn valid_source(s: &str) -> bool { !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') }

/// Arguments for the list. No `--accept-source-agreements` here: listing never agrees to anything
/// on the owner's behalf (if winget needs that, the window says how to do it once).
pub fn list_args(interactivity_flag: bool) -> Vec<String> {
    let mut v: Vec<String> = ["upgrade", "--include-unknown"].map(String::from).to_vec();
    if interactivity_flag { v.push("--disable-interactivity".into()); }
    v
}

/// Arguments for updating one package; only run after the user pressed its Update button (or
/// "Update all" with this package in the list shown to him). Never `--force`.
pub fn upgrade_args(p: &Package, interactivity_flag: bool) -> Option<Vec<String>> {
    if !p.updatable() { return None; }
    let mut v: Vec<String> = ["upgrade", "--id", &p.id, "--exact", "--silent", "--accept-package-agreements", "--accept-source-agreements"]
        .map(String::from).to_vec();
    if valid_source(&p.source) { v.push("--source".into()); v.push(p.source.clone()); }
    if p.unknown_version() { v.push("--include-unknown".into()); }
    if interactivity_flag { v.push("--disable-interactivity".into()); }
    Some(v)
}

/// This winget is too old for `--disable-interactivity` (it says the argument isn't recognised).
pub fn rejects_interactivity_flag(out: &str) -> bool { out.contains("--disable-interactivity") || out.contains("disable-interactivity") }

/// winget couldn't list because a source's terms haven't been accepted yet.
pub fn needs_agreement(out: &str) -> bool {
    let o = out.to_lowercase();
    o.contains("agreement") || o.contains("vereinbarung") || o.contains("zustimm")
}

/// A few of winget's exit codes in plain words (it returns HRESULTs; the raw code is always shown too).
pub fn explain_exit(code: i32) -> Option<&'static str> {
    match code as u32 {
        0 => Some("Done."),
        0x8A15_002B => Some("No newer version applies to this PC."),
        0x8A15_0014 => Some("winget couldn't find this package any more."),
        0x8A15_0011 => Some("The downloaded installer didn't match its checksum, so winget didn't run it."),
        0x8A15_0019 => Some("This needs administrator rights."),
        _ => None,
    }
}

/// `0x8A15002B` style for HRESULTs, plain numbers otherwise.
pub fn format_exit(code: i32) -> String { if code < 0 { format!("0x{:08X}", code as u32) } else { code.to_string() } }

/// Remove spinner redraws (`\r`), backspaces and terminal escape sequences.
pub fn clean(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = String::with_capacity(text.len());
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        let last = line.rsplit('\r').next().unwrap_or("");
        out.push_str(&strip_escapes(last));
        out.push('\n');
    }
    out
}

fn strip_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.peek() {
                Some('[') => { it.next(); for d in it.by_ref() { if ('\u{40}'..='\u{7e}').contains(&d) { break; } } }
                Some(']') => {
                    it.next();
                    while let Some(d) = it.next() {
                        if d == '\u{7}' { break; }
                        if d == '\u{1b}' { it.next(); break; }
                    }
                }
                _ => { it.next(); }
            },
            '\u{8}' => { out.pop(); }
            c if c.is_control() && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// winget ids are `Publisher.Name` (maybe shortened with "…"); Store ids are 12 capitals/digits.
fn looks_like_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(' ')
        && (id.contains('.') || (id.len() == 12 && id.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())))
}

fn is_separator(l: &str) -> bool { let t = l.trim(); t.len() >= 10 && t.chars().all(|c| c == '-') }

/// Start column (in characters) of every word in the header line.
fn column_starts(header: &[char]) -> Vec<usize> {
    (0..header.len()).filter(|&i| !header[i].is_whitespace() && (i == 0 || header[i - 1].is_whitespace())).collect()
}

fn field(chars: &[char], from: usize, to: Option<usize>) -> String {
    if from >= chars.len() { return String::new(); }
    let end = to.unwrap_or(chars.len()).min(chars.len());
    chars[from..end].iter().collect::<String>().trim().to_string()
}

/// One table line → package, by the header's columns; falls back to splitting on whitespace from
/// the right when a long name pushed the columns out of line.
fn parse_row(line: &str, starts: &[usize], explicit: bool) -> Option<Package> {
    let chars: Vec<char> = line.chars().collect();
    let cols = starts.len();
    if !(4..=5).contains(&cols) { return None; }
    let f = |k: usize| field(&chars, starts[k], starts.get(k + 1).copied());
    let mut p = Package { name: f(0), id: f(1), version: f(2), available: f(3), source: if cols == 5 { f(4) } else { String::new() }, explicit };
    let ok = |p: &Package| looks_like_id(&p.id) && p.available.chars().any(|c| c.is_ascii_digit()) && !p.available.contains(' ')
        && (cols == 4 || (!p.source.is_empty() && !p.source.contains(' ')));
    if !ok(&p) {
        let mut t: Vec<&str> = line.split_whitespace().collect();
        let source = if cols == 5 { t.pop()?.to_string() } else { String::new() };
        let available = t.pop()?.to_string();
        let mut version = t.pop()?.to_string();
        if t.last().is_some_and(|x| *x == "<" || *x == ">") { version = format!("{} {version}", t.pop()?); }
        let id = t.pop()?.to_string();
        if t.is_empty() { return None; }
        p = Package { name: t.join(" "), id, version, available, source, explicit };
        if !ok(&p) { return None; }
    }
    if p.name.is_empty() { return None; }
    Some(p)
}

/// Every package in `winget upgrade`'s output (cleaned with `clean`). The first table is the normal
/// list; rows of any later table (pinned / "require explicit targeting") get `explicit`.
pub fn parse_upgrade(out: &str) -> Vec<Package> {
    let lines: Vec<&str> = out.lines().collect();
    let mut v = vec![];
    let mut tables = 0;
    let mut i = 0;
    while i < lines.len() {
        if !is_separator(lines[i]) || i == 0 { i += 1; continue; }
        let header: Vec<char> = lines[i - 1].chars().collect();
        let starts = column_starts(&header);
        let explicit = tables > 0;
        tables += 1;
        i += 1;
        while i < lines.len() && !lines[i].trim().is_empty() && !is_separator(lines[i]) {
            if let Some(p) = parse_row(lines[i], &starts, explicit) { v.push(p); }
            i += 1;
        }
    }
    v.retain(|p| !is_galaxy_studio(p));
    // the same id in both tables: keep the first (normal) one
    let mut seen = std::collections::HashSet::new();
    v.retain(|p| seen.insert(p.id.to_lowercase()));
    v
}

/// The output has a winget table at all (an empty list is a table with no rows, or the
/// "No installed package found…" sentence, which has none).
pub fn has_table(out: &str) -> bool { out.lines().any(is_separator) }
