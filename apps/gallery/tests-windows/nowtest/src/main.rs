// nowtest <gallery.exe> <work dir>: starts Gallery on its own hidden desktop with its own data, silent test videos
// and two test photos, and controls it only through Windows' media session (what the Now Bar uses).
use std::{path::Path, thread::sleep, time::{Duration, Instant}};
use windows::{core::*, Media::Control::*, Win32::{Foundation::*, System::{Com::*, JobObjects::*, StationsAndDesktops::*, Threading::*}, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}}};
mod probe;
type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;
const ID: &str = "GalaxyStudio.Gallery";
fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn ms(n: u64) { sleep(Duration::from_millis(n)) }
struct Find { pid: u32, hwnd: HWND }
unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL { unsafe {
    let f = &mut *(l.0 as *mut Find); let mut pid = 0; GetWindowThreadProcessId(h, Some(&mut pid));
    let mut b = [0u16; 64]; let n = GetWindowTextW(h, &mut b) as usize;
    if pid == f.pid && String::from_utf16_lossy(&b[..n]) == "Cosmos Gallery" { f.hwnd = h; }
    TRUE } }
fn session(m: &Manager) -> Option<Session> { m.GetSessions().ok()?.into_iter().find(|s| s.SourceAppUserModelId().is_ok_and(|a| a.to_string_lossy() == ID)) }
#[derive(Default, Debug, Clone)]
struct Now { title: String, text: String, playing: bool, pos: f64, len: f64, next: bool, seek: bool, pic: u64 }
fn read(m: &Manager) -> Option<Now> {
    let s = session(m)?;
    let p = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let i = s.GetPlaybackInfo().ok()?; let c = i.Controls().ok()?; let t = s.GetTimelineProperties().ok()?;
    Some(Now { title: p.Title().ok()?.to_string_lossy(), text: p.Artist().ok()?.to_string_lossy(),
        playing: i.PlaybackStatus().ok()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        pos: t.Position().ok()?.duration as f64 / 1e7, len: t.EndTime().ok()?.duration as f64 / 1e7,
        next: c.IsNextEnabled().ok()?, seek: c.IsPlaybackPositionEnabled().ok()?,
        pic: p.Thumbnail().ok().and_then(|r| r.OpenReadAsync().ok()?.join().ok()?.Size().ok()).unwrap_or(0) })
}
struct Test { m: Manager, bad: u32 }
impl Test {
    /// Waits up to `secs` until `ok` holds.
    fn check(&mut self, what: &str, secs: f64, ok: impl Fn(&Option<Now>) -> bool) {
        let t = Instant::now();
        loop {
            let n = read(&self.m);
            if ok(&n) { println!("ok   {what} ({} ms): {n:?}", t.elapsed().as_millis()); return; }
            if t.elapsed().as_secs_f64() > secs { println!("FAIL {what}: {n:?}"); self.bad += 1; return; }
            ms(50);
        }
    }
    fn run(&self, f: impl Fn(&Session)) { match session(&self.m) { Some(s) => f(&s), None => println!("     (no session)") } }
}
struct Gallery { pi: PROCESS_INFORMATION, hwnd: HWND, _job: HANDLE }
unsafe fn start(exe: &str, file: &Path, desk: HDESK, name: &mut [u16]) -> Gallery { unsafe {
    let mut cmd = w(&format!("\"{exe}\" \"{}\"", file.display()));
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
    if f.hwnd.is_invalid() { println!("NO WINDOW"); std::process::exit(3) }
    Gallery { pi, hwnd: f.hwnd, _job: job }
} }
unsafe fn stop(g: &Gallery) { unsafe {
    let t = Instant::now(); let _ = PostMessageW(Some(g.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    let r = WaitForSingleObject(g.pi.hProcess, 10000); let mut c = 99; let _ = GetExitCodeProcess(g.pi.hProcess, &mut c);
    println!("     closed by itself: {} after {} ms, exit code {c}", r == WAIT_OBJECT_0, t.elapsed().as_millis());
} }
unsafe fn key(h: HWND, vk: u16) { unsafe {
    let l = 1 | (MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as isize) << 16;
    let _ = PostMessageW(Some(h), WM_KEYDOWN, WPARAM(vk as usize), LPARAM(l)); ms(100);
    let _ = PostMessageW(Some(h), WM_KEYUP, WPARAM(vk as usize), LPARAM(l | 3 << 30));
} }
fn main() { unsafe {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "probe-child" { return probe::child(a[2] == "worker", &a[3]); }
    let dir = Path::new(&a[2]);
    if a[1] == "probe" { return probe::run(dir); }
    let data = dir.join("GalaxyStudio/Gallery");
    std::fs::create_dir_all(&data).unwrap();
    let (v, p) = (dir.join("videos"), dir.join("photos"));
    for d in [&v, &p] { std::fs::create_dir_all(d).unwrap(); }
    std::fs::write(v.join("a.mp4"), include_bytes!("a.mp4")).unwrap(); std::fs::write(v.join("c.mp4"), include_bytes!("b.mp4")).unwrap();
    std::fs::write(v.join("b.jpg"), include_bytes!("c.jpg")).unwrap();
    std::fs::write(p.join("c.jpg"), include_bytes!("c.jpg")).unwrap(); std::fs::write(p.join("d.jpg"), include_bytes!("d.jpg")).unwrap();
    std::fs::write(data.join("settings.json"), format!(r#"{{"whole_device":false,"muted":true,"slide_secs":3.0,"keys":{{"copy":[]}},"exclude":[{}]}}"#,
        ('A'..='Z').map(|c| format!("\"{c}:\"")).collect::<Vec<_>>().join(","))).unwrap();
    CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
    let mut name = w("GalaxyGalleryTest");
    let desk = CreateDesktopW(PCWSTR(name.as_ptr()), None, None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL.0, None).expect("desktop");
    std::env::set_var("LOCALAPPDATA", dir);
    let m = Manager::RequestAsync().unwrap().join().unwrap();
    let busy = m.GetSessions().unwrap().into_iter().filter(|s| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)).count();
    println!("other players playing now: {busy}");
    let mut t = Test { m, bad: 0 };
    let is = |f: fn(&Now) -> bool| move |n: &Option<Now>| n.as_ref().is_some_and(f);

    println!("-- video");
    let g = start(&a[1], &v.join("a.mp4"), desk, &mut name);
    t.check("video shows up with picture and length", 15.0, is(|n| n.title == "a.mp4" && n.playing && n.pic > 0 && n.next && n.seek && (n.len - 40.0).abs() < 0.5));
    t.run(|s| { let _ = s.TryTogglePlayPauseAsync().unwrap().join(); });
    t.check("pause", 3.0, is(|n| !n.playing));
    t.run(|s| { let _ = s.TryChangePlaybackPositionAsync(250_000_000).unwrap().join(); });
    t.check("jump to 25 s", 3.0, is(|n| (n.pos - 25.0).abs() < 0.6));
    t.run(|s| { let _ = s.TryTogglePlayPauseAsync().unwrap().join(); });
    t.check("play", 3.0, is(|n| n.playing));
    t.run(|s| { let _ = s.TrySkipNextAsync().unwrap().join(); });
    t.check("next video, past the photo", 6.0, is(|n| n.title == "c.mp4" && n.playing && n.pic > 0 && n.len > 39.0));
    let _ = ShowWindowAsync(g.hwnd, SW_SHOWMINNOACTIVE); ms(1000);
    println!("     minimized: {}", IsIconic(g.hwnd).as_bool());
    t.run(|s| { let _ = s.TryTogglePlayPauseAsync().unwrap().join(); });
    t.check("pause while minimized", 3.0, is(|n| !n.playing));
    t.run(|s| { let _ = s.TrySkipPreviousAsync().unwrap().join(); });
    t.check("previous video while minimized", 6.0, is(|n| n.title == "a.mp4" && n.playing && n.len > 39.0));
    let _ = ShowWindowAsync(g.hwnd, SW_SHOWNOACTIVATE); ms(1000);
    key(g.hwnd, 0x1B);
    t.check("Esc: gone from the Now Bar", 4.0, |n| n.is_none());
    stop(&g);

    println!("-- slideshow");
    let g = start(&a[1], &p.join("c.jpg"), desk, &mut name);
    ms(4000);
    t.check("a photo alone isn't in the Now Bar", 0.0, |n| n.is_none());
    key(g.hwnd, VK_F5.0);
    if busy > 0 { t.check("stays out while something else plays", 0.0, |n| n.is_none()); }
    else {
        t.check("slideshow shows up", 5.0, is(|n| n.text.starts_with("Slideshow") && n.playing && n.pic > 0 && n.next));
        let first = read(&t.m).map(|n| n.title).unwrap_or_default();
        let f = first.clone(); t.check("next photo by itself", 5.0, move |n| n.as_ref().is_some_and(|n| n.title != f));
        let _ = ShowWindowAsync(g.hwnd, SW_SHOWMINNOACTIVE);
        let f = first.clone(); t.check("goes on while minimized", 5.0, move |n| n.as_ref().is_some_and(|n| n.title == f));
        t.run(|s| { let _ = s.TryTogglePlayPauseAsync().unwrap().join(); });
        t.check("pause", 3.0, is(|n| !n.playing));
        let held = read(&t.m).map(|n| n.title).unwrap_or_default(); ms(4500);
        let h = held.clone(); t.check("stays on its photo", 0.0, move |n| n.as_ref().is_some_and(|n| n.title == h && !n.playing));
        t.run(|s| { let _ = s.TrySkipNextAsync().unwrap().join(); });
        t.check("next while paused", 3.0, move |n| n.as_ref().is_some_and(|n| n.title != held));
        let _ = ShowWindowAsync(g.hwnd, SW_SHOWNOACTIVATE); ms(1000);
        key(g.hwnd, VK_SPACE.0);
        t.check("Space goes on", 3.0, is(|n| n.playing));
        key(g.hwnd, 0x1B);
        t.check("Esc: gone from the Now Bar", 4.0, |n| n.is_none());
    }
    stop(&g);
    let log = std::fs::read_to_string(data.join("gallery.log")).unwrap_or_default();
    println!("gallery.log: {}", if log.is_empty() { "empty" } else { &log });
    println!("{} checks failed", t.bad);
    std::process::exit(t.bad.min(1) as i32);
} }
