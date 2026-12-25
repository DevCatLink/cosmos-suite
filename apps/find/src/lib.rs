//! Cosmos Find: finds any file on the PC by its name, at once.
//!
//! A small Windows service keeps the names of all files on the fixed NTFS drives in memory. It reads
//! them from the drive's own table of files, not folder by folder, and brings the list up to date from
//! the drive's change journal just before it answers. Between questions it does nothing.
//!
//! `index`, `query`, `snapshot` and `proto` are plain Rust and tested on any system; `win` is the rest.

pub mod index;
pub mod proto;
pub mod query;
pub mod snapshot;
#[cfg(windows)]
pub mod win;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
