//! Live window updates without polling: out-of-context WinEvent hooks (delivered to our UI
//! thread through its message loop) plus a shell hook window for flashing buttons.
//! Events are coalesced: each one ORs a flag and the first posts a single refresh message.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use crate::ffi::*;
use windows::Win32::UI::WindowsAndMessaging::{DeregisterShellHookWindow, GA_PARENT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetDesktopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow, PostMessageW, RegisterShellHookWindow, RegisterWindowMessageW, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW};

/// Window list changed (rebuild groups).
pub const LIST: u32 = 1;
/// Foreground / minimize state changed (cheap update).
pub const ACTIVE: u32 = 2;
/// A tracked window's title changed.
pub const TITLES: u32 = 4;
/// Explorer re-showed its taskbar window.
pub const REHIDE: u32 = 8;
/// A tracked window moved (it may now be on another monitor's bar).
pub const MOVED: u32 = 16;
/// Windows opened its own notification center (a swipe from the right edge): ours takes over.
pub const CENTER: u32 = 32;
/// The window in front went full screen or came back from it.
pub const FULL: u32 = 64;
/// Windows were minimized or came back (`flights`).

/// The window in front, whose size we follow, and whether it was full-screen last time.
static FRONT: AtomicIsize = AtomicIsize::new(0);
static FRONT_FULL: AtomicBool = AtomicBool::new(false);

static PENDING: AtomicU32 = AtomicU32::new(0);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MSG: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Windows currently on the bar (title changes of other windows are ignored).
    static TRACKED: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
    /// Where windows were when they were last in front, for those that get minimized.
    static PLACES: RefCell<HashMap<isize, RECT>> = RefCell::new(HashMap::new());
}

pub fn last_place(h: isize) -> Option<RECT> { PLACES.with(|p| p.borrow().get(&h).copied()) }

fn note_place(h: HWND) {
    let mut r = RECT::default();
    if unsafe { IsIconic(h).as_bool() || GetWindowRect(h, &mut r).is_err() } || r.right <= r.left { return; }
    PLACES.with(|p| {
        let mut p = p.borrow_mut();
        if p.len() > 100 { p.retain(|h, _| unsafe { IsWindow(Some(HWND(*h as _))) }.as_bool()); }
        p.insert(h.0 as isize, r);
    });
}

pub fn set_tracked(it: impl Iterator<Item = isize>) { TRACKED.with(|t| { let mut t = t.borrow_mut(); t.clear(); t.extend(it); }); }

fn tracked(h: HWND) -> bool { TRACKED.with(|t| t.borrow().contains(&(h.0 as isize))) }

pub fn post(flag: u32) {
    if PENDING.fetch_or(flag, Ordering::AcqRel) == 0 {
        unsafe { let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), MSG.load(Ordering::Relaxed), WPARAM(0), LPARAM(0)); }
    }
}

/// Flags gathered since the last call.
pub fn take() -> u32 { PENDING.swap(0, Ordering::AcqRel) }

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    // only whole windows, never their children/accessibility objects
    if id_object != OBJID_WINDOW || id_child != 0 || hwnd.is_invalid() { return; }
    if matches!(event, EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED | EVENT_SYSTEM_FOREGROUND) {
        match crate::wintoast::on_shown(hwnd) {
            Some(crate::toast_logic::Kind::Banner) => return crate::winnotif::trigger(),
            Some(crate::toast_logic::Kind::Center) => { if event == EVENT_SYSTEM_FOREGROUND { post(CENTER); } return; }
            None => {}
        }
    }
    match event {
        EVENT_SYSTEM_FOREGROUND => post(ACTIVE),
        EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND => post(ACTIVE),
        EVENT_OBJECT_NAMECHANGE => if tracked(hwnd) { post(TITLES) },
        EVENT_OBJECT_DESTROY => if tracked(hwnd) { post(LIST) },
        // Explorer showed its taskbar again: hide it (only those exact windows, never ours)
        EVENT_OBJECT_SHOW if crate::safety::is_hidden_tray(hwnd.0 as isize) => post(REHIDE),
        // a monitor was added: Explorer makes a new Shell_SecondaryTrayWnd for it
        EVENT_OBJECT_SHOW if crate::safety::trays_hidden() && crate::safety::is_secondary_tray(hwnd) => post(REHIDE),
        EVENT_OBJECT_LOCATIONCHANGE | EVENT_SYSTEM_MOVESIZEEND => {
            // F11 and the like: the same window grows over the bar (dragging a window posts nothing)
            if hwnd.0 as isize == FRONT.load(Ordering::Relaxed) {
                note_place(hwnd);
                let full = crate::fullscreen::window_is_full(hwnd);
                if FRONT_FULL.swap(full, Ordering::Relaxed) != full { post(FULL); }
            }
            // (also wanted when several monitors have a bar)
            if FOLLOW_ALL.load(Ordering::Relaxed) && tracked(hwnd) { post(MOVED) }
        }
        _ => {
            // show/hide/cloak: a tracked window, or a top-level window that could get a button
            // (tooltips, menus and other owned/tool windows are skipped cheaply here)
            if tracked(hwnd) { return post(LIST); }
            let top = unsafe { GetAncestor(hwnd, GA_PARENT) } == unsafe { GetDesktopWindow() };
            if !top { return; }
            let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
            let owned = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|o| !o.is_invalid());
            let app = ex & WS_EX_APPWINDOW.0 != 0;
            if app || (ex & WS_EX_TOOLWINDOW.0 == 0 && !owned) { post(LIST) }
        }
    }
}

static FOLLOW_ALL: AtomicBool = AtomicBool::new(false);

pub struct Hooks { hooks: Vec<HWINEVENTHOOK>, pub shell_msg: u32, moves: Vec<HWINEVENTHOOK>, front: Option<HWINEVENTHOOK> }

impl Hooks {
    pub fn install(target: HWND, refresh_msg: u32) -> Self {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        MSG.store(refresh_msg, Ordering::Relaxed);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let ranges = [
            // destroy, show, hide (a new window always shows before it can get a button, so
            // EVENT_OBJECT_CREATE adds nothing but traffic)
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED), // virtual desktops, suspended UWP apps
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        ];
        let hooks = ranges.iter().map(|&(a, b)| unsafe { SetWinEventHook(a, b, 0, on_event, 0, 0, flags) })
            .filter(|h| *h != 0).collect();
        let shell_msg = unsafe {
            let _ = RegisterShellHookWindow(target);
            RegisterWindowMessageW(windows::core::w!("SHELLHOOK"))
        };
        Hooks { hooks, shell_msg, moves: Vec::new(), front: None }
    }
}

impl Hooks {
    /// Follow the size of the window in front, and only of that one: location changes of all windows
    /// would wake us with every mouse move.
    pub fn follow(&mut self, h: HWND) {
        use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
        if FRONT.swap(h.0 as isize, Ordering::Relaxed) == h.0 as isize { return; }
        note_place(h);
        FRONT_FULL.store(crate::fullscreen::window_is_full(h), Ordering::Relaxed);
        if let Some(old) = self.front.take() { unsafe { let _ = UnhookWinEvent(old); } }
        // with several bars every window is followed already
        if h.is_invalid() || !self.moves.is_empty() { return; }
        let mut pid = 0u32;
        let tid = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid == 0 || pid == std::process::id() { return; }
        let k = unsafe { SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, 0, on_event, pid, tid, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
        self.front = (k != 0).then_some(k);
    }

    /// Follow window moves (only while other monitors have a bar: location changes are frequent
    /// and a single screen needs none of them).
    pub fn track_moves(&mut self, on: bool) {
        if on == !self.moves.is_empty() { return; }
        FOLLOW_ALL.store(on, Ordering::Relaxed);
        // the window in front is followed anew with the next look at it
        FRONT.store(0, Ordering::Relaxed);
        if let Some(old) = self.front.take() { unsafe { let _ = UnhookWinEvent(old); } }
        if on {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            self.moves = [(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE), (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND)].iter()
                .map(|&(a, b)| unsafe { SetWinEventHook(a, b, 0, on_event, 0, 0, flags) }).filter(|h| *h != 0).collect();
        } else {
            for h in self.moves.drain(..) { unsafe { let _ = UnhookWinEvent(h); } }
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for h in self.moves.drain(..).chain(self.front.take()) { unsafe { let _ = UnhookWinEvent(h); } }
        for h in self.hooks.drain(..) { unsafe { let _ = UnhookWinEvent(h); } }
        unsafe { let _ = DeregisterShellHookWindow(HWND(TARGET.load(Ordering::Relaxed) as _)); }
    }
}
