//! The virtual monitor: "Virtual Display Driver" (VirtualDrivers/Virtual-Display-Driver, MIT),
//! an Indirect Display (IddCx, user-mode UMDF) driver with a signed ARM64 package.
//!
//! Package: release 26.12.2, asset `VirtualDisplayDriver-ARM64.Driver.Only.zip`
//! (SHA-256 51955ad1d1ad2861d3970c949a02826d19fbcce4b49cccf826770f125924ae07, 175 193 bytes).
//! The catalog and DLL carry an Authenticode signature by "SignPath Foundation" (GlobalSign
//! GCC R45 CodeSigning CA 2020 -> GlobalSign Code Signing Root R45). It is NOT a Microsoft
//! (WHQL/attestation) signature: Windows installs it after a "Would you like to install this
//! device software? Publisher: SignPath Foundation" prompt. Test signing / BCD stay untouched.
//! **Windows 11 on ARM refuses it** (0x800B0109 in setupapi.dev.log, seen on the Galaxy Book S on
//! 2026-12-22, upstream issue #465): there a driver package needs Microsoft's own signature.
//! Until such a package exists, [`CAN_INSTALL`] keeps the install from being offered.
//! The MIT licence allows redistribution and the package is small, so the three driver files
//! are embedded here byte-for-byte (verified against their SHA-256 before use).
//!
//! Settings: the driver reads `C:\VirtualDisplayDriver\vdd_settings.xml` (monitor count + mode
//! list) and listens on `\\.\pipe\MTTVirtualDisplayPipe` (`RELOAD_DRIVER`, `PING`, ...).
//! Its monitor's EDID id is `MTT1337`.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use windows::core::{HSTRING, PCWSTR, w};
use windows::Win32::Foundation::HWND;

use crate::sys::ffi::*;

pub const VERSION: &str = "26.12.2";
pub const HWID: &str = "Root\\MttVDD";
pub const CONF_DIR: &str = "C:\\VirtualDisplayDriver";
const PIPE: &str = "\\\\.\\pipe\\MTTVirtualDisplayPipe";

/// (file name, bytes, SHA-256). The embedded package is the ARM64 one; an x64 build (the
/// desktop) embeds nothing and uses a Virtual Display Driver that was installed by hand (same
/// hardware id, so `device_present` and the settings file work the same).
#[cfg(target_arch = "aarch64")]
const FILES: &[(&str, &[u8], &str)] = &[
    ("MttVDD.inf", include_bytes!("../assets/vdd/MttVDD.inf"), "77a1e2406a75ab79ec20dc448dda32982eb66ab9b9c549ec1a07e2f420616d99"),
    ("MttVDD.cat", include_bytes!("../assets/vdd/MttVDD.cat"), "6c25963ccc0e13339b34780ceed42e9ca21825aa78cfb5abf2677b5ecd0db07c"),
    ("MttVDD.dll", include_bytes!("../assets/vdd/MttVDD.dll"), "3c515c989728ae465ab22d9017b6d802ccda72aa0e8f29d3e67ea33066166d0a"),
];
#[cfg(not(target_arch = "aarch64"))]
const FILES: &[(&str, &[u8], &str)] = &[];
/// Does this build carry the driver (and so may install and remove it)?
pub const BUNDLED: bool = !FILES.is_empty();
/// Set to true together with an embedded package that carries Microsoft's signature.
const MICROSOFT_SIGNED: bool = false;
/// May this build offer to install its driver?
pub const CAN_INSTALL: bool = BUNDLED && MICROSOFT_SIGNED;
/// Where to get the x64 driver (nothing to get for ARM64, see above).
pub const DOWNLOAD_URL: &str = if BUNDLED { "" } else { "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases" };
/// Why there is no real second screen while the driver is missing.
pub const MISSING: &str = if CAN_INSTALL || !BUNDLED {
    "A real second screen needs the virtual display driver."
} else {
    "A real second screen isn't possible on this laptop yet: Windows on ARM only accepts display drivers signed by Microsoft."
};
pub const LICENSE: &str = include_str!("../assets/vdd/LICENSE.txt");

/// What the install dialog lists, line by line.
pub fn install_summary() -> Vec<String> {
    vec![
        format!("Virtual Display Driver {VERSION} for ARM64 by MikeTheTech / VirtualDrivers (MIT licence)"),
        "Signed by SignPath Foundation (not by Microsoft): Windows asks once whether to trust this publisher".into(),
        "Files: MttVDD.inf, MttVDD.cat, MttVDD.dll (user-mode display driver, runs in WUDFHost)".into(),
        "New device: Display adapters → \"Virtual Display Driver\" (one virtual monitor)".into(),
        format!("Settings folder: {CONF_DIR} (your account may edit it, so modes change without admin)"),
        "Firewall: allow Cosmos Display on the local network only (TCP/UDP 47830-47831)".into(),
        "The virtual monitor is switched off whenever no tablet is streaming".into(),
    ]
}

/// Modes the tablet can use: landscape and portrait of each preset size, 30 and 60 Hz.
pub const MODES: [(u32, u32); 4] = [(2000, 1200), (1600, 960), (1200, 2000), (960, 1600)];

pub fn settings_xml() -> String {
    let mut res = String::new();
    for (w, h) in MODES {
        res += &format!("        <resolution><width>{w}</width><height>{h}</height><refresh_rate>60</refresh_rate></resolution>\n");
    }
    format!(r#"<?xml version='1.0' encoding='utf-8'?>
<!-- Written by Cosmos Display: one virtual monitor with the Galaxy Tab S6 Lite's modes. -->
<vdd_settings>
    <monitors><count>1</count></monitors>
    <gpu><friendlyname>default</friendlyname></gpu>
    <global><g_refresh_rate>60</g_refresh_rate><g_refresh_rate>30</g_refresh_rate></global>
    <resolutions>
{res}    </resolutions>
    <logging><SendLogsThroughPipe>false</SendLogsThroughPipe><logging>false</logging><debuglogging>false</debuglogging></logging>
    <colour><SDR10bit>false</SDR10bit><HDRPlus>false</HDRPlus><ColourFormat>RGB</ColourFormat></colour>
    <cursor><HardwareCursor>true</HardwareCursor><CursorMaxX>128</CursorMaxX><CursorMaxY>128</CursorMaxY><AlphaCursorSupport>true</AlphaCursorSupport><XorCursorSupportLevel>2</XorCursorSupportLevel></cursor>
    <edid><CustomEdid>false</CustomEdid><PreventSpoof>false</PreventSpoof><EdidCeaOverride>false</EdidCeaOverride></edid>
    <edid_integration><enabled>false</enabled></edid_integration>
    <auto_resolutions><enabled>false</enabled></auto_resolutions>
    <color_advanced><bit_depth_management><auto_select_from_color_space>false</auto_select_from_color_space><force_bit_depth>8</force_bit_depth><fp16_surface_support>true</fp16_surface_support></bit_depth_management></color_advanced>
</vdd_settings>
"#)
}

fn sha(b: &[u8]) -> String { galaxy_display_proto::pair::hex(&Sha256::digest(b)) }

// ------------------------------------------------------------------ status (no admin needed)

/// Is a virtual display device there with its driver? (A refused install leaves a device without one.)
pub fn device_present() -> bool { devices(has_driver).contains(&true) }

/// Did a refused install leave devices without a driver behind?
pub fn leftovers() -> bool { devices(has_driver).contains(&false) }

fn has_driver(set: HDEVINFO, d: &SP_DEVINFO_DATA) -> bool { !property(set, d, SPDRP_SERVICE).is_empty() }

/// A text property of a device (several texts are separated by NULs), empty if it has none.
fn property(set: HDEVINFO, d: &SP_DEVINFO_DATA, which: u32) -> String {
    let mut buf = [0u8; 1024];
    if !unsafe { SetupDiGetDeviceRegistryPropertyW(set, d, which, std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, std::ptr::null_mut()) }.as_bool() { return String::new(); }
    let text: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&text).trim_end_matches('\0').to_string()
}

/// Calls `f` for each Root\MttVDD device (whatever its class: one without a driver may have none).
fn devices<R>(mut f: impl FnMut(HDEVINFO, &SP_DEVINFO_DATA) -> R) -> Vec<R> {
    let mut out = vec![];
    unsafe {
        let set = SetupDiGetClassDevsW(std::ptr::null(), w!("ROOT"), HWND::default(), DIGCF_PRESENT | DIGCF_ALLCLASSES);
        if set == INVALID_HDEVINFO { return out; }
        let mut i = 0;
        loop {
            let mut d = SP_DEVINFO_DATA::new();
            if !SetupDiEnumDeviceInfo(set, i, &mut d).as_bool() { break; }
            i += 1;
            if property(set, &d, SPDRP_HARDWAREID).split('\0').any(|s| s.eq_ignore_ascii_case(HWID)) { out.push(f(set, &d)); }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// Ask the running driver to re-read vdd_settings.xml and re-create its monitor.
pub fn reload() -> Result<(), String> { pipe_command("RELOAD_DRIVER") }

fn pipe_command(cmd: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::*;
    unsafe {
        let h = CreateFileW(&HSTRING::from(PIPE), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)
            .map_err(|e| format!("The virtual display driver isn't running ({})", e.message()))?;
        let w: Vec<u16> = cmd.encode_utf16().collect();
        let bytes = std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2);
        let mut n = 0;
        let ok = crate::sys::ffi::WriteFile(h, bytes.as_ptr(), bytes.len() as u32, &mut n, std::ptr::null_mut()).as_bool();
        let _ = CloseHandle(h);
        if ok { Ok(()) } else { Err(windows::core::Error::from_thread().message().to_string()) }
    }
}

/// Make sure the driver offers our modes. Rewrites the XML (only if it lacks them) and reloads.
pub fn ensure_modes() -> Result<bool, String> {
    let p = Path::new(CONF_DIR).join("vdd_settings.xml");
    let cur = std::fs::read_to_string(&p).unwrap_or_default();
    let has_all = MODES.iter().all(|(w, h)| cur.contains(&format!("<width>{w}</width><height>{h}</height>")));
    if has_all { return Ok(false); }
    // someone's own configuration (driver installed by hand): keep a copy, once
    let bak = p.with_extension("before-galaxy-display.xml");
    if !cur.is_empty() && !cur.contains("Written by Galaxy Display") /* COSMOS-KEEP */ && !cur.contains("Written by Cosmos Display") && !bak.exists() { let _ = std::fs::write(&bak, &cur); }
    std::fs::write(&p, settings_xml()).map_err(|e| format!("Couldn't update {}: {e}. Reinstall the driver from Cosmos Display.", p.display()))?;
    reload()?;
    Ok(true)
}

// ------------------------------------------------------------------ elevated operations (--admin)

fn staging_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\ProgramData"));
    base.join("GalaxyStudio").join("Display").join("VirtualDisplayDriver")
}

/// Runs elevated. `user_sid` = the account that started Cosmos Display (gets write access to
/// the settings folder, so changing modes later needs no admin).
pub fn install(user_sid: &str) -> Result<String, String> {
    if BUNDLED && !CAN_INSTALL { return Err(MISSING.into()); }
    if FILES.is_empty() {
        return Err("This x64 build of Cosmos Display has no driver package of its own. Install \"Virtual Display Driver\" (x64) by VirtualDrivers yourself; Cosmos Display uses it as soon as Windows lists it.".into());
    }
    // 1. package files, verified
    let dir = staging_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for &(name, bytes, want) in FILES {
        if sha(bytes) != want { return Err(format!("{name} is corrupted (hash mismatch); download Cosmos Display again")); }
        std::fs::write(dir.join(name), bytes).map_err(|e| format!("{name}: {e}"))?;
    }
    std::fs::write(dir.join("LICENSE.txt"), LICENSE).ok();
    // 2. settings the driver reads at start
    std::fs::create_dir_all(CONF_DIR).map_err(|e| format!("{CONF_DIR}: {e}"))?;
    std::fs::write(Path::new(CONF_DIR).join("vdd_settings.xml"), settings_xml()).map_err(|e| format!("settings: {e}"))?;
    if user_sid.starts_with("S-1-") {
        let _ = run_hidden("icacls.exe", &[CONF_DIR, "/grant", &format!("*{user_sid}:(OI)(CI)M"), "/T", "/Q"]);
    }
    // 3. the root-enumerated device (once), then the driver on it
    if !device_present() { create_device()?; }
    let inf = HSTRING::from(dir.join("MttVDD.inf").display().to_string());
    let mut reboot = windows::core::BOOL(0);
    let hwid = HSTRING::from(HWID);
    unsafe {
        if !UpdateDriverForPlugAndPlayDevicesW(HWND::default(), PCWSTR(hwid.as_ptr()), PCWSTR(inf.as_ptr()), INSTALLFLAG_FORCE, &mut reboot).as_bool() {
            let e = windows::core::Error::from_thread();
            let _ = remove_leftovers();
            // Windows itself cuts "untrusted root" (0x800B0109) down to 0x109 here, a code without a text
            let why = if e.code().0 as u32 & 0xFFFF == 0x109 { "it doesn't accept the driver's signature".to_string() } else { e.message() };
            return Err(format!("Windows didn't install the driver: {why} (0x{:08X})", e.code().0));
        }
    }
    // 4. firewall: local subnet only
    firewall(true)?;
    Ok(if reboot.as_bool() { "Installed. Windows asks for a restart before the virtual monitor works.".into() } else { "Installed.".into() })
}

fn create_device() -> Result<(), String> {
    unsafe {
        let set = SetupDiCreateDeviceInfoList(&GUID_DEVCLASS_DISPLAY, HWND::default());
        if set == INVALID_HDEVINFO { return Err("Couldn't create the virtual display device".into()); }
        let mut d = SP_DEVINFO_DATA::new();
        // REG_MULTI_SZ: "Root\MttVDD\0\0"
        let ids: Vec<u16> = HWID.encode_utf16().chain([0, 0]).collect();
        let ok = SetupDiCreateDeviceInfoW(set, w!("Display"), &GUID_DEVCLASS_DISPLAY, PCWSTR::null(), HWND::default(), DICD_GENERATE_ID, &mut d).as_bool()
            && SetupDiSetDeviceRegistryPropertyW(set, &mut d, SPDRP_HARDWAREID, ids.as_ptr() as *const u8, (ids.len() * 2) as u32).as_bool()
            && SetupDiCallClassInstaller(DIF_REGISTERDEVICE, set, &d).as_bool();
        let err = windows::core::Error::from_thread();
        let _ = SetupDiDestroyDeviceInfoList(set);
        if ok { Ok(()) } else { Err(format!("Couldn't create the virtual display device: {}", err.message())) }
    }
}

/// Runs elevated: remove what a refused install left behind. A working driver stays as it is.
pub fn remove_leftovers() -> Result<String, String> {
    let failed = devices(|set, d| {
        if has_driver(set, d) || unsafe { DiUninstallDevice(HWND::default(), set, d, 0, std::ptr::null_mut()) }.as_bool() { None }
        else { Some(windows::core::Error::from_thread().message()) }
    }).into_iter().flatten().next();
    if let Some(e) = failed { return Err(format!("Couldn't remove a device: {e}")); }
    if !device_present() {
        let _ = std::fs::remove_dir_all(CONF_DIR);
        let _ = std::fs::remove_dir_all(staging_dir());
    }
    Ok("Removed what the failed driver install left behind.".into())
}

/// Runs elevated: remove the device(s), the driver package(s), the settings folder and the firewall rule.
pub fn uninstall() -> Result<String, String> {
    let mut errors = vec![];
    for ok in devices(|set, d| unsafe { DiUninstallDevice(HWND::default(), set, d, 0, std::ptr::null_mut()).as_bool() }) {
        if !ok { errors.push(format!("device: {}", windows::core::Error::from_thread().message())); }
    }
    for inf in oem_infs() {
        let p = HSTRING::from(inf.display().to_string());
        if !unsafe { DiUninstallDriverW(HWND::default(), PCWSTR(p.as_ptr()), 0, std::ptr::null_mut()) }.as_bool() {
            errors.push(format!("{}: {}", inf.display(), windows::core::Error::from_thread().message()));
        }
    }
    let _ = std::fs::remove_dir_all(CONF_DIR);
    let _ = std::fs::remove_dir_all(staging_dir());
    let _ = firewall(false);
    if errors.is_empty() { Ok("Removed.".into()) } else { Err(errors.join("; ")) }
}

/// Driver-store copies of MttVDD.inf (C:\Windows\INF\oemNN.inf).
fn oem_infs() -> Vec<PathBuf> {
    let dir = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows")).join("INF");
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    rd.flatten().map(|e| e.path()).filter(|p| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        if !(n.starts_with("oem") && n.ends_with(".inf")) { return false; }
        let b = std::fs::read(p).unwrap_or_default();
        // INFs are UTF-16LE (with BOM) or ANSI
        let text = if b.starts_with(&[0xFF, 0xFE]) {
            String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
        } else { String::from_utf8_lossy(&b).into_owned() };
        text.contains("MttVDD.dll") && text.contains("MttVDD.cat")
    }).collect()
}

pub const FIREWALL_RULE: &str = "Galaxy Display";

/// Inbound allow rule for this exe, local subnet only (Wi-Fi, phone hotspot and USB tethering
/// are usually "Public" networks in Windows, hence both profiles).
pub fn firewall(add: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let _ = run_hidden("netsh.exe", &["advfirewall", "firewall", "delete", "rule", &format!("name={FIREWALL_RULE}")]);
    if !add { return Ok(()); }
    run_hidden("netsh.exe", &["advfirewall", "firewall", "add", "rule", &format!("name={FIREWALL_RULE}"), "dir=in", "action=allow",
        &format!("program={exe}"), "enable=yes", "profile=private,public,domain", "remoteip=localsubnet",
        "description=Cosmos Display: video and input with your tablet (local network only)"])
}

fn run_hidden(prog: &str, args: &[&str]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new(prog).args(args).creation_flags(0x0800_0000).output().map_err(|e| format!("{prog}: {e}"))?;
    if o.status.success() { Ok(()) } else { Err(format!("{prog} failed: {}", String::from_utf8_lossy(&o.stdout).trim())) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_files_match_their_hashes() {
        for &(n, b, h) in super::FILES { assert_eq!(super::sha(b), h, "{n}"); }
        assert!(super::settings_xml().contains("<width>2000</width><height>1200</height>"));
    }
}
