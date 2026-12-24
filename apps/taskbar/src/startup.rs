//! Cosmos Shell (no Explorer): start the user's startup programs once per sign-in, the way
//! Explorer does. Without Explorer nobody processes them.
//!
//! - HKCU and HKLM `Software\Microsoft\Windows\CurrentVersion\Run` (and HKLM's WOW6432Node Run),
//!   skipping entries switched off in Task Manager / Settings ("StartupApproved": an odd first
//!   byte = disabled), and our own `GalaxyTaskbar` entry (we're already running).
//! - `RunOnce` (HKCU, HKLM): run, then delete the value before running it, like Explorer
//!   (HKLM needs admin to delete: then it's left for Explorer and not run, to never repeat it).
//! - The Startup folders (user and all users), also honouring StartupApproved\StartupFolder.
//!
//! "Once per sign-in": the logon session's id (TokenStatistics.AuthenticationId) is remembered in
//! %LOCALAPPDATA%\GalaxyStudio\Taskbar\startup-session.txt, so a restarted shell (watchdog) doesn't
//! start everything twice. Runs on its own EcoQoS thread, 400 ms between programs.

use std::path::PathBuf;

use windows::Win32::System::Registry::*;
use windows::core::HSTRING;

fn log(s: &str) { crate::modules::log(&format!("shell: {s}")); }

/// The logon session id of this sign-in.
fn session_id() -> Option<String> {
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = Default::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut st = TOKEN_STATISTICS::default();
        let mut n = 0u32;
        let ok = GetTokenInformation(tok, TokenStatistics, Some(&mut st as *mut _ as _), std::mem::size_of::<TOKEN_STATISTICS>() as u32, &mut n).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(tok);
        ok.then(|| format!("{:x}-{:x}", st.AuthenticationId.HighPart, st.AuthenticationId.LowPart))
    }
}

fn marker() -> PathBuf { crate::config::suite_dir().join("Taskbar").join("startup-session.txt") }

/// (value name, data) of a REG_SZ / REG_EXPAND_SZ list key.
fn values(root: HKEY, path: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), Some(0), KEY_READ, &mut k).is_err() { return out; }
        for i in 0.. {
            let mut name = [0u16; 512];
            let mut nlen = name.len() as u32;
            let mut data = vec![0u8; 8192];
            let mut dlen = data.len() as u32;
            let mut ty = 0u32;
            let r = RegEnumValueW(k, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut nlen, None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut dlen));
            if r == windows::Win32::Foundation::ERROR_MORE_DATA { continue; } // an oversized entry: not a command
            if r.is_err() { break; }
            if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 { continue; }
            let w: Vec<u16> = data[..dlen as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
            out.push((String::from_utf16_lossy(&name[..nlen as usize]), String::from_utf16_lossy(&w)));
        }
        let _ = RegCloseKey(k);
    }
    out
}

/// Disabled in StartupApproved? (binary value whose first byte is odd: 0x03, 0x07…)
fn disabled(root: HKEY, sub: &str, name: &str) -> bool {
    let path = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{sub}");
    let mut buf = [0u8; 16];
    let mut n = buf.len() as u32;
    let r = unsafe { RegGetValueW(root, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) };
    r.is_ok() && n > 0 && buf[0] & 1 == 1
}

fn delete_value(root: HKEY, path: &str, name: &str) -> bool {
    unsafe { RegDeleteKeyValueW(root, &HSTRING::from(path), &HSTRING::from(name)).is_ok() }
}

/// Split a command line into program and arguments, with %VARS% expanded.
fn split(cmd: &str) -> (String, String) {
    let cmd = expand(cmd.trim());
    if let Some(rest) = cmd.strip_prefix('"')
        && let Some(i) = rest.find('"') { return (rest[..i].to_string(), rest[i + 1..].trim().to_string()); }
    // unquoted: up to ".exe" (paths with spaces), else the first space
    let l = cmd.to_ascii_lowercase(); // (keeps the byte positions)
    if let Some(i) = l.find(".exe") { return (cmd[..i + 4].to_string(), cmd[i + 4..].trim().to_string()); }
    match cmd.split_once(' ') { Some((a, b)) => (a.to_string(), b.trim().to_string()), None => (cmd, String::new()) }
}

/// %VAR% → its value (unknown variables stay as they are, like Windows does).
fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let name = &after[..j];
                match std::env::var(name) { Ok(v) if !name.is_empty() => out.push_str(&v), _ => { out.push('%'); out.push_str(name); out.push('%'); } }
                rest = &after[j + 1..];
            }
            None => { out.push('%'); rest = after; }
        }
    }
    out.push_str(rest);
    out
}

fn ours(name: &str, cmd: &str) -> bool {
    name.eq_ignore_ascii_case("GalaxyTaskbar") || cmd.to_lowercase().contains("galaxytaskbar.exe")
}

/// Does this program run already? Also true for "Update.exe --processStart App.exe".
fn running(exe: &str, args: &str) -> bool {
    let name = |s: &str| s.trim_matches('"').rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase();
    let mut names = vec![name(exe)];
    names.extend(args.split_whitespace().map(name).filter(|n| n.ends_with(".exe")));
    let names: Vec<&str> = names.iter().map(|s| s.as_str()).filter(|n| !matches!(*n, "" | "rundll32.exe" | "cmd.exe" | "powershell.exe")).collect();
    !crate::shellmode::pids_of(&names).is_empty()
}

fn start(cmd: &str, what: &str) {
    let (exe, args) = split(cmd);
    if running(&exe, &args) { log(&format!("{what} runs already")); return; }
    let dir = std::path::Path::new(&exe).parent().map(|p| p.to_string_lossy().to_string());
    crate::shell::run_in(&exe, &args, dir.as_deref());
    log(&format!("started {what}"));
    std::thread::sleep(std::time::Duration::from_millis(400));
}

/// The programs of the Run keys, without ourselves: (key, name, command, turned off in startup apps).
fn run_entries() -> Vec<(&'static str, String, String, bool)> {
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let mut out = Vec::new();
    for (root, path, approved, label) in [
        (HKEY_CURRENT_USER, RUN, "Run", "HKCU"),
        (HKEY_LOCAL_MACHINE, RUN, "Run", "HKLM"),
        (HKEY_LOCAL_MACHINE, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "Run32", "HKLM32"),
    ] {
        for (name, cmd) in values(root, path) {
            if ours(&name, &cmd) { continue; }
            let off = disabled(HKEY_CURRENT_USER, approved, &name) || disabled(HKEY_LOCAL_MACHINE, approved, &name);
            out.push((label, name, cmd, off));
        }
    }
    out
}

/// Wait until Windows' app host has started its share of the Run keys. It takes one after the other
/// (all of them within 14 s on the Book4 Edge), so: until every program runs, or none has been added
/// for a while. A program that ends again by itself doesn't hold this up.
fn wait_for_host() -> std::collections::HashSet<String> {
    let t0 = std::time::Instant::now();
    let mut seen = std::collections::HashSet::new();
    let mut last = t0;
    loop {
        let wanted: Vec<_> = run_entries().into_iter().filter(|e| !e.3).collect();
        for (label, name, cmd, _) in &wanted {
            let (exe, args) = split(cmd);
            if running(&exe, &args) && seen.insert(format!("{label}\\{name}")) { last = std::time::Instant::now(); }
        }
        if host_done(wanted.len(), seen.len(), t0.elapsed().as_secs(), last.elapsed().as_secs()) { break; }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    log(&format!("startup items: {} run after {} s", seen.len(), t0.elapsed().as_secs()));
    seen
}

/// `quiet`: seconds since the last new program. Before the first one it may take longer.
fn host_done(wanted: usize, seen: usize, waited: u64, quiet: u64) -> bool {
    seen >= wanted || waited >= 90 || quiet >= if seen == 0 { 40 } else { 12 }
}

/// Run everything once for this sign-in (call from the shell child; returns at once).
pub fn run_once_per_sign_in() {
    std::thread::Builder::new().name("startup-items".into()).spawn(|| {
        crate::power::eco_thread();
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let Some(id) = session_id() else { log("startup items: no session id; not started"); return };
        if std::fs::read_to_string(marker()).ok().as_deref() == Some(id.as_str()) {
            log("startup items: already started in this sign-in (shell restarted)");
            return;
        }
        let _ = std::fs::write(marker(), &id);
        log("startup items: starting");
        // give the desktop and the tray host a moment, like Explorer's startup delay
        std::thread::sleep(std::time::Duration::from_secs(2));
        // Windows' app host works through the Run keys itself: then only what it leaves out is ours
        let seen = if crate::shellmode::host_is_shell() { wait_for_host() } else { Default::default() };
        const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
        // RunOnce first (Explorer's order); delete the value before running it
        for (root, label) in [(HKEY_LOCAL_MACHINE, "HKLM"), (HKEY_CURRENT_USER, "HKCU")] {
            for (name, cmd) in values(root, RUN_ONCE) {
                if !delete_value(root, RUN_ONCE, &name) { log(&format!("RunOnce {label}\\{name}: can't delete it (needs admin); left for Explorer")); continue; }
                start(&cmd, &format!("RunOnce {label}\\{name}"));
            }
        }
        for (label, name, cmd, off) in run_entries() {
            // (one that ran and has ended since is done)
            if seen.contains(&format!("{label}\\{name}")) { log(&format!("{label}\\{name} was started by Windows")); }
            else if off { log(&format!("skipped {label}\\{name} (turned off in startup apps)")); } else { start(&cmd, &format!("{label}\\{name}")); }
        }
        // the Startup folders
        let dirs: Vec<(PathBuf, HKEY)> = [
            std::env::var_os("APPDATA").map(|a| (PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup"), HKEY_CURRENT_USER)),
            std::env::var_os("ProgramData").map(|a| (PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\StartUp"), HKEY_LOCAL_MACHINE)),
        ].into_iter().flatten().collect();
        for (d, root) in dirs {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if name.eq_ignore_ascii_case("desktop.ini") || ours(&name, &p.to_string_lossy()) { continue; }
                if disabled(root, "StartupFolder", &name) { log(&format!("skipped Startup\\{name} (turned off in startup apps)")); continue; }
                crate::shell::open_path(&p.to_string_lossy());
                log(&format!("started Startup\\{name}"));
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
        }
        log("startup items: done");
    }).ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_only_as_long_as_the_host_works() {
        assert!(host_done(0, 0, 0, 0));
        assert!(host_done(8, 8, 14, 0));
        assert!(!host_done(8, 3, 14, 5));
        assert!(host_done(8, 7, 26, 12));
        assert!(!host_done(8, 0, 30, 30)); // a slow sign-in: it hasn't begun yet
        assert!(host_done(8, 0, 40, 40));
        assert!(host_done(8, 7, 90, 1));
    }
}
