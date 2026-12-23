//! Cosmos Record's controls hosted in the taskbar process (cargo feature `record`, on by default).
//! The library runs its own UI thread (raw Win32, no winit) and registers its own hotkeys
//! (Ctrl+Shift+R, Ctrl+Alt+Shift+S, Ctrl+Shift+B); the capture/encode engine stays a separate
//! `GalaxyRecord.exe --engine` process started only while recording. The bar only reads a cached
//! state (refreshed on WM_RECORD) and pushes commands, so it never waits on the recorder.

pub const WM_RECORD: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 33;

#[cfg(feature = "record")]
mod imp {
    use std::sync::Mutex;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, PostMessageW};

    pub use galaxy_record::{Phase, RecordState};
    static REC: Mutex<Option<galaxy_record::RecordHandle>> = Mutex::new(None);

    /// Start the controls on a helper thread (a standalone GalaxyRecord.exe that is busy recording
    /// refuses to hand over: try again every minute, a few times).
    pub fn start(bar: HWND) {
        let b = bar.0 as isize;
        std::thread::Builder::new().name("record-host".into()).spawn(move || {
            for _ in 0..10 {
                let hooks = galaxy_record::HostHooks {
                    hosted: true,
                    on_change: Some(Box::new(move || unsafe { let _ = PostMessageW(Some(HWND(b as _)), super::WM_RECORD, WPARAM(0), LPARAM(0)); })),
                    popup_anchor: Some(Box::new(move || {
                        let mut r = windows::Win32::Foundation::RECT::default();
                        unsafe { GetWindowRect(HWND(b as _), &mut r).ok()? };
                        Some((r.right - 8, r.top - 8))
                    })),
                    ..Default::default()
                };
                match galaxy_record::start(hooks) {
                    Ok(h) => { *REC.lock().unwrap() = Some(h); return; }
                    Err(e) => { crate::modules::log(&format!("Cosmos Record not hosted yet: {e}")); std::thread::sleep(std::time::Duration::from_secs(60)); }
                }
            }
        }).ok();
    }

    pub fn stop() { if let Some(h) = REC.lock().unwrap().take() { h.shutdown(); } }
    pub fn hosted() -> bool { REC.try_lock().map(|g| g.is_some()).unwrap_or(true) }
    /// Brief lock on the recorder's state (published by its own thread); never blocks for long.
    pub fn state() -> Option<RecordState> { REC.try_lock().ok().and_then(|g| g.as_ref().map(|h| h.state())) }
    /// GalaxyRecord.exe-style arguments for the hosted recorder; false when it isn't hosted here.
    pub fn args(a: &[&str]) -> bool { REC.lock().unwrap().as_ref().map(|h| h.handle_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())).is_some() }
    pub fn show_toolbar() -> bool { REC.lock().unwrap().as_ref().map(|h| h.show_toolbar()).is_some() }
    pub fn recording(s: &RecordState) -> bool { matches!(s.phase, Phase::Recording | Phase::Paused) }
}

#[cfg(not(feature = "record"))]
mod imp {
    #[derive(Clone, Default)]
    pub struct RecordState { pub elapsed_secs: f64 }
    pub fn start(_: windows::Win32::Foundation::HWND) {}
    pub fn stop() {}
    pub fn hosted() -> bool { false }
    pub fn state() -> Option<RecordState> { None }
    pub fn args(_: &[&str]) -> bool { false }
    pub fn show_toolbar() -> bool { false }
    pub fn recording(_: &RecordState) -> bool { false }
}

pub use imp::*;
