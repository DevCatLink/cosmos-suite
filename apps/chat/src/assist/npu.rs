//! When the helper runs its model on the NPU, and how it protects the PC there. Some Snapdragon X laptops have been
//! reported to restart by themselves while a language model used the NPU. So a small file marks the time in which the
//! NPU is working; if the PC restarted in between, the NPU stays off until the person switches it on again.
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::SystemInformation::GetTickCount64;

use crate::util::data_dir;

/// Longest request for the NPU, in characters (about 1,000 tokens). The reported restarts happened with long texts,
/// so those go to the processor.
pub const MAX_CHARS: usize = 3000;

fn mark() -> PathBuf { data_dir().join("npu-working.txt") }

/// When Windows started, in seconds since 1970. Sleeping doesn't change it.
fn boot() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    now.saturating_sub(unsafe { GetTickCount64() } / 1000)
}

/// The NPU is working as long as this exists.
pub struct Working;

impl Working {
    /// None: the mark can't be saved, so the NPU must not be used.
    pub fn new() -> Option<Working> {
        std::fs::create_dir_all(data_dir()).ok()?;
        let mut f = std::fs::File::create(mark()).ok()?;
        f.write_all(boot().to_string().as_bytes()).ok()?;
        f.sync_all().ok()?; // it has to be on the drive before the NPU starts
        Some(Working)
    }
}
impl Drop for Working {
    fn drop(&mut self) { let _ = std::fs::remove_file(mark()); }
}

/// Did the PC restart while the NPU was working? Asked once, when the helper starts.
pub fn restarted() -> bool {
    let Ok(s) = std::fs::read_to_string(mark()) else { return false };
    let _ = std::fs::remove_file(mark());
    // the clock may have been corrected a little since then; an unreadable mark was cut off by a restart
    s.trim().parse::<u64>().map_or(true, |then| then.abs_diff(boot()) > 60)
}
