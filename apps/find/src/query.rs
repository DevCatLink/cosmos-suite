//! Which names match a question, and which of them come first.

use std::collections::HashMap;

use crate::index::{Index, ROOT, WIDE};

/// The same rules as the search in Cosmos Files: every word must be in the name; a text with * or ?
/// is a pattern for the whole name.
pub struct Matcher { words: Vec<String>, wild: bool, ascii: bool }

/// How well a name fits, best first.
const EXACT: u8 = 0;
const START: u8 = 1;
const WORD: u8 = 2;
const INSIDE: u8 = 3;

impl Matcher {
    pub fn new(text: &str) -> Matcher {
        let text = text.trim().to_lowercase();
        let wild = text.contains(['*', '?']);
        let ascii = text.is_ascii();
        let words = if wild { vec![text] } else { text.split_whitespace().map(str::to_string).collect() };
        Matcher { words, wild, ascii }
    }
    pub fn is_empty(&self) -> bool { self.words.is_empty() }

    /// `buf` is reused between calls. The name is as stored: any case, UTF-8.
    fn rank(&self, name: &[u8], wide: bool, buf: &mut Vec<u8>) -> Option<u8> {
        // most names fail here: the first word isn't in them
        if !wide {
            if !self.ascii { return None; }
            if !self.wild && find(name, self.words[0].as_bytes()).is_none() { return None; }
        }
        buf.clear();
        if wide { buf.extend_from_slice(std::str::from_utf8(name).ok()?.to_lowercase().as_bytes()); }
        else { buf.extend(name.iter().map(u8::to_ascii_lowercase)); }
        if self.wild { return wildcard(self.words[0].as_bytes(), buf).then_some(INSIDE); }
        let mut worst = EXACT;
        for (i, w) in self.words.iter().enumerate() {
            let w = w.as_bytes();
            let at = find(buf, w)?;
            let r = if at == 0 {
                let stem = buf.iter().rposition(|&b| b == b'.').filter(|&d| d > 0).unwrap_or(buf.len());
                if self.words.len() == 1 && (w.len() == buf.len() || w.len() == stem) { EXACT } else if i == 0 { START } else { WORD }
            } else if starts_word(buf, w) { WORD } else { INSIDE };
            worst = worst.max(r);
        }
        Some(worst)
    }
}

/// Position of a lower-case text in `hay`, whose ASCII letters may have any case.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let last = hay.len().checked_sub(needle.len())?;
    let upper = first.to_ascii_uppercase();
    (0..=last).find(|&i| (hay[i] == first || hay[i] == upper) && hay[i + 1..i + needle.len()].iter().zip(rest).all(|(a, b)| a.to_ascii_lowercase() == *b))
}

/// The text begins somewhere after a character that is no letter or digit.
fn starts_word(hay: &[u8], w: &[u8]) -> bool {
    let mut from = 0;
    while let Some(at) = hay.get(from..).and_then(|h| find(h, w)).map(|p| p + from) {
        if at == 0 || (hay[at - 1].is_ascii() && !hay[at - 1].is_ascii_alphanumeric()) { return true; }
        from = at + 1;
    }
    false
}

fn char_len(b: u8) -> usize { match b { 0xF0.. => 4, 0xE0.. => 3, 0xC0.. => 2, _ => 1 } }

/// `*` = anything, `?` = one character.
fn wildcard(p: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si, mut back) = (0, 0, None);
    while si < s.len() {
        match p.get(pi) {
            Some(b'*') => { pi += 1; back = Some((pi, si)); }
            Some(b'?') => { pi += 1; si += char_len(s[si]); }
            Some(c) if *c == s[si] => { pi += 1; si += 1; }
            _ => match back {
                Some((bp, bs)) => { let next = bs + char_len(s[bs]); back = Some((bp, next)); pi = bp; si = next; }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|&c| c == b'*')
}

/// Folders that hold thousands of files nobody looks for by name. Cosmos Files leaves them out too.
fn left_out(name: &str) -> bool {
    const NAMES: [&str; 10] = ["$recycle.bin", "system volume information", "winsxs", "$windows.~bt", "$windows.~ws", "$sysreset", "config.msi", "node_modules", ".git", "__pycache__"];
    NAMES.iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// Folders right below the root whose files belong to Windows and programs: they come later.
fn of_programs(name: &str) -> bool {
    ["windows", "windows.old", "program files", "program files (x86)", "programdata"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

#[derive(Clone, Copy)]
struct Folder { shown: bool, programs: bool, depth: u8 }

/// Everything that matches, best first. `root`: only below this folder. `hidden`: also hidden files and
/// what is in hidden folders.
pub fn search(x: &Index, m: &Matcher, root: u32, hidden: bool) -> Vec<u32> {
    if m.is_empty() { return Vec::new(); }
    let n = x.at.len();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 6);
    let step = n.div_ceil(threads).max(1 << 14);
    let scan = |from: usize| {
        let mut buf = Vec::new();
        let mut out = Vec::new();
        for i in from..(from + step).min(n) {
            let Some((flags, name)) = x.raw(i) else { continue };
            if !hidden && flags & crate::index::HIDDEN != 0 { continue; }
            if let Some(r) = m.rank(name, flags & WIDE != 0, &mut buf) { out.push((i as u32, r, name.len() as u16)); }
        }
        // further names of files, all in the first part: there are few of them
        for k in 0..if from == 0 { x.links.at.len() } else { 0 } {
            let Some((id, flags, name)) = x.raw_link(k) else { continue };
            if !hidden && flags & crate::index::HIDDEN != 0 { continue; }
            if let Some(r) = m.rank(name, flags & WIDE != 0, &mut buf) { out.push((id, r, name.len() as u16)); }
        }
        out
    };
    let parts: Vec<Vec<(u32, u8, u16)>> = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..n).step_by(step).skip(1).map(|from| { let scan = &scan; s.spawn(move || scan(from)) }).collect();
        let mut v = vec![scan(0)];
        v.extend(jobs.into_iter().map(|j| j.join().expect("search thread")));
        v
    });
    let mut known: HashMap<u32, Folder> = HashMap::new();
    known.insert(root, Folder { shown: true, programs: false, depth: 0 });
    let mut found: Vec<(u64, u32)> = Vec::new();
    let mut way = Vec::new();
    for (rec, r, len) in parts.into_iter().flatten() {
        let f = folder(x, x.folder_of(rec), hidden, &mut known, &mut way);
        if !f.shown { continue; }
        let class = r as u64 + if f.programs { 2 } else { 0 };
        found.push((class << 32 | (f.depth as u64) << 16 | len as u64, rec));
    }
    found.sort_unstable();
    found.into_iter().map(|f| f.1).collect()
}

/// What is known about a folder and all above it, up to the folder searched.
fn folder(x: &Index, rec: u32, hidden: bool, known: &mut HashMap<u32, Folder>, way: &mut Vec<u32>) -> Folder {
    const NO: Folder = Folder { shown: false, programs: false, depth: 0 };
    way.clear();
    let mut at = rec;
    let mut f = loop {
        if let Some(f) = known.get(&at) { break *f; }
        // the drive's root, but the search was for a folder that isn't above
        if at == ROOT || way.len() > 512 { break NO; }
        way.push(at);
        match x.get(at) { Some(e) => at = e.parent, None => break NO }
    };
    for &d in way.iter().rev() {
        if f.shown {
            let ok = x.get(d).is_some_and(|e| (hidden || !e.is_hidden()) && !left_out(e.name));
            let programs = f.programs || x.parent[d as usize] == ROOT && x.get(d).is_some_and(|e| of_programs(e.name));
            f = Folder { shown: ok, programs, depth: f.depth.saturating_add(1) };
        }
        known.insert(d, f);
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{DIR, HIDDEN};

    fn fits(q: &str, name: &str) -> bool { Matcher::new(q).rank(name.as_bytes(), !name.is_ascii(), &mut Vec::new()).is_some() }

    /// The cases of Cosmos Files' own search, so both answer alike.
    #[test]
    fn same_rules_as_files() {
        assert!(fits("*.jpg", "Holiday.JPG") && !fits("*.jpg", "holiday.jpeg"));
        assert!(fits("hol day", "Holiday 2024.png") && !fits("hol night", "holiday"));
        assert!(fits("img_?1", "IMG_01"));
        assert!(fits("m?nchen*", "München 2024.jpg"));
        assert!(fits("*?n.jpg", "schön.jpg") && !fits("sch??n.jpg", "schön.jpg"));
        assert!(fits("*.jpg*", "a.jpg.jpg") && !fits("?", ""));
        assert!(fits("GRÖSSE", "Meine Größe Grösse") && !fits("ö", "o"));
        assert!(Matcher::new("  ").is_empty());
    }

    fn sample() -> Index {
        let mut x = Index::new(0);
        for (r, p, n, f) in [
            (20, ROOT, "Users", DIR), (21, 20, "Mia", DIR), (22, 21, "Documents", DIR), (23, 21, "AppData", DIR | HIDDEN),
            (24, ROOT, "Windows", DIR), (25, 22, "node_modules", DIR),
            (30, 22, "report.pdf", 0), (31, 22, "Report 2024.pdf", 0), (32, 22, "my report.txt", 0), (33, 22, "xreportx", 0),
            (34, 24, "report.exe", 0), (35, 23, "report.log", 0), (36, 25, "report.js", 0), (37, 22, "report hidden", HIDDEN),
            (38, 99, "report lost", 0),
        ] { x.put(r, p, n, f); }
        x
    }

    #[test]
    fn best_first() {
        let x = sample();
        // exact, start, then a word inside and Windows' own exact one, then the middle of a word
        assert_eq!(search(&x, &Matcher::new("report"), ROOT, false), [30, 31, 34, 32, 33]);
    }

    #[test]
    fn second_name() {
        let mut x = sample();
        x.set_names(34, &[(24, "report.exe".into()), (22, "zz report.exe".into())]);
        let hits = search(&x, &Matcher::new("report.exe"), ROOT, false);
        assert_eq!(hits.iter().map(|&h| x.path(h).unwrap()).collect::<Vec<_>>(), ["Windows\\report.exe", "Users\\Mia\\Documents\\zz report.exe"]);
    }

    #[test]
    fn folder_and_hidden() {
        let x = sample();
        let q = Matcher::new("report");
        assert_eq!(search(&x, &q, 24, false), [34]);
        let mut all = search(&x, &q, ROOT, true);
        all.sort();
        assert_eq!(all, [30, 31, 32, 33, 34, 35, 37]);
        // a search that starts inside a hidden or left out folder does look there
        assert_eq!((search(&x, &q, 23, false), search(&x, &q, 25, false)), (vec![35], vec![36]));
        assert!(search(&x, &Matcher::new(""), ROOT, true).is_empty());
    }

    /// A drive of a million files: `cargo test --release -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn speed() {
        let words = ["report", "Holiday", "IMG_2024", "kernel", "Größe", "index", "photo", "setup", "main", "cache"];
        let t = std::time::Instant::now();
        let mut x = Index::new(1_000_000);
        for i in 0..1_000_000u32 {
            let parent = if i < 100 { ROOT } else { 20 + (i / 12) };
            let dir = i < 90_000;
            x.put(20 + i, parent, &format!("{} {i:x}{}", words[(i % 10) as usize], if dir { "" } else { ".dat" }), if dir { DIR } else { 0 });
        }
        println!("built in {:?}, {} files, {} MB", t.elapsed(), x.len(), x.memory() >> 20);
        for q in ["a", "report", "holiday 7f", "größe", "*.dat", "zzz", "kernel 3"] {
            let t = std::time::Instant::now();
            let n = search(&x, &Matcher::new(q), ROOT, false).len();
            println!("{q:12} {n:8} hits {:?}", t.elapsed());
        }
        let t = std::time::Instant::now();
        println!("find_dir {:?} {:?}", x.find_dir("holiday 1\\zzz"), t.elapsed());
    }
}
