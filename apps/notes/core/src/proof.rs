//! Spelling and grammar, apart from finding the mistakes: what a mistake is, where it goes while the
//! text changes, and how it is corrected.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::model::{Doc, OBJ};
use crate::Pos;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What { Spelling, Grammar }

/// A mistake in a paragraph, with its place in bytes.
#[derive(Clone, PartialEq, Debug)]
pub struct Mistake { pub at: Range<usize>, pub what: What, pub message: String, /** The likeliest first. */ pub fixes: Vec<String> }

/// How far apart two spellings are: 2 for a letter that is wrong, missing or too much, or for two that
/// changed places; 1 for the slips that happen most (dots of an umlaut, a double letter, a capital).
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let plain = |c: char| match c.to_lowercase().next().unwrap_or(c) { 'ä' => 'a', 'ö' => 'o', 'ü' => 'u', c => c };
    // a letter that is there only once more or once less than the one before it
    let single = |v: &[char], i: usize| if i > 0 && plain(v[i]) == plain(v[i - 1]) { 1 } else { 2 };
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() { for j in 0..=b.len() {
        if i + j == 0 { continue; }
        let mut m = usize::MAX;
        if i > 0 { m = m.min(d[i - 1][j] + single(&a, i - 1)); }
        if j > 0 { m = m.min(d[i][j - 1] + single(&b, j - 1)); }
        if i > 0 && j > 0 { m = m.min(d[i - 1][j - 1] + if a[i - 1] == b[j - 1] { 0 } else if plain(a[i - 1]) == plain(b[j - 1]) { 1 } else { 2 }); }
        if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] { m = m.min(d[i - 2][j - 2] + 2); }
        d[i][j] = m;
    } }
    d[a.len()][b.len()]
}

impl Mistake {
    /// The closest word first; what is equally close stays in the checker's order.
    pub fn sort(&mut self, word: &str) { if self.what == What::Spelling { self.fixes.sort_by_cached_key(|f| distance(word, f)); } }
    /// The first correction is clearly the right one. A word that is only unknown (a name) or that could
    /// be several others isn't changed without asking.
    pub fn sure(&self, word: &str) -> bool {
        let Some(f) = self.fixes.first() else { return false };
        if self.what == What::Grammar { return true; }
        let d = distance(word, f);
        d <= 4 && d * 3 <= word.chars().count() * 2 && self.fixes.iter().skip(1).all(|o| distance(word, o) > d)
    }
}

/// Characters counted by a checker to a place in bytes. None: outside of the text, or a picture is in it.
pub fn bytes(text: &str, start: usize, len: usize) -> Option<Range<usize>> {
    let mut at = text.char_indices().map(|c| c.0).chain([text.len()]).skip(start);
    let a = at.next()?;
    let b = if len == 0 { a } else { at.nth(len - 1)? };
    (a < b && !text[a..b].contains(OBJ)).then_some(a..b)
}

/// The mistakes that are still there after an edit: those before it stay, those after it move along.
pub fn keep(old: &str, new: &str, v: &[Mistake]) -> Vec<Mistake> {
    let head: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|c| c.0.len_utf8()).sum();
    let tail: usize = old[head..].chars().rev().zip(new[head..].chars().rev()).take_while(|(a, b)| a == b).map(|c| c.0.len_utf8()).sum();
    let end = old.len() - tail;
    let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    v.iter().filter_map(|m| {
        if m.at.end < head || (m.at.end == head && !letter(new[head..].chars().next())) { return Some(m.clone()); }
        if m.at.start < end { return None; }
        let a = m.at.start - end + new.len() - tail;
        // a word that grew together with what stands before it is another word now
        (!letter(new[..a].chars().next_back())).then(|| Mistake { at: a..a + m.at.len(), ..m.clone() })
    }).collect()
}

/// Is it German? None: it doesn't say.
fn german(t: &str) -> Option<bool> {
    const DE: [&str; 38] = ["der", "die", "das", "und", "ist", "sind", "nicht", "ein", "eine", "einen", "mit", "von", "zu", "auf", "für", "ich", "du", "wir", "sie", "er", "es", "den", "dem", "im", "zum", "zur", "auch", "wie", "oder", "aber", "wenn", "dass", "noch", "nach", "bei", "aus", "wird", "sich"];
    const EN: [&str; 36] = ["the", "and", "is", "are", "you", "it", "of", "to", "that", "this", "with", "have", "has", "not", "for", "on", "at", "be", "they", "we", "he", "she", "but", "or", "if", "from", "by", "as", "your", "my", "can", "will", "would", "there", "what", "which"];
    let (mut de, mut en) = (0, 0);
    for w in t.unicode_words().take(40) {
        let w = w.to_lowercase();
        if DE.contains(&&*w) || w.contains(['ä', 'ö', 'ü', 'ß']) { de += 1; } else if EN.contains(&&*w) { en += 1; }
    }
    if de == en { None } else { Some(de > en) }
}

/// Is each paragraph German? One that doesn't say goes by its neighbours: a heading by what follows, a
/// line of a list by what stands before it. `other` is for a document that says nothing at all.
pub fn languages(d: &Doc, other: bool) -> Vec<bool> {
    let own: Vec<Option<bool>> = d.paras.iter().map(|p| german(&p.text)).collect();
    let (mut before, mut last) = (Vec::with_capacity(own.len()), None);
    for o in &own { last = o.or(last); before.push(last); }
    let mut after = None;
    let mut out: Vec<bool> = (0..own.len()).rev().map(|i| {
        after = own[i].or(after);
        let (a, b) = if d.paras[i].style.outline().is_some() { (after, before[i]) } else { (before[i], after) };
        own[i].or(a).or(b).unwrap_or(other)
    }).collect();
    out.reverse();
    out
}

/// Put `fix` in the place of a mistake. None: the text there isn't `word` any more.
pub fn correct(d: &mut Doc, para: usize, at: Range<usize>, word: &str, fix: &str) -> Option<Pos> {
    let t = &d.paras.get(para)?.text;
    if t.get(at.clone()) != Some(word) { return None; }
    let mut a = at.start;
    // a word that goes takes the blank before it along
    if fix.is_empty() && t[..a].ends_with(' ') && !t[at.end..].starts_with(char::is_alphanumeric) { a -= 1; }
    Some(d.replace(Pos::new(para, a), Pos::new(para, at.end), fix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Fmt, Para};
    use std::sync::Arc;

    fn m(t: &str, w: &str) -> Mistake { let a = t.find(w).unwrap(); Mistake { at: a..a + w.len(), what: What::Spelling, message: String::new(), fixes: vec![] } }
    fn doc(t: &str) -> Doc { let mut d = Doc::new(); d.insert(Pos::new(0, 0), t, &Fmt::default()); d }

    #[test]
    fn places() {
        assert_eq!(bytes("Grüße 😀 teh", 8, 3), Some(13..16));
        assert_eq!(bytes("ab", 1, 1), Some(1..2));
        assert_eq!((bytes("ab", 1, 2), bytes("ab", 0, 0), bytes("a\u{FFFC}b", 0, 3), bytes("", 0, 1)), (None, None, None, None));
    }

    #[test]
    fn only_sure_corrections() {
        for (word, fixes, first, sure) in [("schones", &["schone", "schonen", "schönes"][..], "schönes", true), ("tommorow", &["tomorrow"], "tomorrow", true), ("usefull", &["useful", "use full"], "useful", true), ("teh", &["the"], "the", true),
            ("Schue", &["Schute", "Schule", "Schuhe"], "Schute", false), ("Schwurbelingen", &["Schreiberlingen", "Schwächlingen"], "Schreiberlingen", false), ("gros", &["groß", "grob"], "groß", false), ("xyz", &[], "", false)] {
            let mut m = Mistake { fixes: fixes.iter().map(|f| f.to_string()).collect(), ..m(word, word) };
            m.sort(word);
            assert_eq!((m.fixes.first().map_or("", |f| f), m.sure(word)), (first, sure), "{word}");
        }
    }

    #[test]
    fn marks_follow_the_text() {
        for (old, new, stays) in [("ä teh dog", "ä big teh dog", true), ("ä teh dog", "ä teh dogs", true), ("a teh", "teh", true), ("ä teh", "ä teh ", true), ("a teh", "a tehn", false), ("foo teh", "footeh", false), ("a teh dog", "a the dog", false), ("teh", "", false)] {
            let v = keep(old, new, &[m(old, "teh")]);
            assert_eq!(v.first().map(|x| &new[x.at.clone()]), stays.then_some("teh"), "{old} -> {new}");
        }
        // every small edit at every place: a mark never lands on another word, nor inside a letter
        let old = "teh ä teh tteh teh.";
        let marks: Vec<Mistake> = [0, 7, 16].map(|a| Mistake { at: a..a + 3, ..m(old, "teh") }).to_vec();
        let c: Vec<char> = old.chars().collect();
        for i in 0..=c.len() { for j in i..=c.len() { for put in ["", "x", " ", "ö", "teh", "teh "] {
            let new: String = c[..i].iter().collect::<String>() + put + &c[j..].iter().collect::<String>();
            for x in keep(old, &new, &marks) { assert_eq!(&new[x.at], "teh", "{new}"); }
        } } }
    }

    #[test]
    fn language() {
        assert_eq!((german("Milch, Eier, Brot"), german("Wir kaufen das im Laden. The end."), german("We buy it at the shop, not in Köln.")), (None, Some(true), Some(false)));
        let mut d = doc("Bread\nWe buy it at the shop.\nPackliste\nWir packen das ein.\nBrot, Eier");
        d.paras.iter_mut().step_by(2).take(2).for_each(|p| Arc::make_mut(p).style = crate::Style::H2);
        assert_eq!(languages(&d, false), [false, false, true, true, true]);
        assert_eq!(languages(&doc("Brot"), true), [true]);
    }

    #[test]
    fn corrections() {
        let mut d = doc("I has very very big ein dog.");
        let i = d.paras[0].text.find("has").unwrap();
        d.format(Pos::new(0, i), Pos::new(0, i + 3), |f| f.bold = Some(true));
        assert_eq!(correct(&mut d, 0, i..i + 3, "has", "have"), Some(Pos::new(0, i + 4)));
        assert_eq!(d.paras[0].fmt_at(i + 2).bold, Some(true));
        assert_eq!(correct(&mut d, 0, i..i + 3, "has", "have"), None, "it was corrected already");
        correct(&mut d, 0, 12..16, "very", "");
        correct(&mut d, 0, 99..120, "x", "y");
        assert_eq!(d.paras[0].text, "I have very big ein dog.");
        d.paras.push(Arc::new(Para::plain(9, "The end")));
        correct(&mut d, 1, 0..3, "The", "");
        assert_eq!(d.paras[1].text, " end");
    }
}
