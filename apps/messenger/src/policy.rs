//! Which pages may load in the window. Cosmos Messenger is a shell around the official WhatsApp Web only:
//! top-level pages stay on WhatsApp's own hosts (web.whatsapp.com and the *.whatsapp.com /
//! *.whatsapp.net hosts it may bounce through); every other link opens in the default browser.
//! Sub-resources (scripts, images, media from static/mmg/pps.whatsapp.net) are not navigations and load
//! as the page asks, exactly like in a browser.
use crate::util::{url_host, url_scheme};

/// Where the app starts and returns to.
pub const HOME: &str = "https://web.whatsapp.com/";
pub const HOME_HOST: &str = "web.whatsapp.com";

const OWN: [&str; 2] = ["whatsapp.com", "whatsapp.net"];
/// WhatsApp hosts with help pages, news and downloads: links to them open in the browser (they aren't
/// part of WhatsApp Web, and the window has no back button).
const INFO: [&str; 5] = ["faq.whatsapp.com", "www.whatsapp.com", "blog.whatsapp.com", "business.whatsapp.com", "whatsapp.com"];

fn host_matches(host: &str, domain: &str) -> bool { host == domain || host.ends_with(&format!(".{domain}")) }

/// May this top-level navigation happen inside the window?
pub fn allowed_in_window(url: &str) -> bool {
    let scheme = url_scheme(url);
    // about:blank (log out), in-page documents; Chromium blocks top-level data: by itself
    if scheme == "about" || scheme == "blob" || scheme == "data" { return true; }
    if scheme != "https" { return false; }
    let Some(host) = url_host(url) else { return false };
    if INFO.contains(&host.as_str()) { return false; }
    OWN.iter().any(|d| host_matches(&host, d))
}

/// A link that asked for a new window: only WhatsApp Web itself is loaded (in this window); everything
/// else goes to the browser.
pub fn new_window_in_app(url: &str) -> bool { is_whatsapp_web(url) && !is_call_window(url) }

/// The separate window WhatsApp Web opens for a running call ("Move to new window", or by itself when a
/// video call is accepted). Loading it in our only window would replace the page and end the call.
pub fn is_call_window(url: &str) -> bool {
    is_whatsapp_web(url) && url.splitn(4, '/').nth(3).is_some_and(|path| path.starts_with("call/popout"))
}

/// Is `origin` (e.g. "https://web.whatsapp.com") WhatsApp Web? Used for the notification permission.
pub fn is_whatsapp_web(origin: &str) -> bool {
    url_scheme(origin) == "https" && url_host(origin).as_deref() == Some(HOME_HOST)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy() {
        assert!(allowed_in_window("https://web.whatsapp.com/"));
        assert!(allowed_in_window("https://web.whatsapp.com/send?phone=1"));
        assert!(allowed_in_window("https://static.whatsapp.net/rsrc.php"));
        assert!(allowed_in_window("about:blank"));
        assert!(!allowed_in_window("https://faq.whatsapp.com/123"));
        assert!(!allowed_in_window("https://www.whatsapp.com/download"));
        assert!(!allowed_in_window("http://web.whatsapp.com/"));
        assert!(!allowed_in_window("https://web.whatsapp.com.evil.com/"));
        assert!(!allowed_in_window("https://evilwhatsapp.com/"));
        assert!(!allowed_in_window("https://www.google.com/"));
        assert!(!allowed_in_window("mailto:a@b.de"));
        assert!(new_window_in_app("https://web.whatsapp.com/x"));
        assert!(is_call_window("https://web.whatsapp.com/call/popout?x=1"));
        assert!(!new_window_in_app("https://web.whatsapp.com/call/popout"));
        assert!(!is_call_window("https://evil.com/call/popout"));
        assert!(!is_call_window("https://web.whatsapp.com/"));
        assert!(!new_window_in_app("https://faq.whatsapp.com/x"));
        assert!(!new_window_in_app("blob:https://web.whatsapp.com/123"));
        assert!(is_whatsapp_web("https://web.whatsapp.com"));
        assert!(!is_whatsapp_web("https://evil.com"));
    }
}
