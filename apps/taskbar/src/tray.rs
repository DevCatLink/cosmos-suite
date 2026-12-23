//! The notification-area icons: all of them in Cosmos Shell, a copy of Explorer's otherwise
//! (trayhost.rs). Apps call Shell_NotifyIcon, which
//! sends WM_COPYDATA (dwData 1) to the window of class `Shell_TrayWnd`; we keep their icons and
//! forward clicks back with the callback message they asked for (NOTIFYICON_VERSION 4 or older).
//! Technique as in ManagedShell / Cairo Desktop (Apache-2.0), re-implemented.

use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct TrayIcon {
    pub hwnd: isize,
    pub uid: u32,
    pub guid: Option<[u8; 16]>,
    pub cb_msg: u32,
    pub version: u32,
    pub tip: String,
    /// Our own copy of the app's icon (theirs may be destroyed any time).
    pub hicon: isize,
    /// The app's own handle of it.
    pub src: isize,
    pub hidden: bool,
    /// Bumped when the icon image changed (the texture cache key includes it).
    pub rev: u32,
    /// Not added by its app since we run, see trayfind.rs. Without `cb_msg` a click only opens `exe`.
    pub found: bool,
    pub exe: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click { Left, Right, Double }

#[derive(Default)]
pub struct Tray {
    pub icons: Vec<TrayIcon>,
    /// Balloons waiting to be shown: owner window, title, text.
    pub balloons: Vec<(isize, String, String)>,
}

const SIGNATURE: i32 = 0x34753423;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const NIF_STATE: u32 = 8;
const NIF_INFO: u32 = 0x10;
const NIF_GUID: u32 = 0x20;

fn u32_at(b: &[u8], o: usize) -> u32 { b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).unwrap_or(0) }
fn wstr_at(b: &[u8], o: usize, chars: usize) -> String {
    let s: Vec<u16> = (0..chars).map(|i| b.get(o + i * 2..o + i * 2 + 2).map(|x| u16::from_le_bytes([x[0], x[1]])).unwrap_or(0)).collect();
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

impl Tray {
    /// WM_COPYDATA to Shell_TrayWnd. Returns the LRESULT the caller expects (TRUE = handled).
    /// `copy`: Explorer has the real icons, so an icon we only hear of when it changes (its app
    /// didn't add it again for us) is taken in too.
    pub fn on_copydata(&mut self, cds: &COPYDATASTRUCT, copy: bool) -> (LRESULT, bool) {
        if cds.dwData != 1 || cds.lpData.is_null() || (cds.cbData as usize) < 8 + 24 {
            // AppBar messages (0) and icon-rect queries (3) from other apps: not served
            return (LRESULT(0), false);
        }
        let b = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
        if u32_at(b, 0) as i32 != SIGNATURE { return (LRESULT(0), false); }
        let msg = u32_at(b, 4);
        let n = &b[8..];
        // NOTIFYICONDATA with 32-bit handles (the layout Shell_NotifyIcon marshals)
        let cb = u32_at(n, 0) as usize;
        let hwnd = u32_at(n, 4) as isize;
        let uid = u32_at(n, 8);
        let flags = u32_at(n, 12);
        let guid = (flags & NIF_GUID != 0 && cb >= 952 && n.len() >= 952).then(|| n[936..952].try_into().unwrap());
        let find = |t: &TrayIcon| match (guid, t.guid) { (Some(g), Some(h)) => g == h, (Some(_), None) | (None, Some(_)) => false, _ => t.hwnd == hwnd && t.uid == uid };
        let mut pos = self.icons.iter().position(find);
        if let Some(i) = pos && msg == 0 && !unsafe { IsWindow(Some(HWND(self.icons[i].hwnd as _))) }.as_bool() {
            // its app ended without removing it and runs again
            self.drop_icon(i);
            pos = None;
        }
        match msg {
            0 | 1 => { // NIM_ADD / NIM_MODIFY
                if msg == 0 && pos.is_some_and(|i| !self.icons[i].found) && !copy { return (LRESULT(0), false); }
                if msg == 1 && pos.is_none() && !copy { return (LRESULT(0), false); }
                let i = match pos {
                    Some(i) => i,
                    None => { self.icons.push(TrayIcon { hwnd, uid, guid, cb_msg: 0, version: 0, tip: String::new(), hicon: 0, src: 0, hidden: false, rev: 0, found: false, exe: String::new() }); self.icons.len() - 1 }
                };
                let t = &mut self.icons[i];
                // (an icon with a GUID keeps it when its app starts again with a new window)
                if msg == 0 { (t.hwnd, t.uid, t.found) = (hwnd, uid, false); }
                if flags & NIF_MESSAGE != 0 { t.cb_msg = u32_at(n, 16); }
                if flags & NIF_ICON != 0 {
                    let h = u32_at(n, 20) as isize;
                    if t.hicon != 0 { unsafe { let _ = DestroyIcon(HICON(t.hicon as _)); } }
                    t.hicon = if h != 0 { unsafe { CopyIcon(HICON(h as _)) }.map(|c| c.0 as isize).unwrap_or(0) } else { 0 };
                    t.src = h;
                    t.rev = t.rev.wrapping_add(1);
                }
                if flags & NIF_TIP != 0 { t.tip = wstr_at(n, 24, if cb >= 280 { 128 } else { 64 }); }
                if flags & NIF_STATE != 0 && cb >= 288 {
                    let (state, mask) = (u32_at(n, 280), u32_at(n, 284));
                    if mask & 1 != 0 { t.hidden = state & 1 != 0; } // NIS_HIDDEN
                }
                // a balloon: with Explorer it becomes a Windows notification, here it is ours to show
                if flags & NIF_INFO != 0 && cb >= 932 && n.len() >= 932 {
                    let (text, title) = (wstr_at(n, 288, 256), wstr_at(n, 804, 64));
                    if !text.is_empty() { self.balloons.push((hwnd, title, text)); }
                }
                (LRESULT(1), true)
            }
            2 => { // NIM_DELETE
                if let Some(i) = pos { self.drop_icon(i); }
                (LRESULT(1), true)
            }
            4 => { // NIM_SETVERSION
                if let Some(i) = pos { self.icons[i].version = if cb >= 804 { u32_at(n, 800) } else { 0 }; }
                (LRESULT(1), pos.is_some())
            }
            _ => (LRESULT(1), false), // NIM_SETFOCUS
        }
    }

    fn drop_icon(&mut self, i: usize) {
        let t = self.icons.remove(i);
        if t.hicon != 0 { unsafe { let _ = DestroyIcon(HICON(t.hicon as _)); } }
    }

    /// Drop icons whose owner window is gone (an app that crashed without NIM_DELETE).
    pub fn prune(&mut self) {
        self.icons.retain(|t| {
            let alive = unsafe { IsWindow(Some(HWND(t.hwnd as _))).as_bool() };
            if !alive && t.hicon != 0 { unsafe { let _ = DestroyIcon(HICON(t.hicon as _)); } }
            alive
        });
    }

    /// The icons to show, as indices into `icons`.
    pub fn shown(&self) -> Vec<usize> { (0..self.icons.len()).filter(|&i| { let t = &self.icons[i]; !t.hidden && (t.hicon != 0 || t.cb_msg != 0 || t.found) }).collect() }

    /// Forward a click to the icon's owner, the way Explorer does.
    pub fn click(t: &TrayIcon, click: Click, pt: POINT) {
        if t.cb_msg == 0 { return; }
        let h = HWND(t.hwnd as _);
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
            // the app usually opens a menu or window: let it take the foreground
            let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
        }
        let post = |w: usize, l: isize| unsafe { let _ = PostMessageW(Some(h), t.cb_msg, WPARAM(w), LPARAM(l)); };
        if t.version >= 4 {
            let wp = ((pt.y as u16 as usize) << 16) | pt.x as u16 as usize;
            let lp = |m: u32| (((t.uid & 0xffff) as isize) << 16) | m as isize;
            let ms: &[u32] = match click {
                Click::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
                Click::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP, 0x400 /* NIN_SELECT */],
                Click::Double => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
            };
            for &m in ms { post(wp, lp(m)); }
        } else {
            let ms = match click {
                Click::Right => [WM_RBUTTONDOWN, WM_RBUTTONUP],
                Click::Left => [WM_LBUTTONDOWN, WM_LBUTTONUP],
                Click::Double => [WM_LBUTTONDBLCLK, WM_LBUTTONUP],
            };
            for m in ms { post(t.uid as usize, m as isize); }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) { for t in &self.icons { if t.hicon != 0 { unsafe { let _ = DestroyIcon(HICON(t.hicon as _)); } } } }
}
