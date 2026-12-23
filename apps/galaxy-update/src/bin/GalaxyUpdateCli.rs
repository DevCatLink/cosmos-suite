//! GalaxyUpdate.com — the terminal front end of GalaxyUpdate.exe (delivered under that name).
//!
//! GalaxyUpdate.exe is a windowed program, so a terminal wouldn't wait for it or see its exit code.
//! Terminals look for `.com` before `.exe` (PATHEXT), so `GalaxyUpdate --publish …` runs this
//! console program, which runs GalaxyUpdate.exe with the terminal's own input/output and waits.
//! Without arguments it shows the help (as before); the window opens from GalaxyUpdate.exe.

fn main() {
    let exe = std::env::current_exe().ok().map(|p| p.with_file_name(if cfg!(windows) { "GalaxyUpdate.exe" } else { "GalaxyUpdate" }));
    let Some(exe) = exe.filter(|e| e.is_file()) else {
        eprintln!("GalaxyUpdate.exe has to be in the same folder as GalaxyUpdate.com.");
        std::process::exit(1);
    };
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() { args.push("--help".into()); }
    match std::process::Command::new(&exe).args(&args).status() {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("Couldn't start {}: {e}", exe.display());
            std::process::exit(1);
        }
    }
}
