use galaxy_write::engine::{Engine, Issue, Options};
use std::sync::Mutex;

static E: Mutex<Option<Engine>> = Mutex::new(None);
fn check(t: &str, o: &Options) -> Vec<Issue> {
    let mut g = E.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(|| Engine::new(concat!(env!("CARGO_MANIFEST_DIR"), "/german"))).check(t, o)
}
fn show(t: &str, v: &[Issue]) -> String {
    let c: Vec<char> = t.chars().collect();
    v.iter().map(|i| format!("  [{}] {:?} {:?} {}", c[i.start..i.start + i.len].iter().collect::<String>(), i.kind, i.fixes, i.message)).collect::<Vec<_>>().join("\n")
}

/// (text, marked word, fix that must be offered)
const WRONG: &[(&str, &str, &str)] = &[
    ("now add a grammar checker that scans life what i am tipping", "life", "live"),
    ("now add a grammar checker that scans life what i am tipping", "tipping", "typing"),
    ("now add a grammar checker that scans life what i am tipping", "i", "I"),
    ("I has an apple.", "has", "have"),
    ("I have a apple.", "a", "an"),
    ("There is alot of people here.", "alot", "a lot"),
    ("You could of been better.", "could of", "could have"),
    ("I will do it tommorow.", "tommorow", "tomorrow"),
    ("This is very usefull for me.", "usefull", "useful"),
    ("I don't know weather it will rain.", "weather", "whether"),
    ("Your phone is better then my phone.", "then", "than"),
    ("The informations are here.", "informations", "information"),
    ("Er ist größer wie ich.", "wie", "als"),
    ("Du bist seid gestern da.", "seid", "seit"),
    ("Das Auto ist schnel.", "schnel", "schnell"),
    ("Das Auto ist neu und die Haus ist groß.", "die", "das"),
    ("Ich habe gestern ein Hund gesehen.", "ein", "einen"),
    ("Ich habe gestern ein Hund gesehen und die Haus war groß.", "ein", "einen"),
    ("Ich gehe heute nach hause.", "hause", "Hause"),
    ("Ich sehe den hund im Garten.", "hund", "Hund"),
];

#[test]
fn finds_mistakes() {
    let mut bad = vec![];
    for (t, word, fix) in WRONG {
        let v = check(t, &Options::default());
        let c: Vec<char> = t.chars().collect();
        if !v.iter().any(|i| c[i.start..i.start + i.len].iter().collect::<String>() == *word && i.fixes.iter().any(|f| f == fix)) {
            bad.push(format!("{t}\n  wanted {word} -> {fix}, got\n{}", show(t, &v)));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn leaves_correct_text_alone() {
    let mut bad = vec![];
    for t in include_str!("correct.txt").lines().filter(|l| !l.is_empty()) {
        let v = check(t, &Options::default());
        if !v.is_empty() { bad.push(format!("{t}\n{}", show(t, &v))); }
    }
    assert!(bad.is_empty(), "{} false alarms\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn positions_and_options() {
    let o = Options::default();
    // two languages, emoji and umlauts before the mistake: positions are characters
    let t = "Schöne Grüße 😀 aus Köln!\r\nI has a dog.\nDas ist schnel.";
    let c: Vec<char> = t.chars().collect();
    let got: Vec<String> = check(t, &o).iter().map(|i| c[i.start..i.start + i.len].iter().collect()).collect();
    assert_eq!(got, ["has", "schnel"], "{}", show(t, &check(t, &o)));
    let casual = Options { casual: true, ..o.clone() };
    assert!(check("i think it works now", &casual).is_empty());
    assert!(!check("i think it works now", &o).is_empty());
    let words = Options { words: vec!["Schnel".into()], ..o.clone() };
    assert!(check("Das Auto ist schnel.", &words).is_empty());
    assert!(check("Das Auto ist schnel.", &Options { german: false, ..o.clone() }).is_empty());
    assert!(check("Je suis allé au marché avec mes parents hier matin.", &o).is_empty());
    for t in ["", " ", "\n\n", "😀", "...", "a", "\u{2028}x", "ß", "’", "I", "( ", "ein", "ein Hund"] { check(t, &o); }
}

#[test]
fn german_files_missing() {
    let mut e = Engine::new("/nowhere");
    let v = e.check("Das Auto ist schnel.\nI has a dog.", &Options::default());
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0].start, 23);
}

#[test]
fn sharp_s_comes_first() {
    for (t, fix) in [("Das Haus war gros.", "groß"), ("Die Strasse ist nass.", "Straße")] {
        let v = check(t, &Options::default());
        assert!(v.len() == 1 && v[0].fixes[0] == fix, "{t}\n{}", show(t, &v));
    }
}
