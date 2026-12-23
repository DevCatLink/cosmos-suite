//! Notification-area icon: click = select, right-click = menu; balloons for hints
//! ("paste into Lens", "shortcut taken").

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

use crate::sys::*;

pub struct Tray {
    /// false when hosted inside Cosmos Taskbar: no icon; balloons go to the host.
    enabled: bool,
    hwnd: HWND,
    msg: u32,
    icon: HICON,
    big: HICON,
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

impl Tray {
    pub fn new(hwnd: HWND, msg: u32, enabled: bool) -> Tray {
        // icon resource 1 at the sizes the shell draws (small for the tray, large for notifications)
        let load = |metric| unsafe {
            // hosted runs come and go: don't load (and leak) icons nobody sees
            if !enabled { return HICON::default(); }
            let inst = GetModuleHandleW(None).unwrap_or_default();
            let size = GetSystemMetricsForDpi(metric, GetDpiForSystem());
            LoadImageW(Some(inst.into()), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)
                .map(|h| HICON(h.0)).unwrap_or_default()
        };
        let t = Tray { enabled, hwnd, msg, icon: load(SM_CXSMICON), big: load(SM_CXICON) };
        t.add("Cosmos Select");
        t
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }

    /// (Re-)add the icon; also called when Explorer restarts ("TaskbarCreated").
    pub fn add(&self, tip: &str) {
        if !self.enabled { return; }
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

    pub fn set_tip(&self, tip: &str) {
        if !self.enabled { return; }
        let mut d = self.data();
        d.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy_wide(&mut d.szTip, tip);
        unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &d); }
    }

    /// A Windows notification from the tray icon (respects Do Not Disturb).
    pub fn balloon(&self, title: &str, text: &str) {
        if !self.enabled {
            if let Some(f) = crate::host::HOST_TOAST.get() { f(title, text); }
            return;
        }
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        copy_wide(&mut d.szInfoTitle, title);
        copy_wide(&mut d.szInfo, text);
        d.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_RESPECT_QUIET_TIME;
        d.hBalloonIcon = self.big;
        unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &d); }
    }

    pub fn remove(&self) {
        if !self.enabled { return; }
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
