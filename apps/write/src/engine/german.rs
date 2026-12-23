use std::collections::HashMap;
use std::path::Path;

use harper_core::spell::{Dictionary as _, FstDictionary};
use nlprule::types::Token;
use nlprule::{Rules, Tokenizer};
use spellbook::Dictionary;

use super::{Issue, Kind, MAX_FIXES, kind_of_change, lang, merge};

pub struct German { tok: Tokenizer, rules: Rules, spell: Dictionary, fixes: HashMap<String, Vec<String>> }

/// (case, number, gender) from a tag like "ART:DEF:NOM:SIN:FEM" or "SUB:AKK:PLU:NEU".
type Form = (&'static str, &'static str, &'static str);
fn form(tag: &str) -> Option<Form> {
    let pick = |all: &[&'static str]| tag.split(':').find_map(|p| all.iter().find(|a| **a == p).copied());
    Some((pick(&["NOM", "GEN", "DAT", "AKK"])?, pick(&["SIN", "PLU"])?, pick(&["MAS", "FEM", "NEU"])?))
}
fn forms(t: &Token, class: &str) -> Vec<Form> {
    t.word().tags().iter().filter(|x| x.pos().as_str().starts_with(class)).filter_map(|x| form(x.pos().as_str())).collect()
}
/// Every reading of the word is in `class` (the empty tag is nlprule's "unknown" filler).
fn only(t: &Token, class: &str) -> bool {
    let mut n = 0;
    t.word().tags().iter().map(|x| x.pos().as_str()).filter(|p| !p.is_empty() && *p != "SENT_END").all(|p| { n += 1; p.starts_with(class) }) && n > 0
}

const DEFINITE: Table = [
    ("NOM", "SIN", "MAS", "der"), ("NOM", "SIN", "FEM", "die"), ("NOM", "SIN", "NEU", "das"), ("NOM", "PLU", "", "die"),
    ("AKK", "SIN", "MAS", "den"), ("AKK", "SIN", "FEM", "die"), ("AKK", "SIN", "NEU", "das"), ("AKK", "PLU", "", "die"),
    ("DAT", "SIN", "MAS", "dem"), ("DAT", "SIN", "FEM", "der"), ("DAT", "SIN", "NEU", "dem"), ("DAT", "PLU", "", "den"),
    ("GEN", "SIN", "MAS", "des"), ("GEN", "SIN", "FEM", "der"), ("GEN", "SIN", "NEU", "des"), ("GEN", "PLU", "", "der")];
/// Endings of ein, kein, mein, …
const ENDINGS: Table = [
    ("NOM", "SIN", "MAS", ""), ("NOM", "SIN", "FEM", "e"), ("NOM", "SIN", "NEU", ""), ("NOM", "PLU", "", "e"),
    ("AKK", "SIN", "MAS", "en"), ("AKK", "SIN", "FEM", "e"), ("AKK", "SIN", "NEU", ""), ("AKK", "PLU", "", "e"),
    ("DAT", "SIN", "MAS", "em"), ("DAT", "SIN", "FEM", "er"), ("DAT", "SIN", "NEU", "em"), ("DAT", "PLU", "", "en"),
    ("GEN", "SIN", "MAS", "es"), ("GEN", "SIN", "FEM", "er"), ("GEN", "SIN", "NEU", "es"), ("GEN", "PLU", "", "er")];

/// Case, number, gender ("" fits all) and the article or ending that goes with them.
type Table = [(&'static str, &'static str, &'static str, &'static str); 16];
/// The word's table and stem: ("", definite article) or ("mein", endings).
fn table(det: &str) -> Option<(&'static str, &'static Table)> {
    if ["der", "die", "das", "den", "dem", "des"].contains(&det) { return Some(("", &DEFINITE)); }
    ["kein", "mein", "dein", "sein", "ein"].into_iter()
        .find(|s| det.strip_prefix(s).is_some_and(|r| ["", "e", "en", "em", "er", "es"].contains(&r))).map(|s| (s, &ENDINGS))
}

fn capital_like(from: &str, to: String) -> String {
    if from.chars().next().is_some_and(char::is_uppercase) { to[..1].to_uppercase() + &to[1..] } else { to }
}

impl German {
    /// Loads the four files in `dir`; None when one is missing or damaged. They are separate files on
    /// purpose: the dictionary (GPL) and the rules (LGPL) have their own licences, see licences/.
    pub fn load(dir: &Path) -> Option<Self> {
        let text = |f: &str| std::fs::read_to_string(dir.join(f)).ok().map(|s| s.trim_start_matches('\u{feff}').to_string());
        let spell = Dictionary::new(&text("de.aff")?, &text("de.dic")?).ok()?;
        let tok = Tokenizer::from_reader(&std::fs::read(dir.join("de_tokenizer.bin")).ok()?[..]).ok()?;
        let mut rules = Rules::from_reader(&std::fs::read(dir.join("de_rules.bin")).ok()?[..]).ok()?;
        // taste (style, politeness, typographic quotes and dashes) is not a mistake
        for r in rules.rules_mut() {
            let id = r.id().to_string();
            let cat = id.split('/').next().unwrap_or("");
            if ["TYPOGRAPHY", "STYLE", "GENDER_NEUTRALITY", "REDUNDANCY", "EMPFOHLENE_RECHTSCHREIBUNG"].contains(&cat) { r.disable(); }
        }
        Some(German { tok, rules, spell, fixes: HashMap::new() })
    }

    pub fn check(&mut self, text: &str) -> Vec<Issue> {
        let text = &text.replace('\u{a0}', " ");
        let words = lang::words(text);
        let en = FstDictionary::curated();
        let bad: Vec<&(usize, String)> = words.iter().filter(|(_, w)| w.chars().count() > 1 && !self.spell.check(w) && !self.spell.check(&w.replace('’', "'"))).collect();
        if words.len() >= 4 && bad.len() * 2 > words.len() { return vec![]; }

        let chars: Vec<char> = text.chars().collect();
        let mut found = vec![];
        for s in self.rules.suggest(text, &self.tok) {
            let r = s.span().char().clone();
            if r.end > chars.len() || r.is_empty() { continue; }
            let from: String = chars[r.clone()].iter().collect();
            let mut fixes: Vec<String> = s.replacements().iter().filter(|f| **f != from).cloned().collect();
            fixes.truncate(MAX_FIXES);
            if fixes.is_empty() { continue; } // a hint without a correction only annoys while typing
            found.push(Issue { start: r.start, len: r.len(), kind: kind_of_change(&from, &fixes[0]), message: s.message().trim().to_string(), fixes });
        }
        for s in self.tok.pipe(text) {
            agreement(s.tokens(), &mut found);
            accusative(s.tokens(), &mut found);
        }
        for (at, w) in bad {
            // English words are normal in German text (App, Update, gamen); a capital one is likely a name
            let low = w.to_lowercase();
            let short = ["app", "web", "bug", "fan", "tag", "fix", "pc", "ram", "mod", "dev", "ok"].contains(&low.as_str());
            if short || (w.chars().count() > 3 && w.is_ascii() && en.contains_word_str(&low)) { continue; }
            let fixes = self.fixes.entry(w.clone()).or_insert_with(|| { let mut v = vec![]; self.spell.suggest(w, &mut v);
                // "gros", "Strasse": the ß is not on every keyboard, so it is the likelier slip
                if let Some(i) = v.iter().position(|f| f.contains('ß') && [f.replace('ß', "s"), f.replace('ß', "ss")].contains(w)) { let f = v.remove(i); v.insert(0, f); }
                v.truncate(MAX_FIXES); v }).clone();
            let only_case = fixes.first().is_some_and(|f| f.to_lowercase() == low);
            if !only_case && *at > 0 && w.chars().next().is_some_and(char::is_uppercase) && fixes.is_empty() { continue; }
            found.push(Issue { start: *at, len: w.chars().count(), kind: if only_case { Kind::Capital } else { Kind::Spelling },
                message: if only_case { "Hier stimmt die Großschreibung nicht.".into() } else { "Dieses Wort steht nicht im Wörterbuch.".into() }, fixes });
        }
        if self.fixes.len() > 2000 { self.fixes.clear(); }
        merge(found)
    }
}

/// Article, optional adjectives and noun must share one case, number and gender: "die Haus" → "das Haus".
fn agreement(t: &[Token], out: &mut Vec<Issue>) {
    for i in 0..t.len() {
        let det = t[i].word().as_str();
        let Some((stem, tab)) = table(&det.to_lowercase()) else { continue };
        // after a comma "die" may start a relative clause ("Leute, die Hunger haben")
        if i > 0 && matches!(t[i - 1].word().as_str(), "," | "/" | "-") { continue; }
        let mut n = i + 1;
        while n < t.len() && n < i + 4 && only(&t[n], "ADJ") { n += 1; }
        let Some(noun) = t.get(n) else { continue };
        if !only(noun, "SUB") || !noun.word().as_str().chars().next().is_some_and(char::is_uppercase) { continue; }
        // "der Haus Meister": the noun may belong to the next one
        if t.get(n + 1).is_some_and(|x| x.word().as_str() == "-" || (x.word().as_str().chars().next().is_some_and(char::is_uppercase) && x.word().as_str().len() > 1)) { continue; }
        let nf = forms(noun, "SUB");
        if nf.is_empty() { continue; }
        let low = det.to_lowercase();
        let of = |r: &(&str, &str, &str, &'static str)| if stem.is_empty() { r.3.to_string() } else { format!("{stem}{}", r.3) };
        let fits = |r: &(&str, &str, &str, &'static str)| nf.iter().any(|f| f.0 == r.0 && f.1 == r.1 && (r.2.is_empty() || f.2 == r.2));
        if stem == "ein" && nf.iter().all(|f| f.1 == "PLU") { continue; }
        if tab.iter().any(|r| of(r) == low && fits(r)) { continue; }
        let cases: Vec<&str> = tab.iter().filter(|r| of(r) == low).map(|r| r.0).collect();
        let mut fixes: Vec<String> = vec![];
        for same_case in [true, false] {
            for r in tab.iter().filter(|r| fits(r) && cases.contains(&r.0) == same_case && !(stem == "ein" && r.1 == "PLU")) {
                let f = capital_like(det, of(r));
                if !fixes.contains(&f) { fixes.push(f); }
            }
        }
        fixes.truncate(3);
        if fixes.is_empty() { continue; }
        let r = t[i].span().char();
        out.push(Issue { start: r.start, len: r.len(), kind: Kind::Grammar, message: format!("„{det}“ passt nicht zu „{}“.", noun.word().as_str()), fixes });
    }
}

/// "Ich habe ein Hund" → "einen Hund": the subject is already there, so a second masculine
/// nominative must be the object. Not after sein, werden, bleiben, heißen ("Ich bin ein Hund").
fn accusative(t: &[Token], out: &mut Vec<Issue>) {
    const SUBJECT: [&str; 4] = ["ich", "du", "er", "wir"];
    const STOP: [&str; 15] = [",", ";", ":", "und", "oder", "aber", "als", "wie", "dass", "weil", "wenn", "ob", "wo", "\"", "-"];
    const COPULA: [&str; 7] = ["sein", "werden", "bleiben", "heißen", "nennen", "scheinen", "gelten"];
    const FORMS: [&str; 13] = ["bin", "bist", "ist", "sind", "war", "warst", "waren", "wäre", "werde", "wird", "wirst", "wurde", "gewesen"];
    let stop = |x: &Token| STOP.contains(&x.word().as_str().to_lowercase().as_str());
    let copula = |x: &Token| FORMS.contains(&x.word().as_str().to_lowercase().as_str()) || x.word().tags().iter().any(|d| COPULA.contains(&d.lemma().as_str()));
    for (i, tok) in t.iter().enumerate() {
        let low = tok.word().as_str().to_lowercase();
        let Some(stem) = ["kein", "mein", "dein", "sein", "ein", "der"].into_iter().find(|s| *s == low) else { continue };
        let mut n = i + 1;
        while n < t.len() && n < i + 3 && only(&t[n], "ADJ") { n += 1; }
        if n > i + 1 { continue; } // the adjective would need a new ending too
        let Some(noun) = t.get(n) else { continue };
        let nf = forms(noun, "SUB");
        if nf.is_empty() || !only(noun, "SUB") || !nf.iter().all(|f| f.1 == "SIN" && f.2 == "MAS") { continue; }
        // weak nouns change as well ("den Jungen"): leave them alone
        let w = noun.word().as_str();
        if w.ends_with('e') || w.ends_with("ist") || w.ends_with("ent") || w.ends_with("ant") || ["Mensch", "Herr", "Student", "Nachbar", "Bauer", "Held"].contains(&w) { continue; }
        // the subject pronoun in the same clause, before the article
        let before = t[..i].iter().rev().take_while(|x| !stop(x));
        let words: Vec<String> = before.clone().map(|x| x.word().as_str().to_lowercase()).collect();
        if before.chain(t[i + 1..].iter().take_while(|x| !stop(x))).any(copula) { continue; }
        if !words.iter().any(|x| SUBJECT.contains(&x.as_str())) { continue; }
        let r = tok.span().char();
        let fix = capital_like(tok.word().as_str(), if stem == "der" { "den".into() } else { format!("{stem}en") });
        out.push(Issue { start: r.start, len: r.len(), kind: Kind::Grammar, message: format!("Hier steht der Akkusativ: „{fix} {w}“."), fixes: vec![fix] });
    }
}
