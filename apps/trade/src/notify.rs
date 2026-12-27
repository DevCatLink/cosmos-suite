//! Windows notifications, and a second start that hands its command line to the window that is already open (WM_COPYDATA).

use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

/// "GTRD"
const COPYDATA_ID: usize = 0x4754_5244;

/// Command lines that came in; taken by the UI thread.
pub static INCOMING: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());
/// Wakes the event loop after something was queued in INCOMING.
pub static WAKE: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);
/// Wake the event loop from any thread or callback.
pub fn wake() { if let Some(w) = WAKE.lock().unwrap().as_ref() { w(); } }

/// Command line of a click on a notification, with the symbol after it.
pub const OPEN: &str = "--open";

fn escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

/// A notification from Windows. A click on it opens `sym`, as long as the app still runs.
pub fn show(title: &str, body: &str, sym: Option<&str>) {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    // Windows forgets the click when the notification is gone here
    static KEPT: Mutex<Vec<ToastNotification>> = Mutex::new(Vec::new());
    let xml = format!("<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>", escape(title), escape(body));
    let r = (|| -> windows::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let t = ToastNotification::CreateToastNotification(&doc)?;
        let call: Vec<String> = std::iter::once(OPEN).chain(sym).map(String::from).collect();
        t.Activated(&TypedEventHandler::new(move |_, _| { push(call.clone()); Ok(()) }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(crate::sys::AUMID))?.Show(&t)?;
        let mut k = KEPT.lock().unwrap();
        if k.len() >= 20 { k.remove(0); }
        k.push(t);
        Ok(())
    })();
    if let Err(e) = r { crate::log::write(&format!("notification: {e}")); }
}

fn push(i: Vec<String>) {
    INCOMING.lock().unwrap().push(i);
    wake();
}

/// Subclass the winit window to receive forwarded command lines.
pub fn install(hwnd: HWND) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(subclass), 1, 0);
    }
}

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        if msg == WM_COPYDATA {
                let cds = &*(lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
                if cds.dwData == COPYDATA_ID && !cds.lpData.is_null() {
                    let units = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                    let s = String::from_utf16_lossy(units);
                    push(s.split('\0').filter(|x| !x.is_empty()).map(String::from).collect());
                    return LRESULT(1);
                }
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// Send our command line to the running instance (single instance). true = delivered.
pub fn forward_to_running(args: &[String]) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(&HSTRING::from(crate::sys::AUMID), PCWSTR::null()) else { return false };
        if h.0.is_null() { return false; }
        let joined: Vec<u16> = args.join("\0").encode_utf16().chain(Some(0)).collect();
        let cds = windows::Win32::System::DataExchange::COPYDATASTRUCT { dwData: COPYDATA_ID, cbData: (joined.len() * 2) as u32, lpData: joined.as_ptr() as _ };
        // let the running instance take the foreground
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        // a running instance that hangs must not hang this one too
        let mut answer = 0usize;
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut answer));
        answer == 1
    }
}
