//! When the helper runs its model on the NPU, and how it protects the PC there. Some Snapdragon X laptops have been
//! reported to restart by themselves while a language model used the NPU. So a small file marks the time in which the
//! NPU is working; if the PC restarted in between, the NPU stays off until the person switches it on again.
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::SystemInformation::GetTickCount64;

use crate::util::data_dir;

/// Longest request for the NPU, in characters (about 1,000 tokens). The reported restarts happened with long texts,
/// so those go to the processor. The local AI has no such limit: on the Galaxy Book4 Edge, GenieX 0.14 passed a test
/// with up to 11,000 tokens and ten long requests in a row (26 December 2026).
pub const MAX_CHARS: usize = 3000;

/// The writing helper and the local AI are two programs, so each has its own.
const MARKS: [&str; 2] = ["npu-working.txt", "npu-working-ai.txt"];
fn mark() -> PathBuf { data_dir().join(MARKS[module_path!().contains("assist") as usize]) }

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
    let mut any = false;
    for m in MARKS {
        let m = data_dir().join(m);
        let Ok(s) = std::fs::read_to_string(&m) else { continue };
        // the clock may have been corrected a little since then; an unreadable mark was cut off by a restart
        let before = s.trim().parse::<u64>().map_or(true, |then| then.abs_diff(boot()) > 60);
        // the other program may be using the NPU right now
        if before || m == mark() { let _ = std::fs::remove_file(m); }
        any |= before;
    }
    any
}

/// The same question, and if so, the NPU stays off until the person switches it on again.
pub fn check_restart() {
    if !restarted() { return; }
    let mut c = crate::helper::load().unwrap_or_default();
    c.npu = false;
    c.npu_restarted = true;
    crate::helper::save(&c);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "writes into the app's data folder"]
    fn a_restart_is_noticed_once() {
        let _ = std::fs::create_dir_all(data_dir());
        let [helper, ai] = MARKS.map(|m| data_dir().join(m));
        for f in [&helper, &ai] { let _ = std::fs::remove_file(f); }
        assert!(!restarted());
        // the other program is working right now, or this one crashed: no restart
        let other = if mark() == ai { &helper } else { &ai };
        for f in [&helper, &ai] { std::fs::write(f, boot().to_string()).unwrap(); }
        assert!(!restarted() && other.exists() && !mark().exists());
        for f in [&helper, &ai] {
            std::fs::write(f, (boot() - 5000).to_string()).unwrap();
            assert!(restarted() && !f.exists() && !restarted());
        }
        drop(Working::new().unwrap());
        assert!(!mark().exists());
    }
}
