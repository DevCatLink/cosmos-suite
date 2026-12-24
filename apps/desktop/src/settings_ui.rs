//! The Settings window: widgets and their options, desktop icons, weather place, wallpaper,
//! start-up and "Restore Windows desktop", and the suite-wide look (suite.json).

use egui::{RichText, Ui, vec2};

use crate::cells::Density;
use crate::config::{Backdrop, ClockStyle, Config, Kind, PhotoSource, SuiteLook, WallMode};
use crate::theme::{self, ic, pal};
use crate::widgets::{Data, weather::Place};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Page { #[default] Widgets, Icons, Weather, Wallpaper, Startup, Look, About }

impl Page {
    const ALL: [(Page, &'static str, &'static str); 7] = [
        (Page::Widgets, ic::APPS, "Widgets"), (Page::Icons, ic::FOLDER, "Desktop icons"), (Page::Weather, ic::WEATHER, "Weather"),
        (Page::Wallpaper, ic::PHOTO, "Wallpaper"), (Page::Startup, ic::SETTINGS, "Start & restore"), (Page::Look, ic::DARK, "Appearance"),
        (Page::About, "\u{E946}", "Updates & about"),
    ];
}

#[derive(Default)]
pub struct State {
    pub page: Page,
    /// Widget whose options are expanded.
    pub focus: Option<u32>,
    pub query: String,
    zones: Vec<(String, String)>,
    /// Status of the wallpaper layer ("attached", or why not).
    pub wall_status: String,
    /// Explorer isn't running (Cosmos Shell): our icons show whatever the switch says.
    pub no_explorer: bool,
    /// Cosmos Update, created the first time the About page is shown (it checks at most once a day).
    pub upd: Option<galaxy_update::ui::Updater>,
}

/// Cosmos Update finished something in the background: redraw the Settings window.
pub static UPD_WAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub enum Out {
    Save,
    Geocode(String),
    Place(Place),
    PickFolder(u32),
    PickVideo,
    Grid(bool),
    Wallpaper,
    Autostart(bool),
    Restore,
    Quit,
    Look(SuiteLook),
    Add(Kind),
    Remove(u32),
    Weather,
    Photo(u32),
    /// A Downloads widget's folder changed: list and watch the new one.
    Downloads,
}

/// What a change to one widget's options asks of the desktop.
pub fn after_change(kind: Kind, id: u32, before: &crate::config::Opts, after: &crate::config::Opts) -> Vec<Out> {
    let mut out = Vec::new();
    if after == before { return out; }
    out.push(Out::Save);
    let folder = after.folder != before.folder;
    if kind == Kind::Photo && (after.photo_source != before.photo_source || folder) { out.push(Out::Photo(id)); }
    if kind == Kind::Downloads && folder { out.push(Out::Downloads); }
    out
}

pub fn ui(ui: &mut Ui, st: &mut State, cfg: &mut Config, data: &Data, look: &SuiteLook, autostart: bool, out: &mut Vec<Out>) {
    let p = pal();
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, if look.backdrop == Backdrop::Solid { p.bg } else { egui::Color32::TRANSPARENT });
    let side = egui::Rect::from_min_size(full.min, vec2(220.0, full.height()));
    let main = egui::Rect::from_min_max(egui::pos2(side.right(), full.top()), full.max);
    let mut s = ui.new_child(egui::UiBuilder::new().max_rect(side.shrink2(vec2(12.0, 16.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    s.horizontal(|ui| { ui.add_space(8.0); ui.label(theme::bold("Cosmos Desktop", 20.0)); });
    s.add_space(12.0);
    s.spacing_mut().item_spacing.y = 4.0;
    for (pg, glyph, name) in Page::ALL {
        let sel = st.page == pg;
        // monochrome icons; the selected page takes the accent pill (as in Cosmos Settings)
        let (r, resp) = s.allocate_exact_size(vec2(196.0, 44.0), egui::Sense::click());
        if sel || resp.hovered() { s.painter().rect_filled(r, 255.0, if sel { p.accent_bg } else { p.card }); }
        let col = if sel { p.accent_text } else { p.text };
        s.painter().text(egui::pos2(r.left() + 24.0, r.center().y), egui::Align2::CENTER_CENTER, glyph, theme::font(16.0), if sel { p.accent_text } else { p.muted });
        s.painter().text(egui::pos2(r.left() + 48.0, r.center().y), egui::Align2::LEFT_CENTER, name, theme::font(14.5), col);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { st.page = pg; }
    }
    let mut m = ui.new_child(egui::UiBuilder::new().max_rect(main.shrink2(vec2(24.0, 16.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    egui::ScrollArea::vertical().id_salt("settings-page").auto_shrink([false, false]).show(&mut m, |ui| {
        ui.set_width(ui.available_width().min(720.0));
        match st.page {
            Page::Widgets => widgets_page(ui, st, cfg, data, out),
            Page::Icons => icons_page(ui, st.no_explorer, cfg, out),
            Page::Weather => weather_page(ui, st, cfg, data, out),
            Page::Wallpaper => wallpaper_page(ui, st, cfg, data, out),
            Page::Startup => startup_page(ui, autostart, out),
            Page::Look => look_page(ui, look, out),
            Page::About => about_page(ui, st, data, out),
        }
    });
}

fn widgets_page(ui: &mut Ui, st: &mut State, cfg: &mut Config, data: &Data, out: &mut Vec<Out>) {
    let p = pal();
    ui.heading("Widgets");
    ui.label(RichText::new("Tip: the pencil button on the desktop (or a long press on empty desktop with your own icons on) starts edit mode, where you drag, resize and add widgets directly.").color(p.muted));
    theme::card(ui, "On your desktop", |ui| {
        if cfg.widgets.is_empty() { ui.label(RichText::new("No widgets yet.").color(p.muted)); }
        let ids: Vec<u32> = cfg.widgets.iter().map(|w| w.id).collect();
        for id in ids {
            let Some(w) = cfg.widgets.iter_mut().find(|w| w.id == id) else { continue };
            let open = st.focus == Some(id);
            ui.horizontal(|ui| {
                let hidden = !crate::widgets::available(w.kind, data);
                let label = format!("{}  {}×{}{}", w.kind.name(), w.w, w.h, if hidden { format!("  (hidden: {})", crate::widgets::needs(w.kind)) } else { String::new() });
                if ui.add(egui::Button::new(label).fill(egui::Color32::TRANSPARENT)).clicked() { st.focus = if open { None } else { Some(id) }; }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(ic::REMOVE).on_hover_text("Remove").clicked() { out.push(Out::Remove(id)); }
                    if ui.small_button(if open { "\u{E70E}" } else { "\u{E70D}" }).clicked() { st.focus = if open { None } else { Some(id) }; }
                });
            });
            if open { widget_options(ui, st, w, out); }
            ui.separator();
        }
    });
    theme::card(ui, "Add a widget", |ui| {
        ui.horizontal_wrapped(|ui| {
            for k in Kind::ALL {
                if !crate::widgets::available(k, data) { continue; }
                if theme::pill(ui, format!("{}  {}", ic::ADD, k.name())).clicked() { out.push(Out::Add(k)); }
            }
        });
        if !data.phone.present {
            ui.label(RichText::new("Phone and Calendar appear when Cosmos Share is running (they come from your phone).").small().color(p.muted));
        }
        if !data.index_installed { ui.label(RichText::new("Search appears once Cosmos Index is installed.").small().color(p.muted)); }
        if !data.mail_installed { ui.label(RichText::new("Mail appears once Cosmos Mail is installed.").small().color(p.muted)); }
    });
}

fn widget_options(ui: &mut Ui, st: &mut State, w: &mut crate::config::WidgetCfg, out: &mut Vec<Out>) {
    let p = pal();
    let before = w.opts.clone();
    ui.indent(("opts", w.id), |ui| {
        match w.kind {
            Kind::Clock => {
                theme::segmented(ui, &mut w.opts.clock_style, &[(ClockStyle::OneUi, "One UI"), (ClockStyle::Digital, "Digital"), (ClockStyle::Analog, "Analog")]);
                theme::switch_row(ui, "Show seconds", "Redraws every second (a little more power)", &mut w.opts.seconds);
                ui.horizontal(|ui| {
                    ui.label("Second time zone");
                    if st.zones.is_empty() { st.zones = crate::widgets::clock::zones(); }
                    let cur = if w.opts.tz2.is_empty() { "None".to_string() } else { w.opts.tz2.clone() };
                    egui::ComboBox::from_id_salt(("tz", w.id)).selected_text(cur).width(280.0).height(360.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut w.opts.tz2, String::new(), "None");
                        for (k, label) in &st.zones { ui.selectable_value(&mut w.opts.tz2, k.clone(), label); }
                    });
                });
            }
            Kind::Notes => {
                ui.horizontal(|ui| {
                    ui.label("Colour");
                    for i in 0..crate::widgets::notes::TINTS.len() as u8 {
                        let c = crate::widgets::notes::tint(i).unwrap_or(egui::Color32::from_gray(30));
                        let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::click());
                        ui.painter().circle(r.center(), 11.0, c, egui::Stroke::new(if w.opts.tint == i { 2.0 } else { 1.0 }, if w.opts.tint == i { p.accent } else { p.line }));
                        if resp.clicked() { w.opts.tint = i; }
                    }
                });
            }
            Kind::Photo => {
                theme::segmented(ui, &mut w.opts.photo_source, &[(PhotoSource::Gallery, "Cosmos Gallery"), (PhotoSource::Folder, "A folder")]);
                if w.opts.photo_source == PhotoSource::Folder {
                    ui.horizontal(|ui| {
                        ui.label(if w.opts.folder.is_empty() { "No folder chosen".to_string() } else { w.opts.folder.clone() });
                        if theme::pill(ui, "Choose…").clicked() { out.push(Out::PickFolder(w.id)); }
                    });
                }
                ui.horizontal(|ui| {
                    ui.label("Change every");
                    theme::segmented(ui, &mut w.opts.interval_min, &[(5, "5 min"), (15, "15 min"), (60, "1 h"), (0, "Only on tap")]);
                });
            }
            Kind::Downloads => {
                ui.horizontal(|ui| {
                    ui.label(if w.opts.folder.is_empty() { "Your Downloads folder".to_string() } else { w.opts.folder.clone() });
                    if theme::pill(ui, "Choose…").clicked() { out.push(Out::PickFolder(w.id)); }
                    if !w.opts.folder.is_empty() && theme::pill(ui, "Use Downloads").clicked() { w.opts.folder.clear(); }
                });
            }
            Kind::Links => {
                let mut remove = None;
                for (i, l) in w.opts.links.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(&l.name);
                        ui.label(RichText::new(&l.target).color(p.muted).small());
                        if theme::pill(ui, "Remove").clicked() { remove = Some(i); }
                    });
                }
                if let Some(i) = remove { w.opts.links.remove(i); }
                if w.opts.links.is_empty() { ui.label(RichText::new("No links yet: add them with + on the widget.").color(p.muted)); }
            }
            Kind::Countdown => {
                ui.horizontal(|ui| { ui.label("Name"); ui.add(egui::TextEdit::singleline(&mut w.opts.text).hint_text("New Year").desired_width(220.0)); });
                ui.horizontal(|ui| {
                    ui.label("Date");
                    ui.add(egui::TextEdit::singleline(&mut w.opts.date).hint_text("2027-01-01").desired_width(120.0));
                    if !w.opts.date.trim().is_empty() && crate::widgets::countdown::parse_date(&w.opts.date).is_none() {
                        ui.label(RichText::new("Year-month-day, e.g. 2027-01-01").color(theme::ATTN));
                    }
                });
            }
            Kind::Weather | Kind::WeatherClock => { ui.label(RichText::new("Place and units: see the Weather page.").color(p.muted)); }
            _ => { ui.label(RichText::new("Resize it in edit mode (drag the ↘ handle).").color(p.muted)); }
        }
    });
    out.extend(after_change(w.kind, w.id, &before, &w.opts));
}

fn icons_page(ui: &mut Ui, no_explorer: bool, cfg: &mut Config, out: &mut Vec<Out>) {
    let p = pal();
    ui.heading("Desktop icons");
    theme::card(ui, "", |ui| {
        let mut on = cfg.icon_grid;
        if theme::switch_row(ui, "Replace desktop icons", "Hide Explorer's desktop icons and show Cosmos Desktop's own grid (open, rename, delete, drag & drop). Turn on to get the Cosmos right-click menu on the desktop too: Explorer's own menu can't be restyled. Explorer's icons come back when you quit.", &mut on) {
            out.push(Out::Grid(on));
        }
        if no_explorer && !cfg.icon_grid {
            ui.label(RichText::new("Cosmos Shell runs instead of Explorer, so Cosmos Desktop shows your icons now. This switch counts again when Explorer is back.").color(p.muted));
        }
        ui.add_space(6.0);
        ui.add_enabled_ui(cfg.icon_grid || no_explorer, |ui| {
            if theme::switch_row(ui, "Auto arrange", "Icons fill the columns from the top left and flow around widgets", &mut cfg.auto_arrange) { out.push(Out::Save); }
            ui.horizontal(|ui| {
                ui.label("Icon size");
                if theme::segmented(ui, &mut cfg.icon_size, &[(32, "Small"), (48, "Medium"), (64, "Large")]) { out.push(Out::Save); }
            });
        });
        ui.add_space(6.0);
        if theme::switch_row(ui, "Edit button", "Small pencil button at the bottom right of the desktop", &mut cfg.edit_button) { out.push(Out::Save); }
    });
    theme::card(ui, "Home-screen grid", |ui| {
        ui.label(RichText::new("Widgets and icons snap to the same grid of cells, like One UI.").color(p.muted));
        ui.horizontal(|ui| {
            ui.label("Grid density");
            if theme::segmented(ui, &mut cfg.density, &[(Density::Comfortable, "Comfortable"), (Density::Compact, "Compact")]) { out.push(Out::Save); }
        });
        if theme::switch_row(ui, "Show grid while editing", "Faint outlines of the cells in edit mode", &mut cfg.show_grid) { out.push(Out::Save); }
    });
    if !no_explorer { ui.label(RichText::new("Without your own icons, Explorer's icons stay and only the widget cards take clicks.").small().color(p.muted)); }
}

fn weather_page(ui: &mut Ui, st: &mut State, cfg: &mut Config, data: &Data, out: &mut Vec<Out>) {
    let p = pal();
    ui.heading("Weather");
    theme::card(ui, "Place", |ui| {
        ui.label(if cfg.weather.place.is_empty() { RichText::new("No place chosen yet").color(p.muted) } else { RichText::new(&cfg.weather.place) });
        ui.horizontal(|ui| {
            let te = ui.add(egui::TextEdit::singleline(&mut st.query).hint_text("City, e.g. Berlin").desired_width(260.0));
            let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (theme::accent_button(ui, &format!("{}  Search", ic::SEARCH)).clicked() || enter) && !st.query.trim().is_empty() {
                out.push(Out::Geocode(st.query.clone()));
            }
            if data.weather.searching { ui.spinner(); }
        });
        for pl in &data.weather.places {
            if ui.add(egui::Button::new(format!("{}  ·  {}", pl.name, pl.detail)).fill(p.item).corner_radius(10)).clicked() { out.push(Out::Place(pl.clone())); }
        }
        if let Some(e) = &data.weather.error { ui.label(RichText::new(e).color(p.muted)); }
        ui.add_space(6.0);
        if theme::switch_row(ui, "Use Windows location", "Instead of the city above (needs Windows location turned on)", &mut cfg.weather.use_windows_location) { out.push(Out::Save); out.push(Out::Weather); }
        let mut f = cfg.weather.fahrenheit;
        ui.horizontal(|ui| {
            ui.label("Units");
            if theme::segmented(ui, &mut f, &[(false, "°C"), (true, "°F")]) { cfg.weather.fahrenheit = f; out.push(Out::Save); out.push(Out::Weather); }
        });
    });
    ui.label(RichText::new("Forecast by Open-Meteo.com (free, no account). Only the place you chose is sent. Updates every 30 minutes, every 2 hours on a metered connection (phone hotspot), never with battery saver on.").small().color(p.muted));
}

fn wallpaper_page(ui: &mut Ui, st: &State, cfg: &mut Config, data: &Data, out: &mut Vec<Out>) {
    let p = pal();
    ui.heading("Wallpaper");
    theme::card(ui, "", |ui| {
        let before = cfg.wallpaper.clone();
        theme::segmented(ui, &mut cfg.wallpaper.mode, &[(WallMode::Windows, "Windows wallpaper"), (WallMode::Gradient, "One UI gradient"), (WallMode::Video, "Video")]);
        match cfg.wallpaper.mode {
            WallMode::Windows => { ui.label(RichText::new("Your Windows wallpaper stays as it is.").color(p.muted)); }
            WallMode::Gradient => {
                ui.horizontal_wrapped(|ui| {
                    for (i, name) in crate::wallpaper::GRADIENTS.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(vec2(128.0, 92.0), egui::Sense::click());
                        let img = egui::Rect::from_min_size(r.min, vec2(128.0, 72.0));
                        crate::wallpaper::paint(&ui.painter().with_clip_rect(img), img, i as u8);
                        let sel = cfg.wallpaper.gradient == i as u8;
                        ui.painter().rect_stroke(img, 8.0, egui::Stroke::new(if sel { 3.0 } else { 1.0 }, if sel { p.accent } else { p.line }), egui::StrokeKind::Outside);
                        ui.painter().text(egui::pos2(r.left(), img.bottom() + 4.0), egui::Align2::LEFT_TOP, *name, theme::font(12.0), if sel { p.accent_text } else { p.muted });
                        if resp.clicked() { cfg.wallpaper.gradient = i as u8; }
                    }
                });
            }
            WallMode::Video => {
                ui.horizontal(|ui| {
                    ui.label(if cfg.wallpaper.video.is_empty() { "No video chosen".to_string() } else { cfg.wallpaper.video.clone() });
                    if theme::pill(ui, "Choose video…").clicked() { out.push(Out::PickVideo); }
                });
                if data.power.percent.is_some() { theme::switch_row(ui, "Pause on battery", "Plays only while plugged in", &mut cfg.wallpaper.pause_on_battery); }
                ui.label(RichText::new("Muted, looping, hardware-decoded. Pauses whenever a window is maximized or full screen.").small().color(p.muted));
            }
        }
        if cfg.wallpaper != before { out.push(Out::Save); out.push(Out::Wallpaper); }
        if cfg.wallpaper.mode != WallMode::Windows && !st.wall_status.is_empty() { ui.label(RichText::new(&st.wall_status).small().color(p.muted)); }
    });
}

fn startup_page(ui: &mut Ui, autostart: bool, out: &mut Vec<Out>) {
    let p = pal();
    ui.heading("Start & restore");
    theme::card(ui, "", |ui| {
        let mut on = autostart;
        if theme::switch_row(ui, "Start with Windows", "Adds Cosmos Desktop to your sign-in apps (HKCU, no admin)", &mut on) { out.push(Out::Autostart(on)); }
    });
    theme::card(ui, "Restore Windows desktop", |ui| {
        ui.label("Shows Explorer's desktop icons again, removes Cosmos Desktop's wallpaper, turns off start with Windows and quits. Your widgets and notes are kept for next time.");
        ui.label(RichText::new("Same as running GalaxyDesktop.exe --restore.").small().color(p.muted));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if theme::accent_button(ui, "Restore Windows desktop").clicked() { out.push(Out::Restore); }
            if theme::pill(ui, "Quit Cosmos Desktop").clicked() { out.push(Out::Quit); }
        });
    });
}

fn look_page(ui: &mut Ui, look: &SuiteLook, out: &mut Vec<Out>) {
    ui.heading("Appearance");
    theme::card(ui, "Shared by every Cosmos Suite app", |ui| {
        let mut l = look.clone();
        let mut pal_i = l.palette_index();
        ui.label("Colours");
        let opts: Vec<(usize, &str)> = theme::PALETTES.iter().enumerate().map(|(i, p)| (i, p.name)).collect();
        if theme::segmented(ui, &mut pal_i, &opts) { l.palette = theme::PALETTES[pal_i].name.to_string(); }
        ui.add_space(6.0);
        ui.label("Window material (Settings window)");
        theme::segmented(ui, &mut l.backdrop, &[(Backdrop::Solid, "Solid"), (Backdrop::Mica, "Mica"), (Backdrop::Acrylic, "Acrylic")]);
        if &l != look { out.push(Out::Look(l)); }
    });
}

fn about_page(ui: &mut Ui, st: &mut State, data: &Data, out: &mut Vec<Out>) {
    let p = pal();
    ui.heading("About");
    theme::card(ui, "", |ui| {
        ui.label(theme::bold(format!("Cosmos Desktop {}", env!("CARGO_PKG_VERSION")), 16.0));
        ui.label(RichText::new("Part of Cosmos Suite · One UI widgets for Windows").color(p.muted));
        ui.add_space(6.0);
        ui.label(format!("Memory in use: {:.0} MB", crate::perf::working_set_mb()));
        ui.label(format!("Cosmos Share link: {}", if data.phone.present { if data.phone.connected { "phone connected" } else { "running, phone not connected" } } else { "not running" }));
        ui.label(format!("Settings and layout: {}", crate::util::data_dir().join("desktop.json").display()));
        ui.label(RichText::new("Performance log: start with --perf, then read perf.jsonl in the same folder.").small().color(p.muted));
    });
    ui.add_space(16.0);
    let upd = st.upd.get_or_insert_with(|| {
        let mut u = galaxy_update::ui::Updater::new("Desktop", env!("CARGO_PKG_VERSION"));
        // our message loop isn't egui's: wake the desktop thread, which redraws this window
        u.controller().set_waker(|| { UPD_WAKE.store(true, std::sync::atomic::Ordering::Release); crate::jobs::wake(); });
        u
    });
    upd.controller().tick();
    // Cosmos Update draws its own card; "Restart to update" quits the desktop, which installs on exit
    if upd.settings_card(ui) { out.push(Out::Quit); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_downloads_folder_refreshes_the_list() {
        let before = crate::config::Opts::default();
        let mut after = before.clone();
        after.folder = "D:\\Downloads".into();
        let o = after_change(Kind::Downloads, 7, &before, &after);
        assert!(o.iter().any(|x| matches!(x, Out::Save)));
        assert!(o.iter().any(|x| matches!(x, Out::Downloads)), "the widget must list and watch the new folder");
        assert!(after_change(Kind::Downloads, 7, &after, &after).is_empty());
        let o = after_change(Kind::Photo, 7, &before, &after);
        assert!(o.iter().any(|x| matches!(x, Out::Photo(7))) && !o.iter().any(|x| matches!(x, Out::Downloads)));
    }
}
