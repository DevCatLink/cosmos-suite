//! The text box that has the keyboard focus: read it, find where a word is on screen, replace a word.
//!
//! Two ways in: classic Win32 edit boxes through their own messages, everything else (browsers,
//! Word, Notepad, WinUI, Electron, WebView2) through UI Automation's text pattern. Keys are never
//! watched. Only a focused box that can be edited counts, so pages, chats and messages that are just
//! shown are never read; password boxes and address bars are left out.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::{EM_GETPASSWORDCHAR, EM_GETSEL, EM_LINEINDEX, EM_POSFROMCHAR, EM_REPLACESEL, EM_SETSEL};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, PWSTR};

/// Longest text read in one go; bigger documents are checked around the caret.
const WHOLE: usize = 6000;
const AROUND: usize = 2500;

pub struct Text {
    pub text: String,
    /// Caret position in characters, if the box says.
    pub caret: Option<usize>,
    /// The text is a cut-out: its first and last sentence may be incomplete.
    pub cut: (bool, bool),
}

pub trait Field {
    fn read(&self) -> Option<Text>;
    /// Screen rectangles of `len` characters from `start` in the text that was read last.
    fn rects(&self, key: usize, start: usize, len: usize, word: &str) -> Vec<RECT>;
    /// Forget cached places (the text or the marks changed).
    fn reset(&self);
    fn bounds(&self) -> RECT;
    /// Replace the word if it is still there. False: nothing was changed.
    fn replace(&self, start: usize, word: &str, fix: &str) -> bool;
    /// Tells one box from another.
    fn id(&self) -> Vec<i32>;
    #[cfg(feature = "probe")]
    fn select_only(&self, _start: usize, _word: &str) -> bool { false }
}

pub struct Target { pub field: Box<dyn Field>, pub root: HWND, pub exe: String, pub dpi: u32 }

pub fn exe_name(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() { return None; }
        exe_of(pid)
    }
}
fn exe_of(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..n as usize])).and_then(|p| p.rsplit('\\').next().map(String::from))
    }
}

/// The window with the keyboard focus inside the active window.
fn focus_of(root: HWND) -> Option<HWND> {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(root, None), &mut g).ok()?; }
    (!g.hwndFocus.is_invalid()).then_some(g.hwndFocus)
}

/// Boxes that were a password box once. "Show password" turns them into plain ones: still secret.
const SECRETS: usize = 200;
thread_local! { static SECRET: RefCell<VecDeque<Vec<i32>>> = const { RefCell::new(VecDeque::new()) }; }
fn remember_secret(id: Vec<i32>) {
    if id.is_empty() { return; }
    SECRET.with_borrow_mut(|s| if !s.contains(&id) { if s.len() >= SECRETS { s.pop_front(); } s.push_back(id); });
}
fn was_secret(id: &[i32]) -> bool { SECRET.with_borrow(|s| s.iter().any(|x| x == id)) }

/// A label or internal name that says the box is for a password, whatever the box itself says.
fn sounds_secret(s: &str) -> bool {
    let s = s.to_lowercase();
    s.chars().count() < 60 && ["password", "passwort", "passwd", "passphrase", "kennwort"].iter().any(|w| s.contains(w))
}

/// Password or read-only edit box? A box that doesn't answer counts as one.
fn classic_secret(h: HWND) -> bool {
    let style = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32;
    let secret = style & ES_PASSWORD as u32 != 0 || ask(h, EM_GETPASSWORDCHAR, 0, 0) != Some(0);
    if secret { remember_secret(classic_id(h)); }
    secret || was_secret(&classic_id(h))
}
fn classic_id(h: HWND) -> Vec<i32> { vec![-1, h.0 as usize as i32] }

/// The focused, editable text box, unless its program is excluded.
pub fn focused(uia: Option<&IUIAutomation>, excluded: impl Fn(&str) -> bool) -> Option<Target> {
    unsafe {
        let root = GetForegroundWindow();
        if root.is_invalid() { return None; }
        let mut exe = exe_name(root)?;
        if excluded(&exe) { return None; }
        let dpi = GetDpiForWindow(root).max(96);
        if let Some(focus) = focus_of(root) {
            let mut b = [0u16; 128];
            let n = GetClassNameW(focus, &mut b) as usize;
            let class = String::from_utf16_lossy(&b[..n]).to_uppercase();
            if class == "EDIT" || (class.starts_with("WINDOWSFORMS10.EDIT")) {
                let style = GetWindowLongW(focus, GWL_STYLE) as u32;
                if style & ES_READONLY as u32 != 0 || classic_secret(focus) { return None; }
                return Some(Target { field: Box::new(EditBox { hwnd: focus, multi: style & ES_MULTILINE as u32 != 0, dpi, base: RefCell::default() }), root, exe, dpi });
            }
        }
        let el = uia?.GetFocusedElement().ok()?;
        let pid = el.CurrentProcessId().ok()? as u32;
        if pid == std::process::id() { return None; }
        if uia_secret(&el) { remember_secret(runtime_id(&el)); return None; }
        if was_secret(&runtime_id(&el)) { return None; }
        // apps in a frame (UWP, WebView2) live in another process than the window: both names count
        if let Some(e) = exe_of(pid) {
            if excluded(&e) { return None; }
            if exe.eq_ignore_ascii_case("ApplicationFrameHost.exe") { exe = e; }
        }
        let class = string(&el.CurrentClassName().unwrap_or_default());
        let auto = string(&el.CurrentAutomationId().unwrap_or_default());
        if sounds_secret(&auto) || sounds_secret(&string(&el.CurrentName().unwrap_or_default())) { return None; }
        if class.contains("Omnibox") || auto == "urlbar-input" { return None; } // address bars
        let pattern: IUIAutomationTextPattern = el.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        if !editable(&el, &pattern) { return None; }
        Some(Target { field: Box::new(UiaBox { el, pattern, base: RefCell::default(), places: RefCell::default() }), root, exe, dpi })
    }
}

/// For examples/probe.rs: a given element, whether or not it has the focus.
#[cfg(feature = "probe")]
pub fn of_element(el: IUIAutomationElement) -> Result<Box<dyn Field>, String> {
    let pattern: IUIAutomationTextPattern = unsafe { el.GetCurrentPatternAs(UIA_TextPatternId) }.map_err(|e| format!("no text pattern: {e}"))?;
    if !editable(&el, &pattern) { return Err("not editable".into()); }
    Ok(Box::new(UiaBox { el, pattern, base: RefCell::default(), places: RefCell::default() }))
}

fn editable(el: &IUIAutomationElement, p: &IUIAutomationTextPattern) -> bool {
    unsafe {
        if let Ok(v) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) && v.CurrentIsReadOnly().is_ok_and(|r| r.as_bool()) { return false; }
        // the text itself knows best: a web page says read-only, a box to write in says it isn't
        if let Ok(r) = p.DocumentRange() && let Ok(v) = r.GetAttributeValue(UIA_IsReadOnlyAttributeId) && let Ok(b) = bool::try_from(&v) { return !b; }
        el.CurrentControlType().is_ok_and(|t| t == UIA_EditControlTypeId)
    }
}

fn string(b: &BSTR) -> String { String::from_utf16_lossy(b) }
fn utf16(s: &str) -> usize { s.encode_utf16().count() }
fn count(s: &str) -> usize { s.chars().count() }
fn part(s: &str, from: usize, to: usize) -> String { s.chars().skip(from).take(to.saturating_sub(from)).collect() }

// ------------------------------------------------------------------------------ classic edit boxes

/// None: the program doesn't answer.
fn ask(h: HWND, m: u32, w: usize, l: isize) -> Option<isize> {
    let mut r = 0usize;
    let ok = unsafe { SendMessageTimeoutW(h, m, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 300, Some(&mut r)) };
    (ok.0 != 0).then_some(r as isize)
}
fn msg(h: HWND, m: u32, w: usize, l: isize) -> isize { ask(h, m, w, l).unwrap_or(0) }

struct EditBox {
    hwnd: HWND,
    multi: bool,
    dpi: u32,
    /// The text read last and where it starts in the box (UTF-16 units, as the box counts).
    base: RefCell<(String, usize)>,
}

impl EditBox {
    fn all(&self) -> Option<Vec<u16>> {
        let n = ask(self.hwnd, WM_GETTEXTLENGTH, 0, 0)?.max(0) as usize;
        if n > 2_000_000 { return None; }
        let mut b = vec![0u16; n + 1];
        let got = ask(self.hwnd, WM_GETTEXT, b.len(), b.as_mut_ptr() as isize)?.max(0) as usize;
        b.truncate(got.min(n));
        Some(b)
    }
    fn selection(&self) -> Option<(usize, usize)> {
        let (mut s, mut e) = (0u32, 0u32);
        ask(self.hwnd, EM_GETSEL, &mut s as *mut _ as usize, &mut e as *mut _ as isize)?;
        Some((s as usize, e as usize))
    }
    /// The box's own position of a character of the text read last.
    fn at(&self, ch: usize) -> usize { let b = self.base.borrow(); b.1 + utf16(&part(&b.0, 0, ch)) }
    fn point(&self, i: usize) -> Option<POINT> {
        let r = msg(self.hwnd, EM_POSFROMCHAR, i, 0);
        if r as i32 == -1 { return None; }
        Some(POINT { x: (r & 0xffff) as u16 as i16 as i32, y: ((r >> 16) & 0xffff) as u16 as i16 as i32 })
    }
    fn line_height(&self) -> i32 {
        if self.multi {
            let second = msg(self.hwnd, EM_LINEINDEX, 1, 0);
            if second > 0 && let (Some(a), Some(b)) = (self.point(0), self.point(second as usize)) && b.y > a.y { return b.y - a.y; }
        }
        (17 * self.dpi / 96) as i32
    }
}

impl Field for EditBox {
    fn read(&self) -> Option<Text> {
        if focus_of(unsafe { GetForegroundWindow() }) != Some(self.hwnd) || classic_secret(self.hwnd) { return None; }
        let all = self.all()?;
        let caret = self.selection()?.1.min(all.len());
        let (from, to) = if all.len() <= WHOLE { (0, all.len()) } else { (caret.saturating_sub(AROUND), (caret + AROUND).min(all.len())) };
        let text = String::from_utf16_lossy(&all[from..to]);
        let c = count(&String::from_utf16_lossy(&all[from..caret]));
        *self.base.borrow_mut() = (text.clone(), from);
        Some(Text { text, caret: Some(c), cut: (from > 0, to < all.len()) })
    }

    fn rects(&self, _: usize, start: usize, len: usize, word: &str) -> Vec<RECT> {
        let (s, e) = (self.at(start), self.at(start + len));
        let Some(a) = self.point(s) else { return vec![] };
        // the position after the word; at the very end there is no character to ask for
        let right = self.point(e).filter(|b| b.y == a.y).map(|b| b.x)
            .or_else(|| self.point(e.saturating_sub(1)).filter(|b| b.y == a.y).map(|b| b.x + (b.x - a.x).max(6) / (utf16(word) as i32 - 1).max(1)));
        let right = right.unwrap_or(a.x + (8 * self.dpi / 96) as i32);
        let h = self.line_height();
        let (mut p, mut q) = (POINT { x: a.x, y: a.y }, POINT { x: right.max(a.x + 4), y: a.y + h });
        unsafe { let _ = ClientToScreen(self.hwnd, &mut p); let _ = ClientToScreen(self.hwnd, &mut q); }
        vec![RECT { left: p.x, top: p.y, right: q.x, bottom: q.y }]
    }
    fn reset(&self) {}

    fn bounds(&self) -> RECT {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
            let mut p = POINT::default();
            let _ = ClientToScreen(self.hwnd, &mut p);
            RECT { left: p.x, top: p.y, right: p.x + r.right, bottom: p.y + r.bottom }
        }
    }

    fn replace(&self, start: usize, word: &str, fix: &str) -> bool {
        let (s, n) = (self.at(start), utf16(word));
        if unsafe { GetWindowLongW(self.hwnd, GWL_STYLE) } as u32 & ES_READONLY as u32 != 0 { return false; }
        let (Some(all), Some((from, old))) = (self.all(), self.selection()) else { return false };
        if all.get(s..s + n).is_none_or(|w| String::from_utf16_lossy(w) != word) { return false; }
        msg(self.hwnd, EM_SETSEL, s, (s + n) as isize);
        // a busy program may not have done it: the correction would land at the caret
        if self.selection() != Some((s, s + n)) { msg(self.hwnd, EM_SETSEL, from, old as isize); return false; }
        let wide: Vec<u16> = fix.encode_utf16().chain([0]).collect();
        msg(self.hwnd, EM_REPLACESEL, 1, wide.as_ptr() as isize); // 1: Ctrl+Z takes it back
        let caret = if old >= s + n { old + wide.len() - 1 - n } else if old <= s { old } else { s + wide.len() - 1 };
        msg(self.hwnd, EM_SETSEL, caret, caret as isize);
        true
    }

    fn id(&self) -> Vec<i32> { classic_id(self.hwnd) }
}

// ------------------------------------------------------------------------------- UI Automation

struct UiaBox {
    el: IUIAutomationElement,
    pattern: IUIAutomationTextPattern,
    /// The range and text read last.
    base: RefCell<Option<(IUIAutomationTextRange, String)>>,
    /// Ranges of the marks, found once per text.
    places: RefCell<std::collections::HashMap<usize, Option<IUIAutomationTextRange>>>,
}

const START: TextPatternRangeEndpoint = TextPatternRangeEndpoint_Start;
const END: TextPatternRangeEndpoint = TextPatternRangeEndpoint_End;

/// A box that doesn't say whether it hides its text counts as a password box.
fn uia_secret(el: &IUIAutomationElement) -> bool { !unsafe { el.CurrentIsPassword() }.is_ok_and(|p| !p.as_bool()) }

fn runtime_id(el: &IUIAutomationElement) -> Vec<i32> {
    unsafe {
        let Ok(a) = el.GetRuntimeId() else { return vec![] };
        if a.is_null() { return vec![]; }
        let mut p = std::ptr::null_mut();
        let n = SafeArrayGetUBound(a, 1).map_or(0, |u| (u + 1).max(0) as usize);
        let mut v = vec![];
        if SafeArrayAccessData(a, &mut p).is_ok() {
            if n > 0 { v = std::slice::from_raw_parts(p as *const i32, n).to_vec(); }
            let _ = SafeArrayUnaccessData(a);
        }
        let _ = SafeArrayDestroy(a);
        v
    }
}

fn text_of(r: &IUIAutomationTextRange, max: i32) -> Option<String> { unsafe { r.GetText(max).ok().map(|b| string(&b)) } }

impl UiaBox {
    fn has_focus(&self) -> bool { cfg!(feature = "probe") || unsafe { self.el.CurrentHasKeyboardFocus() }.is_ok_and(|f| f.as_bool()) }

    fn selection(&self) -> Option<IUIAutomationTextRange> {
        unsafe { let s = self.pattern.GetSelection().ok()?; if s.Length().ok()? < 1 { return None; } s.GetElement(0).ok() }
    }

    /// The range of `len` characters from `start`. Programs count "characters" differently (UTF-16
    /// units, visible symbols, line breaks), so each end is moved, measured and corrected.
    fn locate(&self, start: usize, len: usize) -> Option<IUIAutomationTextRange> {
        let b = self.base.borrow();
        let (base, _) = b.as_ref()?;
        unsafe {
            let find = |target: usize| -> Option<IUIAutomationTextRange> {
                let r = base.Clone().ok()?;
                r.MoveEndpointByRange(END, base, START).ok()?;
                let mut at = 0usize;
                for _ in 0..6 {
                    if at == target { return Some(r); }
                    r.MoveEndpointByUnit(END, TextUnit_Character, target as i32 - at as i32).ok()?;
                    at = count(&text_of(&r, -1)?);
                }
                (at == target).then_some(r)
            };
            let (a, b) = (find(start)?, find(start + len)?);
            b.MoveEndpointByRange(START, &a, END).ok()?;
            Some(b)
        }
    }
}

impl Field for UiaBox {
    fn read(&self) -> Option<Text> {
        unsafe {
            if !self.has_focus() { return None; }
            if uia_secret(&self.el) { remember_secret(self.id()); return None; }
            let doc = self.pattern.DocumentRange().ok()?;
            let sel = self.selection();
            let mut text = text_of(&doc, WHOLE as i32 + 1)?;
            let mut base = doc.clone();
            let mut cut = (false, false);
            if utf16(&text) > WHOLE {
                let r = sel.as_ref()?.Clone().ok()?;
                r.MoveEndpointByRange(START, &r, END).ok()?;
                r.MoveEndpointByUnit(START, TextUnit_Character, -(AROUND as i32)).ok()?;
                r.MoveEndpointByUnit(END, TextUnit_Character, AROUND as i32).ok()?;
                cut = (r.CompareEndpoints(START, &doc, START).ok()? > 0, r.CompareEndpoints(END, &doc, END).ok()? < 0);
                // a program without single characters moves by bigger pieces, up to the whole document
                text = text_of(&r, 2 * WHOLE as i32 + 1)?;
                if utf16(&text) > 2 * WHOLE { return None; }
                base = r;
            }
            let caret = sel.and_then(|s| {
                let c = base.Clone().ok()?;
                c.MoveEndpointByRange(END, &s, END).ok()?;
                Some(count(&text_of(&c, -1)?))
            });
            *self.base.borrow_mut() = Some((base, text.clone()));
            Some(Text { text, caret, cut })
        }
    }

    fn rects(&self, key: usize, start: usize, len: usize, word: &str) -> Vec<RECT> {
        let mut places = self.places.borrow_mut();
        let place = places.entry(key).or_insert_with(|| self.locate(start, len).filter(|r| text_of(r, -1).as_deref() == Some(word)));
        let Some(r) = place else { return vec![] };
        unsafe {
            let Ok(a) = r.GetBoundingRectangles() else { return vec![] };
            if a.is_null() { return vec![]; }
            let mut out = vec![];
            let mut p = std::ptr::null_mut();
            let n = SafeArrayGetUBound(a, 1).map_or(0, |u| (u + 1).max(0) as usize);
            if n >= 4 && SafeArrayAccessData(a, &mut p).is_ok() {
                for q in std::slice::from_raw_parts(p as *const f64, n).chunks_exact(4) {
                    if q[2] > 0.0 && q[3] > 0.0 && q.iter().all(|v| v.abs() < 1e6) {
                        out.push(RECT { left: q[0] as i32, top: q[1] as i32, right: (q[0] + q[2]).ceil() as i32, bottom: (q[1] + q[3]).ceil() as i32 });
                    }
                }
                let _ = SafeArrayUnaccessData(a);
            }
            let _ = SafeArrayDestroy(a);
            out
        }
    }
    fn reset(&self) { self.places.borrow_mut().clear(); }
    #[cfg(feature = "probe")]
    fn select_only(&self, start: usize, word: &str) -> bool {
        let Some(r) = self.locate(start, count(word)) else { return false };
        unsafe { let _ = r.Select(); }
        std::thread::sleep(Duration::from_millis(150));
        self.selection().and_then(|s| text_of(&s, -1)).as_deref() == Some(word)
    }

    fn bounds(&self) -> RECT { unsafe { self.el.CurrentBoundingRectangle().unwrap_or_default() } }

    fn replace(&self, start: usize, word: &str, fix: &str) -> bool {
        let same = |r: &IUIAutomationTextRange| text_of(r, -1).as_deref() == Some(word);
        // Ctrl, Shift and the like would turn the typed text into commands: wait before touching anything
        for _ in 0..25 { if !keys_held() { break; } std::thread::sleep(Duration::from_millis(20)); }
        // `start` counts in the text read last; in a long document the part that is read moves with the caret
        let Some(before) = self.base.borrow().as_ref().map(|b| b.1.clone()) else { return false };
        let Some(old) = self.read().filter(|t| t.text == before) else { return false };
        let Some(r) = self.locate(start, count(word)).filter(same) else { return false };
        let was = self.selection();
        let window = unsafe { GetForegroundWindow() };
        if unsafe { r.Select() }.is_err() { return false; }
        // type only once the right word is really selected, and only into this box
        let selected = (0..15).any(|_| { std::thread::sleep(Duration::from_millis(20)); self.selection().as_ref().is_some_and(same) });
        let here = || unsafe { GetForegroundWindow() } == window && self.has_focus();
        if !selected || keys_held() || !here() || !type_text(fix) {
            // the word must not stay selected: the next key would replace it
            if let Some(w) = was && here() { unsafe { let _ = w.Select(); } }
            return false;
        }
        // Put the caret back where the writing goes on, but only when the whole correction has
        // arrived: letters still on their way would follow the caret.
        let end = start + count(word);
        if let Some(c) = old.caret.filter(|c| *c > end) {
            let mut last = String::new();
            let done = part(&old.text, 0, start) + fix + &part(&old.text, end, usize::MAX);
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(30));
                let Some(now) = self.read() else { break };
                let Some(at) = now.caret else { break };
                // some programs change blanks along the way, and a cut-out moves: there it counts that nothing changes any more
                let still = now.text != old.text && now.text == last && part(&now.text, 0, at).ends_with(fix);
                if now.text != done && !still { last = now.text; continue; }
                if let Some(r) = self.locate(at + c - end, 0) { unsafe { let _ = r.Select(); } }
                break;
            }
        }
        true
    }

    fn id(&self) -> Vec<i32> { runtime_id(&self.el) }
}

fn keys_held() -> bool { [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0) }

/// Types the correction over the selected word, as text (no key combinations), so undo works in
/// every program. An empty correction deletes the selection.
fn type_text(s: &str) -> bool {
    unsafe {
        let key = |vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS| INPUT { r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
        let mut v = vec![];
        if s.is_empty() { v.extend([key(VK_DELETE, 0, KEYEVENTF_EXTENDEDKEY), key(VK_DELETE, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP)]); }
        for u in s.encode_utf16() { v.extend([key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE), key(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]); }
        SendInput(&v, size_of::<INPUT>() as i32) as usize == v.len()
    }
}

