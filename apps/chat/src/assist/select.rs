//! The text that is selected in the program in front when the hotkey is pressed, and putting the result back there.
//!
//! Only the selection is read, only at that moment, through Windows' accessibility interface: no key logging, no
//! copying behind the user's back. Never from Cosmos AI's own claude.ai tabs or our other web apps (chats stay
//! private: HANDOFF.md), and never from a password box. The user can always paste a text in themselves.
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BSTR;

#[derive(Clone, Copy, PartialEq)]
pub struct Source { hwnd: isize, pub editable: bool }

pub struct Grab { pub text: String, pub from: Source }

/// Our apps that show web chats: nothing is read there.
const PRIVATE: [&str; 3] = ["GalaxyStudio.Chat", "GalaxyStudio.Messenger", "GalaxyStudio.Lounge"];
/// Consoles: a paste there could run commands.
const CONSOLES: [&str; 4] = ["ConsoleWindowClass", "CASCADIA_HOSTING_WINDOW_CLASS", "mintty", "PuTTY"];

fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

/// Asks for at most `wait`: a busy program must not hold the window back.
pub fn grab(wait: Duration) -> Option<Grab> {
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() { return None; }
    let c = class(h);
    if PRIVATE.iter().any(|p| c.starts_with(p)) { return None; }
    let hwnd = h.0 as isize;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() { return; }
            let _ = tx.send(selection());
            CoUninitialize();
        }
    });
    let (text, editable) = rx.recv_timeout(wait).ok()??;
    let editable = editable && !CONSOLES.contains(&c.as_str());
    Some(Grab { text, from: Source { hwnd, editable } })
}

fn selection() -> Option<(String, bool)> {
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let el = uia.GetFocusedElement().ok()?;
        if el.CurrentProcessId().ok()? as u32 == std::process::id() { return None; }
        // a box that doesn't answer counts as a password box
        if !el.CurrentIsPassword().is_ok_and(|p| !p.as_bool()) { return None; }
        let p: IUIAutomationTextPattern = el.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = p.GetSelection().ok()?;
        let mut text = String::new();
        for i in 0..ranges.Length().ok()?.min(8) {
            let t: BSTR = ranges.GetElement(i).ok()?.GetText(super::tasks::MAX_CHARS as i32 + 1).ok()?;
            if !text.is_empty() { text.push('\n'); }
            text.push_str(&String::from_utf16_lossy(&t));
        }
        if text.trim().is_empty() { return None; }
        Some((text, editable(&el, &p)))
    }
}

fn editable(el: &IUIAutomationElement, p: &IUIAutomationTextPattern) -> bool {
    unsafe {
        if let Ok(v) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) && v.CurrentIsReadOnly().is_ok_and(|r| r.as_bool()) { return false; }
        if let Ok(r) = p.DocumentRange() && let Ok(v) = r.GetAttributeValue(UIA_IsReadOnlyAttributeId) && let Ok(b) = bool::try_from(&v) { return !b; }
        el.CurrentControlType().is_ok_and(|t| t == UIA_EditControlTypeId)
    }
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } }
}

/// Goes back to the program the text came from and pastes the clipboard over the selection. False: that program
/// didn't come to the front, so nothing was typed anywhere.
pub fn paste_into(s: Source) -> bool {
    let h = HWND(s.hwnd as _);
    unsafe {
        if !IsWindow(Some(h)).as_bool() { return false; }
        let _ = SetForegroundWindow(h);
        let t = Instant::now();
        let held = || [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| GetAsyncKeyState(k.0 as i32) < 0);
        while GetForegroundWindow() != h || held() {
            if t.elapsed() > Duration::from_millis(1500) { return false; }
            std::thread::sleep(Duration::from_millis(15));
        }
        std::thread::sleep(Duration::from_millis(60)); // the program puts the focus back into its text box
        let keys = [key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)];
        SendInput(&keys, size_of::<INPUT>() as i32) == keys.len() as u32
    }
}
