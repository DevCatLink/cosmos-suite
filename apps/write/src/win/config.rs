//! `%LOCALAPPDATA%\GalaxyStudio\Write\settings.json`: the window writes it, the background part
//! re-reads it when told (SUITE.md, settings change contract). No typed text ever lands here,
//! only words added to the personal dictionary on purpose.

use std::path::PathBuf;

use galaxy_write::engine::Options;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, RegisterWindowMessageW};
use windows::core::{HSTRING, w};

pub const APP: &str = "Write";
/// wParam of the suite's "settings changed" message for this app; 0 means every app.
pub const SETTINGS_ID: usize = 8;

/// Where checking makes no sense or must not happen: terminals, code editors, password managers,
/// remote desktops.
const EXCLUDED: [&str; 24] = ["WindowsTerminal.exe", "conhost.exe", "OpenConsole.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "putty.exe",
    "Code.exe", "devenv.exe", "idea64.exe", "rustrover64.exe", "pycharm64.exe", "clion64.exe", "sublime_text.exe", "zed.exe", "notepad++.exe",
    "KeePass.exe", "KeePassXC.exe", "1Password.exe", "Bitwarden.exe", "CredentialUIBroker.exe", "mstsc.exe", "regedit.exe", "Taskmgr.exe"];

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    #[serde(flatten)]
    pub check: Options,
    /// The round counter in the corner of the text box.
    pub counter: bool,
    /// Program names that are left alone.
    pub excluded: Vec<String>,
    /// First start done (the Run entry is only written once, so switching it off stays off).
    pub installed: bool,
}
impl Default for Config {
    fn default() -> Self {
        Config { enabled: true, check: Options::default(), counter: true, excluded: EXCLUDED.map(String::from).to_vec(), installed: false }
    }
}

pub fn dir() -> PathBuf { galaxy_window_state::app_dir(APP) }
fn file() -> PathBuf { dir().join("settings.json") }

enum Stored { Missing, Json(serde_json::Value), Damaged, Locked }

fn stored() -> Stored {
    for _ in 0..10 {
        match std::fs::read(file()) {
            Ok(b) => return match serde_json::from_slice::<serde_json::Value>(&b) { Ok(v) if v.is_object() => Stored::Json(v), _ => Stored::Damaged },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stored::Missing,
            // the other part is replacing it, or a virus scanner has it open
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    }
    Stored::Locked
}

/// The window and the background part change the file one after the other, or one change gets lost.
struct Turn(Option<HANDLE>);
impl Turn {
    fn take() -> Turn {
        unsafe {
            let m = CreateMutexW(None, false, w!("Local\\GalaxyStudio.Write.Settings")).ok();
            if let Some(m) = m { WaitForSingleObject(m, 1000); }
            Turn(m)
        }
    }
}
impl Drop for Turn { fn drop(&mut self) { if let Some(m) = self.0 { unsafe { let _ = ReleaseMutex(m); let _ = CloseHandle(m); } } } }

impl Config {
    pub fn load() -> Config {
        match stored() {
            Stored::Json(v) => Self::from_json(&v),
            Stored::Missing => Config::default(),
            // not a first start: the Run entry stays as it is
            Stored::Damaged | Stored::Locked => Config { installed: true, ..Config::default() },
        }
    }

    /// Reads the file again; keeps what it has when the file can't be read right now.
    pub fn reload(&mut self) { if !matches!(stored(), Stored::Locked) { *self = Self::load(); } }

    /// Key by key, so one value that makes no sense doesn't reset all the others.
    fn from_json(v: &serde_json::Value) -> Config {
        if let Ok(c) = serde_json::from_value(v.clone()) { return c; }
        let mut good = serde_json::json!({});
        for (k, x) in v.as_object().into_iter().flatten() {
            let mut with = good.clone();
            with[k] = x.clone();
            if serde_json::from_value::<Config>(with.clone()).is_ok() { good = with; }
        }
        serde_json::from_value(good).unwrap_or_default()
    }

    /// Change the file and tell the other part. Reads it again first: both parts write to it.
    pub fn edit(change: impl FnOnce(&mut Config)) -> Config {
        let _turn = Turn::take();
        let (mut json, mut c) = match stored() {
            Stored::Json(v) => { let c = Self::from_json(&v); (v, c) }
            Stored::Missing => (serde_json::json!({}), Config::default()),
            Stored::Damaged => {
                let _ = std::fs::copy(file(), dir().join("settings.damaged.json"));
                (serde_json::json!({}), Config { installed: true, ..Config::default() })
            }
            // writing now would replace settings nobody could read
            Stored::Locked => { let mut c = Self::load(); change(&mut c); return c; }
        };
        change(&mut c);
        // merge, so keys a newer version added survive
        if let (Some(o), Ok(serde_json::Value::Object(new))) = (json.as_object_mut(), serde_json::to_value(&c)) { o.extend(new); }
        if let Ok(b) = serde_json::to_vec_pretty(&json) {
            for _ in 0..5 {
                if galaxy_window_state::write_atomic(&file(), &b).is_ok() { break; }
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
        }
        unsafe { let _ = PostMessageW(Some(HWND_BROADCAST), changed_message(), WPARAM(SETTINGS_ID), LPARAM(0)); }
        c
    }

    pub fn excludes(&self, exe: &str) -> bool { self.excluded.iter().any(|e| e.eq_ignore_ascii_case(exe)) }
}

pub fn changed_message() -> u32 { unsafe { RegisterWindowMessageW(w!("GalaxyStudio.SettingsChanged")) } }

const RUN: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: windows::core::PCWSTR = w!("GalaxyWrite");

pub fn exe() -> PathBuf {
    std::env::current_exe().map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or_default()
}

/// The German dictionary and rules, shipped as separate files next to the exe.
pub fn german_dir() -> PathBuf { exe().with_file_name("german") }
pub fn german_there() -> bool { ["de.aff", "de.dic", "de_rules.bin", "de_tokenizer.bin"].iter().all(|f| german_dir().join(f).is_file()) }

pub fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, RUN_NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let v = HSTRING::from(format!("\"{}\" --background", exe().display()));
            let mut wide: Vec<u16> = v.to_vec();
            wide.push(0);
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME, REG_SZ.0, Some(wide.as_ptr() as _), (wide.len() * 2) as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME);
        }
    }
}
