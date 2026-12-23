//! Small diagnostic log: %LOCALAPPDATA%\GalaxyStudio\Music\music.log (start-up failures, panics,
//! player and network errors). Never contains tokens or what was played. Kept under ~1 MB.

use std::io::Write;

pub fn path() -> std::path::PathBuf { crate::sys::data_dir().join("music.log") }

pub fn write(line: &str) {
    let p = path();
    let _ = std::fs::create_dir_all(crate::sys::data_dir());
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 1 << 20) { let _ = std::fs::rename(&p, p.with_extension("log.old")); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let _ = writeln!(f, "{}-{:02}-{:02} {:02}:{:02}:{:02}  {line}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    }
}

/// Show a message box (any thread).
pub fn message_box(text: &str) {
    let msg = windows::core::HSTRING::from(text);
    unsafe { windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &msg, windows::core::w!("Cosmos Music"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR | windows::Win32::UI::WindowsAndMessaging::MB_SETFOREGROUND); }
}

/// Panics (the release build aborts on panic) are logged and shown instead of vanishing silently.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown error".into());
        let at = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("main").to_string();
        write(&format!("PANIC in thread '{thread}': {msg}{at}"));
        message_box(&format!("Cosmos Music stopped because of an internal error:\n\n{msg}{at}\n\nDetails were saved to {}", path().display()));
    }));
}
