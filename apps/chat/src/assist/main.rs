//! GalaxyAI.exe — the writing helper of Cosmos AI: a small window that a hotkey opens over any program. It writes
//! texts, corrects spelling and grammar, makes bullet points and so on, with a language model that runs on this PC
//! (GalaxyAIEngine.exe). Texts never leave the PC, and none are saved.
//!
//! Waiting for the hotkey it has no window on screen, no model loaded and no timer running.
//!
//! It also shares the local AI's chats with the user's own other PCs (local/sync.rs), because it always runs. Until
//! the user connects a PC, that part doesn't listen, send or wake up. And it decides once a day in the play-money race of
//! Cosmos Trade (race.rs), while the user has that switched on there.
#![windows_subsystem = "windows"]

#[path = "../../../common/webview/draw.rs"] mod draw;
mod copilot;
mod engine;
#[path = "../helper.rs"] #[allow(dead_code)] mod helper; // the main window's half isn't used here
#[path = "../local/mod.rs"] #[allow(dead_code)] mod local;
mod model;
mod npu;
mod race;
mod select;
mod tasks;
#[path = "../theme.rs"] #[allow(dead_code)] mod theme;
#[path = "../util.rs"] #[allow(dead_code)] mod util;
#[path = "../trade.rs"] mod trade;
mod window;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "--quit" { helper::tell(WM_CLOSE); return; }
    let hidden = arg == "--background";
    unsafe {
        let _ = CreateMutexW(None, false, w!("GalaxyStudio.AI.SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if hidden { return; }
            // the running one may show its window: this process was just started by the user
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            for _ in 0..20 {
                if helper::tell(helper::WM_SHOW) { return; }
                std::thread::sleep(std::time::Duration::from_millis(100)); // it is still starting
            }
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("GalaxyStudio.AI"));
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if let Err(e) = window::run(!hidden) {
        let m = util::wide(&format!("Cosmos AI couldn't open its window: {e}"));
        unsafe { MessageBoxW(None, windows::core::PCWSTR(m.as_ptr()), w!("Cosmos AI"), MB_ICONERROR | MB_OK); }
    }
}
