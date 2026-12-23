//! Memory saver modes. Two levers:
//! 1. Browser-engine flags (AdditionalBrowserArguments). They apply to the whole WebView2 browser process,
//!    so changing them needs an engine restart (all webviews closed, browser process exited, new environment).
//! 2. Runtime calls: memory target LOW for the visible tab while the window is unfocused or minimised,
//!    suspending it after 2 minutes minimised, and (Max) discarding sleeping tabs sooner.
//!
//! Security is never traded: no flag here touches site isolation, the sandbox or SmartScreen. Flags that
//! would move sandboxed services into the unsandboxed browser process (NetworkServiceInProcess,
//! disabling AudioServiceOutOfProcess) are deliberately left out.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Normal, Lean, Max }

impl Mode {
    pub fn parse(s: &str) -> Mode { match s { "normal" => Mode::Normal, "max" => Mode::Max, _ => Mode::Lean } }
    pub fn name(self) -> &'static str { match self { Mode::Normal => "normal", Mode::Lean => "lean", Mode::Max => "max" } }
    /// Runtime savings (LOW target when unfocused, suspend when minimised) apply in Lean and Max.
    pub fn saves(self) -> bool { self != Mode::Normal }
}

/// Chromium features that cost memory and are of no use in a claude.ai window. Chromium only honours the
/// last --disable-features switch, so they are all in one list. Unknown names are ignored by Chromium.
const DISABLED_FEATURES: &str = "BackForwardCache,Translate,AutofillServerCommunication,MediaRouter,OptimizationHints,InterestFeedContentSuggestions";

pub fn browser_args(mode: Mode) -> String {
    match mode {
        Mode::Normal => String::new(),
        // V8 favours smaller heaps over peak speed; no back/forward page cache; no translate/cast/hints services.
        Mode::Lean => format!("--js-flags=--optimize-for-size --disable-features={DISABLED_FEATURES}"),
        // Lean + Chromium's low-end-device mode (smaller caches and raster tiles), a 2 MB V8 young generation
        // (more frequent, smaller GCs) and a 256 MB GPU memory budget.
        Mode::Max => format!(
            "--js-flags=\"--optimize-for-size --max-semi-space-size=2\" --disable-features={DISABLED_FEATURES} \
             --enable-low-end-device-mode --force-gpu-mem-available-mb=256"
        ),
    }
}

/// Seconds a sleeping tab waits before it is discarded. Max shortens it to 2 minutes (unless "never").
pub fn discard_secs(mode: Mode, pref: u32) -> u32 {
    if pref == 0 { 0 } else if mode == Mode::Max { pref.min(120) } else { pref }
}

/// Minimised this long, the visible tab(s) are suspended too (Lean and Max).
pub const MINIMIZED_SUSPEND_SECS: u64 = 120;
