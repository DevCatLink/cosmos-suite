//! Cosmos Select as a library: the thin GalaxySelect.exe calls `run`, and Cosmos Taskbar hosts it
//! in-process (see `run`'s `hosted` flag, `trigger`, `request_idle_exit`, `HOST_LOG, HOST_TOAST`).

mod actions;
mod capture;
mod clip;
mod config;
mod detect;
mod edge;
mod hook;
mod imaging;
mod ocr;
mod perf;
mod surface;
mod sys;
mod tray;
mod ui;
mod host;

pub use host::{HOST_LOG, HOST_TOAST, hosted, request_idle_exit, reset_after_panic, run, running, trigger};
