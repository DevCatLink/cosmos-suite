//! The "Speed up" sheet: the one or two fixes that help most right now, in plain words.

use egui::{RichText, Stroke};

use crate::app::App;
use crate::monitor::Snapshot;
use crate::sys::procs::{Group2, Kind, Proc};
use crate::sys::{actions, shell};
use super::*;

enum Fix { Efficiency(Vec<Proc>), End(Vec<Proc>) }

/// Title, one line, button.
type Tip = (String, String, Option<(String, Fix)>);

/// Up to two fixes that help most right now.
fn fixes(s: &Snapshot) -> Vec<Tip> {
    let mut out = vec![];
    let members = |g: &Group2| g.members.iter().map(|&i| s.procs[i].clone()).collect::<Vec<_>>();
    let found = super::slow::findings(s);
    if s.hist.throttle.avg() > 0.2 {
        out.push((format!("Your {} is hot", crate::device_name()), if s.battery.is_some() { "It slows itself down to cool off. Put it on a hard surface for a minute." } else { "It slows itself down to cool off. Check that the fans can breathe." }.to_string(), None));
    }
    let mut used: Option<usize> = None;
    if found.iter().any(|f| f.title == "Memory is short") {
        // the biggest app that may be closed
        if let Some((gi, g)) = s.groups.iter().enumerate().filter(|(_, g)| actions::protected(&s.procs[g.root]).is_ok() && g.kind != Kind::Windows)
            .max_by_key(|(_, g)| g.ram) {
            used = Some(gi);
            let name = s.procs[g.root].label().to_string();
            out.push(("Memory is almost full".into(), format!("Closing {name} frees about {}.", shell::bytes(g.ram)), Some((format!("End {name}"), Fix::End(members(g))))));
        }
    }
    for (score, gi) in super::slow::ranked(s) {
        if out.len() >= 2 || score < 8.0 { break; }
        if Some(gi) == used { continue; }
        let g = &s.groups[gi];
        let root = &s.procs[g.root];
        if actions::protected(root).is_err() { continue; }
        let name = root.label().to_string();
        let cpu: f32 = g.members.iter().map(|&i| s.procs[i].avg_cpu).sum();
        if g.kind == Kind::App && !g.eco {
            out.push((format!("{name} is using the most power"), format!("About {cpu:.0} % of the processor. Efficiency mode keeps it running, just slower and cooler."),
                Some(("Use efficiency mode".into(), Fix::Efficiency(members(g))))));
        } else {
            out.push((format!("{name} is busy in the background"), format!("About {cpu:.0} % of the processor."), Some((format!("End {name}"), Fix::End(members(g))))));
        }
        break;
    }
    out.truncate(2);
    out
}

/// The sheet itself (opened from the Speed up page).
pub fn sheet(ctx: &egui::Context, app: &mut App) {
    if !app.speedup { return; }
    let s = app.snap.clone();
    let list = fixes(&s);
    let mut close = false;
    let mut chosen: Option<Fix> = None;
    let m = egui::Modal::new(egui::Id::unique("speedup"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(24).stroke(Stroke::new(1.0, line())))
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(bold("Speed up", 22.0));
            if s.hist.cpu.len() < 10 { ui.label(muted("Still measuring: the longer Cosmos Tasks is open, the better this gets.")); }
            ui.add_space(8.0);
            if list.is_empty() {
                ui.label(bold("All good", 17.0).color(GOOD));
                ui.label(RichText::new(format!("Nothing is slowing your {} down right now.", crate::device_name())).size(14.0));
            }
            for (title, line, button) in list {
                egui::Frame::new().fill(bg(3)).corner_radius(CARD_R).inner_margin(14).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(bold(title, 16.0));
                    ui.add(egui::Label::new(RichText::new(line).size(14.0).color(MUTED)).wrap());
                    if let Some((label, fix)) = button {
                        ui.add_space(4.0);
                        if pill(ui, &label, true).clicked() { chosen = Some(fix); }
                    }
                });
                ui.add_space(8.0);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if pill(ui, "Close", true).clicked() { close = true; } });
            });
        });
    if m.should_close() || close { app.speedup = false; }
    if let Some(f) = chosen {
        app.speedup = false;
        match f {
            Fix::Efficiency(v) => app.efficiency_many(&v, true),
            Fix::End(v) => if v.len() > 1 { app.ask_end_group(&v) } else if let Some(p) = v.first() { app.ask_end(p) },
        }
    }
}
