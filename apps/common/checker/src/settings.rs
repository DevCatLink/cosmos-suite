//! What the user chose in Cosmos Write, for apps that check their own text: which languages, and the
//! personal dictionary, so a word only has to be taught once.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, HWND_BROADCAST, PostMessageW, RegisterWindowMessageW};
use windows::core::w;

use crate::Options;

/// wParam of the suite's "settings changed" message for Cosmos Write.
const WRITE: usize = 8;

fn file() -> PathBuf { galaxy_window_state::app_dir("Write").join("settings.json") }

/// Cosmos Write next to this app's folder.
pub fn write_exe() -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?;
    Some(own.parent()?.parent()?.join("GalaxyWrite").join("GalaxyWrite.exe")).filter(|p| p.is_file())
}

/// Its background part is running. It ends for an update, and then the engine has to end too.
pub fn write_running() -> bool { unsafe { FindWindowW(w!("GalaxyStudio.Write.Background"), None) }.is_ok() }

/// When the settings were changed last.
pub fn changed() -> Option<SystemTime> { std::fs::metadata(file()).and_then(|m| m.modified()).ok() }

fn read() -> Option<serde_json::Value> { serde_json::from_slice(&std::fs::read(file()).ok()?).ok().filter(serde_json::Value::is_object) }

pub fn options() -> Options { read().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default() }

/// Into the personal dictionary of Cosmos Write, which is told about it. False: it couldn't be saved.
pub fn add_word(word: &str) -> bool {
    unsafe {
        // Write's own two parts take turns with the same lock
        let lock = CreateMutexW(None, false, w!("Local\\GalaxyStudio.Write.Settings")).ok();
        if let Some(m) = lock { WaitForSingleObject(m, 1000); }
        let ok = add(word);
        if let Some(m) = lock { let _ = ReleaseMutex(m); let _ = CloseHandle(m); }
        if ok { let _ = PostMessageW(Some(HWND_BROADCAST), RegisterWindowMessageW(w!("GalaxyStudio.SettingsChanged")), WPARAM(WRITE), LPARAM(0)); }
        ok
    }
}

fn add(word: &str) -> bool {
    // a file that is there but can't be read isn't replaced
    let mut v = match read() { Some(v) => v, None if file().exists() => return false, None => serde_json::json!({}) };
    let mut words: Vec<String> = v.get("words").and_then(|w| serde_json::from_value(w.clone()).ok()).unwrap_or_default();
    if words.iter().any(|w| w == word) { return true; }
    words.push(word.into());
    words.sort();
    v["words"] = serde_json::json!(words);
    let Ok(b) = serde_json::to_vec_pretty(&v) else { return false };
    (0..5).any(|i| { if i > 0 { std::thread::sleep(Duration::from_millis(30)); } galaxy_window_state::write_atomic(&file(), &b).is_ok() })
}
