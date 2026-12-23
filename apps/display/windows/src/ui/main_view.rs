//! The Cosmos Display window: tablet status + streaming control, what to show (second screen,
//! mirror, one window), quality presets, pairing, the virtual display driver, USB help, settings.

use egui::{Color32, RichText, Ui};
use galaxy_display_proto::{Link, Mode, Transport};

use super::*;
use crate::settings::{Arrange, Backdrop, ModePref, Preset, TransportPref};
use crate::state::{self, DriverState};
use crate::{driver, net, stream, sys};

pub struct View {
    pub backdrop: Backdrop,
    pub translucent: bool,
    install_open: bool,
    /// "More options" opened: everything but the main card.
    more: bool,
    windows: Vec<(isize, String)>,
    hotkey_failed: bool,
    /// Cosmos Update (chip above the card when an update is ready, card under More options).
    pub upd: galaxy_update::ui::Updater,
    /// The updater's background thread wakes our window (set after its first frame).
    pub upd_wake: bool,
    /// "Restart to update" was tapped.
    pub quit: bool,
    /// The window should be this tall (logical px): it sizes itself to its content.
    pub want_h: Option<f32>,
    /// Content height the window was last sized for (a manual resize is kept until it changes).
    sized_for: f32,
    /// Tallest the window may grow (90 % of the work area), set by the window owner.
    pub max_h: f32,
}

/// Outer padding of the window content.
pub const PAD: f32 = 16.0;
/// Width of the compact window (logical px).
pub const WIDTH: f32 = 440.0;

impl View {
    pub fn new() -> View {
        View { backdrop: Backdrop::Solid, translucent: false, install_open: false, more: false, windows: vec![], hotkey_failed: false,
            upd: galaxy_update::ui::Updater::new("Display", env!("CARGO_PKG_VERSION")), upd_wake: false, quit: false, want_h: None, sized_for: 0.0, max_h: 900.0 }
    }

    /// A fresh window: size it to the content again.
    pub fn new_window(&mut self) { self.sized_for = 0.0; }
}

fn link_icon(l: Link) -> &'static str { match l { Link::Usb => ic::USB, Link::Hotspot => ic::HOTSPOT, _ => ic::WIFI } }

/// Run a blocking action off the UI thread.
fn bg(name: &str, f: impl FnOnce() + Send + 'static) { let _ = std::thread::Builder::new().name(name.into()).spawn(f); }

fn restart_if_streaming() { if stream::is_running() { bg("restart", stream::restart); } }

/// Install / uninstall / firewall with one UAC prompt, then refresh the driver status.
fn admin(op: &'static str, busy: &str) {
    state::with(|s| s.busy = Some(busy.into()));
    bg("admin", move || {
        let r = sys::admin::run(op);
        state::with(|s| s.busy = None);
        match r { Ok(m) => state::banner(m, false), Err(e) => state::banner(e, true) }
        refresh_driver();
    });
}

/// `--install-driver` (the taskbar's "Second screen" popup): the same as the Install button.
pub fn install_driver() {
    if driver::BUNDLED && !driver::CAN_INSTALL {
        state::banner(driver::MISSING, true);
    } else if !driver::BUNDLED {
        state::banner("This version has no driver of its own. Download it from the driver's page, then try again.", true);
    } else if !driver::device_present() && state::lock().busy.is_none() {
        admin("install", "Installing the virtual display driver… (approve the Windows prompts)");
    }
}

/// Driver present? Its monitor visible? (SetupAPI + display enumeration, a few ms)
pub fn refresh_driver() {
    let d = if driver::device_present() { DriverState::Installed { monitor: crate::display::find_virtual().map(|m| m.name) } } else { DriverState::NotInstalled { leftovers: driver::leftovers() } };
    state::with(|s| s.driver = Some(d));
}

pub fn draw(ui: &mut Ui, v: &mut View) {
    let snap = {
        let s = state::lock();
        (s.tablet.clone(), s.streaming.clone(), s.stats.clone(), s.pairing.clone(), s.driver.clone(), s.busy.clone(), s.banner.clone(),
         s.settings.clone(), s.window_target.clone(), s.metered, s.port)
    };
    let (tablet, streaming, stats, pairing, drv, busy, banner, settings, target, metered, port) = snap;
    let card_fill = glass(CARD, v.backdrop, v.translucent);
    let out = egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin::same(PAD as i8)).show(ui, |ui| {
            // a centred column: compact window = the whole width, a wide window never stretches it
            let w = ui.available_width().min(560.0);
            let pad = ((ui.available_width() - w) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    content(ui, v, card_fill, &tablet, &streaming, &stats, &pairing, &drv, &busy, &banner, &settings, &target, metered, port);
                });
            });
        });
    });
    // size the window to its content (only when the content height changed, so a manual resize stays)
    let h = (out.content_size.y + 2.0).min(v.max_h);
    if (h - v.sized_for).abs() > 2.0 { v.sized_for = h; v.want_h = Some(h); }
}

#[allow(clippy::too_many_arguments)]
fn content(ui: &mut Ui, v: &mut View, card_fill: Color32, tablet: &Option<state::Tablet>, streaming: &Option<state::Streaming>, stats: &state::Stats,
           pairing: &Option<galaxy_display_proto::pair::PairInfo>, drv: &Option<DriverState>, busy: &Option<String>, banner: &Option<(String, bool)>,
           settings: &crate::settings::Settings, target: &Option<(isize, String)>, metered: bool, port: u16) {
    {
        let mut chip_row = false;
        ui.horizontal(|ui| {
            // draws nothing unless an update has been downloaded
            if v.upd.ready().is_some() { chip_row = true; }
            if v.upd.chip(ui) { v.quit = true; }
        });
        if chip_row { ui.add_space(8.0); }
        if let Some((m, err)) = banner {
            egui::Frame::new().fill(if *err { Color32::from_rgb(0x3A, 0x17, 0x15) } else { ACCENT_BG }).corner_radius(R_GROUP).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if *err { ui.label(RichText::new(ic::WARN).color(DANGER)); }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if ui.add(egui::Button::new(ic::CLOSE).frame(false)).on_hover_text("Dismiss").clicked() { state::with(|s| s.banner = None); }
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| { ui.add(egui::Label::new(RichText::new(m).color(TEXT)).wrap()); });
                    });
                });
            });
            ui.add_space(8.0);
        }
        if let Some(b) = busy {
            card(ui, card_fill, |ui| { ui.horizontal(|ui| { ui.spinner(); ui.add(egui::Label::new(b.as_str()).wrap()); }); });
            ui.add_space(8.0);
        }

        // ---------------------------------------------------------------- the one card: status + one big action
        let paired_any = !net::server::trusted().is_empty();
        if sys::tray::WANT_PAIR.swap(false, std::sync::atomic::Ordering::Relaxed) && pairing.is_none() { net::server::start_pairing(); }
        card(ui, card_fill, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(8.0);
                let connected = tablet.is_some();
                let (r, _) = ui.allocate_exact_size(egui::vec2(88.0, 88.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 44.0, if connected { ACCENT_BG } else { ITEM });
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::TABLET, egui::FontId::proportional(40.0), if connected { ACCENT_TEXT } else { MUTED });
                ui.add_space(8.0);
                if let Some(info) = pairing {
                    // pairing replaces everything else until it's done
                    ui.label(bold("Pair your tablet", 20.0));
                    ui.add(egui::Label::new(muted("Open Cosmos Display on the tablet and type this code")).wrap());
                    ui.add_space(8.0);
                    let spaced: String = info.code.chars().flat_map(|c| [c, ' ']).collect();
                    ui.label(bold(spaced.trim(), 38.0).color(ACCENT_TEXT));
                    ui.add_space(8.0);
                    ui.label(muted("or scan this with the tablet's camera"));
                    ui.add_space(4.0);
                    qr::draw(ui, &galaxy_display_proto::pair_url(info), 190.0);
                    ui.add_space(8.0);
                    if soft_button(ui, "Cancel").clicked() { net::server::stop_pairing(); }
                    ui.add_space(4.0);
                    return;
                }
                // one status display: the title + one line under it (no separate pill)
                let (title, sub) = match (tablet, streaming) {
                    (Some(t), Some(s)) => (format!("Showing on {}", t.name), format!("{} · {} · {:.0} ms delay",
                        match s.mode { Mode::Extend => "Second screen", Mode::Mirror => "Mirror", Mode::Window => "One window" }, t.link.label(), stats.lat_ms.round())),
                    (Some(t), None) => (format!("{} is ready", t.name), format!("{}  Connected over {}", link_icon(t.link), t.link.label())),
                    (None, _) if paired_any => ("No tablet connected".into(), "Open Cosmos Display on your tablet".into()),
                    (None, _) => ("Use your tablet as a second screen".into(), "Pair it once, then it connects by itself".into()),
                };
                ui.add(egui::Label::new(bold(title, 20.0)).wrap());
                ui.add(egui::Label::new(muted(sub)).wrap());
                if metered {
                    ui.add_space(4.0);
                    chip(ui, &format!("{}  Using phone data", ic::HOTSPOT), ACCENT_TEXT, ACCENT_BG);
                }
                ui.add_space(16.0);
                let big = |ui: &mut Ui, label: &str| ui.add(egui::Button::new(bold(label, 17.0).color(ON_ACCENT)).fill(ACCENT).corner_radius(255).min_size(egui::vec2(240.0, 52.0)));
                match (tablet, streaming) {
                    (Some(_), Some(_)) => if big(ui, "Disconnect").clicked() { bg("stop", stream::stop); },
                    (Some(_), None) => if big(ui, "Connect").clicked() { sys::tray::toggle_async(); },
                    (None, _) if !paired_any => if big(ui, "Pair a tablet").clicked() { net::server::start_pairing(); },
                    (None, _) => {}
                }
                if tablet.is_some() { ui.add_space(4.0); ui.label(muted("Shortcut: Ctrl+Alt+D")); }
                if settings.mode == ModePref::Extend && matches!(drv, Some(DriverState::NotInstalled { .. })) && (driver::CAN_INSTALL || !driver::BUNDLED) {
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(muted("For a real second screen, set up the display driver under More options.")).wrap());
                }
                ui.add_space(8.0);
                // secondary: a text button inside the card instead of a lone button under it
                let label = if v.more { format!("Fewer options  {}", ic::UP) } else { format!("More options  {}", ic::DOWN) };
                if text_button(ui, &label).clicked() { v.more = !v.more; }
            });
        });
        ui.add_space(8.0);
        if !v.more { return; }
        if let Some(s) = &streaming {
            card(ui, card_fill, |ui| {
                card_title(ui, "Details");
                ui.label(muted(format!("{} · {} × {} · {:.0} of {} fps · {:.1} of {:.0} Mbit/s · {} · {}", s.title, s.w, s.h, stats.fps, s.fps, stats.kbps / 1000.0, s.kbps as f32 / 1000.0,
                    match s.transport { Transport::Udp => "UDP", Transport::Tcp => "TCP" }, s.encoder)));
                ui.label(muted(format!("Encode {:.1} ms · tablet decode {:.1} ms · round trip {:.0} ms · dropped {}{}", stats.enc_ms, stats.tablet_dec_ms, stats.rtt_ms,
                    stats.tablet_dropped, if stats.repaired + stats.lost > 0 { format!(" · repaired {} lost {}", stats.repaired, stats.lost) } else { String::new() })));
                ui.add_space(4.0);
                if danger_button(ui, "Disconnect the tablet").clicked() { bg("disconnect", net::session::disconnect); }
            });
            ui.add_space(8.0);
        }

        // ---------------------------------------------------------------- what to show
        card(ui, card_fill, |ui| {
            card_title(ui, "Show on the tablet");
            let sel = match settings.mode { ModePref::Extend => 0, ModePref::Mirror => 1, ModePref::Window => 2 };
            if let Some(i) = segmented(ui, &["Second screen", "Mirror", "One window"], sel) {
                let m = [ModePref::Extend, ModePref::Mirror, ModePref::Window][i];
                state::with(|s| { s.settings.mode = m; s.settings.save(); });
                if m == ModePref::Window { v.windows = crate::display::window_list(); }
                if m != ModePref::Window || target.is_some() { restart_if_streaming(); }
            }
            match settings.mode {
                ModePref::Extend => {
                    if !matches!(drv, Some(DriverState::Installed { .. })) {
                        ui.add(egui::Label::new(muted(format!("{} Until then the tablet mirrors the main screen.", driver::MISSING))).wrap());
                    }
                    ui.add_space(8.0);
                    ui.label(muted("Tablet position"));
                    let sel = Arrange::ALL.iter().position(|a| *a == settings.arrange).unwrap_or(1);
                    let labels: Vec<&str> = Arrange::ALL.iter().map(|a| a.label()).collect();
                    if let Some(i) = segmented(ui, &labels, sel) {
                        state::with(|s| { s.settings.arrange = Arrange::ALL[i]; s.settings.save(); });
                        restart_if_streaming();
                    }
                }
                ModePref::Mirror => { ui.label(muted("The tablet shows a copy of the main screen; touch and pen work on it.")); }
                ModePref::Window => {
                    ui.horizontal(|ui| {
                        ui.label(muted(target.as_ref().map(|(_, t)| format!("Sending: {t}")).unwrap_or_else(|| "Pick a window:".into())));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(ui, ic::REFRESH, "Refresh the list").clicked() { v.windows = crate::display::window_list(); }
                        });
                    });
                    if v.windows.is_empty() { v.windows = crate::display::window_list(); }
                    egui::ScrollArea::vertical().id_salt("wins").max_height(160.0).show(ui, |ui| {
                        for (h, title) in v.windows.clone() {
                            let on = target.as_ref().is_some_and(|(t, _)| *t == h);
                            if ui.selectable_label(on, &title).clicked() {
                                state::with(|s| s.window_target = Some((h, title.clone())));
                                restart_if_streaming();
                            }
                        }
                    });
                    ui.add(egui::Label::new(muted("Touch and pen go to that window, so it is brought to the front when you use the tablet.")).wrap());
                }
            }
        });
        ui.add_space(8.0);

        // ---------------------------------------------------------------- quality
        card(ui, card_fill, |ui| {
            card_title(ui, "Quality");
            let labels: Vec<&str> = Preset::ALL.iter().map(|p| p.label()).collect();
            let has_battery = sys::power::status().percent.is_some();
            for (title, battery) in [("Plugged in", false), ("On battery", true)] {
                if battery && !has_battery { continue; } // desktop PC
                let cur = if battery { settings.preset_battery } else { settings.preset_ac };
                ui.add_space(4.0);
                ui.label(muted(if has_battery { format!("{title} · {}", cur.about()) } else { cur.about().to_string() }));
                if let Some(i) = segmented(ui, &labels, Preset::ALL.iter().position(|p| *p == cur).unwrap_or(1)) {
                    state::with(|s| { if battery { s.settings.preset_battery = Preset::ALL[i]; } else { s.settings.preset_ac = Preset::ALL[i]; } s.settings.save(); });
                    restart_if_streaming();
                }
            }
            ui.add_space(4.0);
            ui.label(muted("Connection"));
            let sel = match settings.transport { TransportPref::Auto => 0, TransportPref::Tcp => 1, TransportPref::Udp => 2 };
            if let Some(i) = segmented(ui, &["Auto", "TCP", "UDP"], sel) {
                state::with(|s| { s.settings.transport = [TransportPref::Auto, TransportPref::Tcp, TransportPref::Udp][i]; s.settings.save(); });
                restart_if_streaming();
            }
            ui.add(egui::Label::new(muted("Auto: TCP over USB, UDP with loss repair over Wi-Fi. Measure both with --latency-test.")).wrap());
        });
        ui.add_space(8.0);

        // ---------------------------------------------------------------- pairing
        card(ui, card_fill, |ui| {
            card_title(ui, "Paired tablets");
            let peers = net::server::trusted();
            if peers.is_empty() { ui.label(muted("None yet.")); ui.add_space(4.0); }
            for p in peers {
                ui.horizontal(|ui| {
                    ui.set_min_height(48.0);
                    ui.label(RichText::new(ic::TABLET).color(ACCENT_TEXT));
                    ui.label(&p.name);
                    ui.label(muted(galaxy_display_proto::pair::short_fp(&p.fp)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new(ic::DELETE).size(16.0).color(DANGER)).fill(ITEM).corner_radius(255).min_size(egui::vec2(44.0, 44.0)))
                            .on_hover_text("Unpair").clicked() { let id = p.id.clone(); bg("unpair", move || net::server::unpair(&id)); }
                    });
                });
            }
            if soft_button(ui, &format!("{} Pair a tablet", ic::ADD)).clicked() { net::server::start_pairing(); }
        });
        ui.add_space(8.0);

        // ---------------------------------------------------------------- driver
        card(ui, card_fill, |ui| {
            card_title(ui, "Virtual display driver");
            match &drv {
                Some(DriverState::Installed { monitor: Some(m) }) => { ui.label(muted(format!("Installed · virtual monitor {m} (off while nothing streams)"))); }
                Some(DriverState::Installed { monitor: None }) => { ui.label(muted("Installed, but Windows doesn't show its monitor yet. Restart the PC once.")); }
                Some(DriverState::NotInstalled { .. }) if driver::BUNDLED && !driver::CAN_INSTALL => { ui.add(egui::Label::new(muted(format!("{} Mirror and one-window mode work without it.", driver::MISSING))).wrap()); }
                Some(DriverState::NotInstalled { .. }) => { ui.add(egui::Label::new(muted("Not installed. Needed for \"Second screen\"; mirror and one-window mode work without it.")).wrap()); }
                _ => { ui.label(muted("Checking…")); }
            }
            let installed = matches!(drv, Some(DriverState::Installed { .. }));
            if !driver::BUNDLED {
                // x64: the driver is installed (and removed) by hand, never by us
                if !installed {
                    ui.add(egui::Label::new(muted("This PC version doesn't include it. Install the x64 \"Virtual Display Driver\" yourself, then tap Check again.")).wrap());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if soft_button(ui, "Download page").clicked() { ui.ctx().open_url(egui::OpenUrl::new_tab(driver::DOWNLOAD_URL)); }
                        if soft_button(ui, "Check again").clicked() { bg("driver", refresh_driver); }
                    });
                }
            } else if !installed && !driver::CAN_INSTALL {
                if matches!(drv, Some(DriverState::NotInstalled { leftovers: true })) && busy.is_none() {
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(muted("An earlier try left unused devices in Windows' Device Manager.")).wrap());
                    if soft_button(ui, &format!("{} Remove them", ic::SHIELD)).clicked() { admin("cleanup", "Removing the unused devices… (approve the Windows prompt)"); }
                }
            } else if v.install_open {
                ui.add_space(4.0);
                ui.label(RichText::new(if installed { "Removing takes away:" } else { "What will be installed (one Windows admin prompt):" }).size(14.0));
                for line in driver::install_summary() { ui.add(egui::Label::new(muted(format!("•  {line}"))).wrap()); }
                ui.horizontal(|ui| {
                    if !installed && accent_button(ui, &format!("{} Install", ic::SHIELD)).clicked() { v.install_open = false; admin("install", "Installing the virtual display driver… (approve the Windows prompts)"); }
                    if installed && danger_button(ui, &format!("{} Uninstall", ic::SHIELD)).clicked() { v.install_open = false; bg("stop", stream::stop); admin("uninstall", "Removing the virtual display driver…"); }
                    if soft_button(ui, "Cancel").clicked() { v.install_open = false; }
                });
                ui.collapsing("Licence (MIT)", |ui| { ui.label(muted(driver::LICENSE)); });
            } else if busy.is_none() && soft_button(ui, if installed { "Uninstall…" } else { "Set up…" }).clicked() {
                v.install_open = true;
            }
        });
        ui.add_space(8.0);

        // ---------------------------------------------------------------- USB + firewall
        card(ui, card_fill, |ui| {
            card_title(ui, &format!("{}  Lowest latency: USB", ic::USB));
            ui.add(egui::Label::new(muted("Plug the tablet into the PC, then either\n• tablet: Settings → Connections → Mobile Hotspot and Tethering → USB tethering, or\n• with ADB: adb reverse tcp:47830 tcp:47830\nThe tablet then prefers the cable by itself.")).wrap());
            ui.add_space(4.0);
            ui.label(muted(format!("Listening on port {port} (TLS, paired tablets only).")));
            ui.add_space(4.0);
            if soft_button(ui, "Allow on the local network (firewall)").clicked() { admin("firewall", "Adding the firewall rule…"); }
        });
        ui.add_space(8.0);

        // ---------------------------------------------------------------- settings
        card(ui, card_fill, |ui| {
            card_title(ui, "Settings");
            let mut s = settings.clone();
            let mut changed = false;
            changed |= switch_row(ui, "Start when the tablet connects", "Stream as soon as a paired tablet opens the app", &mut s.auto_start);
            divider(ui);
            changed |= switch_row(ui, "Touch, S Pen and keyboard", "Input from the tablet controls this PC", &mut s.input);
            divider(ui);
            if switch_row(ui, "Ctrl+Alt+D shortcut", if v.hotkey_failed { "Another app already uses Ctrl+Alt+D" } else { "Start / stop streaming from anywhere" }, &mut s.hotkey) {
                v.hotkey_failed = !sys::tray::set_hotkey(s.hotkey);
                changed = true;
            }
            divider(ui);
            if switch_row(ui, "Performance log", "perf.jsonl in %LOCALAPPDATA%\\GalaxyStudio\\Display", &mut s.perf) {
                if s.perf { sys::perf::start(state::t0()); } else { sys::perf::ON.store(false, std::sync::atomic::Ordering::Relaxed); }
                changed = true;
            }
            if changed { state::with(|st| { st.settings = s.clone(); st.settings.save(); }); }
        });
        // ---------------------------------------------------------------- updates
        if v.upd.settings_card(ui) { v.quit = true; }
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.add(egui::Label::new(muted(format!("Cosmos Display {} · virtual display: Virtual Display Driver {} (MIT, VirtualDrivers)", env!("CARGO_PKG_VERSION"), driver::VERSION))).wrap());
        });
    }
}
