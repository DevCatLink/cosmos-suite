//! Services: every Windows service in a Task Manager table; start, stop and restart go through the
//! admin helper (Windows asks each time). Essential services can't be stopped.

use egui::Ui;

use crate::app::{Act, App, Confirm};
use crate::sys::services::{Control, Service, State};
use super::table::{Column, col};
use super::*;

const COLS: [Column; 5] = [col("Name", 210.0, false), col("PID", 64.0, true), col("Description", 0.0, false), col("Status", 110.0, false), col("Startup type", 150.0, false)];

fn why() -> &'static str {
    if galaxy_device_info::device().samsung() {
        "Essential: Windows or your laptop needs this service (sign-in, network, sound, security, Samsung Fn keys). It can't be stopped here."
    } else {
        "Essential: Windows needs this service (sign-in, network, sound, security). It can't be stopped here."
    }
}

/// The three actions that fit this service now: (action, label, icon, allowed).
fn options(s: &Service) -> [(Control, &'static str, &'static str, bool); 3] {
    let running = s.state == State::Running;
    [(Control::Start, "Start", ic::PLAY, s.state == State::Stopped), (Control::Stop, "Stop", ic::STOP, running && !s.essential), (Control::Restart, "Restart", ic::REFRESH, running && !s.essential)]
}

pub fn page(ui: &mut Ui, app: &mut App) {
    let all = app.services.clone();
    let sel = app.svc_sel.as_ref().and_then(|n| all.as_ref()?.iter().find(|s| &s.name == n)).cloned();
    page_head(ui, "Services", |ui| {
        if cmd(ui, ic::REFRESH, "Refresh", true).clicked() { app.refresh_services(); }
        match &sel {
            Some(s) => for (c, label, icon, ok) in options(s).into_iter().rev() {
                let r = cmd(ui, icon, label, ok).on_hover_text("Windows asks for admin permission");
                let r = if s.essential && c != Control::Start { r.on_disabled_hover_text(why()) } else { r };
                if r.clicked() { ask(app, &s.name, &s.display, c, s.shared); }
            },
            None => for (l, i) in [("Restart", ic::REFRESH), ("Stop", ic::STOP), ("Start", ic::PLAY)] { cmd(ui, i, l, false); },
        }
    });
    let Some(all) = all else { ui.add_space(8.0); ui.spinner(); return };
    let q = app.search.trim().to_lowercase();
    let mut list: Vec<&Service> = all.iter()
        .filter(|s| q.is_empty() || s.name.to_lowercase().contains(&q) || s.display.to_lowercase().contains(&q) || s.description.to_lowercase().contains(&q)).collect();
    let (c, desc) = app.svc_sort;
    list.sort_by(|a, b| {
        let name = a.name.to_lowercase().cmp(&b.name.to_lowercase());
        let o = match c { 1 => a.pid.cmp(&b.pid), 2 => a.display.to_lowercase().cmp(&b.display.to_lowercase()), 3 => a.state.name().cmp(b.state.name()), 4 => a.start.cmp(b.start), _ => name };
        (if desc { o.reverse() } else { o }).then(name)
    });
    ui.spacing_mut().item_spacing.y = 0.0;
    let hit = table::header(ui, &COLS, None, Some(app.svc_sort));
    table::resort(&mut app.svc_sort, hit);
    if list.is_empty() { ui.add_space(12.0); ui.label(muted("Nothing matches the search.")); }
    egui::ScrollArea::vertical().id_salt("svcs").auto_shrink([false, false]).show_rows(ui, table::ROW, list.len(), |ui, range| {
        for s in &list[range] {
            let (rect, resp) = table::row(ui, app.svc_sel.as_ref() == Some(&s.name));
            let pid = if s.pid == 0 { String::new() } else { s.pid.to_string() };
            let color = if s.state == State::Running { TEXT } else { MUTED };
            for (r, (k, t)) in table::cells(rect, &COLS).into_iter().zip(COLS.iter().zip([s.name.as_str(), &pid, &s.display, s.state.name(), s.start])) {
                table::text(ui.painter(), r, t, 13.0, color, k.right);
            }
            let resp = resp.on_hover_ui(|ui| {
                ui.label(&s.display);
                if !s.description.is_empty() { ui.label(muted(&s.description)); }
                if s.essential { ui.label(muted(why())); }
            });
            if resp.clicked() { app.svc_sel = Some(s.name.clone()); }
            resp.context_menu(|ui| {
                app.svc_sel = Some(s.name.clone());
                for (c, label, icon, ok) in options(s) {
                    if ui.add_enabled(ok, egui::Button::new(format!("{icon}  {label}"))).clicked() { ask(app, &s.name, &s.display, c, s.shared); ui.close(); }
                }
            });
        }
    });
}

fn ask(app: &mut App, name: &str, display: &str, c: Control, shared: bool) {
    let verb = match c { Control::Start => "Start", Control::Stop => "Stop", Control::Restart => "Restart" };
    let mut body = vec![format!("{display} ({name})")];
    if c != Control::Start {
        body.push("Apps that use this service may stop working until it runs again.".into());
        if shared { body.push("It shares a process with other services; Windows keeps those running.".into()); }
    }
    app.confirm = Some(Confirm { title: format!("{verb} this service?"), body, button: verb.into(), danger: c == Control::Stop, admin: true,
        act: Act::Service { name: name.to_string(), c } });
}
