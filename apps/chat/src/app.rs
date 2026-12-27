//! App state and behaviour: tabs, accounts, split view, sleeping hidden tabs, persistence.
//! Lives on the UI thread; see events.rs for why WebView2 callbacks reach it only through the queue.
use std::time::{Duration, Instant};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TRACKMOUSEEVENT, TME_LEAVE, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, Account, HOME_URL, SavedSplit, SavedTab, State};
use crate::events::{Cmd, Ev, TabId, post};
use crate::memory::{self, Mode};
use crate::perf::{Perf, TabMem};
use crate::strip::{self, DIVIDER_W, Hit, R, Renderer, STRIP_H, StripLayout, TabView, View};
use crate::theme::{self, ACCOUNT_COLORS, Theme};
use crate::util;
use crate::web::{self, Web};

pub const TIMER_SLEEP: usize = 1;
pub const TIMER_SAVE: usize = 2;
pub const TIMER_TOAST: usize = 3;
pub const TIMER_PERF: usize = 4;
pub const TIMER_ENGINE: usize = 5;
/// Posted by Cosmos Update when a check/download finishes (refreshes the Settings page).
pub const TIMER_UPDATE: usize = 6;
/// Hides the agent's panel some time after a task ended.
pub const TIMER_AGENT: usize = 7;
/// The small window was closed and the main window was never shown.
pub const TIMER_LEFT: usize = 20;

/// Our own page over the tabs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page { None, Settings, Agent }

pub struct Tab {
    pub id: TabId,
    pub account: u64,
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub web: Option<Web>,
    pub creating: bool,
    /// Controller currently visible (IsVisible = true).
    pub shown: bool,
    pub low_mem: bool,
    /// When the tab left the screen (drives sleeping).
    pub hidden_at: Option<Instant>,
    pub sleeping: bool,
    pub slept_at: Option<Instant>,
    /// No webview at all (closed after sleeping long enough, or restored but not opened yet).
    /// Title, URL and account are kept; opening the tab reloads the page.
    pub discarded: bool,
    /// Last title change: a page whose title is still changing may be streaming an answer.
    pub title_changed_at: Option<Instant>,
    pub sleep_pending: bool,
    pub last_used: u64,
    /// A sign-in popup waiting for this tab's webview (window.open from another tab of the same account).
    pub popup: Option<(ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral)>,
    pub needs_reload: bool,
    /// Last crash of the page: a second one right after it isn't reloaded again (no endless loop).
    pub crashed_at: Option<Instant>,
    /// The tab that opened this one (sign-in popup or link): closing this tab returns there.
    pub opener: Option<TabId>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drag { None, Pending { id: TabId, x0: f32 }, Tab(TabId), Divider }

pub enum Popup {
    AccountMenu { x: i32, y: i32 },
    TabMenu { tab: TabId, x: i32, y: i32 },
    Error(String),
}

pub struct App {
    /// Cosmos Update: state behind Settings → Updates; installs on exit.
    pub upd: galaxy_update::Controller,
    pub hwnd: HWND,
    /// Size, position and maximized state, restored on the next start (apps/common/window_state).
    pub ws: galaxy_window_state::WindowState,
    pub st: State,
    pub tabs: Vec<Tab>,
    /// Tabs on screen: panes[0] always; panes[1] only in split view.
    pub panes: [Option<TabId>; 2],
    pub focus: usize,
    pub split: bool,
    pub ratio: f32,
    pub env: Option<ICoreWebView2Environment>,
    pub env_gen: u32,
    env_restarts: Vec<Instant>,
    pub page: Page,
    /// The webview of `page`.
    pub page_web: Option<Web>,
    page_creating: bool,
    pub agent: Option<crate::agent::Agent>,
    /// The agent's page is open and the window isn't minimised, or the small window is open.
    pub agent_on: bool,
    /// The small window of the Copilot key, and whether the last question was asked there.
    pub ask: Option<crate::agent::ask::AskWindow>,
    pub asked_there: bool,
    /// Only the small window was wanted so far: the main window is hidden (true: it was maximized last time).
    pub hidden: Option<bool>,
    pub theme: Theme,
    pub dpi: u32,
    pub minimized: bool,
    pub hover: Hit,
    pub drag: Drag,
    pub toast: Option<String>,
    /// The toast is "Saved … · Show": clicking it reveals this file.
    pub toast_reveal: Option<String>,
    pub renderer: Option<Renderer>,
    next_tab: TabId,
    use_counter: u64,
    pub perf: Option<Perf>,
    /// Tab strip scroll position (only used when there are more tabs than fit).
    strip_scroll: f32,
    tracking_leave: bool,
    /// Browser arguments the running engine was started with.
    pub engine_args: String,
    /// Engine restart in progress: the old environment, kept until its browser process has exited.
    old_env: Option<(u32, ICoreWebView2Environment)>,
    pub window_active: bool,
    minimized_since: Option<Instant>,
    /// What the last mouse press hit (a double click counts only when both presses hit the same thing).
    last_press: Hit,
    /// The last paint lost the graphics device and asked for another one.
    repainting: bool,
}

impl App {
    pub fn new(hwnd: HWND, ws: galaxy_window_state::WindowState, mut st: State, theme: Theme, perf: bool, minimized: bool, open_default: bool) -> App {
        crate::policy::set_extra(&st.prefs.extra_domains);
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96);
        let mut renderer = Renderer::new().ok();
        if let Some(r) = renderer.as_mut() { r.set_dpi(dpi); }
        let mut app = App {
            ws,
            hwnd, tabs: Vec::new(), panes: [None, None], focus: 0, split: false, ratio: 0.5,
            env: None, env_gen: 1, env_restarts: Vec::new(), page: Page::None, page_web: None, page_creating: false, agent: None, agent_on: false, ask: None, asked_there: false, hidden: None,
            theme, dpi, minimized, hover: Hit::None, drag: Drag::None, toast: None, toast_reveal: None, renderer,
            next_tab: 1, use_counter: 0, perf: if perf { Some(Perf::new()) } else { None },
            strip_scroll: 0.0, tracking_leave: false,
            engine_args: String::new(), old_env: None, window_active: true, minimized_since: None, last_press: Hit::None, repainting: false,
            st: State::default(),
            upd: galaxy_update::Controller::new("Chat", env!("CARGO_PKG_VERSION")),
        };
        let h = hwnd.0 as isize;
        app.upd.set_waker(move || unsafe { let _ = PostMessageW(Some(HWND(h as *mut _)), WM_TIMER, windows::Win32::Foundation::WPARAM(TIMER_UPDATE), windows::Win32::Foundation::LPARAM(0)); });
        let saved = std::mem::take(&mut st.tabs);
        if st.prefs.restore_tabs {
            for t in saved {
                if st.accounts.iter().any(|a| a.id == t.account) {
                    // Restored tabs start without a webview; each loads when first opened.
                    let id = app.push_tab(t.account, t.url, t.title, None);
                    if let Some(i) = app.idx(id) { app.tabs[i].discarded = true; }
                }
            }
        }
        let active = app.tabs.get(st.active).or(app.tabs.first()).map(|t| t.id);
        app.panes[0] = active;
        if let (Some(sp), true) = (st.split, st.prefs.restore_tabs)
            && let (Some(l), Some(r)) = (app.tabs.get(sp.left).map(|t| t.id), app.tabs.get(sp.right).map(|t| t.id))
                && l != r { app.split = true; app.panes = [Some(l), Some(r)]; app.focus = sp.focus.min(1); app.ratio = sp.ratio.clamp(0.2, 0.8); }
        app.st = st;
        if app.tabs.is_empty() && open_default {
            let acc = app.st.accounts[0].id;
            let id = app.push_tab(acc, HOME_URL.into(), String::new(), None);
            app.panes[0] = Some(id);
        }
        if let Some(id) = app.panes[app.focus] { app.touch(id); }
        if app.perf.is_some() { unsafe { SetTimer(Some(hwnd), TIMER_PERF, 1000, None); } }
        app
    }

    // ---------- geometry ----------

    fn scale(&self) -> f32 { self.dpi as f32 / 96.0 }
    fn client_px(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut rc); }
        (rc.right - rc.left, rc.bottom - rc.top)
    }
    fn content_px(&self) -> RECT {
        let (w, h) = self.client_px();
        RECT { left: 0, top: (STRIP_H * self.scale()).round() as i32, right: w, bottom: h.max(0) }
    }
    fn split_px(&self) -> (i32, i32) {
        let c = self.content_px();
        let div = (DIVIDER_W * self.scale()).round() as i32;
        let left_w = (((c.right - div) as f32) * self.ratio).round() as i32;
        (left_w, div)
    }
    /// Rectangles (pixels) of the tabs on screen.
    fn pane_rects(&self) -> Vec<(TabId, RECT)> {
        let c = self.content_px();
        if self.split {
            let (lw, div) = self.split_px();
            let mut v = Vec::new();
            if let Some(l) = self.panes[0] { v.push((l, RECT { right: lw, ..c })); }
            if let Some(r) = self.panes[1] { v.push((r, RECT { left: lw + div, ..c })); }
            v
        } else {
            self.panes[0].map(|id| vec![(id, c)]).unwrap_or_default()
        }
    }
    fn divider_dip(&self) -> Option<R> {
        if !self.split || self.page != Page::None { return None; }
        let s = self.scale();
        let c = self.content_px();
        let (lw, _) = self.split_px();
        Some(R { x: lw as f32 / s, y: c.top as f32 / s, w: DIVIDER_W, h: (c.bottom - c.top) as f32 / s })
    }
    fn strip_layout(&self) -> StripLayout {
        let ids: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
        strip::layout(self.client_px().0 as f32 / self.scale(), &ids, self.strip_scroll)
    }
    fn scroll_to_tab(&mut self, id: TabId) { self.strip_scroll = self.strip_layout().scroll_to(id, self.strip_scroll); }
    fn empty_layout(&self) -> Vec<(u64, R)> {
        let (w, h) = self.client_px();
        let accs: Vec<(u64, String, u32)> = self.st.accounts.iter().map(|a| (a.id, a.name.clone(), a.color)).collect();
        strip::empty_buttons(w as f32 / self.scale(), h as f32 / self.scale(), &accs)
    }

    // ---------- tabs ----------

    pub fn idx(&self, id: TabId) -> Option<usize> { self.tabs.iter().position(|t| t.id == id) }
    pub fn account(&self, id: u64) -> Option<&Account> { self.st.accounts.iter().find(|a| a.id == id) }
    pub fn focused(&self) -> Option<TabId> { self.panes[self.focus] }
    fn focused_idx(&self) -> Option<usize> { self.focused().and_then(|id| self.idx(id)) }
    fn current_account(&self) -> u64 {
        self.focused_idx().map(|i| self.tabs[i].account).unwrap_or(self.st.accounts[0].id)
    }
    fn touch(&mut self, id: TabId) {
        self.use_counter += 1;
        let n = self.use_counter;
        if let Some(i) = self.idx(id) { self.tabs[i].last_used = n; }
    }

    fn push_tab(&mut self, account: u64, url: String, title: String, at: Option<usize>) -> TabId {
        let id = self.next_tab;
        self.next_tab += 1;
        let tab = Tab {
            id, account, url, title, loading: false, web: None, creating: false, shown: false, low_mem: false,
            hidden_at: None, sleeping: false, slept_at: None, discarded: false, title_changed_at: None,
            sleep_pending: false, last_used: 0, popup: None, needs_reload: false, crashed_at: None, opener: None,
        };
        match at { Some(i) if i <= self.tabs.len() => self.tabs.insert(i, tab), _ => self.tabs.push(tab) }
        id
    }

    pub fn new_tab(&mut self, account: u64, url: &str, activate: bool) -> TabId {
        let at = self.focused_idx().map(|i| i + 1);
        let id = self.push_tab(account, url.into(), String::new(), at);
        if activate { self.activate(id); } else { self.invalidate(); }
        self.save_soon();
        id
    }

    pub fn activate(&mut self, id: TabId) {
        if self.idx(id).is_none() { return; }
        let t0 = Instant::now();
        self.set_page(Page::None, false);
        if self.split && self.panes[0] == Some(id) { self.focus = 0; }
        else if self.split && self.panes[1] == Some(id) { self.focus = 1; }
        else { self.panes[self.focus] = Some(id); }
        self.touch(id);
        self.scroll_to_tab(id);
        self.apply_layout();
        if let Some(p) = self.perf.as_mut() { p.switched(t0.elapsed().as_secs_f64() * 1000.0); }
        self.focus_page();
        self.save_soon();
    }

    /// The tab nearest to position `i` that is not `exclude`.
    fn neighbour(&self, i: usize, exclude: Option<TabId>) -> Option<TabId> {
        let n = self.tabs.len() as isize;
        for d in 0..n.max(1) {
            for j in [i as isize + d, i as isize - 1 - d] {
                if j >= 0 && j < n {
                    let id = self.tabs[j as usize].id;
                    if Some(id) != exclude { return Some(id); }
                }
            }
        }
        None
    }

    pub fn close_tab(&mut self, id: TabId) {
        let Some(i) = self.idx(id) else { return };
        let tab = self.tabs.remove(i);
        if let Some(w) = &tab.web { w.close(); }
        if let Some((args, def)) = tab.popup { unsafe { let _ = args.SetHandled(true); let _ = def.Complete(); } }
        for p in 0..2 { if self.panes[p] == Some(id) { self.panes[p] = None; } }
        // A finished sign-in popup hands its place back to the tab that opened it.
        if let Some(o) = tab.opener.filter(|&o| self.idx(o).is_some() && !self.panes.contains(&Some(o)))
            && let Some(p) = (0..if self.split { 2 } else { 1 }).find(|&p| self.panes[p].is_none()) { self.panes[p] = Some(o); }
        if self.split {
            for p in 0..2 {
                if self.panes[p].is_none() { self.panes[p] = self.neighbour(i, self.panes[1 - p]); }
            }
            if self.panes[0].is_none() || self.panes[1].is_none() || self.panes[0] == self.panes[1] {
                let keep = self.panes[0].or(self.panes[1]);
                self.split = false;
                self.panes = [keep, None];
                self.focus = 0;
            }
        } else if self.panes[0].is_none() {
            self.panes[0] = self.neighbour(i, None);
        }
        if let Some(f) = self.focused() { self.touch(f); self.scroll_to_tab(f); }
        self.apply_layout();
        self.focus_page();
        self.save_soon();
    }

    fn cycle(&mut self, delta: isize) {
        let n = self.tabs.len() as isize;
        if n == 0 { return; }
        let i = self.focused_idx().map(|i| i as isize).unwrap_or(0);
        let j = (i + delta).rem_euclid(n) as usize;
        let id = self.tabs[j].id;
        self.activate(id);
    }

    pub fn toggle_split(&mut self) {
        if self.split {
            let keep = self.panes[self.focus];
            self.panes = [keep, None];
            self.focus = 0;
            self.split = false;
        } else {
            let Some(cur) = self.panes[0] else { return };
            let cur_acc = self.tabs[self.idx(cur).unwrap()].account;
            // Prefer the most recently used tab of a different account — the usual "personal | work" pair.
            let cand = self.tabs.iter().filter(|t| t.id != cur).max_by_key(|t| (t.account != cur_acc, t.last_used)).map(|t| t.id);
            let other = match cand {
                Some(c) => c,
                None => {
                    let acc = self.st.accounts.iter().find(|a| a.id != cur_acc).unwrap_or(&self.st.accounts[0]).id;
                    self.new_tab(acc, HOME_URL, false)
                }
            };
            self.panes = [Some(cur), Some(other)];
            self.focus = 0;
            self.split = true;
            self.touch(other);
        }
        self.set_page(Page::None, false);
        self.apply_layout();
        self.focus_page();
        self.save_soon();
    }

    pub fn set_page(&mut self, page: Page, relayout: bool) {
        if self.page == page { return; }
        self.page = page;
        // Our pages are cheap to rebuild: free the renderer instead of keeping it around.
        if let Some(w) = self.page_web.take() { w.close(); }
        self.agent_shown();
        if relayout { self.apply_layout(); self.focus_page(); }
    }

    /// Shows the tabs that are on screen, hides the rest (they go to sleep later), creates webviews lazily.
    pub fn apply_layout(&mut self) {
        let rects = if self.page != Page::None { Vec::new() } else { self.pane_rects() };
        let now = Instant::now();
        let saves = self.mode().saves();
        let mut to_create = Vec::new();
        for (i, t) in self.tabs.iter_mut().enumerate() {
            let rect = rects.iter().find(|(id, _)| *id == t.id).map(|(_, r)| *r);
            let on_screen = rect.is_some() && !self.minimized;
            match (&t.web, on_screen) {
                (None, true) => { if !t.creating { to_create.push(i); } }
                (Some(w), true) => {
                    w.set_bounds(rect.unwrap());
                    if !t.shown {
                        w.set_visible(true);
                        t.shown = true;
                        if t.sleeping || t.sleep_pending { w.resume(); t.sleeping = false; t.slept_at = None; }
                        if t.needs_reload { w.reload(); t.needs_reload = false; }
                    }
                    // Memory saver: the visible tab trims memory while the window is in the background.
                    let want_low = saves && !self.window_active;
                    if t.low_mem != want_low { w.set_low_memory(want_low); t.low_mem = want_low; }
                    t.hidden_at = None;
                }
                (Some(w), false) => {
                    if t.shown { w.set_visible(false); t.shown = false; }
                    // Minimised but in a pane: invisible (WebView2 throttles it), low memory with the saver on;
                    // suspended after 2 minutes minimised (see sleep_due_tabs).
                    if rect.is_some() && saves && !t.low_mem { w.set_low_memory(true); t.low_mem = true; }
                    if rect.is_none() && t.hidden_at.is_none() && !t.sleeping {
                        t.hidden_at = Some(now);
                        if !t.low_mem { w.set_low_memory(true); t.low_mem = true; }
                    }
                }
                (None, false) => {}
            }
        }
        for i in to_create { self.start_web(i); }
        // Our own page over the tabs.
        let c = self.content_px();
        if self.page != Page::None {
            match &self.page_web {
                Some(w) => { w.set_bounds(c); w.set_visible(!self.minimized); }
                None if !self.page_creating && !self.minimized => {
                    if let Some(env) = &self.env {
                        let generation = self.env_gen;
                        self.page_creating = web::create_controller(env, self.hwnd, None, move |res| post(Ev::PageCtlReady { generation, res })).is_ok();
                    }
                }
                None => {}
            }
        }
        self.arm_sleep_timer();
        self.invalidate();
    }

    fn start_web(&mut self, i: usize) {
        let Some(env) = self.env.clone() else { return };
        let (id, acc) = (self.tabs[i].id, self.tabs[i].account);
        let Some(profile) = self.account(acc).map(|a| a.profile()) else { return };
        let generation = self.env_gen;
        self.tabs[i].creating = true;
        if let Some(p) = self.perf.as_mut() { p.open_started.push((id, Instant::now())); }
        if web::create_controller(&env, self.hwnd, Some(&profile), move |res| post(Ev::CtlReady { generation, tab: id, res })).is_err() {
            self.tabs[i].creating = false;
            self.show_toast("Couldn't open the tab");
        }
    }

    fn page_html(&self) -> &'static str { if self.page == Page::Agent { crate::agent::side::html() } else { crate::settings_page::HTML } }

    pub fn focus_page(&self) {
        if self.page != Page::None {
            if let Some(w) = &self.page_web { w.focus(); }
        } else if let Some(t) = self.focused_idx().and_then(|i| self.tabs[i].web.as_ref()) {
            t.focus();
        }
    }

    pub fn invalidate(&self) { unsafe { let _ = InvalidateRect(Some(self.hwnd), None, false); } }

    pub fn show_toast(&mut self, text: &str) {
        self.toast = Some(text.to_string());
        self.toast_reveal = None;
        unsafe { SetTimer(Some(self.hwnd), TIMER_TOAST, 2400, None); }
        self.invalidate();
    }

    /// A finished download: a clickable toast that shows the file (stays a little longer).
    fn show_download(&mut self, path: String) {
        self.toast = Some(format!("Saved {}  ·  Show", util::file_name(&path)));
        self.toast_reveal = Some(path);
        unsafe { SetTimer(Some(self.hwnd), TIMER_TOAST, 6000, None); }
        self.invalidate();
    }

    // ---------- sleeping hidden tabs ----------

    fn sleep_delay(&self) -> Option<Duration> {
        let s = self.st.prefs.sleep_secs;
        if s == 0 { return None; }
        // Power rule: on battery saver, hidden tabs sleep almost at once.
        Some(Duration::from_secs(if util::battery_saver_on() { s.min(5) } else { s } as u64))
    }

    pub fn mode(&self) -> Mode { Mode::parse(&self.st.prefs.memory_mode) }

    /// Engine flags for the chosen memory saver mode (applied at the next engine start).
    pub fn wanted_engine_args(&self) -> String { memory::browser_args(self.mode()) }

    fn discard_delay(&self) -> Option<Duration> {
        match memory::discard_secs(self.mode(), self.st.prefs.discard_secs) { 0 => None, s => Some(Duration::from_secs(s as u64)) }
    }

    /// Tabs on screen are never discarded (even when minimised): they would come back without their draft.
    fn in_pane(&self, t: &Tab) -> bool { self.panes.contains(&Some(t.id)) }

    /// Tabs waiting for a sign-in popup they opened. They must keep running: a suspended page would miss
    /// the popup's "signed in" message. Ends when the popup closes or is back on a Claude page.
    fn sign_in_openers(&self) -> Vec<TabId> {
        self.tabs.iter().filter(|t| !crate::policy::is_own_page(&t.url)).filter_map(|t| t.opener).collect()
    }

    /// When the minimised window's own tabs are due to be suspended (memory saver on).
    fn minimized_suspend_due(&self) -> Option<Instant> {
        if !self.mode().saves() || !self.minimized { return None; }
        let since = self.minimized_since?;
        let pending = self.tabs.iter().any(|t| self.in_pane(t) && t.web.is_some() && !t.shown && !t.sleeping && !t.sleep_pending);
        if pending { Some(since + Duration::from_secs(memory::MINIMIZED_SUSPEND_SECS)) } else { None }
    }

    /// When a sleeping tab may be discarded: after the discard delay, and never within a minute of its
    /// title changing (cheap guard against closing a page that is still streaming an answer).
    fn discard_due(&self, t: &Tab) -> Option<Instant> {
        let d = self.discard_delay()?;
        if !t.sleeping || t.shown || t.web.is_none() || t.popup.is_some() || self.in_pane(t) { return None; }
        let due = t.slept_at? + d;
        Some(match t.title_changed_at { Some(c) => due.max(c + Duration::from_secs(60)), None => due })
    }

    /// One one-shot timer for the earliest tab due to sleep or discard: no polling, 0 % CPU when idle.
    pub fn arm_sleep_timer(&self) {
        let sleep_next = self.sleep_delay().and_then(|d| {
            self.tabs.iter()
                .filter(|t| t.web.is_some() && !t.sleeping && !t.sleep_pending)
                .filter_map(|t| t.hidden_at.map(|h| h + d))
                .min()
        });
        let discard_next = self.tabs.iter().filter_map(|t| self.discard_due(t)).min();
        let next = [sleep_next, discard_next, self.minimized_suspend_due()].into_iter().flatten().min();
        unsafe {
            match next {
                Some(due) => { SetTimer(Some(self.hwnd), TIMER_SLEEP, due.saturating_duration_since(Instant::now()).as_millis().max(50) as u32, None); }
                None => { let _ = KillTimer(Some(self.hwnd), TIMER_SLEEP); }
            }
        }
    }

    /// Closes a sleeping tab's webview completely (frees its renderer); it reloads when opened again.
    fn discard(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        if let Some(w) = t.web.take() {
            let url = w.url();
            if url.starts_with("https://") && crate::policy::allowed_in_tab(&url) { t.url = url; }
            w.close();
        }
        t.discarded = true;
        t.sleeping = false; t.sleep_pending = false; t.slept_at = None; t.hidden_at = None;
        t.shown = false; t.low_mem = false; t.loading = false; t.needs_reload = false;
        self.invalidate();
        self.save_soon();
    }

    fn sleep_due_tabs(&mut self) {
        unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_SLEEP); }
        if let Some(d) = self.sleep_delay() {
            let now = Instant::now();
            let waiting = self.sign_in_openers();
            for t in self.tabs.iter_mut() {
                if waiting.contains(&t.id) && t.hidden_at.is_some() { t.hidden_at = Some(now); continue; }
                let due = t.hidden_at.map(|h| now >= h + d).unwrap_or(false);
                if due && !t.shown && !t.sleeping && !t.sleep_pending
                    && let Some(w) = &t.web {
                        if w.try_suspend(t.id) { t.sleep_pending = true; } else { t.hidden_at = None; }
                    }
            }
        }
        let now = Instant::now();
        if self.minimized_suspend_due().map(|d| now >= d).unwrap_or(false) {
            // starts the wait again: a page that refuses to sleep (playing audio) is asked every 2 minutes, not nonstop
            self.minimized_since = Some(now);
            let panes = self.panes;
            for t in self.tabs.iter_mut().filter(|t| panes.contains(&Some(t.id))) {
                if !t.shown && !t.sleeping && !t.sleep_pending
                    && let Some(w) = &t.web && w.try_suspend(t.id) { t.sleep_pending = true; }
            }
        }
        let due: Vec<usize> = (0..self.tabs.len()).filter(|&i| self.discard_due(&self.tabs[i]).map(|d| now >= d).unwrap_or(false)).collect();
        for i in due { self.discard(i); }
        self.arm_sleep_timer();
    }

    pub fn on_timer(&mut self, id: usize) {
        match id {
            TIMER_SLEEP => self.sleep_due_tabs(),
            TIMER_SAVE => { unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_SAVE); } self.save_now(); }
            TIMER_TOAST => { unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_TOAST); } self.toast = None; self.toast_reveal = None; self.invalidate(); }
            TIMER_PERF => self.perf_tick(),
            TIMER_AGENT => self.agent_panel(),
            TIMER_LEFT => self.leave_when_idle(false),
            TIMER_UPDATE => { self.upd.tick(); self.push_settings_state(); }
            TIMER_ENGINE => {
                // The old browser process didn't report its exit in time: start the new engine anyway.
                unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_ENGINE); }
                if let Some((g, _)) = self.old_env.as_ref() { let g = *g; self.on_engine_exited(g); }
            }
            _ => {}
        }
    }

    fn perf_tick(&mut self) {
        let mems: Vec<TabMem> = self.tabs.iter().enumerate().map(|(i, t)| TabMem {
            index: i,
            account: self.account(t.account).map(|a| a.name.clone()).unwrap_or_default(),
            live: t.web.is_some(),
            sleeping: t.sleeping,
            discarded: t.discarded,
            frame: t.web.as_ref().and_then(|w| w.frame_id()),
        }).collect();
        let (mode, args) = (self.mode().name(), self.engine_args.clone());
        if let Some(p) = self.perf.as_mut() { p.write_line(&mems, mode, &args); }
        if let Some(env) = &self.env { web::request_process_info(env); }
    }

    // ---------- persistence ----------

    pub fn save_soon(&self) { unsafe { SetTimer(Some(self.hwnd), TIMER_SAVE, 1500, None); } }

    pub fn save_now(&mut self) {
        let mut st = self.st.clone();
        st.tabs = self.tabs.iter().map(|t| SavedTab {
            account: t.account,
            url: if t.url.starts_with("https://") && crate::policy::allowed_in_tab(&t.url) { t.url.clone() } else { HOME_URL.into() },
            title: t.title.clone(),
        }).collect();
        st.active = self.focused_idx().unwrap_or(0);
        st.split = if self.split {
            match (self.panes[0].and_then(|i| self.idx(i)), self.panes[1].and_then(|i| self.idx(i))) {
                (Some(l), Some(r)) => Some(SavedSplit { left: l, right: r, focus: self.focus, ratio: self.ratio }),
                _ => None,
            }
        } else { None };
        st.window = None; // the placement lives in window.json now (window_state), written below
        config::save(&st);
        if self.hidden.is_none() { self.ws.save_now(); } // a hidden window has nothing to tell
    }

    pub fn shutdown(&mut self) {
        if let Some(a) = &mut self.agent { a.quit(); }
        self.save_now();
        for t in &self.tabs { if let Some(w) = &t.web { w.close(); } }
        if let Some(w) = &self.page_web { w.close(); }
        self.upd.on_exit(&[]); // install a downloaded update once we've exited (restart if asked)
    }

    // ---------- events ----------

    pub fn handle(&mut self, ev: Ev) -> Option<Popup> {
        match ev {
            Ev::EnvReady(generation, res) => {
                if generation != self.env_gen { return None; }
                match res {
                    Ok(env) => {
                        self.env = Some(env);
                        for p in self.st.wipes.clone() { self.start_wipe(&p); }
                        self.apply_layout();
                        self.focus_page();
                    }
                    Err(e) => return Some(Popup::Error(format!(
                        "Cosmos AI could not start Microsoft Edge WebView2, which shows the claude.ai pages.\n\n\
                         It is part of Windows 11; if it was removed, install the \"Evergreen\" WebView2 Runtime ({}) from Microsoft.\n\nDetails: {e}", if cfg!(target_arch = "x86_64") { "x64" } else { "ARM64" }))),
                }
            }
            Ev::CtlReady { generation, tab, res } => self.on_ctl_ready(generation, tab, res),
            Ev::PageCtlReady { generation, res } => {
                self.page_creating = false;
                match res {
                    Ok(ctl) if generation == self.env_gen && self.page != Page::None => {
                        if let Ok(wv) = unsafe { ctl.CoreWebView2() } {
                            let w = Web { ctl, wv };
                            let _ = web::setup_page(&w, &self.st.prefs.page_scheme);
                            web::navigate_to_string(&w, self.page_html());
                            self.page_web = Some(w);
                            self.apply_layout();
                            self.focus_page();
                        }
                    }
                    Ok(ctl) => unsafe { let _ = ctl.Close(); },
                    Err(_) => self.show_toast("Couldn't open the page"),
                }
            }
            Ev::WipeCtlReady { profile, res } => { if let Ok(ctl) = res { web::wipe_profile(profile, ctl); } }
            Ev::WipeCleared { profile, ctl, cleared } => {
                if web::delete_profile(ctl) || cleared { self.st.wipes.retain(|p| *p != profile); self.save_soon(); }
            }
            Ev::Title(id, t) => {
                if let Some(i) = self.idx(id) {
                    if self.tabs[i].title != t { self.tabs[i].title_changed_at = Some(Instant::now()); }
                    self.tabs[i].title = t;
                    self.invalidate();
                    self.save_soon();
                    self.arm_sleep_timer();
                }
            }
            Ev::Source(id, u) => {
                if let Some(i) = self.idx(id) {
                    self.tabs[i].url = u;
                    // the popup moved on (e.g. back to claude.ai): its opener gets a full sleep delay from here
                    if let Some(o) = self.tabs[i].opener.and_then(|o| self.idx(o))
                        && self.tabs[o].hidden_at.is_some() { self.tabs[o].hidden_at = Some(Instant::now()); }
                    self.save_soon();
                }
            }
            Ev::Loading(id, l) => {
                if let Some(i) = self.idx(id) { self.tabs[i].loading = l; self.invalidate(); }
                if !l && let Some(p) = self.perf.as_mut() { p.page_done(id); }
            }
            Ev::NewWindow { tab, uri, args, deferral } => {
                match self.idx(tab) {
                    Some(i) => {
                        let acc = self.tabs[i].account;
                        let id = self.new_tab(acc, &uri, true);
                        if let Some(j) = self.idx(id) { self.tabs[j].popup = Some((args, deferral)); self.tabs[j].opener = Some(tab); }
                    }
                    None => unsafe { let _ = args.SetHandled(true); let _ = deferral.Complete(); },
                }
            }
            Ev::CloseReq(id) => self.close_tab(id),
            Ev::RendererGone(id) => {
                if let Some(i) = self.idx(id) {
                    let t = &mut self.tabs[i];
                    let now = Instant::now();
                    let again = t.crashed_at.replace(now).is_some_and(|c| now - c < Duration::from_secs(15));
                    if again && t.shown {
                        self.show_toast("The page keeps crashing · Ctrl+R tries again");
                        return None;
                    }
                    if t.shown { if let Some(w) = &t.web { w.reload(); } } else { t.needs_reload = true; }
                    self.show_toast("The page stopped working and was reloaded");
                }
            }
            Ev::Unresponsive(id) => { if self.panes.contains(&Some(id)) { self.show_toast("This page isn't responding · Ctrl+R reloads it"); } }
            Ev::BrowserGone => return self.restart_browser(),
            Ev::EngineExited(g) => self.on_engine_exited(g),
            Ev::WindowActive(a) => { if a != self.window_active { self.window_active = a; self.apply_layout(); self.agent_panel(); } }
            Ev::Focused(id) => {
                if self.split && self.page == Page::None {
                    let f = if self.panes[1] == Some(id) { 1 } else if self.panes[0] == Some(id) { 0 } else { self.focus };
                    if f != self.focus { self.focus = f; self.touch(id); self.invalidate(); }
                }
            }
            Ev::Slept(id, ok) => {
                if let Some(i) = self.idx(id) {
                    let t = &mut self.tabs[i];
                    t.sleep_pending = false;
                    if ok {
                        if t.shown { if let Some(w) = &t.web { w.resume(); } } else { t.sleeping = true; t.slept_at = Some(Instant::now()); }
                    } else if !t.shown {
                        t.hidden_at = Some(Instant::now()); // busy (e.g. playing audio): try again later
                    }
                    self.arm_sleep_timer();
                    self.invalidate();
                }
            }
            Ev::Cmd(c) => return self.run_cmd(c),
            Ev::Menu { id, tab } => self.on_menu(id, tab),
            Ev::PageMsg(v) => match self.page { Page::Settings => self.settings_msg(&v), Page::Agent => self.agent_msg(&v), Page::None => {} },
            Ev::AgentNews => self.agent_news(),
            Ev::AgentPress(p) => self.agent_press(p),
            Ev::Synced => self.side_synced(),
            Ev::Page(json) => self.side_page(&json),
            Ev::Folder(key, r) => self.side_folder(&key, r),
            Ev::Toast(t) => self.show_toast(&t),
            Ev::Downloaded(p) => self.show_download(p),
            Ev::Args(a) => self.handle_args(&a),
            Ev::ProcInfo(rows) => { if let Some(p) = self.perf.as_mut() { p.procs = rows; } }
            Ev::ThemeCheck => self.reload_theme(),
            Ev::Layout => self.apply_layout(),
            Ev::FocusPage => self.focus_page(),
            Ev::CaptureLost => { if self.drag != Drag::None { self.drag = Drag::None; self.invalidate(); } }
        }
        None
    }

    fn on_ctl_ready(&mut self, generation: u32, tab: TabId, res: windows::core::Result<ICoreWebView2Controller>) {
        let i = match (generation == self.env_gen, self.idx(tab)) {
            (true, Some(i)) => i,
            _ => { if let Ok(c) = res { unsafe { let _ = c.Close(); } } return; }
        };
        self.tabs[i].creating = false;
        let ctl = match res {
            Ok(c) => c,
            Err(e) => {
                if let Some((a, d)) = self.tabs[i].popup.take() { unsafe { let _ = a.SetHandled(true); let _ = d.Complete(); } }
                self.show_toast(&format!("Couldn't open the tab ({})", e.code()));
                return;
            }
        };
        let Ok(wv) = (unsafe { ctl.CoreWebView2() }) else { unsafe { let _ = ctl.Close(); } return };
        let w = Web { ctl, wv };
        w.set_visible(false);
        let _ = web::setup_tab(&w, tab, self.st.prefs.zoom_pct, &self.st.prefs.page_scheme);
        let t = &mut self.tabs[i];
        if let Some((args, def)) = t.popup.take() {
            unsafe { let _ = args.SetNewWindow(&w.wv); let _ = def.Complete(); }
        } else {
            w.navigate(&t.url);
        }
        t.loading = true;
        t.shown = false;
        t.discarded = false;
        t.web = Some(w);
        self.apply_layout();
        if self.focused() == Some(tab) { self.focus_page(); }
    }

    /// The WebView2 browser process died (update, crash): start a new one; visible tabs come back
    /// at once, the others when opened. Gives up after repeated failures instead of looping.
    fn restart_browser(&mut self) -> Option<Popup> {
        if self.env.is_none() || self.old_env.is_some() { return None; }
        let now = Instant::now();
        self.env_restarts.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        self.env_restarts.push(now);
        for t in self.tabs.iter_mut() {
            if let Some(w) = t.web.take() { w.close(); }
            t.creating = false; t.shown = false; t.sleeping = false; t.sleep_pending = false; t.low_mem = false; t.hidden_at = None;
            t.slept_at = None; t.discarded = true;
            if let Some((a, d)) = t.popup.take() { unsafe { let _ = a.SetHandled(true); let _ = d.Complete(); } }
        }
        if let Some(w) = self.page_web.take() { w.close(); }
        self.page_creating = false;
        self.env = None;
        self.env_gen += 1;
        if self.env_restarts.len() > 3 {
            return Some(Popup::Error("The WebView2 browser engine keeps stopping. Restart Cosmos AI; if it happens again, repair \"Microsoft Edge WebView2 Runtime\" in Settings › Apps.".into()));
        }
        self.engine_args = self.wanted_engine_args();
        if let Err(e) = web::create_env(self.env_gen, &self.engine_args) { return Some(Popup::Error(format!("WebView2 could not restart: {e}"))); }
        self.show_toast("Browser engine restarted");
        None
    }

    pub fn run_cmd(&mut self, c: Cmd) -> Option<Popup> {
        match c {
            Cmd::NewTab => { let acc = self.current_account(); self.new_tab(acc, HOME_URL, true); }
            Cmd::NewTabPick => {
                let l = self.strip_layout();
                let s = self.scale();
                let mut p = POINT { x: (l.pick.x * s) as i32, y: ((l.pick.y + l.pick.h + 4.0) * s) as i32 };
                unsafe { let _ = ClientToScreen(self.hwnd, &mut p); }
                return Some(Popup::AccountMenu { x: p.x, y: p.y });
            }
            Cmd::CloseTab => {
                if self.page != Page::None { self.set_page(Page::None, true); }
                else if let Some(id) = self.focused() { self.close_tab(id); }
            }
            Cmd::NextTab => self.cycle(1),
            Cmd::PrevTab => self.cycle(-1),
            Cmd::GoTo(n) => { if let Some(id) = self.tabs.get(n).map(|t| t.id) { self.activate(id); } }
            Cmd::LastTab => { if let Some(id) = self.tabs.last().map(|t| t.id) { self.activate(id); } }
            Cmd::Reload => {
                if self.page != Page::None { if let Some(w) = &self.page_web { web::navigate_to_string(w, self.page_html()); } }
                else if let Some(w) = self.focused_idx().and_then(|i| self.tabs[i].web.as_ref()) { w.reload(); }
            }
            Cmd::CopyUrl => {
                if let Some(i) = self.focused_idx() { self.copy_link(i); }
            }
            Cmd::ToggleSplit => self.toggle_split(),
            Cmd::Settings => self.set_page(if self.page == Page::Settings { Page::None } else { Page::Settings }, true),
            Cmd::Agent => self.set_page(if self.page == Page::Agent { Page::None } else { Page::Agent }, true),
        }
        None
    }

    fn copy_link(&mut self, i: usize) {
        let url = self.tabs[i].web.as_ref().map(|w| w.url()).filter(|u| !u.is_empty()).unwrap_or_else(|| self.tabs[i].url.clone());
        if util::copy_text(self.hwnd, &url) { self.show_toast("Link copied"); }
    }

    fn on_menu(&mut self, id: u32, tab: Option<TabId>) {
        let acc_at = |a: &App, k: u32| a.st.accounts.get(k as usize).map(|x| x.id);
        match (id, tab) {
            (100..=199, None) => { if let Some(a) = acc_at(self, id - 100) { self.new_tab(a, HOME_URL, true); } }
            (200, _) => self.set_page(Page::Settings, true),
            (300, Some(t)) => { if let Some(w) = self.idx(t).and_then(|i| self.tabs[i].web.as_ref()) { w.reload(); } }
            (301, Some(t)) => {
                if let Some(i) = self.idx(t) {
                    let (a, u) = (self.tabs[i].account, self.tabs[i].url.clone());
                    self.activate(t);
                    self.new_tab(a, &u, true);
                }
            }
            (302, Some(t)) => { if let Some(i) = self.idx(t) { self.copy_link(i); } }
            (303, Some(t)) => {
                // Show this tab next to the focused one.
                if self.focused() == Some(t) && !self.split { self.toggle_split(); return; }
                if !self.split {
                    let Some(cur) = self.panes[0] else { return };
                    self.split = true;
                    self.panes = [Some(cur), Some(t)];
                    self.focus = 1;
                } else if self.panes[0] != Some(t) && self.panes[1] != Some(t) {
                    self.panes[1] = Some(t);
                    self.focus = 1;
                }
                self.touch(t);
                self.set_page(Page::None, false);
                self.apply_layout();
                self.focus_page();
                self.save_soon();
            }
            (304, Some(t)) => self.close_tab(t),
            (305, Some(t)) => {
                // first make it the only tab on screen, or each closed tab would load its neighbour
                self.split = false;
                self.panes = [Some(t), None];
                self.focus = 0;
                let others: Vec<TabId> = self.tabs.iter().map(|x| x.id).filter(|&x| x != t).collect();
                for o in others { self.close_tab(o); }
                self.activate(t);
            }
            (400..=499, Some(t)) => {
                if let (Some(a), Some(i)) = (acc_at(self, id - 400), self.idx(t)) {
                    let u = self.tabs[i].url.clone();
                    let u = if crate::policy::allowed_in_tab(&u) && u.starts_with("https://") { u } else { HOME_URL.into() };
                    self.activate(t);
                    self.new_tab(a, &u, true);
                }
            }
            _ => {}
        }
    }

    fn handle_args(&mut self, args: &[String]) {
        let mut want_new = false;
        let mut account = None;
        let mut urls = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--new-tab" => want_new = true,
                "--agent" => self.set_page(Page::Agent, true),
                crate::ASK => self.ask_toggle(),
                "--account" => { if let Some(n) = it.next() { account = self.st.accounts.iter().find(|x| x.name.eq_ignore_ascii_case(n)).map(|x| x.id); } }
                u if u.starts_with("https://") && crate::policy::allowed_in_tab(u) => urls.push(u.to_string()),
                _ => {}
            }
        }
        let acc = account.unwrap_or_else(|| self.current_account());
        for u in &urls { self.new_tab(acc, u, true); }
        if want_new && urls.is_empty() { self.new_tab(acc, HOME_URL, true); }
    }

    pub fn reload_theme(&mut self) {
        let t = theme::load_suite();
        if t != self.theme {
            self.theme = t;
            crate::apply_window_theme(self.hwnd, t);
            self.invalidate();
            self.push_settings_state();
            self.push_agent_state();
        }
    }

    // ---------- accounts ----------

    pub fn add_account(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() { return; }
        let used: Vec<u32> = self.st.accounts.iter().map(|a| a.color).collect();
        let color = ACCOUNT_COLORS.iter().copied().find(|c| !used.contains(c)).unwrap_or(ACCOUNT_COLORS[self.st.accounts.len() % ACCOUNT_COLORS.len()]);
        let id = self.st.next_account_id;
        self.st.next_account_id += 1;
        self.st.accounts.push(Account { id, name: name.chars().take(32).collect(), color });
        self.save_now();
        // Straight to the sign-in page of the new account.
        self.new_tab(id, HOME_URL, true);
        self.show_toast(&format!("Sign in to {} in this tab", name));
    }

    pub fn remove_account(&mut self, id: u64) {
        if self.st.accounts.len() <= 1 { return; }
        let Some(pos) = self.st.accounts.iter().position(|a| a.id == id) else { return };
        let closing: Vec<TabId> = self.tabs.iter().filter(|t| t.account == id).map(|t| t.id).collect();
        for t in closing { self.close_tab(t); }
        let acc = self.st.accounts.remove(pos);
        // remembered until it is done: closing the app right away must not leave the sign-in behind
        self.st.wipes.push(acc.profile());
        self.save_now();
        self.start_wipe(&acc.profile()); // without an engine right now, the next EnvReady does it
        self.show_toast(&format!("Removed {}", acc.name));
        self.push_settings_state();
    }

    /// Opens a hidden webview on the removed account's profile to clear and delete its data.
    fn start_wipe(&mut self, profile: &str) {
        if let Some(env) = &self.env {
            let name = profile.to_string();
            let _ = web::create_controller(env, self.hwnd, Some(profile), move |res| post(Ev::WipeCtlReady { profile: name, res }));
        }
    }

    pub fn apply_prefs_to_tabs(&self) {
        for t in &self.tabs {
            if let Some(w) = &t.web { w.set_zoom(self.st.prefs.zoom_pct); w.set_scheme(&self.st.prefs.page_scheme); }
        }
    }

    pub fn menu_accounts(&self) -> Vec<(String, u32)> { self.st.accounts.iter().map(|a| (a.name.clone(), a.color)).collect() }
    pub fn tab_account_index(&self, tab: TabId) -> Option<usize> {
        let acc = self.tabs[self.idx(tab)?].account;
        self.st.accounts.iter().position(|a| a.id == acc)
    }

    // ---------- window input ----------

    fn hit(&self, x: f32, y: f32) -> Hit {
        if self.toast_reveal.is_some() && self.renderer.as_ref().and_then(|r| r.toast_rect).is_some_and(|r| r.contains(x, y)) { return Hit::Toast; }
        if y < STRIP_H {
            let l = self.strip_layout();
            for (id, r) in &l.tabs {
                if x > l.tabs_right { break; } // a partly hidden tab must not take the clicks of the "+" button
                if r.contains(x, y) {
                    return if strip::close_rect(r).contains(x, y) { Hit::TabClose(*id) } else { Hit::Tab(*id) };
                }
            }
            if l.plus.contains(x, y) { return Hit::Plus; }
            if l.pick.contains(x, y) { return Hit::Pick; }
            if l.agent.contains(x, y) { return Hit::Agent; }
            if l.split.contains(x, y) { return Hit::Split; }
            if l.gear.contains(x, y) { return Hit::Gear; }
            return Hit::Strip;
        }
        if let Some(d) = self.divider_dip() {
            let grab = R { x: d.x - 3.0, w: d.w + 6.0, ..d }; // a little wider than drawn: easier with a finger
            if grab.contains(x, y) { return Hit::Divider; }
        }
        if self.tabs.is_empty() && self.page == Page::None {
            for (id, r) in self.empty_layout() { if r.contains(x, y) { return Hit::EmptyAccount(id); } }
        }
        Hit::None
    }

    fn dip(&self, x: i32, y: i32) -> (f32, f32) { (x as f32 / self.scale(), y as f32 / self.scale()) }

    pub fn mouse_move(&mut self, px: i32, py: i32) {
        let (x, y) = self.dip(px, py);
        if !self.tracking_leave {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe { let _ = TrackMouseEvent(&mut tme); }
            self.tracking_leave = true;
        }
        match self.drag {
            Drag::Pending { id, x0 } if (x - x0).abs() > 6.0 => { self.drag = Drag::Tab(id); self.invalidate(); }
            Drag::Tab(id) => {
                let l = self.strip_layout();
                let target = l.tabs.iter().filter(|(t, r)| *t != id && x > r.x + r.w / 2.0).count();
                if let Some(i) = self.idx(id)
                    && target != i {
                        let t = self.tabs.remove(i);
                        self.tabs.insert(target.min(self.tabs.len()), t);
                        self.scroll_to_tab(id);
                        self.invalidate();
                    }
            }
            Drag::Divider => {
                let (w, _) = self.client_px();
                self.ratio = (px as f32 / w.max(1) as f32).clamp(0.2, 0.8);
                self.apply_layout();
            }
            _ => {}
        }
        let h = self.hit(x, y);
        if h != self.hover { self.hover = h; self.invalidate(); }
    }

    /// Mouse wheel over the strip: scrolls the tabs when there are more than fit.
    pub fn wheel(&mut self, px: i32, py: i32, delta: i32) {
        let (x, y) = self.dip(px, py);
        if !(0.0..STRIP_H).contains(&y) { return; }
        let to = (self.strip_scroll - delta as f32).clamp(0.0, self.strip_layout().max_scroll);
        if to == self.strip_scroll { return; }
        self.strip_scroll = to;
        self.hover = self.hit(x, y);
        self.invalidate();
    }

    pub fn mouse_leave(&mut self) {
        self.tracking_leave = false;
        if self.hover != Hit::None { self.hover = Hit::None; self.invalidate(); }
    }

    pub fn mouse_down(&mut self, px: i32, py: i32) -> Option<Popup> {
        let (x, y) = self.dip(px, py);
        self.last_press = self.hit(x, y);
        match self.last_press {
            Hit::TabClose(id) => self.close_tab(id),
            Hit::Tab(id) => {
                self.activate(id);
                self.drag = Drag::Pending { id, x0: x };
                unsafe { SetCapture(self.hwnd); }
            }
            Hit::Plus => return self.run_cmd(Cmd::NewTab),
            Hit::Pick => return self.run_cmd(Cmd::NewTabPick),
            Hit::Agent => return self.run_cmd(Cmd::Agent),
            Hit::Split => self.toggle_split(),
            Hit::Gear => return self.run_cmd(Cmd::Settings),
            Hit::Divider => { self.drag = Drag::Divider; unsafe { SetCapture(self.hwnd); } }
            Hit::EmptyAccount(a) => { self.new_tab(a, HOME_URL, true); }
            Hit::Toast => {
                if let Some(p) = self.toast_reveal.take() { util::reveal(&p); }
                self.toast = None;
                self.invalidate();
            }
            Hit::Strip | Hit::None => {}
        }
        None
    }

    pub fn mouse_up(&mut self) {
        let was = self.drag;
        self.drag = Drag::None;
        if was != Drag::None {
            unsafe { let _ = ReleaseCapture(); }
            if matches!(was, Drag::Tab(_) | Drag::Divider) { self.save_soon(); }
            self.invalidate();
            self.focus_page();
        }
    }

    pub fn middle_up(&mut self, px: i32, py: i32) {
        let (x, y) = self.dip(px, py);
        if let Hit::Tab(id) | Hit::TabClose(id) = self.hit(x, y) { self.close_tab(id); }
    }

    pub fn right_up(&mut self, px: i32, py: i32) -> Option<Popup> {
        let (x, y) = self.dip(px, py);
        if let Hit::Tab(id) | Hit::TabClose(id) = self.hit(x, y) {
            let mut p = POINT { x: px, y: py };
            unsafe { let _ = ClientToScreen(self.hwnd, &mut p); }
            return Some(Popup::TabMenu { tab: id, x: p.x, y: p.y });
        }
        None
    }

    /// The second of two quick clicks. On the empty strip it opens a tab; anywhere else it is just
    /// another click (e.g. closing several tabs or pressing "+" quickly).
    pub fn double_click(&mut self, px: i32, py: i32) -> Option<Popup> {
        let (x, y) = self.dip(px, py);
        if self.hit(x, y) != Hit::Strip { return self.mouse_down(px, py); }
        if self.last_press == Hit::Strip { return self.run_cmd(Cmd::NewTab); }
        None
    }

    pub fn wants_sizewe(&self) -> bool { self.hover == Hit::Divider || self.drag == Drag::Divider }

    pub fn on_size(&mut self, minimized: bool) {
        if minimized && !self.minimized { self.minimized_since = Some(Instant::now()); }
        if !minimized { self.minimized_since = None; }
        self.minimized = minimized;
        self.agent_shown();
        if let Some(r) = self.renderer.as_mut() { r.resize(self.hwnd); }
        if let (false, Some(f)) = (minimized, self.focused()) { self.scroll_to_tab(f); }
        self.apply_layout();
    }

    /// The hidden main window is about to be shown. Gives whether maximized, and the browser's arguments.
    pub fn appear(&mut self) -> Option<(bool, String)> { Some((self.hidden.take()?, self.engine_args.clone())) }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi.max(96);
        if let Some(r) = self.renderer.as_mut() { r.set_dpi(self.dpi); }
    }

    pub fn parent_moved(&self) {
        for t in &self.tabs { if t.shown && let Some(w) = &t.web { w.parent_moved(); } }
        if let Some(w) = &self.page_web { w.parent_moved(); }
    }

    // ---------- memory saver: engine restart ----------

    pub fn engine_restart_needed(&self) -> bool { self.engine_args != self.wanted_engine_args() }

    /// Applies new browser flags: closes every webview (tabs keep title, URL and account and reload),
    /// waits for the old browser process to exit, then starts a new environment with the new flags.
    pub fn restart_engine(&mut self) {
        if self.old_env.is_some() { return; }
        let Some(env) = self.env.take() else { return };
        for t in self.tabs.iter_mut() {
            if let Some(w) = t.web.take() {
                let url = w.url();
                if url.starts_with("https://") && crate::policy::allowed_in_tab(&url) { t.url = url; }
                w.close();
            }
            if let Some((a, d)) = t.popup.take() { unsafe { let _ = a.SetHandled(true); let _ = d.Complete(); } }
            t.creating = false; t.shown = false; t.sleeping = false; t.sleep_pending = false; t.low_mem = false;
            t.hidden_at = None; t.slept_at = None; t.discarded = true; t.loading = false;
        }
        if let Some(w) = self.page_web.take() { w.close(); }
        self.page_creating = false;
        self.old_env = Some((self.env_gen, env));
        self.env_gen += 1;
        unsafe { SetTimer(Some(self.hwnd), TIMER_ENGINE, 5000, None); }
        self.show_toast("Restarting the browser engine…");
        self.save_now();
    }

    fn on_engine_exited(&mut self, generation: u32) {
        match &self.old_env { Some((g, _)) if *g == generation => {}, _ => return }
        self.old_env = None;
        unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_ENGINE); }
        self.engine_args = self.wanted_engine_args();
        if let Err(e) = web::create_env(self.env_gen, &self.engine_args) {
            self.show_toast(&format!("Engine restart failed ({}): restart Cosmos AI", e.code()));
        } else {
            self.show_toast("Memory saver applied");
        }
    }

    // ---------- painting ----------

    pub fn paint(&mut self) {
        let Some(mut r) = self.renderer.take() else { return };
        let t0 = Instant::now();
        let pal = self.theme.pal();
        let focused = self.focused();
        // with one account its name would only repeat on every tab: show it when there are several
        let names = self.st.accounts.len() > 1;
        let tabs: Vec<TabView> = self.tabs.iter().map(|t| {
            let acc = self.account(t.account);
            TabView {
                id: t.id,
                account: if names { acc.map(|a| a.name.clone()).unwrap_or_default() } else { String::new() },
                color: acc.map(|a| a.color).unwrap_or(pal.accent),
                title: t.title.clone(),
                loading: t.loading,
                focused: Some(t.id) == focused,
                visible: self.panes.contains(&Some(t.id)),
                sleeping: t.sleeping,
                discarded: t.discarded && !t.creating,
            }
        }).collect();
        let s = self.scale();
        let panes = if self.page != Page::None {
            let c = self.content_px();
            vec![(R { x: 0.0, y: c.top as f32 / s, w: c.right as f32 / s, h: (c.bottom - c.top) as f32 / s }, if self.page == Page::Agent { "Opening the local AI…" } else { "Opening Settings…" }.to_string())]
        } else {
            self.pane_rects().into_iter().map(|(id, rc)| {
                let name = self.idx(id).and_then(|i| self.account(self.tabs[i].account)).map(|a| a.name.clone()).unwrap_or_default();
                (R { x: rc.left as f32 / s, y: rc.top as f32 / s, w: (rc.right - rc.left) as f32 / s, h: (rc.bottom - rc.top) as f32 / s }, format!("Opening claude.ai · {name}…"))
            }).collect()
        };
        let empty = if self.tabs.is_empty() && self.page == Page::None {
            Some(self.empty_layout().into_iter().filter_map(|(id, rr)| self.account(id).map(|a| (id, a.name.clone(), a.color, rr))).collect())
        } else { None };
        let view = View {
            pal,
            tabs,
            layout: self.strip_layout(),
            hover: self.hover,
            dragging: if let Drag::Tab(id) = self.drag { Some(id) } else { None },
            split_on: self.split,
            page: self.page,
            empty,
            panes,
            divider: self.divider_dip(),
            toast: self.toast.as_deref(),
            toast_action: self.toast_reveal.is_some(),
        };
        let lost = matches!(r.paint(self.hwnd, &view), Ok(false));
        self.renderer = Some(r);
        // once, so that a device that can't come back doesn't cause endless painting
        if lost && !self.repainting { self.invalidate(); }
        self.repainting = lost;
        if let Some(p) = self.perf.as_mut() { p.frame(t0.elapsed().as_secs_f64() * 1000.0); }
    }
}
