//! Which pages may load in the window. Cosmos Lounge is a shell around the official Discord web app only:
//! top-level pages stay on discord.com, and there only on the parts that belong to the app (sign-in, chat,
//! invites). Every other link, Discord's own help, blog and legal pages included, opens in the default
//! browser: the window has no back button.
//! Sub-resources (scripts, images, media, the CAPTCHA frame of the sign-in) are not navigations and load
//! as the page asks, exactly like in a browser.
use crate::util::{url_host, url_path, url_scheme};

/// Where the app starts and returns to. Discord sends signed-out users on to its sign-in page.
const HOME: &str = "https://discord.com/app";
/// Its origin, for the browser's site settings.
const ORIGIN: &str = "https://discord.com";
const HOST: &str = "discord.com";
/// Discord's own address for its notification settings, which hold the switch "Desktop Notifications".
pub const NOTIF_SETTINGS: &str = "https://discord.com/settings/notifications";
/// Our own small page that `--check-notification` loads instead of Discord. The name can't exist on the
/// internet (RFC 6761), and it only counts during that check.
pub const CHECK_HOST: &str = "cosmos-lounge-check.invalid";
const CHECK_HOME: &str = "https://cosmos-lounge-check.invalid/app/check.html";
const CHECK_ORIGIN: &str = "https://cosmos-lounge-check.invalid";
static OWN_PAGE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn use_own_page() { OWN_PAGE.store(true, std::sync::atomic::Ordering::Relaxed); }
pub fn own_page() -> bool { OWN_PAGE.load(std::sync::atomic::Ordering::Relaxed) }
pub fn home() -> &'static str { if own_page() { CHECK_HOME } else { HOME } }
pub fn origin() -> &'static str { if own_page() { CHECK_ORIGIN } else { ORIGIN } }

/// First path segments that are the app. "" is discord.com itself, handled by `home_instead`.
const APP: [&str; 23] = ["app", "settings", "login", "register", "channels", "invite", "gift", "template", "verify", "reset", "authorize-ip",
    "reject-ip", "reject-mfa", "handoff", "oauth2", "connections", "store", "shop", "quests", "activities", "library", "popout", "disable-email-notifications"];

fn first_segment(url: &str) -> String { url_path(url).trim_start_matches('/').split('/').next().unwrap_or("").to_ascii_lowercase() }

fn is_app_page(url: &str) -> bool { is_discord(url) && APP.contains(&first_segment(url).as_str()) }

/// May this top-level navigation happen inside the window?
pub fn allowed_in_window(url: &str) -> bool {
    let scheme = url_scheme(url);
    // about:blank (sign out), in-page documents; Chromium blocks top-level data: by itself
    if scheme == "about" || scheme == "blob" || scheme == "data" { return true; }
    is_app_page(url)
}

/// discord.com's front page (an advert for the app) was asked for: the app belongs there instead.
pub fn home_instead(url: &str) -> bool { is_discord(url) && first_segment(url).is_empty() }

/// A link that asked for a new window: the app's own pages are loaded in this window, everything else
/// goes to the browser.
pub fn new_window_in_app(url: &str) -> bool { is_app_page(url) && !is_popout(url) }

/// Discord's own small window for a call that was popped out. The page fills it itself, so WebView2 has
/// to make it.
pub fn is_popout(url: &str) -> bool { is_discord(url) && first_segment(url) == "popout" }

/// Is `url` (or an origin like "https://discord.com") Discord? Used for notifications, microphone, camera
/// and screen sharing too.
pub fn is_discord(url: &str) -> bool { url_scheme(url) == "https" && url_host(url).as_deref() == Some(if own_page() { CHECK_HOST } else { HOST }) }

/// Discord's page tries to hand over to the official desktop app through this scheme.
pub fn is_desktop_handover(uri: &str) -> bool { url_scheme(uri) == "discord" }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy() {
        for u in ["https://discord.com/app", "https://discord.com/login?redirect_to=%2Fapp", "https://discord.com/channels/@me", "https://discord.com/channels/1/2",
            "https://discord.com/invite/abc", "https://discord.com/verify#token=x", NOTIF_SETTINGS, "about:blank"] { assert!(allowed_in_window(u), "{u}"); }
        for u in ["https://discord.com/", "https://discord.com/terms", "https://discord.com/blog/x", "https://support.discord.com/hc", "https://cdn.discordapp.com/attachments/1/2/a.png",
            "http://discord.com/app", "https://discord.com.evil.com/app", "https://evildiscord.com/app", "https://discord.com@evil.com/app", "https://www.google.com/", "mailto:a@b.de", "discord://-/channels/@me",
            "https://discord.com/application-directory", "https://cosmos-lounge-check.invalid/app"] { assert!(!allowed_in_window(u), "{u}"); }
        assert!(home_instead("https://discord.com") && home_instead("https://discord.com/?x=1"));
        assert!(!home_instead("https://discord.com/app") && !home_instead("https://evil.com/"));
        assert!(new_window_in_app("https://discord.com/channels/1/2"));
        assert!(!new_window_in_app("https://discord.com/popout") && is_popout("https://discord.com/popout"));
        assert!(!is_popout("https://evil.com/popout"));
        assert!(!new_window_in_app("blob:https://discord.com/123"));
        assert!(is_discord("https://discord.com") && is_discord("https://discord.com/"));
        assert!(!is_discord("https://evil.com") && !is_discord("http://discord.com"));
        assert!(is_desktop_handover("discord://-/channels/@me") && !is_desktop_handover("https://discord.com"));
    }
}
