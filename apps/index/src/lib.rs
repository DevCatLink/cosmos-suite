//! Cosmos Index: on-device AI search for Cosmos Suite (photos by content, PDF summaries).
//!
//! Processes (one exe, `GalaxyIndex.exe`, windows subsystem, no window):
//! - `--worker`  long-lived, near-zero CPU while waiting; indexes only on AC power + idle (EcoQoS,
//!   below-normal priority, duty-cycled, pauses the moment the user touches the laptop).
//! - `--serve`   query server on `\\.\pipe\GalaxyIndex-<SID>`, started on demand by clients, exits
//!   after 2 min without queries (models unloaded with it).
//! - `--bench`, `--install-models`, `--status`, `--extract` (PDF text, run as a child process so a
//!   broken PDF can never take the worker or server down).
//!
//! Nothing leaves the laptop except the model downloads the user starts.

/// Cosmos Update app id (GalaxyIndex.exe → "Index").
pub const UPDATE_ID: &str = "Index";

pub mod paths;
pub mod settings;
pub mod sys;
pub mod perf;
pub mod net;
pub mod install;
pub mod st;
pub mod imaging;
pub mod ocr;
pub mod extract;
pub mod summarize;
pub mod lang;
pub mod models;
pub mod store;
pub mod alldrives;
pub mod indexer;
pub mod search;
pub mod server;
pub mod bench;
pub mod live;
// Snapdragon-only: Hexagon DSP diagnosis (and its PE reader / FastRPC error table)
#[cfg(target_arch = "aarch64")]
pub mod pe;
#[cfg(target_arch = "aarch64")]
pub mod aee;
#[cfg(target_arch = "aarch64")]
pub mod npu_smoke;
