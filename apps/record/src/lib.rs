//! Cosmos Record — screen recorder and screenshots for Windows 11 (ARM laptops and x64 PCs).
//! Part of Cosmos Studio; replaces Samsung's Screen recorder.
//!
//! The library holds the **controls** (hotkeys, toolbar, picker, countdown, cards, overlays,
//! screenshots, Now Bar item, Settings; `app`), which Cosmos Taskbar hosts (`host::start`, see
//! HOSTING.md) and GalaxyRecord.exe runs standalone, and the **engine** (`rec`), which always runs
//! in its own `GalaxyRecord.exe --engine` process: Windows.Graphics.Capture → one shader pass to
//! NV12 → the graphics chip's hardware encoder → MP4, plus audio, webcam and instant replay.

mod app;
mod clip;
mod config;
mod glass;
mod hooks;
mod host;
mod imaging;
mod live;
mod perf;
mod pipe;
mod rec;
mod shell;
mod shot;
mod studio;
mod surface;
mod sys;
mod tray;
mod ui;

/// What Record needs from the graphics device it draws its windows with.
const GRAPHICS: galaxy_gfx::Options = galaxy_gfx::Options { video: false, fast: false, low_latency: true };

pub use host::{HostHooks, Phase, RecordHandle, RecordState, TargetMode, ToastInfo, standalone_main, start};
