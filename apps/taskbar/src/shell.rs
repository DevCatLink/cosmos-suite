//! Talking to Windows on the user's behalf: launch apps, switch/minimize/close windows, and
//! the Windows shortcuts behind Start (Win), Search (Win+S), notifications (Win+N),
//! quick settings (Win+A), the tray (Win+B) and show desktop (Win+D).

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

fn open(file: &str, args: Option<&str>, dir: Option<&str>) -> bool {
    let f = HSTRING::from(file);
    let a = args.map(HSTRING::from);
    let d = dir.map(HSTRING::from);
    let r = unsafe {
        ShellExecuteW(None, w!("open"), &f, a.as_ref().map(|a| PCWSTR(a.as_ptr())).unwrap_or(PCWSTR::null()),
            d.as_ref().map(|d| PCWSTR(d.as_ptr())).unwrap_or(PCWSTR::null()), SW_SHOWNORMAL)
    };
    r.0 as isize > 32
}

/// Start an app: through its Start-menu entry when it has an AUMID, else its exe.
pub fn launch(aumid: Option<&str>, exe: Option<&str>) -> bool {
    if let Some(a) = aumid
        && open(&format!(r"shell:AppsFolder\{a}"), None, None) { return true; }
    if let Some(e) = exe {
        let dir = std::path::Path::new(e).parent().map(|p| p.to_string_lossy().to_string());
        return open(e, None, dir.as_deref());
    }
    false
}

/// Run a program with arguments in a working folder (startup programs in shell mode).
pub fn run_in(exe: &str, args: &str, dir: Option<&str>) { open(exe, (!args.is_empty()).then_some(args), dir); }

/// Run a program with arguments (Cosmos Studio siblings).
pub fn run(exe: &str, args: &str) {
    let dir = std::path::Path::new(exe).parent().map(|p| p.to_string_lossy().to_string());
    open(exe, Some(args), dir.as_deref());
}

/// Open a file with its default app (photos go to the default viewer, e.g. Cosmos Gallery).
pub fn open_path(path: &str) { open(path, None, None); }

/// Start explorer.exe (in shell-replacement mode it then becomes the shell again for this session
/// only if nothing else is; otherwise it just opens a File Explorer window).
pub fn run_explorer() { open("explorer.exe", None, None); }

/// Explorer with the exe selected.
pub fn open_file_location(exe: &str) {
    open("explorer.exe", Some(&format!("/select,\"{exe}\"")), None);
}

pub fn task_manager() { open("taskmgr.exe", None, None); }

/// A window being brought back from the bar: checked again shortly after (see `verify_restore`).
#[derive(Clone, Copy, Debug)]
pub struct Restore { pub hwnd: isize, pub iconic: bool, pub restore_max: bool }

/// Bring a window to the front, restoring it like Windows' own taskbar: a minimized window gets
/// SC_RESTORE through its own WM_SYSCOMMAND (apps that track their maximized state themselves,
/// e.g. Electron, come back maximized), and the caller calls `verify_restore` ~150 ms and ~400 ms
/// later, which fixes up a window that didn't come back (or came back un-maximized) and only then
/// takes the foreground. A window that isn't minimized gets the foreground at once.
pub fn activate(h: HWND) -> Restore {
    unsafe {
        let iconic = IsIconic(h).as_bool();
        let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let restore_max = iconic && GetWindowPlacement(h, &mut wp).is_ok() && wp.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0;
        if iconic {
            if IsHungAppWindow(h).as_bool() { let _ = ShowWindowAsync(h, if restore_max { SW_SHOWMAXIMIZED } else { SW_RESTORE }); }
            else { let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0)); }
            // ask for the foreground right away too (allowed: the click on the bar was the last
            // input); verify_restore asks again once the window is really back
            let _ = SetForegroundWindow(h);
        } else {
            foreground(h);
        }
        Restore { hwnd: h.0 as isize, iconic, restore_max }
    }
}

/// Second look at a window `activate` restored: still minimized → ShowWindowAsync (maximized if it
/// was maximized before); back but not maximized although it was → maximize it; then take the
/// foreground. Returns the taskbar.log line.
pub fn verify_restore(r: &Restore) -> String {
    let h = HWND(r.hwnd as _);
    unsafe {
        if !IsWindow(Some(h)).as_bool() { return format!("activate: {} window closed meanwhile", class_of(h)); }
        let mut fixed = "";
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, if r.restore_max { SW_SHOWMAXIMIZED } else { SW_RESTORE });
            fixed = " (fixed: still minimized)";
        } else if r.restore_max && !IsZoomed(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_SHOWMAXIMIZED);
            fixed = " (fixed: came back un-maximized)";
        }
        let fg = foreground(h);
        let after = if IsIconic(h).as_bool() { "iconic" } else if IsZoomed(h).as_bool() { "zoomed" } else { "normal" };
        format!("activate: {} iconic={} restore_max={} after={after}{fixed} fg={}", class_of(h), r.iconic, r.restore_max, if fg { "ok" } else { "denied" })
    }
}

/// Take the foreground for `h`: SetForegroundWindow, then SwitchToThisWindow, and as a last resort
/// a harmless unassigned key press (0xE8) so this process owns the last input, then once more.
fn foreground(h: HWND) -> bool {
    unsafe {
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h { return true; }
        SwitchToThisWindow(h, true);
        if GetForegroundWindow() == h { return true; }
        let k = |up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } };
        SendInput(&[k(false), k(true)], std::mem::size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(h);
        GetForegroundWindow() == h
    }
}

/// Is `h` the foreground window and not minimized (a click on its button minimizes it)?
pub fn is_front(h: HWND) -> bool { unsafe { GetForegroundWindow() == h && !IsIconic(h).as_bool() } }

/// What HSHELL_GETMINRECT points to: the window, then the place wanted, as four 16-bit numbers
/// (not the RECT that the headers name; read as one, Windows sees an empty place and only fades).
#[repr(C)]
struct MinRectInfo { hwnd: isize, rect: [i16; 4] }

pub struct MinRect(*mut MinRectInfo);

impl MinRect {
    /// None if there is no writable memory behind it (any program can send us the message).
    pub fn at(l: LPARAM) -> Option<MinRect> {
        use windows::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_READWRITE, VirtualQuery};
        let size = std::mem::size_of::<MinRectInfo>();
        if l.0 == 0 { return None; }
        let mut m = MEMORY_BASIC_INFORMATION::default();
        let n = unsafe { VirtualQuery(Some(l.0 as _), &mut m, std::mem::size_of_val(&m)) };
        let end = (m.BaseAddress as usize).saturating_add(m.RegionSize);
        (n != 0 && m.State == MEM_COMMIT && m.Protect == PAGE_READWRITE && (l.0 as usize).checked_add(size).is_some_and(|e| e <= end)).then_some(MinRect(l.0 as _))
    }
    pub fn window(&self) -> isize { unsafe { (&raw const (*self.0).hwnd).read_unaligned() } }
    pub fn answer(&self, r: crate::RECT) {
        let s = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        unsafe { (&raw mut (*self.0).rect).write_unaligned([s(r.left), s(r.top), s(r.right), s(r.bottom)]); }
    }
}

/// Window class name (for logs and window classification).
pub fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The desktop rather than an app: Explorer's desktop (Progman, WorkerW, the shell window),
/// Cosmos Desktop's windows (monitor-sized, owned by the desktop), our own Cosmos Shell desktop,
/// or anything owned by one of those. Such a window is never a "full-screen app".
pub fn is_desktop_window(h: HWND) -> bool {
    if h.is_invalid() { return true; }
    let desktopish = |w: HWND| {
        let c = class_of(w);
        c == "Progman" || c == "WorkerW" || c.starts_with("GalaxyStudio.Desktop") || c == "GalaxyStudio.Shell.Desktop"
            || unsafe { GetShellWindow() } == w
    };
    if desktopish(h) { return true; }
    let owner = unsafe { GetAncestor(h, GA_ROOTOWNER) };
    !owner.is_invalid() && owner != h && desktopish(owner)
}

/// Full path of the exe that owns a window ("" if unknown).
pub fn window_exe(h: HWND) -> String {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    crate::tasks::process_path(pid).unwrap_or_default()
}

/// Put one of our own popups in front with keyboard focus, also when it was opened by a
/// keyboard hook or hotkey (where Windows' foreground lock can refuse a plain SetForegroundWindow).
pub fn focus_own(h: HWND) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    unsafe {
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h { return; }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        // (never tied to a frozen program: we would freeze with it)
        if fg_thread != 0 && fg_thread != me && !IsHungAppWindow(fg).as_bool() {
            let _ = AttachThreadInput(fg_thread, me, true);
            let _ = SetForegroundWindow(h);
            let _ = BringWindowToTop(h);
            let _ = AttachThreadInput(fg_thread, me, false);
        }
    }
}

/// "Show more options": the real shell context menu of a file (an exe or a launcher item),
/// shown only on request, as the last item of our own menus.
///
/// It runs on its own STA thread with its own (invisible, activatable) owner window, so the UI
/// thread never waits on it: TrackPopupMenuEx runs a modal loop and shell extensions may block.
/// The owner is put in the foreground first (else the menu can't be dismissed by clicking
/// elsewhere), WM_NULL is posted afterwards (documented TrackPopupMenu requirement), and a 30 s
/// watchdog cancels a menu nobody answers.
pub fn shell_context_menu(_owner: HWND, parsing_name: &str) {
    let name = parsing_name.to_string();
    std::thread::Builder::new().name("shell-menu".into()).spawn(move || unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
        use windows::Win32::UI::Shell::*;
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        (|| {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(name.as_str()), None).ok()?;
            let cm: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject).ok()?;
            let menu = CreatePopupMenu().ok()?;
            // a plain hidden tool window as owner (the bar itself never takes focus)
            let owner = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None).ok()?;
            if cm.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL).is_ok() {
                let mut pt = windows::Win32::Foundation::POINT::default();
                let _ = GetCursorPos(&mut pt);
                focus_own(owner);
                let o = owner.0 as isize;
                let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let d2 = done.clone();
                std::thread::spawn(move || {
                    for _ in 0..300 { std::thread::sleep(std::time::Duration::from_millis(100)); if d2.load(std::sync::atomic::Ordering::Relaxed) { return; } }
                    // nobody answered in 30 s: close the menu
                    let _ = PostMessageW(Some(HWND(o as _)), WM_CANCELMODE, WPARAM(0), LPARAM(0));
                });
                let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, owner, None);
                done.store(true, std::sync::atomic::Ordering::Relaxed);
                let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
                if cmd.0 > 0 {
                    let info = CMINVOKECOMMANDINFO {
                        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                        hwnd: owner,
                        lpVerb: windows::core::PCSTR((cmd.0 - 1) as usize as *const u8),
                        nShow: SW_SHOWNORMAL.0,
                        ..Default::default()
                    };
                    let _ = cm.InvokeCommand(&info);
                }
            }
            let _ = DestroyMenu(menu);
            let _ = DestroyWindow(owner);
            Some(())
        })();
        CoUninitialize();
    }).ok();
}

/// Minimize like Windows' taskbar does (the window's own SC_MINIMIZE; ShowWindowAsync if it hangs).
pub fn minimize(h: HWND) {
    unsafe {
        if IsHungAppWindow(h).as_bool() { let _ = ShowWindowAsync(h, SW_MINIMIZE); }
        else { let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0)); }
    }
}

/// Ask a window to close, exactly like its X button.
pub fn close(h: HWND) { unsafe { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); } }

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if vk == VK_LWIN { flags |= KEYEVENTF_EXTENDEDKEY; }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } } }
}

/// Press Win (+ an optional letter) the way the keyboard would.
pub fn win_key(letter: Option<char>) -> bool {
    let mut seq = vec![key(VK_LWIN, false)];
    if let Some(c) = letter {
        let vk = VIRTUAL_KEY(c.to_ascii_uppercase() as u16);
        seq.push(key(vk, false));
        seq.push(key(vk, true));
    }
    seq.push(key(VK_LWIN, true));
    unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) as usize == seq.len() }
}

pub fn press_enter() {
    let seq = [key(VK_RETURN, false), key(VK_RETURN, true)];
    unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32); }
}

/// Start menu: the Windows key; if input injection is blocked, open Settings instead.
pub fn start() { if !win_key(None) { open("ms-settings:", None, None); } }
pub fn search() { win_key(Some('S')); }
pub fn notifications() { win_key(Some('N')); }
pub fn quick_settings() { win_key(Some('A')); }
pub fn show_desktop() { win_key(Some('D')); }
/// Focus the notification area (the hidden taskbar slides in with its tray icons).
pub fn tray_focus() { win_key(Some('B')); }

/// Start a program elevated through Windows' normal UAC prompt (the "runas" verb).
pub fn run_as_admin(exe: &str) {
    let f = HSTRING::from(exe);
    unsafe { let _ = ShellExecuteW(None, w!("runas"), &f, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}

/// Is `name` an exe Windows finds on PATH or in the user's WindowsApps aliases (wt.exe)?
pub fn exe_on_path(name: &str) -> bool {
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(l) = std::env::var_os("LOCALAPPDATA") { dirs.push(std::path::PathBuf::from(l).join(r"Microsoft\WindowsApps")); }
    dirs.iter().any(|d| d.join(name).exists())
}

/// Is there a top-level window whose class starts with `prefix` (e.g. Cosmos Desktop's)?
pub fn any_window_class_prefix(prefix: &str) -> bool {
    struct Ctx<'a> { prefix: &'a str, found: bool }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let c = unsafe { &mut *(l.0 as *mut Ctx) };
        if class_of(h).starts_with(c.prefix) { c.found = true; return windows::core::BOOL(0); }
        windows::core::BOOL(1)
    }
    let mut c = Ctx { prefix, found: false };
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut c as *mut Ctx as isize)); }
    c.found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_rect_answers_in_four_short_numbers() {
        let mut m = [0x1234isize, -1, 77];
        let info = MinRect::at(LPARAM(m.as_mut_ptr() as isize)).unwrap();
        assert_eq!(info.window(), 0x1234);
        info.answer(crate::RECT { left: -1920, top: 1040, right: 40000, bottom: 1080 });
        assert_eq!(m, [0x1234, i64::from_le_bytes([0x80, 0xF8, 0x10, 0x04, 0xFF, 0x7F, 0x38, 0x04]) as isize, 77]);
        // nothing there, or memory that can't be written
        assert!(MinRect::at(LPARAM(0)).is_none() && MinRect::at(LPARAM(8)).is_none());
        assert!(MinRect::at(LPARAM(min_rect_answers_in_four_short_numbers as *const () as isize)).is_none());
    }
}
