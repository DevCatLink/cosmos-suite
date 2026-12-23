// kbtest <gallery.exe> <work dir>: starts Gallery on its own hidden desktop with its own data and one test photo,
// presses keys and watches the photo's EXIF orientation. Never touches the clipboard or the user's desktop.
use std::{path::Path, process::exit, thread::sleep, time::{Duration, Instant}};
use windows::{core::*, Win32::{Foundation::*, System::{JobObjects::*, StationsAndDesktops::*, Threading::*}, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}}};
fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn ms(n: u64) { sleep(Duration::from_millis(n)) }
struct Find { pid: u32, hwnd: HWND }
unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL { unsafe {
    let f = &mut *(l.0 as *mut Find); let mut pid = 0; GetWindowThreadProcessId(h, Some(&mut pid));
    let mut b = [0u16; 64]; let n = GetWindowTextW(h, &mut b) as usize;
    if pid == f.pid && String::from_utf16_lossy(&b[..n]) == "Cosmos Gallery" { f.hwnd = h; }
    TRUE } }
fn orient(p: &Path) -> i32 { std::fs::read(p).ok().map(|b| b[OFF] as i32).unwrap_or(-1) }
const OFF: usize = include!("off.txt");
fn main() { unsafe {
    let a: Vec<String> = std::env::args().collect();
    let dir = Path::new(&a[2]); let photo = dir.join("test.jpg");
    std::fs::create_dir_all(dir.join("GalaxyStudio/Gallery")).unwrap();
    std::fs::write(&photo, include_bytes!("test.jpg")).unwrap();
    std::fs::write(dir.join("GalaxyStudio/Gallery/settings.json"), format!(r#"{{"whole_device":false,"exclude":[{}],"keys":{{"copy":[],"rotate":["Ctrl+C","Ctrl+V","T"],"rotate_left":["Ctrl+X"]}}}}"#,
        ('A'..='Z').map(|c| format!("\"{c}:\"")).collect::<Vec<_>>().join(","))).unwrap();
    let clip = windows::Win32::System::DataExchange::GetClipboardSequenceNumber();
    let mut name = w("GalaxyGalleryTest");
    let desk = CreateDesktopW(PCWSTR(name.as_ptr()), None, None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL.0, None).expect("desktop");
    SetThreadDesktop(desk).expect("thread desktop");
    std::env::set_var("LOCALAPPDATA", dir);
    let mut cmd = w(&format!("\"{}\" \"{}\"", a[1], photo.display()));
    let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(name.as_mut_ptr()), ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    CreateProcessW(None, Some(PWSTR(cmd.as_mut_ptr())), None, None, false, CREATE_SUSPENDED, None, None, &si, &mut pi).expect("start");
    let job = CreateJobObjectW(None, None).unwrap();
    let mut li = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default(); li.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    SetInformationJobObject(job, JobObjectExtendedLimitInformation, &li as *const _ as _, size_of_val(&li) as u32).unwrap();
    AssignProcessToJobObject(job, pi.hProcess).unwrap(); ResumeThread(pi.hThread);
    let mut f = Find { pid: pi.dwProcessId, hwnd: HWND::default() };
    let t = Instant::now();
    while f.hwnd.is_invalid() && t.elapsed().as_secs() < 20 { ms(200); let _ = EnumDesktopWindows(Some(desk), Some(cb), LPARAM(&mut f as *mut _ as isize)); }
    if f.hwnd.is_invalid() { println!("NO WINDOW"); exit(3) }
    ms(5000);
    let tid = GetWindowThreadProcessId(f.hwnd, None);
    println!("attach input: {}", AttachThreadInput(GetCurrentThreadId(), tid, true).as_bool());
    let key = |m: Option<u8>, vk: u8, ext: bool| {
        let mut st = [0u8; 256];
        if let Some(m) = m { st[m as usize] = 0x80; st[if m == 0x11 { 0xA2 } else { 0xA0 }] = 0x80; }
        st[vk as usize] = 0x80; let _ = SetKeyboardState(&st);
        let sc = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as isize;
        let l = 1 | sc << 16 | (ext as isize) << 24;
        let _ = PostMessageW(Some(f.hwnd), WM_KEYDOWN, WPARAM(vk as usize), LPARAM(l)); ms(500);
        st[vk as usize] = 0; let _ = SetKeyboardState(&st);
        let _ = PostMessageW(Some(f.hwnd), WM_KEYUP, WPARAM(vk as usize), LPARAM(l | 3 << 30)); ms(200);
        let _ = SetKeyboardState(&[0u8; 256]); ms(1000);
    };
    let show = |what: &str, before: i32| { let o = orient(&photo); println!("{what}: orientation {before} -> {o} ({})", if o != before { "worked" } else { "no effect" }); o };
    let mut o = orient(&photo);
    key(None, 0x54, false); o = show("T (control)", o);
    key(Some(0x11), 0x43, false); o = show("Ctrl+C", o);
    key(Some(0x11), 0x58, false); o = show("Ctrl+X", o);
    key(Some(0x11), 0x56, false); o = show("Ctrl+V", o);
    key(Some(0x10), 0x2E, true); println!("Shift+Delete: photo still there: {}", photo.exists());
    key(None, 0x54, false); o = show("T after Shift+Delete (no effect = the question is open)", o);
    key(None, 0x1B, false); println!("Esc: photo still there: {}", photo.exists());
    key(None, 0x54, false); show("T after Esc (worked = the question is closed)", o);
    let _ = AttachThreadInput(GetCurrentThreadId(), tid, false);
    // the photo stays open and nothing happens: this must cost next to nothing
    let cpu = || { let mut t = [FILETIME::default(); 4]; let [c, e, k, u] = &mut t; let _ = GetProcessTimes(pi.hProcess, c, e, k, u); (k.dwLowDateTime as u64 + u.dwLowDateTime as u64) / 10_000 };
    ms(5000); let c0 = cpu(); ms(20_000); println!("idle for 20 s with a photo open: {} ms CPU", cpu() - c0);
    let closing = Instant::now();
    let _ = PostMessageW(Some(f.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    let r = WaitForSingleObject(pi.hProcess, 10000); let mut c = 99; let _ = GetExitCodeProcess(pi.hProcess, &mut c);
    println!("closed by itself: {} after {} ms, exit code {c}, photo still there: {}", r == WAIT_OBJECT_0, closing.elapsed().as_millis(), photo.exists());
    let ix = std::fs::read_to_string(dir.join("GalaxyStudio/Gallery/index.jsonl")).unwrap_or_default();
    println!("photos in the test index: {}", ix.lines().filter(|l| l.contains("\"path\"")).count());
    println!("clipboard changes during the test: {}", windows::Win32::System::DataExchange::GetClipboardSequenceNumber() - clip);
} }
