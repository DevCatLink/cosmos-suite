//! Everything Windows shows for us outside the window: toasts (WinRT ToastNotificationManager with our
//! AppUserModelID, so Cosmos Taskbar's notification center and banners pick them up), the tray icon, the
//! unread badge on the taskbar button, and the per-user registration that makes toasts work for an
//! unpackaged app (AUMID with name + icon, the `galaxymessenger:` protocol that toast clicks open, and a
//! Start-menu shortcut carrying the AUMID).
//!
//! Message toasts get exactly what WhatsApp Web asked the browser to show (title + body); the text goes
//! into the toast and is dropped. Nothing is logged or stored.
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

use crate::config::reg_set;
use crate::theme::PAL;
use crate::util::{APP_NAME, AUMID, data_dir, exe_path};

pub const WM_TRAY: u32 = WM_APP + 7;
const TRAY_ID: u32 = 1;
pub const PROTOCOL: &str = "galaxymessenger";
/// Shows one harmless notification, to check Windows / Cosmos Taskbar without waiting for a message.
pub const TEST_FLAG: &str = "--test-notification";
/// The same for an incoming call. Nobody is called.
pub const TEST_CALL_FLAG: &str = "--test-call";
/// NIN_SELECT | NINF_KEY (not in the bindings): the icon was picked with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

// ---------------------------------------------------------------- registration

/// Cheap and idempotent, run at every start: the AUMID (name + icon for toasts and the notification
/// center), the `galaxymessenger:` protocol for toast clicks, and the Start-menu shortcut.
pub fn register() {
    let exe = format!("\"{}\"", exe_path().display());
    let base = format!("Software\\Classes\\{PROTOCOL}");
    reg_set(&base, None, "URL:Cosmos Messenger");
    reg_set(&base, Some("URL Protocol"), "");
    reg_set(&format!("{base}\\DefaultIcon"), None, &format!("{exe},0"));
    reg_set(&format!("{base}\\shell\\open\\command"), None, &format!("{exe} \"%1\""));
    let aumid = format!("Software\\Classes\\AppUserModelId\\{AUMID}");
    reg_set(&aumid, Some("DisplayName"), APP_NAME);
    let icon = data_dir().join("icon.png");
    // rewritten when a new icon ships with an update, not only on the first run
    const ICON_PNG: &[u8] = include_bytes!("../assets/messenger.png");
    if std::fs::metadata(&icon).map(|m| m.len() != ICON_PNG.len() as u64).unwrap_or(true) {
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::write(&icon, ICON_PNG);
    }
    reg_set(&aumid, Some("IconUri"), &icon.display().to_string());
    reg_set(&aumid, Some("IconBackgroundColor"), "FF000000");
    std::thread::spawn(ensure_start_menu_shortcut);
}

/// `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Galaxy Suite\Galaxy Messenger.lnk` with our AUMID
/// (SUITE.md: apps may write their own entry under that exact name). Makes toasts reliable on every
/// Windows build and puts the app in Start. Written once; repaired when it points elsewhere. Our shortcut
/// from the folder's old name ("Cosmos Studio") is removed once the new one is there, so toasts always
/// find one that carries the AUMID.
fn ensure_start_menu_shortcut() {
    use win::Win32::Foundation::PROPERTYKEY;
    use win::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use win::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile, STGM_READ};
    use win::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use win::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use win::core::{HSTRING, Interface};
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let programs = std::path::PathBuf::from(appdata).join("Microsoft\\Windows\\Start Menu\\Programs");
    let dir = programs.join("Cosmos Suite");
    let lnk = dir.join(format!("{APP_NAME}.lnk"));
    let old_name = APP_NAME.replace("Cosmos", "Galaxy"); // COSMOS-KEEP: the name before the suite was called Cosmos
    let old = ["Galaxy Suite", "Galaxy Studio"].map(|f| programs.join(f).join(format!("{old_name}.lnk"))); // COSMOS-KEEP
    let exe = exe_path();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(link): win::core::Result<IShellLinkW> = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return };
        let Ok(pf) = link.cast::<IPersistFile>() else { return };
        if lnk.exists() && pf.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).is_ok() {
            let mut buf = [0u16; 1024];
            if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_ok() {
                let target = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
                if target.eq_ignore_ascii_case(&exe.display().to_string()) {
                    for o in &old { let _ = std::fs::remove_file(o); }
                    return; // ours and current
                }
            }
        }
        let _ = std::fs::create_dir_all(&dir);
        let _ = link.SetPath(&HSTRING::from(exe.as_os_str()));
        if let Some(d) = exe.parent() { let _ = link.SetWorkingDirectory(&HSTRING::from(d.as_os_str())); }
        let _ = link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0);
        let _ = link.SetDescription(&HSTRING::from("Cosmos Messenger (Cosmos Suite): WhatsApp Web in its own window"));
        if let Ok(store) = link.cast::<IPropertyStore>() {
            // PKEY_AppUserModel_ID
            let key = PROPERTYKEY { fmtid: win::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };
            let _ = store.SetValue(&key, &PROPVARIANT::from(AUMID));
            let _ = store.Commit();
        }
        if pf.Save(&HSTRING::from(lnk.as_os_str()), true).is_ok() { for o in &old { let _ = std::fs::remove_file(o); } }
    }
}

// ---------------------------------------------------------------- toasts

/// Also drops characters XML doesn't allow (control characters in a message): one of them would make
/// Windows refuse the whole notification.
fn xml_escape(s: &str) -> String {
    let s: String = s.chars().filter(|&c| matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))).collect();
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Windows refuses a notification over 5 KB, and shows only a few lines anyway.
fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max { return s.to_owned(); }
    s.chars().take(max - 1).chain(['…']).collect()
}

/// Toast clicks come back as `galaxymessenger:<verb>?s=<session>&id=<n>` (a second launch that forwards
/// to the running instance). The session makes toasts from an earlier run harmless.
pub fn action_url(verb: &str, session: &str, id: u64) -> String { format!("{PROTOCOL}:{verb}?s={session}&id={id}") }

/// Parses an action URL of this session: (verb, id).
pub fn parse_action(url: &str, session: &str) -> Option<(String, u64)> {
    let rest = url.strip_prefix(PROTOCOL)?.strip_prefix(':')?;
    let (verb, query) = rest.split_once('?')?;
    let mut s = None;
    let mut id = None;
    for kv in query.split('&') {
        match kv.split_once('=') {
            Some(("s", v)) => s = Some(v),
            Some(("id", v)) => id = v.trim_end_matches('/').parse::<u64>().ok(),
            _ => {}
        }
    }
    if s? != session { return None; }
    Some((verb.trim_end_matches('/').to_string(), id?))
}

fn show(xml: &str, tag: &str, group: &str) -> bool {
    use win::Data::Xml::Dom::XmlDocument;
    use win::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use win::core::HSTRING;
    (|| -> win::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let t = ToastNotification::CreateToastNotification(&doc)?;
        t.SetTag(&HSTRING::from(tag))?;
        t.SetGroup(&HSTRING::from(group))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&t)
    })().is_ok()
}

/// A message notification from WhatsApp Web. Clicking it opens the window and tells the page, which
/// then opens that chat (its own notification click handler).
pub fn show_message(session: &str, id: u64, title: &str, body: &str, silent: bool) -> bool {
    let launch = xml_escape(&action_url("notif", session, id));
    let audio = if silent { "<audio silent=\"true\"/>" } else { "<audio src=\"ms-winsoundevent:Notification.IM\"/>" };
    let title = if title.trim().is_empty() { "WhatsApp" } else { title };
    let body = if body.is_empty() { String::new() } else { format!("<text>{}</text>", xml_escape(&shorten(body, 400))) };
    let xml = format!("<toast launch=\"{launch}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text>{}</text>{body}</binding></visual>{audio}</toast>",
        xml_escape(&shorten(title, 100)));
    show(&xml, &format!("m{id}"), "wa")
}

/// Is this WhatsApp Web's notification for an incoming call? Told from the shape of its tag alone, never
/// from the text: a call's tag is the bare call id (hexadecimal digits), while messages and reactions carry
/// chat or message ids (with an "@") and everything else a prefix ("missed_…", "call-link-joined:…").
pub fn is_call_tag(tag: &str) -> bool {
    tag.len() >= 16 && tag.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The call text without the bell and phone emoji in front of it.
fn call_text(body: &str) -> &str { body.trim_start_matches(|c: char| !c.is_alphanumeric()).trim_end() }

fn call_xml(session: &str, id: u64, title: &str, body: &str) -> String {
    let open = xml_escape(&action_url("call", session, id));
    let silence = xml_escape(&action_url("silence", session, id));
    let title = if title.trim().is_empty() { "WhatsApp" } else { title };
    let body = match call_text(body) { "" => "Incoming call", b => b };
    format!("<toast launch=\"{open}\" activationType=\"protocol\" duration=\"long\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>\
        <actions><action content=\"Open\" activationType=\"protocol\" arguments=\"{open}\"/><action content=\"Silence\" activationType=\"protocol\" arguments=\"{silence}\"/></actions><audio silent=\"true\"/></toast>",
        xml_escape(&shorten(title, 100)), xml_escape(&shorten(body, 400)))
}

/// An incoming call. Cosmos Taskbar knows it by its `galaxymessenger:call` link and draws its call card;
/// without it Windows shows this toast for longer than a message. Open brings up WhatsApp Web, where the
/// call is answered or declined; Silence only stops the ringing. Silent, because the page itself rings.
/// `remove_message` takes it away when the call ends.
pub fn show_call(session: &str, id: u64, title: &str, body: &str) -> bool {
    show(&call_xml(session, id, title, body), &format!("m{id}"), "wa")
}

/// "Saved <file>" with Open (not for programs), Show in folder (Cosmos Files) and Share (Cosmos Share, when
/// it is installed).
pub fn show_download(session: &str, id: u64, file: &str, can_open: bool, can_share: bool) -> bool {
    let reveal = xml_escape(&action_url("show", session, id));
    let open = if can_open {
        format!("<action content=\"Open\" activationType=\"protocol\" arguments=\"{}\"/>", xml_escape(&action_url("open", session, id)))
    } else { String::new() };
    let share = if can_share {
        format!("<action content=\"Share\" activationType=\"protocol\" arguments=\"{}\"/>", xml_escape(&action_url("share", session, id)))
    } else { String::new() };
    let xml = format!("<toast launch=\"{reveal}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text>Saved {}</text><text>In Downloads</text></binding></visual>\
        <actions>{open}<action content=\"Show in folder\" activationType=\"protocol\" arguments=\"{reveal}\"/>{share}</actions><audio silent=\"true\"/></toast>",
        xml_escape(file));
    show(&xml, &format!("d{id}"), "dl")
}

/// A plain information toast from the app itself (e.g. "still running in the tray"). Clicking it opens
/// the window.
pub fn show_info(session: &str, title: &str, body: &str) -> bool {
    let launch = xml_escape(&action_url("open-window", session, 0));
    let xml = format!("<toast launch=\"{launch}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual><audio silent=\"true\"/></toast>",
        xml_escape(title), xml_escape(body));
    show(&xml, "info", "app")
}

/// "New message" from the unread count alone (see unread.rs). One toast that is replaced, not a pile.
/// Silent: WhatsApp Web plays its own message sound in the page.
pub fn show_unread(session: &str, unread: u32) -> bool {
    let launch = xml_escape(&action_url("open-window", session, 0));
    let body = if unread == 1 { "1 unread chat".to_string() } else { format!("{unread} unread chats") };
    let xml = format!("<toast launch=\"{launch}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text>New WhatsApp message</text><text>{body}</text></binding></visual><audio silent=\"true\"/></toast>");
    show(&xml, "unread", "wa")
}

pub fn remove_unread() {
    use win::UI::Notifications::ToastNotificationManager;
    use win::core::HSTRING;
    if let Ok(h) = ToastNotificationManager::History() {
        let _ = h.RemoveGroupedTagWithId(&HSTRING::from("unread"), &HSTRING::from("wa"), &HSTRING::from(AUMID));
    }
}

/// The page closed this notification (chat read): remove it from the notification center too.
pub fn remove_message(id: u64) {
    use win::UI::Notifications::ToastNotificationManager;
    use win::core::HSTRING;
    if let Ok(h) = ToastNotificationManager::History() {
        let _ = h.RemoveGroupedTagWithId(&HSTRING::from(format!("m{id}")), &HSTRING::from("wa"), &HSTRING::from(AUMID));
    }
}

/// Log out: no message previews may stay in the notification center.
pub fn clear_all() {
    use win::UI::Notifications::ToastNotificationManager;
    use win::core::HSTRING;
    if let Ok(h) = ToastNotificationManager::History() { let _ = h.ClearWithId(&HSTRING::from(AUMID)); }
}

// ---------------------------------------------------------------- tray icon

pub struct Tray {
    added: bool,
    icon: HICON,
    unread: u32,
}

impl Tray {
    pub const fn new() -> Tray { Tray { added: false, icon: HICON(std::ptr::null_mut()), unread: u32::MAX } }

    /// Explorer restarted ("TaskbarCreated"): the icon is gone and must be added again.
    pub fn forget(&mut self) { self.added = false; }
    pub fn added(&self) -> bool { self.added }

    /// Show/update the tray icon (or remove it when `show` is false). The icon carries a green dot while
    /// there are unread chats; the tooltip says how many.
    pub fn update(&mut self, hwnd: HWND, show: bool, unread: u32) {
        let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, ..Default::default() };
        unsafe {
            if !show {
                if self.added { let _ = Shell_NotifyIconW(NIM_DELETE, &nid); self.added = false; }
                return;
            }
            if self.added && self.unread == unread { return; }
            let icon = tray_icon(hwnd, unread > 0);
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
            nid.uCallbackMessage = WM_TRAY;
            nid.hIcon = icon;
            let tip = match unread { 0 => APP_NAME.to_string(), 1 => format!("{APP_NAME} · 1 unread chat"), n => format!("{APP_NAME} · {n} unread chats") };
            for (i, u) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() { nid.szTip[i] = u; }
            if self.added {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            } else {
                self.added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
                nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
            }
            if !self.icon.is_invalid() { let _ = DestroyIcon(self.icon); }
            self.icon = icon;
            self.unread = unread;
        }
    }

    /// Fallback when Windows toasts fail: a balloon from the tray icon (only while it exists).
    pub fn balloon(&self, hwnd: HWND, title: &str, body: &str) -> bool {
        if !self.added { return false; }
        let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, uFlags: NIF_INFO, ..Default::default() };
        for (i, u) in title.encode_utf16().take(nid.szInfoTitle.len() - 1).enumerate() { nid.szInfoTitle[i] = u; }
        for (i, u) in body.encode_utf16().take(nid.szInfo.len() - 1).enumerate() { nid.szInfo[i] = u; }
        nid.dwInfoFlags = NIIF_USER;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() }
    }
}

/// What a tray callback means (NOTIFYICON_VERSION_4: the event is in LOWORD(lParam), the anchor point
/// in wParam). Some(true) = open the window, Some(false) = show the menu at (x, y).
pub fn tray_event(wp: WPARAM, lp: LPARAM) -> Option<(bool, i32, i32)> {
    let (x, y) = ((wp.0 & 0xFFFF) as i16 as i32, ((wp.0 >> 16) & 0xFFFF) as i16 as i32);
    match (lp.0 & 0xFFFF) as u32 {
        NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP => Some((true, x, y)),
        WM_CONTEXTMENU | WM_RBUTTONUP => Some((false, x, y)),
        _ => None,
    }
}

/// The tray-sized app icon for the window's monitor (LoadIconMetric would need Common Controls 6).
fn app_icon_small(hwnd: HWND) -> HICON {
    unsafe {
        let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96);
        let size = windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXSMICON, dpi).max(16);
        let inst = GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(Some(inst.into()), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0)).unwrap_or_default()
    }
}

/// Straight-alpha BGRA pixels → an icon (the mask is unused with 32-bit colour but must exist).
fn icon_from_pixels(px: &[u32], w: i32, h: i32) -> HICON {
    unsafe {
        let color = CreateBitmap(w, h, 1, 32, Some(px.as_ptr() as _));
        let mask_bits = vec![0u8; (((w + 15) / 16) * 2 * h) as usize];
        let mask = CreateBitmap(w, h, 1, 1, Some(mask_bits.as_ptr() as _));
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

fn argb(c: u32, a: f32) -> u32 { ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24 | (c & 0xFF_FFFF) }

/// Alpha-blends a filled circle into straight-alpha BGRA pixels.
fn circle(px: &mut [u32], w: i32, cx: f32, cy: f32, r: f32, c: u32) {
    let h = px.len() as i32 / w;
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let a = (r - d + 0.5).clamp(0.0, 1.0);
            if a <= 0.0 { continue; }
            let i = (y * w + x) as usize;
            let dst = px[i];
            let da = (dst >> 24) as f32 / 255.0;
            let oa = a + da * (1.0 - a);
            let mix = |sh: u32| -> u32 {
                let s = ((c >> sh) & 255) as f32;
                let d = ((dst >> sh) & 255) as f32;
                (((s * a + d * da * (1.0 - a)) / oa.max(1e-6)).round() as u32).min(255) << sh
            };
            px[i] = ((oa * 255.0).round() as u32) << 24 | mix(16) | mix(8) | mix(0);
        }
    }
}

/// The small app icon; with a green dot (and a black ring) in the corner while chats are unread.
fn tray_icon(hwnd: HWND, dot: bool) -> HICON {
    let base = app_icon_small(hwnd);
    if !dot || base.is_invalid() { return base; }
    unsafe {
        let mut ii = ICONINFO::default();
        if GetIconInfo(base, &mut ii).is_err() { return base; }
        let mut bm = BITMAP::default();
        GetObjectW(ii.hbmColor.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        let mut px = vec![0u32; (w * h).max(0) as usize];
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let dc = GetDC(None);
        let lines = GetDIBits(dc, ii.hbmColor, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(ii.hbmColor.into());
        let _ = DeleteObject(ii.hbmMask.into());
        if lines == 0 || w <= 0 { return base; }
        let s = w as f32;
        circle(&mut px, w, s * 0.76, s * 0.76, s * 0.26, argb(0x000000, 1.0));
        circle(&mut px, w, s * 0.76, s * 0.76, s * 0.19, argb(PAL.accent, 1.0));
        let _ = DestroyIcon(base);
        icon_from_pixels(&px, w, h)
    }
}

// ---------------------------------------------------------------- taskbar badge

/// The unread count as an overlay on the taskbar button (green dot with black digits, "99+" max).
/// Re-applied when Explorer re-creates the button ("TaskbarButtonCreated").
pub struct Badge { shown: Option<u32>, icon: HICON }

impl Badge {
    pub const fn new() -> Badge { Badge { shown: None, icon: HICON(std::ptr::null_mut()) } }
    pub fn forget(&mut self) { self.shown = None; }

    pub fn set(&mut self, hwnd: HWND, unread: u32) {
        if self.shown == Some(unread) { return; }
        unsafe {
            use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
            let Ok(tb): windows::core::Result<ITaskbarList3> = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) else { return };
            if tb.HrInit().is_err() { return; }
            let icon = if unread > 0 { badge_icon(unread) } else { HICON::default() };
            let desc = windows::core::HSTRING::from(match unread { 0 => String::new(), 1 => "1 unread chat".into(), n => format!("{n} unread chats") });
            if tb.SetOverlayIcon(hwnd, icon, &desc).is_ok() { self.shown = Some(unread); }
            if !self.icon.is_invalid() { let _ = DestroyIcon(self.icon); }
            self.icon = icon;
        }
    }
}

/// 32×32: accent circle with black digits from a tiny built-in bitmap font (Cosmos Mail's badge).
fn badge_icon(n: u32) -> HICON {
    const FONT: [[u8; 7]; 11] = [
        [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E], [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00], // '+'
    ];
    let text: Vec<usize> = if n > 99 { vec![9, 9, 10] } else { n.to_string().bytes().map(|b| (b - b'0') as usize).collect() };
    const S: usize = 32;
    let mut px = vec![0u32; S * S];
    circle(&mut px, S as i32, 16.0, 16.0, 16.0, argb(PAL.accent, 1.0));
    let scale = if text.len() >= 3 { 2 } else { 3 };
    let w = text.len() * 6 * scale - scale;
    let (ox, oy) = ((S - w) / 2, (S - 7 * scale) / 2);
    for (i, &g) in text.iter().enumerate() {
        for (row, bits) in FONT[g].iter().enumerate() {
            for col in 0..5 {
                if bits >> (4 - col) & 1 == 1 {
                    for dy in 0..scale { for dx in 0..scale {
                        let (x, y) = (ox + i * 6 * scale + col * scale + dx, oy + row * scale + dy);
                        if x < S && y < S { px[y * S + x] = argb(0x000000, 1.0); }
                    } }
                }
            }
        }
    }
    icon_from_pixels(&px, S as i32, S as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toast_text() {
        assert_eq!(xml_escape("a\u{0}b\u{B}<&\n\"é😀"), "ab&lt;&amp;\n&quot;é😀");
        assert_eq!(shorten("äöü", 3), "äöü");
        assert_eq!(shorten("äöüß", 3), "äö…");
    }
    #[test]
    fn calls_by_tag() {
        assert!(is_call_tag("3A5F0C9B7D21E4468890ABCDEF012345"));
        assert!(is_call_tag("00a1b2c3d4e5f60718293a4b5c6d7e8f"));
        for t in ["", "1234", "4915100000000@c.us", "false_4915100000000@c.us_3EB0C0FFEE", "120363000000000000@g.us",
            "missed_3A5F0C9B7D21E4468890ABCDEF012345", "screened_3A5F0C9B7D21E446", "call-link-joined:3A5F0C9B7D21E446"] {
            assert!(!is_call_tag(t), "{t}");
        }
    }
    #[test]
    fn call_toast() {
        assert_eq!(call_text(" \u{1F514}\u{1F4DE} Eingehender Anruf"), "Eingehender Anruf");
        assert_eq!(call_text("\u{1F514}\u{1F4F9} "), "");
        let x = call_xml("ab12", 7, "Tom & Ada", "");
        assert!(x.starts_with("<toast launch=\"galaxymessenger:call?s=ab12&amp;id=7\" activationType=\"protocol\""));
        assert!(x.contains("<text>Tom &amp; Ada</text><text>Incoming call</text>"));
        assert!(x.contains("arguments=\"galaxymessenger:silence?s=ab12&amp;id=7\""));
    }
    #[test]
    fn actions() {
        let u = action_url("notif", "ab12", 7);
        assert_eq!(parse_action(&u, "ab12"), Some(("notif".into(), 7)));
        assert_eq!(parse_action(&u, "other"), None);
        assert_eq!(parse_action("galaxymessenger:open?s=ab12", "ab12"), None);
        assert_eq!(parse_action("https://x?s=ab12&id=1", "ab12"), None);
    }
}
