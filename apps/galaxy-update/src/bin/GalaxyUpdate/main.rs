//! GalaxyUpdate.exe — Cosmos Studio's updater.
//!
//!   GalaxyUpdate.exe                        the window: which apps need updates, install them
//!   GalaxyUpdate.exe galaxyupdate:open      the same (a notification was clicked)
//!   GalaxyUpdate.exe --tray                 the background checker (sign-in, if switched on)
//!   GalaxyUpdate.exe --perf / --reset-window  window with the performance log / forgetting its size
//!   GalaxyUpdate.exe --apply / --rollback / --check-all / --publish / --test / --find-web-folder
//!                                           the command-line modes, unchanged (cli.rs)
//!
//! A windowed program (no console flashes); the command-line modes print to the terminal through
//! GalaxyUpdate.com or by attaching to it (console.rs).

// Built without the "gui" feature (tests on the build box) it's the console helper of 1.0.
#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]

mod cli;
mod rows;
#[cfg(all(windows, feature = "gui"))]
mod gui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(all(windows, feature = "gui"))]
    {
        if args.iter().any(|a| a == "--tray") { std::process::exit(gui::tray::run()); }
        let window = args.iter().all(|a| a == galaxy_window_state::RESET_FLAG || a == "--perf" || a.to_ascii_lowercase().starts_with("galaxyupdate:"));
        if window { std::process::exit(gui::run_window()); }
        gui::console::attach();
    }
    std::process::exit(cli::run(cli::Args(args)));
}
