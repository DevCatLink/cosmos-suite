//! Performance, laid out like Windows Task Manager's: small graphs on the left, the chosen one large
//! on the right with its numbers below. Live 60 s graphs for CPU (per core, performance vs efficiency cluster, speed vs
//! maximum, throttling), memory, disk, Wi-Fi/Bluetooth, the GPU engines, the AI chip and the battery.

use egui::{Color32, RichText, Sense, Ui, vec2};

use crate::app::{App, Resource};
use crate::monitor::Snapshot;
use crate::sys::shell;
use super::*;

const CPU_C: Color32 = Color32::from_rgb(0x3E, 0x91, 0xFF);
const MEM_C: Color32 = Color32::from_rgb(0xBF, 0x5A, 0xF2);
const DISK_C: Color32 = GOOD;
const NET_C: Color32 = WARN;
const GPU_C: Color32 = Color32::from_rgb(0x5A, 0xC8, 0xFA);
const NPU_C: Color32 = Color32::from_rgb(0xFF, 0x6F, 0xB1);
const BAT_C: Color32 = GOOD;

fn ghz(mhz: f32) -> String { if mhz > 0.0 { format!("{:.2} GHz", mhz / 1000.0) } else { "–".into() } }

fn gb(b: u64) -> String { format!("{:.1}", b as f32 / 1073741824.0) }

/// "AMD Ryzen 7 5700X3D 8-Core Processor", as Windows names it.
fn cpu_name() -> &'static str {
    use crate::sys::reg;
    static N: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    N.get_or_init(|| reg::string(reg::Hive::Hklm, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").map(|s| s.trim().to_string()).unwrap_or_default())
}

pub fn page(ui: &mut Ui, app: &mut App) {
    page_head(ui, "Performance", |ui| { if cmd(ui, ic::RUN, "Run new task", true).clicked() { app.run = Some(Default::default()); } });
    ui.add_space(4.0);
    let s = app.snap.clone();
    let mut res: Vec<(Resource, String, String, &crate::ring::Ring, Color32, f32)> = vec![
        (Resource::Cpu, "CPU".into(), format!("{:.0}%  {}", s.cpu.total, ghz(s.cpu.big_mhz)), &s.hist.cpu, CPU_C, 100.0),
        (Resource::Memory, "Memory".into(), format!("{}/{} ({:.0}%)", gb(s.mem.used), shell::bytes(s.mem.total), s.mem.used as f32 / s.mem.total.max(1) as f32 * 100.0), &s.hist.mem, MEM_C, s.mem.total as f32),
        (Resource::Disk, "Disk".into(), format!("{:.0}%", s.light.disk_busy), &s.hist.disk_busy, DISK_C, 100.0),
    ];
    for (i, (name, rx, _)) in s.hist.net.iter().enumerate() {
        let a = s.adapters.iter().find(|a| &a.name == name);
        let kind = match a { Some(a) if a.wifi => "Wi-Fi", Some(a) if a.bluetooth => "Bluetooth", _ => "Network" };
        res.push((Resource::Net(i), (if kind == "Network" { name.clone() } else { kind.to_string() }), a.map(|a| format!("S: {}  R: {}", shell::bits(a.tx), shell::bits(a.rx))).unwrap_or_default(), rx, NET_C, 0.0));
    }
    res.push((Resource::Gpu, (if app.gpu_name.contains("Adreno") { "GPU (Adreno)" } else { "GPU" }).into(), format!("{:.0}%", s.hist.gpu_3d.last()), &s.hist.gpu_3d, GPU_C, 100.0));
    if let Some(n) = &s.gpu.npu { res.push((Resource::Npu, "NPU".into(), format!("{:.0}%", n.load), &s.hist.npu, NPU_C, 100.0)); }
    let watts = s.battery.map(|_| power_graph(&s.hist.battery_w));
    if let (Some(b), Some((ring, max))) = (s.battery, &watts) {
        let pct = s.battery_info.as_ref().and_then(|i| b.percent(i));
        res.push((Resource::Battery, "Battery".into(), format!("{}  {}", pct.map(|p| format!("{p:.0}%")).unwrap_or_default(), b.rate_mw.map(|r| format!("{:+.1} W", r as f32 / 1000.0)).unwrap_or_default()), ring, BAT_C, *max));
    }
    if !res.iter().any(|r| r.0 == app.resource) { app.resource = Resource::Cpu; }

    ui.horizontal_top(|ui| {
        let list_w = 236.0f32.min(ui.available_width() * 0.34);
        ui.vertical(|ui| {
            ui.set_width(list_w);
            ui.spacing_mut().item_spacing.y = 2.0;
            egui::ScrollArea::vertical().id_salt("reslist").max_height(ui.available_height()).show(ui, |ui| {
                for (r, name, sub, ring, c, max) in &res {
                    let sel = app.resource == *r;
                    let (rect, resp) = ui.allocate_exact_size(vec2(list_w, 64.0), Sense::click());
                    if sel || resp.hovered() { ui.painter().rect_filled(rect, BTN_R, if sel { bg(4) } else { bg(3) }); }
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(8.0)));
                    child.horizontal(|ui| {
                        graph(ui, vec2(68.0, 46.0), ring, None, *c, *max);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(RichText::new(name).size(15.0)).truncate().selectable(false));
                            ui.add(egui::Label::new(RichText::new(sub).size(12.0).color(MUTED)).truncate().selectable(false));
                        });
                    });
                    if resp.clicked() { app.resource = *r; }
                }
            });
        });
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - 8.0);
            egui::ScrollArea::vertical().id_salt("resdetail").auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(ui.available_width() - 12.0); // room for the scroll bar (many cores)
                match app.resource {
                    Resource::Cpu => cpu(ui, &s),
                    Resource::Memory => memory(ui, &s),
                    Resource::Disk => disk(ui, &s),
                    Resource::Net(i) => net(ui, &s, i),
                    Resource::Gpu => gpu(ui, app, &s),
                    Resource::Npu => npu(ui, &s),
                    Resource::Battery => battery(ui, &s),
                }
                ui.add_space(12.0);
            });
        });
    });
}

/// Large name on the left, the device's model on the right.
fn title(ui: &mut Ui, name: &str, model: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).size(26.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.add(egui::Label::new(RichText::new(model).size(15.0)).truncate()); });
    });
}

/// Small captions at both ends of a line (above and below a graph).
fn caption(ui: &mut Ui, left: &str, right: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 15.0), Sense::hover());
    let f = egui::FontId::proportional(12.0);
    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, left, f.clone(), MUTED);
    ui.painter().text(r.right_center(), egui::Align2::RIGHT_CENTER, right, f, MUTED);
}

/// A captioned full-width graph of the last minute.
#[allow(clippy::too_many_arguments)]
fn chart(ui: &mut Ui, what: &str, top: &str, h: f32, a: &crate::ring::Ring, b: Option<&crate::ring::Ring>, c: Color32, max: f32) {
    ui.spacing_mut().item_spacing.y = 3.0;
    caption(ui, what, top);
    graph(ui, vec2(ui.available_width(), h), a, b, c, max);
    caption(ui, "60 seconds", "0");
    ui.spacing_mut().item_spacing.y = 8.0;
}

/// Task Manager's numbers: live values large on the left, fixed facts as a small list on the right.
fn numbers(ui: &mut Ui, live: &[(&str, String)], facts: &[(&str, String)]) {
    ui.add_space(6.0);
    let side = ui.available_width() >= 560.0 && !facts.is_empty();
    let lw = if side { ui.available_width() * 0.58 } else { ui.available_width() };
    let big = |ui: &mut Ui| {
        ui.set_width(lw);
        let per = ((lw / 150.0).floor() as usize).clamp(2, 4);
        let w = lw / per as f32 - 8.0;
        for r in live.chunks(per) {
            ui.horizontal_top(|ui| for (k, v) in r {
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(RichText::new(*k).size(12.5).color(MUTED)).truncate());
                    ui.add(egui::Label::new(RichText::new(v).size(19.0)).wrap());
                });
            });
            ui.add_space(4.0);
        }
    };
    let list = |ui: &mut Ui| {
        egui::Grid::new("facts").num_columns(2).spacing(vec2(14.0, 4.0)).min_row_height(18.0).show(ui, |ui| for (k, v) in facts {
            ui.label(RichText::new(format!("{k}:")).size(12.5).color(MUTED));
            ui.add(egui::Label::new(RichText::new(v).size(12.5)).wrap());
            ui.end_row();
        });
    };
    if side { ui.horizontal_top(|ui| { ui.vertical(big); ui.vertical(list); }); } else { ui.vertical(big); list(ui); }
}

fn cpu(ui: &mut Ui, s: &Snapshot) {
    let c = &s.cpu;
    let mixed = c.cores.iter().any(|k| !k.big);
    title(ui, "CPU", if cpu_name().is_empty() { "Processor" } else { cpu_name() });
    if c.throttling { ui.horizontal_wrapped(|ui| { chip(ui, &format!("{} Throttling", ic::HOT), WARN, tint(WARN)); ui.label(muted(&c.why)); }); }
    chart(ui, "% Utilisation", "100%", 210.0, &s.hist.cpu, None, CPU_C, 100.0);
    let mut live = vec![("Utilisation", format!("{:.0}%", c.total)), ("Speed", ghz(c.big_mhz)), ("Processes", s.procs.len().to_string()),
        ("Threads", s.threads.to_string()), ("Handles", s.handles.to_string()), ("Up time", shell::duration(s.uptime_s))];
    if mixed { live.push(("Performance cores", format!("{:.0}%", c.big_load))); live.push(("Efficiency cores", format!("{:.0}%", c.little_load))); }
    let mut facts = vec![(if mixed { "Max. speed (performance)" } else { "Max. speed" }, ghz(c.big_max))];
    if mixed { facts.push(("Max. speed (efficiency)", ghz(c.little_max))); facts.push(("Efficiency speed now", ghz(c.little_mhz))); }
    facts.push(("Logical processors", c.cores.len().to_string()));
    facts.push(("Slowed by heat", format!("{:.0}% of the last minute", s.hist.throttle.avg() * 100.0)));
    numbers(ui, &live, &facts);

    ui.add_space(4.0);
    ui.label(RichText::new("Logical processors").size(15.0));
    let gap = 6.0;
    let per = ((ui.available_width() / 150.0).floor() as usize).clamp(2, 4);
    let w = ((ui.available_width() - (per - 1) as f32 * gap) / per as f32).floor();
    for big in [true, false] {
        let list: Vec<usize> = (0..c.cores.len()).filter(|&i| c.cores[i].big == big).collect();
        if list.is_empty() { continue; }
        if mixed { ui.label(muted(if big { "Performance cores" } else { "Efficiency cores" })); }
        for r in list.chunks(per) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &i in r {
                    let k = &c.cores[i];
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if let Some(r) = s.hist.cores.get(i) { graph(ui, vec2(w, 58.0), r, None, CPU_C, 100.0); }
                        fit_label(ui, &format!("CPU {i}  ·  {:.0}%  ·  {}", k.load, ghz(k.mhz)), w);
                    });
                }
            });
        }
    }
}

/// One line of secondary text in exactly `w` px: the font shrinks a little instead of wrapping.
fn fit_label(ui: &mut Ui, text: &str, w: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
    let mut size = 12.0;
    let g = loop {
        let g = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(size), MUTED);
        if g.size().x <= w || size <= 10.0 { break g; }
        size -= 0.5;
    };
    ui.painter().galley(egui::pos2(r.left(), r.center().y - g.size().y / 2.0), g, MUTED);
}

fn memory(ui: &mut Ui, s: &Snapshot) {
    let m = &s.mem;
    let size = shell::bytes(m.total);
    title(ui, "Memory", &size);
    chart(ui, "Memory usage", &size, 190.0, &s.hist.mem, None, MEM_C, m.total as f32);
    // composition bar: in use, modified, standby, free
    caption(ui, "Memory composition", "");
    let total = m.total.max(1) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let mut x = rect.left();
    for (k, v, f) in [("In use", m.used.saturating_sub(m.modified), 0.45), ("Modified", m.modified, 0.75), ("Standby", m.standby, 0.18), ("Free", 0, 0.0)] {
        let w = if k == "Free" { rect.right() - x } else { (v as f32 / total * rect.width()).min(rect.right() - x) };
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), vec2(w.max(0.0), rect.height()));
        ui.painter().rect(r, 0, MEM_C.gamma_multiply(f), egui::Stroke::new(1.0, MEM_C.gamma_multiply(0.75)), egui::StrokeKind::Inside);
        if w > 56.0 { ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, k, egui::FontId::proportional(11.5), TEXT); }
        x += w;
    }
    numbers(ui, &[
        ("In use (compressed)", format!("{} ({})", shell::bytes(m.used), shell::bytes(m.compressed))),
        ("Available", shell::bytes(m.total.saturating_sub(m.used))),
        ("Committed", format!("{}/{} GB", gb(m.commit), gb(m.commit_limit))),
        ("Cached", shell::bytes(m.standby + m.modified)),
    ], &[
        ("Standby", shell::bytes(m.standby)),
        ("Modified", shell::bytes(m.modified)),
        ("Hard faults", format!("{:.0}/s (average {:.0})", s.hard_faults, s.hist.faults.avg())),
    ]);
}

fn disk(ui: &mut Ui, s: &Snapshot) {
    let l = &s.light;
    title(ui, "Disk", "All disks");
    chart(ui, "Active time", "100%", 150.0, &s.hist.disk_busy, None, DISK_C, 100.0);
    let top = s.hist.disk_read.max().max(s.hist.disk_write.max());
    chart(ui, "Disk transfer rate: read, and write (lighter line)", &shell::rate(top * 1.15), 90.0, &s.hist.disk_read, Some(&s.hist.disk_write), DISK_C, 0.0);
    numbers(ui, &[
        ("Active time", format!("{:.0}%", l.disk_busy)),
        ("Read speed", shell::rate(l.disk_read)),
        ("Write speed", shell::rate(l.disk_write)),
    ], &[("Queue length", format!("{:.2} (average {:.2})", l.disk_queue, s.hist.disk_queue.avg()))]);
}

fn net(ui: &mut Ui, s: &Snapshot, i: usize) {
    let Some((name, rx, tx)) = s.hist.net.get(i) else { return };
    let a = s.adapters.iter().find(|a| &a.name == name);
    let kind = match a { Some(a) if a.wifi => "Wi-Fi", Some(a) if a.bluetooth => "Bluetooth", _ => "Network" };
    title(ui, kind, name);
    chart(ui, "Throughput: receive, and send (lighter line)", &shell::bits(rx.max().max(tx.max()) * 1.15), 210.0, rx, Some(tx), NET_C, 0.0);
    if let Some(a) = a {
        numbers(ui, &[("Send", shell::bits(a.tx)), ("Receive", shell::bits(a.rx))], &[
            ("Adapter name", a.name.clone()),
            ("Connection type", (if a.wifi { "Wi-Fi" } else if a.bluetooth { "Bluetooth" } else { "Wired or other" }).to_string()),
            ("Link speed", if a.speed > 0 { format!("{:.0} Mbps", a.speed as f64 / 1e6) } else { "–".into() }),
        ]);
    }
}

fn gpu(ui: &mut Ui, app: &App, s: &Snapshot) {
    title(ui, "GPU", if app.gpu_name.is_empty() { "Graphics" } else { &app.gpu_name });
    chart(ui, "3D", "100%", 150.0, &s.hist.gpu_3d, None, GPU_C, 100.0);
    let w = ((ui.available_width() - 12.0) / 2.0).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (name, r) in [("Video decode", &s.hist.gpu_decode), ("Video encode", &s.hist.gpu_encode)] {
            ui.vertical(|ui| { ui.set_width(w); chart(ui, name, &format!("{:.0}%", r.last()), 80.0, r, None, GPU_C, 100.0); });
        }
    });
    let live: Vec<(&str, String)> = s.gpu.engines.iter().map(|(n, v)| (n.as_str(), format!("{v:.0}%"))).collect();
    let mut facts = vec![("Shared GPU memory", shell::bytes(s.gpu.shared_mem))];
    if s.gpu.dedicated_mem > 0 { facts.push(("Dedicated GPU memory", shell::bytes(s.gpu.dedicated_mem))); }
    numbers(ui, &live, &facts);
    if s.gpu.engines.is_empty() { ui.label(muted("Windows didn't report GPU engine counters.")); }
}

/// The AI chip: how busy it is, and who uses it.
fn npu(ui: &mut Ui, s: &Snapshot) {
    let Some(n) = &s.gpu.npu else { return };
    title(ui, "NPU", if n.name.is_empty() { "AI chip" } else { &n.name });
    chart(ui, "% Utilisation", "100%", 210.0, &s.hist.npu, None, NPU_C, 100.0);
    let mut users: Vec<&crate::sys::procs::Proc> = s.procs.iter().filter(|p| p.npu >= 0.5).collect();
    users.sort_by(|a, b| b.npu.total_cmp(&a.npu));
    let who = users.iter().take(3).map(|p| p.label()).collect::<Vec<_>>().join(", ");
    numbers(ui, &[
        ("Utilisation", format!("{:.0}%", n.load)),
        ("Memory in use", shell::bytes(n.mem)),
    ], &[
        ("Average (last minute)", format!("{:.0}%", s.hist.npu.avg())),
        ("Used by", if who.is_empty() { "no app right now".into() } else { who }),
    ]);
}

fn battery(ui: &mut Ui, s: &Snapshot) {
    let Some(b) = s.battery else { return };
    let info = s.battery_info.clone().unwrap_or_default();
    title(ui, "Battery", format!("{} {}", info.maker, info.name).trim());
    let (watts, span) = power_graph(&s.hist.battery_w);
    chart(ui, "Power: above the middle = charging, below = draining", &format!("±{:.1} W", span / 2.0), 190.0, &watts, None, BAT_C, span);
    let pct = b.percent(&info);
    let cap = b.capacity_mwh.unwrap_or(0);
    let rate = b.rate_mw.unwrap_or(0) as f32;
    let left = if rate < -1.0 && cap > 0 { Some(format!("{} left (at this rate)", shell::duration((cap as f32 / -rate * 3600.0) as u64))) }
        else if rate > 1.0 && cap > 0 && info.full > cap { Some(format!("{} to full", shell::duration(((info.full - cap) as f32 / rate * 3600.0) as u64))) }
        else { b.remaining_s.map(|r| format!("{} left (Windows)", shell::duration(r as u64))) };
    let avg = s.hist.battery_w.avg();
    numbers(ui, &[
        ("Charge", pct.map(|p| format!("{p:.0}%")).unwrap_or_else(|| "–".into())),
        ("Power now", b.rate_mw.map(|r| format!("{:+.1} W", r as f32 / 1000.0)).unwrap_or_else(|| "–".into())),
        ("Average (last minute)", format!("{avg:+.1} W")),
        ("Time", left.unwrap_or_else(|| if b.charging { "Charging".into() } else if b.plugged { "Plugged in".into() } else { "–".into() })),
    ], &[
        ("Energy", b.capacity_mwh.map(|c| format!("{:.1} Wh", c as f32 / 1000.0)).unwrap_or_else(|| "–".into())),
        ("Health", info.health().map(|h| format!("{h:.0}% ({:.1} of {:.1} Wh)", info.full as f32 / 1000.0, info.designed as f32 / 1000.0)).unwrap_or_else(|| "–".into())),
        ("Cycles", if info.cycles > 0 { info.cycles.to_string() } else { "not reported".into() }),
        ("Chemistry", if info.chemistry.is_empty() { "–".into() } else { info.chemistry.clone() }),
    ]);
}

/// Battery power moved up so that draining (negative watts) shows below the middle, and the graph's height.
fn power_graph(w: &crate::ring::Ring) -> (crate::ring::Ring, f32) {
    let half = (w.iter().fold(0.0f32, |a, x| a.max(x.abs())) * 1.15).max(1e-3);
    let mut out = crate::ring::Ring::default();
    for v in w.iter() { out.push(v + half); }
    (out, half * 2.0)
}
