//! Accounts (stored in settings.json without secrets), provider presets and the shared
//! "connect and sign in" helpers used by every worker thread.

use serde::{Deserialize, Serialize};

use super::imap::Imap;
use super::net::Security;
use super::smtp;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum AuthKind { #[default] Password }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub id: String,
    /// Your name as shown to recipients.
    pub name: String,
    pub email: String,
    /// Preset key ("gmail", "outlook", …) — decides folder quirks.
    pub provider: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_sec: Security,
    pub imap_user: String,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_sec: Security,
    /// Empty = same as `imap_user`.
    pub smtp_user: String,
    pub auth: AuthKind,
    pub signature: String,
    /// Avatar / unified-inbox colour.
    pub color: [u8; 3],
    /// The provider files sent mail into "Sent" by itself (Gmail, Outlook, Yahoo): don't append a copy.
    pub server_saves_sent: bool,
    pub notify: bool,
    pub enabled: bool,
}

impl Default for Account {
    fn default() -> Self {
        Account {
            id: String::new(), name: String::new(), email: String::new(), provider: "other".into(),
            imap_host: String::new(), imap_port: 993, imap_sec: Security::Tls, imap_user: String::new(),
            smtp_host: String::new(), smtp_port: 465, smtp_sec: Security::Tls, smtp_user: String::new(),
            auth: AuthKind::Password, signature: String::new(), color: [0x3E, 0x91, 0xFF],
            server_saves_sent: false, notify: true, enabled: true,
        }
    }
}

pub struct Preset {
    pub key: &'static str,
    pub label: &'static str,
    pub domains: &'static [&'static str],
    pub imap: (&'static str, u16, Security),
    pub smtp: (&'static str, u16, Security),
    pub saves_sent: bool,
    /// IMAP user name is the part before @ (iCloud).
    pub local_part_user: bool,
    pub app_password_url: &'static str,
    pub help: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset { key: "gmail", label: "Gmail", domains: &["gmail.com", "googlemail.com"],
        imap: ("imap.gmail.com", 993, Security::Tls), smtp: ("smtp.gmail.com", 465, Security::Tls), saves_sent: true,
        local_part_user: false, app_password_url: "https://myaccount.google.com/apppasswords",
        help: "Gmail: turn on 2-Step Verification, then create an app password (16 letters) and paste it here." },
    Preset { key: "outlook", label: "Outlook.com / Microsoft 365", domains: &["outlook.com", "hotmail.com", "live.com", "msn.com", "outlook.de", "hotmail.de", "live.de"],
        imap: ("outlook.office365.com", 993, Security::Tls), smtp: ("smtp-mail.outlook.com", 587, Security::StartTls), saves_sent: true,
        local_part_user: false, app_password_url: "https://account.live.com/proofs/AppPassword",
        help: "Outlook.com accounts with an app password (two-step verification on) work here; many personal Outlook.com accounts only allow Microsoft sign-in, which the phone app doesn't do yet. Work/school Microsoft 365 accounts may still allow an app password if the admin enabled IMAP." },
    Preset { key: "gmx", label: "GMX", domains: &["gmx.de", "gmx.net", "gmx.at", "gmx.ch", "gmx.com"],
        imap: ("imap.gmx.net", 993, Security::Tls), smtp: ("mail.gmx.net", 465, Security::Tls), saves_sent: false,
        local_part_user: false, app_password_url: "https://www.gmx.net/mail/imap/",
        help: "GMX: first allow \"POP3/IMAP access\" in the GMX web mail settings (E-Mail → Settings → POP3/IMAP). With two-factor sign-in, create an app-specific password there." },
    Preset { key: "webde", label: "WEB.DE", domains: &["web.de"],
        imap: ("imap.web.de", 993, Security::Tls), smtp: ("smtp.web.de", 587, Security::StartTls), saves_sent: false,
        local_part_user: false, app_password_url: "https://web.de/email/imap/",
        help: "WEB.DE: allow \"POP3/IMAP\" in the web mail settings first. With two-factor sign-in, use an app-specific password." },
    Preset { key: "icloud", label: "iCloud Mail", domains: &["icloud.com", "me.com", "mac.com"],
        imap: ("imap.mail.me.com", 993, Security::Tls), smtp: ("smtp.mail.me.com", 587, Security::StartTls), saves_sent: false,
        local_part_user: true, app_password_url: "https://account.apple.com",
        help: "iCloud: create an app-specific password at account.apple.com → Sign-In and Security → App-Specific Passwords." },
    Preset { key: "yahoo", label: "Yahoo Mail", domains: &["yahoo.com", "yahoo.de", "ymail.com"],
        imap: ("imap.mail.yahoo.com", 993, Security::Tls), smtp: ("smtp.mail.yahoo.com", 465, Security::Tls), saves_sent: true,
        local_part_user: false, app_password_url: "https://login.yahoo.com/myaccount/security/app-password",
        help: "Yahoo: create an app password under Account security → Generate app password." },
    Preset { key: "other", label: "Other (IMAP)", domains: &[],
        imap: ("", 993, Security::Tls), smtp: ("", 465, Security::Tls), saves_sent: false,
        local_part_user: false, app_password_url: "",
        help: "Enter your provider's IMAP and SMTP servers (see its help pages). Use an app password if your provider offers one." },
];

pub fn preset(key: &str) -> &'static Preset { PRESETS.iter().find(|p| p.key == key).unwrap_or(&PRESETS[PRESETS.len() - 1]) }

/// Best preset for an e-mail address (by domain).
pub fn guess_preset(email: &str) -> &'static Preset {
    let dom = email.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
    PRESETS.iter().find(|p| p.domains.contains(&dom.as_str())).unwrap_or(&PRESETS[PRESETS.len() - 1])
}

impl Account {
    /// Fill servers from a preset (keeps name/email).
    pub fn apply_preset(&mut self, p: &Preset) {
        self.provider = p.key.into();
        let dom = self.email.rsplit('@').next().unwrap_or("").to_string();
        let host = |h: &str, pre: &str| if h.is_empty() && !dom.is_empty() { format!("{pre}.{dom}") } else { h.to_string() };
        (self.imap_host, self.imap_port, self.imap_sec) = (host(p.imap.0, "imap"), p.imap.1, p.imap.2);
        (self.smtp_host, self.smtp_port, self.smtp_sec) = (host(p.smtp.0, "smtp"), p.smtp.1, p.smtp.2);
        self.server_saves_sent = p.saves_sent;
        self.imap_user = if p.local_part_user { self.email.split('@').next().unwrap_or("").to_string() } else { self.email.clone() };
        self.smtp_user = if p.local_part_user { self.email.clone() } else { String::new() };
    }

    pub fn smtp_login(&self) -> &str { if self.smtp_user.is_empty() { &self.imap_user } else { &self.smtp_user } }
    pub fn is_gmail(&self) -> bool { self.provider == "gmail" || self.imap_host.eq_ignore_ascii_case("imap.gmail.com") }
    pub fn label(&self) -> String { if self.email.is_empty() { self.name.clone() } else { self.email.clone() } }
}

/// Connect + sign in. Errors are user-facing sentences; `.1` = the credentials were rejected.
pub fn open_imap(a: &Account, password: &str) -> Result<Imap, (String, bool)> {
    let mut c = Imap::connect(&a.imap_host, a.imap_port, a.imap_sec).map_err(|e| (format!("Can't reach {}: {e}", a.imap_host), false))?;
    if let Err(e) = c.login(&a.imap_user, password) {
        return Err((format!("Sign-in to {} failed: {e}", a.imap_host), e.login_refused()));
    }
    Ok(c)
}

/// Send one message with SMTP. Ok = refused recipients (if any).
pub fn send_smtp(a: &Account, password: &str, rcpts: &[String], raw: &[u8]) -> Result<Vec<String>, smtp::SmtpError> {
    smtp::send(&a.smtp_host, a.smtp_port, a.smtp_sec, a.smtp_login(), &smtp::Auth::Password(password), &a.email, rcpts, raw)
}

/// "Test connection" for the add-account form: IMAP sign-in and SMTP sign-in, nothing sent.
pub fn test(a: &Account, password: &str) -> Result<(), String> {
    let mut c = open_imap(a, password).map_err(|e| e.0)?;
    c.logout();
    smtp::test(&a.smtp_host, a.smtp_port, a.smtp_sec, a.smtp_login(), &smtp::Auth::Password(password)).map_err(|e| format!("Sending (SMTP {}): {e}", a.smtp_host))
}
