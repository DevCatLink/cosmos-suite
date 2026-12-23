//! What the widget looks like: an Adaptive Card for Windows' small widget size, filled from
//! `now.json` (written by the taskbar, see its `lockbar.rs`).

use serde_json::{Value, json};

/// Windows fills in the `${…}` parts from `data`.
pub fn template() -> String {
    json!({
        "type": "AdaptiveCard",
        "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
        "version": "1.5",
        "backgroundImage": { "url": "${back}", "fillMode": "Cover" },
        "verticalContentAlignment": "Center",
        "body": [
            { "type": "ColumnSet", "columns": [
                { "type": "Column", "width": "auto", "$when": "${cover != ''}", "verticalContentAlignment": "Center",
                  "items": [{ "type": "Image", "url": "${cover}", "width": "56px", "height": "56px", "altText": "Cover" }] },
                { "type": "Column", "width": "stretch", "verticalContentAlignment": "Center", "items": [
                    { "type": "TextBlock", "text": "${title}", "color": "Light", "weight": "Bolder", "size": "Medium", "wrap": false },
                    { "type": "TextBlock", "text": "${text}", "$when": "${text != ''}", "color": "Light", "spacing": "None", "wrap": false }
                ] }
            ] },
            { "type": "Image", "$when": "${bar != ''}", "url": "${bar}", "size": "Stretch", "altText": "${text}" }
        ]
    }).to_string()
}

/// The data for `template()`. Without a running taskbar only the empty look is left.
pub fn data(now: Option<&Value>, taskbar_runs: bool) -> String {
    let get = |k: &str| now.filter(|_| taskbar_runs).and_then(|n| n[k].as_str()).unwrap_or("");
    let title = match get("title") { "" => "Nothing playing", t => t };
    json!({ "title": plain(title), "text": plain(get("text")), "cover": picture(get("cover")), "bar": picture(get("bar")),
        "back": match picture(get("back")) { "" => EMPTY, b => b } }).to_string()
}

/// One dark grey pixel.
pub const EMPTY: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMwMjIDAAEiAI+cKpahAAAAAElFTkSuQmCC";

/// Only pictures that are in the data itself; nothing is ever loaded from the internet.
fn picture(s: &str) -> &str { if s.starts_with("data:image/png;base64,") { s } else { "" } }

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

    #[test]
    fn filled_in() {
        let now = json!({ "title": "*Star* [x]", "text": "Artist", "cover": "https://example.org/a.png", "bar": "", "back": "data:image/png;base64,AA" });
        let d: Value = serde_json::from_str(&data(Some(&now), true)).unwrap();
        assert_eq!((d["title"].as_str(), d["text"].as_str(), d["cover"].as_str(), d["back"].as_str()), (Some("\\*Star\\* \\[x\\]"), Some("Artist"), Some(""), Some("data:image/png;base64,AA")));
        for d in [data(Some(&now), false), data(None, true)] {
            let d: Value = serde_json::from_str(&d).unwrap();
            assert_eq!((d["title"].as_str(), d["text"].as_str(), d["back"].as_str()), (Some("Nothing playing"), Some(""), Some(EMPTY)));
        }
        assert!(serde_json::from_str::<Value>(&template()).is_ok());
    }
}
