use std::sync::{Arc, LazyLock};

use harper_core::linting::{LintGroup, LintKind, Linter, Suggestion};
use harper_core::parsers::PlainEnglish;
use harper_core::spell::{Dictionary, FstDictionary};
use harper_core::{Dialect, Document};
use regex::Regex;

use super::{Issue, Kind, MAX_FIXES, kind_of_change, lang, merge};

pub struct English { dict: Arc<FstDictionary>, lints: LintGroup }

/// Mistakes Harper lets through, mostly German words' look-alikes. `$1`… work in the fix. The group
/// called `x` is what gets marked.
const EXTRA: &[(&str, &str, &str)] = &[
    (r"\b(?:scans?|scanning|checks?|checking|shows?|showing|updates?|watch|streams?|streaming|works?|see|test(?:s|ed)?)\s+(?P<x>life)\b", "live", "“Live” (happening now) is spelled with a v. “Life” is what you live."),
    (r"\b(?P<x>life)\s+(?:stream|streams|streaming|preview|view|checker|chat|update|updates|scan|scanner|scanning|demo|broadcast|wallpaper)\b", "live", "“Live” (happening now) is spelled with a v."),
    (r"\b(?:i|i'm|im|you|we|they|he|she)\s+(?:am\s+|are\s+|is\s+|was\s+|were\s+)?(?P<x>tipping)\b", "typing", "“Tipping” means giving a tip. Writing on a keyboard is “typing”."),
    (r"\b(?:know|knows|knew|wonder|wondering|ask|asked|sure|see|check|decide|tell|matter|understand)\s+(?:me\s+|if\s+)?(?P<x>weather)\s+(?:i|you|he|she|it|we|they|the|this|that|to|or|a)\b", "whether", "“Weather” is rain and sun. Use “whether” for a choice."),
    (r"\b(?P<x>become)\s+(?:a|an|the|my)\s+(?:email|mail|letter|message|gift|present|package|answer|reply)\b", "get", "“Become” means to turn into something. Use “get” for receiving."),
    (r"\b(?:more|less|better|worse|bigger|smaller|faster|slower|higher|lower|older|newer|easier|other|rather)\s+(?P<x>then)\s+(?:i|you|he|she|it|we|they|the|this|that|a|an|my|your|before|me|him|her|us)\b", "than", "Use “than” to compare."),
    (r"\b(?:want|wants|need|needs|try|tries|have|has|going|able|like|how)\s+(?P<x>too)\s+(?:be|do|go|get|make|see|have|know|use|add|show|find|write|work|play|say|take)\b", "to", "Use “to” before a verb."),
    (r"\b(?:did|didn't|didnt|does|doesn't|doesnt|do|don't|dont)\s+(?:i\s+|you\s+|he\s+|she\s+|it\s+|we\s+|they\s+|not\s+)?(?P<x>went)\b", "go", "After “did” or “do” comes the basic form."),
    (r"\b(?P<x>make)\s+a\s+(?:photo|picture|foto)\b", "take", "In English you take a photo."),
    (r"\b(?P<x>informations|advices|feedbacks|softwares|hardwares|equipments|furnitures|homeworks|knowledges)\b", "", "This word has no plural in English."),
    (r"\b(?P<x>me and my (?P<w>\w+))\s+(?:am|are|is|was|were|have|had|went|go|want|will|can)\b", "my $w and I", "As the subject it is “my … and I”."),
    (r"\b(?:it|he|she|this|that)\s+(?P<x>don't|dont)\b", "doesn't", "With he, she or it, use “doesn't”."),
];

static RULES: LazyLock<Vec<(Regex, &str, &str)>> = LazyLock::new(|| EXTRA.iter()
    .map(|(r, f, m)| (Regex::new(&format!("(?i){r}")).unwrap(), *f, *m)).collect());

/// Rank of Harper's findings when several overlap; None = taste, not a mistake.
fn rank(k: LintKind) -> Option<u8> {
    use LintKind::*;
    Some(match k {
        BoundaryError => 1,
        Grammar | Agreement => 2,
        Spelling => 3,
        Capitalization | Punctuation | Repetition => 4,
        Eggcorn | Malapropism | Typo | Usage | Miscellaneous | WordOrder => 5,
        WordChoice | Nonstandard => 6,
        Enhancement | Formatting | Readability | Redundancy | Regionalism | Style => return None,
        #[allow(unreachable_patterns)]
        _ => 6,
    })
}

fn like(original: &str, fix: &str) -> String {
    if original.chars().next().is_some_and(char::is_uppercase) {
        let mut c = fix.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    } else { fix.to_string() }
}

impl English {
    pub fn load() -> Self {
        let dict = FstDictionary::curated();
        English { lints: LintGroup::new_curated(dict.clone(), Dialect::American), dict }
    }

    pub fn check(&mut self, text: &str) -> Vec<Issue> {
        // the dictionary knows ' only; the replacement has the same length in characters
        let text = &text.replace('’', "'").replace('\u{a0}', " ");
        let words = lang::words(text);
        let known = |w: &str| self.dict.contains_word_str(w) || self.dict.contains_word_str(&w.to_lowercase());
        let unknown = words.iter().filter(|(_, w)| !known(w)).count();
        // more than half unknown: another language
        if words.len() >= 4 && unknown * 2 > words.len() { return vec![]; }

        let chars: Vec<char> = text.chars().collect();
        let mut found: Vec<(u8, u8, Issue)> = vec![];
        for (re, fix, msg) in RULES.iter() {
            for c in re.captures_iter(text) {
                let m = c.name("x").unwrap();
                let mut to = String::new();
                c.expand(fix, &mut to);
                if to.is_empty() { to = m.as_str().trim_end_matches('s').to_string(); }
                found.push((0, 0, Issue { start: text[..m.start()].chars().count(), len: m.as_str().chars().count(), kind: Kind::Grammar,
                    message: msg.to_string(), fixes: vec![like(m.as_str(), &to)] }));
            }
        }
        let doc = Document::new_curated(text, &PlainEnglish);
        for l in self.lints.lint(&doc) {
            let Some(r) = rank(l.lint_kind) else { continue };
            if l.span.end > chars.len() { continue; }
            let (mut s, mut e) = (l.span.start, l.span.end);
            if s >= e { continue; }
            // an insertion after a blank or an empty mark needs a visible word to underline
            let from: String = chars[s..e].iter().collect();
            let mut fixes: Vec<String> = l.suggestions.iter().map(|x| match x {
                Suggestion::ReplaceWith(c) => c.iter().collect(),
                Suggestion::InsertAfter(c) => from.clone() + &c.iter().collect::<String>(),
                Suggestion::Remove => String::new(),
            }).collect();
            if from.trim().is_empty() {
                while s > 0 && !chars[s - 1].is_whitespace() { s -= 1; }
                let head: String = chars[s..l.span.start].iter().collect();
                while e < chars.len() && !chars[e].is_whitespace() { e += 1; }
                let tail: String = chars[l.span.end..e].iter().collect();
                for f in &mut fixes { *f = format!("{head}{f}{tail}"); }
            }
            fixes.retain(|f| *f != from);
            let mut seen = vec![];
            fixes.retain(|f| { let new = !seen.contains(f); seen.push(f.clone()); new });
            fixes.truncate(MAX_FIXES);
            if l.lint_kind == LintKind::Spelling && s > 0 && from.chars().next().is_some_and(char::is_uppercase) && chars[..s].iter().any(|c| c.is_alphabetic())
                && !matches!(chars[..s].iter().rev().find(|c| !c.is_whitespace()), Some('.' | '!' | '?')) { continue; } // a name
            if fixes.is_empty() && l.lint_kind != LintKind::Spelling { continue; } // a hint without a correction only annoys while typing
            let kind = match l.lint_kind {
                LintKind::Spelling => Kind::Spelling,
                LintKind::Capitalization => Kind::Capital,
                _ => fixes.first().map_or(Kind::Grammar, |f| kind_of_change(&from, f)),
            };
            found.push((r, l.priority, Issue { start: s, len: e - s, kind, message: l.message.replace('`', "“").replace("“ ", "” "), fixes }));
        }
        found.sort_by_key(|(r, p, i)| (*r, *p, i.start));
        merge(found.into_iter().map(|x| x.2).collect())
    }
}
