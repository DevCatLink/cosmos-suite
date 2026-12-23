//! Phone notifications -> laptop. Opt-in, per-app, banking/2FA apps excluded by default.
//! Battery rules: only changed notifications are sent (content hash per key), bursts are batched
//! for 500 ms, and an app's icon travels at most once per connection.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use galaxy_link_proto::{Msg, NotifActionDef};
use linkshared::Settings;
use serde::Deserialize;

pub const BATCH: Duration = Duration::from_millis(500);

/// What the NotificationListenerService hands over (see NotifListener.java).
#[derive(Debug, Clone, Deserialize)]
pub struct NotifIn {
    pub key: String,
    pub pkg: String,
    pub app: String,
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub actions: Vec<NotifActionDef>,
    #[serde(default)]
    pub when_ms: Option<i64>,
    /// Android Notification.category ("msg", "call", "alarm" …).
    #[serde(default)]
    pub category: Option<String>,
    /// Cosmos Link 1.4: the app icon's key (package:versionCode:hash) and Notification.color.
    #[serde(default)]
    pub icon_key: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
}

/// Package-name fragments of banking, payment and authenticator apps: never forwarded unless the
/// user explicitly allows the app. Over-matching is fine (it is only a default).
const SENSITIVE: &[&str] = &[
    "bank", "sparkasse", "volksbank", "raiffeisen", "commerzbank", "postbank", "deutschebank", "db.pbc", "comdirect",
    "consorsbank", "dkb", ".ing.", "de.ing", "n26", "paypal", "revolut", "wise", "klarna", "traderepublic", "scalable",
    "bunq", "vivid", "c24", "finanz", "wallet", "pay", "authenticator", "authy", "2fa", "otp", "mfa", "secur", "auth",
    "vault", "password", "bitwarden", "1password", "lastpass", "keepass", "coinbase", "binance", "kraken", "crypto",
    "samsung.android.spay", "com.osp.app.signin",
];

pub fn is_sensitive_pkg(pkg: &str) -> bool {
    let p = pkg.to_ascii_lowercase();
    SENSITIVE.iter().any(|s| p.contains(s))
}

/// Verification codes in the text of any app (SMS "Your code is 123456") are not forwarded.
pub fn looks_like_code(title: &str, text: &str) -> bool {
    let t = format!("{title} {text}").to_lowercase();
    // Whole words only ("tan" must not match "important"); German prefixes for Bestätigungscode etc.
    let keyword = t.split(|c: char| !c.is_alphanumeric()).any(|w| {
        matches!(w, "code" | "codes" | "tan" | "otp" | "pin" | "passcode" | "verification" | "verify" | "sicherheitscode")
            || w.starts_with("bestätigung") || w.starts_with("einmal") || w.ends_with("code")
    });
    let mut run = 0;
    let mut has_digits = false;
    for c in t.chars() {
        if c.is_ascii_digit() { run += 1; if (4..=8).contains(&run) { has_digits = true; } } else { run = 0; }
    }
    keyword && has_digits
}

pub fn forwarded(s: &Settings, pkg: &str) -> bool {
    if s.notif_excluded.iter().any(|p| p == pkg) { return false; }
    !is_sensitive_pkg(pkg) || s.notif_allowed.iter().any(|p| p == pkg)
}

#[derive(Default)]
pub struct Notifs {
    /// key -> hash of what the laptop has.
    sent: HashMap<String, u64>,
    /// Pending changes in the current batch (key -> message and the app's icon if needed).
    pending: Vec<(String, Msg, Option<Vec<u8>>)>,
    pub deadline: Option<Instant>,
    /// (package, icon hash) the laptop got on this connection.
    icons: HashSet<(String, u64)>,
    pub batched: u64,
    /// Icons the laptop may ask for (`app_icon_req`): key -> (package, label, PNG). Kept across
    /// connections, at most 64.
    store: HashMap<String, (String, String, Vec<u8>)>,
}

fn hash_of<T: Hash>(v: &T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

impl Notifs {
    /// A new connection: the laptop starts empty.
    pub fn reset(&mut self) { *self = Notifs { batched: self.batched, store: std::mem::take(&mut self.store), ..Default::default() } }

    /// Remember an app icon for `app_icon_req`.
    pub fn keep_icon(&mut self, key: &str, pkg: &str, label: &str, png: Vec<u8>) {
        if self.store.len() >= 64 && !self.store.contains_key(key) {
            if let Some(k) = self.store.keys().next().cloned() { self.store.remove(&k); }
        }
        self.store.insert(key.to_string(), (pkg.to_string(), label.to_string(), png));
    }

    /// The icons the laptop asked for, as `app_icon` messages with their PNG payloads.
    pub fn icons_for(&self, keys: &[String]) -> Vec<(Msg, Vec<u8>)> {
        keys.iter().filter_map(|k| self.store.get(k).map(|(pkg, label, png)| {
            (Msg::AppIcon { key: k.clone(), pkg: pkg.clone(), label: label.clone(), len: png.len() as u64 }, png.clone())
        })).collect()
    }

    pub fn posted(&mut self, n: NotifIn, icon: Option<Vec<u8>>) {
        let acts: Vec<(&str, &str, bool)> = n.actions.iter().map(|a| (a.id.as_str(), a.title.as_str(), a.reply)).collect();
        let h = hash_of(&(&n.title, &n.text, &acts, &n.app, &n.category));
        if self.sent.get(&n.key) == Some(&h) { return; }
        self.sent.insert(n.key.clone(), h);
        if let (Some(k), Some(png)) = (&n.icon_key, &icon) { self.keep_icon(k, &n.pkg, &n.app, png.clone()); }
        // the icon travels with the first notification of an app per connection (1.3 laptops
        // show it from there); 1.4 laptops cache it by `icon_key` and ask for missing ones
        let icon = icon.filter(|png| self.icons.insert((n.pkg.clone(), hash_of(png))));
        let msg = Msg::Notif {
            key: n.key.clone(), app: n.app, title: n.title, text: n.text,
            len: icon.as_ref().map(|i| i.len() as u64), actions: n.actions, when_ms: n.when_ms, category: n.category,
            pkg: Some(n.pkg), icon_key: n.icon_key, color: n.color.filter(|c| *c != 0),
        };
        self.queue(n.key, msg, icon);
    }

    pub fn removed(&mut self, key: &str) {
        if self.sent.remove(key).is_some() {
            self.queue(key.to_string(), Msg::NotifDismiss { key: key.to_string() }, None);
        }
    }

    fn queue(&mut self, key: String, msg: Msg, icon: Option<Vec<u8>>) {
        // A newer state of the same notification replaces the queued one (keep an icon it carried).
        if let Some(i) = self.pending.iter().position(|(k, _, _)| *k == key) {
            let (_, _, old_icon) = self.pending.remove(i);
            self.batched += 1;
            let icon = icon.or(old_icon);
            let msg = match (msg, &icon) {
                (Msg::Notif { key, app, title, text, actions, when_ms, category, pkg, icon_key, color, .. }, Some(i)) =>
                    Msg::Notif { key, app, title, text, len: Some(i.len() as u64), actions, when_ms, category, pkg, icon_key, color },
                (Msg::NotifDismiss { key }, _) => Msg::NotifDismiss { key },
                (m, _) => m,
            };
            let icon = if matches!(msg, Msg::Notif { .. }) { icon } else { None };
            self.pending.push((key, msg, icon));
        } else {
            self.pending.push((key, msg, icon));
        }
        self.deadline.get_or_insert_with(|| Instant::now() + BATCH);
    }

    /// The batch is due: messages to send, in order.
    pub fn take(&mut self) -> Vec<(Msg, Vec<u8>)> {
        self.deadline = None;
        self.pending.drain(..).map(|(_, m, i)| (m, i.unwrap_or_default())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(key: &str, text: &str) -> NotifIn {
        NotifIn { key: key.into(), pkg: "com.whatsapp".into(), app: "WhatsApp".into(), title: "Mia".into(), text: text.into(), actions: vec![], when_ms: None, category: None, icon_key: None, color: None }
    }

    #[test]
    fn diff_batch_and_icon_once() {
        let mut s = Notifs::default();
        s.posted(n("a", "hi"), Some(vec![1, 2, 3]));
        s.posted(n("a", "hi"), Some(vec![1, 2, 3])); // unchanged: dropped
        s.posted(n("a", "hi again"), Some(vec![1, 2, 3])); // replaces queued, keeps icon
        s.posted(n("b", "yo"), Some(vec![1, 2, 3])); // same app icon: not resent
        let out = s.take();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].1, vec![1, 2, 3]);
        assert!(matches!(&out[0].0, Msg::Notif { text, len: Some(3), .. } if text == "hi again"));
        assert!(out[1].1.is_empty());
        assert!(matches!(&out[1].0, Msg::Notif { len: None, .. }));
        s.removed("a");
        s.removed("zzz"); // never sent: nothing to dismiss
        assert_eq!(s.take().len(), 1);
    }

    #[test]
    fn sensitive_defaults() {
        assert!(is_sensitive_pkg("com.starfinanz.smob.android.sfinanzstatus"));
        assert!(is_sensitive_pkg("de.dkb.portalapp"));
        assert!(is_sensitive_pkg("com.google.android.apps.authenticator2"));
        assert!(!is_sensitive_pkg("com.whatsapp"));
        let mut s = Settings::default();
        assert!(!forwarded(&s, "com.paypal.android.p2pmobile"));
        s.notif_allowed.push("com.paypal.android.p2pmobile".into());
        assert!(forwarded(&s, "com.paypal.android.p2pmobile"));
        s.notif_excluded.push("com.whatsapp".into());
        assert!(!forwarded(&s, "com.whatsapp"));
        assert!(looks_like_code("Google", "G-482913 is your verification code"));
        assert!(!looks_like_code("Mia", "See you at 1930"));
    }
}
