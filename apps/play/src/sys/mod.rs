pub mod gaming;
pub mod live;
pub mod osk;
pub mod power;
pub mod shell;

/// The display's refresh rate × 100 (DWM's composition rate: the primary monitor's), for our own UI
/// animation interval. 60 Hz if DWM doesn't say.
fn refresh_rate_x100() -> i32 {
    use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
    let mut t = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    if unsafe { DwmGetCompositionTimingInfo(windows::Win32::Foundation::HWND::default(), &mut t) }.is_err() || t.rateRefresh.uiDenominator == 0 { return 6000; }
    ((t.rateRefresh.uiNumerator as u64 * 100 / t.rateRefresh.uiDenominator as u64) as i32).clamp(2400, 50000)
}

/// One display frame (16.7 ms at 60 Hz, 6.9 ms at 144 Hz).
pub fn frame_interval() -> std::time::Duration {
    static US: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    std::time::Duration::from_micros(*US.get_or_init(|| 100_000_000 / refresh_rate_x100().max(1) as u64))
}

/// A screen size as people say it ("1440p", else "2880 × 1800"), for the settings hints.
pub fn screen_label((w, h): (u32, u32)) -> String {
    if w * 9 == h * 16 { format!("{h}p") } else { format!("{w} × {h}") }
}
