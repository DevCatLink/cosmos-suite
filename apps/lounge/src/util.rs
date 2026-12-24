//! Small helpers: wide strings, paths, opening links and files outside the app, URL parts.
use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

pub const APP: &str = "Lounge";
pub const AUMID: &str = "GalaxyStudio.Lounge";
/// Window class of the menus (common/webview/menu.rs).
pub const MENU_CLASS: windows::core::PCWSTR = windows::core::w!("GalaxyStudio.Lounge.Menu");
pub const APP_NAME: &str = "Cosmos Lounge";

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

/// %LOCALAPPDATA%\GalaxyStudio\Lounge (settings.json, perf.jsonl, icon.png, the WebView2 folder)
pub fn data_dir() -> PathBuf { CHECK_DIR.get().cloned().unwrap_or_else(|| galaxy_window_state::app_dir(APP)) }

/// Set for `--check` only: the check must not touch the real settings or sign-in.
pub static CHECK_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// %USERPROFILE%\Downloads, where Discord's downloads go.
pub fn downloads_dir() -> PathBuf {
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads")).unwrap_or_else(|| data_dir().join("Downloads"))
}

pub fn exe_path() -> PathBuf { std::env::current_exe().unwrap_or_default() }

/// A sibling Cosmos app: `<own exe dir>\..\<Stem>\<Stem>.exe`, if installed.
pub fn sibling(stem: &str) -> Option<PathBuf> {
    let p = exe_path().parent()?.parent()?.join(stem).join(format!("{stem}.exe"));
    p.is_file().then_some(p)
}

fn shell_open(target: String) {
    // ShellExecute may block or pump messages: never on the UI thread.
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let u = wide(&target);
        ShellExecuteW(None, w!("open"), PCWSTR(u.as_ptr()), None, None, SW_SHOWNORMAL);
    });
}

/// Opens a link in the default browser. Only web and mail links:
/// anything else could start a program.
pub fn open_external(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")) { return false; }
    shell_open(url.to_owned());
    true
}

/// Opens a downloaded file with its default app (only called for files this session downloaded and
/// that aren't programs, see `is_runnable`).
pub fn open_file(path: &Path) { shell_open(path.to_string_lossy().into_owned()); }

pub fn can_share() -> bool { sibling("GalaxyShare").is_some() }

/// Opens Cosmos Share's send page with this file; the user picks the device there.
pub fn share(path: &Path) {
    let Some(exe) = sibling("GalaxyShare") else { return };
    let p = path.to_path_buf();
    std::thread::spawn(move || { let _ = std::process::Command::new(exe).arg("--send").arg(p).spawn(); });
}

/// Shows a file in Cosmos Files (`--select`), or in Explorer when Cosmos Files isn't installed.
pub fn reveal(path: &Path) {
    let p = path.to_path_buf();
    std::thread::spawn(move || {
        let ok = sibling("GalaxyFiles").is_some_and(|f| std::process::Command::new(f).arg("--select").arg(&p).spawn().is_ok());
        if !ok {
            use std::os::windows::process::CommandExt;
            // explorer wants `/select,"path"` as one raw argument
            let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
        }
    });
}

/// Files that would run code when opened: the download toast offers only "Show in folder" for them.
pub fn is_runnable(path: &Path) -> bool {
    const RUN: [&str; 45] = ["exe", "msi", "msix", "msixbundle", "appx", "appinstaller", "bat", "cmd", "com", "scr", "ps1", "psm1",
        "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "lnk", "reg", "pif", "cpl", "jar",
        "msc", "url", "msp", "mst", "appxbundle", "application", "appref-ms", "settingcontent-ms", "vb", "ws", "sct", "scf", "inf",
        "chm", "jnlp", "py", "pyw", "xll", "iso", "vhd", "vhdx"];
    let ext = path.extension().map(|e| e.to_string_lossy().trim_end().to_ascii_lowercase()).unwrap_or_default();
    ext.is_empty() || RUN.contains(&ext.as_str())
}

/// The file name part of a path, for messages.
pub fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into())
}

/// Host part of an absolute URL, lower case ("https://Discord.com:443/x" → "discord.com").
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let auth = rest.split(['/', '?', '#']).next()?;
    let host = auth.rsplit('@').next()?; // drop user:pass@
    let host = if host.starts_with('[') { host } else { host.split(':').next()? };
    if host.is_empty() { None } else { Some(host.to_ascii_lowercase()) }
}

/// Path part of an absolute URL ("https://discord.com/app?x#y" → "/app"; empty without one).
pub fn url_path(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or("");
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    rest.find('/').map(|i| &rest[i..]).unwrap_or("")
}

pub fn url_scheme(url: &str) -> String { url.split(':').next().unwrap_or("").to_ascii_lowercase() }

/// The number of mentions Discord puts in front of its title: "(3) Discord | #general" → 3. A plain
/// unread message only gives "• Discord", which counts as 0 like in Discord's own badge.
pub fn unread_from_title(t: &str) -> u32 {
    let Some(rest) = t.trim_start().strip_prefix('(') else { return 0 };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !rest[digits.len()..].starts_with([')', '+']) { return 0; }
    digits.parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn title_count() {
        assert_eq!(unread_from_title("(3) Discord"), 3);
        assert_eq!(unread_from_title("(120) Discord"), 120);
        assert_eq!(unread_from_title("(99+) Discord"), 99);
        assert_eq!(unread_from_title("Discord"), 0);
        assert_eq!(unread_from_title("• Discord | #general | Server"), 0);
        assert_eq!(unread_from_title("(3) Discord | @Someone"), 3);
        assert_eq!(unread_from_title("(a) Discord"), 0);
        assert_eq!(unread_from_title(""), 0);
    }
    #[test]
    fn programs() {
        for f in ["a.exe", "a.EXE ", "a", "a.", "a.pdf.lnk", "a.msc", "a.iso"] { assert!(is_runnable(Path::new(f)), "{f}"); }
        for f in ["a.pdf", "a.jpg", "a.exe.txt", "a.docx"] { assert!(!is_runnable(Path::new(f)), "{f}"); }
    }
    #[test]
    fn paths() {
        assert_eq!(url_path("https://discord.com/app?x=/y#z"), "/app");
        assert_eq!(url_path("https://discord.com?x=/y"), "");
        assert_eq!(url_path("https://discord.com"), "");
    }
    #[test]
    fn hosts() {
        assert_eq!(url_host("https://Discord.com:443/x").as_deref(), Some("discord.com"));
        assert_eq!(url_host("https://u:p@evil.com/").as_deref(), Some("evil.com"));
    }
}
