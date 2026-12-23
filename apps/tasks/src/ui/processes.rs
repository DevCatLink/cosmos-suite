//! Processes: apps (with their helper processes), background processes and Windows processes in one
//! table like Windows Task Manager's, totals in the column headers and busy cells shaded. Rows are
//! virtualised (only visible lines are laid out), so the list costs the same with 50 or 400 processes.

use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{App, Col};
use crate::monitor::Snapshot;
use crate::sys::actions::{self, Priority};
use crate::sys::procs::{Group2, Kind, Power, Proc};
use crate::sys::shell;
use super::table::{Column, col};
use super::*;

enum Line { Section(Kind, usize), Group(usize), Member(usize, usize) }

fn sort_key(g: &Group2, col: Col) -> f32 {
    match col {
        Col::Cpu => g.cpu, Col::Ram => g.ram as f32, Col::Disk => g.io, Col::Net => g.conns as f32, Col::Gpu => g.gpu, Col::Npu => g.npu,
        Col::Power => g.power_mw, Col::Name => 0.0,
    }
}

pub fn matches(p: &Proc, q: &str) -> bool {
    q.is_empty() || p.name.to_lowercase().contains(q) || p.label().to_lowercase().contains(q) || p.what.to_lowercase().contains(q)
        || p.pid.to_string() == q || p.window.as_ref().is_some_and(|w| w.title.to_lowercase().contains(q))
}

/// The selected process, if it still runs.
pub fn selected(app: &App, s: &Snapshot) -> Option<Proc> {
    app.selected.and_then(|(pid, c)| s.procs.iter().find(|p| p.pid == pid && p.create == c)).cloned()
}

/// Every process of the app `p` is the root of (empty when it isn't a root).
fn group_of(s: &Snapshot, p: &Proc) -> Vec<Proc> {
    s.groups.iter().find(|g| s.procs[g.root].pid == p.pid).map(|g| g.members.iter().map(|&i| s.procs[i].clone()).collect()).unwrap_or_default()
}

/// Visible columns for a width; `None` = the Status column (efficiency leaf). `npu`: this PC has an AI chip.
fn columns(w: f32, npu: bool) -> Vec<(Option<Col>, Column)> {
    let mut c = vec![(Some(Col::Name), col("Name", 0.0, false)), (None, col("Status", 64.0, false)), (Some(Col::Cpu), col("CPU", 72.0, true)),
        (Some(Col::Ram), col("Memory", 96.0, true)), (Some(Col::Disk), col("Disk", 88.0, true)), (Some(Col::Net), col("Connections", 98.0, true)),
        (Some(Col::Gpu), col("GPU", 64.0, true)), (Some(Col::Npu), col("NPU", 64.0, true)), (Some(Col::Power), col("Power usage", 98.0, true))];
    if !npu { c.retain(|x| x.0 != Some(Col::Npu)); }
    // with one column more the names make room, so that the default window still shows them all
    let name = if npu { 200.0 } else { 260.0 };
    for drop in [Some(Col::Power), Some(Col::Net), Some(Col::Npu), Some(Col::Gpu), None, Some(Col::Disk)] {
        if c.iter().map(|x| x.1.w).sum::<f32>() + name <= w { break; }
        c.retain(|x| x.0 != drop);
    }
    c
}

/// End task button of a page header; explains itself when the process is protected.
pub fn end_cmd(ui: &mut Ui, app: &mut App, sel: Option<&Proc>, group: &[Proc]) {
    let prot = sel.map(actions::protected);
    let r = cmd(ui, ic::STOP, "End task", matches!(prot, Some(Ok(()))));
    let r = if let Some(Err(e)) = &prot { r.on_disabled_hover_text(e) } else { r };
    // Delete ends the selected task, unless you're typing or a dialog is open
    let key = app.confirm.is_none() && app.run.is_none() && app.affinity.is_none() && app.details.is_none() && ui.memory(|m| m.focused().is_none()) && ui.input(|i| i.key_pressed(egui::Key::Delete));
    if let Some(p) = sel && (r.clicked() || key) { if group.len() > 1 { app.ask_end_group(group) } else { app.ask_end(p) } }
}

/// 16 px app icon centred at `c` (a plain glyph until it's loaded, or when there is none).
pub fn icon(ui: &Ui, app: &mut App, p: &Proc, c: egui::Pos2) {
    let r = Rect::from_center_size(c, vec2(16.0, 16.0));
    match p.path.clone().and_then(|path| app.icon(p.pid, &path)) {
        Some(t) => { ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
        None => { ui.painter().text(c, egui::Align2::CENTER_CENTER, if p.kind == Kind::App { "\u{ECAA}" } else { "\u{E9F5}" }, egui::FontId::proportional(14.0), MUTED); }
    }
}

pub fn page(ui: &mut Ui, app: &mut App) {
    let s = app.snap.clone();
    let rows = &s.procs;
    let sel = selected(app, &s);
    let sel_group = sel.as_ref().map(|p| group_of(&s, p)).unwrap_or_default();
    page_head(ui, "Processes", |ui| {
        ui.menu_button(RichText::new(format!("{}  View  {}", ic::VIEW, ic::CHEVRON_D)).size(14.0), |ui| {
            ui.set_min_width(190.0);
            let tick = if app.settings.group { ic::CHECK } else { "     " };
            if ui.button(format!("{tick}  Group by type")).clicked() { app.settings.group = !app.settings.group; app.settings.save(); ui.close(); }
            if ui.button("Expand all").clicked() { app.expanded = s.groups.iter().map(|g| s.procs[g.root].pid).collect(); ui.close(); }
            if ui.button("Collapse all").clicked() { app.expanded.clear(); ui.close(); }
        });
        let ok = sel.as_ref().is_some_and(|p| p.eco || actions::protected(p).is_ok());
        let eco = cmd(ui, ic::LEAF, if sel.as_ref().is_some_and(|p| p.eco) { "Efficiency mode off" } else { "Efficiency mode" }, ok)
            .on_hover_text(if galaxy_device_info::device().mixed_cores() { "Runs it on the efficiency cores at low clocks with idle priority. Saves battery and heat; it may get slower." } else { "Runs it at low clocks with idle priority. Saves power and heat; it may get slower." });
        if eco.clicked() && let Some(p) = &sel { if sel_group.len() > 1 { app.efficiency_many(&sel_group, !p.eco) } else { app.efficiency(p, !p.eco) } }
        end_cmd(ui, app, sel.as_ref(), &sel_group);
        if cmd(ui, ic::RUN, "Run new task", true).clicked() { app.run = Some(Default::default()); }
    });

    let q = app.search.trim().to_lowercase();
    let mut groups: Vec<(usize, &Group2)> = s.groups.iter().enumerate().filter(|(_, g)| g.members.iter().any(|&i| matches(&rows[i], &q))).collect();
    let (by, desc) = app.sort;
    groups.sort_by(|a, b| {
        let name = || rows[a.1.root].label().to_lowercase().cmp(&rows[b.1.root].label().to_lowercase());
        let o = if by == Col::Name { name() } else { sort_key(a.1, by).total_cmp(&sort_key(b.1, by)) };
        // equal values keep a steady order instead of jumping every second
        (if desc { o.reverse() } else { o }).then_with(name).then(rows[a.1.root].pid.cmp(&rows[b.1.root].pid))
    });
    let mut lines = vec![];
    let add = |lines: &mut Vec<Line>, gi: usize, g: &Group2| {
        lines.push(Line::Group(gi));
        let open = g.members.len() > 1 && (app.expanded.contains(&rows[g.root].pid) || !q.is_empty());
        if open { for m in 0..g.members.len() { lines.push(Line::Member(gi, m)); } }
    };
    if app.settings.group {
        for kind in [Kind::App, Kind::Background, Kind::Windows] {
            let gs: Vec<&(usize, &Group2)> = groups.iter().filter(|g| g.1.kind == kind).collect();
            if gs.is_empty() { continue; }
            lines.push(Line::Section(kind, gs.len()));
            for (gi, g) in gs { add(&mut lines, *gi, g); }
        }
    } else { for (gi, g) in &groups { add(&mut lines, *gi, g); } }

    ui.spacing_mut().item_spacing.y = 0.0;
    let cols = columns(ui.available_width(), s.gpu.npu.is_some());
    let head: Vec<Column> = cols.iter().map(|c| c.1).collect();
    let totals: Vec<String> = cols.iter().map(|c| match c.0 {
        Some(Col::Cpu) => format!("{:.0}%", s.cpu.total),
        Some(Col::Ram) => format!("{:.0}%", s.mem.used as f32 / s.mem.total.max(1) as f32 * 100.0),
        Some(Col::Disk) => format!("{:.0}%", s.light.disk_busy),
        Some(Col::Net) => s.procs.iter().map(|p| p.conns as u32).sum::<u32>().to_string(),
        Some(Col::Gpu) => format!("{:.0}%", s.hist.gpu_3d.last()),
        Some(Col::Npu) => format!("{:.0}%", s.hist.npu.last()),
        _ => String::new(),
    }).collect();
    let cur = cols.iter().position(|c| c.0 == Some(by)).unwrap_or(usize::MAX);
    if let Some(c) = table::header(ui, &head, Some(&totals), Some((cur, desc))).and_then(|i| cols[i].0) {
        app.sort = if by == c { (c, !desc) } else { (c, c != Col::Name) };
    }
    if lines.is_empty() && !q.is_empty() { ui.add_space(12.0); ui.label(muted("Nothing matches the search.")); }
    egui::ScrollArea::vertical().id_salt("procs").auto_shrink([false, false]).show_rows(ui, table::ROW, lines.len(), |ui, range| {
        for i in range {
            match &lines[i] {
                Line::Section(k, n) => {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), table::ROW), Sense::hover());
                    ui.painter().text(pos2(r.left() + 8.0, r.center().y + 2.0), egui::Align2::LEFT_CENTER, format!("{} ({n})", k.name()),
                        egui::FontId::new(14.0, egui::FontFamily::Name("bold".into())), TEXT);
                }
                Line::Group(gi) => row(ui, app, &s, *gi, None, &cols),
                Line::Member(gi, m) => row(ui, app, &s, *gi, Some(*m), &cols),
            }
        }
    });
}

/// The numbers of one line.
#[derive(Clone, Copy)]
struct Use { cpu: f32, ram: u64, io: f32, conns: u32, gpu: f32, npu: f32, power: f32 }

/// Text and load (0–1, for the shading) of a number cell.
fn cell(c: Col, u: Use) -> (String, f32) {
    let mb = |b: f32| b / 1048576.0;
    let pct = |x: f32| if x < 0.05 { "0%".into() } else { format!("{x:.1}%") };
    match c {
        Col::Cpu => (pct(u.cpu), u.cpu / 40.0),
        Col::Ram => (format!("{:.1} MB", mb(u.ram as f32)), mb(u.ram as f32) / 1500.0),
        Col::Disk => (if mb(u.io) < 0.05 { "0 MB/s".into() } else { format!("{:.1} MB/s", mb(u.io)) }, mb(u.io) / 40.0),
        Col::Net => (u.conns.to_string(), 0.0),
        Col::Gpu => (pct(u.gpu), u.gpu / 50.0),
        Col::Npu => (pct(u.npu), u.npu / 50.0),
        Col::Power => (Power::level(u.power).name().into(), u.power / 2500.0),
        Col::Name => (String::new(), 0.0),
    }
}

/// One app (`m` = None, totals of all its processes) or one of its processes.
fn row(ui: &mut Ui, app: &mut App, s: &Snapshot, gi: usize, m: Option<usize>, cols: &[(Option<Col>, Column)]) {
    let g = &s.groups[gi];
    let p = &s.procs[g.members[m.unwrap_or(0)]];
    let multi = m.is_none() && g.members.len() > 1;
    let open = multi && (app.expanded.contains(&p.pid) || !app.search.trim().is_empty());
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), table::ROW), Sense::click());
    let is_sel = app.selected == Some((p.pid, p.create));
    let head: Vec<Column> = cols.iter().map(|c| c.1).collect();
    let used = if m.is_none() { Use { cpu: g.cpu, ram: g.ram, io: g.io, conns: g.conns, gpu: g.gpu, npu: g.npu, power: g.power_mw } }
        else { Use { cpu: p.cpu, ram: p.private_ws, io: p.io, conns: p.conns as u32, gpu: p.gpu, npu: p.npu, power: p.power_mw } };
    let toggle = Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(24.0, 24.0));
    let toggled = multi && ui.interact(toggle, ui.scope_id().with(("ex", p.pid)), Sense::click()).clicked();
    for ((c, k), r) in cols.iter().zip(table::cells(rect, &head)) {
        match c {
            Some(Col::Name) => {
                let left = if m.is_some() { 58.0 } else { 34.0 };
                if multi { ui.painter().text(toggle.center(), egui::Align2::CENTER_CENTER, if open { ic::CHEVRON_D } else { ic::CHEVRON_R }, egui::FontId::proportional(10.0), MUTED); }
                icon(ui, app, p, pos2(rect.left() + left, rect.center().y));
                let title = if multi { format!("{} ({})", p.label(), g.members.len()) }
                    else if let (Some(_), Some(w)) = (m, &p.window) { w.title.clone() } else { p.label().to_string() };
                table::text(ui.painter(), Rect::from_min_max(pos2(rect.left() + left + 6.0, r.top()), r.max), &title, 13.5, TEXT, false);
            }
            None => if p.eco || (m.is_none() && g.eco) {
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::LEAF, egui::FontId::proportional(14.0), GOOD);
            },
            Some(c) => {
                let (t, load) = cell(*c, used);
                // Task Manager's heat map in the accent colour: every number cell a little, busy ones more
                ui.painter().rect_filled(r, 0, accent().gamma_multiply(0.09 + 0.5 * load.clamp(0.0, 1.0)));
                table::text(ui.painter(), r, &t, 13.0, TEXT, k.right);
            }
        }
        ui.painter().vline(r.right(), r.y_range(), Stroke::new(1.0, line()));
    }
    if is_sel { ui.painter().rect(rect, 0, accent().gamma_multiply(0.22), Stroke::new(1.0, accent().gamma_multiply(0.7)), egui::StrokeKind::Inside); }
    else if resp.hovered() { ui.painter().rect_filled(rect, 0, Color32::from_white_alpha(14)); }

    let resp = resp.on_hover_ui(|ui| {
        ui.label(bold(p.label(), 14.0));
        if !p.what.is_empty() { ui.label(p.what); }
        ui.label(muted(format!("{}  ·  PID {}  ·  {}", p.name, p.pid, p.group.name())));
        if let Some(path) = &p.path { ui.label(muted(path.to_string())); }
    });
    if resp.clicked() { app.selected = Some((p.pid, p.create)); }
    if toggled || (multi && resp.double_clicked()) { let pid = p.pid; if !app.expanded.remove(&pid) { app.expanded.insert(pid); } }
    else if resp.double_clicked() { app.open_details(p); }
    if !resp.context_menu_opened() && !resp.secondary_clicked() { return; }
    let members: Vec<Proc> = if m.is_none() { g.members.iter().map(|&i| s.procs[i].clone()).collect() } else { vec![] };
    resp.context_menu(|ui| { app.selected = Some((p.pid, p.create)); menu(ui, app, p, &members); });
}

/// Right-click menu (Processes and Details).
pub fn menu(ui: &mut Ui, app: &mut App, p: &Proc, group: &[Proc]) {
    ui.set_min_width(240.0);
    let prot = actions::protected(p);
    if let Some(w) = &p.window
        && ui.button("Switch to").clicked() { crate::sys::wins::activate(w.hwnd); ui.close(); }
    let end = ui.add_enabled(prot.is_ok(), egui::Button::new("End task"));
    let end = if let Err(e) = &prot { end.on_disabled_hover_text(e) } else { end };
    if end.clicked() { if group.len() > 1 { app.ask_end_group(group) } else { app.ask_end(p) } ui.close(); }
    let tree = ui.add_enabled(prot.is_ok(), egui::Button::new("End process tree"));
    if tree.clicked() { app.ask_end_tree(p); ui.close(); }
    ui.separator();
    let eco = ui.add_enabled(prot.is_ok() || p.eco, egui::Button::new(format!("{}  Efficiency mode{}", ic::LEAF, if p.eco { "  ✓" } else { "" })));
    if eco.clicked() { let on = !p.eco; if group.len() > 1 { app.efficiency_many(group, on) } else { app.efficiency(p, on) } ui.close(); }
    ui.menu_button("Set priority", |ui| {
        let cur = Priority::from_base(p.base_priority);
        for pr in Priority::ALL {
            if ui.selectable_label(cur == Some(pr), pr.name()).clicked() { app.priority(p, pr); ui.close(); }
        }
        ui.label(muted("Realtime isn't offered: it can freeze the PC."));
    });
    if ui.add_enabled(prot.is_ok(), egui::Button::new("Set affinity")).clicked() { app.ask_affinity(p, group); ui.close(); }
    if p.galaxy && ui.button("Restart").clicked() { app.restart(p); ui.close(); }
    ui.separator();
    if app.tab != crate::app::Tab::Details && ui.button("Go to details").clicked() { app.go_to_details(p); ui.close(); }
    if let Some(path) = &p.path
        && ui.button(format!("{}  Open file location", ic::FOLDER)).clicked() { shell::reveal(path); ui.close(); }
    if ui.button(format!("{}  Search online", ic::GLOBE)).clicked() { shell::search_online(&format!("{} {}", p.name, p.desc.as_deref().unwrap_or(""))); ui.close(); }
    if ui.button(format!("{}  Properties", ic::INFO)).clicked() { app.open_details(p); ui.close(); }
}

/// Properties sheet for one process.
pub fn properties(ctx: &egui::Context, app: &mut App) {
    let Some((pid, create, cmd)) = app.details.clone() else { return };
    let s = app.snap.clone();
    let Some(p) = s.procs.iter().find(|p| p.pid == pid && p.create == create) else { app.details = None; return };
    let mut close = false;
    let m = egui::Modal::new(egui::Id::unique("details"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(24).stroke(Stroke::new(1.0, line())))
        .show(ctx, |ui| {
            ui.set_width(560.0);
            ui.label(bold(p.label(), 20.0));
            if !p.what.is_empty() { ui.label(p.what); }
            let (fg, fill) = group_colors(p.group);
            ui.horizontal(|ui| {
                chip(ui, p.group.name(), fg, fill);
                chip(ui, p.kind.name(), TEXT, bg(4));
                if p.eco { chip(ui, &format!("{} Efficiency mode", ic::LEAF), GOOD, bg(4)); }
            });
            ui.add_space(8.0);
            let parent = s.procs.iter().find(|x| x.pid == p.ppid && x.create <= p.create).map(|x| format!("{} ({})", x.name, x.pid)).unwrap_or_else(|| format!("{} (exited)", p.ppid));
            let age = ((shell::now_ticks() - p.create).max(0) / 10_000_000) as u64;
            let rows: Vec<(&str, String)> = vec![
                ("Exe", p.name.to_string()),
                ("Location", p.path.as_deref().unwrap_or("(not readable without admin)").to_string()),
                ("Command line", cmd.clone().unwrap_or_else(|| "(not readable)".into())),
                ("PID / parent", format!("{}  ·  {}", p.pid, parent)),
                ("Started", format!("{}  ({} ago)", shell::local_time(p.create), shell::duration(age))),
                ("CPU now / last minute", format!("{:.1} %  /  {:.1} %   ·   {:.1} s CPU time total", p.cpu, p.avg_cpu, p.cpu_time as f32 / 1e7)),
                ("Memory", format!("{} private working set  ·  {} committed", shell::bytes(p.private_ws), shell::bytes(p.commit))),
                ("Disk / I/O", format!("{}  ·  {:.0} hard faults/s", shell::rate(p.io), p.hard_faults)),
                ("GPU", match &s.gpu.npu { Some(_) => format!("{:.0} %   ·   NPU {:.0} %", p.gpu, p.npu), None => format!("{:.0} %", p.gpu) }),
                ("Network", format!("{} open TCP connections", p.conns)),
                ("Power (estimate)", Power::level(p.power_mw).name().into()),
                ("Threads / handles", format!("{} / {}", p.threads, p.handles)),
                ("Priority", Priority::from_base(p.base_priority).map(|x| x.name().to_string()).unwrap_or_else(|| format!("base {}", p.base_priority))),
                ("Session", p.session.to_string()),
            ];
            egui::Grid::new("props").num_columns(2).spacing(vec2(14.0, 6.0)).show(ui, |ui| {
                for (k, v) in rows {
                    ui.label(muted(k));
                    ui.add(egui::Label::new(RichText::new(v).size(13.5)).wrap());
                    ui.end_row();
                }
            });
            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                if let Some(path) = &p.path {
                    if pill(ui, &format!("{}  Open file location", ic::FOLDER), false).clicked() { shell::reveal(path); }
                    if pill(ui, "Windows file properties", false).clicked() { shell::file_properties(app.hwnd, path); }
                }
                if pill(ui, &format!("{}  Search online", ic::GLOBE), false).clicked() { shell::search_online(&format!("{} {}", p.name, p.desc.as_deref().unwrap_or(""))); }
                if pill(ui, "Close", true).clicked() { close = true; }
            });
        });
    if m.should_close() || close { app.details = None; }
}
