//! What happens to the marks while the text changes. Positions count characters.

use crate::engine::Issue;

/// The marks that survive an edit: untouched ones before it stay, those after it move along.
pub fn keep(old: &str, new: &str, issues: &[(u64, Issue)]) -> Vec<(u64, Issue)> {
    let (o, n): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let head = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let tail = o[head..].iter().rev().zip(n[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let end = o.len() - tail;
    let delta = n.len() as isize - o.len() as isize;
    issues.iter().filter_map(|(id, i)| {
        if i.start + i.len < head || (i.start + i.len == head && !n.get(head).is_some_and(|c| c.is_alphanumeric())) { return Some((*id, i.clone())); }
        if i.start >= end {
            let start = (i.start as isize + delta) as usize;
            // a word that grew together with what stands before it is another word now
            if start == 0 || !n[start - 1].is_alphanumeric() { return Some((*id, Issue { start, ..i.clone() })); }
        }
        None
    }).collect()
}

/// The complete sentences of a cut-out, as a character range.
pub fn complete(text: &str, cut: (bool, bool)) -> (usize, usize) {
    let c: Vec<char> = text.chars().collect();
    let stop = |i: usize| c[i] == '\n' || c[i] == '\r' || (matches!(c[i], '.' | '!' | '?') && c.get(i + 1).is_some_and(|n| n.is_whitespace()));
    let from = if cut.0 { (0..c.len()).find(|i| stop(*i)).map_or(c.len(), |i| i + 1) } else { 0 };
    let to = if cut.1 { (0..c.len()).rev().find(|i| stop(*i)).map_or(0, |i| i + 1) } else { c.len() };
    (from, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Kind;

    fn mark(text: &str, word: &str) -> (u64, Issue) {
        let at = text[..text.find(word).unwrap()].chars().count();
        (1, Issue { start: at, len: word.chars().count(), kind: Kind::Spelling, message: String::new(), fixes: vec![] })
    }
    /// The word the mark is on after the edit.
    fn after(old: &str, word: &str, new: &str) -> Option<String> {
        keep(old, new, &[mark(old, word)]).first().map(|(_, i)| new.chars().skip(i.start).take(i.len).collect())
    }

    #[test]
    fn marks_follow_their_word() {
        for (old, new) in [("ä teh dog", "ä teh dogs"), ("ä teh dog", "ä big teh dog"), ("a teh", "teh"), ("ä teh", "ä teh "), ("x\r\nteh", "x\r\n\r\nteh")] {
            assert_eq!(after(old, "teh", new).as_deref(), Some("teh"), "{old} -> {new}");
        }
    }

    #[test]
    fn changed_words_lose_their_mark() {
        for (old, new) in [("a teh dog", "a the dog"), ("a teh", "a tehn"), ("a teh", "a"), ("a teh", ""), ("foo teh", "footeh"), ("a teh", "a xteh")] {
            assert_eq!(after(old, "teh", new), None, "{old} -> {new}");
        }
    }

    #[test]
    fn a_mark_never_lands_on_another_word() {
        // every single deletion and insertion, at every place
        let old = "teh ä teh tteh teh.";
        let c: Vec<char> = old.chars().collect();
        let marks: Vec<(u64, Issue)> = [0, 6, 15].iter().map(|s| (*s as u64, Issue { start: *s, ..mark(old, "teh").1 })).collect();
        for i in 0..=c.len() {
            for j in i..=c.len() {
                for put in ["", "x", " ", "teh", "teh "] {
                    let new: String = c[..i].iter().collect::<String>() + put + &c[j..].iter().collect::<String>();
                    let n: Vec<char> = new.chars().collect();
                    for (_, m) in keep(old, &new, &marks) {
                        assert_eq!(n[m.start..m.start + m.len].iter().collect::<String>(), "teh", "{new}");
                    }
                }
            }
        }
    }

    #[test]
    fn cut_outs_only_count_whole_sentences() {
        let t = "nd one. Two is ok. Three is";
        assert_eq!(complete(t, (false, false)), (0, 27));
        let (a, b) = complete(t, (true, true));
        assert_eq!(&t[a..b], " Two is ok.");
        assert_eq!(complete("no end", (true, true)), (6, 0));
        assert_eq!(complete("", (true, true)), (0, 0));
    }
}
