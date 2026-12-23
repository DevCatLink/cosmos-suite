//! chattest <GalaxyChat.exe> <work dir>: runs Cosmos Chat on a hidden desktop with its own empty data folder.
//! Never touches the user's desktop, data or registry; everything it starts ends with it (job object).
use std::{path::Path, process::exit, thread::sleep, time::{Duration, Instant}};
use windows::{core::*, Win32::{Foundation::*, System::{JobObjects::*, StationsAndDesktops::*, Threading::*}, UI::{HiDpi::*, WindowsAndMessaging::*}}};
fn wz(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn ms(n: u64) { sleep(Duration::from_millis(n)) }
struct Find { pid: u32, hwnd: HWND }
unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL { unsafe {
    let f = &mut *(l.0 as *mut Find); let mut pid = 0; GetWindowThreadProcessId(h, Some(&mut pid));
    let mut b = [0u16; 64]; let n = GetClassNameW(h, &mut b) as usize;
    if pid == f.pid && String::from_utf16_lossy(&b[..n]) == "GalaxyStudio.Chat" { f.hwnd = h; }
    TRUE } }
unsafe fn spawn(exe: &str, args: &str, job: HANDLE) -> PROCESS_INFORMATION { unsafe {
    let mut name = wz("GalaxyChatTest"); let mut cmd = wz(&format!("\"{exe}\" {args}"));
    let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(name.as_mut_ptr()), ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    CreateProcessW(None, Some(PWSTR(cmd.as_mut_ptr())), None, None, false, CREATE_SUSPENDED, None, None, &si, &mut pi).expect("start");
    AssignProcessToJobObject(job, pi.hProcess).expect("job"); ResumeThread(pi.hThread); pi } }
unsafe fn window(desk: HDESK, pid: u32) -> HWND { unsafe {
    let mut f = Find { pid, hwnd: HWND::default() }; let t = Instant::now();
    while f.hwnd.is_invalid() && t.elapsed().as_secs() < 25 { ms(100); let _ = EnumDesktopWindows(Some(desk), Some(cb), LPARAM(&mut f as *mut _ as isize)); }
    if f.hwnd.is_invalid() { println!("FAIL no window"); return HWND::default() }
    println!("window after {} ms", t.elapsed().as_millis()); f.hwnd } }
fn main() { unsafe {
    let a: Vec<String> = std::env::args().collect();
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if let Ok(m) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("GalaxyStudio.Chat.SingleInstance")) { let _ = CloseHandle(m); println!("SKIP Cosmos Chat is open"); exit(9) }
    let dir = Path::new(&a[2]).join(format!("run{}", std::process::id())); let chat = dir.join("GalaxyStudio/Chat");
    std::fs::create_dir_all(chat.join("WebView2/EBWebView/acc7")).unwrap();
    let bad = b"{\"accounts\":[{\"id\":1,\"na\xff";
    std::fs::write(chat.join("state.json"), bad).unwrap();
    std::env::set_var("LOCALAPPDATA", &dir);
    let state = || -> serde_json::Value { serde_json::from_slice(&std::fs::read(chat.join("state.json")).unwrap_or_default()).unwrap_or_default() };
    let tabs = || state()["tabs"].as_array().map_or(0, |t| t.len());
    let mut fails = 0; let mut ok = |c: bool, m: String| { println!("{} {m}", if c { "ok  " } else { fails += 1; "FAIL" }); };
    let name = wz("GalaxyChatTest");
    let desk = CreateDesktopW(PCWSTR(name.as_ptr()), None, None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL.0, None).expect("desktop");
    SetThreadDesktop(desk).expect("thread desktop");
    let job = CreateJobObjectW(None, None).unwrap();
    let mut li = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default(); li.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    SetInformationJobObject(job, JobObjectExtendedLimitInformation, &li as *const _ as _, size_of_val(&li) as u32).unwrap();
    let alive = |p: &PROCESS_INFORMATION| WaitForSingleObject(p.hProcess, 0) == WAIT_TIMEOUT;
    let send = |h: HWND, m: u32, w: usize, l: isize| { let mut r = 0usize; SendMessageTimeoutW(h, m, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 5000, Some(&mut r)).0 != 0 };

    println!("-- first start, damaged state.json, old profile acc7");
    let p = spawn(&a[1], "", job); let h = window(desk, p.dwProcessId); ms(10000);
    ok(alive(&p), "running after 10 s".into());
    ok(std::fs::read(chat.join("state.damaged.json")).ok().as_deref() == Some(&bad[..]), "damaged file kept".into());
    ok(send(h, WM_ENDSESSION, 1, 0), "answers WM_ENDSESSION".into());
    ok(state()["accounts"][0]["id"].as_u64() == Some(8), format!("new account id {} (8 expected)", state()["accounts"][0]["id"]));
    let n0 = tabs(); println!("tabs: {n0}");

    println!("-- three quick clicks on +");
    let mut rc = RECT::default(); let _ = GetClientRect(h, &mut rc); let s = GetDpiForWindow(h) as f32 / 96.0;
    let plus = |n: usize| { let w = rc.right as f32 / s; let avail = w - 48.0 - 48.0 - 16.0 - 8.0 - 76.0; let tw = (avail / n.max(1) as f32 - 8.0).clamp(48.0, 240.0); 8.0 + n as f32 * (tw + 8.0) + 20.0 };
    for (i, m) in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN].into_iter().enumerate() {
        let l = ((plus(n0 + i) * s) as isize) | (((28.0 * s) as isize) << 16);
        send(h, m, 1, l); send(h, WM_LBUTTONUP, 0, l); ms(150);
    }
    ms(4000); send(h, WM_ENDSESSION, 1, 0);
    ok(tabs() == n0 + 3, format!("tabs {} ({} expected)", tabs(), n0 + 3));

    println!("-- second start hands over --new-tab");
    let t = Instant::now(); let q = spawn(&a[1], "--new-tab", job);
    ok(WaitForSingleObject(q.hProcess, 10000) == WAIT_OBJECT_0, format!("second process ended after {} ms", t.elapsed().as_millis()));
    ms(3000); send(h, WM_ENDSESSION, 1, 0); let n1 = tabs();
    ok(n1 == n0 + 4, format!("tabs {n1} ({} expected)", n0 + 4));

    println!("-- minimise, restore, close");
    let _ = ShowWindow(h, SW_SHOWMINNOACTIVE); ms(1500); let _ = ShowWindow(h, SW_SHOWNOACTIVATE); ms(1500);
    ok(alive(&p) && send(h, WM_NULL, 0, 0), "still answers".into());
    let t = Instant::now(); let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    let r = WaitForSingleObject(p.hProcess, 15000); let mut code = 0; let _ = GetExitCodeProcess(p.hProcess, &mut code);
    ok(r == WAIT_OBJECT_0 && code == 0, format!("closed after {} ms, exit code {code}", t.elapsed().as_millis()));
    if r != WAIT_OBJECT_0 { let _ = TerminateProcess(p.hProcess, 1); ms(500); }

    for i in 0..3 {
    if i > 0 { ms(500); }
    println!("-- start again {}", i + 1);
    let p = spawn(&a[1], "", job); let h = window(desk, p.dwProcessId); ms(5000);
    ok(alive(&p) && send(h, WM_NULL, 0, 0), "running after 5 s".into());
    send(h, WM_ENDSESSION, 1, 0); ok(tabs() == n1, format!("tabs restored: {} of {n1}", tabs()));
    let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    let t = Instant::now(); let r = WaitForSingleObject(p.hProcess, 15000); let mut code = 0; let _ = GetExitCodeProcess(p.hProcess, &mut code);
    ok(r == WAIT_OBJECT_0 && code == 0, format!("closed after {} ms, exit code {code}", t.elapsed().as_millis()));
    if r != WAIT_OBJECT_0 { let _ = TerminateProcess(p.hProcess, 1); ms(500); }
    }
    println!("{}", if fails == 0 { "ALL OK" } else { "SOME FAILED" });
    let _ = TerminateJobObject(job, 0); ms(1500); let _ = std::fs::remove_dir_all(&dir); exit(fails)
} }
