//! The Windows side: reading a drive, the pipe, the service, switching it on and off.
pub mod check;
pub mod install;
pub mod server;
pub mod service;
pub mod volume;

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

pub fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
