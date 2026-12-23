//! Cosmos Write — checks grammar and spelling live, in whatever text box you type in. Everything
//! happens on this PC: the text is never stored, logged or sent.
//!
//!   GalaxyWrite.exe               the window (try it, settings); also starts the background part
//!   GalaxyWrite.exe --background  the checker with its tray icon, no window (start with Windows)
//!   GalaxyWrite.exe --quit        ends the background part
//!   GalaxyWrite.exe --perf        the window or background part also writes perf.jsonl
//!   GalaxyWrite.exe --engine      (internal) the engine process: JSON lines on stdin and stdout
//!
//! Three processes, so memory is only used while it is needed: the background part is plain Win32
//! (a few MB), the engine (dictionaries and rules, much bigger) starts with the first text to check
//! and ends after five quiet minutes, and the window exists only while it is open.

#![windows_subsystem = "windows"]

#[cfg(windows)] mod gfx;
#[cfg(windows)] mod theme;
#[cfg(windows)] mod ui;
#[cfg(windows)] mod win;

#[cfg(not(windows))]
fn main() { eprintln!("Cosmos Write runs on Windows; other systems only run the engine's tests."); }

#[cfg(windows)]
fn main() {
    let arg = |a: &str| std::env::args().skip(1).any(|x| x == a);
    if arg("--engine") { return win::host::serve(); }
    if arg("--quit") { return win::background::quit_running(); }
    if arg("--background") { return win::background::run(); }
    ui::run();
}
