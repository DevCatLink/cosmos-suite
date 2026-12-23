//! Finds links, e-mail addresses, phone numbers and dates in recognized text, so they become
//! tappable chips. Hand-written scanners (no regex crate): OCR text is short and this stays small.
//! Dates understand German and English forms (21.12.2026, 2026-12-21, 21. Dezember 2026,
//! December 21, 2026) with an optional time (14:30, 2:30 pm).
//! No dependencies, so the tests run on the build machine: `rustc --test src/detect.rs`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Url, Email, Phone, Date }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date { pub y: i32, pub m: u32, pub d: u32, pub time: Option<(u32, u32)> }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entity {
    pub kind: Kind,
    /// What the chip shows (as found in the text).
    pub label: String,
    /// What the action uses: a URL, an address, digits, or the ISO date.
    pub value: String,
    pub date: Option<Date>,
}

/// `today` = (year, month, day), used when a date has no year.
pub fn detect(text: &str, today: (i32, u32, u32)) -> Vec<Entity> {
    let mut out: Vec<Entity> = Vec::new();
    let push = |e: Entity, out: &mut Vec<Entity>| {
        if !out.iter().any(|o| o.kind == e.kind && o.value == e.value) { out.push(e); }
    };
    for raw in text.split_whitespace() {
        let tok = trim_token(raw);
        if tok.is_empty() { continue; }
        if let Some(e) = email(tok) { push(e, &mut out); } else if let Some(e) = url(tok) { push(e, &mut out); }
    }
    for e in phones(text) { push(e, &mut out); }
    for e in dates(text, today) { push(e, &mut out); }
    out
}

fn trim_token(t: &str) -> &str {
    t.trim_start_matches(['(', '[', '{', '<', '"', '\'', '„', '“', '«', '‚'])
        .trim_end_matches([')', ']', '}', '>', '"', '\'', '.', ',', ';', ':', '!', '?', '“', '”', '»', '‘'])
}

const TLDS: &[&str] = &[
    "com", "net", "org", "de", "io", "ai", "app", "dev", "eu", "uk", "co", "at", "ch", "fr", "it", "es", "nl", "be", "pl",
    "se", "no", "dk", "fi", "info", "biz", "me", "tv", "gg", "xyz", "online", "site", "shop", "store", "blog", "news",
    "edu", "gov", "us", "ca", "au", "jp", "cn", "ru", "in", "br", "page", "link", "cloud", "tech", "gle", "ly", "to",
];

fn is_host(h: &str) -> bool {
    let labels: Vec<&str> = h.split('.').collect();
    if labels.len() < 2 { return false; }
    if labels.iter().any(|l| l.is_empty() || !l.chars().all(|c| c.is_alphanumeric() || c == '-')) { return false; }
    let tld = labels.last().unwrap().to_lowercase();
    tld.chars().all(|c| c.is_ascii_alphabetic()) && tld.len() >= 2
}

fn email(t: &str) -> Option<Entity> {
    let (local, domain) = t.rsplit_once('@')?;
    if local.is_empty() || local.contains('@') { return None; }
    if !local.chars().all(|c| c.is_alphanumeric() || "._%+-".contains(c)) { return None; }
    if !is_host(domain) { return None; }
    Some(Entity { kind: Kind::Email, label: t.into(), value: t.into(), date: None })
}

fn url(t: &str) -> Option<Entity> {
    let lower = t.to_lowercase();
    let value = if lower.starts_with("http://") || lower.starts_with("https://") {
        if t.len() <= 8 { return None; }
        t.to_string()
    } else {
        if t.contains('@') { return None; }
        let host = t.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.split(':').next().unwrap_or("");
        if !is_host(host) { return None; }
        let tld = host.rsplit('.').next().unwrap().to_lowercase();
        if !lower.starts_with("www.") && !TLDS.contains(&tld.as_str()) { return None; }
        format!("https://{t}")
    };
    Some(Entity { kind: Kind::Url, label: t.into(), value, date: None })
}

fn phones(text: &str) -> Vec<Entity> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let starts = (c == '+' || c == '(' || c.is_ascii_digit()) && (i == 0 || !chars[i - 1].is_alphanumeric());
        if !starts { i += 1; continue; }
        let mut j = i;
        while j < chars.len() && (chars[j].is_ascii_digit() || " -/().+".contains(chars[j])) {
            if chars[j] == '+' && j != i { break; }
            j += 1;
        }
        // the run must not continue into a word ("12 Monate" is fine, "123abc" is not a number)
        let mut end = j;
        while end > i && !chars[end - 1].is_ascii_digit() { end -= 1; }
        let s: String = chars[i..end].iter().collect();
        let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        let first = s.chars().next().unwrap_or(' ');
        let ok_len = (7..=15).contains(&digits.len());
        let shaped = first == '+' || first == '(' || first == '0' || us_shape(&s);
        let date_like = s.contains('.') && first != '+';
        let followed_by_word = j < chars.len() && chars[j].is_alphabetic() && end == j;
        if ok_len && shaped && !date_like && !followed_by_word {
            let value = if first == '+' { format!("+{digits}") } else { digits };
            out.push(Entity { kind: Kind::Phone, label: s.trim().to_string(), value, date: None });
            i = end.max(i + 1);
        } else {
            i = j.max(i + 1);
        }
    }
    out
}

/// 555-123-4567 / 555 123 4567
fn us_shape(s: &str) -> bool {
    let parts: Vec<&str> = s.split(['-', ' ', '.']).filter(|p| !p.is_empty()).collect();
    parts.len() == 3 && parts[0].len() == 3 && parts[1].len() == 3 && parts[2].len() == 4
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
}

fn month_from(word: &str) -> Option<u32> {
    let w = word.trim_end_matches(['.', ',']).to_lowercase();
    const NAMES: [&[&str]; 12] = [
        &["januar", "january", "jan", "jänner"],
        &["februar", "february", "feb"],
        &["märz", "maerz", "march", "mär", "mar", "mrz"],
        &["april", "apr"],
        &["mai", "may"],
        &["juni", "june", "jun"],
        &["juli", "july", "jul"],
        &["august", "aug"],
        &["september", "sept", "sep"],
        &["oktober", "october", "okt", "oct"],
        &["november", "nov"],
        &["dezember", "december", "dez", "dec"],
    ];
    NAMES.iter().position(|names| names.contains(&w.as_str())).map(|i| i as u32 + 1)
}

fn days_in(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// The day after (for an all-day event's end).
pub fn next_day(d: Date) -> Date {
    if d.d < days_in(d.y, d.m) { return Date { d: d.d + 1, ..d }; }
    if d.m < 12 { Date { m: d.m + 1, d: 1, ..d } } else { Date { y: d.y + 1, m: 1, d: 1, ..d } }
}

fn valid(y: i32, m: u32, d: u32) -> bool { (1..=12).contains(&m) && d >= 1 && d <= days_in(y, m) && (1900..=2200).contains(&y) }

/// A date without a year means its next occurrence.
fn year_for(m: u32, d: u32, today: (i32, u32, u32)) -> i32 {
    if (m, d) < (today.1, today.2) { today.0 + 1 } else { today.0 }
}

struct Tok { s: String, start: usize, end: usize }

/// Words, numbers and single punctuation marks, with char offsets.
fn tokens(chars: &[char]) -> Vec<Tok> {
    let mut v = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() { i += 1; continue; }
        let start = i;
        if c.is_ascii_digit() {
            while i < chars.len() && chars[i].is_ascii_digit() { i += 1; }
        } else if c.is_alphabetic() {
            while i < chars.len() && chars[i].is_alphabetic() { i += 1; }
        } else {
            i += 1;
        }
        v.push(Tok { s: chars[start..i].iter().collect(), start, end: i });
    }
    v
}

fn num(t: Option<&Tok>) -> Option<u32> {
    let t = t?;
    if t.s.chars().all(|c| c.is_ascii_digit()) { t.s.parse().ok() } else { None }
}

fn year_of(t: &Tok) -> Option<i32> {
    let n: i32 = t.s.parse().ok()?;
    match t.s.len() { 4 => Some(n), 2 => Some(2000 + n), _ => None }
}

fn dates(text: &str, today: (i32, u32, u32)) -> Vec<Entity> {
    let chars: Vec<char> = text.chars().collect();
    let toks = tokens(&chars);
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if let Some((date, last)) = date_at(&toks, i, today) {
            let (time, end) = time_after(&chars, toks[last].end);
            let date = Date { time, ..date };
            let label: String = chars[toks[i].start..end].iter().collect();
            let value = format!("{:04}-{:02}-{:02}", date.y, date.m, date.d);
            out.push(Entity { kind: Kind::Date, label: label.trim().to_string(), value, date: Some(date) });
            i = last + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// Tries every date form starting at token `i`; returns the date and its last token.
fn date_at(t: &[Tok], i: usize, today: (i32, u32, u32)) -> Option<(Date, usize)> {
    let adjacent = |a: usize, b: usize| t.get(a).zip(t.get(b)).is_some_and(|(x, y)| x.end == y.start);
    let tok = |k: usize| t.get(k);
    let is = |k: usize, s: &str| tok(k).is_some_and(|x| x.s == s);
    // numeric: a SEP b SEP c (no spaces inside)
    if let (Some(a), Some(b)) = (num(tok(i)), num(tok(i + 2))) {
        let sep = tok(i + 1).map(|x| x.s.clone()).unwrap_or_default();
        if ["." , "/", "-"].contains(&sep.as_str()) && adjacent(i, i + 1) && adjacent(i + 1, i + 2) {
            if is(i + 3, &sep) && adjacent(i + 2, i + 3) && num(tok(i + 4)).is_some() && adjacent(i + 3, i + 4) {
                let (ta, tc) = (&t[i], &t[i + 4]);
                let c = num(tok(i + 4)).unwrap();
                let (y, m, d) = if ta.s.len() == 4 {
                    (a as i32, b, c)
                } else {
                    let y = year_of(tc)?;
                    if sep == "/" && a <= 12 && b > 12 { (y, a, b) } else { (y, b, a) }
                };
                if (ta.s.len() <= 2 || ta.s.len() == 4) && valid(y, m, d) { return Some((Date { y, m, d, time: None }, i + 4)); }
            } else if sep == "." && is(i + 3, ".") && adjacent(i + 2, i + 3) && t[i].s.len() <= 2 && t[i + 2].s.len() <= 2 {
                // German short form "21.12." (no year): the next occurrence
                let y = year_for(b, a, today);
                if valid(y, b, a) && !tok(i + 4).is_some_and(|x| adjacent(i + 3, i + 4) && x.s.chars().all(|c| c.is_ascii_digit())) {
                    return Some((Date { y, m: b, d: a, time: None }, i + 3));
                }
            }
        }
    }
    // "21. Dezember 2026", "21 December 2026", "21. Dez."
    if let Some(d) = num(tok(i)).filter(|_| t[i].s.len() <= 2) {
        let mut k = i + 1;
        if is(k, ".") { k += 1; }
        if let Some(m) = tok(k).and_then(|x| month_from(&x.s)) {
            let mut last = k;
            if is(last + 1, ".") { last += 1; }
            let (y, last) = match tok(last + 1).and_then(year_of).filter(|_| t[last + 1].s.len() == 4) {
                Some(y) => (y, last + 1),
                None => (year_for(m, d, today), last),
            };
            if valid(y, m, d) { return Some((Date { y, m, d, time: None }, last)); }
        }
    }
    // "December 21, 2026", "Dec 21st 2026"
    if let Some(m) = tok(i).and_then(|x| month_from(&x.s)) {
        let mut k = i + 1;
        if is(k, ".") { k += 1; }
        if let Some(d) = num(tok(k)).filter(|_| t[k].s.len() <= 2) {
            let mut last = k;
            if tok(last + 1).is_some_and(|x| ["st", "nd", "rd", "th"].contains(&x.s.as_str()) && adjacent(last, last + 1)) { last += 1; }
            if is(last + 1, ",") { last += 1; }
            let (y, last) = match tok(last + 1).and_then(year_of).filter(|_| t[last + 1].s.len() == 4) {
                Some(y) => (y, last + 1),
                None => (year_for(m, d, today), if is(last, ",") { last - 1 } else { last }),
            };
            if valid(y, m, d) { return Some((Date { y, m, d, time: None }, last)); }
        }
    }
    None
}

/// A time shortly after a date ("um 14:30 Uhr", ", 2:30 pm", "at 9:00"). Returns it and where the
/// label ends.
fn time_after(chars: &[char], from: usize) -> (Option<(u32, u32)>, usize) {
    let window: String = chars[from..(from + 16).min(chars.len())].iter().collect();
    let w: Vec<char> = window.chars().collect();
    // only short connector words may sit between the date and the time
    let mut i = 0;
    while i < w.len() && !w[i].is_ascii_digit() {
        if w[i] == '\n' { return (None, from); }
        i += 1;
    }
    let between: String = w[..i].iter().collect::<String>().to_lowercase();
    let between = between.trim_matches(|c: char| c.is_whitespace() || c == ',' || c == '-' || c == '–' || c == '|');
    if !["", "um", "at", "ab", "from", "von"].contains(&between) { return (None, from); }
    let digits = |s: usize| { let mut e = s; while e < w.len() && w[e].is_ascii_digit() { e += 1; } e };
    let h_end = digits(i);
    if h_end - i == 0 || h_end - i > 2 || w.get(h_end) != Some(&':') { return (None, from); }
    let m_end = digits(h_end + 1);
    if m_end - (h_end + 1) != 2 { return (None, from); }
    let mut h: u32 = w[i..h_end].iter().collect::<String>().parse().unwrap_or(99);
    let m: u32 = w[h_end + 1..m_end].iter().collect::<String>().parse().unwrap_or(99);
    let mut end = m_end;
    let rest: String = w[m_end..].iter().collect::<String>().to_lowercase();
    let rest_trim = rest.trim_start();
    // in characters, not bytes: OCR may put a no-break space (2 bytes) before "Uhr"
    let skipped = rest.chars().take_while(|c| c.is_whitespace()).count();
    for (suffix, pm) in [("p.m.", Some(true)), ("pm", Some(true)), ("a.m.", Some(false)), ("am", Some(false)), ("uhr", None)] {
        if rest_trim.starts_with(suffix) {
            if pm == Some(true) && h < 12 { h += 12; }
            if pm == Some(false) && h == 12 { h = 0; }
            end = m_end + skipped + suffix.chars().count();
            break;
        }
    }
    if h > 23 || m > 59 { return (None, from); }
    (Some((h, m)), from + end)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TODAY: (i32, u32, u32) = (2026, 12, 21);

    fn kinds(t: &str) -> Vec<(Kind, String)> { detect(t, TODAY).into_iter().map(|e| (e.kind, e.value)).collect() }

    #[test]
    fn links_and_mail() {
        assert_eq!(kinds("Visit https://samsung.com/de/ now"), vec![(Kind::Url, "https://samsung.com/de/".into())]);
        assert_eq!(kinds("see www.mediamarkt.de."), vec![(Kind::Url, "https://www.mediamarkt.de".into())]);
        assert_eq!(kinds("github.com/rust-lang"), vec![(Kind::Url, "https://github.com/rust-lang".into())]);
        assert_eq!(kinds("mail name@example.de please"), vec![(Kind::Email, "name@example.de".into())]);
        assert!(kinds("e.g. main.rs and readme.md v1.2.3").is_empty());
    }

    #[test]
    fn phones_found() {
        assert_eq!(kinds("Tel. +49 7726 123456"), vec![(Kind::Phone, "+497726123456".into())]);
        assert_eq!(kinds("Ruf an: 07721 / 12 34 56"), vec![(Kind::Phone, "07721123456".into())]);
        assert_eq!(kinds("(555) 123-4567"), vec![(Kind::Phone, "5551234567".into())]);
        assert!(kinds("Preis 1299 Euro, Artikel 2847163").is_empty());
    }

    #[test]
    fn no_break_space_before_uhr() {
        let d = detect("24.12.2026 um 14:30\u{a0}Uhr", TODAY);
        assert_eq!(d[0].label, "24.12.2026 um 14:30\u{a0}Uhr");
        assert_eq!(d[0].date.unwrap().time, Some((14, 30)));
    }

    /// OCR can return anything: no mix of fragments may panic.
    #[test]
    fn never_panics() {
        const PARTS: &[&str] = &["24.12.", "2026", "31", "Dez", "December", "14:30", "2:3", "pm", "Uhr", "um", "\u{a0}", "\u{3000}", " ", "\n", "-", "/", ".", ",", ":", "+49",
            "(", ")", "0", "99999999999999", "@", "a.de", "http://", "https://x", "www.", "İ", "ß", "日", "é", "٣", "²", "–"];
        let mut seed = 1u64;
        for _ in 0..200_000 {
            let mut s = String::new();
            for _ in 0..8 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                s.push_str(PARTS[(seed >> 33) as usize % PARTS.len()]);
            }
            detect(&s, TODAY);
        }
    }

    #[test]
    fn dates_found() {
        let d = detect("Termin am 24.12.2026 um 14:30 Uhr", TODAY);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].date, Some(Date { y: 2026, m: 12, d: 24, time: Some((14, 30)) }));
        assert_eq!(d[0].label, "24.12.2026 um 14:30 Uhr");
        let d = detect("2027-01-05", TODAY);
        assert_eq!(d[0].date.unwrap().m, 1);
        let d = detect("Lieferung: 3. Januar", TODAY);
        assert_eq!(d[0].date, Some(Date { y: 2027, m: 1, d: 3, time: None }));
        let d = detect("Sale ends December 31, 2026 at 11:59 pm", TODAY);
        assert_eq!(d[0].date, Some(Date { y: 2026, m: 12, d: 31, time: Some((23, 59)) }));
        let d = detect("am 01.02. geht es los", TODAY);
        assert_eq!(d[0].date, Some(Date { y: 2027, m: 2, d: 1, time: None }));
        assert!(detect("version 31.13.2026 and 99.99", TODAY).is_empty());
        assert_eq!(next_day(Date { y: 2026, m: 12, d: 31, time: None }), Date { y: 2027, m: 1, d: 1, time: None });
    }
}
