//! Time & language: time zone (SetDynamicTimeZoneInformation, no admin), automatic time zone and
//! time (machine settings: one UAC prompt each), 24-hour clock, date format and first day of the
//! week (HKCU Control Panel\International), languages and keyboards (links to add them).

use egui::Ui;

use super::*;
use crate::actions::{Op, Plan};
use crate::elevate::{TZAUTO, W32TIME};
use crate::reg::{self, Hive, Val};
use crate::sys::{intl, timezone};
use crate::undo::Change;

const PAGE: &str = "Time & language";

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Date and time", |ui, app| {
        let cur = timezone::current();
        let tz_auto = reg::dword(Hive::Hklm, TZAUTO, "Start") == Some(3);
        let name = app.zones.iter().find(|z| z.0 == cur).map(|z| z.1.clone()).unwrap_or_else(|| cur.clone());
        row(ui, "Time zone", if tz_auto { "Set automatically. Turn that off to pick one." } else { "" }, |ui| {
            undo_chip(ui, app, "timezone");
            ui.add_enabled_ui(!tz_auto && !app.zones.is_empty(), |ui| {
                egui::ComboBox::from_id_salt("tz").width(300.0).selected_text(name.clone()).height(420.0).show_ui(ui, |ui| {
                    for (k, d) in app.zones.clone() {
                        if ui.selectable_label(k == cur, &d).clicked() && k != cur {
                            app.change(Plan { key: "timezone".into(), page: PAGE, label: format!("Time zone: {name} → {d}"), changes: vec![Change::TimeZone { prev: cur.clone() }], ops: vec![Op::TimeZone(k)] }, "");
                        }
                    }
                });
            });
        });
        sep(ui);
        row(ui, "Set time zone automatically", "Uses your location. A setting for the whole PC.", |ui| {
            if switch(ui, tz_auto) {
                let (v, p) = if tz_auto { ("off", "on") } else { ("on", "off") };
                app.change(Plan::admin_one("tzauto", PAGE, format!("Set time zone automatically: {p} → {v}"), "tzauto".into(), v.into(), p.into()),
                    "Windows' automatic time zone service. Cosmos Settings only switches it on or off; Undo puts it back.");
            }
            undo_chip(ui, app, "tzauto");
        });
        sep(ui);
        let ty = reg::string(Hive::Hklm, W32TIME, "Type").unwrap_or_else(|| "NTP".into());
        let auto = ty != "NoSync";
        row(ui, "Set time automatically", "From time.windows.com. A setting for the whole PC.", |ui| {
            if switch(ui, auto) {
                let v = if auto { "NoSync" } else { "NTP" };
                app.change(Plan::admin_one("autotime", PAGE, format!("Set time automatically: {} → {}", onoff(auto), onoff(!auto)), "autotime".into(), v.into(), ty.clone()),
                    "Windows' time service synchronises the clock. Cosmos Settings only switches it; Undo puts it back.");
            }
            undo_chip(ui, app, "autotime");
        });
        sep(ui);
        row(ui, "Sync now and more", "Daylight saving, extra calendars, other clocks.", |ui| link(ui, "Open in Windows Settings", "ms-settings:dateandtime"));
    });
    section(ui, app, "Formats", |ui, app| {
        let h24 = intl::clock24();
        row(ui, "24-hour clock", if h24 { "14:30" } else { "2:30 PM" }, |ui| {
            if switch(ui, h24) {
                let vals = intl::clock_values(!h24);
                let v: Vec<(&str, &str, Val)> = vals.iter().map(|(n, x)| (intl::INTL, *n, Val::Sz(x.clone()))).collect();
                app.change(Plan::reg("intl:clock24", PAGE, format!("24-hour clock: {} → {}", onoff(h24), onoff(!h24)), &v), "");
            }
            undo_chip(ui, app, "intl:clock24");
        });
        sep(ui);
        let sd = intl::get("sShortDate");
        let cur = intl::SHORT_DATES.iter().position(|d| d.0 == sd);
        row(ui, "Short date", "", |ui| {
            undo_chip(ui, app, "intl:shortdate");
            egui::ComboBox::from_id_salt("sdate").width(200.0).selected_text(cur.map(|i| intl::SHORT_DATES[i].1.to_string()).unwrap_or(sd.clone())).show_ui(ui, |ui| {
                for (f, ex) in intl::SHORT_DATES {
                    if ui.selectable_label(f == sd, ex).clicked() && f != sd {
                        app.change(Plan::reg("intl:shortdate", PAGE, format!("Short date: {sd} → {f}"), &[(intl::INTL, "sShortDate", Val::Sz(f.into()))]), "");
                    }
                }
            });
        });
        sep(ui);
        let fd: usize = intl::get("iFirstDayOfWeek").parse().unwrap_or(0).min(6);
        row(ui, "First day of the week", "", |ui| {
            undo_chip(ui, app, "intl:firstday");
            egui::ComboBox::from_id_salt("fday").width(200.0).selected_text(intl::WEEKDAYS[fd]).show_ui(ui, |ui| {
                for (i, d) in intl::WEEKDAYS.iter().enumerate() {
                    if ui.selectable_label(i == fd, *d).clicked() && i != fd {
                        app.change(Plan::reg("intl:firstday", PAGE, format!("First day of the week: {} → {d}", intl::WEEKDAYS[fd]), &[(intl::INTL, "iFirstDayOfWeek", Val::Sz(i.to_string()))]), "");
                    }
                }
            });
        });
        sep(ui);
        row(ui, "Region and all formats", "Country, number and currency formats.", |ui| link(ui, "Open in Windows Settings", "ms-settings:regionformatting"));
    });
    section(ui, app, "Language and keyboards", |ui, _app| {
        let langs = intl::languages();
        row(ui, "Languages", &if langs.is_empty() { "–".to_string() } else { langs.join(" · ") }, |ui| link(ui, "Add or change", "ms-settings:regionlanguage"));
        sep(ui);
        row(ui, "Keyboards", &intl::keyboards().join(" · "), |ui| link(ui, "Add or change", "ms-settings:keyboard"));
        sep(ui);
        row(ui, "Typing", "Suggestions, autocorrect, touch keyboard.", |ui| link(ui, "Open in Windows Settings", "ms-settings:typing"));
    });
}
