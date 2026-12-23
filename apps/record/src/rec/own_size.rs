//! How big a quick recording is. The big window has its own choice of sizes.
//!
//! On ARM laptops a 60 fps recording keeps the screen's own size when the encoder was seen to be
//! fast enough for it; everything else fits into 1920×1080. The desktop build always does the
//! latter. The encoder is measured once per size and graphics driver, in under a second, and the
//! answer is kept in sizes.json.

use std::time::Instant;

use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;

use super::device::RecDevice;
use super::file_sink::{Encoding, FileSink};

const FILE: &str = "sizes.json";
const FULL_HD: (u32, u32) = (1920, 1080);
const LARGEST: (u32, u32) = (3840, 2160);
/// Usual screens. A window or region counts as the smallest one it fits into, so that not every
/// window size is measured anew.
const SCREENS: [(u32, u32); 4] = [(2560, 1440), (2560, 1600), (2880, 1800), LARGEST];
/// Capturing and drawing use the graphics chip too, so the encoder alone has to be this much faster.
const SPARE: f32 = 1.5;
/// A busy PC can fail a check it would pass at another time.
const TRIES: u32 = 3;

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
struct Known { chip: String, w: u32, h: u32, fps: u32, good: bool, tries: u32 }

/// The source fitted into `max` (never upscaled), even dimensions.
fn fit(w: u32, h: u32, max: (u32, u32)) -> (u32, u32) {
    let s = (max.0 as f32 / w as f32).min(max.1 as f32 / h as f32).min(1.0);
    let even = |v: u32| ((v as f32 * s).round() as u32 & !1).max(64);
    (even(w), even(h))
}

fn screen_for(w: u32, h: u32) -> (u32, u32) { SCREENS.into_iter().find(|s| w <= s.0 && h <= s.1).unwrap_or((w, h)) }

/// More pixels need more data, but less than proportionally.
pub fn kbps_for(kbps: u32, (w, h): (u32, u32)) -> u32 {
    let px = (w * h) as f64 / (FULL_HD.0 * FULL_HD.1) as f64;
    if px <= 1.0 { kbps } else { (kbps as f64 * px.powf(0.75) / 500.0).round() as u32 * 500 }
}

/// Whether to measure, or what is already known.
fn known(list: &[Known], chip: &str, w: u32, h: u32, fps: u32) -> Option<bool> {
    let k = list.iter().find(|k| k.chip == chip && (k.w, k.h, k.fps) == (w, h, fps))?;
    if k.good { Some(true) } else { (k.tries >= TRIES).then_some(false) }
}

fn remember(list: &mut Vec<Known>, chip: &str, w: u32, h: u32, fps: u32, good: bool) {
    // another chip or driver: the old answers are worth nothing
    list.retain(|k| k.chip == chip);
    match list.iter_mut().find(|k| (k.w, k.h, k.fps) == (w, h, fps)) {
        Some(k) => { k.good = good; k.tries += 1; }
        None => list.push(Known { chip: chip.into(), w, h, fps, good, tries: 1 }),
    }
}

/// Name and driver version of the graphics chip.
fn chip(d: &IDXGIDevice) -> String {
    unsafe {
        let Ok(a) = d.GetAdapter() else { return String::new() };
        let name = a.GetDesc().map(|d| String::from_utf16_lossy(&d.Description).trim_end_matches('\0').to_string()).unwrap_or_default();
        format!("{name} {:x}", a.CheckInterfaceSupport(&IDXGIDevice::IID).unwrap_or(0))
    }
}

/// Size of the video for a source of `w` × `h`. `enc` is what will record it.
pub fn choose(dev: &RecDevice, w: u32, h: u32, fps: u32, enc: &Encoding) -> (u32, u32) {
    let small = fit(w, h, FULL_HD);
    let own = fit(w, h, LARGEST);
    // Battery saver (30 fps) stays small on purpose
    if !cfg!(target_arch = "aarch64") || own == small || fps <= 30 || dev.manager.is_none() { return small; }
    let (cw, ch) = screen_for(own.0, own.1);
    let chip = chip(&dev.dxgi);
    let mut list: Vec<Known> = std::fs::read(crate::config::dir().join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let good = known(&list, &chip, cw, ch, fps).unwrap_or_else(|| {
        let since = Instant::now();
        let r = FileSink::speed(dev, cw, ch, fps, &Encoding { kbps: kbps_for(enc.kbps, (cw, ch)), ..enc.clone() }, SPARE);
        crate::sys::log(&format!("encoder check {cw}x{ch} {fps} fps: {} ({} ms)", match &r { Ok(f) => format!("{f:.0} fps"), Err(e) => e.clone() }, since.elapsed().as_millis()));
        let good = r.is_ok_and(|f| f >= fps as f32 * SPARE);
        remember(&mut list, &chip, cw, ch, fps, good);
        if let Ok(b) = serde_json::to_vec(&list) { crate::config::write_atomic(&crate::config::dir(), FILE, &b); }
        good
    });
    if good { own } else { small }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_rates() {
        assert_eq!(fit(2880, 1800, FULL_HD), (1728, 1080));
        assert_eq!(fit(2880, 1800, LARGEST), (2880, 1800));
        assert_eq!(fit(5120, 2880, LARGEST), (3840, 2160));
        assert_eq!(fit(801, 601, LARGEST), (800, 600));
        assert_eq!((screen_for(2000, 1200), screen_for(2880, 1800), screen_for(1440, 2560)), ((2560, 1440), (2880, 1800), (1440, 2560)));
        assert_eq!((kbps_for(16_000, (1280, 720)), kbps_for(16_000, FULL_HD), kbps_for(16_000, (2880, 1800))), (16_000, 16_000, 32_000));
    }

    #[test]
    fn answers_are_kept_for_this_driver() {
        let mut l = Vec::new();
        assert_eq!(known(&l, "a 1", 2880, 1800, 60), None);
        remember(&mut l, "a 1", 2880, 1800, 60, false);
        // failed once: measured again, up to three times
        assert_eq!(known(&l, "a 1", 2880, 1800, 60), None);
        for _ in 0..2 { remember(&mut l, "a 1", 2880, 1800, 60, false); }
        assert_eq!(known(&l, "a 1", 2880, 1800, 60), Some(false));
        remember(&mut l, "a 1", 2560, 1440, 60, true);
        assert_eq!(known(&l, "a 1", 2560, 1440, 60), Some(true));
        // a new driver starts over
        remember(&mut l, "a 2", 2880, 1800, 60, true);
        assert_eq!((l.len(), known(&l, "a 1", 2560, 1440, 60)), (1, None));
    }
}
