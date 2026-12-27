//! Looks for words inside all saved chats.
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::local::store::Store;

/// The most chats that are shown.
const MOST: usize = 100;

/// For comparing: small letters, and exactly one for each of the text's.
fn fold(s: &str) -> String { s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect() }

/// The place in a text as the list shows it: before the match, the match, after it.
fn place(text: &str, folded: &str, at: usize, len: usize) -> [String; 3] {
    let (from, n) = (folded[..at].chars().count(), folded[at..at + len].chars().count());
    let text: Vec<char> = text.chars().collect();
    // begins with a whole word, if there is one near
    let far = from.saturating_sub(24);
    let start = if far == 0 { 0 } else { (far..from).find(|&i| text[i - 1].is_whitespace()).unwrap_or(far) };
    // without the signs for bold text, headings and code
    let part = |c: &[char]| { let mut s = String::new(); for &c in c { if c.is_whitespace() { if !s.ends_with(' ') { s.push(' '); } } else if !matches!(c, '*' | '`' | '#') { s.push(c); } } s };
    let end = text.len().min(from + n + 80);
    let before = part(&text[start..from]);
    [if start > 0 { format!("…{before}") } else { before }, part(&text[from..from + n]), part(&text[from + n..end]) + if end < text.len() { "…" } else { "" }]
}

/// Where in a chat all the words are. None: a word is missing. `Some(None)`: only the title has them.
#[allow(clippy::type_complexity)]
fn look(title: &str, items: &[Value], words: &[&str], phrase: &str) -> Option<Option<(usize, [String; 3])>> {
    let title = fold(title);
    let mut open: Vec<&str> = words.iter().copied().filter(|w| !title.contains(w)).collect();
    let mut best: Option<((usize, bool), usize, String)> = None;
    for (i, item) in items.iter().enumerate().filter(|(_, i)| i["k"] == "user" || i["k"] == "ai") {
        let t = fold(item["text"].as_str().unwrap_or(""));
        let n = words.iter().filter(|w| t.contains(**w)).count();
        if n == 0 { continue; }
        open.retain(|w| !t.contains(w));
        let worth = (n, t.contains(phrase));
        // of two that are worth the same, the newer one
        if best.as_ref().is_none_or(|b| worth >= b.0) { best = Some((worth, i, t)); }
    }
    if !open.is_empty() { return None; }
    Some(best.map(|((_, whole), i, t)| {
        let (at, len) = if whole { (t.find(phrase).unwrap_or(0), phrase.len()) } else { words.iter().filter_map(|w| Some((t.find(w)?, w.len()))).min().unwrap_or((0, 0)) };
        (i, place(items[i]["text"].as_str().unwrap_or(""), &t, at, len))
    }))
}

/// The chats that contain all words, the newest first. `project` empty: all chats. `over`: nobody waits for it any more.
pub fn chats(s: &mut Store, text: &str, project: &str, over: impl Fn() -> bool) -> Vec<Value> {
    let phrase = fold(&text.split_whitespace().collect::<Vec<_>>().join(" "));
    let words: Vec<&str> = phrase.split(' ').filter(|w| !w.is_empty()).take(12).collect();
    let mut out = vec![];
    if words.is_empty() { return out; }
    for h in s.living("chat") {
        if over() || out.len() == MOST { break; }
        if !project.is_empty() && h.project != project { continue; }
        let Some(r) = s.alive("chat", &h.id) else { continue };
        let Some(found) = look(&h.title, r.body["items"].as_array().map_or(&[][..], |a| a), &words, &phrase) else { continue };
        let (i, place) = found.map_or((Value::Null, Value::Null), |(i, p)| (i.into(), json!(p)));
        out.push(json!({ "id": h.id, "title": h.title, "project": h.project, "changed": h.changed, "i": i, "place": place }));
    }
    out
}

/// The same with the user's store. It stays, so that only the first search has to look at every file twice.
pub fn everywhere(text: &str, project: &str, over: impl Fn() -> bool) -> Option<Vec<Value>> {
    static STORE: Mutex<Option<Store>> = Mutex::new(None);
    let mut s = STORE.lock().unwrap_or_else(|e| e.into_inner());
    if over() { return None; }
    let l = chats(s.get_or_insert_with(Store::open), text, project, &over);
    (!over()).then_some(l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::store::tests::{chat, temp};

    #[test]
    fn finds_what_was_said() {
        let mut s = temp("find");
        for (t, said) in [("Trip", &["Where is the best café in Zürich?", "nothing"][..]), ("Other", &["Zürich is big", "a **Café**, best of\nZÜRICH and more", "bye"]), ("Zürich", &["hello"]), ("None", &["İ is a letter, zurich"])] { s.put(&mut chat(t, said)).unwrap(); std::thread::sleep(std::time::Duration::from_millis(3)); }
        let f = |s: &mut Store, t: &str| chats(s, t, "", || false);
        let l = f(&mut s, "zürich");
        assert_eq!(l.iter().map(|h| h["title"].as_str().unwrap()).collect::<Vec<_>>(), ["Zürich", "Other", "Trip"]);
        // only in the title, then the newest of two places
        assert!(l[0]["i"].is_null() && l[1]["i"] == 1);
        assert_eq!(l[1]["place"], json!(["a Café, best of ", "ZÜRICH", " and more"]));
        // all words, anywhere in the chat; the message with most of them counts
        let l = f(&mut s, "  BEST   café ");
        assert_eq!((l.len(), &l[1]["i"], &l[1]["place"][1]), (2, &json!(0), &json!("best café")));
        assert_eq!((f(&mut s, "trip nothing").len(), f(&mut s, "trip bye").len(), f(&mut s, " ").len()), (1, 0, 0));
        assert_eq!(f(&mut s, "letter")[0]["place"][0], "İ is a ");
        assert!(chats(&mut s, "zürich", "p1", || false).is_empty() && chats(&mut s, "zürich", "", || true).is_empty());
        let long = format!("{}needle{}", "word ".repeat(50), " tail".repeat(50));
        s.put(&mut chat("Long", &[&long])).unwrap();
        let l = f(&mut s, "needle");
        assert!(l[0]["place"][0] == "…word word word word " && l[0]["place"][2].as_str().unwrap().ends_with('…'), "{}", l[0]);
        std::fs::remove_dir_all(s.dir()).unwrap();
    }

    #[test]
    fn many_chats() {
        let mut s = temp("many");
        let text = "The quick brown fox jumps over the lazy dog. ".repeat(40);
        for i in 0..300 { let mut c = chat(&format!("Chat {i}"), &[&*text; 20]); if i == 7 { c.body["items"][3]["text"] = "Here is a Zebra".into(); } std::fs::write(s.dir().join(format!("chat-{}.json", c.id)), serde_json::to_vec(&c).unwrap()).unwrap(); }
        for _ in 0..2 { let t = std::time::Instant::now(); let l = chats(&mut s, "zebra", "", || false); println!("300 chats, 11 MB: {:?}", t.elapsed()); assert!(l.len() == 1 && l[0]["i"] == 3); }
        std::fs::remove_dir_all(s.dir()).unwrap();
    }
}
