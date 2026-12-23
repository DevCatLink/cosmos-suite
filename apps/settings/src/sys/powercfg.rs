//! Power plan settings of the active scheme (processor tuning, timeouts, buttons, battery saver)
//! and the per-user Windows 11 power mode overlay.
//!
//! Reading needs no rights. Processor values are written by the short-lived elevated `--apply`
//! process (see elevate.rs); screen, sleep and button values as the signed-in user, and elevated
//! only when Windows refuses that.

use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::*;
use windows::core::GUID;

const PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
const VIDEO: GUID = GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
const SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const BUTTONS: GUID = GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347);
const SAVER: GUID = GUID::from_u128(0xde830923_a562_41af_a086_e3a2c6bad2da);

/// How a value is shown and edited.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Percent,
    /// Seconds; 0 = never.
    Seconds,
    /// One of the listed choices (value = index into the list unless noted).
    Choice(&'static [(u32, &'static str)]),
}

pub struct Setting {
    /// Stable id used by the journal and on the `--apply` command line.
    pub key: &'static str,
    pub sub: GUID,
    pub guid: GUID,
    pub name: &'static str,
    pub help: &'static str,
    pub kind: Kind,
    pub min: u32,
    pub max: u32,
}

pub const BOOST: &[(u32, &str)] = &[(0, "Off"), (1, "On"), (2, "Aggressive"), (3, "Efficient"), (4, "Efficient aggressive"),
    (5, "Aggressive at guaranteed"), (6, "Efficient aggressive at guaranteed")];
pub const SCHED: &[(u32, &str)] = &[(0, "All cores"), (1, "Big cores only"), (2, "Prefer big cores"), (3, "Little cores only"),
    (4, "Prefer little cores"), (5, "Automatic")];
pub const HETERO: &[(u32, &str)] = &[(0, "Policy 0"), (1, "Policy 1"), (2, "Policy 2"), (3, "Policy 3"), (4, "Policy 4")];
pub const BUTTON: &[(u32, &str)] = &[(0, "Do nothing"), (1, "Sleep"), (2, "Hibernate"), (3, "Shut down"), (4, "Turn off the display")];
pub const ONOFF: &[(u32, &str)] = &[(0, "Off"), (1, "On")];
pub const LID: &[(u32, &str)] = &[(0, "Do nothing"), (1, "Sleep"), (2, "Hibernate"), (3, "Shut down")];

pub const SETTINGS: &[Setting] = &[
    Setting { key: "proc_min", sub: PROCESSOR, guid: GUID::from_u128(0x893dee8e_2bef_41e0_89c6_b55d0929964c), name: "Minimum processor state",
        help: "Lowest speed the cores may drop to. Higher feels snappier but uses more power.", kind: Kind::Percent, min: 0, max: 100 },
    Setting { key: "proc_max", sub: PROCESSOR, guid: GUID::from_u128(0xbc5038f7_23e0_4960_96da_33abaf5935ec), name: "Maximum processor state",
        help: "Highest speed allowed. Lower keeps the PC cooler and quieter.", kind: Kind::Percent, min: 20, max: 100 },
    Setting { key: "proc_max1", sub: PROCESSOR, guid: GUID::from_u128(0xbc5038f7_23e0_4960_96da_33abaf5935ed), name: "Maximum state of the big cores",
        help: "Speed cap for the fast cores only (efficiency class 1).", kind: Kind::Percent, min: 20, max: 100 },
    Setting { key: "boost", sub: PROCESSOR, guid: GUID::from_u128(0xbe337238_0d82_4146_a960_4f3749d470c7), name: "Performance boost mode",
        help: "How eagerly the cores jump to top speed.", kind: Kind::Choice(BOOST), min: 0, max: 6 },
    Setting { key: "epp", sub: PROCESSOR, guid: GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6863), name: "Energy preference (little cores)",
        help: "0 = maximum performance, 100 = maximum power saving.", kind: Kind::Percent, min: 0, max: 100 },
    Setting { key: "epp1", sub: PROCESSOR, guid: GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6864), name: "Energy preference (big cores)",
        help: "0 = maximum performance, 100 = maximum power saving.", kind: Kind::Percent, min: 0, max: 100 },
    Setting { key: "park_min", sub: PROCESSOR, guid: GUID::from_u128(0x0cc5b647_c1df_4637_891a_dec35c318583), name: "Cores kept awake (little cores)",
        help: "Core parking: share of cores that are never parked.", kind: Kind::Percent, min: 0, max: 100 },
    Setting { key: "park_min1", sub: PROCESSOR, guid: GUID::from_u128(0x0cc5b647_c1df_4637_891a_dec35c318584), name: "Cores kept awake (big cores)",
        help: "Core parking for the fast cores. 100 % keeps all big cores ready.", kind: Kind::Percent, min: 0, max: 100 },
    Setting { key: "sched", sub: PROCESSOR, guid: GUID::from_u128(0x93b8b6dc_0698_4d1c_9ee4_0644e900c85d), name: "Long-running threads go to",
        help: "Heterogeneous thread scheduling policy.", kind: Kind::Choice(SCHED), min: 0, max: 5 },
    Setting { key: "sched_short", sub: PROCESSOR, guid: GUID::from_u128(0xbae08b81_2d5e_4688_ad6a_13243356654b), name: "Short-running threads go to",
        help: "Heterogeneous short running thread scheduling policy.", kind: Kind::Choice(SCHED), min: 0, max: 5 },
    Setting { key: "hetero", sub: PROCESSOR, guid: GUID::from_u128(0x7f2f5cfa_f10c_4823_b5e1_e93ae85f46b5), name: "Heterogeneous policy",
        help: "Advanced: which of the firmware's core policies is in effect. Leave as is unless you know it.", kind: Kind::Choice(HETERO), min: 0, max: 4 },
    Setting { key: "display_off", sub: VIDEO, guid: GUID::from_u128(0x3c0bc021_c8a8_4e07_a973_6b14cbcb2b7e), name: "Turn off the screen after",
        help: "", kind: Kind::Seconds, min: 0, max: 18000 },
    Setting { key: "sleep_after", sub: SLEEP, guid: GUID::from_u128(0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da), name: "Sleep after",
        help: "", kind: Kind::Seconds, min: 0, max: 18000 },
    Setting { key: "hibernate_after", sub: SLEEP, guid: GUID::from_u128(0x9d7815a6_7ee4_497e_8888_515a05f02364), name: "Hibernate after",
        help: "Saves memory to disk after a long sleep (uses no battery).", kind: Kind::Seconds, min: 0, max: 86400 },
    Setting { key: "lid", sub: BUTTONS, guid: GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936), name: "Closing the lid",
        help: "", kind: Kind::Choice(LID), min: 0, max: 3 },
    Setting { key: "power_button", sub: BUTTONS, guid: GUID::from_u128(0x7648efa3_dd9c_4e3e_b566_50f929386280), name: "Pressing the power button",
        help: "", kind: Kind::Choice(BUTTON), min: 0, max: 4 },
    Setting { key: "adaptive", sub: VIDEO, guid: GUID::from_u128(0xfbd9aa66_9553_4097_ba44_ed6e9d65eab8), name: "Adaptive brightness",
        help: "The screen follows the light around you (needs the light sensor).", kind: Kind::Choice(ONOFF), min: 0, max: 1 },
    Setting { key: "saver_threshold", sub: SAVER, guid: GUID::from_u128(0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4), name: "Battery saver turns on at",
        help: "Battery level at which Windows switches battery saver on automatically.", kind: Kind::Percent, min: 0, max: 100 },
];

pub fn setting(key: &str) -> Option<&'static Setting> { SETTINGS.iter().find(|s| s.key == key) }

/// Plugged in (AC) or battery (DC) value.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, serde::Serialize, serde::Deserialize)]
pub enum Source { Ac, Dc }

impl Source {
    pub fn id(self) -> &'static str { match self { Source::Ac => "ac", Source::Dc => "dc" } }
    pub fn parse(s: &str) -> Option<Self> { match s { "ac" => Some(Source::Ac), "dc" => Some(Source::Dc), _ => None } }
    pub fn label(self) -> &'static str { match self { Source::Ac => "Plugged in", Source::Dc => "On battery" } }
}

pub fn active_scheme() -> Option<GUID> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut p) != ERROR_SUCCESS || p.is_null() { return None; }
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p as _)));
        Some(g)
    }
}

/// The active scheme as text, for the undo journal ("" = unknown).
pub fn active_id() -> String { active_scheme().map(|g| guid_str(&g)).unwrap_or_default() }

pub fn scheme_name(scheme: &GUID) -> String {
    unsafe {
        let mut n = 0u32;
        if PowerReadFriendlyName(None, Some(scheme), None, None, None, &mut n) != ERROR_SUCCESS || n == 0 { return String::new(); }
        let mut buf = vec![0u8; n as usize];
        if PowerReadFriendlyName(None, Some(scheme), None, None, Some(buf.as_mut_ptr()), &mut n) != ERROR_SUCCESS { return String::new(); }
        let w: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        String::from_utf16_lossy(&w)
    }
}

/// Current value in the active scheme; None when the setting doesn't exist on this PC.
pub fn read(s: &Setting, src: Source) -> Option<u32> { read_in(&active_scheme()?, s, src) }

/// Is this power plan still there? (Only a clear "not found" counts as no.)
pub fn scheme_gone(scheme: &GUID) -> bool {
    let mut n = 0u32;
    unsafe { PowerReadFriendlyName(None, Some(scheme), None, None, None, &mut n) == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND }
}

pub fn read_in(scheme: &GUID, s: &Setting, src: Source) -> Option<u32> {
    let mut v = 0u32;
    let r = unsafe {
        match src {
            Source::Ac => PowerReadACValueIndex(None, Some(scheme), Some(&s.sub), Some(&s.guid), &mut v),
            Source::Dc => windows::Win32::Foundation::WIN32_ERROR(PowerReadDCValueIndex(None, Some(scheme), Some(&s.sub), Some(&s.guid), &mut v)),
        }
    };
    (r == ERROR_SUCCESS).then_some(v)
}

/// Settings that only mean something with two kinds of cores.
pub fn two_kinds_only(key: &str) -> bool { matches!(key, "proc_max1" | "epp1" | "park_min1" | "sched" | "sched_short" | "hetero") }

impl Setting {
    /// The name to show: without "(little cores)" on a PC whose cores are all of one kind.
    pub fn title(&self, mixed: bool) -> &'static str { if mixed { self.name } else { self.name.trim_end_matches(" (little cores)") } }

    /// Values that may be written. Percentages and times are not held to the range the pages offer,
    /// so Undo can always put back what Windows had before.
    pub fn valid(&self, v: u32) -> bool {
        match self.kind { Kind::Percent => v <= 100, Kind::Seconds => true, Kind::Choice(_) => (self.min..=self.max).contains(&v) }
    }
}

/// Write one value into a scheme (None = the active one) as the signed-in user (like Windows Settings' screen
/// and sleep times, which need no admin). `actions::NEEDS_ADMIN` when Windows refuses it: then the
/// same write goes through the elevated helper once.
pub fn write_user_key(key: &str, src: &str, v: u32, scheme: Option<GUID>) -> Result<(), String> {
    let s = setting(key).ok_or_else(|| format!("unknown power setting {key}"))?;
    let src = Source::parse(src).ok_or("source must be ac or dc")?;
    match write_code(s, src, v, scheme) {
        Ok(()) => Ok(()),
        Err((5, _)) => Err(crate::actions::NEEDS_ADMIN.into()), // ERROR_ACCESS_DENIED
        Err((_, e)) => Err(e),
    }
}

/// The same for the elevated helper.
pub fn write(s: &Setting, src: Source, v: u32, scheme: Option<GUID>) -> Result<(), String> { write_code(s, src, v, scheme).map_err(|e| e.1) }

fn write_code(s: &Setting, src: Source, v: u32, scheme: Option<GUID>) -> Result<(), (u32, String)> {
    if !s.valid(v) { return Err((0, format!("{}: {v} is out of range", s.key))); }
    let active = active_scheme().ok_or((0, "no active power scheme".to_string()))?;
    let scheme = scheme.unwrap_or(active);
    let r = unsafe {
        match src {
            Source::Ac => PowerWriteACValueIndex(None, &scheme, Some(&s.sub), Some(&s.guid), v),
            Source::Dc => windows::Win32::Foundation::WIN32_ERROR(PowerWriteDCValueIndex(None, &scheme, Some(&s.sub), Some(&s.guid), v)),
        }
    };
    if r != ERROR_SUCCESS { return Err((r.0, format!("{}: error {}", s.key, r.0))); }
    if scheme != active { return Ok(()); }
    // the active plan only takes new values over when it is set again
    let r = unsafe { PowerSetActiveScheme(None, Some(&scheme)) };
    if r != ERROR_SUCCESS { return Err((r.0, format!("re-applying the scheme: error {}", r.0))); }
    Ok(())
}

pub fn format(s: &Setting, v: u32) -> String {
    match s.kind {
        Kind::Percent => format!("{v} %"),
        Kind::Seconds => if v == 0 { "Never".into() } else if v < 3600 { format!("{} min", v / 60) } else { format!("{:.1} h", v as f32 / 3600.0) },
        Kind::Choice(list) => list.iter().find(|c| c.0 == v).map(|c| c.1.to_string()).unwrap_or_else(|| format!("Value {v}")),
    }
}

// ---- power mode (overlay): per user, no admin

pub const MODE_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
pub const MODE_BALANCED: GUID = GUID::zeroed();
pub const MODE_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);
/// Older Windows builds report "Balanced" as the Balanced scheme GUID.
const BALANCED_SCHEME: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);

pub const MODES: [(GUID, &str, &str); 3] = [
    (MODE_EFFICIENCY, "Best power efficiency", "Longest battery, cooler"),
    (MODE_BALANCED, "Balanced", "Windows default"),
    (MODE_PERFORMANCE, "Best performance", "Fastest, warmer"),
];

type GetOverlay = unsafe extern "system" fn(*mut GUID) -> u32;
/// Takes the id's address. Passing the id itself happens to work on x64 (a 16-byte value travels as an
/// address there), but crashes on ARM64, where it travels in two registers.
type SetOverlay = unsafe extern "system" fn(*const GUID) -> u32;

fn powrprof(name: &[u8]) -> Option<unsafe extern "system" fn() -> isize> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let m = LoadLibraryW(windows::core::w!("powrprof.dll")).ok()?;
        GetProcAddress(m, windows::core::PCSTR(name.as_ptr()))
    }
}

/// The power mode the user picked (Settings → System → Power). "Actual" is that choice even while energy
/// saver holds the PC back; "Effective" is what applies now.
pub fn get_mode() -> Option<GUID> {
    let f: GetOverlay = unsafe { std::mem::transmute(powrprof(b"PowerGetActualOverlayScheme\0").or_else(|| powrprof(b"PowerGetEffectiveOverlayScheme\0"))?) };
    let mut g = GUID::zeroed();
    if unsafe { f(&mut g) } != 0 { return None; }
    Some(if g == BALANCED_SCHEME { MODE_BALANCED } else { g })
}

pub fn set_mode(g: GUID) -> Result<(), String> {
    let f: SetOverlay = unsafe { std::mem::transmute(powrprof(b"PowerSetActiveOverlayScheme\0").ok_or("power modes aren't available on this Windows build")?) };
    match unsafe { f(&g) } { 0 => Ok(()), e => Err(format!("Windows refused the power mode (error {e})")) }
}

pub fn mode_name(g: GUID) -> String {
    MODES.iter().find(|m| m.0 == g).map(|m| m.1.to_string()).unwrap_or_else(|| "Custom".into())
}

pub fn guid_str(g: &GUID) -> String { format!("{g:?}") }

pub fn parse_guid(s: &str) -> Option<GUID> {
    let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    (h.len() == 32).then(|| u128::from_str_radix(&h, 16).ok().map(GUID::from_u128)).flatten()
}
