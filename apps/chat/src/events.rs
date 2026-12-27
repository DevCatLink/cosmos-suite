//! The UI thread's event queue. WebView2 callbacks and some window messages arrive while the App may
//! already be borrowed (WebView2 and Win32 can call back synchronously), so they never touch the App
//! directly: they push an `Ev` here and the queue is drained from a posted window message.
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Mutex;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub type TabId = u64;
pub const WM_QUEUE: u32 = WM_APP + 1;

pub enum Ev {
    EnvReady(u32, windows::core::Result<ICoreWebView2Environment>),
    CtlReady { generation: u32, tab: TabId, res: windows::core::Result<ICoreWebView2Controller> },
    PageCtlReady { generation: u32, res: windows::core::Result<ICoreWebView2Controller> },
    WipeCtlReady { profile: String, res: windows::core::Result<ICoreWebView2Controller> },
    WipeCleared { profile: String, ctl: ICoreWebView2Controller, cleared: bool },
    Title(TabId, String),
    Source(TabId, String),
    Loading(TabId, bool),
    NewWindow { tab: TabId, uri: String, args: ICoreWebView2NewWindowRequestedEventArgs, deferral: ICoreWebView2Deferral },
    CloseReq(TabId),
    RendererGone(TabId),
    Unresponsive(TabId),
    BrowserGone,
    /// The browser process of environment `generation` exited (after an engine restart closed every webview).
    EngineExited(u32),
    WindowActive(bool),
    Focused(TabId),
    Slept(TabId, bool),
    Cmd(Cmd),
    Menu { id: u32, tab: Option<TabId> },
    /// From our own page (Settings or the agent).
    PageMsg(serde_json::Value),
    AgentNews,
    AgentPress(crate::agent::panel::Press),
    /// Something came from another PC.
    Synced,
    /// A message for the local AI's page.
    Page(String),
    /// A folder was picked for this project or chat.
    Folder(String, Result<std::path::PathBuf, String>),
    Toast(String),
    /// A download finished (final path): toast with "Show".
    Downloaded(String),
    Args(Vec<String>),
    ProcInfo(Vec<crate::perf::ProcRow>),
    ThemeCheck,
    Layout,
    FocusPage,
    CaptureLost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    NewTab,
    NewTabPick,
    CloseTab,
    NextTab,
    PrevTab,
    GoTo(usize),
    LastTab,
    Reload,
    CopyUrl,
    ToggleSplit,
    Settings,
    /// The local AI's page.
    Agent,
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static POSTED: Cell<bool> = const { Cell::new(false) };
    static TARGET: Cell<isize> = const { Cell::new(0) };
}

/// What other threads send: the queue above belongs to the UI thread, theirs would never be read.
pub enum Far { Folder(String, Result<std::path::PathBuf, String>), Synced, Page(String) }
static FAR: Mutex<VecDeque<Far>> = Mutex::new(VecDeque::new());

/// `post` for every thread but the UI's.
pub fn post_far(hwnd: isize, far: Far) {
    FAR.lock().unwrap_or_else(|e| e.into_inner()).push_back(far);
    unsafe { let _ = PostMessageW(Some(HWND(hwnd as _)), WM_QUEUE, WPARAM(0), LPARAM(0)); }
}

/// Set once the App exists; events queued before that are delivered right after.
pub fn set_target(hwnd: HWND) {
    TARGET.with(|t| t.set(hwnd.0 as isize));
    if QUEUE.with(|q| !q.borrow().is_empty()) && !POSTED.with(|p| p.replace(true)) {
        unsafe { let _ = PostMessageW(Some(hwnd), WM_QUEUE, WPARAM(0), LPARAM(0)); }
    }
}

/// Only on the UI thread, others use `post_far`.
pub fn post(ev: Ev) {
    QUEUE.with(|q| q.borrow_mut().push_back(ev));
    if TARGET.with(|t| t.get()) == 0 { return; }
    if !POSTED.with(|p| p.replace(true)) {
        let h = HWND(TARGET.with(|t| t.get()) as _);
        unsafe { let _ = PostMessageW(Some(h), WM_QUEUE, WPARAM(0), LPARAM(0)); }
    }
}

/// Called on WM_QUEUE: takes events one at a time (new ones may be queued while handling).
pub fn pop() -> Option<Ev> {
    QUEUE.with(|q| q.borrow_mut().pop_front())
        .or_else(|| FAR.lock().unwrap_or_else(|e| e.into_inner()).pop_front().map(|f| match f { Far::Folder(key, folder) => Ev::Folder(key, folder), Far::Synced => Ev::Synced, Far::Page(json) => Ev::Page(json) }))
}
pub fn queue_drained() { POSTED.with(|p| p.set(false)); }

/// Puts an event back at the front (the App was busy) and re-posts the queue message.
pub fn push_front(ev: Ev) {
    QUEUE.with(|q| q.borrow_mut().push_front(ev));
    POSTED.with(|p| p.set(true));
    let h = HWND(TARGET.with(|t| t.get()) as _);
    unsafe { let _ = PostMessageW(Some(h), WM_QUEUE, WPARAM(0), LPARAM(0)); }
}

fn down(vk: VIRTUAL_KEY) -> bool { unsafe { GetKeyState(vk.0 as i32) < 0 } }

/// App shortcuts, shared by the page (AcceleratorKeyPressed) and the window itself (WM_KEYDOWN).
pub fn shortcut(vk: u32, repeat: bool) -> Option<Cmd> {
    let ctrl = down(VK_CONTROL);
    let shift = down(VK_SHIFT);
    let alt = down(VK_MENU);
    // Ctrl+Alt is AltGr on German keyboards (@, €, \ …): never treat it as a shortcut.
    if !ctrl || alt { return None; }
    let vk = VIRTUAL_KEY(vk as u16);
    let cmd = match vk {
        VK_TAB if shift => Cmd::PrevTab,
        VK_TAB => Cmd::NextTab,
        VK_PRIOR => Cmd::PrevTab,
        VK_NEXT => Cmd::NextTab,
        _ if repeat => return None,
        VK_T if shift => Cmd::NewTabPick,
        VK_T => Cmd::NewTab,
        VK_W if !shift => Cmd::CloseTab,
        VK_F4 if !shift => Cmd::CloseTab,
        VK_R if !shift => Cmd::Reload,
        VK_L if !shift => Cmd::CopyUrl,
        VK_S if shift => Cmd::ToggleSplit,
        VK_A if shift => Cmd::Agent,
        VK_OEM_COMMA if !shift => Cmd::Settings,
        k if !shift && (0x31..=0x38).contains(&k.0) => Cmd::GoTo((k.0 - 0x31) as usize),
        k if !shift && k.0 == 0x39 => Cmd::LastTab,
        k if !shift && (VK_NUMPAD1.0..=VK_NUMPAD8.0).contains(&k.0) => Cmd::GoTo((k.0 - VK_NUMPAD1.0) as usize),
        k if !shift && k == VK_NUMPAD9 => Cmd::LastTab,
        _ => return None,
    };
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_arrives_from_another_thread() {
        std::thread::spawn(|| post_far(0, Far::Folder("chat".into(), Ok("C:\\work".into())))).join().unwrap();
        assert!(matches!(pop(), Some(Ev::Folder(k, Ok(p))) if k == "chat" && p == std::path::Path::new("C:\\work")));
        assert!(pop().is_none());
    }
}
