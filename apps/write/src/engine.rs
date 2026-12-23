//! The checking engine: portable Rust, no Windows calls and no network, so it is tested on any machine.
//!
//! * English: harper-core (grammar, spelling) plus the short list in [`english`] for mistakes that
//!   German speakers make and Harper lets through ("scans life", "what I am tipping").
//! * German: LanguageTool's rules through nlprule, the igerman98 dictionary through spellbook, and
//!   two rules of our own in [`german`] (article and noun don't fit, nominative instead of accusative).
//!
//! The language is decided per sentence, so mixed text works. Text in any other language is left alone.

mod english;
mod german;
mod lang;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use lang::Lang;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Kind { Spelling, Grammar, Comma, Capital }

/// One mistake. `start`/`len` count characters (Unicode scalars) in the checked text.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Issue {
    pub start: usize,
    pub len: usize,
    pub kind: Kind,
    pub message: String,
    pub fixes: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub english: bool,
    pub german: bool,
    /// Leave small letters and missing commas alone (chat style).
    pub casual: bool,
    /// Personal dictionary.
    pub words: Vec<String>,
}
impl Default for Options {
    fn default() -> Self { Options { english: true, german: true, casual: false, words: vec![] } }
}

/// Paragraph results kept, so a keystroke only re-checks the sentence run it is in.
const CACHE: usize = 64;
/// Names and chat words that are fine although no dictionary has them.
const KNOWN: [&str; 13] = ["WhatsApp", "ok", "btw", "lol", "idk", "imo", "omg", "pls", "thx", "gonna", "wanna", "haha", "hihi"];
pub const MAX_FIXES: usize = 4;

pub struct Engine {
    /// Folder with the German files (dictionary and rules).
    german_dir: PathBuf,
    en: Option<english::English>,
    /// Inner None: the files are missing, German stays unchecked.
    de: Option<Option<german::German>>,
    cache: HashMap<(Lang, String), Vec<Issue>>,
    order: VecDeque<(Lang, String)>,
}

impl Engine {
    pub fn new(german_dir: impl Into<PathBuf>) -> Self {
        Engine { german_dir: german_dir.into(), en: None, de: None, cache: HashMap::new(), order: VecDeque::new() }
    }

    fn cached(&mut self, lang: Lang, text: &str) -> Vec<Issue> {
        let key = (lang, text.to_string());
        if let Some(v) = self.cache.get(&key) { return v.clone(); }
        let v = match lang {
            Lang::English => self.en.get_or_insert_with(english::English::load).check(text),
            Lang::German => self.de.get_or_insert_with(|| german::German::load(&self.german_dir)).as_mut().map_or(vec![], |g| g.check(text)),
            Lang::Other => vec![],
        };
        if self.order.len() >= CACHE && let Some(old) = self.order.pop_front() { self.cache.remove(&old); }
        self.order.push_back(key.clone());
        self.cache.insert(key, v.clone());
        v
    }

    pub fn check(&mut self, text: &str, opt: &Options) -> Vec<Issue> {
        let words: HashSet<String> = opt.words.iter().map(String::as_str).chain(KNOWN).map(str::to_lowercase).collect();
        let mut out = vec![];
        for run in lang::runs(text, opt.english, opt.german) {
            let base = text[..run.range.start].chars().count();
            let chunk = &text[run.range.clone()];
            let chars: Vec<char> = chunk.chars().collect();
            let skip = lang::skip_spans(chunk);
            for mut i in self.cached(run.lang, chunk) {
                let end = i.start + i.len;
                if end > chars.len() || skip.iter().any(|s| i.start < s.end && s.start < end) { continue; }
                if opt.casual && matches!(i.kind, Kind::Comma | Kind::Capital) { continue; }
                let hit: String = chars[i.start..end].iter().collect();
                if words.contains(&hit.to_lowercase()) { continue; }
                i.start += base;
                out.push(i);
            }
        }
        out.sort_by_key(|i| i.start);
        out
    }
}

/// Merge what several rules said about overlapping text: `found` is ordered most important first.
/// The same span keeps the first message and collects the fixes; a different, overlapping span loses.
fn merge(found: Vec<Issue>) -> Vec<Issue> {
    let mut out: Vec<Issue> = vec![];
    for i in found {
        if i.len == 0 { continue; }
        match out.iter_mut().find(|o| o.start < i.start + i.len && i.start < o.start + o.len) {
            Some(o) if o.start == i.start && o.len == i.len => {
                for f in i.fixes { if o.fixes.len() < MAX_FIXES && !o.fixes.contains(&f) { o.fixes.push(f); } }
            }
            Some(_) => {}
            None => out.push(i),
        }
    }
    for o in &mut out { o.fixes.truncate(MAX_FIXES); }
    out
}

/// What kind of change a fix is: only letters' case, only commas, or something real.
fn kind_of_change(from: &str, to: &str) -> Kind {
    let strip = |s: &str| s.chars().filter(|c| *c != ',').collect::<String>();
    if from != to && from.to_lowercase() == to.to_lowercase() { Kind::Capital }
    else if from != to && strip(from) == strip(to) { Kind::Comma }
    else { Kind::Grammar }
}
