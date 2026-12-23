//! Small diagnostic log: %LOCALAPPDATA%\GalaxyStudio\Mail\mail.log (start-up failures, panics,
//! sync errors). Never contains passwords, tokens or message contents. Kept under ~1 MB.

use std::io::Write;

pub fn path() -> std::path::PathBuf { crate::mail::data_dir().join("mail.log") }

pub fn write(line: &str) {
    let p = path();
    let _ = std::fs::create_dir_all(crate::mail::data_dir());
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 1 << 20) { let _ = std::fs::rename(&p, p.with_extension("log.old")); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let now = crate::mail::util::now();
        let t = now + crate::mail::util::offset_at(now);
        let (s, d) = (t.rem_euclid(86_400), t.div_euclid(86_400));
        let (y, m, day, _) = crate::mail::util::civil(d);
        let _ = writeln!(f, "{y}-{m:02}-{day:02} {:02}:{:02}:{:02}  {line}", s / 3600, s / 60 % 60, s % 60);
    }
}

/// Show a message box (any thread).
pub fn message_box(text: &str) {
    let msg = windows::core::HSTRING::from(text);
    unsafe { windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &msg, windows::core::w!("Cosmos Mail"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR | windows::Win32::UI::WindowsAndMessaging::MB_SETFOREGROUND); }
}

/// Panics (the release build aborts on panic) are logged and shown instead of vanishing silently.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown error".into());
        let at = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("main").to_string();
        write(&format!("PANIC in thread '{thread}': {msg}{at}"));
        message_box(&format!("Cosmos Mail stopped because of an internal error:\n\n{msg}{at}\n\nDetails were saved to {}", path().display()));
    }));
}
