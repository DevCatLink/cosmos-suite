//! "Galaxy Book" page data: model, SoC, RAM, Windows build, uptime, and the Fn-key health check
//! (which components each Fn shortcut needs, and whether they are present and running).

use crate::reg::{self, Hive};
use super::services;

#[derive(Clone, Debug, Default)]
pub struct About {
    pub maker: String,
    pub model: String,
    pub family: String,
    pub bios: String,
    pub soc: String,
    pub cores: String,
    pub ram_gb: f32,
    pub windows: String,
    pub uptime_s: u64,
}

/// Is this a Samsung PC (the Galaxy Book), so the Fn-key check, Samsung's battery protection and
/// the "Galaxy Book" name apply? SMBIOS system manufacturer (the value WMI's
/// Win32_ComputerSystem.Manufacturer reports, read from the registry copy instead of a WMI
/// query), or Samsung's own platform services when the firmware says something else.
/// The desktop PC (no Samsung parts) gets a plain "This PC" page. Worked out once per run.
pub fn samsung_pc() -> bool {
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| {
        let maker = reg::string(Hive::Hklm, r"HARDWARE\DESCRIPTION\System\BIOS", "SystemManufacturer").unwrap_or_default();
        maker.to_ascii_lowercase().contains("samsung")
            || services::all().iter().any(|s| format!("{} {}", s.name, s.display).to_ascii_lowercase().contains("samsung"))
    })
}

/// Does this PC have a battery? Only a clear "no system battery" from Windows counts as no, so a
/// laptop never loses its battery cards over a failed read. Worked out once per run.
pub fn has_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAS.get_or_init(|| {
        let mut s = SYSTEM_POWER_STATUS::default();
        !(unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.BatteryFlag == 128)
    })
}

pub fn read() -> About {
    const BIOS: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
    const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let s = |k: &str, n: &str| reg::string(Hive::Hklm, k, n).unwrap_or_default().trim().to_string();
    let build: u32 = s(NT, "CurrentBuild").parse().unwrap_or(0);
    let ubr = reg::dword(Hive::Hklm, NT, "UBR").unwrap_or(0);
    let product = if build >= 22000 { s(NT, "ProductName").replace("Windows 10", "Windows 11") } else { s(NT, "ProductName") };
    let branch = reg::string(Hive::Hklm, r"SOFTWARE\Microsoft\WindowsSelfHost\Applicability", "BranchName");
    let mut windows = format!("{product} {} · build {build}.{ubr}", s(NT, "DisplayVersion"));
    if let Some(b) = branch { windows += &format!(" · Insider ({b})"); }
    let mut kb = 0u64;
    unsafe { let _ = windows::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory(&mut kb); }
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    About {
        maker: s(BIOS, "SystemManufacturer"),
        model: s(BIOS, "SystemProductName"),
        family: s(BIOS, "SystemFamily"),
        bios: s(BIOS, "BIOSVersion"),
        soc: s(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString"),
        cores: cores(n),
        ram_gb: kb as f32 / 1048576.0,
        windows,
        uptime_s: unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000,
    }
}

/// "12 cores", or "8 cores (4 fast + 4 efficient)" when Windows reports two kinds.
fn cores(n: usize) -> String {
    let d = galaxy_device_info::device();
    if !cfg!(target_arch = "aarch64") { return format!("{n} threads"); }
    if !d.mixed_cores() { return format!("{n} cores"); }
    let fast = d.fast_cores();
    format!("{n} cores ({fast} fast + {} efficient)", d.classes.len() - fast)
}

/// Is the key list below the one printed on this laptop? Only checked on the Galaxy Book S.
pub fn fn_layout_known() -> bool { galaxy_device_info::device().product_name().as_deref() == Some("Galaxy Book S") }

/// A component an Fn key depends on.
#[derive(Clone, Debug)]
pub struct Component { pub name: String, pub ok: bool, pub detail: String }

pub struct FnKey { pub keys: &'static str, pub action: &'static str, pub needs: &'static [&'static str] }

/// Galaxy Book S Fn layout (check the icons printed on the keys; models differ slightly).
pub const FN_KEYS: &[FnKey] = &[
    FnKey { keys: "Fn + F1", action: "Open Samsung Settings", needs: &["samsung_settings"] },
    FnKey { keys: "Fn + F2 / F3", action: "Screen brightness", needs: &["brightness", "samsung_platform", "wmi"] },
    FnKey { keys: "Fn + F4", action: "Display / projection switch", needs: &[] },
    FnKey { keys: "Fn + F5", action: "Touchpad on/off", needs: &["hid", "samsung_platform"] },
    FnKey { keys: "Fn + F6", action: "Mute", needs: &["audio"] },
    FnKey { keys: "Fn + F7 / F8", action: "Volume down / up", needs: &["audio"] },
    FnKey { keys: "Fn + F9 / F10", action: "Keyboard backlight", needs: &["samsung_platform", "hid"] },
    FnKey { keys: "Fn + F12", action: "Airplane mode (if printed on the key)", needs: &["radio"] },
    FnKey { keys: "Fn + Esc", action: "Fn lock", needs: &["samsung_settings", "samsung_platform"] },
];

fn svc(name: &str) -> (bool, String) {
    match services::query(name) {
        Some(i) => (i.running, format!("{} · {}", if i.running { "running" } else { "stopped" }, i.start.label())),
        None => (false, "not installed".into()),
    }
}

/// Check every component id used by FN_KEYS (blocking: worker). `brightness` comes from the UI's
/// brightness worker (Some = Windows can set the panel brightness).
pub fn components(brightness: bool) -> Vec<(&'static str, Component)> {
    let mut out = vec![];
    let both = |a: (bool, String), b: (bool, String)| (a.0 && b.0, format!("{} / {}", a.1, b.1));
    let (ok, d) = both(svc("Audiosrv"), svc("AudioEndpointBuilder"));
    out.push(("audio", Component { name: "Windows Audio".into(), ok, detail: d }));
    let (ok, d) = svc("hidserv");
    out.push(("hid", Component { name: "Human Interface Device service".into(), ok: ok || d.contains("Manual"), detail: format!("{d} (starts on demand)") }));
    let (ok, d) = svc("RmSvc");
    out.push(("radio", Component { name: "Radio Management (airplane mode)".into(), ok: ok || d.contains("Manual"), detail: d }));
    let (ok, d) = svc("Winmgmt");
    out.push(("wmi", Component { name: "WMI".into(), ok, detail: d }));
    out.push(("brightness", Component { name: "Display brightness provider".into(), ok: brightness, detail: if brightness { "available".into() } else { "not answering".into() } }));
    let samsung: Vec<services::Running> = services::all().into_iter().filter(|s| format!("{} {}", s.name, s.display).to_lowercase().contains("samsung")).collect();
    let running = samsung.iter().filter(|s| s.pid != 0).count();
    out.push(("samsung_platform", Component { name: "Samsung platform services".into(), ok: running > 0,
        detail: if samsung.is_empty() { "none installed (install Samsung System Support / Samsung Settings)".into() }
            else { samsung.iter().map(|s| format!("{}: {}", if s.display.is_empty() { &s.name } else { &s.display }, if s.pid != 0 { "running" } else { "stopped" })).collect::<Vec<_>>().join(", ") } }));
    let ss = super::shell::samsung_settings();
    out.push(("samsung_settings", Component { name: "Samsung Settings app".into(), ok: ss.is_some(), detail: if ss.is_some() { "installed".into() } else { "not installed".into() } }));
    out
}

/// The serial number printed on the laptop (WMI Win32_BIOS; blocking: a worker).
pub fn serial() -> String {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    super::wmi::Wmi::connect(r"ROOT\CIMV2").ok().and_then(|w| w.first("SELECT SerialNumber FROM Win32_BIOS")).and_then(|o| super::wmi::get_string(&o, "SerialNumber"))
        .map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "–".into())
}

/// This PC's name (the one networks and Quick Share show).
pub fn pc_name() -> String {
    use windows::Win32::System::SystemInformation::*;
    let mut buf = [0u16; 64];
    let mut n = buf.len() as u32;
    unsafe { if GetComputerNameExW(ComputerNamePhysicalDnsHostname, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n).is_err() { return String::new(); } }
    String::from_utf16_lossy(&buf[..n as usize])
}
