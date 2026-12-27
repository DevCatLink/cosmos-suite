//! The Control Center's "Sound" popup: output and input devices, the default one switched with a
//! tap, and the per-app mixer (audio sessions of the default output). Read when the popup opens
//! and refreshed every 1.5 s while it is open (nothing runs while it's closed).

use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, Interface, PCWSTR};

#[derive(Clone, Debug, Default)]
pub struct Device { pub id: String, pub name: String, pub default: bool }

#[derive(Clone, Debug, Default)]
pub struct AppVol { pub pid: u32, pub name: String, pub exe: Option<String>, pub volume: f32, pub muted: bool, pub system: bool }

/// A device-type glyph from the endpoint's name.
pub fn device_glyph(name: &str, input: bool) -> &'static str {
    let n = name.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| n.contains(x));
    if input { return if has(&["headset", "buds", "hands-free"]) { "\u{E95B}" } else { "\u{E720}" }; }
    if has(&["buds", "headphone", "kopfhörer", "headset", "airpods"]) { "\u{E7F6}" }
    else if has(&["hdmi", "display", "monitor", "tv", "dp audio"]) { "\u{E7F4}" }
    else if has(&["soundbar", "hw-q", "hw-s", "sound bar"]) { "\u{E7F5}" }
    else { "\u{E767}" }
}

fn enumerator() -> Option<IMMDeviceEnumerator> { unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() } }

fn id_of(d: &IMMDevice) -> Option<String> {
    unsafe { let p = d.GetId().ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s }
}

fn friendly_name(d: &IMMDevice) -> String {
    use windows::Win32::Foundation::PROPERTYKEY;
    // PKEY_Device_FriendlyName
    const KEY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    unsafe {
        (|| {
            let st = d.OpenPropertyStore(STGM_READ).ok()?;
            let v = st.GetValue(&KEY).ok()?;
            let s = windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&v).ok()?;
            let out = s.to_string().ok();
            CoTaskMemFree(Some(s.0 as _));
            out
        })().unwrap_or_else(|| "Audio device".into())
    }
}

/// Active output (`input` false) or input devices, the default one marked.
pub fn devices(input: bool) -> Vec<Device> {
    let Some(e) = enumerator() else { return Vec::new() };
    let flow = if input { eCapture } else { eRender };
    unsafe {
        let def = e.GetDefaultAudioEndpoint(flow, eConsole).ok().and_then(|d| id_of(&d));
        let Ok(col) = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { return Vec::new() };
        let n = col.GetCount().unwrap_or(0);
        (0..n).filter_map(|i| {
            let d = col.Item(i).ok()?;
            let id = id_of(&d)?;
            Some(Device { name: friendly_name(&d), default: def.as_deref() == Some(id.as_str()), id })
        }).collect()
    }
}

/// Make a device the default for every role. Windows has no documented call for this; the
/// `IPolicyConfig` interface that Windows' own sound settings use is called through its vtable
/// and every failure is only reported (the caller then opens Sound settings).
pub fn set_default(id: &str) -> Result<(), String> {
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    unsafe {
        let unk: windows::core::IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL).map_err(|e| format!("policy config: {e}"))?;
        let mut pc: *mut std::ffi::c_void = std::ptr::null_mut();
        unk.query(&IID_POLICY_CONFIG, &mut pc).ok().map_err(|e| format!("IPolicyConfig: {e}"))?;
        if pc.is_null() { return Err("IPolicyConfig: null".into()); }
        // vtable: IUnknown (3), 10 methods, then SetDefaultEndpoint(id, role) at slot 13
        let vt = *(pc as *const *const usize);
        let f: extern "system" fn(*mut std::ffi::c_void, PCWSTR, i32) -> windows::core::HRESULT = std::mem::transmute(*vt.add(13));
        let w = windows::core::HSTRING::from(id);
        let mut res = Ok(());
        for role in 0..3 { // eConsole, eMultimedia, eCommunications
            let hr = f(pc, PCWSTR(w.as_ptr()), role);
            if hr.is_err() { res = Err(format!("SetDefaultEndpoint {:#x}", hr.0)); }
        }
        let release: extern "system" fn(*mut std::ffi::c_void) -> u32 = std::mem::transmute(*vt.add(2));
        release(pc);
        res
    }
}

const WEBVIEW: &str = "msedgewebview2.exe";

fn is_webview(path: &str) -> bool { path.rsplit('\\').next().is_some_and(|f| f.eq_ignore_ascii_case(WEBVIEW)) }

/// A running program: its parent's pid and its file name.
type Procs = std::collections::HashMap<u32, (u32, String)>;

fn processes() -> Procs {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut v = Procs::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            v.insert(e.th32ProcessID, (e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..end])));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
    v
}

/// The app that a WebView2 process belongs to: the first program above it that isn't WebView2 itself.
fn web_owner(procs: &Procs, pid: u32) -> Option<u32> {
    let mut at = pid;
    // the browser process sits between the sound process and the app; the limit guards against a loop
    for _ in 0..8 {
        let up = procs.get(&at)?.0;
        let (_, name) = procs.get(&up).filter(|_| up != 0 && up != at)?;
        if !is_webview(name) { return Some(up); }
        at = up;
    }
    None
}

/// Audio sessions of the default output (apps playing or holding audio), by process.
pub fn sessions() -> Vec<AppVol> {
    let Some(e) = enumerator() else { return Vec::new() };
    let mut out: Vec<AppVol> = Vec::new();
    let mut procs = None;
    unsafe {
        let Ok(dev) = e.GetDefaultAudioEndpoint(eRender, eConsole) else { return out };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
        let Ok(en) = mgr.GetSessionEnumerator() else { return out };
        for i in 0..en.GetCount().unwrap_or(0) {
            let Ok(c) = en.GetSession(i) else { continue };
            if c.GetState().is_ok_and(|s| s == AudioSessionStateExpired) { continue; }
            let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
            let Ok(sv) = c.cast::<ISimpleAudioVolume>() else { continue };
            let pid = c2.GetProcessId().unwrap_or(0);
            let system = c2.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK;
            if out.iter().any(|a| a.pid == pid && !system) { continue; }
            let exe = (pid != 0).then(|| crate::tasks::process_path(pid)).flatten();
            // web apps play through Edge's WebView2: show the app it belongs to
            let exe = match exe {
                Some(e) if is_webview(&e) => web_owner(procs.get_or_insert_with(processes), pid).and_then(crate::tasks::process_path).or(Some(e)),
                e => e,
            };
            let name = if system { "System sounds".to_string() } else {
                exe.as_deref().and_then(crate::icons::file_description)
                    .or_else(|| exe.as_deref().and_then(|e| std::path::Path::new(e).file_stem().map(|s| s.to_string_lossy().to_string())))
                    .unwrap_or_else(|| "App".into())
            };
            out.push(AppVol { pid, name, exe, volume: sv.GetMasterVolume().unwrap_or(1.0), muted: sv.GetMute().map(|m| m.as_bool()).unwrap_or(false), system });
        }
    }
    out.sort_by_key(|a| (a.system, a.name.to_lowercase()));
    out
}

/// Change one app's volume / mute (every session of that process on the default output).
pub fn set_app(pid: u32, volume: Option<f32>, mute: Option<bool>) {
    let Some(e) = enumerator() else { return };
    unsafe {
        let Ok(dev) = e.GetDefaultAudioEndpoint(eRender, eConsole) else { return };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return };
        let Ok(en) = mgr.GetSessionEnumerator() else { return };
        for i in 0..en.GetCount().unwrap_or(0) {
            let Ok(c) = en.GetSession(i) else { continue };
            let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
            if c2.GetProcessId().unwrap_or(u32::MAX) != pid { continue; }
            let Ok(sv) = c.cast::<ISimpleAudioVolume>() else { continue };
            if let Some(v) = volume { let _ = sv.SetMasterVolume(v.clamp(0.0, 1.0), std::ptr::null()); }
            if let Some(m) = mute { let _ = sv.SetMute(m, std::ptr::null()); }
        }
    }
}

/// Every audio session of an exe (without ".exe") on the default output.
fn exe_sessions(exe: &str) -> Vec<ISimpleAudioVolume> {
    let mut out = Vec::new();
    let Some(e) = enumerator() else { return out };
    unsafe {
        let Ok(dev) = e.GetDefaultAudioEndpoint(eRender, eConsole) else { return out };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
        let Ok(en) = mgr.GetSessionEnumerator() else { return out };
        let name = format!("\\{exe}.exe");
        for i in 0..en.GetCount().unwrap_or(0) {
            let Ok(c) = en.GetSession(i) else { continue };
            if c.GetState().is_ok_and(|s| s == AudioSessionStateExpired) { continue; }
            let pid = c.cast::<IAudioSessionControl2>().and_then(|c| c.GetProcessId()).unwrap_or(0);
            if pid == 0 || !crate::tasks::process_path(pid).is_some_and(|p| p.to_lowercase().ends_with(&name)) { continue; }
            if let Ok(v) = c.cast::<ISimpleAudioVolume>() { out.push(v); }
        }
    }
    out
}

/// An app's volume in the mixer (0-100, 0 when muted); None without a sound session.
pub fn exe_volume(exe: &str) -> Option<u8> {
    exe_sessions(exe).iter().map(|v| unsafe {
        if v.GetMute().is_ok_and(|m| m.as_bool()) { 0 } else { (v.GetMasterVolume().unwrap_or(1.0) * 100.0).round() as u8 }
    }).max()
}

pub fn set_exe_volume(exe: &str, volume: u8) {
    for v in exe_sessions(exe) {
        unsafe {
            let _ = v.SetMasterVolume(volume.min(100) as f32 / 100.0, std::ptr::null());
            if volume > 0 { let _ = v.SetMute(false, std::ptr::null()); }
        }
    }
}

/// Connect (`true`) or disconnect a paired Bluetooth audio device, found by its device container:
/// the documented one-shot properties of the Bluetooth audio driver (KSPROPSETID_BtAudio,
/// KSPROPERTY_ONESHOT_RECONNECT / _DISCONNECT) on the KS filter behind one of its audio endpoints,
/// the same request Windows' own Bluetooth settings make. Err = the caller opens Bluetooth settings.
pub fn bt_audio_connect(container: GUID, connect: bool) -> Result<(), String> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
    // PKEY_Device_ContainerId
    const CONTAINER: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 };
    const IID_IKSCONTROL: GUID = GUID::from_u128(0x28f54685_06fd_11d2_b27a_00a0c9223196);
    const KSPROPSETID_BTAUDIO: GUID = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
    #[repr(C)] struct KsProperty { set: GUID, id: u32, flags: u32 }
    let e = enumerator().ok_or("no audio device enumerator")?;
    unsafe {
        // the device's endpoints in any state (a disconnected headset's are "unplugged")
        let all = DEVICE_STATE(0xf); // DEVICE_STATEMASK_ALL
        let col = e.EnumAudioEndpoints(eAll, all).map_err(|e| format!("endpoints: {e}"))?;
        let mut last = "no audio endpoint for this device".to_string();
        for i in 0..col.GetCount().unwrap_or(0) {
            let Ok(ep) = col.Item(i) else { continue };
            let same = ep.OpenPropertyStore(STGM_READ).ok().and_then(|st| st.GetValue(&CONTAINER).ok()).and_then(|v| PropVariantToGUID(&v).ok()) == Some(container);
            if !same { continue; }
            // endpoint → its connector → the KS filter it is connected to → IKsControl
            let filter = (|| -> windows::core::Result<IMMDevice> {
                let topo: IDeviceTopology = ep.Activate(CLSCTX_ALL, None)?;
                let other = topo.GetConnector(0)?.GetConnectedTo()?;
                let id = other.cast::<IPart>()?.GetTopologyObject()?.GetDeviceId()?;
                let dev = e.GetDevice(PCWSTR(id.0));
                CoTaskMemFree(Some(id.0 as _));
                dev
            })();
            let Ok(filter) = filter else { last = "no Bluetooth audio filter".into(); continue };
            let mut ks: *mut std::ffi::c_void = std::ptr::null_mut();
            if (Interface::vtable(&filter).Activate)(filter.as_raw(), &IID_IKSCONTROL, CLSCTX_ALL, std::ptr::null(), &mut ks).is_err() || ks.is_null() { last = "no IKsControl".into(); continue; }
            let ks = windows::core::IUnknown::from_raw(ks); // released on drop
            let mut prop = KsProperty { set: KSPROPSETID_BTAUDIO, id: if connect { 0 } else { 1 }, flags: 1 /* KSPROPERTY_TYPE_GET */ };
            let mut got = 0u32;
            // IKsControl::KsProperty is the first method after IUnknown
            let f: extern "system" fn(*mut std::ffi::c_void, *mut KsProperty, u32, *mut std::ffi::c_void, u32, *mut u32) -> windows::core::HRESULT =
                std::mem::transmute(*(*(ks.as_raw() as *const *const usize)).add(3));
            let hr = f(ks.as_raw(), &mut prop, std::mem::size_of::<KsProperty>() as u32, std::ptr::null_mut(), 0, &mut got);
            if hr.is_ok() { return Ok(()); }
            last = format!("KsProperty {:#x}", hr.0);
        }
        Err(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn procs(v: &[(u32, u32, &str)]) -> Procs { v.iter().map(|p| (p.0, (p.1, p.2.to_string()))).collect() }

    #[test]
    fn web_sound_belongs_to_the_app() {
        let p = procs(&[(10, 4, "GalaxyMusic.exe"), (20, 10, "msedgewebview2.exe"), (30, 20, "MSEDGEWEBVIEW2.EXE")]);
        assert_eq!(web_owner(&p, 30), Some(10));
        assert_eq!(web_owner(&p, 20), Some(10));
        // the app is gone, or the list goes in a circle
        assert_eq!(web_owner(&procs(&[(20, 10, "msedgewebview2.exe")]), 20), None);
        assert_eq!(web_owner(&procs(&[(20, 30, "msedgewebview2.exe"), (30, 20, "msedgewebview2.exe")]), 20), None);
        assert!(is_webview("C:\\Program Files (x86)\\Microsoft\\EdgeWebView\\msedgewebview2.exe"));
        assert!(!is_webview("C:\\Program Files\\msedge.exe"));
    }
}
