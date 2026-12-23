//! Performance: live dashboard, processor tuning (admin), visual effects. The power mode
//! itself lives on Power & battery (one control, one place).

use egui::{RichText, Ui, vec2};

use super::*;
use crate::actions::{Op, Plan};
use crate::sys::powercfg::{self, Kind, Source};
use crate::sys::{shell, visual};
use crate::undo::Change;

const PAGE: &str = "Performance";

pub fn page(ui: &mut Ui, app: &mut App) {
    // cores, GPU, RAM and battery only: the process list is not sampled for this page
    app.monitor.want_dashboard();
    dashboard(ui, app);
    diet_card(ui, app);
    processor(ui, app);
    effects(ui, app);
}

/// Gap between the two columns of the live grid (cores and the stats row share it).
const GRID_GAP: f32 = 24.0;

fn dashboard(ui: &mut Ui, app: &mut App) {
    let live = app.monitor.live_light();
    section(ui, app, "Live", |ui, _app| {
        if !live.sampled { ui.horizontal(|ui| { ui.spinner(); ui.label(muted("Starting readings…")); }); return; }
        let w = ui.available_width();
        let two = w >= 560.0;
        let col_w = if two { (w - GRID_GAP) / 2.0 } else { w };
        let big = live.cores.iter().map(|c| c.class).max().unwrap_or(0);
        let small = live.cores.iter().map(|c| c.class).min().unwrap_or(0);
        let all: Vec<(usize, &crate::sys::monitor::Core)> = live.cores.iter().enumerate().collect();
        let groups: Vec<(&str, Vec<(usize, &crate::sys::monitor::Core)>)> = if big == small {
            // one cluster: split it over the two columns
            let half = all.len().div_ceil(2);
            if two { vec![("Cores", all[..half].to_vec()), ("", all[half..].to_vec())] } else { vec![("Cores", all)] }
        } else {
            vec![("Performance cores", all.iter().copied().filter(|(_, c)| c.class == big).collect()),
                 ("Efficiency cores", all.iter().copied().filter(|(_, c)| c.class != big).collect())]
        };
        let column = |ui: &mut Ui, title: &str, cores: &[(usize, &crate::sys::monitor::Core)]| {
            ui.vertical(|ui| {
                ui.set_width(col_w);
                ui.spacing_mut().item_spacing.y = 4.0;
                subhead(ui, if title.is_empty() { " " } else { title });
                for (i, c) in cores { core_row(ui, *i, c, col_w); }
            });
        };
        if two {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GRID_GAP;
                for (t, c) in &groups { column(ui, t, c); }
            });
        } else {
            for (t, c) in &groups { column(ui, t, c); }
        }
        ui.add_space(4.0);
        sep(ui);
        let gpu = live.gpu.first().map(|g| if g.0.is_empty() { format!("{:.0} %", g.1) } else { format!("{:.0} % · {}", g.1, g.0) }).unwrap_or_else(|| "–".into());
        let power = match live.battery.and_then(|b| b.rate_mw.map(|r| (r, b.plugged))) {
            Some((r, _)) if r < 0 => format!("{:.1} W drain", -r as f32 / 1000.0),
            Some((r, _)) if r > 0 => format!("{:.1} W charging", r as f32 / 1000.0),
            Some((_, true)) => "Plugged in".into(),
            _ => "–".into(),
        };
        let mut stats = vec![
            ("CPU", format!("{:.0} %", live.total)),
            ("Memory", format!("{} / {}", shell::bytes(live.ram_used), shell::bytes(live.ram_total))),
            ("GPU", gpu),
        ];
        if crate::sys::about::has_battery() { stats.push(("Battery", power)); }
        // four equal cells on the cores' grid: cells 1 and 3 start where the two core columns start
        let per_row = if two { 4 } else { 2 };
        let cell_w = if two { (col_w - GRID_GAP) / 2.0 } else { (w - GRID_GAP) / 2.0 };
        for chunk in stats.chunks(per_row) {
            let (r, _) = ui.allocate_exact_size(vec2(w, 48.0), egui::Sense::hover());
            for (k, (label, value)) in chunk.iter().enumerate() {
                let x = r.left() + k as f32 * (cell_w + GRID_GAP);
                let p = ui.painter();
                p.text(egui::pos2(x, r.top() + 2.0), egui::Align2::LEFT_TOP, *label, egui::FontId::proportional(13.0), MUTED);
                // the value shrinks rather than spilling into the next cell
                let mut size = 20.0;
                let g = loop {
                    let g = p.layout_no_wrap(value.clone(), egui::FontId::new(size, egui::FontFamily::Name("bold".into())), TEXT);
                    if g.size().x <= cell_w || size <= 14.0 { break g; }
                    size -= 1.0;
                };
                p.galley(egui::pos2(x, r.bottom() - 2.0 - g.size().y), g, TEXT);
            }
        }
        ui.label(muted("Updates every second while this page is open."));
    });
}

/// One core: "CPU 4" · load bar · "47 %" · "2.8 GHz", on one line with fixed columns so the
/// numbers of every row line up.
fn core_row(ui: &mut Ui, i: usize, c: &crate::sys::monitor::Core, w: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, 24.0), egui::Sense::hover());
    let p = ui.painter();
    let y = r.center().y;
    let f = egui::FontId::proportional(13.0);
    p.text(egui::pos2(r.left(), y), egui::Align2::LEFT_CENTER, format!("CPU {i}"), f.clone(), MUTED);
    let ghz_w = 56.0;
    let pct_w = 44.0;
    let bar = egui::Rect::from_min_max(egui::pos2(r.left() + 52.0, y - 6.0), egui::pos2(r.right() - ghz_w - pct_w - 8.0, y + 6.0));
    p.rect_filled(bar, PILL, bg(4));
    let load = (c.load / 100.0).clamp(0.0, 1.0);
    if load > 0.0 {
        let fill = egui::Rect::from_min_size(bar.min, vec2((bar.width() * load).max(bar.height()), bar.height()));
        p.rect_filled(fill, PILL, if c.load > 80.0 { WARN } else { accent() });
    }
    p.text(egui::pos2(r.right() - ghz_w - 4.0, y), egui::Align2::RIGHT_CENTER, format!("{:.0} %", c.load), f.clone(), TEXT);
    let ghz = if c.mhz > 0.0 { format!("{:.1} GHz", c.mhz / 1000.0) } else { "–".into() };
    p.text(egui::pos2(r.right(), y), egui::Align2::RIGHT_CENTER, ghz, f, MUTED);
}

fn diet_card(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Process diet", |ui, app| {
        row(ui, "Run fewer things in the background", "Turn off what you don't need in one tap. Everything can be undone.", |ui| {
            if pill(ui, "Open", true).clicked() { app.open(Page::Diet); }
        });
        sep(ui);
        let mode = app.perf.mode.map(powercfg::mode_name).unwrap_or_else(|| "unknown".into());
        if nav_row(ui, "Power mode", &format!("{mode} · set on Power & battery")) { app.open(Page::Battery); }
    });
}

/// (key, ac, dc) presets. The values for two kinds of cores are left out on a PC with one kind.
const PREFER_BIG: &[(&str, u32, u32)] = &[("sched", 2, 2), ("sched_short", 2, 2), ("boost", 2, 1), ("park_min1", 100, 50), ("epp1", 20, 40), ("proc_max1", 100, 100)];
const COOL: &[(&str, u32, u32)] = &[("sched", 4, 4), ("sched_short", 3, 3), ("boost", 3, 3), ("park_min1", 0, 0), ("epp", 60, 80), ("epp1", 60, 80), ("proc_max1", 100, 80)];

fn processor(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Processor tuning", |ui, app| {
        ui.label(muted(format!("Changes the power plan \"{}\" for the whole PC: Windows asks once when you tap Apply.", app.perf.scheme)));
        if app.perf.values.is_empty() { ui.label(muted("This power plan doesn't expose processor settings.")); return; }
        let mixed = galaxy_device_info::device().mixed_cores();
        ui.horizontal_wrapped(|ui| {
            for (name, p) in [("Prefer performance cores", PREFER_BIG), ("Cool and quiet", COOL)] {
                // without faster cores there is nothing to prefer
                if name.starts_with("Prefer") && !mixed { continue; }
                let tip = if name.starts_with("Prefer") { "Like your BigCores-ON script: work goes to the fast cores first. Fills in the values below; nothing changes until Apply." }
                    else if mixed { "Efficiency cores first and a gentler boost. Fills in the values below; nothing changes until Apply." }
                    else { "A gentler boost and more power saving. Fills in the values below; nothing changes until Apply." };
                if pill(ui, name, false).on_hover_text(tip).clicked() {
                    for (k, ac, dc) in p.iter().filter(|v| mixed || !powercfg::two_kinds_only(v.0)) {
                        if let Some(s) = powercfg::setting(k) {
                            for (src, v) in [(Source::Ac, *ac), (Source::Dc, *dc)] {
                                if app.perf.values.contains_key(&(s.key, src)) { app.perf.staged.insert((s.key, src), v); }
                            }
                        }
                    }
                }
            }
        });
        for s in powercfg::SETTINGS.iter().filter(|s| s.sub == powercfg::SETTINGS[0].sub && (mixed || !powercfg::two_kinds_only(s.key))) {
            if !app.perf.values.contains_key(&(s.key, Source::Ac)) { continue; }
            sep(ui);
            ui.label(RichText::new(s.title(mixed)).size(15.5));
            if !s.help.is_empty() { ui.label(muted(s.help)); }
            for src in [Source::Ac, Source::Dc] {
                let Some(&cur) = app.perf.values.get(&(s.key, src)) else { continue };
                let staged = app.perf.staged.get(&(s.key, src)).copied();
                ui.horizontal(|ui| {
                    ui.add_sized(vec2(90.0, 30.0), egui::Label::new(muted(src.label())));
                    let mut v = staged.unwrap_or(cur);
                    match s.kind {
                        Kind::Choice(list) => {
                            egui::ComboBox::from_id_salt((s.key, src.id())).width(240.0).selected_text(powercfg::format(s, v)).show_ui(ui, |ui| {
                                for (val, name) in list { ui.selectable_value(&mut v, *val, *name); }
                            });
                        }
                        _ => {
                            let mut f = v as f32;
                            if slider(ui, &mut f, s.min as f32..=s.max as f32, SLIDER_W).changed() { v = f.round() as u32; }
                            ui.label(powercfg::format(s, v));
                        }
                    }
                    if v != cur { app.perf.staged.insert((s.key, src), v); } else { app.perf.staged.remove(&(s.key, src)); }
                    if staged.is_some() { ui.label(RichText::new(format!("was {}", powercfg::format(s, cur))).color(WARN).size(12.5)); }
                    undo_chip(ui, app, &format!("power:{}:{}", s.key, src.id()));
                });
            }
        }
        sep(ui);
        let n = app.perf.staged.len();
        ui.horizontal(|ui| {
            if n > 0 {
                if shield(ui, &format!("Apply {n} change{}", if n == 1 { "" } else { "s" })).clicked() {
                    let plans = power_plans(&app.perf.staged, &app.perf.values, PAGE);
                    let body = plans.iter().map(|p| format!("• {}", p.label)).collect();
                    app.confirm = Some(Confirm { title: "Change processor settings".into(), body, admin: true, danger: false, button: "Apply".into(), act: Act::Batch(plans, false) });
                }
                if pill(ui, "Discard", false).clicked() { app.perf.staged.clear(); }
            }
            link(ui, "Advanced power settings", "control.exe powercfg.cpl,,3");
        });
    });
}

/// One plan (and undo entry) per changed power value; they run together under one UAC prompt.
pub fn power_plans(staged: &std::collections::HashMap<(&'static str, Source), u32>, cur: &std::collections::HashMap<(&'static str, Source), u32>, page: &'static str) -> Vec<Plan> {
    let mut v: Vec<_> = staged.iter().collect();
    let scheme = powercfg::active_id();
    v.sort_by_key(|((k, s), _)| (*k, s.id()));
    v.into_iter().filter_map(|((k, src), val)| {
        let s = powercfg::setting(k)?;
        let old = *cur.get(&(*k, *src))?;
        Some(Plan::admin_one(&format!("power:{k}:{}", src.id()), page,
            format!("{} ({}): {} → {}", s.title(galaxy_device_info::device().mixed_cores()), src.label().to_lowercase(), powercfg::format(s, old), powercfg::format(s, *val)),
            format!("power.{k}.{}", src.id()), val.to_string(), if scheme.is_empty() { old.to_string() } else { format!("{old}@{scheme}") }))
    }).collect()
}

fn effects(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Visual effects", |ui, app| {
        row(ui, "Snappy", "Animations off, shorter menu delay. Shadows and transparency stay.", |ui| {
            if pill(ui, "Make it snappy", true).clicked() {
                let mut plan = Plan { key: "visual:snappy".into(), page: PAGE, label: "Visual effects: Snappy preset".into(), changes: vec![], ops: vec![] };
                for e in visual::EFFECTS {
                    let cur = app.perf.visual.iter().find(|v| v.0 == e.id).map(|v| v.1);
                    if let Some(c) = cur { if c != e.snappy { plan.changes.push(Change::Visual { id: e.id.into(), prev: c }); plan.ops.push(Op::Visual { id: e.id.into(), value: e.snappy }); } }
                }
                if plan.ops.is_empty() { app.say("Already snappy."); } else { app.change(plan, ""); }
            }
            undo_chip(ui, app, "visual:snappy");
        });
        for e in visual::EFFECTS {
            let Some(cur) = app.perf.visual.iter().find(|v| v.0 == e.id).map(|v| v.1) else { continue };
            sep(ui);
            let key = format!("visual:{}", e.id);
            row(ui, e.name, e.help, |ui| {
                if e.ms {
                    // the value under the finger lives in egui memory until release: one change per drag
                    let id = egui::Id::unique(("menu_delay_drag", e.id));
                    let mut f = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(cur as f32);
                    let r = slider(ui, &mut f, 0.0..=400.0, SLIDER_W);
                    ui.label(format!("{} ms", f.round() as u32));
                    if r.dragged() { ui.data_mut(|d| d.insert_temp(id, f)); }
                    if r.drag_stopped() || r.clicked() {
                        ui.data_mut(|d| d.remove::<f32>(id));
                        let v = f.round() as u32;
                        if v != cur {
                            app.change(Plan { key: key.clone(), page: PAGE, label: format!("{}: {cur} → {v} ms", e.name), changes: vec![Change::Visual { id: e.id.into(), prev: cur }], ops: vec![Op::Visual { id: e.id.into(), value: v }] }, "");
                        }
                    }
                } else if switch(ui, cur != 0) {
                    let v = (cur == 0) as u32;
                    app.change(Plan { key: key.clone(), page: PAGE, label: format!("{}: {} → {}", e.name, onoff(cur), onoff(v)), changes: vec![Change::Visual { id: e.id.into(), prev: cur }], ops: vec![Op::Visual { id: e.id.into(), value: v }] }, "");
                }
                undo_chip(ui, app, &key);
            });
        }
        ui.horizontal(|ui| { link(ui, "Visual effects in Windows Settings", "ms-settings:easeofaccess-visualeffects"); });
    });
}

pub fn onoff(v: u32) -> &'static str { if v != 0 { "on" } else { "off" } }
