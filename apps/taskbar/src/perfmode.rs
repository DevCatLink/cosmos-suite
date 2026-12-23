//! Windows' power mode (Settings > System > Power): the "Performance" tile of the Control Center.
//! Per user, no administrator rights; Windows keeps one mode for mains and one for battery.
//! Changes made elsewhere arrive as an event, nothing polls.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::GUID;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode { Efficiency, Balanced, Performance }

const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);
/// Balanced is "no overlay"; older Windows builds report the Balanced plan's own id.
const BALANCED_PLAN: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Efficiency, Mode::Balanced, Mode::Performance];

    fn guid(self) -> GUID { match self { Mode::Efficiency => EFFICIENCY, Mode::Balanced => GUID::zeroed(), Mode::Performance => PERFORMANCE } }
    /// None: a mode of the laptop maker's that we don't know.
    fn of(g: GUID) -> Option<Mode> {
        if g == GUID::zeroed() || g == BALANCED_PLAN { Some(Mode::Balanced) } else { Mode::ALL.into_iter().find(|m| m.guid() == g) }
    }
    /// The next one for a tap on the tile.
    pub fn next(self) -> Mode { match self { Mode::Efficiency => Mode::Balanced, Mode::Balanced => Mode::Performance, Mode::Performance => Mode::Efficiency } }
    pub fn label(self) -> &'static str { match self { Mode::Efficiency => "Power saving", Mode::Balanced => "Balanced", Mode::Performance => "High performance" } }
    pub fn hint(self) -> &'static str { match self { Mode::Efficiency => "Longest battery life, cooler", Mode::Balanced => "Windows' standard", Mode::Performance => "Fastest, warmer, uses more battery" } }
    /// Gauge with the needle low, in the middle, high.
    pub fn icon(self) -> &'static str { match self { Mode::Efficiency => "\u{EC48}", Mode::Balanced => "\u{EC49}", Mode::Performance => "\u{EC4A}" } }
}

/// What the tile shows. `mode` None: a mode Windows doesn't name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    pub mode: Option<Mode>,
    pub saver: bool,
    pub on_ac: bool,
    /// Samsung laptops: the mode Samsung's own program is in (0 Silent, 1 Quiet, 2 Optimized,
    /// 3 High performance, 6 the same with the fan at its maximum).
    pub samsung: Option<u32>,
    /// Samsung's program took over the last switch (or nothing was switched yet).
    pub follows: bool,
}

impl Now {
    fn named_by_samsung(&self) -> bool { self.samsung.is_some() && self.follows }
    /// On a Samsung laptop the modes have the names of Samsung Settings.
    pub fn name(&self, m: Mode) -> &'static str {
        if !self.named_by_samsung() { return m.label(); }
        match m { Mode::Efficiency if self.samsung == Some(0) && self.mode == Some(m) => "Silent", Mode::Efficiency => "Quiet", Mode::Balanced => "Optimized", Mode::Performance => m.label() }
    }
    /// The three names, short, for the Performance card.
    pub fn short_names(&self) -> [&'static str; 3] { if self.named_by_samsung() { [self.name(Mode::Efficiency), "Optimized", "High"] } else { ["Power saving", "Balanced", "High"] } }
    pub fn samsung_name(&self) -> Option<&'static str> {
        self.samsung.map(|v| match v { 0 => "Silent", 1 => "Quiet", 2 => "Optimized", 3 => "High performance", 6 => "High performance, fan at maximum", _ => "unknown" })
    }
}

fn powrprof(name: &[u8]) -> Option<unsafe extern "system" fn() -> isize> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    debug_assert!(name.ends_with(b"\0"));
    unsafe { GetProcAddress(LoadLibraryW(windows::core::w!("powrprof.dll")).ok()?, windows::core::PCSTR(name.as_ptr())) }
}

// ---- Samsung's own performance mode

/// Samsung's background program keeps its mode here (users may read it) and follows Windows' power
/// mode: best efficiency = Quiet, balanced = Optimized, best performance = High performance. So we
/// only ever switch Windows; Samsung's pipe, service and driver are left alone.
const SAMSUNG: windows::core::PCWSTR = windows::core::w!(r"SOFTWARE\Samsung\SamsungSettings\ModulePerformance");

#[derive(Clone, Debug, PartialEq)]
struct Samsung { value: u32, windows: String }

fn samsung() -> Option<Samsung> {
    let t = |n| text(n);
    if t(windows::core::w!("Support")).is_some_and(|s| s == "0") { return None; }
    Some(Samsung { value: t(windows::core::w!("Value"))?.trim().parse().ok()?, windows: t(windows::core::w!("WindowsPowerOption")).unwrap_or_default() })
}

/// A value of Samsung's key as text, whether it is kept as a number or as text.
fn text(name: windows::core::PCWSTR) -> Option<String> { hklm_text(SAMSUNG, name) }

/// The same for any key of HKEY_LOCAL_MACHINE.
pub fn hklm_text(key: windows::core::PCWSTR, name: windows::core::PCWSTR) -> Option<String> {
    use windows::Win32::System::Registry::*;
    let (mut b, mut n, mut kind) = ([0u16; 128], 256u32, REG_VALUE_TYPE::default());
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ | RRF_RT_REG_DWORD, Some(&mut kind), Some(b.as_mut_ptr() as _), Some(&mut n)) }.ok().ok()?;
    if kind == REG_DWORD { return Some((b[0] as u32 | (b[1] as u32) << 16).to_string()); }
    Some(String::from_utf16_lossy(&b[..(n as usize / 2).min(b.len())]).trim_end_matches('\0').to_string())
}

fn samsung_mode(value: u32) -> Option<Mode> { match value { 0 | 1 => Some(Mode::Efficiency), 2 => Some(Mode::Balanced), 3 | 6 => Some(Mode::Performance), _ => None } }

// ---- reading

/// The mode picked for the present power source; None where Windows has no power modes.
pub fn read(power: &crate::power::Power) -> Option<Now> {
    let win = windows_mode(power.on_ac)?;
    let st = state();
    let samsung = samsung().map(|s| s.value);
    // a switch on its way shows at once
    let mode = st.want.map(|w| w.0).or_else(|| match samsung.and_then(samsung_mode) { Some(m) if st.follows => Some(m), _ => Mode::of(win) });
    Some(Now { mode, saver: power.saver, on_ac: power.on_ac, samsung, follows: st.follows })
}

/// Tests on a machine without power modes.
#[cfg(feature = "buds-test")]
static FAKE: std::sync::Mutex<GUID> = std::sync::Mutex::new(GUID::zeroed());

#[cfg(feature = "buds-test")]
fn windows_mode(_on_ac: bool) -> Option<GUID> { Some(*FAKE.lock().unwrap()) }

#[cfg(not(feature = "buds-test"))]
fn windows_mode(on_ac: bool) -> Option<GUID> {
    type Get = unsafe extern "system" fn(*mut GUID) -> u32;
    let get = |name: &[u8]| -> Option<GUID> {
        let f: Get = unsafe { std::mem::transmute(powrprof(name)?) };
        let mut g = GUID::zeroed();
        (unsafe { f(&mut g) } == 0).then_some(g)
    };
    // "Actual" is the user's choice even while energy saver holds the PC back. It fails where there
    // are no power modes; the value for one power source is the documented one of Windows 11
    let g = get(b"PowerGetActualOverlayScheme\0").or_else(|| get(b"PowerGetEffectiveOverlayScheme\0"))?;
    Some(get(if on_ac { b"PowerGetUserConfiguredACPowerMode\0" } else { b"PowerGetUserConfiguredDCPowerMode\0" }).unwrap_or(g))
}

// ---- switching

struct State { want: Option<(Mode, bool)>, busy: bool, follows: bool, error: Option<String> }
static STATE: std::sync::Mutex<State> = std::sync::Mutex::new(State { want: None, busy: false, follows: true, error: None });
fn state() -> std::sync::MutexGuard<'static, State> { STATE.lock().unwrap_or_else(|e| e.into_inner()) }

/// What went wrong with the last switch, once.
pub fn take_error() -> Option<String> { state().error.take() }

/// Switch, on a thread of its own: Windows takes up to 0.2 s for it, Samsung's program longer. Of
/// several quick taps only the last one counts.
pub fn set(m: Mode, on_ac: bool) {
    let mut st = state();
    st.want = Some((m, on_ac));
    if std::mem::replace(&mut st.busy, true) { return; }
    drop(st);
    if std::thread::Builder::new().name("perfmode".into()).spawn(work).is_err() { let mut st = state(); st.want = None; st.busy = false; }
}

fn work() {
    loop {
        let Some(want) = state().want else { break };
        let r = switch(want.0, want.1, &|| state().want == Some(want));
        let mut st = state();
        match r { Ok(Some(f)) => st.follows = f, Ok(None) => {} Err(e) => st.error = Some(e) }
        if st.want == Some(want) {
            st.want = None;
            st.busy = false;
            drop(st);
            changed();
            break;
        }
    }
}

/// The mode to go through first when Windows is in `target` already but Samsung's program isn't
/// (Samsung Settings' "Quiet" leaves Windows on Balanced): without a change it would notice nothing.
fn detour(win: Option<Mode>, samsung: Option<Mode>, target: Mode) -> Option<Mode> {
    (win == Some(target) && samsung.is_some_and(|s| s != target)).then_some(if target == Mode::Efficiency { Mode::Balanced } else { Mode::Efficiency })
}

/// Ok(Some(true/false)): Samsung's program is in the mode now / didn't follow. None: nothing to say.
fn switch(target: Mode, on_ac: bool, current: &dyn Fn() -> bool) -> Result<Option<bool>, String> {
    use std::time::{Duration, Instant};
    let wait = |ms: u64, done: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end && current() { if done() { return true; } std::thread::sleep(Duration::from_millis(50)); }
        done()
    };
    let before = samsung();
    if let Some(via) = detour(windows_mode(on_ac).and_then(Mode::of), before.as_ref().and_then(|s| samsung_mode(s.value)), target) {
        set_windows(via, on_ac)?;
        // its program notes the mode it saw Windows in
        wait(2000, &|| samsung() != before);
        std::thread::sleep(Duration::from_millis(200));
    }
    set_windows(target, on_ac)?;
    if before.is_none() { return Ok(None); }
    let there = wait(5000, &|| samsung().and_then(|s| samsung_mode(s.value)) == Some(target));
    if !there && !current() { return Ok(None); }
    let s = samsung();
    crate::modules::log(&format!("power mode: {target:?}, Samsung's {} -> {}{}", before.map_or(0, |b| b.value), s.map_or(0, |s| s.value), if there { "" } else { " (did not follow)" }));
    Ok(Some(there))
}

#[cfg(feature = "buds-test")]
fn set_windows(m: Mode, _on_ac: bool) -> Result<(), String> { *FAKE.lock().unwrap() = m.guid(); Ok(()) }

#[cfg(not(feature = "buds-test"))]
fn set_windows(m: Mode, on_ac: bool) -> Result<(), String> {
    // by address. (The id by value goes unnoticed on x64, where the compiler passes its address
    // anyway; on ARM64 Windows took the id itself for an address and 0.3.24/0.3.25 crashed.)
    type Set = unsafe extern "system" fn(*const GUID) -> u32;
    // the documented functions of Windows 11 (Samsung's program reads what they set), else the older one
    let f = powrprof(if on_ac { b"PowerSetUserConfiguredACPowerMode\0" } else { b"PowerSetUserConfiguredDCPowerMode\0" })
        .or_else(|| powrprof(b"PowerSetActiveOverlayScheme\0")).ok_or("Windows has no power modes here")?;
    let f: Set = unsafe { std::mem::transmute(f) };
    match unsafe { f(&m.guid()) } { 0 => Ok(()), e => Err(format!("Windows refused the power mode (error {e})")) }
}

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed};
static TARGET: (AtomicIsize, AtomicU32) = (AtomicIsize::new(0), AtomicU32::new(0));

/// Tell the taskbar to look again.
fn changed() { unsafe { let _ = PostMessageW(Some(HWND(TARGET.0.load(Relaxed) as _)), TARGET.1.load(Relaxed), WPARAM(0), LPARAM(0)); } }

/// Sleeps until Samsung's program writes its mode (also when it was switched in Samsung Settings).
fn watch_samsung() {
    use windows::Win32::System::Registry::*;
    crate::power::eco_thread();
    let mut k = HKEY::default();
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, SAMSUNG, None, KEY_NOTIFY | KEY_QUERY_VALUE, &mut k) }.is_err() { return; }
    let mut last = samsung();
    while unsafe { RegNotifyChangeKeyValue(k, false, REG_NOTIFY_CHANGE_LAST_SET, None, false) }.is_ok() {
        let now = samsung();
        // it moved, so it is alive
        if now.as_ref().map(|s| s.value) != last.as_ref().map(|s| s.value) { state().follows = true; }
        if now != last { last = now; changed(); }
    }
    unsafe { let _ = RegCloseKey(k); }
}

/// Post `msg` to `hwnd` whenever Windows' effective power mode changes, whoever changed it.
pub fn watch(hwnd: HWND, msg: u32) {
    use std::ffi::c_void;
    unsafe extern "system" fn event(_mode: i32, _ctx: *const c_void) { changed(); }
    type Register = unsafe extern "system" fn(u32, unsafe extern "system" fn(i32, *const c_void), *const c_void, *mut *mut c_void) -> i32;
    TARGET.0.store(hwnd.0 as isize, Relaxed);
    TARGET.1.store(msg, Relaxed);
    if samsung().is_some() { std::thread::Builder::new().name("samsung-mode".into()).spawn(watch_samsung).ok(); }
    let Some(f) = powrprof(b"PowerRegisterForEffectivePowerModeNotifications\0") else { return };
    let f: Register = unsafe { std::mem::transmute(f) };
    let mut h = std::ptr::null_mut();
    // version 2: all modes; the handle lives as long as the taskbar
    let r = unsafe { f(2, event, std::ptr::null(), &mut h) };
    if r != 0 { crate::modules::log(&format!("power mode: no change events ({r:#x})")); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        for m in Mode::ALL { assert_eq!(Mode::of(m.guid()), Some(m)); }
        assert_eq!(Mode::of(BALANCED_PLAN), Some(Mode::Balanced));
        assert_eq!(Mode::of(GUID::from_u128(5)), None);
        // three taps come back to the start
        assert_eq!(Mode::Balanced.next().next().next(), Mode::Balanced);
    }

    #[test]
    fn samsungs_modes() {
        use Mode::*;
        // Samsung on Quiet with Windows on Balanced: Optimized needs a way round, the others don't
        assert_eq!(detour(Some(Balanced), samsung_mode(1), Balanced), Some(Efficiency));
        assert_eq!(detour(Some(Balanced), samsung_mode(1), Performance), None);
        assert_eq!(detour(Some(Efficiency), samsung_mode(2), Efficiency), Some(Balanced));
        assert_eq!(detour(Some(Balanced), samsung_mode(2), Balanced), None);
        assert_eq!(detour(Some(Balanced), None, Balanced), None);
        let n = Now { mode: Some(Efficiency), saver: false, on_ac: true, samsung: Some(1), follows: true };
        assert_eq!((n.name(Efficiency), n.name(Balanced)), ("Quiet", "Optimized"));
        assert_eq!(Now { samsung: Some(0), ..n }.name(Efficiency), "Silent");
        assert_eq!(Now { follows: false, ..n }.name(Efficiency), "Power saving");
        assert_eq!(Now { samsung: None, ..n }.name(Balanced), "Balanced");
    }

    #[test]
    fn a_new_tile_keeps_its_place() {
        let o = crate::ui::control::order(&["saver".into(), "wifi".into()]);
        assert_eq!(o.len(), crate::ui::control::ALL.len());
        assert!(o.iter().position(|x| x == "perf").unwrap() < 7);
        assert_eq!(crate::ui::control::order(&[]), crate::ui::control::ALL);
    }
}
