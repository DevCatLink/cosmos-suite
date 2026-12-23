//! App state, background jobs and the actions every tab shares (end, efficiency, admin helper,
//! confirmation dialog, toasts).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use crate::monitor::{Monitor, Snapshot};
use crate::perf::Perf;
use crate::settings::Settings;
use crate::sys::procs::Proc;
use crate::sys::services::{self, Service};
use crate::sys::startup;
use crate::sys::{actions, elevate, galaxy, hotkey, ifeo, shell};

/// The pages in the side menu (laid out like Windows Task Manager).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab { Processes, Performance, Startup, Details, Services, Slow, Galaxy, Options }

impl Tab {
    /// The side menu: Task Manager's own pages, then ours; Settings sits at the bottom.
    pub const MAIN: [Tab; 5] = [Tab::Processes, Tab::Performance, Tab::Startup, Tab::Details, Tab::Services];
    pub const EXTRA: [Tab; 2] = [Tab::Slow, Tab::Galaxy];
    pub fn name(self) -> &'static str {
        match self {
            Tab::Processes => "Processes", Tab::Performance => "Performance", Tab::Startup => "Startup apps", Tab::Details => "Details",
            Tab::Services => "Services", Tab::Slow => "Speed up", Tab::Galaxy => "Cosmos apps", Tab::Options => "Settings",
        }
    }
    /// Segoe Fluent Icons glyph.
    pub fn icon(self) -> &'static str {
        match self {
            Tab::Processes => "\u{E71D}", Tab::Performance => "\u{E9D9}", Tab::Startup => "\u{EC4A}", Tab::Details => "\u{E8FD}",
            Tab::Services => "\u{EA86}", Tab::Slow => "\u{E945}", Tab::Galaxy => "\u{E74C}", Tab::Options => "\u{E713}",
        }
    }
    /// Pages whose list the search box filters.
    pub fn searchable(self) -> bool { matches!(self, Tab::Processes | Tab::Startup | Tab::Details | Tab::Services) }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Col { Name, Cpu, Ram, Disk, Net, Gpu, Npu, Power }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Resource { Cpu, Memory, Disk, Net(usize), Gpu, Npu, Battery }

#[derive(Clone, Debug)]
pub enum Act {
    End { pid: u32, create: i64 },
    EndGroup { pids: Vec<(u32, i64)> },
    EndTree { pid: u32, create: i64 },
    Service { name: String, c: services::Control },
    Ifeo(bool),
}

pub struct Confirm { pub title: String, pub body: Vec<String>, pub button: String, pub danger: bool, pub admin: bool, pub act: Act }

enum Done {
    Toast(String),
    Startup(Vec<startup::Item>),
    Services(Vec<Service>),
    /// Re-read the Task Manager replacement state.
    Ifeo,
    Icon(Arc<str>, Option<crate::sys::icons::Icon>),
    Many(Vec<Done>),
}

pub struct App {
    /// Cosmos Update: chip, Updates card (Options), install on exit.
    pub upd: galaxy_update::ui::Updater,
    /// Close at the end of this frame (restart to update / roll back).
    pub quit: bool,
    pub hwnd: isize,
    pub ctx: egui::Context,
    pub monitor: Monitor,
    pub snap: Arc<Snapshot>,
    pub tab: Tab,
    pub settings: Settings,
    pub perf: Perf,
    pub search: String,
    pub sort: (Col, bool),
    pub expanded: HashSet<u32>,
    pub selected: Option<(u32, i64)>,
    pub details: Option<(u32, i64, Option<String>)>,
    pub resource: Resource,
    pub confirm: Option<Confirm>,
    /// "Set affinity": the processes and the cores ticked so far.
    pub affinity: Option<(Vec<Proc>, usize)>,
    /// Bring the selected row into view on the Details page once.
    pub reveal: bool,
    pub toast: Option<(String, Instant)>,
    pub startup: Option<Vec<startup::Item>>,
    pub services: Option<Arc<Vec<Service>>>,
    /// Selected rows and sort order (column, descending) of the other tables.
    pub startup_sel: Option<startup::Key>,
    pub svc_sel: Option<String>,
    pub svc_sort: (usize, bool),
    pub details_sort: (usize, bool),
    /// "Run new task" dialog: command and "as administrator".
    pub run: Option<(String, bool)>,
    pub busy: usize,
    pub ifeo_active: bool,
    pub ifeo_other: Option<String>,
    pub elevated: bool,
    pub debugger_mode: bool,
    pub galaxy: Vec<galaxy::OnDisk>,
    pub galaxy_at: Option<Instant>,
    pub boot_ticks: i64,
    pub translucent_ok: bool,
    /// Direct3D adapter name as Windows shows it.
    pub gpu_name: String,
    pub backdrop: usize,
    pub palette: usize,
    pub visible: bool,
    pub focused: bool,
    /// "Speed up" sheet open.
    pub speedup: bool,
    /// App icons by exe path; `icon_pending` = being read; `icon_failed` = (tries, when) so a
    /// failed read is retried later instead of keeping the letter tile for good.
    pub icons: HashMap<Arc<str>, egui::TextureHandle>,
    icon_pending: HashSet<Arc<str>>,
    icon_failed: HashMap<Arc<str>, (u8, Instant)>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl App {
    pub fn new(hwnd: isize, ctx: egui::Context, start: Instant, debugger_mode: bool) -> Self {
        let settings = Settings::load();
        let (tx, rx) = channel();
        let (backdrop, palette) = crate::ui::load_look();
        let uptime = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } as i64 * 10_000;
        App {
            upd: galaxy_update::ui::Updater::new("Tasks", env!("CARGO_PKG_VERSION")), quit: false,
            hwnd, monitor: Monitor::new(ctx.clone()), ctx, snap: Arc::new(Snapshot::default()), tab: Tab::Processes, settings, perf: Perf::new(start),
            search: String::new(), sort: (Col::Cpu, true), expanded: HashSet::new(), selected: None, details: None, resource: Resource::Cpu,
            confirm: None, affinity: None, reveal: false, toast: None, startup: None, services: None, startup_sel: None, svc_sel: None, svc_sort: (0, false), details_sort: (0, false), run: None, busy: 0,
            ifeo_active: ifeo::active(), ifeo_other: ifeo::other(), elevated: shell::elevated(), debugger_mode,
            galaxy: vec![], galaxy_at: None, boot_ticks: shell::now_ticks() - uptime,
            translucent_ok: false, gpu_name: String::new(), backdrop, palette, visible: true, focused: true,
            speedup: false, icons: HashMap::new(), icon_pending: HashSet::new(), icon_failed: HashMap::new(), tx, rx,
        }
    }

    /// Per frame: pick up the newest sample and finished jobs.
    pub fn poll(&mut self) {
        self.snap = self.monitor.snap();
        while let Ok(d) = self.rx.try_recv() {
            if !matches!(d, Done::Icon(..)) { self.busy = self.busy.saturating_sub(1); }
            self.apply(d);
        }
        self.monitor.want_conns(matches!(self.tab, Tab::Processes));
    }

    fn apply(&mut self, d: Done) {
        match d {
            Done::Toast(t) => if !t.is_empty() { self.toast(t) },
            Done::Startup(v) => self.startup = Some(v),
            Done::Services(v) => self.services = Some(v.into()),
            Done::Ifeo => { self.ifeo_active = ifeo::active(); self.ifeo_other = ifeo::other(); }
            Done::Many(v) => for d in v { self.apply(d); },
            Done::Icon(path, icon) => {
                self.icon_pending.remove(&path);
                match icon {
                    Some(i) => {
                        let img = if i.premultiplied { egui::ColorImage::from_rgba_premultiplied([i.w, i.h], &i.rgba) }
                            else { egui::ColorImage::from_rgba_unmultiplied([i.w, i.h], &i.rgba) };
                        let tex = self.ctx.load_texture(format!("icon:{path}"), img, egui::TextureOptions::LINEAR);
                        self.icon_failed.remove(&path);
                        self.icons.insert(path, tex);
                    }
                    None => { let e = self.icon_failed.entry(path).or_insert((0, Instant::now())); *e = (e.0 + 1, Instant::now()); }
                }
            }
        }
    }

    /// The graphics device was replaced: every texture is gone, so the icons are read again.
    pub fn drop_textures(&mut self) { self.icons.clear(); }

    pub fn toast(&mut self, t: impl Into<String>) { self.toast = Some((t.into(), Instant::now())); }

    /// Run blocking work on a worker thread; its result comes back through `poll`.
    fn job(&mut self, f: impl FnOnce() -> Done + Send + 'static) {
        self.busy += 1;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let _ = std::thread::Builder::new().name("job".into()).spawn(move || {
            let _com = shell::Com::new();
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    pub fn open_tab(&mut self, t: Tab) {
        if t != self.tab { self.search.clear(); }
        self.tab = t;
        match t {
            Tab::Startup if self.startup.is_none() => self.refresh_startup(),
            Tab::Services if self.services.is_none() => self.refresh_services(),
            Tab::Options => { self.ifeo_active = ifeo::active(); self.ifeo_other = ifeo::other(); }
            _ => {}
        }
    }

    /// The app's icon if loaded; starts loading it otherwise (worker thread, once per exe).
    pub fn icon(&mut self, pid: u32, path: &Arc<str>) -> Option<egui::TextureHandle> {
        if let Some(t) = self.icons.get(path) { return Some(t.clone()); }
        // after a failure: retry after 30 s, at most 3 tries
        if self.icon_failed.get(path).is_some_and(|(n, at)| *n >= 3 || at.elapsed().as_secs() < 30) { return None; }
        // a few at a time: scrolling a long list must not start a thread per row
        if self.icon_pending.len() >= 4 { return None; }
        if self.icon_pending.insert(path.clone()) {
            let p = path.clone();
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            // not a counted job: icons shouldn't show the busy spinner
            let _ = std::thread::Builder::new().name("icon".into()).spawn(move || {
                let _com = shell::Com::new();
                let icon = crate::sys::icons::app_icon(pid, &p);
                let _ = tx.send(Done::Icon(p, icon));
                ctx.request_repaint();
            });
        }
        None
    }

    /// Change the suite-wide look (suite.json "backdrop"); every Cosmos app follows it.
    pub fn set_backdrop(&mut self, i: usize) {
        let path = shell::suite_dir().join("suite.json");
        // other apps keep their keys in this file: never replace one that exists but can't be read
        let mut j = match std::fs::read(&path) {
            Ok(b) => match serde_json::from_slice::<serde_json::Value>(&b) {
                Ok(v) if v.is_object() => v,
                _ => { self.toast("The shared look settings (suite.json) can't be read, so nothing was changed."); return; }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
            Err(e) => { self.toast(format!("Couldn't read the shared look settings: {e}")); return; }
        };
        j["backdrop"] = serde_json::json!(crate::ui::BACKDROPS[i]);
        let _ = std::fs::create_dir_all(shell::suite_dir());
        let tmp = path.with_extension("json.tasks.tmp");
        if let Err(e) = std::fs::write(&tmp, serde_json::to_vec_pretty(&j).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &path)) {
            self.toast(format!("Couldn't save the look: {e}"));
            return;
        }
        shell::announce_suite_change();
        self.backdrop = i;
    }

    pub fn refresh_startup(&mut self) { self.job(|| Done::Startup(startup::list())); }
    pub fn refresh_services(&mut self) { self.job(|| Done::Services(services::list())); }

    // ---- process actions

    pub fn ask_end(&mut self, p: &Proc) {
        if let Err(e) = actions::protected(p) { self.toast(e); return; }
        let what = if p.what.is_empty() { String::new() } else { format!("{}.", p.what) };
        self.confirm = Some(Confirm {
            title: format!("End {}?", p.label()),
            body: vec![what, "Unsaved work in it will be lost.".into()].into_iter().filter(|s| !s.is_empty()).collect(),
            button: "End task".into(), danger: true, admin: false, act: Act::End { pid: p.pid, create: p.create },
        });
    }

    pub fn ask_end_group(&mut self, members: &[Proc]) {
        let Some(root) = members.first() else { return };
        if let Err(e) = actions::protected(root) { self.toast(e); return; }
        let pids: Vec<(u32, i64)> = members.iter().filter(|p| actions::protected(p).is_ok()).map(|p| (p.pid, p.create)).collect();
        let skipped = members.len() - pids.len();
        let mut body = vec![format!("Ends all {} processes of this app. Unsaved work will be lost.", pids.len())];
        if skipped > 0 { body.push(format!("{skipped} protected process(es) stay running.")); }
        self.confirm = Some(Confirm { title: format!("End {}?", root.label()), body, button: "End task".into(), danger: true, admin: false, act: Act::EndGroup { pids } });
    }

    pub fn ask_end_tree(&mut self, p: &Proc) {
        if let Err(e) = actions::protected(p) { self.toast(e); return; }
        self.confirm = Some(Confirm {
            title: format!("End {} and everything it started?", p.label()),
            body: vec!["Every process it started (and theirs) ends too. Protected processes are skipped.".into()],
            button: "End process tree".into(), danger: true, admin: false, act: Act::EndTree { pid: p.pid, create: p.create },
        });
    }

    pub fn efficiency(&mut self, p: &Proc, on: bool) {
        if on && let Err(e) = actions::protected(p) { self.toast(e); return; }
        match actions::set_efficiency(p.pid, p.create, on) {
            Ok(()) => self.toast(if on { format!("{}: efficiency mode on ({}low clocks, idle priority)", p.label(), if galaxy_device_info::device().mixed_cores() { "efficiency cores, " } else { "" }) } else { format!("{}: efficiency mode off", p.label()) }),
            Err(e) => self.toast(e),
        }
    }

    /// Efficiency mode for a whole app (every process of it that isn't protected), like Task Manager.
    pub fn efficiency_many(&mut self, members: &[Proc], on: bool) {
        let Some(root) = members.first() else { return };
        if members.len() == 1 { return self.efficiency(root, on); }
        let mut errs = vec![];
        let mut n = 0;
        for p in members.iter().filter(|p| !on || actions::protected(p).is_ok()) {
            match actions::set_efficiency(p.pid, p.create, on) { Ok(()) => n += 1, Err(e) => errs.push(e) }
        }
        if n == 0 { self.toast(errs.first().cloned().unwrap_or_default()); }
        else { self.toast(format!("{}: efficiency mode {} for {n} process(es)", root.label(), if on { "on" } else { "off" })); }
    }

    pub fn priority(&mut self, p: &Proc, pr: actions::Priority) {
        match actions::set_priority(p.pid, p.create, pr) { Ok(()) => self.toast(format!("{}: priority {}", p.label(), pr.name())), Err(e) => self.toast(e) }
    }

    pub fn restart(&mut self, p: &Proc) {
        let p = p.clone();
        self.job(move || Done::Toast(match actions::restart(&p) { Ok(()) => format!("{} restarted", p.label()), Err(e) => e }));
    }

    /// Ask which cores an app may use (starts with the ones its main process has now).
    pub fn ask_affinity(&mut self, p: &Proc, group: &[Proc]) {
        let list: Vec<Proc> = if group.len() > 1 { group.iter().filter(|p| actions::protected(p).is_ok()).cloned().collect() } else { vec![p.clone()] };
        match actions::affinity(p.pid, p.create) { Ok((now, _)) => self.affinity = Some((list, now)), Err(e) => self.toast(e) }
    }

    pub fn set_affinity(&mut self, list: &[Proc], mask: usize) {
        let mut errs = vec![];
        for p in list { if let Err(e) = actions::set_affinity(p.pid, p.create, mask) && e != actions::GONE { errs.push(e); } }
        let Some(p) = list.first() else { return };
        self.toast(errs.into_iter().next().unwrap_or_else(|| format!("{}: may use {} of {} cores", p.label(), mask.count_ones(), actions::all_cores().count_ones())));
    }

    /// Show a process on the Details page.
    pub fn go_to_details(&mut self, p: &Proc) {
        self.selected = Some((p.pid, p.create));
        self.search.clear();
        self.reveal = true;
        self.open_tab(Tab::Details);
    }

    pub fn open_details(&mut self, p: &Proc) { self.details = Some((p.pid, p.create, actions::command_line(p.pid))); }

    // ---- confirm dialog

    pub fn accept(&mut self, act: Act) {
        let owner = self.hwnd;
        match act {
            Act::End { pid, create } => match actions::end(pid, create) { Ok(()) => self.toast("Ended"), Err(e) => self.toast(e) },
            Act::EndGroup { pids } => {
                // helpers often end by themselves as soon as their app does: that's no error
                let mut errs: Vec<String> = pids.iter().filter_map(|(p, c)| actions::end(*p, *c).err()).filter(|e| e != actions::GONE).collect();
                errs.dedup();
                self.toast(if errs.is_empty() { "Ended".to_string() } else { errs.join("\n") });
            }
            Act::EndTree { pid, create } => {
                let all = self.snap.procs.clone();
                match all.iter().find(|p| p.pid == pid && p.create == create) {
                    Some(p) => match actions::end_tree(p, &all) { Ok(n) => self.toast(format!("Ended {n} process(es)")), Err(e) => self.toast(e) },
                    None => self.toast("It already ended."),
                }
            }
            Act::Service { name, c } => self.job(move || {
                let msg = match elevate::admin(&format!("svc.{}", c.id()), &name, owner) {
                    Ok(()) => format!("{name}: {}", match c { services::Control::Start => "started", services::Control::Stop => "stopped", services::Control::Restart => "restarted" }),
                    Err(e) if e == "cancelled" => "Cancelled".into(),
                    Err(e) => format!("{name}: {e}"),
                };
                Done::Many(vec![Done::Toast(msg), Done::Services(services::list())])
            }),
            Act::Ifeo(on) => self.job(move || {
                let msg = match elevate::admin("ifeo", if on { "on" } else { "off" }, owner) {
                    Ok(()) if on => "Ctrl+Shift+Esc now opens Cosmos Tasks".into(),
                    Ok(()) => "Windows Task Manager is back".into(),
                    Err(e) if e == "cancelled" => "Cancelled".into(),
                    Err(e) => e,
                };
                Done::Many(vec![Done::Toast(msg), Done::Ifeo])
            }),
        }
    }

    /// "Run new task": start a program, folder, document or address like the Windows Run box.
    pub fn run_task(&mut self, cmd: String, admin: bool) {
        let owner = self.hwnd;
        self.job(move || Done::Toast(match shell::run_task(&cmd, admin, owner) { Ok(()) => String::new(), Err(e) => e }));
    }

    /// Open the real Windows Task Manager (past the replacement if it's on).
    pub fn windows_taskmgr(&mut self) {
        if !self.ifeo_active {
            crate::sys::shell::open(&ifeo::taskmgr_path());
            return;
        }
        match ifeo::launch_windows_taskmgr(&[]) {
            Ok(()) => {}
            Err(e) if e == "elevation" => {
                let owner = self.hwnd;
                self.job(move || match elevate::admin("taskmgr", "1", owner) {
                    Ok(()) => Done::Toast("Windows Task Manager opened".into()),
                    Err(e) if e == "cancelled" => Done::Toast("Cancelled".into()),
                    Err(e) => Done::Toast(e),
                });
            }
            Err(e) => self.toast(e),
        }
    }

    // ---- startup apps

    pub fn toggle_startup(&mut self, item: &startup::Item, on: bool) {
        let item = item.clone();
        if item.locked { self.toast("Set by your organisation's policy"); return; }
        if item.admin() {
            let Some((id, value)) = startup::machine_args(&item, on) else { return };
            let owner = self.hwnd;
            self.job(move || {
                let msg = match elevate::admin(&id, &value, owner) {
                    Ok(()) => format!("{}: {}", item.name, if on { "starts with Windows" } else { "won't start with Windows" }),
                    Err(e) if e == "cancelled" => "Cancelled".into(),
                    Err(e) => e,
                };
                Done::Many(vec![Done::Toast(msg), Done::Startup(startup::list())])
            });
        } else {
            match startup::set_user(&item, on) {
                Ok(()) => {
                    if let Some(i) = self.startup.iter_mut().flatten().find(|i| i.key() == item.key()) { i.enabled = on; }
                    self.toast(format!("{}: {}", item.name, if on { "starts with Windows" } else { "won't start with Windows (turn it back on any time)" }));
                }
                Err(e) => self.toast(e),
            }
        }
    }

    // ---- options

    /// Write the Start menu shortcut with the chosen key. `quiet` = the refresh at every start
    /// (keeps the shortcut pointing at this exe if the folder moved); toasts only on first creation.
    pub fn apply_hotkey(&mut self, quiet: bool) {
        self.settings.save();
        let hk = self.settings.hotkey.then(|| (hotkey::MODS[self.settings.hotkey_mods.min(2)].1, self.settings.hotkey_key));
        let label = self.settings.hotkey_label();
        let first = !hotkey::shortcut_path().exists() && !hotkey::old_path().exists();
        self.job(move || Done::Toast(match hotkey::set(hk) {
            Ok(()) if quiet && (!first || hk.is_none()) => String::new(),
            Ok(()) if hk.is_some() => format!("{label} opens Cosmos Tasks"),
            Ok(()) => "Shortcut key removed".into(),
            Err(e) => format!("Couldn't create the Start menu shortcut: {e}"),
        }));
    }

    pub fn run_as_admin(&mut self) {
        let owner = self.hwnd;
        // the new elevated window takes over; this one closes when it started
        match elevate::run_elevated(&["--elevated"], owner, false) {
            Ok(_) => std::process::exit(0),
            Err(e) if e == "cancelled" => self.toast("Cancelled"),
            Err(e) => self.toast(e),
        }
    }

    pub fn refresh_galaxy(&mut self) {
        if self.galaxy_at.is_some_and(|t| t.elapsed().as_secs() < 5) { return; }
        self.galaxy_at = Some(Instant::now());
        self.galaxy = galaxy::APPS.iter().map(|(stem, short, _)| galaxy::look(stem, short)).collect();
    }
}
