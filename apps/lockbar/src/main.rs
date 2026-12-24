#![windows_subsystem = "windows"]
//! Cosmos Now Bar for Windows' lock screen: a widget provider for Windows' own Widgets.
//!
//! Windows starts this program itself (COM, `-RegisterProcessAsComServer`) when the widget is
//! added or about to be shown. It shows what Cosmos Taskbar writes to
//! `%LOCALAPPDATA%\GalaxyStudio\LockBar\now.json` and sleeps until that file changes.
//! It ends by itself when no widget is left.
//!
//! `--card` writes the card, its data and the drawn pill next to `now.json` (for tests).

mod card;
mod pill;
#[allow(non_snake_case, non_camel_case_types, dead_code, clippy::all)]
mod widgets;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;
use widgets::{IWidgetProvider, IWidgetProvider_Impl, WidgetActionInvokedArgs, WidgetContext, WidgetContextChangedArgs, WidgetManager, WidgetUpdateRequestOptions};
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindFirstChangeNotificationW, FindNextChangeNotification};
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoInitializeEx, CoRegisterClassObject, CoRevokeClassObject, IClassFactory, IClassFactory_Impl, REGCLS_MULTIPLEUSE};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForMultipleObjects, WaitForSingleObject};
use windows::core::{BOOL, GUID, HSTRING, IUnknown, Interface, Ref, Result, implement};

/// The same id is in the package's manifest.
const CLSID: GUID = GUID::from_u128(0x6b0a7c52_3f0e_4f0b_9d53_8f3c1f6e21a7);

/// The widgets on screen (normally one).
static WIDGETS: Mutex<Vec<HSTRING>> = Mutex::new(Vec::new());

fn suite_dir() -> PathBuf { PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("GalaxyStudio") }
fn dir() -> PathBuf { suite_dir().join("LockBar") }
/// Tells the taskbar that the widget is in use.
fn marker() -> PathBuf { suite_dir().join("live").join("lockbar.on") }

/// A few lines about what happened; never what is playing.
fn log(line: &str) {
    use std::io::Write;
    let p = dir().join("lockbar.log");
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 100_000) { let _ = std::fs::remove_file(&p); }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{secs} {line}"); }
}

fn read_now() -> Option<Value> { serde_json::from_slice(&std::fs::read(dir().join("now.json")).ok()?).ok() }

/// The taskbar's process, to notice when it ends.
struct Taskbar(HANDLE);
impl Taskbar {
    fn open(pid: u32) -> Option<Self> {
        if pid == 0 { return None; }
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok().map(Self) }.filter(|t| t.runs())
    }
    fn runs(&self) -> bool { unsafe { WaitForSingleObject(self.0, 0) != WAIT_OBJECT_0 } }
}
impl Drop for Taskbar { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

fn pid_of(now: Option<&Value>) -> u32 { now.and_then(|n| n["pid"].as_u64()).unwrap_or(0) as u32 }

/// What Windows gets: the card's data, and whether there is nothing to show.
#[derive(Clone, PartialEq)]
struct Look { data: String, empty: bool }

/// Drawing takes a moment, so the last picture is kept for as long as the taskbar's words stay the same.
fn look_of(now: Option<&Value>, runs: bool) -> Look {
    static LAST: Mutex<Option<(Option<Value>, Look)>> = Mutex::new(None);
    let busy = card::busy(now, runs);
    let mut last = LAST.lock().unwrap();
    if let Some((was, look)) = &*last && was.as_ref() == busy { return look.clone(); }
    let pill = busy.and_then(|n| pill::png(n).inspect_err(|e| log(&format!("drawing failed: {e}"))).ok());
    let look = Look { data: card::data(busy, pill.as_deref()), empty: busy.is_none() };
    *last = Some((busy.cloned(), look.clone()));
    look
}

fn current() -> Look {
    let now = read_now();
    let runs = Taskbar::open(pid_of(now.as_ref())).is_some();
    look_of(now.as_ref(), runs)
}

fn show(id: &HSTRING, look: &Look) -> Result<()> {
    let u = WidgetUpdateRequestOptions::CreateInstance(id)?;
    u.SetTemplate(&card::template().into())?;
    u.SetData(&look.data.as_str().into())?;
    // tells Windows that there is nothing worth showing; what it makes of that is up to Windows
    let _ = u.SetIsPlaceholderContent(Some(look.empty));
    WidgetManager::GetDefault()?.UpdateWidget(&u)
}

fn show_all() {
    let ids = WIDGETS.lock().unwrap().clone();
    if ids.is_empty() { return; }
    let look = current();
    for id in &ids { if let Err(e) = show(id, &look) { log(&format!("update failed: {e}")); } }
}

fn add(id: HSTRING) {
    let mut w = WIDGETS.lock().unwrap();
    if !w.contains(&id) { w.push(id); }
    drop(w);
    let m = marker();
    if !m.exists() {
        if let Some(d) = m.parent() { let _ = std::fs::create_dir_all(d); }
        if let Err(e) = std::fs::write(&m, "") { log(&format!("marker: {e}")); }
    }
}

#[implement(IWidgetProvider)]
struct Provider;

/// Show the widget Windows is asking for. A picture that fails is only logged: the widget itself is
/// there all the same, and the next change tries again.
fn asked(what: &str, c: Result<WidgetContext>) -> Result<()> {
    let id = c.clone().and_then(|c| c.Id()).inspect_err(|e| log(&format!("{what}: no id: {e}")))?;
    log(&format!("{what} (size {})", c.and_then(|c| c.Size()).map_or("unknown".into(), |s| s.0.to_string())));
    add(id.clone());
    if let Err(e) = show(&id, &current()) { log(&format!("{what}: picture failed: {e}")); }
    Ok(())
}

impl IWidgetProvider_Impl for Provider_Impl {
    fn CreateWidget(&self, c: Ref<WidgetContext>) -> Result<()> { asked("widget added", c.ok().cloned()) }
    fn DeleteWidget(&self, id: &HSTRING, _state: &HSTRING) -> Result<()> {
        log("widget removed");
        let mut w = WIDGETS.lock().unwrap();
        w.retain(|x| x != id);
        if w.is_empty() { let _ = std::fs::remove_file(marker()); }
        Ok(())
    }
    /// The card has no buttons.
    fn OnActionInvoked(&self, _a: Ref<WidgetActionInvokedArgs>) -> Result<()> { log("action"); Ok(()) }
    fn OnWidgetContextChanged(&self, a: Ref<WidgetContextChangedArgs>) -> Result<()> { asked("size changed", a.ok().and_then(|a| a.WidgetContext())) }
    fn Activate(&self, c: Ref<WidgetContext>) -> Result<()> { asked("shown", c.ok().cloned()) }
    fn Deactivate(&self, _id: &HSTRING) -> Result<()> { log("out of sight"); Ok(()) }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, out: *mut *mut core::ffi::c_void) -> Result<()> {
        if !outer.is_null() { return Err(CLASS_E_NOAGGREGATION.into()); }
        let p: IWidgetProvider = Provider.into();
        let r = unsafe { p.query(iid, out).ok() };
        log(&match &r { Ok(()) => "Windows asks for the provider".to_string(), Err(e) => format!("Windows asks for {:?}: {e}", unsafe { *iid }) });
        r
    }
    fn LockServer(&self, _lock: BOOL) -> Result<()> { Ok(()) }
}

fn main() -> Result<()> {
    if std::env::args().any(|a| a == "--card") {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()?; }
        let _ = std::fs::create_dir_all(dir());
        let _ = std::fs::write(dir().join("card.json"), format!("{{\"template\":{},\"data\":{}}}", card::template(), current().data));
        if let Some(n) = read_now() { let _ = std::fs::write(dir().join("pill.png"), pill::png(&n)?); }
        return Ok(());
    }
    let _ = std::fs::create_dir_all(dir());
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()?; }
    log(concat!("start ", env!("CARGO_PKG_VERSION")));
    let factory: IClassFactory = Factory.into();
    let cookie = unsafe { CoRegisterClassObject(&CLSID, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE) }.inspect_err(|e| log(&format!("register: {e}")))?;
    // widgets that were there before (this program was restarted)
    match WidgetManager::GetDefault().and_then(|m| m.GetWidgetInfos()) {
        Ok(infos) => for i in infos.iter().flatten() { if let Ok(id) = i.WidgetContext().and_then(|c| c.Id()) { add(id); } },
        Err(e) => log(&format!("widget list: {e}")),
    }
    show_all();
    run();
    unsafe { let _ = CoRevokeClassObject(cookie); }
    log("end");
    Ok(())
}

/// Sleep until the taskbar writes something new or ends. Returns when no widget is left.
fn run() {
    let folder = HSTRING::from(dir().as_os_str());
    let change = match unsafe { FindFirstChangeNotificationW(&folder, false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE) } {
        Ok(h) => h,
        Err(e) => return log(&format!("folder watch: {e}")),
    };
    let (mut shown, mut taskbar) = (current(), Taskbar::open(pid_of(read_now().as_ref())));
    let mut empty_since = Instant::now();
    loop {
        let mut wait = vec![change];
        wait.extend(taskbar.as_ref().map(|t| t.0));
        let none = WIDGETS.lock().unwrap().is_empty();
        if !none { empty_since = Instant::now(); }
        // looks once a minute whether a widget is left; that costs nothing worth mentioning
        let r = unsafe { WaitForMultipleObjects(&wait, false, 60_000) };
        if WIDGETS.lock().unwrap().is_empty() && empty_since.elapsed() > Duration::from_secs(50) { return; }
        if r.0 > 1 { continue; }
        if r == WAIT_OBJECT_0 { unsafe { let _ = FindNextChangeNotification(change); } }
        // reading fails for a moment while the file is being replaced: the rename wakes us again
        let now = read_now();
        taskbar = Taskbar::open(pid_of(now.as_ref()));
        let look = look_of(now.as_ref(), taskbar.is_some());
        // our own log lies in the same folder: only a real change goes to Windows
        if look != shown { shown = look; show_all(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_hands_out_the_provider() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let f: IClassFactory = Factory.into();
        let p: IWidgetProvider = unsafe { f.CreateInstance(None) }.unwrap();
        assert!(p.Deactivate(&HSTRING::from("x")).is_ok());
        let _ = p.cast::<IUnknown>().unwrap();
    }
}
