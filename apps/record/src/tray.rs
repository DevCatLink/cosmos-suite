//! Notification-area icon: click = toolbar (or stop while recording), right-click = menu; red
//! while recording; balloons for hints and errors.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use crate::shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

pub struct Tray {
    hwnd: HWND,
    msg: u32,
    icon: HICON,
    rec_icon: HICON,
    big: HICON,
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

impl Tray {
    pub fn new(hwnd: HWND, msg: u32) -> Tray {
        // LoadImageW instead of LoadIconMetric: LoadIconMetric lives only in comctl32 v6, which an
        // exe without a Common-Controls manifest dependency doesn't get ("entry point not found").
        let load = |id: usize, big: bool| unsafe {
            let inst = GetModuleHandleW(None).unwrap_or_default();
            let (cx, cy) = if big { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON)) }
                           else { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
            LoadImageW(Some(inst.into()), PCWSTR(id as _), IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR)
                .map(|h| HICON(h.0)).unwrap_or_default()
        };
        let t = Tray { hwnd, msg, icon: load(1, false), rec_icon: load(2, false), big: load(1, true) };
        t.add("Cosmos Record");
        t
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }

    /// (Re-)add the icon; also called when Explorer restarts ("TaskbarCreated").
    pub fn add(&self, tip: &str) {
        let mut d = self.data();
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = self.msg;
        d.hIcon = self.icon;
        copy_wide(&mut d.szTip, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &d);
            d.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }

    /// Red icon while recording.
    pub fn set_recording(&self, on: bool, tip: &str) {
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.hIcon = if on { self.rec_icon } else { self.icon };
        copy_wide(&mut d.szTip, tip);
        unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &d); }
    }

    pub fn set_tip(&self, tip: &str) {
        let mut d = self.data();
        d.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy_wide(&mut d.szTip, tip);
        unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &d); }
    }

    /// A Windows notification from the tray icon (respects Do Not Disturb).
    pub fn balloon(&self, title: &str, text: &str) {
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        copy_wide(&mut d.szInfoTitle, title);
        copy_wide(&mut d.szInfo, text);
        d.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_RESPECT_QUIET_TIME;
        d.hBalloonIcon = self.big;
        unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &d); }
    }

    pub fn remove(&self) {
        let d = self.data();
        unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &d); }
    }
}

/// A popup menu at `pt`; returns the chosen id (0 = dismissed). `items`: (id, text, checked);
/// id 0 is a separator.
pub fn menu(hwnd: HWND, pt: POINT, items: &[(u32, String, bool)]) -> u32 {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        for (id, text, checked) in items {
            if *id == 0 {
                let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
            } else {
                let flags = if *checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                let _ = AppendMenuW(m, flags, *id as usize, &HSTRING::from(text.as_str()));
            }
        }
        // the menu closes properly when clicking elsewhere only if our window is foreground
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, None, hwnd, None);
        let _ = DestroyMenu(m);
        id.0 as u32
    }
}
