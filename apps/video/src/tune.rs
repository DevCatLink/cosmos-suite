//! How much this PC can do. The app runs on a small fanless laptop, on a fast laptop whose graphics
//! chip shares the memory, and on a desktop with a graphics card of its own.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Little memory, few fast cores (Snapdragon 8cx, 8 GB): keep everything small.
    Small = 0,
    /// Shared memory, but plenty of it, and many cores (Snapdragon X, 16 GB).
    Middle = 1,
    /// A graphics card with memory of its own.
    Big = 2,
}

static TIER: AtomicU8 = AtomicU8::new(0);

/// `vram`: the graphics chip's own memory in bytes. Called once the device exists.
pub fn init(vram: u64) {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let t = sort(vram, memory(), cores);
    #[cfg(feature = "selftest")]
    let t = match std::env::var("GX_TIER").as_deref() { Ok("0") => Tier::Small, Ok("1") => Tier::Middle, Ok("2") => Tier::Big, _ => t };
    TIER.store(t as u8, Ordering::Relaxed);
}

#[cfg(feature = "selftest")]
pub fn force(t: Tier) { TIER.store(t as u8, Ordering::Relaxed); }

pub fn tier() -> Tier {
    match TIER.load(Ordering::Relaxed) { 0 => Tier::Small, 1 => Tier::Middle, _ => Tier::Big }
}

fn sort(vram: u64, ram: u64, cores: usize) -> Tier {
    const GB: u64 = 1 << 30;
    if vram >= 4 * GB { Tier::Big } else if ram >= 12 * GB && cores >= 10 { Tier::Middle } else { Tier::Small }
}

/// Memory of the PC in bytes.
fn memory() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { m.ullTotalPhys } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_pcs() {
        const GB: u64 = 1 << 30;
        assert_eq!(sort(0, 8 * GB - (300 << 20), 8), Tier::Small); // Galaxy Book S
        assert_eq!(sort(0, 16 * GB - (500 << 20), 12), Tier::Middle); // Galaxy Book4 Edge
        assert_eq!(sort(16 * GB, 32 * GB, 16), Tier::Big); // desktop
    }
}
