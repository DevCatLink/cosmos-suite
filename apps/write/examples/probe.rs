//! Checks reading and locating text through UI Automation against a real Samsung Browser or Edge, on a
//! hidden desktop of its own: nothing shows up on screen, no focus is taken, no key is sent.
//! Writes probe.txt next to the exe. Not shipped.
#![cfg_attr(not(windows), allow(unused))]
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/win/field.rs"]
mod field;

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use std::fmt::Write;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::StationsAndDesktops::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::*;

    let dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let mut log = String::new();
    let tests = [("t1", "I has a dog.\nDas Auto ist schnel 😀 und die Haus.\nlast lien here", ["has", "schnel", "lien"]),
        ("t2", "", ["scans", "tipping", "Haus"]), ("t3", "", ["never", "read", "this"])];
    std::fs::write(dir.join("probe.html"), "<meta charset=utf-8><title>gwprobe</title><textarea id=t1 aria-label=t1 rows=6 cols=60 autofocus>I has a dog.\nDas Auto ist schnel 😀 und die Haus.\nlast lien here</textarea><div id=t2 aria-label=t2 role=textbox contenteditable><p>now it scans <b>life</b> what i am tipping</p><p><br></p><p>und 😀 die Haus</p></div><p id=t3 aria-label=t3 role=document tabindex=0>never read this</p>").unwrap();
    unsafe {
        let desk = CreateDesktopW(w!("GalaxyWriteProbe"), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x10000000, None).expect("desktop");
        SetThreadDesktop(desk).expect("set desktop");
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).expect("uia");
        let edge = ["C:\\Program Files\\Samsung\\Internet\\Application\\samsunginternet.exe", "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe", "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe"].into_iter().find(|p| std::path::Path::new(p).exists()).expect("edge");
        let url = format!("file:///{}", dir.join("probe.html").display().to_string().replace('\\', "/").replace(' ', "%20"));
        let cmd = format!("\"{edge}\" --user-data-dir=\"{}\" --no-first-run --no-default-browser-check --disable-sync --app=\"{url}\"", dir.join("probe-profile").display());
        let mut cmd: Vec<u16> = cmd.encode_utf16().chain([0]).collect();
        let mut name: Vec<u16> = "GalaxyWriteProbe\0".encode_utf16().collect();
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(name.as_mut_ptr()), ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        CreateProcessW(None, Some(PWSTR(cmd.as_mut_ptr())), None, None, false, PROCESS_CREATION_FLAGS(0), None, None, &si, &mut pi).expect("start edge");
        let t = Instant::now();
        let mut hwnd = HWND::default();
        while t.elapsed() < Duration::from_secs(25) {
            std::thread::sleep(Duration::from_millis(300));
            let mut h = HWND::default();
            while let Ok(n) = FindWindowExW(None, Some(h), w!("Chrome_WidgetWin_1"), None) {
                if n.is_invalid() { break; }
                let mut b = [0u16; 200]; let k = GetWindowTextW(n, &mut b) as usize;
                if String::from_utf16_lossy(&b[..k]).contains("gwprobe") { hwnd = n; break; }
                h = n;
            }
            if !hwnd.is_invalid() { break; }
        }
        let _ = writeln!(log, "window found: {} after {:?}", !hwnd.is_invalid(), t.elapsed());
        if !hwnd.is_invalid() {
            for (name, want, words) in tests {
                let mut el = None;
                for _ in 0..30 {
                    el = uia.ElementFromHandle(hwnd).and_then(|r| r.FindFirst(TreeScope_Descendants, &uia.CreatePropertyCondition(UIA_NamePropertyId, &windows::Win32::System::Variant::VARIANT::from(BSTR::from(name)))?)).ok();
                    if el.is_some() { break; }
                    std::thread::sleep(Duration::from_millis(300));
                }
                let Some(el) = el else { let _ = writeln!(log, "{name}: element not found"); continue };
                let f = match field::of_element(el) { Ok(f) => f, Err(e) => { let _ = writeln!(log, "{name}: {e}"); continue } };
                let t = Instant::now();
                let Some(r) = f.read() else { let _ = writeln!(log, "{name}: read failed"); continue };
                let _ = writeln!(log, "{name}: read {:?} caret {:?} in {:?}, expected text: {}, bounds {:?}", r.text, r.caret, t.elapsed(), want.is_empty() || r.text == want, f.bounds());
                for (k, w) in words.iter().enumerate() {
                    let Some(b) = r.text.find(w) else { let _ = writeln!(log, "  {w}: not in text"); continue };
                    let start = r.text[..b].chars().count();
                    let t = Instant::now();
                    let v = f.rects(k, start, w.chars().count(), w);
                    let _ = writeln!(log, "  {w} at {start}: {:?} in {:?}; again {:?}", v, t.elapsed(), { let t = Instant::now(); f.rects(k, start, w.chars().count(), w); t.elapsed() });
                    let sel = f.select_only(start, w);
                    let _ = writeln!(log, "    selects it: {sel}");
                }
            }
        }
        // only the Edge started here
        if !hwnd.is_invalid() { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); std::thread::sleep(Duration::from_secs(2)); }
        let _ = TerminateProcess(pi.hProcess, 0);
    }
    std::fs::write(dir.join("probe.txt"), log).unwrap();
}
