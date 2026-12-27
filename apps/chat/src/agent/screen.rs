//! The agent's eyes and hands: which windows are open, what is in them, clicking and typing.
//!
//! It sees a window as Windows' accessibility interface describes it: a list of texts, buttons and boxes. A program that
//! says next to nothing there is read from a picture instead (`sight.rs`) and operated with the mouse. Before every
//! click or key press it checks again that the right window is in front.
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_BSTR, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PWSTR};

use super::ask::{BEFORE, OPEN};
use super::rules::{self, Key};
use super::run::Waiter;
use super::sight::{self, Label};

#[derive(Clone, PartialEq, Debug)]
pub struct Win { pub hwnd: isize, pub title: String, pub class: String, pub exe: String, pid: u32 }

impl Win {
    fn h(&self) -> HWND { HWND(self.hwnd as _) }
    /// The program's name for the user: "Notepad" from "notes.txt - Notepad", else the exe's name.
    pub fn program(&self) -> String {
        let last = self.title.rsplit([' ']).next().unwrap_or("");
        let tail = [" - ", " – ", " — "].iter().filter_map(|s| self.title.rsplit_once(s)).map(|x| x.1.trim()).min_by_key(|t| t.len()).unwrap_or("");
        if !tail.is_empty() && tail.chars().count() <= 30 { tail.into() } else if self.title.chars().count() <= 30 && !last.is_empty() { self.title.clone() } else { self.exe.clone() }
    }
    pub fn closed(&self) -> Option<&'static str> { rules::closed_window(&self.class, &self.exe) }
}

fn text_of(f: impl Fn(&mut [u16]) -> i32) -> String {
    let mut b = [0u16; 512];
    let n = f(&mut b).max(0) as usize;
    String::from_utf16_lossy(&b[..n.min(512)])
}

fn exe_of(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if !ok { return String::new(); }
        std::path::Path::new(&String::from_utf16_lossy(&b[..n as usize])).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// Runs as administrator. Windows doesn't let other programs operate such a window.
fn elevated(pid: u32) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true };
        let mut t = Default::default();
        let mut r = true;
        if OpenProcessToken(p, TOKEN_QUERY, &mut t).is_ok() {
            let (mut e, mut n) = (TOKEN_ELEVATION::default(), 0u32);
            r = GetTokenInformation(t, TokenElevation, Some(&mut e as *mut _ as _), size_of::<TOKEN_ELEVATION>() as u32, &mut n).is_err() || e.TokenIsElevated != 0;
            let _ = CloseHandle(t);
        }
        let _ = CloseHandle(p);
        r
    }
}

fn describe(h: HWND) -> Win {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    let title = text_of(|b| unsafe { GetWindowTextW(h, b) });
    let mut exe = exe_of(pid);
    // Windows' own frame around store apps, Settings too: which one it is matters for the rules
    if exe.eq_ignore_ascii_case("ApplicationFrameHost") {
        let mut inner = 0;
        if let Ok(c) = unsafe { FindWindowExW(Some(h), None, windows::core::w!("Windows.UI.Core.CoreWindow"), None) } { unsafe { GetWindowThreadProcessId(c, Some(&mut inner)); } }
        if inner != 0 { exe = exe_of(inner); } else if ["Settings", "Einstellungen"].contains(&title.as_str()) { exe = "SystemSettings".into(); }
    }
    Win { hwnd: h.0 as isize, title, class: text_of(|b| unsafe { GetClassNameW(h, b) }), exe, pid }
}

/// Windows a user would call open: visible, with a title, not part of the desktop, and not ours. Frontmost first.
pub fn windows() -> Vec<Win> {
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> BOOL { unsafe { (*(p.0 as *mut Vec<HWND>)).push(h); } true.into() }
    let mut all: Vec<HWND> = Vec::new();
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize)); }
    const SHELL: [&str; 7] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow", "XamlExplorerHostIslandWindow", "TopLevelWindowForOverflowXamlIsland"];
    let me = std::process::id();
    all.into_iter().filter(|&h| unsafe {
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        IsWindowVisible(h).as_bool() && cloaked == 0 && !ex.contains(WS_EX_TOOLWINDOW) && GetWindowTextLengthW(h) > 0
            && (GetWindow(h, GW_OWNER).map_or(true, |o| o.is_invalid()) || ex.contains(WS_EX_APPWINDOW))
    }).map(describe).filter(|w| w.pid != me && !SHELL.contains(&w.class.as_str()) && !w.class.starts_with("GalaxyStudio.Taskbar") && !w.class.starts_with("GalaxyStudio.Shell") && w.class != "GalaxyStudio.AI").collect()
}

fn root(h: HWND) -> HWND { unsafe { GetAncestor(h, GA_ROOT) } }

/// The window in front, unless it is ours or part of the desktop. A dialog counts as its own window.
fn front() -> Option<Win> {
    let mut h = unsafe { GetForegroundWindow() };
    // the user asks in our small window about the one they were in before
    if OPEN.load(Relaxed) { h = HWND(BEFORE.load(Relaxed) as _); }
    if h.is_invalid() || !unsafe { IsWindowVisible(h) }.as_bool() { return None; }
    let w = describe(h);
    (w.pid != std::process::id() && !matches!(w.class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") && !w.class.starts_with("GalaxyStudio.Taskbar") && !w.class.starts_with("GalaxyStudio.Shell") && w.class != "GalaxyStudio.AI").then_some(w)
}

/// Brings a window to the front. False: Windows or the program refused.
pub fn to_front(w: &Win) -> bool {
    let ok = bring(w);
    // our small window closes as soon as another one is in front; it must not lie over what is clicked next
    let t = Instant::now();
    while ok && OPEN.load(Relaxed) && t.elapsed() < Duration::from_millis(500) { std::thread::sleep(Duration::from_millis(10)); }
    ok
}

pub fn front_by_handle(h: HWND) -> bool { to_front(&describe(h)) }

fn bring(w: &Win) -> bool {
    let h = w.h();
    unsafe {
        if !IsWindow(Some(h)).as_bool() { return false; }
        if IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); }
        // a program may only change the window in front if the last input was its own: a mouse move by zero counts
        let nothing = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } } };
        for round in 0..3 {
            if round > 0 { SendInput(&[nothing], size_of::<INPUT>() as i32); }
            let _ = SetForegroundWindow(h);
            let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(400) {
                let f = GetForegroundWindow();
                // a dialog of that window may take the front instead
                if f == h || !f.is_invalid() && GetWindow(f, GW_OWNER).is_ok_and(|o| o == h) { return true; }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
    false
}

pub fn close(w: &Win) { unsafe { let _ = PostMessageW(Some(w.h()), WM_CLOSE, Default::default(), Default::default()); } }
pub fn is_open(w: &Win) -> bool { unsafe { IsWindow(Some(w.h())).as_bool() && IsWindowVisible(w.h()).as_bool() } }

/// Where an item comes from: Windows' description of the window, or a picture of it.
enum Source { Told(IUIAutomationElement), Seen(Label) }

pub struct Item { from: Source, pub kind: &'static str, pub name: String, value: String, state: &'static str, pub password: bool, editable: bool, rect: RECT }

impl Item {
    pub fn seen(&self) -> bool { matches!(self.from, Source::Seen(_)) }
    pub fn value(&self) -> &str { &self.value }
    fn line(&self, n: usize) -> String {
        let mut s = format!("{n} {}", self.kind);
        if !self.name.is_empty() { s.push_str(&format!(" \"{}\"", self.name)); }
        if self.password { s.push_str(", only the user may fill this in"); }
        else if !self.value.is_empty() { s.push_str(&format!(", contains \"{}\"", self.value)); }
        else if self.editable { s.push_str(", empty"); }
        s.push_str(self.state);
        s
    }
    /// For the user: `"Send"` or `the text box "Message"`.
    pub fn shown(&self) -> String {
        let n: String = self.name.chars().take(80).collect();
        match (n.is_empty(), self.kind) { (true, k) => format!("a {k}"), (false, "text box") => format!("the box “{n}”"), _ => format!("“{n}”") }
    }
}

pub struct Eyes { uia: IUIAutomation, cache: IUIAutomationCacheRequest, all: IUIAutomationCondition }

/// One reading of a window. The numbers the model uses are positions in `items` + 1.
pub struct Reading { pub win: Win, pub items: Vec<Item>, pub text: String, pub seen: bool }

fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = if c.is_whitespace() || c.is_control() { ' ' } else { c };
        // invisible characters can hide text from the user that the model would still read
        if matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}' | '\u{E000}'..='\u{F8FF}') { continue; }
        if c == ' ' && out.ends_with(' ') { continue; }
        out.push(c);
    }
    let out = out.trim().replace('"', "'");
    if out.chars().count() > max { let mut t: String = out.chars().take(max).collect(); t.push('…'); t } else { out }
}

/// The values inside a VARIANT, None for another type (many programs answer only part of the questions).
fn as_bool(v: &VARIANT) -> Option<bool> { unsafe { let v = &v.Anonymous.Anonymous; (v.vt == VT_BOOL).then(|| v.Anonymous.boolVal.as_bool()) } }
fn as_int(v: &VARIANT) -> Option<i32> { unsafe { let v = &v.Anonymous.Anonymous; (v.vt == VT_I4).then(|| v.Anonymous.lVal) } }
fn as_text(v: &VARIANT) -> Option<String> { unsafe { let v = &v.Anonymous.Anonymous; (v.vt == VT_BSTR).then(|| v.Anonymous.bstrVal.to_string()) } }

/// Of an element that was just fetched. No answer counts as a password box.
fn password_now(el: &IUIAutomationElement) -> bool { unsafe { el.GetCachedPropertyValueEx(UIA_IsPasswordPropertyId, false) }.ok().and_then(|v| as_bool(&v)).unwrap_or(true) }

#[allow(non_upper_case_globals)]
fn kind(t: UIA_CONTROLTYPE_ID) -> Option<&'static str> {
    Some(match t {
        UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => "button",
        UIA_EditControlTypeId => "text box",
        UIA_DocumentControlTypeId => "text",
        UIA_TextControlTypeId => "text",
        UIA_HyperlinkControlTypeId => "link",
        UIA_CheckBoxControlTypeId => "check box",
        UIA_RadioButtonControlTypeId => "option",
        UIA_ComboBoxControlTypeId => "choice",
        UIA_ListItemControlTypeId | UIA_DataItemControlTypeId => "list item",
        UIA_TreeItemControlTypeId => "tree item",
        UIA_TabItemControlTypeId => "tab",
        UIA_MenuItemControlTypeId => "menu item",
        UIA_SliderControlTypeId | UIA_SpinnerControlTypeId => "slider",
        UIA_HeaderItemControlTypeId => "column",
        UIA_ProgressBarControlTypeId => "progress",
        _ => return None,
    })
}

const MAX_ITEMS: usize = 90;
const MAX_TEXT: usize = 5200;
/// A window with fewer items than this is also looked at as a picture.
const FEW: usize = 6;
const MAX_SEEN: usize = 130;

impl Eyes {
    /// COM must be started on this thread.
    pub fn new() -> Option<Eyes> {
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)).ok()?;
            // a program that hangs must not hang the agent
            if let Ok(u2) = uia.cast::<IUIAutomation2>() { let _ = u2.SetConnectionTimeout(2000); let _ = u2.SetTransactionTimeout(4000); }
            let cache = uia.CreateCacheRequest().ok()?;
            for p in [UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_IsOffscreenPropertyId, UIA_IsEnabledPropertyId, UIA_IsPasswordPropertyId, UIA_BoundingRectanglePropertyId, UIA_HelpTextPropertyId, UIA_ProcessIdPropertyId, UIA_ClassNamePropertyId] {
                cache.AddProperty(p).ok()?;
            }
            // only part of newer Windows versions, or answered by few programs: never a reason to fail
            for p in [UIA_ValueValuePropertyId, UIA_ValueIsReadOnlyPropertyId, UIA_ToggleToggleStatePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_IsKeyboardFocusablePropertyId] { let _ = cache.AddProperty(p); }
            let all = uia.ControlViewCondition().ok()?;
            Some(Eyes { uia, cache, all })
        }
    }

    /// `last`: the window the agent worked in, for when our own window is in front.
    pub fn target(&self, last: Option<&Win>) -> Option<Win> {
        front().or_else(|| last.filter(|w| is_open(w)).map(|w| describe(w.h()))).or_else(|| windows().into_iter().find(|w| !unsafe { IsIconic(w.h()) }.as_bool()))
    }

    /// What has the keyboard in this window. None: the program doesn't say, or another window has it.
    pub fn focus(&self, w: &Win) -> Option<Item> {
        unsafe {
            let el = self.uia.GetFocusedElementBuildCache(&self.cache).ok()?;
            if GetForegroundWindow() != w.h() { return None; }
            match self.item(&el, "") { Found::Item(i) => Some(*i), _ => None }
        }
    }

    pub fn read(&self, win: &Win, wait: &Waiter) -> Result<Reading, String> {
        if let Some(why) = win.closed() { return Err(why.into()); }
        if elevated(win.pid) && !elevated(std::process::id()) { return Err(format!("\"{}\" runs as administrator. Windows doesn't let other programs read or operate it. The user has to do this part.", clean(&win.title, 80))); }
        let mut r = self.read_once(win)?;
        // browsers and apps built on them describe their page only after the first question
        for _ in 0..3 {
            let web = win.class.starts_with("Chrome_") || win.class.starts_with("Mozilla") || sight::has_web(win.h());
            if r.items.len() >= 12 || !(web || r.items.is_empty()) { break; }
            if !web && let Some(p) = seen(win) { return Ok(p); }
            if !wait.sleep(500) { break; }
            r = self.read_once(win)?;
        }
        // a small dialog has few items too: the picture only counts if it shows clearly more
        if r.items.len() < FEW && let Some(p) = seen(win) && p.items.len() > r.items.len() * 2 + 2 { return Ok(p); }
        Ok(r)
    }

    fn read_once(&self, win: &Win) -> Result<Reading, String> {
        let gone = |_e: windows::core::Error| { #[cfg(test)] eprintln!("{_e}"); format!("The window \"{}\" doesn't answer.", clean(&win.title, 80)) };
        let start = Instant::now();
        let top = unsafe { self.uia.ElementFromHandle(win.h()) }.map_err(gone)?;
        let mut items: Vec<Item> = Vec::new();
        let mut visited = 0;
        let mut left_out = false;
        // depth first, so that things that belong together stay together
        let mut stack = vec![(top, String::new(), 0u32)];
        while let Some((el, above, depth)) = stack.pop() {
            visited += 1;
            if visited > 2500 || items.len() >= MAX_ITEMS || start.elapsed() > Duration::from_secs(5) { left_out = true; break; }
            let mut name = above.clone();
            if depth > 0 {
                match self.item(&el, &above) {
                    Found::Private => return Err("Chats with Claude are private: this window is neither read nor operated.".into()),
                    Found::Hidden => continue,
                    Found::Nothing(n) => if !n.is_empty() { name = n; },
                    Found::Item(it) => { name = it.name.clone(); items.push(*it); }
                }
            }
            if depth > 40 { continue; }
            let Ok(kids) = (unsafe { el.FindAllBuildCache(TreeScope_Children, &self.all, &self.cache) }) else { continue };
            let n = unsafe { kids.Length() }.unwrap_or(0);
            if n > 400 { left_out = true; }
            for i in (0..n.min(400)).rev() { if let Ok(k) = unsafe { kids.GetElement(i) } { stack.push((k, name.clone(), depth + 1)); } }
        }
        let mut text = format!("Window: {}\n", clean(&win.title, 120));
        let mut shown = 0;
        for (i, it) in items.iter().enumerate() {
            let l = it.line(i + 1);
            if text.chars().count() + l.chars().count() > MAX_TEXT { left_out = true; break; }
            text.push_str(&l);
            text.push('\n');
            shown = i + 1;
        }
        items.truncate(shown);
        if items.is_empty() { text.push_str("(This program doesn't say what is in its window. It can only be used with press_keys.)"); }
        else if left_out { text.push_str("(There is more. Scroll down to read on.)"); }
        Ok(Reading { win: win.clone(), items, text: text.trim_end().into(), seen: false })
    }

    fn item(&self, el: &IUIAutomationElement, above: &str) -> Found {
        unsafe {
            let prop = |id| el.GetCachedPropertyValueEx(id, true).ok();
            let is = |id| prop(id).and_then(|v| as_bool(&v));
            if is(UIA_IsOffscreenPropertyId) == Some(true) { return Found::Hidden; }
            let t = el.CachedControlType().unwrap_or_default();
            // minimize, maximize and close: there are tools for that
            if t == UIA_TitleBarControlTypeId { return Found::Hidden; }
            let mut name = clean(&el.CachedName().unwrap_or_default().to_string(), 160);
            // a box that doesn't say counts as a password box
            let password = el.GetCachedPropertyValueEx(UIA_IsPasswordPropertyId, false).ok().and_then(|v| as_bool(&v)).unwrap_or(t == UIA_EditControlTypeId);
            let text = |id| prop(id).and_then(|v| as_text(&v)).unwrap_or_default();
            let raw = if password { String::new() } else { text(UIA_ValueValuePropertyId) };
            if t == UIA_DocumentControlTypeId && crate::util::url_host(&raw).is_some_and(|h| h == "claude.ai" || h.ends_with(".claude.ai")) { return Found::Private; }
            let Some(mut k) = kind(t) else { return Found::Nothing(name) };
            let read_only = is(UIA_ValueIsReadOnlyPropertyId).unwrap_or(true);
            let mut value = String::new();
            let mut editable = false;
            if t == UIA_EditControlTypeId || t == UIA_DocumentControlTypeId {
                editable = !password && !read_only;
                value = if t == UIA_DocumentControlTypeId && !editable { String::new() } else { clean(&raw, 400) };
                if value.is_empty() && !password && let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) && let Ok(r) = p.DocumentRange() {
                    if r.GetAttributeValue(UIA_IsReadOnlyAttributeId).ok().and_then(|v| as_bool(&v)) == Some(false) { editable = true; }
                    // a web page is a document too, but its parts follow by themselves
                    if editable && let Ok(s) = r.GetText(1600) { value = clean(&s.to_string(), 1500); }
                }
                // editors of older programs don't say whether they can be written to
                if t == UIA_EditControlTypeId && !password && is(UIA_ValueIsReadOnlyPropertyId).is_none() { editable = true; }
                if t == UIA_DocumentControlTypeId && !editable { return Found::Nothing(name); }
                k = if editable || password { "text box" } else { "text" };
                if password { k = "password box"; }
                if k == "text" && name.is_empty() { std::mem::swap(&mut name, &mut value); }
            } else if matches!(k, "choice" | "slider" | "progress" | "list item") { value = clean(&raw, 120); if value == name { value.clear(); } }
            if name.is_empty() && !editable && !password { name = clean(&el.CachedHelpText().unwrap_or_default().to_string(), 100); }
            // the text on a button is a part of its own, and so are unnamed decorations
            if k == "text" && (name.is_empty() && value.is_empty() || name == above) { return Found::Nothing(name); }
            if name.is_empty() && value.is_empty() && !editable && !password && !matches!(k, "check box" | "choice" | "slider") { return Found::Nothing(name); }
            let int = |id| prop(id).and_then(|v| as_int(&v));
            let mut state = match k {
                "check box" => match int(UIA_ToggleToggleStatePropertyId) { Some(1) => ", on", Some(0) => ", off", _ => "" },
                "option" | "tab" | "list item" | "tree item" if is(UIA_SelectionItemIsSelectedPropertyId) == Some(true) => ", selected",
                _ => "",
            };
            if is(UIA_IsEnabledPropertyId) == Some(false) { state = ", greyed out"; }
            Found::Item(Box::new(Item { from: Source::Told(el.clone()), kind: k, name, value, state, password, editable, rect: el.CachedBoundingRectangle().unwrap_or_default() }))
        }
    }

    /// The item still is what the model saw. Pages change while it thinks, and the wrong button must not be hit.
    fn same(&self, r: &Reading, it: &Item) -> bool {
        let el = match &it.from { Source::Told(el) => el, Source::Seen(l) => return sight::still_there(r.win.h(), l) };
        unsafe { el.CurrentName() }.is_ok_and(|n| { let n = clean(&n.to_string(), 160); n == it.name || n.is_empty() || it.kind == "text box" })
    }

    pub fn click(&self, r: &Reading, it: &Item) -> Result<(), String> {
        if !self.same(r, it) { return Err("The window has changed. Call read_window again.".into()); }
        if it.state == ", greyed out" { return Err("This item is greyed out, it can't be clicked now.".into()); }
        if !to_front(&r.win) { return Err("The window can't be brought to the front.".into()); }
        let el = match &it.from { Source::Told(el) => el, Source::Seen(l) => return press_mouse(&r.win, middle(&r.win, l)) };
        unsafe {
            if matches!(it.kind, "button" | "link" | "menu item" | "check box" | "option" | "tab" | "choice") {
                // `Invoke` may wait for a dialog it opened; the time limit then ends the wait, but the click has happened
                if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) && p.Invoke().map_or_else(|e| e.code().0 as u32 == 0x8013_1505, |_| true) { return Ok(()); }
                if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) && p.Toggle().is_ok() { return Ok(()); }
                if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) && p.Select().is_ok() { return Ok(()); }
                if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                    let open = p.CurrentExpandCollapseState().is_ok_and(|s| s == ExpandCollapseState_Expanded);
                    if if open { p.Collapse() } else { p.Expand() }.is_ok() { return Ok(()); }
                }
            }
            self.mouse(r, it, el)
        }
    }

    fn mouse(&self, r: &Reading, it: &Item, el: &IUIAutomationElement) -> Result<(), String> {
        unsafe {
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) { let _ = p.ScrollIntoView(); std::thread::sleep(Duration::from_millis(120)); }
            let mut at = POINT::default();
            if !el.GetClickablePoint(&mut at).is_ok_and(|b| b.as_bool()) {
                let b = el.CurrentBoundingRectangle().unwrap_or(it.rect);
                if b.right <= b.left || b.bottom <= b.top { return Err("This item has no place on the screen. Scroll to it first.".into()); }
                at = POINT { x: (b.left + b.right) / 2, y: (b.top + b.bottom) / 2 };
            }
            press_mouse(&r.win, at)
        }
    }

    /// Puts the cursor into a box and types. A box with one line is replaced, a longer text is continued at its end.
    pub fn type_text(&self, r: &Reading, it: &Item, text: &str, wait: &Waiter) -> Result<(), String> {
        if it.password { return Err("Passwords are only typed by the user.".into()); }
        if !self.same(r, it) { return Err("The window has changed. Call read_window again.".into()); }
        if !to_front(&r.win) { return Err("The window can't be brought to the front.".into()); }
        let el = match &it.from { Source::Told(el) => el, Source::Seen(l) => return self.type_seen(r, l, text, wait) };
        if it.editable && unsafe { el.SetFocus() }.is_err() { self.mouse(r, it, el)?; }
        if !wait.sleep(120) { return Err("Stopped.".into()); }
        // the focus decides where the letters go
        let f = unsafe { self.uia.GetFocusedElementBuildCache(&self.cache) }.map_err(|_| "Nothing in this window takes text now.")?;
        if password_now(&f) { return Err("The cursor is in a password box. Passwords are only typed by the user.".into()); }
        if it.editable && !it.value.is_empty() {
            let long = it.value.chars().count() >= 400 || unsafe { el.CurrentControlType() }.is_ok_and(|t| t == UIA_DocumentControlTypeId) || it.rect.bottom - it.rect.top > 160;
            self.press(&r.win, &[Key::Ctrl, Key::Code(if long { VK_END.0 } else { VK_A.0 })])?;
        }
        self.letters(&r.win, text, false, wait)
    }

    /// In a window that was read from a picture. Letters outside a text box would be shortcuts there, so the pointer has
    /// to turn into the text cursor first: on the text itself, to its right or below it.
    fn type_seen(&self, r: &Reading, l: &Label, text: &str, wait: &Waiter) -> Result<(), String> {
        if r.items.iter().any(|i| rules::secret_label(&i.name)) { return Err("This window asks for a password or PIN. The user has to type here.".into()); }
        let high = (l.rect.bottom - l.rect.top).max(10);
        let m = middle(&r.win, l);
        let right = m.x + (l.rect.right - l.rect.left) / 2;
        let inside = |p: &POINT| unsafe { root(WindowFromPoint(*p)) } == r.win.h();
        let over = |p: &POINT| { if !inside(p) || !move_mouse(*p) || !wait.sleep(130) { return false; } text_cursor() };
        let spots = [m, POINT { x: right + high, ..m }, POINT { x: right + 4 * high, ..m }, POINT { x: right + 9 * high, ..m }, POINT { y: m.y + high * 17 / 10, ..m }, POINT { y: m.y + high * 27 / 10, ..m }];
        let Some(at) = spots.into_iter().find(|p| over(p)) else {
            return Err(if wait.stopped() { "Stopped.".into() } else { "There is no text box at this item. Click what opens it first, or choose another item.".to_string() });
        };
        // more than one line: what is there must stay
        let long = [1, -1].iter().any(|s| [12, 24].iter().all(|d| over(&POINT { y: at.y + s * high * d / 10, ..at })));
        press_mouse(&r.win, at)?;
        if !wait.sleep(150) { return Err("Stopped.".into()); }
        let f = unsafe { self.uia.GetFocusedElementBuildCache(&self.cache) }.map_err(|_| "Nothing in this window takes text now.")?;
        if password_now(&f) { return Err("The cursor is in a password box. Passwords are only typed by the user.".into()); }
        self.press(&r.win, &[Key::Ctrl, Key::Code(if long { VK_END.0 } else { VK_A.0 })])?;
        // programs that draw everything themselves can lose letters that come all at once
        self.letters(&r.win, text, true, wait)
    }

    fn letters(&self, win: &Win, text: &str, one_by_one: bool, wait: &Waiter) -> Result<(), String> {
        // in small steps, so that Stop works in the middle and nothing lands in a window that suddenly comes up
        let chars: Vec<char> = text.replace("\r\n", "\n").chars().collect();
        for part in chars.chunks(if one_by_one { 1 } else { 24 }) {
            if wait.stopped() { return Err("Stopped.".into()); }
            self.in_front(win)?;
            let mut keys = Vec::new();
            for c in part {
                match c {
                    '\n' => keys.extend([vk(VK_RETURN, false), vk(VK_RETURN, true)]),
                    '\t' => keys.extend([vk(VK_TAB, false), vk(VK_TAB, true)]),
                    c if c.is_control() => {}
                    c if one_by_one && let Some((k, shift)) = real_key(*c) => {
                        if shift { keys.push(vk(VK_SHIFT, false)); }
                        keys.extend([vk(k, false), vk(k, true)]);
                        if shift { keys.push(vk(VK_SHIFT, true)); }
                    }
                    c => for u in c.encode_utf16(&mut [0; 2]) { keys.extend([unicode(*u, false), unicode(*u, true)]); }
                }
            }
            if !keys.is_empty() && unsafe { SendInput(&keys, size_of::<INPUT>() as i32) } as usize != keys.len() { return Err("Windows didn't let the text through.".into()); }
            if !wait.sleep(15) { return Err("Stopped.".into()); }
        }
        Ok(())
    }

    fn in_front(&self, w: &Win) -> Result<(), String> {
        let f = unsafe { GetForegroundWindow() };
        if f == w.h() || !f.is_invalid() && unsafe { GetWindow(f, GW_OWNER) }.is_ok_and(|o| o == w.h()) { Ok(()) } else { Err("Another window came to the front, so nothing more was typed.".into()) }
    }

    pub fn press(&self, w: &Win, keys: &[Key]) -> Result<(), String> {
        if OPEN.load(Relaxed) { to_front(w); }
        self.in_front(w)?;
        // a password box: even single letters are the user's business
        if keys.len() == 1 && matches!(keys[0], Key::Code(c) if (0x30..=0x5A).contains(&c)) && unsafe { self.uia.GetFocusedElementBuildCache(&self.cache) }.map_or(true, |f| password_now(&f)) { return Err("Passwords are only typed by the user.".into()); }
        let code = |k: &Key| match k { Key::Ctrl => VK_CONTROL, Key::Shift => VK_SHIFT, Key::Alt => VK_MENU, Key::Code(c) => VIRTUAL_KEY(*c) };
        let seq: Vec<INPUT> = keys.iter().map(|k| vk(code(k), false)).chain(keys.iter().rev().map(|k| vk(code(k), true))).collect();
        if unsafe { SendInput(&seq, size_of::<INPUT>() as i32) } as usize == seq.len() { Ok(()) } else { Err("Windows didn't let the keys through.".into()) }
    }

    pub fn scroll(&self, w: &Win, down: bool, seen: bool) -> Result<(), String> {
        if !to_front(w) { return Err("The window can't be brought to the front.".into()); }
        if seen {
            let mut r = RECT::default();
            let _ = unsafe { GetWindowRect(w.h(), &mut r) };
            let at = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
            if !free(w, at) { return Err("Another window covers this one.".into()); }
            return if move_mouse(at) && wheel(if down { -4 } else { 4 }) { Ok(()) } else { Err("Windows didn't let the scrolling through.".into()) };
        }
        unsafe {
            // the largest part of the window that can scroll
            if let Ok(c) = self.uia.CreatePropertyCondition(UIA_ScrollVerticallyScrollablePropertyId, &VARIANT::from(true))
                && let Ok(top) = self.uia.ElementFromHandle(w.h()) && let Ok(list) = top.FindAll(TreeScope_Subtree, &c) {
                let mut best: Option<(i64, IUIAutomationElement)> = None;
                for i in 0..list.Length().unwrap_or(0).min(40) {
                    let Ok(e) = list.GetElement(i) else { continue };
                    if e.CurrentIsOffscreen().map_or(true, |o| o.as_bool()) { continue; }
                    let b = e.CurrentBoundingRectangle().unwrap_or_default();
                    let size = (b.right - b.left) as i64 * (b.bottom - b.top) as i64;
                    if best.as_ref().is_none_or(|x| size > x.0) { best = Some((size, e)); }
                }
                if let Some((_, e)) = best && let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId) {
                    let at = p.CurrentVerticalScrollPercent().unwrap_or(-1.0);
                    if down && at >= 99.9 || !down && (0.0..=0.01).contains(&at) { return Err(format!("This is already the {}.", if down { "end" } else { "beginning" })); }
                    if p.Scroll(ScrollAmount_NoAmount, if down { ScrollAmount_LargeIncrement } else { ScrollAmount_LargeDecrement }).is_ok() { return Ok(()); }
                }
            }
        }
        self.press(w, &[Key::Code(if down { VK_NEXT.0 } else { VK_PRIOR.0 })])
    }
}

/// The window's texts, read from a picture.
fn seen(win: &Win) -> Option<Reading> {
    if !sight::allowed(win.h(), &win.class, &win.exe) { return None; }
    let rows = sight::look(win.h())?;
    let mut text = format!("Window: {}\n(What the window shows, row by row, read from a picture. To press a button or open something, click its text by the number. If one fits what the user wants, click it and do not ask. Buttons without text are missing here.)\n", clean(&win.title, 120));
    let mut items = Vec::new();
    for row in rows {
        let mut line = Vec::new();
        for l in row {
            let name = clean(&l.text, 160);
            if name.is_empty() { continue; }
            line.push(format!("{} \"{name}\"", items.len() + 1));
            items.push(Item { rect: l.rect, from: Source::Seen(l), kind: "label", name, value: String::new(), state: "", password: false, editable: false });
        }
        if line.is_empty() { continue; }
        text.push_str(&line.join(" | "));
        text.push('\n');
        if items.len() >= MAX_SEEN || text.chars().count() > MAX_TEXT { text.push_str("(There is more further down.)"); break; }
    }
    (!items.is_empty()).then(|| Reading { win: win.clone(), items, text: text.trim_end().into(), seen: true })
}

fn middle(w: &Win, l: &Label) -> POINT {
    let mut r = RECT::default();
    unsafe { let _ = GetWindowRect(w.h(), &mut r); }
    POINT { x: r.left + (l.rect.left + l.rect.right) / 2, y: r.top + (l.rect.top + l.rect.bottom) / 2 }
}

/// Something else may lie on top of the window there, even our own panel.
fn free(w: &Win, at: POINT) -> bool { unsafe { let there = root(WindowFromPoint(at)); there == w.h() || GetWindow(there, GW_OWNER).is_ok_and(|o| o == w.h()) } }

fn mouse_event(at: POINT, f: MOUSE_EVENT_FLAGS) -> bool {
    unsafe {
        let (x0, y0, w, h) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2), GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2));
        let ev = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT {
            dx: ((at.x - x0) as i64 * 65536 / w as i64 + 1) as i32, dy: ((at.y - y0) as i64 * 65536 / h as i64 + 1) as i32,
            dwFlags: f | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE, ..Default::default() } } };
        SendInput(&[ev], size_of::<INPUT>() as i32) == 1
    }
}
fn move_mouse(at: POINT) -> bool { mouse_event(at, MOUSE_EVENT_FLAGS(0)) }
fn wheel(steps: i32) -> bool {
    let ev = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { mouseData: (steps * 120) as u32, dwFlags: MOUSEEVENTF_WHEEL, ..Default::default() } } };
    unsafe { SendInput(&[ev], size_of::<INPUT>() as i32) == 1 }
}

fn press_mouse(w: &Win, at: POINT) -> Result<(), String> {
    let t = Instant::now(); // the window may still be on its way to the front
    while !free(w, at) && t.elapsed() < Duration::from_millis(500) { std::thread::sleep(Duration::from_millis(20)); }
    if !free(w, at) { return Err("Another window covers this item. Scroll, or bring the window to the front.".into()); }
    // programs that draw everything themselves notice what is under the pointer only with their next picture
    let ok = move_mouse(at) && { std::thread::sleep(Duration::from_millis(50)); mouse_event(at, MOUSEEVENTF_LEFTDOWN) } && { std::thread::sleep(Duration::from_millis(30)); mouse_event(at, MOUSEEVENTF_LEFTUP) };
    if ok { Ok(()) } else { Err("Windows didn't let the click through.".into()) }
}

/// The pointer is the text cursor: there is a text box under it.
fn text_cursor() -> bool {
    unsafe {
        let mut c = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        GetCursorInfo(&mut c).is_ok() && LoadCursorW(None, IDC_IBEAM).is_ok_and(|i| i == c.hCursor)
    }
}

enum Found { Private, Hidden, Nothing(String), Item(Box<Item>) }

fn vk(k: VIRTUAL_KEY, up: bool) -> INPUT {
    let extended = matches!(k, VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_DELETE | VK_INSERT);
    let mut f = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if extended { f |= KEYEVENTF_EXTENDEDKEY; }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, wScan: unsafe { MapVirtualKeyW(k.0 as u32, MAPVK_VK_TO_VSC) } as u16, dwFlags: f, ..Default::default() } } }
}
/// The key a plain letter or digit is on. Some programs only understand real keys.
fn real_key(c: char) -> Option<(VIRTUAL_KEY, bool)> {
    unsafe {
        if !(c.is_ascii_alphanumeric() || c == ' ') || GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 { return None; }
        let k = VkKeyScanExW(c as u16, GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)));
        // the high byte: which of Shift (1), Ctrl and Alt it needs
        (k != -1 && k >> 8 <= 1).then_some((VIRTUAL_KEY(k as u16 & 0xFF), k >> 8 == 1))
    }
}
fn unicode(u: u16, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: u, dwFlags: if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE }, ..Default::default() } } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_characters_are_dropped() {
        assert_eq!(clean("a\u{200B}b\u{202E}c  d\n\"e\"", 50), "abc d 'e'");
        assert_eq!(clean("abcdef", 3), "abc…");
    }
}
