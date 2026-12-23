//! Cosmos Share (Quick Share + Cosmos Link) running inside the taskbar process (cargo feature
//! `share`, on by default; linking it makes this build GPL-3.0, see `ABOUT`). The library has its
//! own threads; its pages are drawn in the Control Center (`Page`), its pop-ups are its own windows. Without the feature every call here is a no-op.

pub const WM_SHARE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 14;
/// Share wants to be seen: open the Control Center with its pages.
pub const WM_SHARE_OPEN: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 15;

#[cfg(feature = "share")]
mod imp {
    use std::sync::Mutex;
    use std::sync::mpsc::{Sender, channel};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, PostMessageW};

    pub use galaxy_share::{OpenPage, ShareState};
    pub const ABOUT: &str = galaxy_share::LICENSE_NOTE;

    /// Everything that touches galaxy_share runs on this worker: Share's own locks can be held by
    /// its network threads for a while, and the bar's UI thread must never wait on them.
    enum Cmd { Start(isize), Stop, Refresh, Visible(bool), Open(OpenPage), Files(Vec<std::path::PathBuf>) }

    static TX: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);
    /// Last known state, read by the UI thread without blocking.
    static CACHE: Mutex<Option<ShareState>> = Mutex::new(None);

    fn send(c: Cmd) {
        let mut g = TX.lock().unwrap();
        if g.is_none() {
            let (tx, rx) = channel::<Cmd>();
            std::thread::Builder::new().name("share-host".into()).spawn(move || {
                let mut handle: Option<galaxy_share::ShareHandle> = None;
                let mut bar = 0isize;
                while let Ok(c) = rx.recv() {
                    match c {
                        Cmd::Start(b) => {
                            if handle.is_some() { continue; }
                            bar = b;
                            let t = TX.lock().unwrap().clone();
                            let hooks = galaxy_share::HostHooks {
                                hosted: true,
                                // state changed: fetch it here (not on Share's thread, not on the UI)
                                on_change: Some(Box::new(move || { if let Some(t) = &t { let _ = t.send(Cmd::Refresh); } })),
                                // phone notifications are shown by our own banners (one pop-up, not two)
                                on_toast: Some(Box::new(|t| matches!(t, galaxy_share::ToastInfo::Notification { .. }))),
                                // Share has no window of its own here: it lives in the Control Center
                                on_open: Some(Box::new(move || unsafe { PostMessageW(Some(HWND(b as _)), super::WM_SHARE_OPEN, WPARAM(0), LPARAM(0)) }.is_ok())),
                                popup_anchor: Some(Box::new(move || {
                                    let mut r = windows::Win32::Foundation::RECT::default();
                                    unsafe { GetWindowRect(HWND(b as _), &mut r).ok()? };
                                    Some((r.right - 8, r.top - 8))
                                })),
                                ..Default::default()
                            };
                            // may wait a few seconds for a standalone GalaxyShare.exe to hand over
                            if let Ok(h) = galaxy_share::start(hooks) { *CACHE.lock().unwrap() = Some(h.state()); handle = Some(h); }
                        }
                        Cmd::Stop => { if let Some(h) = handle.take() { h.stop(); } *CACHE.lock().unwrap() = None; }
                        Cmd::Refresh => { if let Some(h) = &handle { let s = h.state(); *CACHE.lock().unwrap() = Some(s); } }
                        Cmd::Visible(on) => { if let Some(h) = &handle { h.set_visible(on); } }
                        Cmd::Open(p) => { if let Some(h) = &handle { h.open_window(p); } }
                        Cmd::Files(f) => { if let Some(h) = &handle { h.send_files(f); } }
                    }
                    if bar != 0 { unsafe { let _ = PostMessageW(Some(HWND(bar as _)), super::WM_SHARE, WPARAM(0), LPARAM(0)); } }
                }
            }).ok();
            *g = Some(tx);
        }
        if let Some(tx) = g.as_ref() { let _ = tx.send(c); }
    }

    /// Cosmos Share's own pages, drawn in the Control Center (only while hosted).
    pub struct Page(galaxy_share::Embedded);

    impl Page {
        pub fn new() -> Option<Page> { hosted().then(|| Page(galaxy_share::Embedded::new())) }
        pub fn open_page(&mut self, p: OpenPage) { self.0.open_page(p); }
        /// True: the back arrow was tapped.
        pub fn ui(&mut self, ui: &mut egui::Ui) -> bool { self.0.ui(ui) }
        pub fn set_open(&mut self, on: bool) { self.0.set_open(on); }
        pub fn drop_files(&mut self, files: Vec<std::path::PathBuf>, at: egui::Pos2) { self.0.drop_files(files, Some(at)); }
    }

    pub fn start(bar: HWND) { send(Cmd::Start(bar.0 as isize)); }
    pub fn stop() { send(Cmd::Stop); }
    pub fn state() -> Option<ShareState> { CACHE.lock().unwrap().clone() }
    pub fn hosted() -> bool { CACHE.lock().unwrap().is_some() }
    pub fn set_visible(on: bool) { send(Cmd::Visible(on)); }
    pub fn open(page: OpenPage) { send(Cmd::Open(page)); }
    pub fn send_files(files: Vec<std::path::PathBuf>) { send(Cmd::Files(files)); }
}

#[cfg(not(feature = "share"))]
mod imp {
    #[derive(Clone, Default)]
    pub struct ShareState { pub visible: bool, pub phone_connected: bool, pub phone_name: String, pub phone_battery: Option<u8>, pub phone_charging: bool, pub nearby: Vec<String> }
    pub enum OpenPage { Home, Phone, History }
    pub const ABOUT: &str = "";
    pub struct Page;
    impl Page {
        pub fn new() -> Option<Page> { None }
        pub fn open_page(&mut self, _: OpenPage) {}
        pub fn ui(&mut self, _: &mut egui::Ui) -> bool { true }
        pub fn set_open(&mut self, _: bool) {}
        pub fn drop_files(&mut self, _: Vec<std::path::PathBuf>, _: egui::Pos2) {}
    }
    pub fn start(_: windows::Win32::Foundation::HWND) {}
    pub fn stop() {}
    pub fn state() -> Option<ShareState> { None }
    pub fn hosted() -> bool { false }
    pub fn set_visible(_: bool) {}
    pub fn open(_: OpenPage) {}
    pub fn send_files(_: Vec<std::path::PathBuf>) {}
}

pub use imp::*;
