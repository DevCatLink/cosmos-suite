//! Microsoft Defender: status (WMI ROOT\Microsoft\Windows\Defender) and "keep it on, make it cheaper"
//! preferences. Changes run only in the elevated helper. Real-time, cloud and tamper protection,
//! SmartScreen and process exclusions are never touched; the only exclusions offered are the Galaxy
//! apps' own generated cache folders.

use super::wmi::{self, V, Wmi};

const NS: &str = r"ROOT\Microsoft\Windows\Defender";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PrefKind { Bool, Percent, Time }

pub struct Pref {
    pub id: &'static str,
    /// MSFT_MpPreference property.
    pub wmi: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    pub kind: PrefKind,
    /// Value of the "efficient" setup.
    pub target: &'static str,
    /// Part of the recommended set (others are opt-in).
    pub recommended: bool,
}

pub const PREFS: &[Pref] = &[
    Pref { id: "low_cpu", wmi: "EnableLowCpuPriority", name: "Scan at low CPU priority", help: "Scheduled scans yield to your apps.", kind: PrefKind::Bool, target: "true", recommended: true },
    Pref { id: "cpu_load", wmi: "ScanAvgCPULoadFactor", name: "Average CPU use while scanning", help: "Upper limit for scheduled scans (Windows default 50 %).", kind: PrefKind::Percent, target: "20", recommended: true },
    Pref { id: "idle_only", wmi: "ScanOnlyIfIdleEnabled", name: "Scheduled scans only when idle", help: "Scans wait until you're not using the laptop.", kind: PrefKind::Bool, target: "true", recommended: true },
    Pref { id: "quick_time", wmi: "ScanScheduleQuickScanTime", name: "Daily quick scan at", help: "Defender's scheduled task runs on AC power only by default.", kind: PrefKind::Time, target: "03:00", recommended: true },
    Pref { id: "check_sigs", wmi: "CheckForSignaturesBeforeRunningScan", name: "Update signatures before a scheduled scan", help: "Scans always use the newest definitions.", kind: PrefKind::Bool, target: "true", recommended: true },
    Pref { id: "no_catchup", wmi: "DisableCatchupQuickScan", name: "Skip catch-up quick scans", help: "A missed scheduled quick scan isn't run later at a bad moment (it waits for the next one).", kind: PrefKind::Bool, target: "true", recommended: false },
];

/// Opt-in exclusions: only the suite's own regenerated caches.
pub const EXCLUSIONS: &[(&str, &str, &str)] = &[
    ("video_cache", r"GalaxyStudio\Video\cache", "Cosmos Studio (video) proxies and render cache"),
    ("gallery_thumbs", r"GalaxyStudio\Gallery\thumbs", "Cosmos Gallery thumbnails"),
];

pub fn exclusion_path(id: &str) -> Option<String> {
    EXCLUSIONS.iter().find(|e| e.0 == id).map(|e| super::shell::local_appdata().join(e.1).display().to_string())
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub realtime: Option<bool>,
    pub tamper: Option<bool>,
    pub sig_age: Option<u32>,
    pub sig_version: String,
    pub last_quick: String,
    pub last_full: String,
    pub threats: usize,
    /// pref id → current value as text ("true", "20", "03:00").
    pub prefs: Vec<(&'static str, String)>,
    pub error: Option<String>,
}

fn cim_date(s: &str) -> String {
    // "20261221030512.000000+060" → "2026-12-21 03:05"
    if s.len() < 12 || !s.is_ascii() || s.starts_with("1601") { return "never".into(); }
    format!("{}-{}-{} {}:{}", &s[0..4], &s[4..6], &s[6..8], &s[8..10], &s[10..12])
}

fn var_text(v: &V) -> String {
    match v { V::Bool(b) => b.to_string(), V::Int(i) => i.to_string(), V::U8(b) => b.to_string(), V::Str(s) => s.clone(), V::StrArray(a) => a.join(";") }
}

/// Blocking WMI reads; call on a worker.
pub fn status() -> Status {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut s = Status::default();
    let w = match Wmi::connect(NS) { Ok(w) => w, Err(e) => { s.error = Some(e.message()); return s } };
    if let Some(o) = w.first("SELECT * FROM MSFT_MpComputerStatus") {
        s.realtime = wmi::get_bool(&o, "RealTimeProtectionEnabled");
        s.tamper = wmi::get_bool(&o, "IsTamperProtected");
        s.sig_age = wmi::get_u32(&o, "AntivirusSignatureAge");
        s.sig_version = wmi::get_string(&o, "AntivirusSignatureVersion").unwrap_or_default();
        s.last_quick = wmi::get_string(&o, "QuickScanEndTime").map(|d| cim_date(&d)).unwrap_or_else(|| "never".into());
        s.last_full = wmi::get_string(&o, "FullScanEndTime").map(|d| cim_date(&d)).unwrap_or_else(|| "never".into());
    } else {
        s.error = Some("Defender status isn't available (another antivirus may be active)".into());
    }
    s.threats = w.count("SELECT ThreatID FROM MSFT_MpThreat");
    if let Some(o) = w.first("SELECT * FROM MSFT_MpPreference") {
        for p in PREFS {
            if let Some(v) = wmi::get(&o, p.wmi) {
                let mut t = var_text(&v);
                if p.kind == PrefKind::Time { t = cim_time_to_hhmm(&t); }
                if !t.is_empty() { s.prefs.push((p.id, t)); }
            }
        }
    }
    s
}

/// Time-of-day values come as CIM intervals ("00000000030000.000000:000") or minutes.
fn cim_time_to_hhmm(t: &str) -> String {
    if t.len() >= 14 && t.is_ascii() && t.contains('.') {
        return format!("{}:{}", &t[8..10], &t[10..12]);
    }
    t.parse::<u32>().map(|m| format!("{:02}:{:02}", m / 60, m % 60)).unwrap_or_default()
}

pub enum Request { Pref(&'static Pref, String), Exclude(bool, String), Scan(&'static str) }

impl Request {
    /// Validation for the elevated helper.
    pub fn parse(what: &str, value: &str) -> Result<Self, String> {
        match what {
            "exclude" => {
                let (op, id) = value.split_once('|').ok_or("expected add|id")?;
                let path = exclusion_path(id).ok_or("not an allowed exclusion")?;
                Ok(Request::Exclude(match op { "add" => true, "remove" => false, _ => return Err("add or remove".into()) }, path))
            }
            "scan" => match value { "quick" | "full" | "update" => Ok(Request::Scan(if value == "quick" { "quick" } else if value == "full" { "full" } else { "update" })), _ => Err("bad scan".into()) },
            id => {
                let p = PREFS.iter().find(|p| p.id == id).ok_or("unknown Defender preference")?;
                let ok = match p.kind {
                    PrefKind::Bool => value == "true" || value == "false",
                    // 0 = no limit: not offered, but Undo may have to put it back
                    PrefKind::Percent => value.parse::<u32>().is_ok_and(|v| v <= 100),
                    PrefKind::Time => parse_hhmm(value).is_some(),
                };
                if !ok { return Err("bad value".into()); }
                Ok(Request::Pref(p, value.to_string()))
            }
        }
    }

    pub fn run(self) -> Result<(), String> {
        match self {
            Request::Scan(kind) => {
                let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
                let exe = std::path::Path::new(&pf).join(r"Windows Defender\MpCmdRun.exe");
                let args: &[&str] = match kind { "quick" => &["-Scan", "-ScanType", "1"], "full" => &["-Scan", "-ScanType", "2"], _ => &["-SignatureUpdate"] };
                std::process::Command::new(exe).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
            }
            Request::Pref(p, v) => {
                let w = Wmi::connect(NS).map_err(|e| e.message())?;
                let var = match p.kind {
                    PrefKind::Bool => V::Bool(v == "true"),
                    PrefKind::Percent => V::U8(v.parse::<u8>().unwrap_or(50)),
                    PrefKind::Time => { let (h, m) = parse_hhmm(&v).unwrap(); V::Str(format!("00000000{h:02}{m:02}00.000000:000")) }
                };
                w.call("MSFT_MpPreference", "MSFT_MpPreference", "Set", &[(p.wmi, var)]).map(|_| ()).map_err(|e| e.message())
            }
            Request::Exclude(add, path) => {
                let w = Wmi::connect(NS).map_err(|e| e.message())?;
                let arr = V::StrArray(vec![path]);
                w.call("MSFT_MpPreference", "MSFT_MpPreference", if add { "Add" } else { "Remove" }, &[("ExclusionPath", arr)]).map(|_| ()).map_err(|e| e.message())
            }
        }
    }
}

fn parse_hhmm(v: &str) -> Option<(u32, u32)> {
    let (h, m) = v.split_once(':')?;
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}
