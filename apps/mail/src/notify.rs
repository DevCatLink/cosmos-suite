//! New-mail notifications: Windows toasts (WinRT ToastNotificationManager with our AppUserModelID,
//! clicks come back through the `galaxymail:` protocol), the tray icon with an unread tooltip and
//! menu, and the unread badge on the taskbar button. Also the window subclass that receives tray
//! clicks and command lines forwarded by a second instance (WM_COPYDATA).

use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

pub const WM_TRAY: u32 = WM_APP + 7;
const TRAY_ID: u32 = 1;

/// Things the subclass proc received; drained by the UI thread.
/// The tray menu is our own One UI menu inside the window (no Win32 popup menus in the suite).
pub enum Incoming { Args(Vec<String>), Show, TrayMenu }

pub static INCOMING: Mutex<Vec<Incoming>> = Mutex::new(Vec::new());
/// Wakes the event loop after something was queued in INCOMING.
pub static WAKE: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static BUTTON_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn push(i: Incoming) {
    INCOMING.lock().unwrap().push(i);
    if let Some(w) = WAKE.lock().unwrap().as_ref() { w(); }
}

/// Subclass the winit window to receive tray callbacks and forwarded command lines.
pub fn install(hwnd: HWND) {
    unsafe {
        TASKBAR_CREATED.store(RegisterWindowMessageW(windows::core::w!("TaskbarCreated")), std::sync::atomic::Ordering::Relaxed);
        BUTTON_CREATED.store(RegisterWindowMessageW(windows::core::w!("TaskbarButtonCreated")), std::sync::atomic::Ordering::Relaxed);
        let _ = SetWindowSubclass(hwnd, Some(subclass), 1, 0);
    }
}

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        match msg {
            WM_COPYDATA => {
                let cds = &*(lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
                if cds.dwData == 0x4D41494C && !cds.lpData.is_null() {
                    let units = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                    let s = String::from_utf16_lossy(units);
                    push(Incoming::Args(s.split('\0').filter(|x| !x.is_empty()).map(String::from).collect()));
                    return LRESULT(1);
                }
            }
            WM_TRAY => {
                match (lp.0 & 0xFFFF) as u32 {
                    WM_LBUTTONUP | NIN_SELECT | 0x401 /* NIN_KEYSELECT */ => push(Incoming::Show),
                    WM_RBUTTONUP | WM_CONTEXTMENU => push(Incoming::TrayMenu),
                    _ => {}
                }
                return LRESULT(0);
            }
            m if m != 0 && m == TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed) => {
                // Explorer restarted: the tray icon is gone, add it again
                TRAY.lock().unwrap().added = false;
                if let Some(w) = WAKE.lock().unwrap().as_ref() { w(); }
            }
            m if m != 0 && m == BUTTON_CREATED.load(std::sync::atomic::Ordering::Relaxed) => {
                // a new taskbar button (window shown again, Explorer restarted) has no badge yet
                BADGE.lock().unwrap().0 = None;
                if let Some(w) = WAKE.lock().unwrap().as_ref() { w(); }
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

// ---------------------------------------------------------------- tray icon

struct Tray { added: bool, tip: String }
static TRAY: Mutex<Tray> = Mutex::new(Tray { added: false, tip: String::new() });

/// Loaded once: every LoadImageW makes a new icon that nobody would free.
fn app_icon() -> HICON {
    static ICON: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    HICON(*ICON.get_or_init(|| unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(Some(inst.into()), PCWSTR(1 as _), IMAGE_ICON, 32, 32, LR_DEFAULTCOLOR).map(|h| h.0 as isize).unwrap_or(0)
    }) as _)
}

fn fill_tip(nid: &mut NOTIFYICONDATAW, tip: &str) {
    for (i, u) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() { nid.szTip[i] = u; }
}

/// Show/update the tray icon (or remove it when `show` is false).
pub fn tray(hwnd: HWND, show: bool, tip: &str) {
    let mut t = TRAY.lock().unwrap();
    let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, ..Default::default() };
    unsafe {
        if !show {
            if t.added { let _ = Shell_NotifyIconW(NIM_DELETE, &nid); t.added = false; }
            return;
        }
        if t.added && t.tip == tip { return; }
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = app_icon();
        fill_tip(&mut nid, tip);
        if t.added {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        } else {
            // fails while Explorer is still starting; TaskbarCreated brings us back here
            if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() { return; }
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
            t.added = true;
        }
        t.tip = tip.to_string();
    }
}

pub fn tray_needs_readd() -> bool { !TRAY.lock().unwrap().added }

// ---------------------------------------------------------------- taskbar badge

/// (number shown, its icon handle)
static BADGE: Mutex<(Option<u32>, isize)> = Mutex::new((None, 0));

/// Unread count as an overlay on the taskbar button (blue dot with the number, "99+" max).
pub fn badge(hwnd: HWND, unread: u32) {
    // (not held during SetOverlayIcon: that sends messages, and the window procedure locks it too)
    if BADGE.lock().unwrap().0 == Some(unread) { return; }
    unsafe {
        let Ok(tb): windows::core::Result<ITaskbarList3> = windows::Win32::System::Com::CoCreateInstance(&TaskbarList, None, windows::Win32::System::Com::CLSCTX_INPROC_SERVER) else { return };
        if tb.HrInit().is_err() { return; }
        let icon = if unread > 0 { badge_icon(unread) } else { HICON::default() };
        let desc = HSTRING::from(if unread > 0 { format!("{unread} unread") } else { String::new() });
        let _ = tb.SetOverlayIcon(hwnd, icon, &desc);
        let old = std::mem::replace(&mut *BADGE.lock().unwrap(), (Some(unread), icon.0 as isize)).1;
        if old != 0 { let _ = DestroyIcon(HICON(old as _)); }
    }
}

/// 32×32 icon: One UI blue circle with white digits from a tiny built-in bitmap font.
fn badge_icon(n: u32) -> HICON {
    const S: usize = BADGE_SIZE;
    let px = badge_pixels(n);
    unsafe {
        use windows::Win32::Graphics::Gdi::*;
        let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
        let color = CreateBitmap(S as i32, S as i32, 1, 32, Some(bytes.as_ptr() as _));
        let mask = CreateBitmap(S as i32, S as i32, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

const BADGE_SIZE: usize = 32;

fn badge_pixels(n: u32) -> Vec<u32> {
    const FONT: [[u8; 7]; 11] = [
        [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E], [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00], // '+'
    ];
    let text: Vec<usize> = if n > 99 { vec![9, 9, 10] } else { n.to_string().bytes().map(|b| (b - b'0') as usize).collect() };
    const S: usize = BADGE_SIZE;
    let mut px = vec![0u32; S * S]; // BGRA premultiplied
    let c = (S as f32 - 1.0) / 2.0;
    for y in 0..S {
        for x in 0..S {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let a = (16.0 - d).clamp(0.0, 1.0);
            if a > 0.0 {
                let al = (a * 255.0) as u32;
                let (r, g, b) = ((0x3E as f32 * a) as u32, (0x91 as f32 * a) as u32, (0xFF as f32 * a) as u32);
                px[y * S + x] = al << 24 | r << 16 | g << 8 | b;
            }
        }
    }
    // three characters only fit with one pixel between them
    let (scale, step) = if text.len() >= 3 { (2, 10) } else { (3, 18) };
    let w = (text.len() - 1) * step + 5 * scale;
    let (ox, oy) = ((S - w) / 2, (S - 7 * scale) / 2);
    for (i, &g) in text.iter().enumerate() {
        for (row, bits) in FONT[g].iter().enumerate() {
            for col in 0..5 {
                if bits >> (4 - col) & 1 == 1 {
                    for dy in 0..scale { for dx in 0..scale {
                        let (x, y) = (ox + i * step + col * scale + dx, oy + row * scale + dy);
                        if x < S && y < S { px[y * S + x] = 0xFFFF_FFFF; }
                    } }
                }
            }
        }
    }
    px
}

// ---------------------------------------------------------------- toasts

fn xml_escape(s: &str) -> String {
    // control characters aren't allowed in XML: one in a subject and there would be no notification
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !matches!(c, '\u{fffe}' | '\u{ffff}')).collect();
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Show a toast. `launch` is a galaxymail: URL opened when it's clicked. Falls back to a tray
/// balloon if WinRT toasts aren't available.
pub fn toast(hwnd: HWND, title: &str, lines: &[String], launch: &str, sound: bool) {
    let body: String = lines.iter().take(2).map(|l| format!("<text>{}</text>", xml_escape(l))).collect();
    let audio = if sound { "<audio src=\"ms-winsoundevent:Notification.Mail\"/>" } else { "<audio silent=\"true\"/>" };
    let xml = format!("<toast launch=\"{}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text>{}</text>{body}</binding></visual>\
        <actions><action content=\"Open\" activationType=\"protocol\" arguments=\"{}\"/></actions>{audio}</toast>",
        xml_escape(launch), xml_escape(title), xml_escape(launch));
    let r = (|| -> windows::core::Result<()> {
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let t = ToastNotification::CreateToastNotification(&doc)?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(crate::sys::AUMID))?.Show(&t)
    })();
    if r.is_err() {
        let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, uFlags: NIF_INFO, ..Default::default() };
        for (i, u) in title.encode_utf16().take(63).enumerate() { nid.szInfoTitle[i] = u; }
        for (i, u) in lines.join("\n").encode_utf16().take(255).enumerate() { nid.szInfo[i] = u; }
        nid.dwInfoFlags = NIIF_USER;
        unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &nid); }
    }
}

/// Send our command line to the running instance (single instance). true = delivered.
pub fn forward_to_running(args: &[String]) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(&HSTRING::from(crate::sys::AUMID), PCWSTR::null()) else { return false };
        if h.0.is_null() { return false; }
        let joined: Vec<u16> = args.join("\0").encode_utf16().chain(Some(0)).collect();
        let cds = windows::Win32::System::DataExchange::COPYDATASTRUCT { dwData: 0x4D41494C, cbData: (joined.len() * 2) as u32, lpData: joined.as_ptr() as _ };
        // let the running instance take the foreground
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        // with a time limit: a running instance that hangs must not make this one hang, too
        let mut answer = 0usize;
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut answer)).0 != 0 && answer == 1
    }
}
