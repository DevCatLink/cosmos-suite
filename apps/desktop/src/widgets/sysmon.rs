//! System monitor: CPU (GetSystemTimes), RAM (GlobalMemoryStatusEx), disk C: and network
//! throughput (GetIfTable2). Sampled every 2 s only while the widget is on screen and the desktop
//! is not covered; nothing runs otherwise. GPU load and temperature (NVIDIA driver) and
//! the CPU temperature (LibreHardwareMonitor's web server) come from widgets/sensors.rs; Windows
//! itself only gives CPU temperatures to administrators.

use std::collections::VecDeque;
use std::time::Instant;

use egui::{Align2, Color32, Rect, Stroke, Ui, pos2, vec2};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::w;

use crate::config::WidgetCfg;
use crate::theme::{self, pal};
use crate::widgets::Data;

pub const PERIOD_MS: u64 = 2000;
const HISTORY: usize = 40;

#[derive(Default)]
pub struct Monitor {
    prev_cpu: Option<(u64, u64)>,
    prev_net: Option<(u64, u64, Instant)>,
    pub cpu: VecDeque<f32>,
    pub ram: VecDeque<f32>,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub disk_used: f32,
    pub disk_free_gb: f32,
    pub down_kbs: f32,
    pub up_kbs: f32,
    disk_at: Option<Instant>,
    sensors: super::sensors::Sensors,
    pub gpu: VecDeque<f32>,
    pub reading: super::sensors::Reading,
}

fn ft(t: FILETIME) -> u64 { ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64 }

impl Monitor {
    pub fn sample(&mut self) {
        // last tick's sensor values (read on their own thread), then ask for the next ones
        self.reading = self.sensors.get();
        if let Some(l) = self.reading.gpu_load { push(&mut self.gpu, l); }
        self.sensors.tick();
        let (mut idle, mut kern, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kern), Some(&mut user)) }.is_ok() {
            let total = ft(kern) + ft(user); // kernel time includes idle time
            let idle = ft(idle);
            if let Some((pt, pi)) = self.prev_cpu {
                let dt = total.saturating_sub(pt).max(1);
                let busy = 1.0 - idle.saturating_sub(pi) as f32 / dt as f32;
                push(&mut self.cpu, busy.clamp(0.0, 1.0));
            }
            self.prev_cpu = Some((total, idle));
        }
        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
            self.ram_total_gb = m.ullTotalPhys as f32 / 1073741824.0;
            self.ram_used_gb = (m.ullTotalPhys - m.ullAvailPhys) as f32 / 1073741824.0;
            push(&mut self.ram, m.dwMemoryLoad as f32 / 100.0);
        }
        if self.disk_at.is_none_or(|t| t.elapsed().as_secs() >= 60) {
            let (mut free, mut total) = (0u64, 0u64);
            if unsafe { GetDiskFreeSpaceExW(w!("C:\\"), None, Some(&mut total), Some(&mut free)) }.is_ok() && total > 0 {
                self.disk_used = 1.0 - free as f32 / total as f32;
                self.disk_free_gb = free as f32 / 1073741824.0;
            }
            self.disk_at = Some(Instant::now());
        }
        if let Some((rx, tx)) = net_octets() {
            let now = Instant::now();
            if let Some((prx, ptx, t)) = self.prev_net {
                let dt = now.duration_since(t).as_secs_f32().max(0.1);
                self.down_kbs = rx.saturating_sub(prx) as f32 / 1024.0 / dt;
                self.up_kbs = tx.saturating_sub(ptx) as f32 / 1024.0 / dt;
            }
            self.prev_net = Some((rx, tx, now));
        }
    }
}

fn push(q: &mut VecDeque<f32>, v: f32) {
    if q.len() >= HISTORY { q.pop_front(); }
    q.push_back(v);
}

/// Bytes received/sent on all connected physical-ish interfaces (no loopback, no filters).
fn net_octets() -> Option<(u64, u64)> {
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() || t.is_null() { return None; }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        let (mut rx, mut tx) = (0u64, 0u64);
        for r in rows {
            let hw = r.InterfaceAndOperStatusFlags._bitfield & 1 != 0; // HardwareInterface
            let filter = r.InterfaceAndOperStatusFlags._bitfield & 2 != 0; // FilterInterface
            if hw && !filter && r.OperStatus == windows::Win32::NetworkManagement::Ndis::IfOperStatusUp {
                rx += r.InOctets;
                tx += r.OutOctets;
            }
        }
        FreeMibTable(t as _);
        Some((rx, tx))
    }
}

fn rate(kbs: f32) -> String { if kbs >= 1024.0 { format!("{:.1} MB/s", kbs / 1024.0) } else { format!("{kbs:.0} KB/s") } }

fn spark(p: &egui::Painter, r: Rect, q: &VecDeque<f32>, col: Color32) {
    if q.len() < 2 { return; }
    let n = HISTORY as f32 - 1.0;
    let off = HISTORY - q.len();
    let pts: Vec<egui::Pos2> = q.iter().enumerate().map(|(i, v)| pos2(r.left() + (i + off) as f32 / n * r.width(), r.bottom() - v * r.height())).collect();
    let mesh_col = col.gamma_multiply(0.18);
    for w in pts.windows(2) {
        let quad = vec![w[0], w[1], pos2(w[1].x, r.bottom()), pos2(w[0].x, r.bottom())];
        p.add(egui::Shape::convex_polygon(quad, mesh_col, Stroke::NONE));
    }
    p.add(egui::Shape::line(pts, Stroke::new(2.0, col)));
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data) {
    let p = pal();
    let s = &d.sys;
    let painter = ui.painter().clone();
    let cpu = s.cpu.back().copied().unwrap_or(0.0);
    let green = theme::GOOD;
    let with_temp = |pct: f32, t: Option<f32>| match t { Some(t) => format!("{:.0}%  {t:.0}°C", pct * 100.0), None => format!("{:.0}%", pct * 100.0) };
    let mut items: Vec<(&str, String, &VecDeque<f32>, Color32)> = vec![
        ("CPU", with_temp(cpu, s.reading.cpu_temp), &s.cpu, p.accent),
        ("RAM", format!("{:.1}/{:.0} GB", s.ram_used_gb, s.ram_total_gb), &s.ram, green),
    ];
    // The graphics card next to them (only where its driver reports it)
    if let Some(g) = s.gpu.back().copied() { items.push(("GPU", with_temp(g, s.reading.gpu_temp), &s.gpu, Color32::from_rgb(0xF2, 0x9A, 0x3A))); }
    let n = items.len();
    let net = format!("↓ {}   ↑ {}   C: {:.0} GB free", rate(s.down_kbs), rate(s.up_kbs), s.disk_free_gb);
    if w.h <= 1 {
        // one row of cells: compact lines, label left and value right, no graphs
        let rows = if w.w >= 4 { n + 1 } else { n };
        let lh = r.height() / rows as f32;
        for (i, (label, value, _, col)) in items.iter().enumerate() {
            let y = r.top() + lh * (i as f32 + 0.5);
            painter.circle_filled(pos2(r.left() + 4.0, y), 4.0, *col);
            painter.text(pos2(r.left() + 14.0, y), Align2::LEFT_CENTER, *label, theme::font(12.0), p.muted);
            painter.text(pos2(r.right(), y), Align2::RIGHT_CENTER, value, theme::font_bold(14.0), p.text);
        }
        if rows > n { painter.text(pos2(r.left(), r.top() + lh * (n as f32 + 0.5)), Align2::LEFT_CENTER, net, theme::font(11.0), p.muted); }
        return;
    }
    // two or more rows: label + value per resource, with a sparkline where there is room
    let wide = w.w >= 4;
    // two equal columns with a 16 px gutter: both values end on their column's right edge
    let gap = if wide { 16.0 } else { 0.0 };
    let colw = if wide { (r.width() - gap * (n - 1) as f32) / n as f32 } else { r.width() };
    let footer = if wide { 24.0 } else { 0.0 };
    let block_h = if wide { r.height() - footer } else { (r.height() - 8.0 * (n - 1) as f32) / n as f32 };
    for (i, (label, value, hist, col)) in items.iter().enumerate() {
        let (x, y) = if wide { (r.left() + (colw + gap) * i as f32, r.top()) } else { (r.left(), r.top() + i as f32 * (block_h + 8.0)) };
        painter.text(pos2(x, y + 9.0), Align2::LEFT_CENTER, *label, theme::font(12.0), p.muted);
        painter.text(pos2(x + colw, y + 9.0), Align2::RIGHT_CENTER, value, theme::font_bold(14.0), p.text);
        let gh = block_h - 24.0;
        if gh >= 16.0 {
            let g = Rect::from_min_size(pos2(x, y + 24.0), vec2(colw, gh));
            spark(&painter, g, hist, *col);
        }
    }
    if wide { painter.text(r.left_bottom(), Align2::LEFT_BOTTOM, net, theme::font(12.0), p.muted); }
}
