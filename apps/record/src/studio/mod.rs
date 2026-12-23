//! The big window ("big picture"): `GalaxyRecord.exe --studio`, a process of its own next to the
//! small recorder, so it runs the same whether the controls live in Cosmos Taskbar or not, and a
//! crash in a graphics driver can take neither down.

pub mod check;
mod engine;
mod find;
mod model;
mod render;
pub mod rtmp;
mod secret;
mod still;
mod ui;
mod win;

pub use win::{live_action, main, open, toggle_recording};
