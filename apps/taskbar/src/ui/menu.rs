//! Right-click menus in the suite style (SUITE.md "Context menus"): rounded 16 px card on
//! #121214 with a 1 px #2A2A30 border and shadow, 40 px rows with a Fluent icon, label and
//! shortcut, a blue hover pill, red destructive rows, a 120 ms fade/scale-in and keyboard
//! navigation (Up/Down/Enter/Escape). Never a plain Win32 menu; the real shell menu only opens
//! from the last "Show more options" row.

use std::time::Instant;

use egui::{Align2, Color32, FontId, Id, Rect, Sense, Stroke, TextureId, pos2, vec2};

use super::peek::MARGIN;
use super::pal;

#[derive(Clone, Debug)]
pub enum Cmd {
    NewWindow(String),
    Pin(String),
    Unpin(String),
    OpenLocation(String),
    CloseGroup(String),
    /// End the app at once, without asking it to save (like Windows' own "End task").
    EndTask(String),
    Settings,
    TaskManager,
    ToggleWindowsTaskbar,
    Quit,
    RestoreExplorer,
    /// The real shell context menu of this parsing name (file path or shell:AppsFolder\id).
    MoreOptions(String),
    LaunchApp(String),
    PinApp { name: String, id: String },
    /// Search history: open an entry again / forget it.
    OpenRecent(crate::search_recent::Kind, String),
    RemoveRecent(crate::search_recent::Kind, String),
    /// Cosmos Tasks (the suite's task manager), when installed.
    GalaxyTasks,
    /// "Performance" in the Now Bar on / off.
    NowPerformance,
    /// Cosmos Settings on its Taskbar page.
    GalaxySettingsTaskbar,
    /// Start menu: pin / unpin (index), uninstall (via Cosmos Settings or Windows Settings).
    PinStart { name: String, id: String },
    UnpinStart(usize),
    Uninstall(String),
    Lock,
    /// One of the Start button's right-click entries (startmenu::winx).
    WinX(&'static str),
    /// "Shut down or sign out" submenu.
    PowerMenu,
    Sleep,
    AskRestart,
    AskShutDown,
    Restart,
    ShutDown,
    SignOut,
    Cancel,
}

pub struct Entry { pub icon: &'static str, pub label: String, pub cmd: Cmd, pub danger: bool }

pub struct Menu {
    pub title: Option<String>, pub icon: Option<TextureId>, pub entries: Vec<Option<Entry>>, pub opened: Instant,
    /// Where it was opened (window points): it grows from there. None = from its centre.
    pub origin: Option<egui::Pos2>,
}

/// Hover row over glass: the accent at 18 % (One UI selected state).
const DANGER: Color32 = super::tok::DESTRUCTIVE;
const W: f32 = 272.0;
const ROW: f32 = 40.0;
const HEAD: f32 = 48.0;
const SEP: f32 = 9.0;

impl Menu {
    pub fn new(title: Option<String>, icon: Option<TextureId>, entries: Vec<Option<Entry>>) -> Self {
        Menu { title, icon, entries, opened: Instant::now(), origin: None }
    }
    pub fn size(&self) -> egui::Vec2 {
        let rows: f32 = self.entries.iter().map(|e| if e.is_some() { ROW } else { SEP }).sum();
        vec2(self.width() + 2.0 * MARGIN, rows + 12.0 + if self.title.is_some() { HEAD } else { 0.0 } + 2.0 * MARGIN)
    }

    /// Card width: 272 px, wider when a label (plus its shortcut) or the title wouldn't fit, so
    /// nothing is cut or runs into the shortcut (long app names, "Quit and restore Windows
    /// taskbar"). Estimated from the text length (Segoe UI 14 px ≈ 7.2 px per character on
    /// average), which errs wide; capped so a huge title can't make a huge menu.
    fn width(&self) -> f32 {
        let est = |t: &str, px: f32| t.chars().count() as f32 * px;
        let rows = self.entries.iter().flatten().map(|e| {
            let sc = shortcut(&e.cmd);
            6.0 + 44.0 + est(&e.label, 7.2) + if sc.is_empty() { 0.0 } else { 16.0 + est(sc, 6.0) } + 12.0 + 6.0
        }).fold(0.0f32, f32::max);
        let title = self.title.as_deref().map_or(0.0, |t| 18.0 + if self.icon.is_some() { 34.0 } else { 0.0 } + est(t, 8.0) + 18.0);
        rows.max(title).clamp(W, 400.0).ceil()
    }
}

/// Shortcut hint on the right of a row.
fn shortcut(c: &Cmd) -> &'static str {
    match c { Cmd::TaskManager => "Ctrl+Shift+Esc", Cmd::NewWindow(_) => "Shift+click", _ => "" }
}

pub fn draw(ui: &mut egui::Ui, m: &Menu, out: &mut Option<Cmd>) {
    let p = pal();
    // scale 0.92 → 1 + fade from the point it was opened at (140 ms decelerate; 80 ms fade only
    // with reduced motion)
    let motion = crate::surface::motion::full();
    let t = (m.opened.elapsed().as_secs_f32() / if motion { crate::surface::motion::MENU_S } else { crate::surface::motion::REDUCED_S }).min(1.0);
    if t < 1.0 { ui.ctx().request_repaint(); }
    let e = if motion { crate::surface::motion::decelerate(t) } else { t };
    ui.multiply_opacity(e.max(0.05));
    let full = ui.max_rect().shrink(MARGIN);
    let k = if motion { 0.92 + 0.08 * e } else { 1.0 };
    let o = m.origin.map(|o| full.clamp(o)).unwrap_or(full.center());
    let card = Rect::from_min_max(o + (full.min - o) * k, o + (full.max - o) * k);
    super::glass(ui.painter(), card, 16.0, super::Level::Menu);

    // keyboard: Up/Down move a highlight over the rows, Enter runs it (reset for every new menu)
    let rows: Vec<usize> = m.entries.iter().enumerate().filter(|(_, e)| e.is_some()).map(|(i, _)| i).collect();
    let sel_id = Id::unique(("menu-sel", m.opened));
    let mut sel: Option<usize> = ui.ctx().data(|d| d.get_temp(sel_id)).flatten();
    let (up, down, enter) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter)));
    if (down || up) && !rows.is_empty() {
        let pos = sel.and_then(|s| rows.iter().position(|&r| r == s));
        let n = rows.len();
        let next = match (pos, down) { (None, true) => 0, (None, false) => n - 1, (Some(p), true) => (p + 1) % n, (Some(p), false) => (p + n - 1) % n };
        sel = Some(rows[next]);
    }

    let mut y = card.top() + 6.0;
    if let Some(title) = &m.title {
        let mut x = card.left() + 18.0;
        if let Some(tex) = m.icon {
            ui.painter().image(tex, Rect::from_center_size(pos2(x + 12.0, y + HEAD / 2.0), vec2(24.0, 24.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            x += 34.0;
        }
        ui.painter().text(pos2(x, y + HEAD / 2.0), Align2::LEFT_CENTER, title, FontId::new(15.0, egui::FontFamily::Name("bold".into())), p.text);
        y += HEAD;
    }
    for (i, e) in m.entries.iter().enumerate() {
        let Some(e) = e else {
            ui.painter().hline((card.left() + 16.0)..=(card.right() - 16.0), y + SEP / 2.0, Stroke::new(1.0, p.line));
            y += SEP;
            continue;
        };
        let row = Rect::from_min_size(pos2(card.left() + 6.0, y), vec2(card.width() - 12.0, ROW));
        let r = ui.interact(row, Id::unique(("menu", i)), Sense::click());
        if r.hovered() { sel = Some(i); }
        let hot = sel == Some(i);
        if hot { ui.painter().rect_filled(row.shrink2(vec2(0.0, 2.0)), 12.0, if e.danger { DANGER.gamma_multiply(0.18) } else { super::selected_fill() }); }
        let col = if e.danger { DANGER } else if hot { p.accent_text } else { p.text };
        ui.painter().text(pos2(row.left() + 22.0, row.center().y), Align2::CENTER_CENTER, e.icon, FontId::proportional(15.0), col);
        ui.painter().text(pos2(row.left() + 44.0, row.center().y), Align2::LEFT_CENTER, &e.label, FontId::proportional(14.0), col);
        let sc = shortcut(&e.cmd);
        if !sc.is_empty() { ui.painter().text(pos2(row.right() - 12.0, row.center().y), Align2::RIGHT_CENTER, sc, FontId::proportional(11.5), p.muted); }
        if r.clicked() || (enter && hot) { *out = Some(e.cmd.clone()); }
        y += ROW;
    }
    ui.ctx().data_mut(|d| d.insert_temp(sel_id, sel));
}
