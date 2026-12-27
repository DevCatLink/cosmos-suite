//! The UI thread's event queue (the pattern from Cosmos Chat). WebView2 callbacks and some window messages
//! arrive while the App may already be borrowed (WebView2 and Win32 call back synchronously), so they never
//! touch the App directly: they push an `Ev` here, and the queue is drained from a posted window message.
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_QUEUE: u32 = WM_APP + 1;

pub enum Ev {
    EnvReady(windows::core::Result<ICoreWebView2Environment>),
    CtlReady(windows::core::Result<ICoreWebView2Controller>),
    /// The Cosmos look was switched on or off in the browser profile. `false` = that didn't work.
    LookDone(bool),
    /// The page's title changed. Only the number of mentions in front ("(3) Discord | …") is used; the text is
    /// never stored or shown.
    Title(String),
    /// A top-level navigation finished. `true` = it failed because there is no connection.
    NavDone(bool),
    /// Discord asked to show a notification (ICoreWebView2_24): shown as our Windows toast.
    Notification(ICoreWebView2Notification),
    /// The page closed one of its notifications (e.g. the chat was read): remove our toast.
    NotifClosed(u64),
    Downloaded(String),
    DownloadFailed(String),
    /// The page's process crashed, or (`hung`) it is there but doesn't answer.
    RendererGone { hung: bool },
    BrowserGone,
    /// Opening a link outside: shows a short hint in the title bar.
    Hint(String),
    /// The page started or stopped playing sound.
    Audio(bool),
    /// Discord's call buttons were looked at, or (`press`) one was to be pressed. `None` = no call.
    Call { seen: Option<crate::call::Seen>, press: Option<crate::call::Press> },
    /// Something on the page (a stream, a video) went full screen or left it.
    PageFullscreen(bool),
    /// `--check`: the picture was saved (or not).
    Checked(bool),
    Cmd(Cmd),
    /// Command line of a second launch (toast clicks arrive as `galaxylounge:` URLs).
    Args(Vec<String>),
    /// An item of the tray menu was picked.
    Menu(u32),
    Sheet(crate::sheet::Act),
    SheetClosed,
    /// The window's close button, when the App was busy at that moment.
    Close,
    /// The WebView2 profile was cleared (log out). `false` = that failed.
    Cleared(bool),
    WindowActive(bool),
    Layout,
    FocusPage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd { Hide, Quit, Fullscreen, ZoomIn, ZoomOut, ZoomReset, Reload }

thread_local! {
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static POSTED: Cell<bool> = const { Cell::new(false) };
    static CLOSED: Cell<bool> = const { Cell::new(false) };
    static TARGET: Cell<isize> = const { Cell::new(0) };
}

/// Set once the App exists; events queued before that are delivered right after.
pub fn set_target(hwnd: HWND) {
    TARGET.with(|t| t.set(hwnd.0 as isize));
    if QUEUE.with(|q| !q.borrow().is_empty()) && !POSTED.with(|p| p.replace(true)) {
        unsafe { let _ = PostMessageW(Some(hwnd), WM_QUEUE, WPARAM(0), LPARAM(0)); }
    }
}

pub fn post(ev: Ev) {
    if CLOSED.with(|c| c.get()) { return; }
    QUEUE.with(|q| q.borrow_mut().push_back(ev));
    if TARGET.with(|t| t.get()) == 0 { return; }
    if !POSTED.with(|p| p.replace(true)) {
        let h = HWND(TARGET.with(|t| t.get()) as _);
        unsafe { let _ = PostMessageW(Some(h), WM_QUEUE, WPARAM(0), LPARAM(0)); }
    }
}

/// Called on WM_QUEUE: takes events one at a time (new ones may be queued while handling).
pub fn pop() -> Option<Ev> { QUEUE.with(|q| q.borrow_mut().pop_front()) }
pub fn queue_drained() { POSTED.with(|p| p.set(false)); }

/// Puts an event back at the front (the App was busy) and re-posts the queue message.
pub fn push_front(ev: Ev) {
    QUEUE.with(|q| q.borrow_mut().push_front(ev));
    POSTED.with(|p| p.set(true));
    let h = HWND(TARGET.with(|t| t.get()) as _);
    unsafe { let _ = PostMessageW(Some(h), WM_QUEUE, WPARAM(0), LPARAM(0)); }
}

/// The app is closing: drops what is queued (some events hold COM objects) and takes nothing more.
pub fn close() {
    CLOSED.with(|c| c.set(true));
    let left = QUEUE.with(|q| std::mem::take(&mut *q.borrow_mut()));
    drop(left);
}

fn down(vk: VIRTUAL_KEY) -> bool { unsafe { GetKeyState(vk.0 as i32) < 0 } }

/// App shortcuts, shared by the page (AcceleratorKeyPressed) and the window itself (WM_KEYDOWN).
/// Everything else (Discord's own shortcuts such as Ctrl+K and Ctrl+Shift+M, typing) goes to the page untouched.
pub fn shortcut(vk: u32, repeat: bool) -> Option<Cmd> {
    let ctrl = down(VK_CONTROL);
    let shift = down(VK_SHIFT);
    let alt = down(VK_MENU);
    let vk = VIRTUAL_KEY(vk as u16);
    if vk == VK_F11 && !ctrl && !shift && !alt && !repeat { return Some(Cmd::Fullscreen); }
    // Ctrl+Alt is AltGr on German keyboards (@, €, \ …): never treat it as a shortcut.
    if !ctrl || alt || shift { return None; }
    let cmd = match vk {
        // German layout: "+" and "-" are VK_OEM_PLUS / VK_OEM_MINUS without Shift; the keypad works too.
        VK_OEM_PLUS | VK_ADD => Cmd::ZoomIn,
        VK_OEM_MINUS | VK_SUBTRACT => Cmd::ZoomOut,
        _ if repeat => return None,
        VK_0 | VK_NUMPAD0 => Cmd::ZoomReset,
        VK_W => Cmd::Hide,
        VK_Q => Cmd::Quit,
        VK_R => Cmd::Reload,
        _ => return None,
    };
    Some(cmd)
}
