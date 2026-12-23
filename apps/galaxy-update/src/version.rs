//! Semver-ish version strings ("1.0.0", "1.2", "1.3.0-beta.2", "v2.0"): numbers compare as numbers,
//! missing parts count as 0, a pre-release ("-beta") sorts before its release, "+build" is ignored.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version { nums: Vec<u64>, pre: Vec<String> }

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim();
        let s = s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s);
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') { Some((c, p)) => (c, Some(p)), None => (s, None) };
        if core.is_empty() { return None; }
        let nums = core.split('.').map(|p| p.parse::<u64>().ok()).collect::<Option<Vec<_>>>()?;
        let pre = match pre {
            Some("") => return None,
            Some(p) => p.split('.').map(str::to_string).collect(),
            None => vec![],
        };
        Some(Version { nums, pre })
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        let n = self.nums.len().max(o.nums.len());
        for i in 0..n {
            let (a, b) = (self.nums.get(i).copied().unwrap_or(0), o.nums.get(i).copied().unwrap_or(0));
            if a != b { return a.cmp(&b); }
        }
        match (self.pre.is_empty(), o.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(&o.pre) {
                    let c = match (a.parse::<u64>(), b.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Ordering::Less, // numeric identifiers sort first (semver)
                        (Err(_), Ok(_)) => Ordering::Greater,
                        _ => a.cmp(b),
                    };
                    if c != Ordering::Equal { return c; }
                }
                self.pre.len().cmp(&o.pre.len())
            }
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> { Some(self.cmp(o)) }
}

/// `a` is a newer version than `b`. Unparseable versions are never newer.
pub fn newer(a: &str, b: &str) -> bool {
    match (Version::parse(a), Version::parse(b)) {
        (Some(x), Some(y)) => x > y,
        (Some(_), None) => true,
        _ => false,
    }
}

/// Safe to use as a folder name and parseable.
pub fn valid(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && !s.starts_with('.')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
        && Version::parse(s).is_some()
}
