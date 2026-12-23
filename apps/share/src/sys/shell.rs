//! Opening things: files, folders, links, and the sibling Cosmos apps (interlinks from SUITE.md).

use std::path::Path;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::settings::sibling;

fn exec(file: &str, args: &str) {
    let (f, a) = (HSTRING::from(file), HSTRING::from(args));
    unsafe {
        ShellExecuteW(None, &HSTRING::from("open"), &f, if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) }, PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Open a file with its default app, or a web link in the browser.
pub fn open(target: &str) { exec(target, "") }

pub fn open_path(p: &Path) { exec(&p.to_string_lossy(), "") }

fn quote(p: &Path) -> String { format!("\"{}\"", p.display()) }

/// Reveal a file: Cosmos Files (`--select`) when installed, else Explorer.
pub fn show_in_files(p: &Path) {
    match sibling("GalaxyFiles") {
        Some(exe) => exec(&exe.to_string_lossy(), &format!("--select {}", quote(p))),
        None => exec("explorer.exe", &format!("/select,{}", quote(p))),
    }
}

pub fn has_gallery() -> bool { sibling("GalaxyGallery").is_some() }

pub fn open_in_gallery(p: &Path) {
    if let Some(exe) = sibling("GalaxyGallery") { exec(&exe.to_string_lossy(), &quote(p)); }
}

pub fn is_media(p: &Path) -> bool {
    let m = crate::qs::outbound::mime_of(p);
    m.starts_with("image/") || m.starts_with("video/")
}
