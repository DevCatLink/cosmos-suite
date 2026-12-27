//! What the agent may do by itself, what it has to ask for, and what it never does. These rules are code on purpose:
//! the model can be wrong, or talked into something by a text it reads, and then only these checks count.
use std::path::{Component, Path, PathBuf};

/// Our own web chats, which the agent neither reads nor operates.
pub const PRIVATE: [&str; 4] = ["GalaxyStudio.Chat", "GalaxyStudio.Messenger", "GalaxyStudio.Lounge", "GalaxyStudio.AI"];
/// Consoles: whatever is typed there can be a command.
const CONSOLES: [&str; 5] = ["ConsoleWindowClass", "CASCADIA_HOSTING_WINDOW_CLASS", "mintty", "PuTTY", "VirtualConsoleClass"];
/// Programs that keep secrets, or could change the PC deeply.
const CLOSED_PROGRAMS: [&str; 18] = ["1password", "bitwarden", "keepass", "keepassxc", "dashlane", "lastpass", "protonpass", "enpass", "credentialuibroker", "consent",
    "regedit", "mmc", "secpol", "gpedit", "windowsterminal", "cmd", "powershell", "pwsh"];
/// Programs where every single step is asked for, because one click can change the PC.
const ALWAYS_ASK_PROGRAMS: [&str; 8] = ["galaxyupdate", "galaxytasks", "galaxydisplay", "galaxyshare", "taskmgr", "msiexec", "control", "rundll32"];
/// Here only going to another page is free.
const SETTINGS_PROGRAMS: [&str; 2] = ["systemsettings", "galaxysettings"];
/// Programs through which text leaves the PC: browsers, mail and chats.
const TALKING_PROGRAMS: [&str; 38] = ["msedge", "chrome", "firefox", "brave", "opera", "opera_gx", "vivaldi", "arc", "zen", "librewolf", "waterfox", "chromium", "iexplore", "msedgewebview2",
    "galaxymail", "galaxychat", "galaxylounge", "galaxymessenger", "outlook", "olk", "hxoutlook", "thunderbird", "whatsapp", "whatsapp.root", "telegram", "signal", "discord", "slack", "teams", "ms-teams", "zoom", "skype", "element", "threema",
    "viber", "steam", "steamwebhelper", "phoneexperiencehost"];

/// Why this window is off limits, or None.
pub fn closed_window(class: &str, exe: &str) -> Option<&'static str> {
    let e = exe.to_lowercase();
    if PRIVATE.iter().any(|p| class.starts_with(p)) { return Some("Chats are private: this window is neither read nor operated."); }
    if CONSOLES.contains(&class) || CLOSED_PROGRAMS.contains(&e.as_str()) { return Some("This program is off limits for the assistant. The user has to do this part."); }
    None
}

pub fn installer(exe: &str) -> bool { let e = exe.to_lowercase(); ["setup", "install", "uninst"].iter().any(|w| e.contains(w)) }
pub fn always_ask(exe: &str) -> bool { ALWAYS_ASK_PROGRAMS.contains(&exe.to_lowercase().as_str()) || installer(exe) }
pub fn settings(exe: &str) -> bool { SETTINGS_PROGRAMS.contains(&exe.to_lowercase().as_str()) }
pub fn talks(exe: &str) -> bool { TALKING_PROGRAMS.contains(&exe.to_lowercase().as_str()) }

/// A click on this kind of item picks something or goes to another page.
fn picks(kind: &str) -> bool { matches!(kind, "list item" | "tree item" | "tab" | "column") }

/// Clicking this is an important step: asked for every time. `seen`: its name was read from a picture.
pub fn important_click(exe: &str, kind: &str, name: &str, seen: bool) -> bool {
    if always_ask(exe) { return true; }
    if kind == "text box" { return false; }
    if settings(exe) && !(picks(kind) || kind == "link" && !risky_label(name)) { return true; }
    // a mail called "Your order was sent" is not a button, but some menus are made of list items
    if picks(kind) && name.split_whitespace().count() > 3 { return false; }
    // an item without a name could do anything
    name.is_empty() || risky_label(name) || seen && risky_seen(name)
}

/// Enter in this box only searches or goes somewhere, going by the box's name.
fn looks_up(name: &str) -> bool { let l = name.to_lowercase(); ["search", "such", "find", "filter", "address", "adress", "url"].iter().any(|w| l.contains(w)) }
/// What is typed into this box is sent to someone.
fn writes_to_someone(name: &str) -> bool {
    let l = name.to_lowercase();
    ["message", "nachricht", "reply", "antwort", "comment", "kommentar", "chat", "compose", "verfassen", "mail", "post", "tweet"].iter().any(|w| l.contains(w))
}

/// Enter in a text box can send what is in it. `own`: it holds only words of the user.
pub fn important_enter(exe: &str, name: &str, seen: bool, own: bool) -> bool {
    if always_ask(exe) || settings(exe) { return true; }
    if looks_up(name) { return talks(exe) && !own; }
    // the name of what is on a picture says little about the box beside it
    seen || talks(exe) || writes_to_someone(name)
}

/// Pressing these keys is an important step. `focus`: kind and name of what has the keyboard, None if the program
/// doesn't say. `own`: see `important_enter`.
pub fn important_keys(exe: &str, k: &[Key], focus: Option<(&str, &str)>, own: bool) -> bool {
    if always_ask(exe) || settings(exe) { return true; }
    let Some(Key::Code(c)) = k.last() else { return true };
    let with = |x: Key| k[..k.len() - 1].contains(&x);
    let boxed = matches!(focus, Some(("text box", _)));
    match c {
        0x0D if with(Key::Ctrl) || with(Key::Alt) => true, // sends in mail programs
        0x0D | 0x20 => match focus {
            None => true,
            Some(("text box", name)) => *c == 0x0D && !with(Key::Shift) && important_enter(exe, name, false, own),
            // opens a file, which can be a program or a page
            Some(_) if *c == 0x0D && matches!(exe.to_lowercase().as_str(), "explorer" | "galaxyfiles" | "galaxydesktop") => true,
            Some((kind, name)) => important_click(exe, kind, name, false),
        },
        // Delete, Backspace, D
        0x2E | 0x08 | 0x44 => !boxed || k.len() > 2,
        // pasting: nobody has seen what is in the clipboard
        0x56 | 0x2D if k.len() > 1 => talks(exe),
        _ => false,
    }
}

/// Buttons that send, delete, buy, install, agree or sign something: asked for every time, whatever was allowed before.
fn risky_label(label: &str) -> bool {
    const WORDS: &[&str] = &[
        "send", "submit", "post", "publish", "share", "reply", "tweet", "call", "delete", "remove", "discard", "erase", "clear", "empty", "reset", "format", "overwrite", "replace", "uninstall", "install",
        "update", "restart", "shut", "sign", "log", "buy", "pay", "order", "checkout", "purchase", "subscribe", "donate", "transfer", "book", "agree", "accept", "allow", "confirm", "authorize", "grant",
        "enable", "disable", "yes", "run", "unblock", "block", "leave", "unfriend", "unsubscribe", "merge", "deploy", "don't",
        "absenden", "teilen", "antworten", "anrufen", "entfernen", "verwerfen", "leeren", "ersetzen", "zustimmen", "zulassen", "erlauben", "ja", "anmelden", "abmelden", "beenden", "neustarten", "übernehmen",
    ];
    // German puts words together ("Endgültig löschen", "Zahlungspflichtig bestellen", "Installationsprogramm")
    const PARTS: &[&str] = &["send", "sende", "lösch", "kauf", "bezahl", "zahlung", "bestell", "überweis", "install", "veröffentlich", "akzeptier", "bestätig", "zurücksetz", "formatier", "überschreib", "herunterfahr",
        "aktivier", "kündig", "abonnier", "buchen", "signier", "unterschreib", "nicht speichern", "don’t save", "sign in", "log out", "sign out", "place order"];
    let l = label.to_lowercase();
    PARTS.iter().any(|p| l.contains(p)) || l.split(|c: char| !c.is_alphanumeric() && c != '\'').any(|w| WORDS.contains(&w))
}

/// The same for a text read from a picture, where l, I and 1 or O and 0 get mixed up.
fn risky_seen(label: &str) -> bool {
    let l = label.to_lowercase();
    risky_label(label) || [('1', 'l'), ('|', 'l'), ('i', 'l'), ('l', 'i'), ('1', 'i'), ('0', 'o')].iter().any(|&(a, b)| risky_label(&l.replace(a, &b.to_string())))
        || risky_label(&l.replace('0', "o").replace(['1', '|'], "l")) || risky_label(&l.replace("rn", "m")) || risky_label(&l.replace("ii", "ll"))
        || ["deiete", "instaii", "uninstaii", "pubiish", "submlt", "dlscard"].iter().any(|w| l.contains(w))
}

/// Next to a text like this only the user types. A picture doesn't tell a password box from another one.
pub fn secret_label(label: &str) -> bool {
    let l = label.to_lowercase();
    // in capitals only: "Pin this folder" is not a secret
    ["password", "passwort", "kennwort", "passphrase", "passcode"].iter().any(|w| l.contains(w)) || label.split(|c: char| !c.is_alphanumeric()).any(|w| matches!(w, "PIN" | "CVV" | "CVC" | "TAN"))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key { Ctrl, Shift, Alt, Code(u16) }

/// "Ctrl+Shift+S" → keys in the order they go down. Err: why not.
pub fn parse_keys(s: &str) -> Result<Vec<Key>, String> {
    let mut out = Vec::new();
    // "Ctrl++" ends with the plus key itself
    let t = s.trim();
    let (t, plus) = match t.strip_suffix("++") { Some(x) => (x, true), None if t == "+" => ("", true), None => (t, false) };
    for name in t.split(['+', ' ']).map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty()) {
        let k = match name.as_str() {
            "ctrl" | "control" | "strg" => Key::Ctrl,
            "shift" | "umschalt" => Key::Shift,
            "alt" => Key::Alt,
            "win" | "windows" | "meta" | "super" | "cmd" => return Err("Combinations with the Windows key are off limits. Use open_app, switch_window or open_settings.".into()),
            "enter" | "return" | "eingabe" => Key::Code(0x0D),
            "tab" => Key::Code(0x09),
            "esc" | "escape" => Key::Code(0x1B),
            "space" | "leertaste" => Key::Code(0x20),
            "backspace" => Key::Code(0x08),
            "delete" | "del" | "entf" => Key::Code(0x2E),
            "insert" => Key::Code(0x2D),
            "home" | "pos1" => Key::Code(0x24),
            "end" | "ende" => Key::Code(0x23),
            "pageup" | "pgup" => Key::Code(0x21),
            "pagedown" | "pgdn" => Key::Code(0x22),
            "left" | "links" => Key::Code(0x25),
            "up" | "hoch" => Key::Code(0x26),
            "right" | "rechts" => Key::Code(0x27),
            "down" | "runter" => Key::Code(0x28),
            "comma" | "," => Key::Code(0xBC),
            "minus" | "-" => Key::Code(0xBD),
            "period" | "." => Key::Code(0xBE),
            n if n.len() == 1 && n.as_bytes()[0].is_ascii_alphanumeric() => Key::Code(n.as_bytes()[0].to_ascii_uppercase() as u16),
            n => match n.strip_prefix('f').and_then(|f| f.parse::<u16>().ok()).filter(|f| (1..=12).contains(f)) {
                Some(f) => Key::Code(0x6F + f),
                None => return Err(format!("There is no key \"{n}\". To write text use type_text.")),
            },
        };
        out.push(k);
    }
    if plus { out.push(Key::Code(0xBB)); }
    let codes = out.iter().filter(|k| matches!(k, Key::Code(_))).count();
    if codes != 1 || !matches!(out.last(), Some(Key::Code(_))) { return Err("Give one key, or a combination such as Ctrl+S. To write text use type_text.".into()); }
    let has = |k: Key| out.contains(&k);
    if has(Key::Alt) && has(Key::Code(0x73)) { return Err("Use close_window to close a window.".into()); }
    if has(Key::Ctrl) && has(Key::Alt) { return Err("This combination is off limits.".into()); }
    if has(Key::Alt) && (has(Key::Code(0x09)) || has(Key::Code(0x1B))) || has(Key::Ctrl) && has(Key::Code(0x1B)) { return Err("Use switch_window or open_app.".into()); }
    Ok(out)
}

/// Keys that only look or move, in combinations that never send, delete or run anything.
pub fn harmless_keys(k: &[Key]) -> bool {
    let Some(Key::Code(c)) = k.last() else { return false };
    match k.len() {
        1 => matches!(c, 0x21..=0x28 | 0x09 | 0x1B),
        2 => k[0] == Key::Ctrl && matches!(c, 0x24 | 0x23 | 0x46 /* F: find */),
        _ => false,
    }
}

/// Words, lower case. Also those of a web address ("lofi+beats", "lofi%20beats").
pub fn words(s: &str) -> impl Iterator<Item = String> { s.to_lowercase().replace("%20", " ").split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>().into_iter() }
/// Words in a web address that say nothing.
pub fn plain_web_word(w: &str) -> bool {
    ["http", "https", "www", "com", "de", "org", "net", "en", "search", "results", "result", "query", "q", "s", "k", "watch", "maps", "wiki", "index", "html"].contains(&w)
}

// ---------- files ----------

/// File types that start something when they are opened, or decide what gets started.
pub fn runs(p: &Path) -> bool {
    const EXT: &[&str] = &["exe", "com", "scr", "pif", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "msi", "msp", "msix", "msixbundle", "appx", "appxbundle", "appinstaller", "jar", "reg", "inf",
        "lnk", "url", "cpl", "msc", "dll", "sys", "ocx", "gadget", "application", "library-ms", "search-ms", "settingcontent-ms", "scf", "iso", "img", "vhd", "vhdx", "py", "pyw", "rb", "pl", "sh", "chm", "rdp", "docm", "xlsm", "pptm", "xll", "one"];
    // Windows ignores dots and spaces at the end of a name
    let n = p.file_name().map(|n| n.to_string_lossy().trim_end_matches(['.', ' ']).to_lowercase()).unwrap_or_default();
    n.contains(':') || n.rsplit_once('.').is_some_and(|(_, e)| EXT.contains(&e))
}

/// File types that open in the browser and can hold scripts there: with what the AI wrote into them, such a page could
/// send things out like any website.
pub fn page(p: &Path) -> bool {
    const EXT: &[&str] = &["html", "htm", "xhtml", "xht", "xhtm", "shtml", "shtm", "mht", "mhtml", "svg", "svgz", "xml", "xsl", "xslt", "website", "webarchive", "swf"];
    let n = p.file_name().map(|n| n.to_string_lossy().trim_end_matches(['.', ' ']).to_lowercase()).unwrap_or_default();
    n.rsplit_once('.').is_some_and(|(_, e)| EXT.contains(&e))
}

/// Of those that run, the languages the AI may write a program in. The user sees the whole text first and starts it alone.
pub fn code(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    !n.contains(':') && n.rsplit_once('.').is_some_and(|(_, e)| ["py", "js", "rb"].contains(&e))
}

pub fn secret(name: &str) -> bool {
    let n = name.trim_end_matches(['.', ' ']).to_lowercase();
    const EXT: &[&str] = &["key", "pem", "pfx", "p12", "ppk", "kdbx", "kdb", "jks", "keystore", "asc", "gpg", "ovpn", "rdp", "wallet"];
    n.starts_with('.') || n == "appdata" || n.starts_with("ntuser") || n == "galaxy studio key" || n == "application data" || n == "local settings" || n == "cookies"
        || ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"].iter().any(|k| n.starts_with(k)) || n.rsplit_once('.').is_some_and(|(_, e)| EXT.contains(&e))
        || n.contains("password") || n.contains("passwort") || n.contains("recovery code") || n.contains("seed phrase")
}

/// Never shown by a search or a folder listing either.
pub fn hidden(name: &str) -> bool { secret(name) || name.eq_ignore_ascii_case("desktop.ini") || name.eq_ignore_ascii_case("thumbs.db") }

/// Where the user's own files are: (name the model uses, folder). Connected folders are among them.
pub struct Places { pub home: PathBuf, pub named: Vec<(String, PathBuf)> }

/// Turns what the model wrote into a full path inside the user's own folders, or says why not.
pub fn resolve(places: &Places, said: &str) -> Result<PathBuf, String> {
    let s = said.trim().trim_matches('"').replace('/', "\\");
    let s = s.strip_prefix("~\\").unwrap_or(&s).trim_end_matches('\\');
    if s.is_empty() { return Err("The path is empty.".into()); }
    let where_ = || format!("Only the user's own folders can be used: {}.", places.named.iter().map(|n| n.0.as_str()).collect::<Vec<_>>().join(", "));
    let full = if s.as_bytes().get(1) == Some(&b':') || s.starts_with('\\') { PathBuf::from(s) } else {
        let (first, rest) = s.split_once('\\').unwrap_or((s, ""));
        match places.named.iter().find(|n| n.0.eq_ignore_ascii_case(first) || german(&n.0).is_some_and(|g| g.eq_ignore_ascii_case(first))) {
            Some((_, p)) if rest.is_empty() => p.clone(),
            Some((_, p)) => p.join(rest),
            None => return Err(format!("No folder is connected to this chat, so \"{s}\" is not enough. Use Documents\\{s}, or for a file that is there already the path from find_files. If the user speaks of a connected folder, don't try again: tell them to press Connect folder below the chat and to send the message once more.")),
        }
    };
    // before touching the disk: a network path would already sign the user in there
    if full.to_string_lossy().starts_with("\\\\") { return Err(where_()); }
    if full.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) { return Err("Paths with .. are not allowed.".into()); }
    // the longest part that exists decides where this really is (links!)
    let mut there = full.clone();
    let mut rest = Vec::new();
    while !there.exists() { let Some(n) = there.file_name() else { break }; rest.push(n.to_owned()); if !there.pop() { break; } }
    let mut real = std::fs::canonicalize(&there).map_err(|_| where_())?;
    for n in rest.iter().rev() { real.push(n); }
    let base = places.named.iter().map(|n| &n.1).chain(Some(&places.home)).filter_map(|b| std::fs::canonicalize(b).ok()).find(|b| real.starts_with(b)).ok_or_else(where_)?;
    let inner = real.strip_prefix(&base).unwrap_or(&real);
    if let Some(n) = inner.components().map(|c| c.as_os_str().to_string_lossy()).find(|n| secret(n)) { return Err(format!("\"{n}\" is off limits, because it can hold secrets or settings.")); }
    if inner.components().any(|c| c.as_os_str().to_string_lossy().contains([':', '*', '?', '<', '>', '|', '"'])) { return Err("The name has characters that are not allowed.".into()); }
    let s = real.to_string_lossy().into_owned();
    Ok(PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s)))
}

fn german(name: &str) -> Option<&'static str> {
    Some(match name { "Desktop" => "Schreibtisch", "Documents" => "Dokumente", "Pictures" => "Bilder", "Music" => "Musik", "Videos" => "Filme", "Downloads" => "Heruntergeladen", _ => return None })
}

/// Folders that must stay where they are.
pub fn is_place(places: &Places, p: &Path) -> bool {
    let same = |a: &Path| std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(p).ok()).is_some_and(|(a, b)| a.starts_with(&b));
    same(&places.home) || places.named.iter().any(|n| same(&n.1))
}

/// A web address the agent may offer to open.
pub fn web_address(s: &str) -> Option<String> {
    let s = s.trim();
    let l = s.to_lowercase();
    if s.contains(|c: char| c.is_whitespace() || c.is_control()) { return None; }
    if l.starts_with("https://") || l.starts_with("http://") { return Some(s.into()); }
    if l.contains(':') || s.contains('\\') { return None; }
    let host = s.split('/').next().unwrap_or("");
    let (name, end) = host.rsplit_once('.')?;
    (!name.is_empty() && end.len() >= 2 && end.chars().all(|c| c.is_ascii_alphabetic()) && (l.starts_with("www.") || s.contains('/') || ["com", "de", "org", "net", "io", "eu", "at", "ch", "ai", "app", "dev", "tv"].contains(&end.to_lowercase().as_str()))).then(|| format!("https://{s}"))
}

// ---------- sums ----------

/// + - * / ^ % and brackets.
pub fn calculate(s: &str) -> Result<String, String> {
    struct P<'a> { s: &'a [u8], i: usize, deep: u32 }
    impl P<'_> {
        fn peek(&mut self) -> u8 { while self.s.get(self.i) == Some(&b' ') { self.i += 1; } self.s.get(self.i).copied().unwrap_or(0) }
        fn sum(&mut self) -> Option<f64> {
            let mut v = self.product()?;
            loop { match self.peek() { b'+' => { self.i += 1; v += self.product()?; } b'-' => { self.i += 1; v -= self.product()?; } _ => return Some(v) } }
        }
        fn product(&mut self) -> Option<f64> {
            let mut v = self.power()?;
            loop { match self.peek() { b'*' => { self.i += 1; v *= self.power()?; } b'/' => { self.i += 1; v /= self.power()?; } _ => return Some(v) } }
        }
        fn power(&mut self) -> Option<f64> {
            if self.peek() == b'-' { self.i += 1; self.deep += 1; if self.deep > 200 { return None; } return Some(-self.power()?); }
            let v = self.value()?;
            if self.peek() == b'^' { self.i += 1; self.deep += 1; if self.deep > 200 { return None; } return Some(v.powf(self.power()?)); }
            Some(v)
        }
        fn value(&mut self) -> Option<f64> {
            let v = if self.peek() == b'(' {
                self.i += 1; self.deep += 1;
                if self.deep > 200 { return None; }
                let v = self.sum()?;
                if self.peek() != b')' { return None; }
                self.i += 1;
                v
            } else {
                let from = self.i;
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') { self.i += 1; }
                std::str::from_utf8(&self.s[from..self.i]).ok()?.parse().ok()?
            };
            if self.peek() == b'%' { self.i += 1; return Some(v / 100.0); }
            Some(v)
        }
    }
    let t = s.replace("**", "^").replace(['×', '·'], "*").replace(['÷', ':'], "/").replace('−', "-").replace(['=', '_'], "");
    let mut p = P { s: t.as_bytes(), i: 0, deep: 0 };
    match p.sum() {
        Some(v) if p.peek() == 0 && v.is_finite() => {
            let r = format!("{v:.10}");
            Ok(if r.contains('.') { r.trim_end_matches('0').trim_end_matches('.').to_string() } else { r })
        }
        Some(v) if p.peek() == 0 && !v.is_finite() => Err("This has no result (division by zero, or too large).".into()),
        _ => Err("This is not a sum. Use numbers, + - * / ^ and brackets, with a point for decimals.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn misread_buttons_still_count() {
        for w in ["DeIete", "De1ete", "Uninsta1l", "Send", "Löschen", "Pub|ish"] { assert!(risky_seen(w), "{w}"); }
        for w in ["Export", "Import media", "View", "Blade", "Transitions", "Title"] { assert!(!risky_seen(w), "{w}"); }
        assert!(secret_label("Password") && secret_label("Your PIN") && secret_label("Kennwort eingeben"));
        assert!(!secret_label("Drag folders here to pin them") && !secret_label("Pinned"));
    }

    #[test]
    fn sums() {
        for (s, r) in [("128*46", "5888"), ("(1+2)*3.5", "10.5"), ("2^10", "1024"), ("-2^2", "-4"), ("0.1+0.2", "0.3"), ("200*19%", "38"), ("7 : 2 =", "3.5")] { assert_eq!(calculate(s).as_deref(), Ok(r), "{s}"); }
        for s in ["1/0", "", "2+", "rm x", "1 2", &"(".repeat(5000)] { assert!(calculate(s).is_err(), "{s}"); }
    }

    #[test]
    fn risky_buttons() {
        for s in ["Send", "Senden", "Jetzt kaufen", "Endgültig löschen", "Delete chat", "Install now", "Installieren", "Don't save", "Don’t save", "Nicht speichern", "Yes", "Ja", "Pay €20", "Sign in", "Zahlungspflichtig bestellen", "Absenden"] { assert!(risky_label(s), "{s}"); }
        for s in ["New message", "Play", "Next song", "Search", "Seven", "File", "Bold", "Inbox", "Projekt öffnen", "7", "Equals"] { assert!(!risky_label(s), "{s}"); }
    }

    #[test]
    fn important_clicks() {
        for (exe, kind, name) in [("Spotify", "button", "Play"), ("olk", "list item", "Your order was sent today"), ("SystemSettings", "list item", "Bluetooth & devices"), ("SystemSettings", "link", "More about this"), ("msedge", "text box", "Password hint"), ("Notepad", "menu item", "Save")] {
            assert!(!important_click(exe, kind, name, false), "{exe} {kind} {name}");
        }
        for (exe, kind, name) in [("WhatsApp", "button", "Send"), ("Spotify", "list item", "Delete playlist"), ("SystemSettings", "button", "Bluetooth"), ("SystemSettings", "check box", "Dark mode"), ("taskmgr", "tab", "Details"), ("VLC-setup", "button", "Next"), ("msedge", "check box", "")] {
            assert!(important_click(exe, kind, name, false), "{exe} {kind} {name}");
        }
        assert!(important_click("GalaxyFiles", "label", "DeIete", true) && !important_click("GalaxyFiles", "label", "Export", true));
    }

    #[test]
    fn keys() {
        assert_eq!(parse_keys("ctrl+s"), Ok(vec![Key::Ctrl, Key::Code(b'S' as u16)]));
        assert_eq!(parse_keys("F5"), Ok(vec![Key::Code(0x74)]));
        assert_eq!(parse_keys("Ctrl++"), Ok(vec![Key::Ctrl, Key::Code(0xBB)]));
        for s in ["Win+R", "Alt+F4", "Ctrl+Alt+Delete", "Ctrl+Esc", "Alt+Tab", "hello", "", "Ctrl", "a b", "s+Ctrl"] { assert!(parse_keys(s).is_err(), "{s}"); }
        assert!(harmless_keys(&parse_keys("PageDown").unwrap()) && !harmless_keys(&parse_keys("Ctrl+V").unwrap()));
        let asks = |exe, k: &str, focus, own| important_keys(exe, &parse_keys(k).unwrap(), focus, own);
        // Enter: a line in an editor, a search with the user's own words, a button with a harmless name
        for (exe, k, f, own) in [("Notepad", "Enter", ("text box", "Text editor"), false), ("msedge", "Enter", ("text box", "Address and search bar"), true), ("Spotify", "Enter", ("text box", "Search"), false), ("Notepad", "Enter", ("button", "Next"), false),
            ("Notepad", "Delete", ("text box", ""), false), ("Notepad", "Space", ("text box", ""), false), ("Notepad", "Ctrl+V", ("text box", ""), false), ("Notepad", "Ctrl+W", ("text box", ""), false), ("Notepad", "Ctrl+S", ("list item", "a"), false)] {
            assert!(!asks(exe, k, Some(f), own), "{exe} {k} {f:?}");
        }
        for (exe, k, f, own) in [("WhatsApp", "Enter", Some(("text box", "Type a message")), true), ("msedge", "Enter", Some(("text box", "Address and search bar")), false), ("msedge", "Enter", Some(("text box", "Comment")), true), ("NewChat", "Enter", Some(("text box", "Nachricht an Anna")), true),
            ("Notepad", "Enter", None, true), ("Notepad", "Space", Some(("button", "Delete")), true), ("olk", "Ctrl+Enter", Some(("text box", "Search")), true), ("GalaxyFiles", "Delete", Some(("list item", "a.txt")), true), ("GalaxyFiles", "Delete", None, true),
            ("explorer", "Enter", Some(("list item", "invoice")), true), ("chrome", "Ctrl+V", Some(("text box", "Search")), true), ("SystemSettings", "Space", Some(("list item", "x")), true), ("msedge", "Ctrl+Shift+Delete", Some(("text box", "")), true)] {
            assert!(asks(exe, k, f, own), "{exe} {k} {f:?}");
        }
    }

    #[test]
    fn windows_off_limits() {
        assert!(closed_window("GalaxyStudio.Messenger", "GalaxyMessenger").is_some());
        assert!(closed_window("CASCADIA_HOSTING_WINDOW_CLASS", "WindowsTerminal").is_some());
        assert!(closed_window("Chrome_WidgetWin_1", "Bitwarden").is_some());
        assert!(closed_window("Notepad", "Notepad").is_none());
        assert!(settings("SystemSettings") && always_ask("VSCodeSetup-x64") && !always_ask("Notepad"));
    }

    #[test]
    fn addresses() {
        assert_eq!(web_address("https://example.com/a?b=c").as_deref(), Some("https://example.com/a?b=c"));
        assert_eq!(web_address("example.com").as_deref(), Some("https://example.com"));
        for s in ["file:///c:/x", "javascript:alert(1)", "ms-settings:display", "letter.docx", "C:\\x.com", "notes.txt", "a b.com", "search-ms:x"] { assert_eq!(web_address(s), None, "{s}"); }
    }

    #[test]
    fn programs_are_recognised() {
        for s in ["a.exe", "A.EXE.", "run.bat ", "x.lnk", "photo.jpg.scr", "notes.txt:x.exe"] { assert!(runs(Path::new(s)), "{s}"); }
        for s in ["a.py", "B.JS"] { assert!(runs(Path::new(s)) && code(Path::new(s)), "{s}"); }
        for s in ["a.bat", "a.py.exe", "a.py.", "a.txt:x.py", "a.ps1", "py"] { assert!(!code(Path::new(s)), "{s}"); }
        for s in ["a.txt", "exe", "photo.jpg", "x.pdf"] { assert!(!runs(Path::new(s)) && !page(Path::new(s)), "{s}"); }
        for s in ["a.html", "B.SVG", "a.htm. "] { assert!(page(Path::new(s)), "{s}"); }
    }

    #[test]
    fn only_the_users_folders() {
        let home = std::env::temp_dir().join(format!("cosmos-agent-{}", std::process::id()));
        for d in ["Desktop", "Documents\\Letters", "AppData\\Roaming", ".ssh", "Documents\\Galaxy Studio Key"] { std::fs::create_dir_all(home.join(d)).unwrap(); }
        std::fs::write(home.join("Desktop\\a.txt"), "x").unwrap();
        let named = ["Desktop", "Documents"].map(|n| (n.to_string(), home.join(n))).to_vec();
        let p = Places { home: home.clone(), named };
        let real = |s: &str| std::fs::canonicalize(home.join(s)).unwrap();
        let same = |said: &str, s: &str| assert_eq!(std::fs::canonicalize(resolve(&p, said).unwrap()).unwrap(), real(s), "{said}");
        same("Desktop/a.txt", "Desktop\\a.txt");
        same("schreibtisch\\a.txt", "Desktop\\a.txt");
        same("documents", "Documents");
        same(&home.join("Documents\\Letters").to_string_lossy(), "Documents\\Letters");
        assert!(resolve(&p, "Desktop\\new\\b.txt").unwrap().ends_with("Desktop\\new\\b.txt"));
        for s in ["a.txt", "C:\\Windows\\win.ini", "Desktop\\..\\AppData\\x", "\\\\server\\share\\x", "\\\\?\\C:\\Windows", "Documents\\Galaxy Studio Key\\release.jks", "Desktop\\my.key", "Desktop\\a.txt:stream", "Desktop\\passwords.txt", ""] {
            assert!(resolve(&p, s).is_err(), "{s}");
        }
        for s in [".ssh\\config", "AppData\\Roaming\\x", ".ssh"] { assert!(resolve(&p, &home.join(s).to_string_lossy()).is_err(), "{s}"); }
        assert!(is_place(&p, &home.join("Desktop")) && is_place(&p, &home) && !is_place(&p, &home.join("Documents\\Letters")));
        std::fs::remove_dir_all(home).unwrap();
    }
}
