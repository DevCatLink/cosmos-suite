//! GalaxyRecord.exe: the standalone controls (tray app), argument forwarding to the running
//! controls (standalone or inside Cosmos Taskbar), and the recording engine process
//! (`--engine <pipe>`). Everything lives in the `galaxy_record` library.

#![windows_subsystem = "windows"]

fn main() { galaxy_record::standalone_main(); }
