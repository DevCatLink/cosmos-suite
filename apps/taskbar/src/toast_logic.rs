//! Pure decisions about Windows' toasts, kept free of Windows calls so they can be unit-tested on
//! any machine (`rustc --test src/toast_logic.rs`).

/// Which of Windows' notification windows a title belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Banner, Center }

/// Windows names its toast window "New notification" and the flyout "Notification Center", in the
/// display language. Only exact, known titles count: a window we can't name is left alone (Quick
/// Settings lives in the same process), so in another language Windows' own simply stays.
const BANNER: [&str; 24] = [
    "New notification", "Neue Benachrichtigung", "Nouvelle notification", "Nueva notificación", "Notificación nueva",
    "Nuova notifica", "Nieuwe melding", "Nowe powiadomienie", "Nova notificação", "Ny meddelelse", "Nytt meddelande",
    "Ny avisering", "Ny varsling", "Uusi ilmoitus", "Nové oznámení", "Nové oznámenie", "Új értesítés", "Yeni bildirim",
    "Новое уведомление", "Нове сповіщення", "新しい通知", "新通知", "새 알림", "Notificare nouă",
];
const CENTER: [&str; 9] = [
    "Notification Center", "Notification Centre", "Action center", "Action Center", "Benachrichtigungscenter",
    "Info-Center", "Benachrichtigungszentrum", "Centre de notifications", "Centro de notificaciones",
];

pub fn kind_of(title: &str) -> Option<Kind> {
    if BANNER.contains(&title) { return Some(Kind::Banner); }
    CENTER.contains(&title).then_some(Kind::Center)
}

/// Win+N: swallowed (Windows would open its own center) and turned into ours.
/// `win`: a Win key is really down; `other`: Ctrl, Alt or Shift is down too; `taken`: we swallowed
/// the last N press and its release hasn't come yet. Returns (swallow, open ours, new `taken`).
pub fn win_n(down: bool, win: bool, other: bool, injected: bool, game: bool, taken: bool) -> (bool, bool, bool) {
    if injected { return (false, false, taken); }
    if !down { return (taken, false, false); }
    if !win || other || game { return (false, false, false); }
    (true, !taken, true) // an auto-repeat is swallowed without opening again
}

/// The value of `name` in the start tag `tag`, with XML entities decoded.
fn attr(tag: &str, name: &str) -> Option<String> {
    let b = tag.as_bytes();
    let mut i = tag.find(|c: char| c.is_whitespace())?;
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() { i += 1; }
        let eq = i + tag.get(i..)?.find('=')?;
        let key = tag[i..eq].trim();
        let mut q = eq + 1;
        while q < b.len() && b[q].is_ascii_whitespace() { q += 1; }
        let quote = *b.get(q)?;
        if quote != b'"' && quote != b'\'' { return None; }
        let end = q + 1 + tag.get(q + 1..)?.find(quote as char)?;
        if key == name { return Some(unescape(&tag[q + 1..end])); }
        i = end + 1;
    }
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let done = rest.find(';').filter(|e| *e <= 10).and_then(|e| {
            let c = match &rest[1..e] {
                "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'',
                n => char::from_u32(if let Some(h) = n.strip_prefix("#x").or(n.strip_prefix("#X")) { u32::from_str_radix(h, 16).ok()? } else { n.strip_prefix('#')?.parse().ok()? })?,
            };
            Some((c, e))
        });
        match done { Some((c, e)) => { out.push(c); rest = &rest[e + 1..]; } None => { out.push('&'); rest = &rest[1..]; } }
    }
    out.push_str(rest);
    out
}

/// The link a click on this toast opens: only when the toast asks for protocol activation, and
/// only a real URI (never a file, a drive path or a script, which Windows wouldn't open either).
pub fn launch_link(xml: &str) -> Option<String> {
    let start = xml.find("<toast")?;
    let rest = &xml[start..];
    // the end of the start tag, not a '>' inside a quoted value
    let mut quote = None;
    let end = rest.char_indices().find(|&(_, c)| match quote {
        Some(q) => { if c == q { quote = None; } false }
        None if c == '"' || c == '\'' => { quote = Some(c); false }
        None => c == '>',
    })?.0;
    let tag = rest[..end].trim_end_matches('/');
    if !attr(tag, "activationType")?.eq_ignore_ascii_case("protocol") { return None; }
    let link = attr(tag, "launch")?;
    let (scheme, tail) = link.split_once(':')?;
    let ok = scheme.len() > 1 && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) && !tail.is_empty()
        && !["file", "javascript", "vbscript", "data", "shell"].contains(&scheme.to_ascii_lowercase().as_str())
        && !link.chars().any(char::is_control);
    ok.then_some(link)
}

/// Does this toast's XML carry the shown title and text? (Finds the clicked one among an app's.)
pub fn is_toast(xml: &str, title: &str, text: &str) -> bool {
    let x = unescape(xml);
    (!title.is_empty() || !text.is_empty()) && x.contains(title) && text.lines().all(|l| x.contains(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(kind_of("New notification"), Some(Kind::Banner));
        assert_eq!(kind_of("Benachrichtigungscenter"), Some(Kind::Center));
        for t in ["", "Quick settings", "Schnelleinstellungen", "Start", "Notification"] { assert_eq!(kind_of(t), None); }
    }

    #[test]
    fn win_n_opens_once_and_swallows_its_release() {
        assert_eq!(win_n(true, true, false, false, false, false), (true, true, true));
        assert_eq!(win_n(true, true, false, false, false, true), (true, false, true));
        // Win may already be up when N comes up
        assert_eq!(win_n(false, false, false, false, false, true), (true, false, false));
    }

    #[test]
    fn other_n_keys_pass() {
        assert_eq!(win_n(true, false, false, false, false, false), (false, false, false)); // plain N
        assert_eq!(win_n(false, false, false, false, false, false), (false, false, false));
        assert_eq!(win_n(true, true, true, false, false, false), (false, false, false)); // Win+Ctrl+N
        assert_eq!(win_n(true, true, false, true, false, false), (false, false, false)); // injected
        assert_eq!(win_n(true, true, false, false, true, false), (false, false, false)); // game
        assert_eq!(win_n(true, false, false, false, false, true), (false, false, false)); // missed release
    }

    #[test]
    fn protocol_links() {
        let x = r#"<?xml version="1.0"?><toast launch="galaxymessenger:open?chat=a&amp;b=1" activationType="protocol"><visual/></toast>"#;
        assert_eq!(launch_link(x).as_deref(), Some("galaxymessenger:open?chat=a&b=1"));
        assert_eq!(launch_link("<toast scenario='x > y' activationType = 'protocol' launch='https://a.b/'>").as_deref(), Some("https://a.b/"));
        assert_eq!(launch_link(r#"<toast launch="action=open"><visual/></toast>"#), None);
        assert_eq!(launch_link(r#"<toast launch="x:1" activationType="foreground">"#), None);
        assert_eq!(launch_link("<toast>"), None);
        assert_eq!(launch_link("nothing"), None);
        // an action's own link is not the toast's
        assert_eq!(launch_link(r#"<toast><actions><action activationType="protocol" arguments="a:b"/></actions></toast>"#), None);
    }

    #[test]
    fn unsafe_links_are_refused() {
        for l in ["file:///C:/x.exe", "C:\\x.exe", "\\\\srv\\x", "javascript:1", "shell:startup", "x", "ab:", "a&#10;b:c"] {
            assert_eq!(launch_link(&format!(r#"<toast activationType="protocol" launch="{l}">"#)), None, "{l}");
        }
    }

    #[test]
    fn finds_the_clicked_toast() {
        let x = "<toast><visual><text>Tom &amp; Ada</text><text>Hi\u{e4}</text></visual></toast>";
        assert!(is_toast(x, "Tom & Ada", "Hi\u{e4}"));
        assert!(!is_toast(x, "Tom", "Bye"));
        assert!(!is_toast(x, "", ""));
    }

    #[test]
    fn entities() {
        assert_eq!(unescape("a&#x41;&#66;&bogus;&"), "aAB&bogus;&");
    }
}
