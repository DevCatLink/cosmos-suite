//! What the widget looks like: an Adaptive Card that holds only the drawn pill (pill.rs), filled
//! from `now.json` (written by the taskbar, see its `lockbar.rs`).

use serde_json::{Value, json};

/// Windows fills in the `${…}` parts from `data`. The card has no background and no header of its
/// own, so around the pill there is only what Windows itself draws.
pub fn template() -> String {
    json!({
        "type": "AdaptiveCard",
        "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
        "version": "1.6",
        "header": null,
        "verticalContentAlignment": "Center",
        "body": [
            { "type": "Image", "$when": "${pill != ''}", "url": "${pill}", "size": "Stretch", "horizontalAlignment": "Center", "altText": "${words}" },
            // the picture couldn't be drawn
            { "type": "TextBlock", "$when": "${plain != ''}", "text": "${plain}", "color": "Light", "wrap": true },
            { "type": "Image", "$when": "${pill == '' && plain == ''}", "url": CLEAR, "width": "1px", "height": "1px", "altText": "" }
        ]
    }).to_string()
}

/// What the taskbar shows right now; None: nothing is going on, or no taskbar runs.
pub fn busy(now: Option<&Value>, taskbar_runs: bool) -> Option<&Value> {
    now.filter(|n| taskbar_runs && !matches!(n["title"].as_str().unwrap_or(""), "" | "Nothing playing"))
}

/// The data for `template()`; `pill`: the drawn picture as a PNG file, None if that failed.
pub fn data(busy: Option<&Value>, pill: Option<&[u8]>) -> String {
    let get = |k: &str| busy.and_then(|n| n[k].as_str()).unwrap_or("");
    let words = [get("title"), get("text")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" \u{b7} ");
    let url = pill.map(|p| format!("data:image/png;base64,{}", crate::pill::base64(p))).unwrap_or_default();
    json!({ "pill": url, "words": words, "plain": if pill.is_none() { plain(&words) } else { String::new() } }).to_string()
}

/// One see-through pixel.
const CLEAR: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/// Card texts understand Markdown: a song called "*Star*" must stay as it is.
fn plain(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars().take(200) {
        match c {
            '*' | '_' | '[' | ']' | '\\' | '`' | '#' => { o.push('\\'); o.push(c); }
            c if c.is_control() => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: String) -> Value { serde_json::from_str(&s).unwrap() }

    #[test]
    fn filled_in() {
        let now = json!({ "title": "*Star* [x]", "text": "Artist", "cover": "", "bar": "", "back": "" });
        let d = read(data(busy(Some(&now), true), Some(b"Man")));
        assert_eq!((d["pill"].as_str(), d["words"].as_str(), d["plain"].as_str()), (Some("data:image/png;base64,TWFu"), Some("*Star* [x] \u{b7} Artist"), Some("")));
        let d = read(data(busy(Some(&now), true), None));
        assert_eq!((d["pill"].as_str(), d["plain"].as_str()), (Some(""), Some("\\*Star\\* \\[x\\] \u{b7} Artist")));
        assert!(serde_json::from_str::<Value>(&template()).is_ok());
    }

    #[test]
    fn empty_when_nothing_is_going_on() {
        let song = json!({ "title": "Song", "text": "Artist" });
        let none = json!({ "title": "Nothing playing", "text": "" });
        assert!(busy(Some(&song), true).is_some());
        for b in [busy(Some(&song), false), busy(Some(&none), true), busy(None, true)] {
            assert!(b.is_none());
            assert_eq!(read(data(b, None)), json!({ "pill": "", "words": "", "plain": "" }));
        }
    }
}
