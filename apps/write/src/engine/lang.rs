//! Splits text into runs of one language and finds the parts nobody should check (links, paths, …).

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Lang { English, German, Other }

pub struct Run { pub lang: Lang, pub range: Range<usize> }

/// Frequent words that exist in only one of the two languages.
const EN: &str = " the and is are you i it's i'm of to that this what with have has had not don't dont can can't cant could would should they them their there she his her your my me we our be been being but if or from for on at by it as do does did done will just like now when where who how why which than then some any all more about out up into because really very know think want need make get got go goes going went here please thanks thank hello yes no one good time people work today tomorrow yesterday were a im add new every never always also only ";
const DE: &str = " der die das und ist sind ich du er sie wir ihr nicht ein eine einen einem einer eines kein keine keinen mein meine meinen dein deine sein seine mit von zu zum zur auf für fuer aus bei nach über ueber unter vor wenn weil dass daß aber oder auch noch schon nur mal ja nein doch wie wo wer wann warum welche welcher habe hast hat haben hatte bin bist seid war waren wird werden wurde kann kannst können muss müssen soll sollte will möchte mir mich dir dich uns euch ihm ihn ihnen im am den dem des es sich hier jetzt heute morgen gestern immer nie mehr sehr gut danke bitte hallo dann denn als bis um an so was man mach machen gehen geht gibt etwas nichts alle alles diese dieser dieses ";
/// In both lists or too short to tell: no vote.
const BOTH: &str = " will war was man an so am in die all also bin hat not dem den mir his her es ";

fn listed(list: &str, w: &str) -> bool { list.contains(&format!(" {w} ")) }

fn votes(s: &str) -> (i32, i32) {
    let (mut en, mut de) = (0, 0);
    for w in s.split(|c: char| !(c.is_alphabetic() || c == '\'' || c == '’')).filter(|w| !w.is_empty()) {
        let w = w.to_lowercase().replace('’', "'");
        let weight = if listed(BOTH, &w) { 1 } else { 3 };
        if listed(EN, &w) { en += weight; }
        if listed(DE, &w) { de += weight; }
        if w.contains(['ä', 'ö', 'ü', 'ß']) { de += 3; }
        else if w.len() > 4 {
            // typical letter groups, a weak hint for sentences without any listed word
            if ["sch", "ung", "keit", "lich", "eit", "cht", "pf"].iter().any(|x| w.contains(x)) { de += 1; }
            if ["th", "ing", "ous", "tion", "ea", "oo", "wh", "gh", "y"].iter().any(|x| w.contains(x)) { en += 1; }
        }
    }
    (en, de)
}

fn sentences(p: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    let mut start = 0;
    let b: Vec<(usize, char)> = p.char_indices().collect();
    for (k, (_, c)) in b.iter().enumerate() {
        if matches!(c, '.' | '!' | '?' | ';') && b.get(k + 1).is_some_and(|n| n.1.is_whitespace()) {
            let end = b[k + 1].0;
            out.push(start..end);
            start = end;
        }
    }
    if start < p.len() { out.push(start..p.len()); }
    out
}

/// Paragraphs, split where the language changes. A sentence that doesn't say takes the paragraph's.
pub fn runs(text: &str, english: bool, german: bool) -> Vec<Run> {
    let decide = |(en, de): (i32, i32)| if en == de { None } else if en > de { Some(Lang::English) } else { Some(Lang::German) };
    let whole = decide(votes(text));
    let mut out: Vec<Run> = vec![];
    let mut at = 0;
    for line in text.split(['\n', '\r', '\u{2028}', '\u{2029}', '\u{b}']) {
        let line_start = at;
        // every separator but the two Unicode ones is one byte: step to the next char boundary
        at += line.len();
        at += text[at..].chars().next().map_or(0, char::len_utf8);
        if line.trim().is_empty() { continue; }
        let para = decide(votes(line)).or(whole);
        let mut last: Option<Run> = None;
        for s in sentences(line) {
            let v = votes(&line[s.clone()]);
            // a single weak hint doesn't flip a sentence away from its paragraph
            let lang = decide(v).filter(|_| (v.0 - v.1).abs() >= 3).or(para);
            let lang = match lang {
                Some(l) => l,
                None => match (english, german) { (true, false) => Lang::English, (false, true) => Lang::German, _ => Lang::English },
            };
            match &mut last {
                Some(r) if r.lang == lang => r.range.end = line_start + s.end,
                _ => {
                    out.extend(last.take());
                    last = Some(Run { lang, range: line_start + s.start..line_start + s.end });
                }
            }
        }
        out.extend(last);
    }
    out.retain(|r| match r.lang { Lang::English => english, Lang::German => german, Lang::Other => false });
    for r in &mut out {
        // no leading blanks: they would count as part of the first word's position
        let lead = text[r.range.clone()].len() - text[r.range.clone()].trim_start().len();
        r.range.start += lead;
    }
    out
}

/// Links, addresses, paths, @names, #tags, words with digits or underscores, camelCase and
/// abbreviations: as character ranges.
pub fn skip_spans(s: &str) -> Vec<Range<usize>> {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S+").unwrap());
    static SKIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(
        r"(?x) :// | ^www\. | @ | ^\# | \\ | ^/\w | \w/\w+/ | _ | \d\p{L} | \p{L}\d | \p{Ll}\p{Lu} | [<>{}=|\[\]] | ^--?\w
        | ^\p{L}[\w-]*\.(?:com|de|net|org|io|dev|ai|app|exe|dll|txt|md|rs|py|js|json|zip|apk|bat|png|jpg|pdf|html)\b
        | ^\P{L}*\p{Lu}{2,6}s?\P{L}*$ ").unwrap());
    let mut out = vec![];
    let (mut byte, mut ch) = (0, 0);
    for m in TOKEN.find_iter(s) {
        ch += s[byte..m.start()].chars().count();
        let n = m.as_str().chars().count();
        if SKIP.is_match(m.as_str()) { out.push(ch..ch + n); }
        ch += n;
        byte = m.end();
    }
    out
}

/// Words with their character offset, split at anything that isn't a letter or an inner apostrophe.
pub fn words(s: &str) -> Vec<(usize, String)> {
    let c: Vec<char> = s.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < c.len() {
        if !c[i].is_alphabetic() { i += 1; continue; }
        let st = i;
        while i < c.len() && (c[i].is_alphabetic() || (matches!(c[i], '\'' | '’') && c.get(i + 1).is_some_and(|n| n.is_alphabetic()))) { i += 1; }
        out.push((st, c[st..i].iter().collect()));
    }
    out
}
