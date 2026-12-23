//! Sound through Core Audio (documented APIs only): the output and input devices, master volume and
//! mute of the default devices (IAudioEndpointVolume) and the per-app mixer (IAudioSessionManager2 /
//! ISimpleAudioVolume). Choosing the default device has no documented API (IPolicyConfig isn't), so
//! that opens Windows' Sound page.
//!
//! A worker thread owns the COM objects; the UI reads a snapshot and sends commands, slider moves
//! are coalesced to the latest value (like brightness).

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{GUID, Interface};

#[derive(Clone, Debug, Default)]
pub struct Device { pub name: String, pub default: bool }

#[derive(Clone, Debug, Default)]
pub struct AppVol {
    /// Lower-case exe name ("spotify.exe"): how a change finds the session again.
    pub app: String,
    pub name: String,
    pub vol: u8,
    pub mute: bool,
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub loaded: bool,
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    /// Default output / input level in % and mute; None = no such device.
    pub out: Option<(u8, bool)>,
    pub inp: Option<(u8, bool)>,
    pub apps: Vec<AppVol>,
}

enum Cmd { Refresh, Volume(bool, u8), App(String, u8) }

pub struct Audio { tx: Sender<Cmd>, pub state: Arc<Mutex<State>> }

fn com() { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } }

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> { unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } }

fn flow(input: bool) -> EDataFlow { if input { eCapture } else { eRender } }

fn device_name(d: &IMMDevice) -> String {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    unsafe {
        let Ok(store) = d.OpenPropertyStore(STGM_READ) else { return String::new() };
        let Ok(v) = store.GetValue(&PKEY_Device_FriendlyName) else { return String::new() };
        match StructuredStorage::PropVariantToStringAlloc(&v) {
            Ok(p) => { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }
            Err(_) => String::new(),
        }
    }
}

fn device_id(d: &IMMDevice) -> String {
    unsafe { d.GetId().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default() }
}

fn devices(e: &IMMDeviceEnumerator, input: bool) -> Vec<Device> {
    let def = unsafe { e.GetDefaultAudioEndpoint(flow(input), eMultimedia) }.ok().map(|d| device_id(&d));
    let mut out = vec![];
    unsafe {
        let Ok(c) = e.EnumAudioEndpoints(flow(input), DEVICE_STATE_ACTIVE) else { return out };
        for i in 0..c.GetCount().unwrap_or(0) {
            let Ok(d) = c.Item(i) else { continue };
            out.push(Device { name: device_name(&d), default: def.as_deref() == Some(device_id(&d).as_str()) });
        }
    }
    out.sort_by_key(|d| !d.default);
    out
}

fn endpoint(e: &IMMDeviceEnumerator, input: bool) -> Option<IAudioEndpointVolume> {
    unsafe { e.GetDefaultAudioEndpoint(flow(input), eMultimedia).ok()?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok() }
}

fn level(v: &IAudioEndpointVolume) -> Option<(u8, bool)> {
    unsafe { Some(((v.GetMasterVolumeLevelScalar().ok()? * 100.0).round().clamp(0.0, 100.0) as u8, v.GetMute().map(|b| b.as_bool()).unwrap_or(false))) }
}

/// Exe name of a process ("spotify.exe") and a friendly name ("Spotify").
fn process(pid: u32) -> Option<(String, String)> {
    use windows::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = windows::Win32::Foundation::CloseHandle(h);
        r.ok()?;
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        let file = path.rsplit('\\').next().unwrap_or(&path).to_string();
        let stem = file.rsplit_once('.').map(|s| s.0).unwrap_or(&file);
        let mut c = stem.chars();
        let nice = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
        Some((file.to_lowercase(), nice))
    }
}

/// Every live session of the default output: (exe, name, volume control).
fn sessions(e: &IMMDeviceEnumerator) -> Vec<(String, String, ISimpleAudioVolume)> {
    let mut out = vec![];
    unsafe {
        let Some(mgr) = e.GetDefaultAudioEndpoint(eRender, eMultimedia).ok().and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()) else { return out };
        let Ok(en) = mgr.GetSessionEnumerator() else { return out };
        for i in 0..en.GetCount().unwrap_or(0) {
            let Ok(s) = en.GetSession(i) else { continue };
            if s.GetState().ok() == Some(AudioSessionStateExpired) { continue; }
            let Ok(s2) = s.cast::<IAudioSessionControl2>() else { continue };
            if s2.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK {
                if let Ok(v) = s.cast::<ISimpleAudioVolume>() { out.push(("#system".into(), "System sounds".into(), v)); }
                continue;
            }
            let pid = s2.GetProcessId().unwrap_or(0);
            let Some((exe, name)) = process(pid) else { continue };
            if let Ok(v) = s.cast::<ISimpleAudioVolume>() { out.push((exe, name, v)); }
        }
    }
    out
}

fn snapshot(e: &IMMDeviceEnumerator) -> State {
    let mut apps: Vec<AppVol> = vec![];
    for (app, name, v) in sessions(e) {
        if apps.iter().any(|a| a.app == app) { continue; } // one row per app (Edge has many sessions)
        let vol = unsafe { (v.GetMasterVolume().unwrap_or(1.0) * 100.0).round() as u8 };
        let mute = unsafe { v.GetMute().map(|b| b.as_bool()).unwrap_or(false) };
        apps.push(AppVol { app, name, vol, mute });
    }
    apps.sort_by(|a, b| (a.app != "#system").cmp(&(b.app != "#system")).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    State { loaded: true, outputs: devices(e, false), inputs: devices(e, true), out: endpoint(e, false).and_then(|v| level(&v)), inp: endpoint(e, true).and_then(|v| level(&v)), apps }
}

const CTX: GUID = GUID::from_u128(0x6761_6c61_7879_5365_7474_696e_6773_0001);

fn set_volume(e: &IMMDeviceEnumerator, input: bool, v: u8) -> Result<(), String> {
    let ep = endpoint(e, input).ok_or("no sound device")?;
    unsafe { ep.SetMasterVolumeLevelScalar(v.min(100) as f32 / 100.0, &CTX) }.map_err(|e| e.message())
}

fn set_mute(e: &IMMDeviceEnumerator, input: bool, on: bool) -> Result<(), String> {
    let ep = endpoint(e, input).ok_or("no sound device")?;
    unsafe { ep.SetMute(on, &CTX) }.map_err(|e| e.message())
}

fn set_app(e: &IMMDeviceEnumerator, app: &str, vol: u8) -> Result<(), String> {
    let mut found = false;
    for (exe, _, v) in sessions(e) {
        if !exe.eq_ignore_ascii_case(app) { continue; }
        found = true;
        unsafe { v.SetMasterVolume(vol.min(100) as f32 / 100.0, &CTX) }.map_err(|e| e.message())?;
    }
    // Windows keeps the level of an app that isn't playing, but only a playing app's level can be changed
    if found { Ok(()) } else { Err(format!("{app} isn't playing sound right now, so its volume can't be changed")) }
}

impl Audio {
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, rx) = channel::<Cmd>();
        let state = Arc::new(Mutex::new(State::default()));
        let st = state.clone();
        crate::power::spawn("audio", move || {
            com();
            let Ok(e) = enumerator() else { st.lock().unwrap().loaded = true; ctx.request_repaint(); return };
            while let Ok(first) = rx.recv() {
                // coalesce: only the newest value of each slider matters
                let mut cmds = vec![first];
                while let Ok(c) = rx.try_recv() { cmds.push(c); }
                let mut last_vol: [Option<u8>; 2] = [None, None];
                let mut last_app: Vec<(String, u8)> = vec![];
                for c in cmds {
                    match c {
                        Cmd::Refresh => {}
                        Cmd::Volume(i, v) => last_vol[i as usize] = Some(v),
                        Cmd::App(a, v) => match last_app.iter_mut().find(|x| x.0 == a) { Some(x) => x.1 = v, None => last_app.push((a, v)) },
                    }
                }
                for (i, v) in last_vol.iter().enumerate() { if let Some(v) = v { let _ = set_volume(&e, i == 1, *v); } }
                for (a, v) in &last_app { let _ = set_app(&e, a, *v); }
                *st.lock().unwrap() = snapshot(&e);
                ctx.request_repaint();
            }
        });
        Audio { tx, state }
    }
    pub fn refresh(&self) { let _ = self.tx.send(Cmd::Refresh); }
    pub fn set_volume(&self, input: bool, v: u8) { let _ = self.tx.send(Cmd::Volume(input, v)); }
    pub fn set_app(&self, app: &str, v: u8) { let _ = self.tx.send(Cmd::App(app.into(), v)); }
    pub fn get(&self) -> State { self.state.lock().unwrap().clone() }
}

// ---- blocking one-off calls (batch / undo workers)

pub fn set_volume_now(input: bool, v: u8) -> Result<(), String> { com(); set_volume(&enumerator().map_err(|e| e.message())?, input, v) }
pub fn set_mute_now(input: bool, m: bool) -> Result<(), String> { com(); set_mute(&enumerator().map_err(|e| e.message())?, input, m) }
pub fn set_app_now(app: &str, v: u8) -> Result<(), String> { com(); set_app(&enumerator().map_err(|e| e.message())?, app, v) }
