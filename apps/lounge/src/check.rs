//! `GalaxyLounge.exe --check`: does this PC run everything the app needs? Starts WebView2 in a window that
//! is never shown, with its own empty profile, loads Discord's sign-in page and writes the result to
//! `check.json` and a picture to `check.png` in %LOCALAPPDATA%\GalaxyStudio\Lounge\check. Nobody is signed in there, and the
//! real settings and sign-in aren't touched.
use std::path::PathBuf;
use std::time::Instant;

use crate::util::{APP, CHECK_DIR};

pub const FLAG: &str = "--check";

pub struct Check { pub started: Instant, pub first_page_ms: Option<u128>, dir: PathBuf }

impl Check {
    /// Points every path of the app at the check's own folder.
    pub fn begin() -> Check {
        let dir = galaxy_window_state::app_dir(APP).join("check");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let _ = CHECK_DIR.set(dir.clone());
        Check { started: Instant::now(), first_page_ms: None, dir }
    }

    pub fn picture(&self) -> PathBuf { self.dir.join("check.png") }

    pub fn write(&self, mut result: serde_json::Value) {
        result["version"] = env!("CARGO_PKG_VERSION").into();
        result["first_page_ms"] = self.first_page_ms.map(|m| m as u64).into();
        let _ = std::fs::write(self.dir.join("check.json"), serde_json::to_string_pretty(&result).unwrap_or_default());
    }
}
