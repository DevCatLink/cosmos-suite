//! Which pages may load inside a tab. claude.ai, Anthropic's own sites and the sign-in pages of the
//! identity providers Claude offers (Google, Apple, Microsoft) stay in the tab, so signing in works exactly
//! like in a browser. Every other link opens in the default browser. The user can add work SSO domains.
use std::cell::RefCell;

use crate::util::{url_host, url_scheme};

thread_local! {
    /// Extra domains from Settings. Read by the NavigationStarting handler, which must not touch the App
    /// (it can run while the App is busy), so this lives on its own.
    static EXTRA: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn set_extra(domains: &[String]) {
    EXTRA.with(|e| *e.borrow_mut() = domains.iter().map(|d| d.trim().trim_start_matches("*.").to_ascii_lowercase()).filter(|d| !d.is_empty()).collect());
}

/// Hosts (and their subdomains) that belong to Claude itself.
const OWN: [&str; 3] = ["claude.ai", "claude.com", "anthropic.com"];
/// Exact sign-in hosts of the identity providers.
const IDP: [&str; 12] = [
    "accounts.youtube.com", "gds.google.com", "myaccount.google.com",
    "appleid.apple.com", "idmsa.apple.com", "account.apple.com",
    "login.microsoftonline.com", "login.live.com", "login.microsoft.com", "account.live.com", "account.microsoft.com",
    "login.windows.net",
];

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

fn is_own_host(host: &str) -> bool { OWN.iter().any(|d| host_matches(host, d)) }

/// A page of Claude itself (not a sign-in provider's page, and not a popup that is still about:blank).
pub fn is_own_page(url: &str) -> bool { url_scheme(url) == "https" && url_host(url).is_some_and(|h| is_own_host(&h)) }

/// The endings Google really uses: "com", "de", "co.uk", "com.br". Anything else after
/// "accounts.google." (e.g. "accounts.google.evil.com") is somebody else's domain.
fn google_tld(rest: &str) -> bool {
    let country = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_lowercase());
    match rest.split_once('.') {
        None => rest == "com" || country(rest),
        Some((sld, cc)) => (sld == "co" || sld == "com") && country(cc),
    }
}

pub fn allowed_in_tab(url: &str) -> bool {
    let scheme = url_scheme(url);
    if scheme == "about" || scheme == "blob" || scheme == "data" { return true; } // in-page documents; Chromium blocks top-level data: itself
    if scheme != "https" { return false; }
    let Some(host) = url_host(url) else { return false };
    if is_own_host(&host) { return true; }
    // Google sign-in bounces through accounts.google.<country> (e.g. accounts.google.de) to set cookies.
    if host.strip_prefix("accounts.google.").is_some_and(google_tld) { return true; }
    if IDP.contains(&host.as_str()) { return true; }
    EXTRA.with(|e| e.borrow().iter().any(|d| host_matches(&host, d)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy() {
        assert!(allowed_in_tab("https://claude.ai/new"));
        assert!(allowed_in_tab("https://www.anthropic.com/legal"));
        assert!(allowed_in_tab("https://accounts.google.de/accounts/SetSID"));
        assert!(allowed_in_tab("https://login.microsoftonline.com/common/oauth2"));
        assert!(!allowed_in_tab("https://evilclaude.ai/"));
        assert!(!allowed_in_tab("https://www.google.com/search?q=x"));
        assert!(!allowed_in_tab("http://claude.ai/"));
        assert!(!allowed_in_tab("https://claude.ai.evil.com/"));
        for ok in ["com", "de", "co.uk", "com.br"] { assert!(allowed_in_tab(&format!("https://accounts.google.{ok}/x")), "{ok}"); }
        for bad in ["evil.com", "com.evil.com", "de.evil.net", "co.evil", "info", ""] { assert!(!allowed_in_tab(&format!("https://accounts.google.{bad}/x")), "{bad}"); }
        assert!(is_own_page("https://claude.ai/chat/1"));
        assert!(!is_own_page("https://accounts.google.com/x"));
        assert!(!is_own_page("about:blank"));
        set_extra(&["okta.com".into()]);
        assert!(allowed_in_tab("https://acme.okta.com/sso"));
    }
}
