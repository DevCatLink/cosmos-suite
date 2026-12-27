//! Signing out, shutting down and restarting Windows, shared by the Cosmos apps (as `galaxy-signout`).
//!
//! winit knows nothing about the end of a session: Windows simply ends the app, and what wasn't saved
//! is gone. `watch(hwnd)` makes the window take part in it. Windows' questions reach the app as
//! `WindowEvent::CloseRequested`, at a moment when it may use everything it has:
//!
//! ```ignore
//! WindowEvent::CloseRequested => match signout::asked() {
//!     // save now; if something would still be lost, say what: Windows then shows it and waits
//!     Some(signout::Ask::MayEnd) => { app.save(); if app.exporting() { signout::hold("A video is still being exported."); } }
//!     // it ends in any case, right after this
//!     Some(signout::Ask::Ends) => app.save(),
//!     // the person closes the window
//!     None => app.close(),
//! }
//! ```
//!
//! Call `done()` when the work that held Windows up is finished.
#![cfg(windows)]

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION};
use windows::core::HSTRING;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask {
    /// The person wants to sign out. Save; `hold` when something would be lost.
    MayEnd,
    /// The session ends now.
    Ends,
}

#[derive(Default)]
struct State {
    window: HWND,
    /// Questions sent to the app that it hasn't seen yet.
    open: std::collections::VecDeque<Ask>,
    /// Why Windows should wait, from the question being answered.
    why: Option<String>,
    /// Windows shows a reason of ours.
    held: bool,
}
thread_local! { static STATE: RefCell<State> = RefCell::default(); }

/// Take part in the end of a session with this window (once, on its own thread).
pub fn watch(h: HWND) {
    STATE.with_borrow_mut(|s| s.window = h);
    unsafe { let _ = SetWindowSubclass(h, Some(proc), 0x5160, 0); }
}

/// What Windows wants to know, when this `CloseRequested` comes from it. None: the window is being closed.
pub fn asked() -> Option<Ask> { STATE.with_borrow_mut(|s| s.open.pop_front()) }

/// Ask Windows to wait. `why` is shown to the person, who can still go on without saving.
pub fn hold(why: &str) { STATE.with_borrow_mut(|s| s.why = Some(why.into())); }

/// Nothing would be lost any more. Costs nothing when Windows isn't waiting, so it can be called often.
pub fn done() {
    if let Some(h) = STATE.with_borrow_mut(|s| std::mem::take(&mut s.held).then_some(s.window)) { unsafe { let _ = ShutdownBlockReasonDestroy(h); } }
}

/// Have the app answer. False: it is in the middle of something (a file dialog, a menu) and couldn't.
fn ask(h: HWND, a: Ask) -> bool {
    STATE.with_borrow_mut(|s| { s.why = None; s.open.push_back(a); });
    // winit passes it on at once, unless its event loop is already busy with an event
    unsafe { SendMessageW(h, WM_CLOSE, None, None); }
    STATE.with_borrow(|s| s.open.is_empty())
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    match m {
        WM_QUERYENDSESSION => {
            let answered = ask(h, Ask::MayEnd);
            let why = STATE.with_borrow_mut(|s| s.why.take()).or((!answered).then(|| "A window of this app is still open.".into()));
            let Some(why) = why else { done(); return LRESULT(1) };
            let ok = unsafe { ShutdownBlockReasonCreate(h, &HSTRING::from(why)) }.is_ok();
            STATE.with_borrow_mut(|s| s.held = ok);
            LRESULT(0)
        }
        WM_ENDSESSION => {
            // not ending after all: the person stayed, or another app asked to wait
            if w.0 != 0 { ask(h, Ask::Ends); } else { done(); }
            LRESULT(0)
        }
        _ => unsafe { DefSubclassProc(h, m, w, l) },
    }
}
