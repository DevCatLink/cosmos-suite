//! The undo journal's file, %LOCALAPPDATA%\GalaxyStudio\Settings\undo.json, and how each change is
//! put back (the journal itself: pure/journal.rs).

pub use crate::pure::journal::{Change, Entry, Guard, Journal, Ticket};
use crate::reg::{Hive, Val};

pub fn open_journal() -> Journal { Journal::open(crate::sys::shell::data_dir().join("undo.json"), lock) }

/// One Cosmos Settings process at a time edits the file.
fn lock() -> Guard {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::*;
    struct Held(HANDLE);
    impl Drop for Held { fn drop(&mut self) { unsafe { let _ = ReleaseMutex(self.0); let _ = CloseHandle(self.0); } } }
    unsafe {
        let h = CreateMutexW(None, false, windows::core::w!("Local\\GalaxyStudio.Settings.Journal")).ok()?;
        let _ = WaitForSingleObject(h, 1000);
        Some(Box::new(Held(h)))
    }
}

/// Put back one non-admin change.
pub fn revert(c: &Change) -> Result<(), String> {
    use crate::sys::*;
    match c {
        Change::Reg { hive, key, name, prev } => {
            if *hive != Hive::Hkcu { return Err("HKLM values are only changed through the admin helper".into()); }
            crate::reg::set(*hive, key, name, prev)?;
            visual::broadcast_change(key);
            if key.eq_ignore_ascii_case(suite::RUN) { autostart_reverted(name, *prev != Val::None); }
            Ok(())
        }
        Change::Mode { prev } => powercfg::set_mode(powercfg::parse_guid(prev).unwrap_or(powercfg::MODE_BALANCED)),
        Change::Visual { id, prev } => visual::set(id, *prev),
        Change::Brightness { prev } => display::set_brightness_now(*prev),
        Change::Radio { kind, prev_on } => network::set_radio_now(kind, *prev_on),
        Change::Suite { key, prev } => suite::set_suite_key(key, prev.clone()),
        Change::DefaultApp { app } => { suite::unregister(app); Ok(()) }
        Change::Appx { family } => appx::restore(family).map(|_| ()),
        Change::Admin { .. } => Err("admin change".into()),
        Change::AppCfg { app, path, prev } => appcfg::write(app, &[(path.clone(), prev.clone())]),
        Change::Power { key, src, prev, scheme } => powercfg::write_user_key(key, src, *prev, powercfg::parse_guid(scheme)),
        Change::Volume { input, prev } => audio::set_volume_now(*input, *prev),
        Change::Mute { input, prev } => audio::set_mute_now(*input, *prev),
        Change::AppVolume { app, prev } => audio::set_app_now(app, *prev),
        Change::DisplayMode { device, prev } => displaymode::apply(device, prev, true),
        Change::Wallpaper { prev } => wallpaper::restore(prev),
        Change::WallpaperPos { prev } => wallpaper::set_position(*prev),
        Change::Input { id, prev } => input::set(id, *prev),
        Change::Pointers { prev } => pointers::restore(prev),
        Change::TimeZone { prev } => timezone::set(prev),
        Change::Buds { id, prev } => buds::set_now(id, *prev),
        Change::Hotspot { prev_on } => wifi::set_hotspot(*prev_on),
    }
}

/// A "start with Windows" value is back: do what the change did besides writing it.
fn autostart_reverted(name: &str, on: bool) {
    use crate::sys::{appcfg, suite};
    match name {
        suite::UPDATE_RUN => suite::update_tray(on),
        "GalaxyTaskbar" => appcfg::broadcast(appcfg::ID_TASKBAR),
        "GalaxyDesktop" => appcfg::broadcast(appcfg::ID_DESKTOP),
        _ => {}
    }
}
