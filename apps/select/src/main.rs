//! GalaxySelect.exe: the standalone tray app (the code lives in the library, so Cosmos Taskbar
//! can host the same app in-process).

#![windows_subsystem = "windows"]

fn main() {
    galaxy_select::run(std::env::args().skip(1).collect(), false, std::time::Instant::now());
}
