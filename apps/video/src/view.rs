//! View state restore (SUITE.md "Window & view state restore"): the panel layout and sizes, the
//! Library page, timeline zoom and scroll, and the last project (offered on a "Reopen last
//! project" card, never opened by itself). Stored in %LOCALAPPDATA%\GalaxyStudio\Video\view.json
//! through the suite's shared helper (apps/common/window_state), which also handles
//! `--reset-window` and the suite-wide "Remember window size and position" switch.
//! The window's own size, position, monitor and maximized state are restored in main.rs.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui_dock::{DockState, Node, NodeIndex, Split, TabIndex};
use galaxy_window_state::view::Store;
use serde::{Deserialize, Serialize};

use crate::app::{App, LibTab, Tab};

/// One node of the dock's binary tree, in the tree's own index order (children of i at 2i+1, 2i+2).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum DockNode {
    Empty,
    /// Tabs (see `tab_code`) and the index of the active one.
    Leaf(Vec<u8>, usize),
    /// Stacked top/bottom; the fraction is the top pane's share.
    Vertical(f32),
    /// Side by side; the fraction is the left pane's share.
    Horizontal(f32),
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ViewState {
    pub dock: Vec<DockNode>,
    pub lib_tab: u8,
    /// Timeline zoom (pixels per second), horizontal scroll (s) and vertical scroll (points).
    pub zoom: f32,
    pub scroll: f64,
    pub vscroll: f32,
    /// The project that was open last (saved or opened from a file).
    pub last_project: String,
}

fn tab_code(t: Tab) -> u8 { match t { Tab::Library => 0, Tab::Viewer => 1, Tab::Inspector => 2, Tab::Timeline => 3, Tab::Deliver => 4 } }
fn tab_of(c: u8) -> Option<Tab> { Some(match c { 0 => Tab::Library, 1 => Tab::Viewer, 2 => Tab::Inspector, 3 => Tab::Timeline, 4 => Tab::Deliver, _ => return None }) }
const ALL_TABS: [Tab; 5] = [Tab::Library, Tab::Viewer, Tab::Inspector, Tab::Timeline, Tab::Deliver];

/// The main surface of the dock as plain data (floating windows aren't kept: their tabs return
/// to the layout on the next start).
pub fn save_dock(d: &DockState<Tab>) -> Vec<DockNode> {
    let mut v: Vec<DockNode> = d.main_surface().iter().map(|n| match n {
        Node::Empty => DockNode::Empty,
        Node::Leaf(l) => DockNode::Leaf(l.tabs.iter().map(|t| tab_code(*t)).collect(), l.active.0),
        Node::Vertical(s) => DockNode::Vertical(s.fraction),
        Node::Horizontal(s) => DockNode::Horizontal(s.fraction),
    }).collect();
    while v.last() == Some(&DockNode::Empty) { v.pop(); }
    v
}

/// Rebuild a saved layout. None (use the default) if it's damaged or a tab appears twice;
/// tabs missing from it (e.g. one was in a floating window) are added to the first pane.
pub fn load_dock(nodes: &[DockNode]) -> Option<DockState<Tab>> {
    if nodes.is_empty() || nodes.len() > 63 { return None; }
    let mut seen = Vec::new();
    for n in nodes {
        match n {
            DockNode::Leaf(tabs, _) => {
                if tabs.is_empty() { return None; }
                for c in tabs { let t = tab_of(*c)?; if seen.contains(&t) { return None; } seen.push(t); }
            }
            DockNode::Vertical(f) | DockNode::Horizontal(f) => if !(0.02..=0.98).contains(f) { return None; },
            DockNode::Empty => {}
        }
    }
    let mut d = DockState::new(vec![Tab::Viewer]);
    build(&mut d, nodes, 0, NodeIndex::root())?;
    let missing: Vec<Tab> = ALL_TABS.into_iter().filter(|t| !seen.contains(t)).collect();
    if !missing.is_empty() {
        let first = d.main_surface().iter().position(|n| n.is_leaf())?;
        if let Some(l) = d.main_surface_mut()[NodeIndex(first)].get_leaf_mut() { l.tabs.extend(missing); }
    }
    Some(d)
}

/// Turn the placeholder leaf at `at` into saved node `i` (splitting it for parents, depth-first).
fn build(d: &mut DockState<Tab>, nodes: &[DockNode], i: usize, at: NodeIndex) -> Option<()> {
    let tree = d.main_surface_mut();
    match nodes.get(i)? {
        DockNode::Empty => None,
        DockNode::Leaf(tabs, active) => {
            let l = tree[at].get_leaf_mut()?;
            l.tabs = tabs.iter().filter_map(|c| tab_of(*c)).collect();
            l.active = TabIndex((*active).min(l.tabs.len() - 1));
            Some(())
        }
        n @ (DockNode::Vertical(f) | DockNode::Horizontal(f)) => {
            // Right/Below keep the old node as the left/top child, so the saved fraction applies as is.
            let split = if matches!(n, DockNode::Vertical(_)) { Split::Below } else { Split::Right };
            let [a, b] = tree.split(at, split, *f, Node::leaf(Tab::Viewer));
            build(d, nodes, 2 * i + 1, a)?;
            build(d, nodes, 2 * i + 2, b)
        }
    }
}

/// Keeps view.json up to date without writing on every frame of a scroll gesture.
pub struct ViewKeeper {
    store: Store<ViewState>,
    last_check: Instant,
    /// The state read at start (zoom/scroll to bring back with "Reopen last project").
    pub restored: ViewState,
}

impl ViewKeeper {
    /// Read view.json and apply the layout, Library page and timeline zoom/scroll to `app`.
    pub fn load(app: &mut App) -> Self {
        let (store, v) = Store::<ViewState>::load(crate::APP_ID);
        if let Some(d) = load_dock(&v.dock) { app.dock = d; }
        app.lib_tab = match v.lib_tab { 1 => LibTab::Effects, 2 => LibTab::Titles, 3 => LibTab::Transitions, _ => LibTab::Media };
        if v.zoom.is_finite() && v.zoom >= 2.0 { app.px_per_sec = v.zoom.min(1200.0); }
        app.scroll = v.scroll.max(0.0);
        app.vscroll = v.vscroll.max(0.0);
        let last = PathBuf::from(&v.last_project);
        app.reopen_offer = (!v.last_project.is_empty() && last.is_file()).then_some(last);
        app.reopen_view = (app.px_per_sec, app.scroll, app.vscroll);
        ViewKeeper { store, last_check: Instant::now(), restored: v }
    }

    fn current(&self, app: &App) -> ViewState {
        ViewState {
            dock: save_dock(&app.dock),
            lib_tab: match app.lib_tab { LibTab::Media => 0, LibTab::Effects => 1, LibTab::Titles => 2, LibTab::Transitions => 3 },
            zoom: app.px_per_sec,
            scroll: app.scroll,
            vscroll: app.vscroll,
            // "Not now" on the card only hides it: the last project is still offered next time
            last_project: app.project_path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| self.restored.last_project.clone()),
        }
    }

    /// After a frame: write if something changed, at most once a second (`force` on close).
    /// Only runs when a frame runs anyway, so it never wakes the CPU by itself.
    pub fn tick(&mut self, app: &App, force: bool) {
        if !force && self.last_check.elapsed() < Duration::from_secs(1) { return; }
        self.last_check = Instant::now();
        let v = self.current(app);
        self.store.update(&v);
    }
}
