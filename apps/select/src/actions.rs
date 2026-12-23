//! What the result sheet's buttons do: web searches (the only things that leave the device, and
//! only when tapped), files, sibling Cosmos Suite apps, calendar entries and the Windows share sheet.

use std::path::{Path, PathBuf};

use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Storage::StorageFile;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

use crate::detect::{Date, next_day};
use crate::imaging::{self, Bgra};
use crate::sys;

/// Open a URL (or any shell target) with its default handler.
pub fn open(target: &str) -> bool {
    let t = HSTRING::from(target);
    let r = unsafe { sys::ShellExecuteW(HWND::default(), w!("open"), PCWSTR(t.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL.0) };
    r.0 as isize > 32
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { out.push(b as char); } else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}

/// Text for a query: one line, bounded (search URLs over ~2 kB get rejected).
fn query(text: &str, max_chars: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    one_line.chars().take(max_chars).collect()
}

pub fn google_url(text: &str) -> String {
    format!("https://www.google.com/search?q={}", url_encode(&query(text, 1500)))
}

pub fn translate_url(text: &str) -> String {
    let t: String = text.chars().take(4500).collect();
    format!("https://translate.google.com/?sl=auto&tl={}&text={}&op=translate", ui_language(), url_encode(&t))
}

pub const LENS_URL: &str = "https://lens.google.com/";

/// The Windows display language as a Google language code ("de", "en", "zh-CN").
pub fn ui_language() -> String {
    let mut n = 0u32;
    let mut len = 0u32;
    unsafe {
        if sys::GetUserPreferredUILanguages(sys::MUI_LANGUAGE_NAME, &mut n, windows::core::PWSTR::null(), &mut len).as_bool() && len > 0 {
            let mut buf = vec![0u16; len as usize];
            if sys::GetUserPreferredUILanguages(sys::MUI_LANGUAGE_NAME, &mut n, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).as_bool() {
                let first = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
                if first.starts_with("zh") { return if first.contains("TW") || first.contains("HK") || first.contains("Hant") { "zh-TW".into() } else { "zh-CN".into() }; }
                if let Some(p) = first.split('-').next().filter(|p| !p.is_empty()) { return p.to_lowercase(); }
            }
        }
    }
    "en".into()
}

/// A Cosmos Suite app installed next to us: `<own exe dir>\..\<Name>\<Name>.exe`.
pub fn sibling(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.parent().map(|p| p.join(name).join(format!("{name}.exe"))), Some(dir.join(format!("{name}.exe")))]
        .into_iter().flatten().find(|p| p.is_file())
}

/// Start a program with already-quoted arguments.
pub fn launch(exe: &Path, args: &str) -> bool {
    let dir = exe.parent().map(|d| HSTRING::from(d.as_os_str())).unwrap_or_default();
    let (file, args) = (HSTRING::from(exe.as_os_str()), HSTRING::from(args));
    let r = unsafe { sys::ShellExecuteW(HWND::default(), w!("open"), PCWSTR(file.as_ptr()), PCWSTR(args.as_ptr()), PCWSTR(dir.as_ptr()), SW_SHOWNORMAL.0) };
    r.0 as isize > 32
}

pub fn quote(p: &Path) -> String { format!("\"{}\"", p.display()) }

/// "2026-12-21 04-12-33": file-name safe local time.
fn stamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

pub fn today() -> (i32, u32, u32) {
    let t = unsafe { GetLocalTime() };
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let mut p = windows::core::PWSTR::null();
        sys::SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p).ok().ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

/// Pictures\Galaxy Select
pub fn pictures_dir() -> PathBuf {
    known_folder(&sys::FOLDERID_PICTURES).unwrap_or_else(|| PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Pictures")).join("Galaxy Select")
}

fn unique(dir: &Path) -> PathBuf {
    let base = format!("Cosmos Select {}", stamp());
    let mut p = dir.join(format!("{base}.png"));
    let mut i = 2;
    while p.exists() { p = dir.join(format!("{base} ({i}).png")); i += 1; }
    p
}

/// Save the crop to Pictures\Galaxy Select.
pub fn save(img: &Bgra) -> Option<PathBuf> {
    let dir = pictures_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let p = unique(&dir);
    imaging::save_png(img, &p).ok()?;
    Some(p)
}

/// A copy for another app (share, edit, attach): %LOCALAPPDATA%\GalaxyStudio\Select\Shared.
/// Kept for a day so the receiving app can still read it later.
pub fn handoff_file(img: &Bgra) -> Option<PathBuf> {
    let dir = crate::config::dir().join("Shared");
    std::fs::create_dir_all(&dir).ok()?;
    let p = unique(&dir);
    imaging::save_png(img, &p).ok()?;
    Some(p)
}

/// Remove hand-off copies older than a day.
pub fn prune_handoff() {
    let dir = crate::config::dir().join("Shared");
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 86_400);
        if old { let _ = std::fs::remove_file(e.path()); }
    }
}

fn ics_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\r', "").replace('\n', "\\n")
}

/// Write an .ics for the date and open it: the default calendar (Outlook, Calendar) offers to add it.
pub fn add_to_calendar(date: Date, title: &str, details: &str) -> bool {
    let now = unsafe { GetSystemTime() };
    let dtstamp = format!("{:04}{:02}{:02}T{:02}{:02}{:02}Z", now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond);
    let day = |d: Date| format!("{:04}{:02}{:02}", d.y, d.m, d.d);
    let (start, end) = match date.time {
        // floating local time, one hour long
        Some((h, m)) => {
            let (eh, ed) = if h == 23 { (0, next_day(date)) } else { (h + 1, date) };
            (format!("DTSTART:{}T{:02}{:02}00", day(date), h, m), format!("DTEND:{}T{:02}{:02}00", day(ed), eh, m))
        }
        None => (format!("DTSTART;VALUE=DATE:{}", day(date)), format!("DTEND;VALUE=DATE:{}", day(next_day(date)))),
    };
    let title: String = title.chars().take(80).collect();
    let details: String = details.chars().take(1000).collect();
    let body = [
        "BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//Cosmos Suite//Cosmos Select//EN", "BEGIN:VEVENT",
        &format!("UID:{dtstamp}-{}@galaxy-select", std::process::id()), &format!("DTSTAMP:{dtstamp}"), &start, &end,
        &format!("SUMMARY:{}", ics_escape(&title)), &format!("DESCRIPTION:{}", ics_escape(&details)),
        "END:VEVENT", "END:VCALENDAR", "",
    ].join("\r\n");
    let dir = crate::config::dir().join("Shared");
    if std::fs::create_dir_all(&dir).is_err() { return false; }
    let p = dir.join(format!("Event {}.ics", stamp()));
    std::fs::write(&p, body).is_ok() && open(&p.display().to_string())
}

thread_local! {
    /// The share handler registered for the window (replaced on every share).
    static SHARE: std::cell::RefCell<Option<(DataTransferManager, i64)>> = const { std::cell::RefCell::new(None) };
}

/// The Windows share sheet with the crop as a bitmap (and the recognized text) for `hwnd`.
pub fn share_windows(hwnd: HWND, file: &Path, text: &str) -> windows::core::Result<()> {
    let interop = sys::ShareInterop::new()?;
    let dtm = interop.manager(hwnd)?;
    SHARE.with(|s| {
        if let Some((old, token)) = s.borrow_mut().take() { let _ = old.RemoveDataRequested(token); }
    });
    let sf = StorageFile::GetFileFromPathAsync(&HSTRING::from(file.as_os_str()))?.join()?;
    // the handler must be Send + Sync: hand the file over as an agile reference
    let sf = windows::core::AgileReference::new(&sf)?;
    let text = text.to_string();
    let handler = TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
        let Some(args) = args.as_ref() else { return Ok(()) };
        let data = args.Request()?.Data()?;
        data.Properties()?.SetTitle(&HSTRING::from("Cosmos Select"))?;
        if !text.is_empty() { data.SetText(&HSTRING::from(text.as_str()))?; }
        let sf = sf.resolve()?;
        data.SetBitmap(&RandomAccessStreamReference::CreateFromFile(&sf)?)?;
        Ok(())
    });
    let token = dtm.DataRequested(&handler)?;
    SHARE.with(|s| *s.borrow_mut() = Some((dtm, token)));
    interop.show(hwnd)
}
