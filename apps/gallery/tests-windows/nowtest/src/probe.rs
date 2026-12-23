//! `nowtest probe <work dir>`: where does Windows accept a media session? An invisible window reports one from its
//! own thread or from a worker thread, on the normal and on a hidden desktop.
use super::*;
use windows::{Media::*, Win32::{System::WinRT::ISystemMediaTransportControlsInterop, UI::Shell::SetCurrentProcessExplicitAppUserModelID}};

const PROBE: PCWSTR = w!("GalaxyStudio.GalleryProbe");

fn report(h: isize) -> Result<SystemMediaTransportControls> { unsafe {
    let i: ISystemMediaTransportControlsInterop = factory::<SystemMediaTransportControls, _>()?;
    let c: SystemMediaTransportControls = i.GetForWindow(HWND(h as _))?;
    c.SetIsPlayEnabled(true)?; c.SetIsPauseEnabled(true)?; c.SetIsEnabled(true)?;
    let d = c.DisplayUpdater()?; d.SetType(MediaPlaybackType::Music)?; d.MusicProperties()?.SetTitle(h!("Gallery probe"))?; d.Update()?;
    c.SetPlaybackStatus(MediaPlaybackStatus::Playing)?;
    Ok(c)
} }

pub fn child(worker: bool, out: &str) { unsafe {
    let _ = SetCurrentProcessExplicitAppUserModelID(PROBE);
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let h = CreateWindowExW(Default::default(), w!("STATIC"), w!("Gallery probe"), WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, None, None, None, None).unwrap().0 as isize;
    let (o, say) = (out.to_string(), |o: &str, r: &Result<SystemMediaTransportControls>| { let _ = std::fs::write(o, match r { Ok(_) => "no error".into(), Err(e) => format!("{e:?}") }); });
    let _keep = if worker { std::thread::spawn(move || { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); let r = report(h); say(&o, &r); ms(6000); drop(r); }); None }
        else { let r = report(h); say(&o, &r); Some(r) };
    let t = Instant::now(); let mut m = MSG::default();
    while t.elapsed().as_secs() < 5 { while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); } ms(10); }
} }

pub fn run(dir: &Path) { unsafe {
    std::fs::create_dir_all(dir).unwrap();
    CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
    let m = Manager::RequestAsync().unwrap().join().unwrap();
    let mut name = w("GalaxyGalleryTest");
    let _desk = CreateDesktopW(PCWSTR(name.as_ptr()), None, None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL.0, None).expect("desktop");
    let me = std::env::current_exe().unwrap();
    for hidden in [false, true] { for worker in ["window", "worker"] {
        let out = dir.join(format!("{worker}-{hidden}.txt"));
        let mut cmd = w(&format!("\"{}\" probe-child {worker} \"{}\"", me.display(), out.display()));
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: if hidden { PWSTR(name.as_mut_ptr()) } else { PWSTR::null() }, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        CreateProcessW(None, Some(PWSTR(cmd.as_mut_ptr())), None, None, false, CREATE_NO_WINDOW, None, None, &si, &mut pi).expect("start");
        let t = Instant::now(); let mut seen = None;
        while seen.is_none() && t.elapsed().as_secs() < 4 {
            seen = m.GetSessions().unwrap().into_iter().filter_map(|s| s.SourceAppUserModelId().ok()).map(|a| a.to_string_lossy()).find(|a| a.contains("Probe") || a.contains("nowtest"));
            ms(50);
        }
        println!("{} desktop, called from the {worker} thread: session {seen:?} after {} ms; {}", if hidden { "hidden" } else { "normal" }, t.elapsed().as_millis(), std::fs::read_to_string(&out).unwrap_or_default());
        WaitForSingleObject(pi.hProcess, 8000); ms(500);
    } }
} }
