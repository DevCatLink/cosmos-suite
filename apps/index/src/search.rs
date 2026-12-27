//! Query side: photos by CLIP similarity + OCR/filename keywords, documents by MiniLM passage
//! similarity + keywords, and summaries. Used by the pipe server.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use memchr::memmem::Finder;
use serde_json::{Value, json};

use crate::models::text::{ClipText, MiniLm};
use crate::store::{Item, Meta, Row, TextStore, VecStore};

pub struct Core {
    pub images: VecStore,
    pub docs: VecStore,
    pub texts: TextStore,
    pub sums: TextStore,
    pub clip: Option<ClipText>,
    pub minilm: Option<MiniLm>,
}

#[derive(Clone, Debug)]
pub struct Hit { pub path: PathBuf, pub kind: &'static str, pub score: f32, pub thumb: Option<PathBuf>, pub snippet: Option<String>, pub why: Vec<&'static str>, passage: Option<Row> }

impl Hit {
    fn new(path: &Path, kind: &'static str) -> Hit { Hit { path: path.to_path_buf(), kind, score: 0.0, thumb: None, snippet: None, why: vec![], passage: None } }
    fn image(i: &Item) -> Hit { Hit { thumb: thumb(i.thumb.as_deref(), &i.path, i.size, i.mtime), ..Hit::new(&i.path, "image") } }
}

fn file_name(p: &Path) -> String { crate::lang::fold(&p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()) }

/// How well `t` is found in the folded text `s`: 1 as a word of its own, 0.9 at the beginning of a
/// longer word ("cat" in "cats"), 0.7 inside one ("cat" in "education"), 0 not at all.
fn found(s: &str, t: &Finder) -> f32 {
    let (b, n) = (s.as_bytes(), t.needle().len());
    let word = |c: u8| c.is_ascii_alphanumeric() || c >= 0x80;
    let mut best = 0.0f32;
    // a short term can be in thousands of places in a book: the first ones are enough to tell
    for i in t.find_iter(b).take(200) {
        let start = i == 0 || !word(b[i - 1]);
        let end = b.get(i + n).is_none_or(|c| !word(*c));
        best = best.max(match (start, end) { (true, true) => return 1.0, (true, false) => 0.9, _ => 0.7 });
    }
    best
}

/// Share of `terms` found in `s`, whole words counting most.
fn share(s: &str, terms: &[Finder]) -> f32 { terms.iter().map(|t| found(s, t)).sum::<f32>() / terms.len() as f32 }

/// Best first; equal ones always in the same order (by name, then folder), not in a new one each time.
fn order(hits: &mut [Hit]) {
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| file_name(&a.path).cmp(&file_name(&b.path))).then_with(|| a.path.cmp(&b.path)));
}

impl Core {
    pub fn open() -> Core {
        Core { images: crate::store::images(), docs: crate::store::docs(), texts: crate::store::texts(true), sums: crate::store::summaries(), clip: None, minilm: None }
    }

    /// Load the text encoders (~1 s each from a warm disk cache). The server loads only the CLIP one at
    /// start; MiniLM (~85 MB + its 250k-word tokenizer) comes on the first document search, so
    /// photo-only searches (Gallery) never pay its RAM.
    pub fn load_encoders(&mut self, with_minilm: bool) -> Value {
        let mut out = json!({});
        if self.clip.is_none() && ClipText::available() {
            let t = Instant::now();
            match ClipText::load() { Ok(c) => { self.clip = Some(c); out["clip_text_ms"] = json!(ms(t)); } Err(e) => crate::sys::log(&format!("clip text: {e}")) }
        }
        if with_minilm && self.minilm.is_none() && MiniLm::available() {
            let t = Instant::now();
            match MiniLm::load() { Ok(m) => { self.minilm = Some(m); out["minilm_ms"] = json!(ms(t)); } Err(e) => crate::sys::log(&format!("minilm: {e}")) }
        }
        out
    }

    fn refresh(&mut self) {
        self.images.refresh();
        self.docs.refresh();
        self.texts.refresh();
        self.sums.refresh();
    }

    pub fn search(&mut self, q: &str, kinds: &[String], limit: usize) -> Result<Vec<Hit>, String> {
        self.refresh();
        let want = |k: &str| kinds.is_empty() || kinds.iter().any(|x| x == k);
        let terms = crate::lang::terms(q);
        let mut hits: Vec<Hit> = Vec::new();
        if want("image") { hits.extend(self.search_images(q, &terms)?); }
        if want("pdf") || want("file") {
            if self.minilm.is_none() && MiniLm::available() {
                let ev = self.load_encoders(true);
                crate::perf::event("model_load", ev);
            }
            hits.extend(self.search_docs(q, &terms)?.into_iter().filter(|h| want(h.kind)));
        }
        order(&mut hits);
        hits.truncate(limit.max(1));
        for h in &mut hits { self.add_snippet(h, &terms); }
        Ok(hits)
    }

    /// The matching words of a result, read from the disk only for the results that are shown.
    fn add_snippet(&self, h: &mut Hit, terms: &[String]) {
        let rec = || self.texts.get(&h.path).and_then(|m| self.texts.full(m));
        let in_text = h.why.contains(&"text");
        h.snippet = if h.kind == "image" { if in_text { rec().and_then(|r| best_line(&r.text, terms)) } else { None } } else {
            in_text.then(rec).flatten().and_then(|r| best_sentence(&r.text, terms))
                .or_else(|| h.passage.and_then(|r| self.docs.snippet(r)))
                // documents without a matching passage still show their summary
                .or_else(|| rec().map(|r| r.summary.chars().take(200).collect()))
        };
    }

    /// Keyword matches among the texts `pick` accepts: (record, share of terms in its text, in its name).
    fn words(&self, terms: &[String], pick: impl Fn(&Meta) -> bool, names: bool) -> Vec<(&Meta, f32, f32)> {
        if terms.is_empty() { return Vec::new(); }
        let f: Vec<Finder> = terms.iter().map(|t| Finder::new(t.as_bytes())).collect();
        let recs: Vec<&Meta> = self.texts.recs.values().filter(|r| r.error.is_empty() && pick(r)).collect();
        crate::store::par(&recs, |recs| recs.iter().map(|m| (*m, share(self.texts.words(m), &f), if names { share(&file_name(&m.path), &f) } else { 0.0 }))
            .filter(|(_, a, b)| a + b > 0.0).collect())
    }

    fn search_images(&mut self, q: &str, terms: &[String]) -> Result<Vec<Hit>, String> {
        // the models may have been installed since the server started
        if self.clip.is_none() && ClipText::available() { self.load_encoders(false); }
        let mut by_path: HashMap<String, Hit> = HashMap::new();
        if let Some(clip) = &self.clip {
            let qv = clip.embed(q)?;
            let mut sims = self.images.scan(&qv);
            sims.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            let best = sims.first().map(|s| s.0).unwrap_or(0.0);
            // Multilingual CLIP cosine: ~0.25-0.35 for a real match, ~0.12-0.22 for unrelated photos.
            let floor = (best - 0.06).max(0.20);
            for (s, r, _) in sims.into_iter().take_while(|(s, _, _)| *s >= floor).take(500) {
                let content = ((s - 0.17) / 0.15).clamp(0.0, 1.0);
                by_path.insert(crate::store::key(&r.path), Hit { score: 0.75 * content, why: vec!["content"], ..Hit::image(r) });
            }
        }
        for (rec, s, _) in self.words(terms, |r| r.kind == "ocr", false) {
            let k = crate::store::key(&rec.path);
            let h = by_path.entry(k).or_insert_with(|| self.images.get(&rec.path).map(Hit::image).unwrap_or_else(|| Hit::new(&rec.path, "image")));
            h.score += 0.6 * s;
            h.why.push("text");
        }
        if !terms.is_empty() {
            let f: Vec<Finder> = terms.iter().map(|t| Finder::new(t.as_bytes())).collect();
            let items: Vec<&Item> = self.images.live.values().collect();
            for (r, s) in crate::store::par(&items, |c| c.iter().map(|i| (*i, share(&file_name(&i.path), &f))).filter(|x| x.1 > 0.0).collect()) {
                let h = by_path.entry(crate::store::key(&r.path)).or_insert_with(|| Hit::image(r));
                h.score += 0.25 * s;
                h.why.push("name");
            }
        }
        Ok(by_path.into_values().map(|mut h| { h.score = h.score.min(1.0); h }).collect())
    }

    fn search_docs(&mut self, q: &str, terms: &[String]) -> Result<Vec<Hit>, String> {
        let mut by_path: HashMap<String, Hit> = HashMap::new();
        if let Some(m) = &self.minilm {
            let qv = m.embed(q)?;
            for (s, r, row) in self.docs.scan(&qv) {
                if s < 0.3 { continue; }
                let sem = ((s - 0.3) / 0.4).clamp(0.0, 1.0);
                by_path.insert(crate::store::key(&r.path), Hit { score: 0.6 * sem, why: vec!["meaning"], passage: Some(row), ..Hit::new(&r.path, crate::extract::kind_of(&r.path)) });
            }
        }
        for (rec, in_text, in_name) in self.words(terms, |r| r.kind != "ocr", true) {
            let h = by_path.entry(crate::store::key(&rec.path)).or_insert_with(|| Hit::new(&rec.path, crate::extract::kind_of(&rec.path)));
            h.score += 0.7 * in_text + 0.3 * in_name;
            if in_text > 0.0 { h.why.push("text"); }
            if in_name > 0.0 { h.why.push("name"); }
        }
        Ok(by_path.into_values().map(|mut h| { h.score = h.score.min(1.0); h }).collect())
    }

    pub fn stats(&mut self) -> Value {
        self.refresh();
        let ocr = self.texts.recs.values().filter(|r| r.kind == "ocr" && r.error.is_empty()).count();
        let docs = self.texts.recs.values().filter(|r| r.kind != "ocr" && r.error.is_empty()).count();
        json!({ "images": self.images.count(), "images_with_text": ocr, "documents": docs, "llm_summaries": self.sums.recs.len() })
    }
}

fn ms(t: Instant) -> f64 { crate::perf::round1(t.elapsed().as_secs_f64() * 1000.0) }

/// Gallery's thumbnail for a photo (stored, or derived the way Gallery names them).
fn thumb(stored: Option<&Path>, path: &Path, size: u64, mtime: i64) -> Option<PathBuf> {
    if let Some(t) = stored && t.exists() { return Some(t.to_path_buf()); }
    // FNV-1a over the case-folded path, size and mtime (Gallery's thumb_key)
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: u8| { h ^= b as u64; h = h.wrapping_mul(0x100_0000_01b3); };
    for c in path.to_string_lossy().chars().flat_map(char::to_lowercase) {
        let mut buf = [0u8; 4];
        for b in c.encode_utf8(&mut buf).bytes() { eat(b); }
    }
    for b in size.to_le_bytes() { eat(b); }
    for b in mtime.to_le_bytes() { eat(b); }
    let p = crate::paths::suite_dir().join("Gallery").join("thumbs").join(format!("{:02x}", h >> 56)).join(format!("{h:016x}.jpg"));
    p.exists().then_some(p)
}

fn best_line(text: &str, terms: &[String]) -> Option<String> {
    text.lines().max_by_key(|l| { let f = crate::lang::fold(l); terms.iter().filter(|t| f.contains(t.as_str())).count() })
        .map(|l| l.chars().take(160).collect())
}

fn best_sentence(text: &str, terms: &[String]) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for s in crate::summarize::sentences(text).into_iter().take(2000) {
        let f = crate::lang::fold(&s);
        let n = terms.iter().filter(|t| f.contains(t.as_str())).count();
        if n > 0 && best.as_ref().is_none_or(|b| n > b.0) { best = Some((n, s)); if n == terms.len() { break; } }
    }
    best.map(|(_, s)| if s.chars().count() > 220 { s.chars().take(217).collect::<String>() + "…" } else { s })
}

pub fn hits_json(hits: &[Hit]) -> Value {
    Value::Array(hits.iter().map(|h| {
        let mut v = json!({ "path": h.path, "kind": h.kind, "score": (h.score * 1000.0).round() / 1000.0 });
        if let Some(t) = &h.thumb { v["thumb"] = json!(t); }
        if let Some(s) = &h.snippet && !s.is_empty() { v["snippet"] = json!(s); }
        if !h.why.is_empty() { v["why"] = json!(h.why.join("+")); }
        v
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_words_first() {
        let f = |s: &str, t: &str| found(s, &Finder::new(t.as_bytes()));
        assert_eq!(f("education of a cat", "cat"), 1.0);
        assert_eq!(f("cats and dogs", "cat"), 0.9);
        assert_eq!(f("education", "cat"), 0.7);
        assert_eq!(f("stromrechnung mai", "rechnung"), 0.7);
        assert_eq!(f("my_cat-2024.jpg", "cat"), 1.0);
        assert_eq!(f("dogs", "cat"), 0.0);
        assert_eq!(share("a cat", &[Finder::new("cat"), Finder::new("dog")]), 0.5);
    }

    #[test]
    fn equal_hits_keep_their_order() {
        let hit = |p: &str, score| Hit { score, ..Hit::new(Path::new(p), "file") };
        let mut v = vec![hit("C:\\b\\x.txt", 0.7), hit("C:\\a\\z.txt", 0.7), hit("C:\\a\\x.txt", 0.7), hit("C:\\a\\last.txt", 0.9)];
        order(&mut v);
        let names: Vec<_> = v.iter().map(|h| h.path.to_string_lossy().to_string()).collect();
        assert_eq!(names, ["C:\\a\\last.txt", "C:\\a\\x.txt", "C:\\b\\x.txt", "C:\\a\\z.txt"]);
    }
}
