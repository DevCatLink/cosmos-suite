//! Wi-Fi / Bluetooth radios (Windows.Devices.Radios, blocking WinRT calls on workers) and the
//! per-user privacy switches (HKCU only).

use windows::Devices::Radios::{Radio, RadioKind, RadioState};

use crate::reg::{self, Hive};

fn com() { unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); } }

#[derive(Clone, Debug)]
pub struct RadioInfo { pub kind: String, pub name: String, pub on: bool }

fn kind_id(k: RadioKind) -> &'static str {
    match k { RadioKind::WiFi => "wifi", RadioKind::Bluetooth => "bluetooth", RadioKind::MobileBroadband => "mobile", _ => "other" }
}

fn all() -> windows::core::Result<Vec<Radio>> {
    let _ = Radio::RequestAccessAsync()?.join();
    Ok(Radio::GetRadiosAsync()?.join()?.into_iter().collect())
}

/// Blocking: call on a worker.
pub fn radios() -> Vec<RadioInfo> {
    com();
    all().unwrap_or_default().into_iter().filter_map(|r| {
        let kind = kind_id(r.Kind().ok()?);
        (kind != "other").then(|| RadioInfo { kind: kind.into(), name: r.Name().map(|n| n.to_string_lossy()).unwrap_or_default(), on: r.State().ok() == Some(RadioState::On) })
    }).collect()
}

/// Blocking: switch every radio of a kind.
pub fn set_radio_now(kind: &str, on: bool) -> Result<(), String> {
    com();
    let list = all().map_err(|e| e.message())?;
    let mut found = false;
    for r in list {
        if r.Kind().map(kind_id).ok() != Some(kind) { continue; }
        found = true;
        let st = if on { RadioState::On } else { RadioState::Off };
        let res = r.SetStateAsync(st).and_then(|op| op.join()).map_err(|e| e.message())?;
        if res != windows::Devices::Radios::RadioAccessStatus::Allowed { return Err("Windows didn't allow the change".into()); }
    }
    if found { Ok(()) } else { Err("no such radio".into()) }
}

/// A Windows privacy switch made of one or more HKCU DWORDs: (key, value, when on, when off).
pub struct Privacy {
    pub id: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    pub values: &'static [(&'static str, &'static str, u32, u32)],
    /// Windows' default when the values are missing.
    pub default_on: bool,
}

pub const PRIVACY: &[Privacy] = &[
    Privacy { id: "ad_id", name: "Advertising ID", help: "Lets apps show you personalised ads using a per-user ID. Off resets and stops it.",
        values: &[(r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled", 1, 0)], default_on: true },
    Privacy { id: "tailored", name: "Tailored experiences", help: "Microsoft uses your diagnostic data for tips, ads and recommendations.",
        values: &[(r"Software\Microsoft\Windows\CurrentVersion\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", 1, 0)], default_on: true },
    Privacy { id: "language_list", name: "Websites see my language list", help: "Sites can use your language list to show local content.",
        values: &[(r"Control Panel\International\User Profile", "HttpAcceptLanguageOptOut", 0, 1)], default_on: true },
    Privacy { id: "track_launches", name: "Track app launches", help: "Windows remembers which apps you start to improve Start and search.",
        values: &[(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "Start_TrackProgs", 1, 0)], default_on: true },
    Privacy { id: "inking", name: "Improve inking & typing", help: "Sends samples of pen and keyboard input to Microsoft.",
        values: &[(r"Software\Microsoft\Input\TIPC", "Enabled", 1, 0)], default_on: false },
    Privacy { id: "settings_suggestions", name: "Suggested content in Settings", help: "Shows suggestions and offers inside the Settings app.",
        values: &[(r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", "SubscribedContent-338393Enabled", 1, 0),
                   (r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", "SubscribedContent-353694Enabled", 1, 0),
                   (r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager", "SubscribedContent-353696Enabled", 1, 0)], default_on: true },
    Privacy { id: "feedback", name: "Ask me for feedback", help: "How often Windows asks for feedback. Off = never.",
        values: &[(r"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod", 1, 0)], default_on: true },
];

pub fn privacy_on(p: &Privacy) -> bool {
    p.values.iter().all(|(k, n, on, off)| match reg::dword(Hive::Hkcu, k, n) {
        Some(v) => v == *on || (v != *off && p.default_on),
        None => p.default_on,
    })
}

/// Diagnostic data level set by policy (HKLM, read-only here). 0 security … 3 full.
pub fn telemetry_level() -> Option<u32> {
    reg::dword(Hive::Hklm, r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry")
        .or_else(|| reg::dword(Hive::Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection", "AllowTelemetry"))
}

// ---- app access to location, camera and microphone (CapabilityAccessManager consent store)

pub const CONSENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

/// HKCU key of a capability ("location", "webcam", "microphone"); `desktop` = the NonPackaged
/// subkey ("Let desktop apps access …"). Its "Value" is "Allow" or "Deny".
pub fn consent_key(cap: &str, desktop: bool) -> String {
    if desktop { format!(r"{CONSENT}\{cap}\NonPackaged") } else { format!(r"{CONSENT}\{cap}") }
}

pub fn consent(cap: &str, desktop: bool) -> bool {
    !reg::string(Hive::Hkcu, &consent_key(cap, desktop), "Value").is_some_and(|v| v.eq_ignore_ascii_case("Deny"))
}

/// The machine-wide switch (e.g. "Location services"), read-only here.
pub fn machine_consent(cap: &str) -> bool {
    !reg::string(Hive::Hklm, &format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{cap}"), "Value").is_some_and(|v| v.eq_ignore_ascii_case("Deny"))
}
