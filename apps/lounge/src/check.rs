//! `GalaxyLounge.exe --check`: does this PC run everything the app needs? Starts WebView2 in a window that
//! is never shown, with its own empty profile, loads Discord's sign-in page and writes the result to
//! `check.json` and a picture to `check.png` in %LOCALAPPDATA%\GalaxyStudio\Lounge\check. Nobody is signed in there, and the
//! real settings and sign-in aren't touched.
use std::path::PathBuf;
use std::time::Instant;

use crate::util::{APP, CHECK_DIR};

pub const FLAG: &str = "--check";
/// The same with our own page, which asks for one notification as Discord does: does it get through to Windows?
pub const NOTIF_FLAG: &str = "--check-notification";
const PAGE: &str = "<!doctype html><title>Cosmos Lounge check</title><body style='background:#000;color:#fff'>Notification check<script>\
    new Notification('Test notification', { body: 'This is how Discord messages arrive in Cosmos Lounge.', tag: 'check', silent: true });</script>";

/// `toast`: a notification came from the page, and Windows took it.
pub struct Check { pub started: Instant, pub first_page_ms: Option<u128>, pub toast: Option<bool>, dir: PathBuf }

impl Check {
    /// Points every path of the app at the check's own folder.
    pub fn begin() -> Check {
        let dir = galaxy_window_state::app_dir(APP).join("check");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let _ = CHECK_DIR.set(dir.clone());
        Check { started: Instant::now(), first_page_ms: None, toast: None, dir }
    }

    /// Folder with the page of `--check-notification`.
    pub fn page_dir(&self) -> PathBuf {
        let d = self.dir.join("page");
        let _ = std::fs::create_dir_all(d.join("app"));
        let _ = std::fs::write(d.join("app").join("check.html"), PAGE);
        d
    }

    pub fn picture(&self) -> PathBuf { self.dir.join("check.png") }

    pub fn write(&self, mut result: serde_json::Value) {
        if crate::policy::own_page() {
            result["notification_from_page"] = self.toast.is_some().into();
            result["notification_shown"] = self.toast.unwrap_or(false).into();
        }
        result["version"] = env!("CARGO_PKG_VERSION").into();
        result["first_page_ms"] = self.first_page_ms.map(|m| m as u64).into();
        let _ = std::fs::write(self.dir.join("check.json"), serde_json::to_string_pretty(&result).unwrap_or_default());
    }
}
