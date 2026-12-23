//! Accounts (stored in settings.json without secrets), provider presets and the shared
//! "connect and sign in" helpers used by every worker thread.

use serde::{Deserialize, Serialize};

use super::imap::Imap;
use super::net::Security;
use super::oauth::{self, Provider};
use super::{creds, smtp};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum AuthKind { #[default] Password, OAuth(Provider) }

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
    pub oauth: Option<Provider>,
    /// IMAP user name is the part before @ (iCloud).
    pub local_part_user: bool,
    pub app_password_url: &'static str,
    pub help: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset { key: "gmail", label: "Gmail", domains: &["gmail.com", "googlemail.com"],
        imap: ("imap.gmail.com", 993, Security::Tls), smtp: ("smtp.gmail.com", 465, Security::Tls), saves_sent: true,
        oauth: Some(Provider::Google), local_part_user: false, app_password_url: "https://myaccount.google.com/apppasswords",
        help: "Gmail: turn on 2-Step Verification, then create an app password (16 letters) and paste it here. Or use \"Sign in with Google\" after adding your own Google client ID in Settings → Sign-in apps." },
    Preset { key: "outlook", label: "Outlook.com / Microsoft 365", domains: &["outlook.com", "hotmail.com", "live.com", "msn.com", "outlook.de", "hotmail.de", "live.de"],
        imap: ("outlook.office365.com", 993, Security::Tls), smtp: ("smtp-mail.outlook.com", 587, Security::StartTls), saves_sent: true,
        oauth: Some(Provider::Microsoft), local_part_user: false, app_password_url: "https://account.live.com/proofs/AppPassword",
        help: "Outlook.com no longer accepts passwords for IMAP on most accounts: use \"Sign in with Microsoft\" (needs your own Azure client ID in Settings → Sign-in apps). Work/school Microsoft 365 accounts may still allow an app password if the admin enabled IMAP." },
    Preset { key: "gmx", label: "GMX", domains: &["gmx.de", "gmx.net", "gmx.at", "gmx.ch", "gmx.com"],
        imap: ("imap.gmx.net", 993, Security::Tls), smtp: ("mail.gmx.net", 465, Security::Tls), saves_sent: false,
        oauth: None, local_part_user: false, app_password_url: "https://www.gmx.net/mail/imap/",
        help: "GMX: first allow \"POP3/IMAP access\" in the GMX web mail settings (E-Mail → Settings → POP3/IMAP). With two-factor sign-in, create an app-specific password there." },
    Preset { key: "webde", label: "WEB.DE", domains: &["web.de"],
        imap: ("imap.web.de", 993, Security::Tls), smtp: ("smtp.web.de", 587, Security::StartTls), saves_sent: false,
        oauth: None, local_part_user: false, app_password_url: "https://web.de/email/imap/",
        help: "WEB.DE: allow \"POP3/IMAP\" in the web mail settings first. With two-factor sign-in, use an app-specific password." },
    Preset { key: "icloud", label: "iCloud Mail", domains: &["icloud.com", "me.com", "mac.com"],
        imap: ("imap.mail.me.com", 993, Security::Tls), smtp: ("smtp.mail.me.com", 587, Security::StartTls), saves_sent: false,
        oauth: None, local_part_user: true, app_password_url: "https://account.apple.com",
        help: "iCloud: create an app-specific password at account.apple.com → Sign-In and Security → App-Specific Passwords." },
    Preset { key: "yahoo", label: "Yahoo Mail", domains: &["yahoo.com", "yahoo.de", "ymail.com"],
        imap: ("imap.mail.yahoo.com", 993, Security::Tls), smtp: ("smtp.mail.yahoo.com", 465, Security::Tls), saves_sent: true,
        oauth: None, local_part_user: false, app_password_url: "https://login.yahoo.com/myaccount/security/app-password",
        help: "Yahoo: create an app password under Account security → Generate app password." },
    Preset { key: "other", label: "Other (IMAP)", domains: &[],
        imap: ("", 993, Security::Tls), smtp: ("", 465, Security::Tls), saves_sent: false,
        oauth: None, local_part_user: false, app_password_url: "",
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

/// OAuth client settings (IDs come from settings.json; the Google secret from Credential Manager).
#[derive(Clone, Default)]
pub struct OAuthClients { pub google: oauth::Client, pub microsoft: oauth::Client }

impl OAuthClients {
    pub fn get(&self, p: Provider) -> &oauth::Client { match p { Provider::Google => &self.google, Provider::Microsoft => &self.microsoft } }
}

pub const GOOGLE_SECRET_TARGET: &str = "GalaxyStudio.Mail/oauth/google-secret";

/// What to sign in with right now.
pub enum Secret { Password(String), Bearer(String) }

fn imap_secret(a: &Account, clients: &OAuthClients) -> Result<Secret, (String, bool)> {
    match a.auth {
        AuthKind::Password => creds::load(&creds::target(&a.id, "password")).map(Secret::Password).ok_or_else(|| ("No saved password: open Settings → Accounts and sign in again.".into(), true)),
        AuthKind::OAuth(p) => oauth::access_token(&a.id, p, clients.get(p)).map(Secret::Bearer),
    }
}

fn smtp_secret(a: &Account, clients: &OAuthClients) -> Result<Secret, (String, bool)> {
    if let AuthKind::Password = a.auth {
        if let Some(pw) = creds::load(&creds::target(&a.id, "smtp-password")) { return Ok(Secret::Password(pw)); }
    }
    imap_secret(a, clients)
}

/// Connect + sign in. Errors are user-facing sentences; `.1` = the credentials were rejected.
pub fn open_imap(a: &Account, clients: &OAuthClients) -> Result<Imap, (String, bool)> {
    let secret = imap_secret(a, clients)?;
    let r = open_imap_with(a, &secret);
    // an access token can end before its time: get a new one before asking the user to sign in
    if matches!((&secret, &r), (Secret::Bearer(_), Err((_, true)))) { return open_imap_with(a, &imap_secret(a, clients)?); }
    r
}

pub fn open_imap_with(a: &Account, secret: &Secret) -> Result<Imap, (String, bool)> {
    let mut c = Imap::connect(&a.imap_host, a.imap_port, a.imap_sec).map_err(|e| (format!("Can't reach {}: {e}", a.imap_host), false))?;
    let r = match secret {
        Secret::Password(p) => c.login(&a.imap_user, p),
        Secret::Bearer(t) => c.xoauth2(&a.imap_user, t),
    };
    if let Err(e) = r {
        let auth = e.login_refused();
        if auth && matches!(secret, Secret::Bearer(_)) { oauth::forget(&a.id); }
        return Err((format!("Sign-in to {} failed: {e}", a.imap_host), auth));
    }
    Ok(c)
}

/// Send one message with SMTP. Ok = refused recipients (if any).
pub fn send_smtp(a: &Account, clients: &OAuthClients, rcpts: &[String], raw: &[u8]) -> Result<Vec<String>, smtp::SmtpError> {
    let mut fresh = false;
    loop {
        let secret = smtp_secret(a, clients).map_err(|(msg, auth)| smtp::SmtpError { permanent: false, auth, msg })?;
        let auth = match &secret { Secret::Password(p) => smtp::Auth::Password(p), Secret::Bearer(t) => smtp::Auth::Bearer(t) };
        let r = smtp::send(&a.smtp_host, a.smtp_port, a.smtp_sec, a.smtp_login(), &auth, &a.email, rcpts, raw);
        if fresh || !matches!(secret, Secret::Bearer(_)) || !r.as_ref().is_err_and(|e| e.auth) { return r; }
        // (nothing was sent yet) try once more with a new access token
        oauth::forget(&a.id);
        fresh = true;
    }
}

/// "Test connection" for the add-account form: IMAP sign-in and SMTP sign-in, nothing sent.
/// The secret is passed in, so nothing is stored until the test succeeded.
pub fn test(a: &Account, secret: &Secret) -> Result<(), String> {
    let mut c = open_imap_with(a, secret).map_err(|e| e.0)?;
    c.logout();
    let auth = match secret { Secret::Password(p) => smtp::Auth::Password(p), Secret::Bearer(t) => smtp::Auth::Bearer(t) };
    smtp::test(&a.smtp_host, a.smtp_port, a.smtp_sec, a.smtp_login(), &auth).map_err(|e| format!("Sending (SMTP {}): {e}", a.smtp_host))
}
