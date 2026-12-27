//! Control Center (One UI 9 Quick Panel style): a toggle grid, big brightness and volume
//! sliders, the phone and battery details, on true-black cards.
//! Edit mode (✎) reorders and hides toggles.

use egui::{Align2, Color32, FontId, Id, Rect, RichText, Sense, pos2, vec2};

use super::{ic, pal};
use crate::control::{Battery, BtDevice, WifiNet};
use crate::gfx::painter::BlurMark;
use crate::perfmode::Mode;
use crate::speedtest::Phase;

/// Default order. Wi-Fi and Bluetooth are the two big pills on top; the rest is the round grid.
pub const ALL: [&str; 19] = ["wifi", "bluetooth", "airplane", "dnd", "perf", "kblight", "saver", "dark", "night", "quickshare", "link", "record", "select", "hotspot", "display", "location", "keyboard", "rotation", "share"];

/// The saved order with toggles that came later (or were never moved) at their default place.
pub fn order(saved: &[String]) -> Vec<String> {
    let mut o = saved.to_vec();
    for (n, id) in ALL.iter().enumerate() { if !o.iter().any(|x| x == id) { o.insert(n.min(o.len()), id.to_string()); } }
    o
}

fn meta(id: &str) -> (&'static str, &'static str) {
    match id {
        "wifi" => ("\u{E701}", "Wi-Fi"),
        "bluetooth" => ("\u{E702}", "Bluetooth"),
        "airplane" => ("\u{E709}", "Airplane mode"),
        "quickshare" => ("\u{E72D}", "Quick Share"),
        "perf" => (Mode::Balanced.icon(), "Performance"),
        "kblight" => ("\u{ED39}", "Keyboard light"),
        "saver" => ("\u{EBA6}", "Energy saver"),
        "dark" => ("\u{E708}", "Dark mode"),
        "night" => ("\u{E706}", "Night light"),
        "dnd" => ("\u{E8F8}", "Do not disturb"),
        "hotspot" => ("\u{E704}", "Mobile hotspot"),
        "record" => ("\u{E7C8}", "Screen recorder"),
        "select" => ("\u{E8B3}", "Cosmos Select"),
        // Cosmos Share run separately (not built in): the same tile, it opens the app
        "share" => ("\u{E72D}", "Quick Share"),
        "display" => ("\u{E7F4}", "Second screen"),
        "keyboard" => ("\u{E765}", "Keyboard"),
        "location" => ("\u{E81D}", "Location"),
        "link" => ("\u{E8EA}", "Cosmos Link"),
        _ => ("\u{E7AD}", "Rotation lock"),
    }
}

#[derive(Default, PartialEq, Clone, Copy)]
pub enum List { #[default] None, Wifi, Bluetooth, Share, Display, Sound, Perf, KbLight }

/// The Sound popup: devices (id, name, default) and the app mixer.
#[derive(Clone, Default)]
pub struct SoundView {
    pub outputs: Vec<(String, String, bool)>,
    pub inputs: Vec<(String, String, bool)>,
    /// (process id, name, icon, volume, muted, system sounds)
    pub apps: Vec<(u32, String, Option<egui::TextureId>, f32, bool, bool)>,
}

/// The "Second screen" popup: Cosmos Display (its status.json; before 0.2.7 its settings.json and
/// live activity) and Windows' choices for real monitors.
#[derive(Clone, Default)]
pub struct DisplayView {
    /// Tablet name and its line ("connected · ready", "Showing · 18 ms delay").
    pub tablet: Option<(String, String)>,
    pub streaming: bool,
    /// "Extend" / "Mirror" / "Window", "Left" / "Right" / "Above", "Battery" / "Balanced" / "Smooth".
    pub mode: String,
    pub arrange: String,
    pub preset: String,
    pub input: bool,
    /// The preset shown is the one for the current power source.
    pub on_ac: bool,
    /// Cosmos Display is installed (without it only the monitors are here).
    pub installed: bool,
    pub status: Option<crate::display::Status>,
    pub monitors: crate::display::Monitors,
}

/// A detail popup (Wi-Fi, Bluetooth, Quick Share) growing out of its pill or tile.
#[derive(Clone, Copy)]
pub struct Detail { pub list: List, pub from: Rect, pub t0: f64, pub closing: bool }

#[derive(Default)]
pub struct State {
    pub edit: bool,
    pub list: List,
    pub detail: Option<Detail>,
    /// Sound popup: system sounds in the mixer, the microphones list open.
    pub show_system: bool,
    pub inputs_open: bool,
    /// Height the whole Sound popup would like, with the panel's card around it (measured each frame).
    pub sound_h: f32,
    /// All toggle rows shown (remembered in settings.json as `cc_expanded`).
    pub expanded: bool,
    /// Where the Quick Share tile was drawn (panel points): files dropped there are shared.
    pub share_tile: Option<Rect>,
    /// Cosmos Share's pages (while hosted), and a request from elsewhere to open them.
    pub share: Option<crate::sharehost::Page>,
    pub want_share: bool,
}

impl State {
    pub fn open_detail(&mut self, list: List, from: Rect, t0: f64) {
        self.list = list;
        self.detail = Some(Detail { list, from, t0, closing: false });
    }

    /// Cosmos Share's pages are open (or opening).
    pub fn share_open(&self) -> bool { self.share.is_some() && self.detail.is_some_and(|d| d.list == List::Share && !d.closing) }

    fn open_share(&mut self, page: crate::sharehost::OpenPage, from: Rect, now: f64) {
        let Some(s) = &mut self.share else { return };
        s.open_page(page);
        self.list = List::Share;
        self.detail = Some(Detail { list: List::Share, from, t0: now, closing: false });
    }
}

pub struct View<'a> {
    /// The two big pills: (on, line under the name: network / connected device / "Off").
    pub wifi: Option<(bool, String)>,
    pub bluetooth: Option<(bool, String)>,
    /// Windows account picture (or the initial on an accent circle).
    pub account: Option<egui::TextureId>,
    pub account_initial: char,
    /// Toggles in order, with on/off state (None = no state, just opens something).
    pub tiles: Vec<(&'a str, Option<bool>)>,
    pub hidden: Vec<&'a str>,
    pub brightness: Option<u8>,
    pub volume: Option<(f32, bool)>,
    pub networks: &'a [WifiNet],
    pub bt_devices: &'a [BtDevice],
    pub phone: Option<(String, Option<u8>)>,
    pub battery: Battery,
    /// Cosmos Share runs in here: the phone card opens it.
    pub share: bool,
    /// Cosmos Update: number of apps with an update ready.
    pub updates: usize,
    /// The Sound popup's devices and mixer (read while it's open).
    pub sound: Option<SoundView>,
    /// Galaxy Buds3 Pro, for the Sound popup (nothing while none are connected).
    pub buds: crate::buds::State,
    /// Cosmos Display installed or a second monitor connected: the state for the "Second screen" popup.
    pub display: Option<DisplayView>,
    /// Windows' power mode (None where Windows has none).
    pub perf: Option<crate::perfmode::Now>,
    pub now_perf: bool,
    /// The keyboard's backlight (None where it can't be read).
    pub kblight: Option<crate::kblight::Now>,
    /// The internet speed test in the Wi-Fi popup.
    pub speed: crate::speedtest::View,
}

pub enum Act {
    Account,
    /// Toggle grid expanded / collapsed (saved).
    Expanded(bool),
    Tile(String),
    OpenList(List),
    Move(String, i32),
    ToggleHidden(String),
    /// Switch Windows' power mode.
    Perf(Mode),
    /// Keyboard backlight: go to this level (0 to 3).
    KbLight(u8),
    /// "Performance" in the Now Bar on / off.
    NowPerf(bool),
    Brightness(u8),
    Volume(f32),
    Mute,
    Connect(WifiNet),
    /// Tap on a paired audio device: connect (true) or disconnect it.
    BtConnect(windows::core::GUID, bool),
    BluetoothSettings,
    /// Start the speed test (true = data use on a metered network accepted) / stop it.
    SpeedTest(bool),
    SpeedStop,
    FindPhone,
    SendClipboard,
    InstallUpdates,
    /// Open the full window behind a detail popup (Wi-Fi/Bluetooth settings, Cosmos Share).
    Details(List),
    /// Sound popup: make a device the default output / input; one app's volume or mute.
    DefaultOut(String),
    DefaultIn(String),
    AppVolume(u32, f32),
    AppMute(u32, bool),
    /// A setting of the Galaxy Buds (see buds_proto.rs) / all of them in Cosmos Settings.
    Buds(&'static str, u8),
    BudsMore,
    /// Second screen: show it on this tablet ("any" = whichever answers) / stop / pair a new one /
    /// put the missing driver in / one of Win+P's choices.
    DisplayConnect(String),
    DisplayDisconnect,
    DisplayPair,
    DisplayDriver,
    Monitors(crate::display::Topology),
    /// Cosmos Display setting (key, value) → `GalaxyDisplay.exe --set key=value`.
    DisplaySet(&'static str, &'static str),
    /// Location access for desktop apps (Windows lists Wi-Fi networks only with it).
    LocationSettings,
    Settings,
    Power,
}

/// One UI slider: a tall pill with the filled part in the accent colour and the icon inside.
/// The fill follows a value changed elsewhere (volume/brightness keys) with a short glide; while
/// dragging it follows the finger at once.
fn slider(ui: &mut egui::Ui, id: &str, glyph: &str, value: f32) -> Option<f32> {
    let p = pal();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click_and_drag());
    let aid = Id::unique(("slider", id));
    let shown = if resp.dragged() || !crate::surface::motion::full() { ui.ctx().animate_value_with_time(aid, value, 0.0) } else { ui.ctx().animate_value_with_time(aid, value, 0.18) };
    // One UI 9 thick pill slider: white 14 % track, white 92 % fill, the icon dark inside the fill
    let white = super::accent_white();
    ui.painter().rect_filled(r, 22.0, if white { Color32::from_white_alpha(36) } else { p.item });
    let w = (r.width() * shown.clamp(0.0, 1.0)).max(44.0);
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(w, r.height())), 22.0, if white { Color32::from_white_alpha(235) } else { p.accent });
    ui.painter().text(pos2(r.left() + 22.0, r.center().y), Align2::CENTER_CENTER, glyph, FontId::proportional(16.0), if white { Color32::from_black_alpha(204) } else { Color32::WHITE });
    ui.painter().text(pos2(r.right() - 16.0, r.center().y), Align2::RIGHT_CENTER, format!("{:.0}", value * 100.0), FontId::proportional(13.0), p.muted);
    // (a quick last move and the release can come in one frame: then only drag_stopped() is true)
    if resp.dragged() || resp.clicked() || resp.drag_stopped() {
        let x = resp.interact_pointer_pos()?.x;
        return Some(((x - r.left()) / r.width()).clamp(0.0, 1.0));
    }
    None
}

pub fn content(ui: &mut egui::Ui, st: &mut State, v: &View, out: &mut Vec<Act>) {
    let p = pal();
    let glass = super::glass_on();
    // light glass on the frosted card (One UI 9), solid greys otherwise
    let soft = if glass { Color32::from_rgba_premultiplied(26, 26, 26, 26) } else { p.item };
    let soft_hover = if glass { Color32::from_rgba_premultiplied(40, 40, 40, 40) } else { p.hover };

    st.share_tile = None;
    // header: edit · power · settings · account, right-aligned (no title, like One UI)
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (ar, aresp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
            match v.account {
                Some(t) => { ui.painter().add(egui::epaint::RectShape::filled(ar.shrink(2.0), 255, Color32::WHITE).with_texture(t, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))); }
                None => {
                    ui.painter().circle_filled(ar.center(), 16.0, p.accent);
                    ui.painter().text(ar.center(), Align2::CENTER_CENTER, v.account_initial.to_string(), FontId::proportional(15.0), p.on_accent);
                }
            }
            if aresp.on_hover_text("Your account").clicked() { out.push(Act::Account); }
            let b = |ui: &mut egui::Ui, g: &str| ui.add(egui::Button::new(RichText::new(g).size(16.0)).frame(false).min_size(vec2(40.0, 40.0)));
            if b(ui, ic::SETTINGS).on_hover_text("Cosmos Settings").clicked() { out.push(Act::Settings); }
            if b(ui, ic::POWER).on_hover_text("Power").clicked() { out.push(Act::Power); }
            if b(ui, "\u{E70F}").on_hover_text(if st.edit { "Done" } else { "Edit toggles" }).clicked() { st.edit = !st.edit; }
        });
    });
    ui.add_space(4.0);

    // Wi-Fi and Bluetooth: two big pills. The round chip switches; the text opens the list.
    let big = [("wifi", "\u{E701}", "Wi-Fi", &v.wifi, List::Wifi), ("bluetooth", "\u{E702}", "Bluetooth", &v.bluetooth, List::Bluetooth)];
    let shown: Vec<_> = big.iter().filter(|b| b.3.is_some()).collect();
    if !shown.is_empty() {
        let w = (ui.available_width() - 8.0 * (shown.len() - 1) as f32) / shown.len() as f32;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (id, glyph, label, state, list) in shown {
                let (on, sub) = (**state).clone().unwrap_or_default();
                let (r, resp) = ui.allocate_exact_size(vec2(w, 64.0), Sense::click());
                ui.painter().rect_filled(r, 32.0, if resp.hovered() { soft_hover } else { soft });
                let chip = Rect::from_center_size(pos2(r.left() + 32.0, r.center().y), vec2(44.0, 44.0));
                let cr = ui.interact(chip, Id::unique(("cc-big", *id)), Sense::click());
                ui.painter().circle_filled(chip.center(), 22.0, if on { p.accent } else if cr.hovered() { soft_hover } else { soft });
                ui.painter().text(chip.center(), Align2::CENTER_CENTER, *glyph, FontId::proportional(18.0), if on && super::accent_white() { p.on_accent } else { Color32::WHITE });
                let tx = chip.right() + 10.0;
                let tw = r.right() - tx - 14.0;
                let line = |text: &str, size: f32, col: Color32, bold: bool| ui.ctx().fonts_mut(|f| {
                    let font = if bold { FontId::new(size, egui::FontFamily::Name("bold".into())) } else { FontId::proportional(size) };
                    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, col);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(tw);
                    f.layout_job(job)
                });
                ui.painter().galley(pos2(tx, r.center().y - 17.0), line(label, 14.5, p.text, true), p.text);
                ui.painter().galley(pos2(tx, r.center().y + 2.0), line(&sub, 12.5, p.muted, false), p.muted);
                if cr.clicked() { out.push(Act::Tile(id.to_string())); }
                else if resp.clicked() || resp.secondary_clicked() || resp.long_touched() || cr.secondary_clicked() || cr.long_touched() {
                    // the pill grows into its detail popup
                    st.list = *list;
                    st.detail = Some(Detail { list: *list, from: r, t0: ui.input(|i| i.time), closing: false });
                    out.push(Act::OpenList(*list));
                }
            }
        });
        ui.add_space(12.0);
    }

    // the toggle grid: 5 round buttons per row, label under each; 2 rows until expanded
    const COLS: usize = 5;
    const ROW_H: f32 = 96.0;
    let tiles: Vec<(&str, Option<bool>, bool)> = if st.edit {
        v.tiles.iter().map(|(id, on)| (*id, *on, false)).chain(v.hidden.iter().map(|id| (*id, None, true))).collect()
    } else { v.tiles.iter().filter(|(id, _)| *id != "wifi" && *id != "bluetooth").map(|(id, on)| (*id, *on, false)).collect() };
    let rows = tiles.len().div_ceil(COLS);
    let expandable = !st.edit && rows > 2;
    let target_h = if st.edit || st.expanded || !expandable { rows as f32 * ROW_H } else { 2.0 * ROW_H };
    let h = ui.ctx().animate_value_with_time(Id::unique("cc-grid-h"), target_h, 0.2);
    let cw = (ui.available_width() / COLS as f32).floor();
    let (grid, grid_resp) = ui.allocate_exact_size(vec2(cw * COLS as f32, h), Sense::hover());
    let gp = ui.painter().with_clip_rect(grid.intersect(ui.clip_rect()));
    for (n, (id, on, hidden)) in tiles.iter().enumerate() {
        let (row, col) = (n / COLS, n % COLS);
        let cell = Rect::from_min_size(pos2(grid.left() + col as f32 * cw, grid.top() + row as f32 * ROW_H), vec2(cw, ROW_H));
        if cell.top() >= grid.bottom() - 1.0 { break; }
        let c = pos2(cell.center().x, cell.top() + 30.0);
        let tr = Rect::from_center_size(c, vec2(56.0, 56.0));
        let r = ui.interact(tr.intersect(grid), Id::unique(("cc", *id)), Sense::click());
        // rows revealed by expanding fade in as the grid grows (a natural 1-row-at-a-time stagger)
        let mut gp = gp.clone();
        gp.multiply_opacity(((grid.bottom() - cell.top()) / (ROW_H * 0.8)).clamp(0.0, 1.0));
        // on/off: the accent fills the circle in 120 ms with a small scale pulse
        let lit = on.unwrap_or(false) && !st.edit;
        let t = ui.ctx().animate_bool_with_time(Id::unique(("cc-lit", *id)), lit, 0.12);
        let base = if r.hovered() { soft_hover } else { soft };
        let fill = base.lerp_to_gamma(p.accent, t);
        let rad = 28.0 * (1.0 + 0.06 * (t * std::f32::consts::PI).sin());
        gp.circle_filled(c, rad, if *hidden { Color32::TRANSPARENT } else { fill });
        if *hidden { gp.circle_stroke(c, 27.5, egui::Stroke::new(1.0, p.line)); }
        let (mut g, mut label) = meta(id);
        if *id == "perf" && !st.edit && let Some(n) = v.perf {
            g = n.mode.map_or(g, Mode::icon);
            label = if n.saver { "Held by energy saver" } else { n.mode.map_or(label, |m| n.name(m)) };
        }
        if *id == "kblight" && !st.edit && let Some(k) = v.kblight { label = ["Keyboard light off", "Keyboard light 30 %", "Keyboard light 60 %", "Keyboard light 100 %"][k.level.min(3) as usize]; }
        if *id == "display" && let Some(l) = v.display.as_ref().and_then(|d| d.tile_label()) { label = l; }
        // on: a white circle with a dark icon (One UI 9); off: light glass with a white icon
        gp.text(c, Align2::CENTER_CENTER, g, FontId::proportional(19.0), if *hidden { p.muted } else { Color32::WHITE.lerp_to_gamma(p.on_accent, if super::accent_white() { t } else { 0.0 }) });
        let galley = ui.ctx().fonts_mut(|f| {
            let mut job = egui::text::LayoutJob::simple(label.to_string(), FontId::proportional(11.5), p.text, cell.width() - 4.0);
            job.halign = egui::Align::Center;
            job.wrap.max_rows = 2;
            f.layout_job(job)
        });
        gp.galley(pos2(cell.center().x, cell.top() + 62.0), galley, p.text);
        if st.edit {
            // ◀ hide/show ▶ over the circle's lower edge
            for (dx, g, act) in [(-24.0, "\u{E76B}", 0), (0.0, if *hidden { "\u{E710}" } else { "\u{E738}" }, 1), (24.0, "\u{E76C}", 2)] {
                let br = Rect::from_center_size(pos2(c.x + dx, c.y + 34.0), vec2(22.0, 18.0));
                let rr = ui.interact(br, Id::unique(("cc-edit", *id, act)), Sense::click());
                gp.text(br.center(), Align2::CENTER_CENTER, g, FontId::proportional(11.0), if rr.hovered() { p.accent_text } else { p.muted });
                if rr.clicked() {
                    out.push(match act { 0 => Act::Move(id.to_string(), -1), 2 => Act::Move(id.to_string(), 1), _ => Act::ToggleHidden(id.to_string()) });
                }
            }
        } else if r.clicked() && *id == "link" && v.share {
            st.open_share(crate::sharehost::OpenPage::Phone, tr, ui.input(|i| i.time));
        } else if r.clicked() && *id == "display" && v.display.as_ref().is_some_and(|d| d.tap_opens()) {
            // nothing shows on a tablet yet: the page says what is missing and what to do
            open_display(st, tr, ui.input(|i| i.time), v, out);
        } else if r.clicked() && *id == "perf" && v.perf.is_some_and(|n| n.saver) {
            // a switch would change nothing now: the page says why
            st.open_detail(List::Perf, tr, ui.input(|i| i.time));
        } else if r.clicked() {
            out.push(Act::Tile(id.to_string()));
        }
        if !st.edit && matches!(*id, "perf" | "kblight") {
            // the round chip goes to the next mode; the label (or a long-press) opens the choice
            let list = if *id == "perf" { List::Perf } else { List::KbLight };
            let label_r = Rect::from_min_max(pos2(cell.left(), cell.top() + 60.0), pos2(cell.right(), cell.bottom()));
            let lr = ui.interact(label_r.intersect(grid), Id::unique(("cc-choice-label", *id)), Sense::click());
            if lr.clicked() || r.secondary_clicked() || r.long_touched() { st.open_detail(list, tr, ui.input(|i| i.time)); }
        }
        if !st.edit && *id == "display" {
            // the round chip toggles the tablet screen; the label (or a long-press) opens the popup
            let label_r = Rect::from_min_max(pos2(cell.left(), cell.top() + 60.0), pos2(cell.right(), cell.bottom()));
            let lr = ui.interact(label_r.intersect(grid), Id::unique("cc-display-label"), Sense::click());
            if lr.clicked() || r.secondary_clicked() || r.long_touched() {
                st.open_detail(List::Display, tr, ui.input(|i| i.time));
                out.push(Act::OpenList(List::Display));
            }
        }
        if matches!(*id, "quickshare" | "share") && tr.intersects(grid) { st.share_tile = Some(tr.intersect(grid)); }
        if !st.edit && *id == "quickshare" && (r.secondary_clicked() || r.long_touched()) {
            st.open_share(crate::sharehost::OpenPage::Home, tr, ui.input(|i| i.time));
        }
    }
    // the grab handle: tap (or scroll / swipe on the grid) to show all toggles and back
    if expandable {
        let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
        let col = if hresp.hovered() { p.text } else { p.muted };
        ui.painter().rect_filled(Rect::from_center_size(hr.center(), vec2(36.0, 4.0)), 2.0, col);
        let wheel = if grid_resp.hovered() || hresp.hovered() { ui.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
        let swipe = hresp.drag_delta().y;
        let want = if hresp.clicked() { Some(!st.expanded) } else if wheel < -1.0 || swipe > 4.0 { Some(true) } else if wheel > 1.0 || swipe < -4.0 { Some(false) } else { None };
        if let Some(e) = want.filter(|e| *e != st.expanded) { st.expanded = e; out.push(Act::Expanded(e)); }
        hresp.on_hover_text(if st.expanded { "Show fewer" } else { "Show all toggles" });
    }
    if st.edit { ui.label(RichText::new("The first 10 show when the panel is collapsed").size(12.0).color(p.muted)); }
    ui.add_space(4.0);

    // sliders
    if let Some(b) = v.brightness {
        if let Some(x) = slider(ui, "brightness", "\u{E706}", b as f32 / 100.0) { out.push(Act::Brightness((x * 100.0).round() as u8)); }
        ui.add_space(6.0);
    }
    if let Some((lvl, muted)) = v.volume {
        let g = if muted { ic::MUTE } else { ic::VOLUME[((lvl * 3.0).ceil() as usize).min(3)] };
        if let Some(x) = slider(ui, "volume", g, if muted { 0.0 } else { lvl }) { out.push(Act::Volume(x)); }
        ui.horizontal(|ui| {
            let pill = |t: &str| egui::Button::new(RichText::new(t).size(13.0)).fill(soft).corner_radius(255).min_size(vec2(0.0, 36.0));
            if ui.add(pill(if muted { "Unmute" } else { "Mute" })).clicked() { out.push(Act::Mute); }
            let so = ui.add(pill("Sound output  \u{E76C}"));
            if so.clicked() {
                // grows into the Sound popup (devices, microphones, app volumes)
                st.list = List::Sound;
                st.detail = Some(Detail { list: List::Sound, from: so.rect, t0: ui.input(|i| i.time), closing: false });
                out.push(Act::OpenList(List::Sound));
            }
        });
    }
    ui.add_space(8.0);

    // what may scroll when the screen is too small for everything comes last
    if v.updates > 0 {
        let b = egui::Button::new(RichText::new(format!("\u{E895}  Updates ready ({})", v.updates)).color(p.on_accent)).fill(p.accent).corner_radius(255).min_size(vec2(0.0, 44.0));
        if ui.add(b).clicked() { out.push(Act::InstallUpdates); }
        ui.add_space(8.0);
    }
    // the phone: a tap anywhere beside the buttons opens all of Cosmos Share
    if v.phone.is_some() || v.share {
        let fill = ui.ctx().data(|d| d.get_temp::<bool>(Id::unique("cc-phone-hover"))).unwrap_or(false) && v.share;
        let r = ui.scope_builder(egui::UiBuilder::new().sense(if v.share { Sense::click() } else { Sense::hover() }), |ui| {
            egui::Frame::new().fill(if fill { p.hover } else { p.item }).corner_radius(26).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if v.share { ui.label(RichText::new("\u{E76C}").size(12.0).color(p.muted)); }
                        if v.phone.is_some() {
                            if ui.button("Send clipboard").clicked() { out.push(Act::SendClipboard); }
                            if ui.button("Find").on_hover_text("Find my phone").clicked() { out.push(Act::FindPhone); }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let (name, sub) = match &v.phone { Some((name, batt)) => (name.as_str(), batt.map(|b| format!("{b}%"))), None => ("Cosmos Share", Some("Phone not connected".to_string())) };
                            ui.add(egui::Label::new(RichText::new("\u{E8EA}").size(18.0)).selectable(false));
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.add(egui::Label::new(RichText::new(name).strong()).selectable(false).truncate());
                                if let Some(s) = sub { ui.add(egui::Label::new(RichText::new(s).size(12.5).color(p.muted)).selectable(false).truncate()); }
                            });
                        });
                    });
                });
            });
        }).response;
        ui.ctx().data_mut(|d| d.insert_temp(Id::unique("cc-phone-hover"), r.hovered()));
        if v.share && r.clicked() { st.open_share(crate::sharehost::OpenPage::Home, r.rect, ui.input(|i| i.time)); }
        ui.add_space(8.0);
    }
    if let Some(pc) = v.battery.percent {
        let mut line = format!("{} {pc}%", ic::battery(pc, v.battery.charging));
        if let Some(m) = v.battery.minutes_left { line += &format!("  ·  {} h {:02} min left", m / 60, m % 60); }
        if let Some(wt) = v.battery.watts { line += &format!("  ·  {wt:.1} W"); }
        ui.vertical_centered(|ui| { ui.label(RichText::new(line).size(13.0).color(p.muted)); });
    }
}

// ------------------------------------------------------------------ detail popups

/// A device-type glyph for a Bluetooth device, from its name.
fn bt_glyph(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| n.contains(x));
    if has(&["buds", "headphone", "headset", "airpods", "wh-", "wf-", "earbud"]) { "\u{E7F6}" }
    else if has(&["watch"]) { "\u{E916}" }
    else if has(&["speaker", "soundbar", "sound bar", "boombox", "flip 6", "charge"]) { "\u{E7F5}" }
    else if has(&["galaxy z", "galaxy s", "fold", "flip", "phone", "iphone", "pixel"]) { "\u{E8EA}" }
    else if has(&["tab ", "tablet", "ipad"]) { "\u{E70A}" }
    else if has(&["mouse"]) { "\u{E962}" }
    else if has(&["keyboard"]) { "\u{E765}" }
    else if has(&["ring"]) { "\u{E7E7}" }
    else { "\u{E702}" }
}

/// Close the open detail popup (it shrinks back into its pill).
pub fn close_detail(ui: &egui::Ui, st: &mut State) {
    if let Some(d) = &mut st.detail && !d.closing { d.closing = true; d.t0 = ui.input(|i| i.time); }
}

/// How far the open detail popup has grown (0 none … 1 fully open), on its 260 / 200 ms curve
/// (an 80 ms fade with reduced motion). Ends a finished closing motion.
pub fn detail_progress(ui: &egui::Ui, st: &mut State) -> f32 {
    // Cosmos Share asked to be seen (files dropped on the bar, "Send with Cosmos Share", …)
    if std::mem::take(&mut st.want_share) && st.share.is_some() && !st.share_open() {
        let card = ui.max_rect();
        st.list = List::Share;
        st.detail = Some(Detail { list: List::Share, from: Rect::from_center_size(card.center(), vec2(card.width() * 0.6, 64.0)), t0: ui.input(|i| i.time), closing: false });
    }
    let Some(d) = st.detail else { return 0.0 };
    let full = crate::surface::motion::full();
    let now = ui.input(|i| i.time);
    let dur = if !full { crate::surface::motion::REDUCED_S } else if d.closing { crate::surface::motion::CLOSE_S } else { crate::surface::motion::OPEN_S } as f64;
    let t = (((now - d.t0) / dur) as f32).clamp(0.0, 1.0);
    if d.closing && t >= 1.0 { st.detail = None; st.list = List::None; return 0.0; }
    if t < 1.0 { ui.ctx().request_repaint(); }
    match (d.closing, full) {
        (false, true) => crate::surface::motion::decelerate(t),
        (true, true) => 1.0 - crate::surface::motion::accelerate(t),
        (false, false) => t,
        (true, false) => 1.0 - t,
    }
}

/// Space between the panel's card and a popup floating on it.
const POP_INSET: f32 = 14.0;

/// The detail popup (Wi-Fi, Bluetooth, Quick Share, Sound, Second screen): a raised card floating
/// over the Control Center. `card` = the panel's glass card, `e` = how far the popup has grown.
/// The pill's (or tile's) rect grows into the popup (260 ms decelerate, back in 200 ms) while the
/// panel's content behind it blurs and dims; the popup's content fades in after 60 % of that.
/// The panel's content must have been drawn after a `BlurMark::Begin`.
pub fn detail(ui: &mut egui::Ui, st: &mut State, v: &View, card: Rect, e: f32, out: &mut Vec<Act>) {
    let Some(d) = st.detail else { return };
    let full = crate::surface::motion::full();
    // the Sound popup re-reads devices and app volumes every 1.5 s, Bluetooth its battery levels
    // every minute while open (connects/disconnects arrive as events)
    match d.list {
        List::Sound => ui.ctx().request_repaint_after(std::time::Duration::from_millis(if v.buds.waiting() { 120 } else if v.buds.name.is_some() { 500 } else { 1500 })),
        List::Bluetooth => ui.ctx().request_repaint_after(std::time::Duration::from_secs(60)),
        List::Display => ui.ctx().request_repaint_after(std::time::Duration::from_millis(500)),
        _ => {}
    }
    let pop = card.shrink(POP_INSET);
    let shape = if full { Rect::from_min_max(d.from.min + (pop.min - d.from.min) * e, d.from.max + (pop.max - d.from.max) * e) } else { pop };
    let rad = if full { egui::lerp((d.from.height() / 2.0).min(32.0)..=26.0, e) } else { 26.0 };
    egui::Area::new(Id::unique("cc-detail")).order(egui::Order::Foreground).fixed_pos(card.min).interactable(true).show(ui.ctx(), |ui| {
        ui.set_clip_rect(card);
        // the panel's content, blurred, then dimmed
        ui.painter().add(BlurMark::End { amount: e, sigma: 14.0 }.shape(card));
        ui.painter().rect_filled(card, 28.0, Color32::from_black_alpha((90.0 * e) as u8));
        // catch every click over the panel; one beside the popup closes it
        let (_, bg) = ui.allocate_exact_size(card.size(), Sense::click());
        if bg.clicked() && !bg.interact_pointer_pos().is_some_and(|q| shape.contains(q)) { close_detail(ui, st); }
        if !full { ui.multiply_opacity(e); }
        // the raised card: starts as the pill's light glass, ends as an almost solid grey
        let k = if full { e } else { 1.0 };
        super::ring_shadow(ui.painter(), shape, rad);
        ui.painter().rect_filled(shape, rad, Color32::from_white_alpha(26).lerp_to_gamma(Color32::from_rgba_unmultiplied(0x1f, 0x1f, 0x21, 200), k));
        ui.painter().rect_stroke(shape, rad, egui::Stroke::new(1.0, Color32::from_white_alpha(23)), egui::StrokeKind::Inside);
        let ca = if full { ((e - 0.6) / 0.4).clamp(0.0, 1.0) } else { 1.0 };
        if ca <= 0.0 { return; }
        let active = e >= 0.99 && !d.closing;
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(pop.shrink(crate::ui::panel::PAD)));
        c.multiply_opacity(ca);
        if !active { c.disable(); }
        if d.list == List::Share {
            // the whole popup is Cosmos Share's; its back arrow leads back to the Control Center
            c.shrink_clip_rect(shape);
            if st.share.as_mut().is_none_or(|s| s.ui(&mut c)) { close_detail(ui, st); }
        } else { detail_content(&mut c, st, v, d.list, out); }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) { close_detail(ui, st); }
    });
}

/// Choices of equal width over the whole row, the mark gliding to the chosen one.
pub(super) fn choices(ui: &mut egui::Ui, id: &str, cur: usize, labels: &[&str]) -> Option<usize> {
    let p = pal();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    ui.painter().rect_filled(r, 18.0, Color32::from_white_alpha(22));
    let w = (r.width() - 6.0) / labels.len() as f32;
    let cell = |i: f32| Rect::from_min_size(pos2(r.left() + 3.0 + i * w, r.top() + 3.0), vec2(w, r.height() - 6.0));
    let at = ui.ctx().animate_value_with_time(Id::unique(("choice", id)), cur as f32, if crate::surface::motion::full() { 0.18 } else { 0.0 });
    ui.painter().rect_filled(cell(at), 15.0, p.accent);
    let mut hit = None;
    for (i, l) in labels.iter().enumerate() {
        let c = cell(i as f32);
        let resp = ui.interact(c, Id::unique(("choice", id, i)), Sense::click());
        if resp.hovered() && i != cur { ui.painter().rect_filled(c, 15.0, Color32::from_white_alpha(14)); }
        let col = p.muted.lerp_to_gamma(p.on_accent, (1.0 - (at - i as f32).abs()).clamp(0.0, 1.0));
        ui.painter().text(c.center(), Align2::CENTER_CENTER, l, FontId::proportional(13.0), col);
        if resp.clicked() && i != cur { hit = Some(i); }
    }
    hit
}

/// Galaxy Buds in the Sound popup: battery, noise control and the level that goes with it. The rest
/// of their settings is in Cosmos Settings ("More").
fn buds(ui: &mut egui::Ui, name: &str, b: &crate::buds::State, out: &mut Vec<Act>) {
    use crate::buds_proto::{Part, setting};
    let p = pal();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Galaxy Buds").size(13.0).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !b.le && crate::config::sibling_exe("GalaxySettings").is_some()
                && ui.add(egui::Button::new(RichText::new("More").size(13.0).color(p.accent_text)).frame(false)).on_hover_text("All Buds settings").clicked() { out.push(Act::BudsMore); }
        });
    });
    let one = |n: &str, x: &Part| x.battery.map(|l| format!("{n} {l}%{}", if x.charging { " charging" } else { "" }));
    let levels = |st: &crate::buds_proto::Status| [one("Left", &st.left), one("Right", &st.right), one("Case", &st.case)].into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  ");
    if b.le {
        // connected over LE Audio: the Buds don't answer on their settings channel then
        match b.status.as_ref().map(levels) {
            Some(l) => ui.label(RichText::new(l).size(14.0)),
            None => ui.label(RichText::new(name).size(14.5)),
        };
        ui.label(RichText::new("Noise control needs classic Bluetooth, but the Buds are connected over LE Audio.").size(12.5).color(p.muted));
        if ui.add(egui::Button::new(RichText::new("Bluetooth settings").size(13.0)).corner_radius(255).min_size(vec2(0.0, 34.0))).clicked() { out.push(Act::BluetoothSettings); }
        ui.add_space(4.0);
        return;
    }
    let up = b.link == crate::buds::Link::Up;
    let Some(st) = &b.status else {
        let line = if b.link == crate::buds::Link::Failed { "Their settings can't be opened. Another app may be using them." } else { "Connecting\u{2026}" };
        ui.label(RichText::new(name).size(14.5));
        ui.label(RichText::new(line).size(13.0).color(p.muted));
        return;
    };
    let l = levels(st);
    if !l.is_empty() { ui.label(RichText::new(l).size(14.0)); }
    ui.add_enabled_ui(up, |ui| {
        let mut pick = |ui: &mut egui::Ui, id: &'static str, title: &str, order: &[u8]| {
            let (Some(s), Some(cur)) = (setting(id), b.shown(id)) else { return };
            ui.add_space(2.0);
            if !title.is_empty() { ui.label(RichText::new(title).size(13.0).color(p.muted)); }
            let labels: Vec<&str> = order.iter().map(|v| s.name(*v)).collect();
            if let Some(i) = choices(ui, id, order.iter().position(|v| *v == cur).unwrap_or(0), &labels) { out.push(Act::Buds(id, order[i])); }
        };
        // in the order of Samsung's app; the numbers are the Buds'
        pick(ui, "noise", "", &[0, 2, 3, 1]);
        match b.shown("noise") {
            Some(1) => pick(ui, "anc", "Noise cancelling level", &[0, 1, 2, 3, 4]),
            Some(2) => pick(ui, "ambient", "Ambient sound volume", &[0, 1, 2, 3, 4][..st.ambient_steps()]),
            _ => {}
        }
    });
    let hint = if let Some(e) = &b.error { e.as_str() }
        else if b.link == crate::buds::Link::Failed { "Their settings can't be opened. Another app may be using them." }
        else if !st.worn() { "Put the Buds in to use noise control." }
        else if !st.both_worn() { "Adaptive needs both earbuds in." } else { "" };
    if !hint.is_empty() { ui.label(RichText::new(hint).size(12.5).color(p.muted)); }
    ui.add_space(4.0);
}

/// "Internet speed" in the Wi-Fi popup: a button, live numbers while it runs, then the result.
fn speed_test(ui: &mut egui::Ui, s: &crate::speedtest::View, out: &mut Vec<Act>) {
    let p = pal();
    let status = match s.phase {
        Phase::Idle => s.error.as_deref(),
        Phase::Confirm => Some("You're on mobile data. A test uses about 35 MB."),
        Phase::Ping => Some("Connecting…"),
        Phase::Download => Some("Testing download…"),
        Phase::Upload => Some("Testing upload…"),
        Phase::Done => None,
    };
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (label, act) = match s.phase {
                Phase::Idle => ("Test speed", Act::SpeedTest(false)),
                Phase::Confirm => ("Test anyway", Act::SpeedTest(true)),
                Phase::Done => ("Test again", Act::SpeedTest(false)),
                _ => ("Stop", Act::SpeedStop),
            };
            let b = egui::Button::new(RichText::new(label).size(13.0)).fill(Color32::from_white_alpha(26)).corner_radius(255).min_size(vec2(0.0, 36.0));
            if ui.add(b).clicked() { out.push(act); }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(RichText::new("\u{EC4A}").size(17.0));
                let title = RichText::new("Internet speed").size(15.0);
                let Some(status) = status else { ui.label(title); return };
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(title);
                    ui.label(RichText::new(status).size(12.5).color(p.muted));
                });
            });
        });
    });
    if matches!(s.phase, Phase::Idle | Phase::Confirm | Phase::Ping) { return; }
    // three equal columns; a number shows as soon as its part has begun
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    let mbit = |v: f32| if v >= 99.95 { format!("{v:.0}") } else { format!("{v:.1}") };
    let up = if s.phase == Phase::Download { "–".to_string() } else { mbit(s.up) };
    for (i, (num, label)) in [(mbit(s.down), "Mbit/s down"), (up, "Mbit/s up"), (format!("{:.0}", s.ping_ms), "ms ping")].into_iter().enumerate() {
        let x = r.left() + r.width() * (i as f32 + 0.5) / 3.0;
        ui.painter().text(pos2(x, r.top() + 16.0), Align2::CENTER_CENTER, num, FontId::new(20.0, egui::FontFamily::Name("bold".into())), p.text);
        ui.painter().text(pos2(x, r.top() + 38.0), Align2::CENTER_CENTER, label, FontId::proportional(12.0), p.muted);
    }
}

/// An icon, a title with a line that may wrap, and a button at the right; true = clicked.
fn text_row(ui: &mut egui::Ui, icon: &str, icon_col: Color32, title: &str, line: &str, button: Option<&str>) -> bool {
    let p = pal();
    let mut hit = false;
    ui.horizontal(|ui| {
        ui.set_min_height(52.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(b) = button {
                let b = egui::Button::new(RichText::new(b).size(13.0)).fill(Color32::from_white_alpha(26)).corner_radius(255).min_size(vec2(0.0, 36.0));
                hit = ui.add(b).clicked();
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(RichText::new(icon).size(20.0).color(icon_col));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    // centred against the icon and the button (a longer text just grows down)
                    ui.add_space(if line.is_empty() { 16.0 } else { 8.0 });
                    ui.add(egui::Label::new(RichText::new(title).size(15.0)).truncate());
                    if !line.is_empty() { ui.add(egui::Label::new(RichText::new(line).size(12.5).color(p.muted)).wrap()); }
                });
            });
        });
    });
    hit
}

impl DisplayView {
    /// A tap on the tile opens the page instead of switching: no tablet is there, or only its
    /// monitors are. (Cosmos Display before 0.2.7 can't be asked, so it is still switched.)
    fn tap_opens(&self) -> bool {
        match &self.status { Some(s) => !matches!(s.state.as_str(), "starting" | "streaming" | "connected") || self.blocked(), None => !self.installed }
    }

    /// Extending can't work: the driver is missing.
    fn blocked(&self) -> bool { self.mode == "Extend" && self.status.as_ref().is_some_and(|s| s.driver_missing) }

    /// Lit only while a tablet really shows something.
    pub fn lit(&self) -> bool { self.status.as_ref().map_or(self.streaming, |s| s.state == "streaming") }

    /// What the tile says under its circle while something is going on.
    fn tile_label(&self) -> Option<&'static str> {
        match self.status.as_ref()?.state.as_str() { "waiting" => Some("Waiting for tablet"), "starting" => Some("Starting…"), _ => None }
    }
}

/// The page, growing out of the tile. A paired tablet is looked for right away.
fn open_display(st: &mut State, from: Rect, now: f64, v: &View, out: &mut Vec<Act>) {
    st.open_detail(List::Display, from, now);
    out.push(Act::OpenList(List::Display));
    if let Some(d) = &v.display && !d.blocked() && d.status.as_ref().is_some_and(|s| s.state == "off" && !s.tablets.is_empty()) { out.push(Act::DisplayConnect("any".into())); }
}

/// Cosmos Display: the switch, then one row per tablet and a new one.
fn tablets(ui: &mut egui::Ui, d: &DisplayView, out: &mut Vec<Act>) {
    let p = pal();
    let state = d.status.as_ref().map_or(if d.streaming { "streaming" } else { "off" }, |s| s.state.as_str());
    let on = d.status.as_ref().map_or(d.streaming, |s| s.on());
    ui.horizontal(|ui| {
        ui.set_min_height(52.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // nothing to switch on without a paired tablet; the button below pairs one
            let mut o = on;
            if (on || d.status.as_ref().is_none_or(|s| !s.tablets.is_empty())) && super::switch(ui, &mut o).changed() {
                out.push(match (&d.status, o) { (None, _) => Act::Tile("display".into()), (_, true) => Act::DisplayConnect("any".into()), (_, false) => Act::DisplayDisconnect });
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(RichText::new("\u{E70A}").size(20.0).color(if on || state == "connected" || d.tablet.is_some() { p.accent_text } else { p.muted }));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(8.0);
                    let paired = d.status.as_ref().is_some_and(|s| !s.tablets.is_empty());
                    let (name, line): (String, String) = match &d.status {
                        Some(_) if !paired => ("No tablet paired yet".into(), "Install Cosmos Display on the tablet, then tap Pair a tablet here.".into()),
                        Some(_) if d.blocked() && !matches!(state, "starting" | "streaming") => ("Can't extend yet".into(), "The display driver is missing, see below.".into()),
                        Some(s) if state == "waiting" => (if s.title.is_empty() { "Waiting for the tablet".into() } else { s.title.clone() }, "Open Cosmos Display on the tablet, on the same Wi-Fi or by USB, and tap Connect there.".into()),
                        Some(s) if state != "off" && !s.title.is_empty() => (s.title.clone(), s.text.clone()),
                        Some(s) if state == "connected" => (s.tablets.iter().find(|t| t.connected).map_or("Tablet", |t| &t.name).to_string(), "Connected · ready".into()),
                        Some(_) => ("Tablet not connected".into(), "Switch it on here, then open Cosmos Display on the tablet.".into()),
                        None => d.tablet.clone().unwrap_or(("No tablet connected".into(), "Open Cosmos Display on the tablet".into())),
                    };
                    ui.add(egui::Label::new(RichText::new(name).size(15.0)).truncate());
                    if !line.is_empty() { ui.add(egui::Label::new(RichText::new(line).size(12.5).color(p.muted)).wrap()); }
                });
            });
        });
    });
    let Some(s) = &d.status else { return };
    if let Some((text, error)) = &s.message {
        ui.add(egui::Label::new(RichText::new(text).size(12.5).color(if *error { Color32::from_rgb(0xff, 0x8a, 0x80) } else { p.muted })).wrap());
        ui.add_space(6.0);
    }
    ui.separator();
    for t in &s.tablets {
        let (label, act) = if t.showing { ("Disconnect", Act::DisplayDisconnect) } else { ("Connect", Act::DisplayConnect(t.id.clone())) };
        ui.push_id(&t.id, |ui| if text_row(ui, "\u{E70A}", if t.showing { p.accent_text } else if t.connected { p.text } else { p.muted }, &t.name, &t.line, Some(label)) { out.push(act); });
    }
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(r, 12.0, Color32::from_white_alpha(10)); }
    ui.painter().text(pos2(r.left() + 10.0, r.center().y), Align2::CENTER_CENTER, "\u{E710}", FontId::proportional(15.0), p.accent_text);
    ui.painter().text(pos2(r.left() + 28.0, r.center().y), Align2::LEFT_CENTER, if s.tablets.is_empty() { "Pair a tablet" } else { "Pair another tablet" }, FontId::proportional(15.0), p.accent_text);
    if resp.clicked() { out.push(Act::DisplayPair); }
}

/// Win+P's four choices, as two rows of two with a small picture each.
fn monitors(ui: &mut egui::Ui, m: &crate::display::Monitors, out: &mut Vec<Act>) {
    use crate::display::Topology as T;
    let p = pal();
    ui.label(RichText::new("Connected monitors").size(13.0).color(p.muted));
    let names: Vec<&str> = m.names.iter().map(|n| if n.is_empty() { "Monitor" } else { n.as_str() }).collect();
    ui.add(egui::Label::new(RichText::new(names.join(" · ")).size(14.0)).wrap());
    if m.tablet {
        ui.add(egui::Label::new(RichText::new("Disconnect the tablet to change how the monitors are used.").size(12.5).color(p.muted)).wrap());
        return;
    }
    ui.add_space(6.0);
    let gap = 8.0;
    let w = (ui.available_width() - gap) / 2.0;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.0 * 74.0 + gap), Sense::hover());
    for (i, (t, label)) in [(T::Internal, "This screen only"), (T::Clone, "Duplicate"), (T::Extend, "Extend"), (T::External, "Second only")].into_iter().enumerate() {
        let c = Rect::from_min_size(pos2(r.left() + (i % 2) as f32 * (w + gap), r.top() + (i / 2) as f32 * (74.0 + gap)), vec2(w, 74.0));
        let on = m.now == Some(t);
        let resp = ui.interact(c, Id::unique(("cc-monitors", i)), Sense::click());
        let col = if on { p.on_accent } else { p.text };
        let g = ui.painter();
        g.rect_filled(c, 14.0, if on { p.accent } else if resp.hovered() { Color32::from_white_alpha(40) } else { Color32::from_white_alpha(20) });
        // two little screens: filled = shows something, a gap = one desktop over both
        let y = c.top() + 27.0;
        for (k, dx) in [(0, -16.0f32), (1, 16.0)] {
            let s = Rect::from_center_size(pos2(c.center().x + dx, y), vec2(26.0, 18.0));
            let used = match t { T::Internal => k == 0, T::External => k == 1, _ => true };
            if used { g.rect_filled(s, 3.0, col); } else { g.rect_stroke(s, 3.0, egui::Stroke::new(1.0, col.gamma_multiply(0.5)), egui::StrokeKind::Inside); }
            let n = match t { T::Clone => "1", _ if k == 0 => "1", _ => "2" };
            if used { g.text(s.center(), Align2::CENTER_CENTER, n, FontId::proportional(11.0), if on { p.accent } else { Color32::from_rgb(0x2a, 0x2a, 0x2a) }); }
        }
        g.text(pos2(c.center().x, c.bottom() - 17.0), Align2::CENTER_CENTER, label, FontId::proportional(13.0), col);
        if resp.clicked() && !on { out.push(Act::Monitors(t)); }
    }
    ui.add_space(4.0);
}

fn detail_content(ui: &mut egui::Ui, st: &mut State, v: &View, list: List, out: &mut Vec<Act>) {
    let p = pal();
    let soft = Color32::from_rgb(0x2a, 0x2a, 0x2a);
    let title = match list { List::Wifi => "Wi-Fi", List::Bluetooth => "Bluetooth", List::Share => "Quick Share", List::Display => "Second screen", List::Sound => "Sound", List::Perf => "Performance", List::KbLight => "Keyboard light", List::None => "" };
    ui.vertical_centered(|ui| { ui.label(super::bold(title, 24.0)); });
    ui.add_space(12.0);
    let bottom = 52.0;
    let body_h = (ui.available_height() - bottom).max(80.0);
    let above = ui.cursor().top() - ui.max_rect().top();
    let body = egui::ScrollArea::vertical().id_salt("cc-detail-body").max_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
        let group = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
            egui::Frame::new().fill(soft).corner_radius(20).inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui); });
            ui.add_space(10.0);
        };
        let row_on = |ui: &mut egui::Ui, on: bool, busy: bool, out: &mut Vec<Act>, id: &str| {
            ui.horizontal(|ui| {
                ui.set_min_height(48.0);
                ui.label(RichText::new(if on { "On" } else { "Off" }).size(16.0).strong());
                if busy {
                    // scanning: three dots that pulse one after the other
                    let t = ui.input(|i| i.time) as f32;
                    let (r, _) = ui.allocate_exact_size(vec2(28.0, 12.0), Sense::hover());
                    for i in 0..3 {
                        let a = (((t * 3.0 - i as f32 * 0.6).sin() + 1.0) / 2.0 * 200.0 + 55.0) as u8;
                        ui.painter().circle_filled(pos2(r.left() + 6.0 + i as f32 * 8.0, r.center().y), 2.5, Color32::from_white_alpha(a));
                    }
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut o = on;
                    if super::switch(ui, &mut o).changed() { out.push(Act::Tile(id.to_string())); }
                });
            });
        };
        match list {
            List::Wifi => {
                let on = v.wifi.as_ref().is_some_and(|w| w.0);
                group(ui, &mut |ui| row_on(ui, on, false, out, "wifi"));
                group(ui, &mut |ui| speed_test(ui, &v.speed, out));
                if on {
                    let cur: Vec<&WifiNet> = v.networks.iter().filter(|n| n.connected).collect();
                    let rest: Vec<&WifiNet> = v.networks.iter().filter(|n| !n.connected).collect();
                    let net_row = |ui: &mut egui::Ui, n: &WifiNet, out: &mut Vec<Act>| {
                        let bars = ic::WIFI[((n.signal / 25).clamp(1, 4) - 1) as usize];
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                        if resp.hovered() { ui.painter().rect_filled(r, 12.0, Color32::from_white_alpha(10)); }
                        ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::CENTER_CENTER, bars, FontId::proportional(17.0), if n.connected { p.accent_text } else { p.text });
                        if n.secure { ui.painter().text(pos2(r.left() + 22.0, r.center().y + 7.0), Align2::CENTER_CENTER, "\u{E72E}", FontId::proportional(8.0), p.muted); }
                        ui.painter().text(pos2(r.left() + 40.0, r.center().y - if n.connected { 8.0 } else { 0.0 }), Align2::LEFT_CENTER, &n.ssid, FontId::proportional(15.0), if n.connected { p.accent_text } else { p.text });
                        if n.connected { ui.painter().text(pos2(r.left() + 40.0, r.center().y + 10.0), Align2::LEFT_CENTER, "Connected", FontId::proportional(12.5), p.muted); }
                        if resp.clicked() && !n.connected { out.push(Act::Connect(n.clone())); }
                    };
                    group(ui, &mut |ui| {
                        if !cur.is_empty() {
                            ui.label(RichText::new("Current network").size(13.0).color(p.muted));
                            for n in &cur { net_row(ui, n, out); }
                            ui.separator();
                        }
                        ui.label(RichText::new("Available networks").size(13.0).color(p.muted));
                        if rest.is_empty() {
                            ui.label(RichText::new("Looking for networks…").size(13.0).color(p.muted));
                            // Windows 11 24H2+ lists networks to desktop apps only with location access
                            if ui.add(egui::Button::new(RichText::new("None show up? Allow location for desktop apps").size(12.5).color(p.accent_text)).frame(false)).clicked() { out.push(Act::LocationSettings); }
                        }
                        for n in rest.iter().take(12) { net_row(ui, n, out); }
                    });
                    ui.label(RichText::new("Networks you've used connect at once. For a new secured network, Windows asks for the password.").size(12.0).color(p.muted));
                }
            }
            List::Bluetooth => {
                let on = v.bluetooth.as_ref().is_some_and(|b| b.0);
                group(ui, &mut |ui| row_on(ui, on, on, out, "bluetooth"));
                if on {
                    // a tap on an audio device connects / disconnects it; other devices (and
                    // when Windows refuses) open Bluetooth settings
                    let dev_row = |ui: &mut egui::Ui, d: &BtDevice, out: &mut Vec<Act>| {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                        if resp.hovered() { ui.painter().rect_filled(r, 12.0, Color32::from_white_alpha(10)); }
                        let col = if d.connected { p.accent_text } else { p.text };
                        ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::CENTER_CENTER, bt_glyph(&d.name), FontId::proportional(17.0), col);
                        let g = super::line_trunc(ui.ctx(), &d.name, FontId::proportional(15.0), col, r.width() - 52.0);
                        let y = r.center().y - if d.connected { 8.0 } else { 0.0 };
                        ui.painter().galley(pos2(r.left() + 40.0, y - g.size().y / 2.0), g, col);
                        if d.connected {
                            let line = match d.battery { Some(b) => format!("Connected  ·  {b}% battery"), None => "Connected".to_string() };
                            ui.painter().text(pos2(r.left() + 40.0, r.center().y + 10.0), Align2::LEFT_CENTER, line, FontId::proportional(12.5), p.muted);
                        }
                        let tip = match (d.audio && d.container.is_some(), d.connected) { (true, true) => "Disconnect", (true, false) => "Connect", _ => "Bluetooth settings" };
                        if resp.on_hover_text(tip).clicked() {
                            out.push(match d.container.filter(|_| d.audio) { Some(c) => Act::BtConnect(c, !d.connected), None => Act::BluetoothSettings });
                        }
                    };
                    // what's connected right now on top, then the rest of the paired devices
                    let connected: Vec<&BtDevice> = v.bt_devices.iter().filter(|d| d.connected).collect();
                    let paired: Vec<&BtDevice> = v.bt_devices.iter().filter(|d| !d.connected).collect();
                    if !connected.is_empty() {
                        group(ui, &mut |ui| {
                            ui.label(RichText::new("Connected").size(13.0).color(p.muted));
                            for d in &connected { dev_row(ui, d, out); }
                        });
                    }
                    group(ui, &mut |ui| {
                        ui.label(RichText::new("Paired devices").size(13.0).color(p.muted));
                        if paired.is_empty() { ui.label(RichText::new(if connected.is_empty() { "No paired devices" } else { "No other paired devices" }).size(13.0).color(p.muted)); }
                        for d in &paired { dev_row(ui, d, out); }
                    });
                }
            }
            List::Share => {} // Cosmos Share draws itself (see detail)
            List::Sound => {
                let Some(snd) = v.sound.clone() else { return };
                let dev_rows = |ui: &mut egui::Ui, list: &[(String, String, bool)], input: bool, out: &mut Vec<Act>| {
                    for (id, name, def) in list {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
                        if resp.hovered() { ui.painter().rect_filled(r, 12.0, Color32::from_white_alpha(10)); }
                        ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::CENTER_CENTER, crate::sound::device_glyph(name, input), FontId::proportional(17.0), p.text);
                        let g = super::line_trunc(ui.ctx(), name, FontId::proportional(14.5), p.text, r.width() - 80.0);
                        ui.painter().galley(pos2(r.left() + 40.0, r.center().y - g.size().y / 2.0), g, p.text);
                        if *def { ui.painter().text(pos2(r.right() - 14.0, r.center().y), Align2::RIGHT_CENTER, "\u{E73E}", FontId::proportional(14.0), p.accent_text); }
                        if resp.clicked() && !*def { out.push(if input { Act::DefaultIn(id.clone()) } else { Act::DefaultOut(id.clone()) }); }
                    }
                };
                if let Some((lvl, muted)) = v.volume {
                    group(ui, &mut |ui| {
                        let g = if muted { ic::MUTE } else { ic::VOLUME[((lvl * 3.0).ceil() as usize).min(3)] };
                        if let Some(x) = slider(ui, "volume-pop", g, if muted { 0.0 } else { lvl }) { out.push(Act::Volume(x)); }
                        if ui.add(egui::Button::new(RichText::new(if muted { "Unmute" } else { "Mute" }).size(13.0)).corner_radius(255).min_size(vec2(0.0, 34.0))).clicked() { out.push(Act::Mute); }
                    });
                }
                group(ui, &mut |ui| {
                    ui.label(RichText::new("Output").size(13.0).color(p.muted));
                    if snd.outputs.is_empty() { ui.label(RichText::new("No output devices").size(13.0).color(p.muted)); }
                    dev_rows(ui, &snd.outputs, false, out);
                });
                if let Some(name) = v.buds.here() { group(ui, &mut |ui| buds(ui, name, &v.buds, out)); }
                group(ui, &mut |ui| {
                    let h = ui.add(egui::Button::new(RichText::new(format!("Microphones  {}", if st.inputs_open { "\u{E70E}" } else { "\u{E70D}" })).size(13.0).color(p.muted)).frame(false));
                    if h.clicked() { st.inputs_open = !st.inputs_open; }
                    if st.inputs_open { dev_rows(ui, &snd.inputs, true, out); }
                });
                group(ui, &mut |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("App volume").size(13.0).color(p.muted));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.checkbox(&mut st.show_system, RichText::new("System sounds").size(12.0));
                        });
                    });
                    let apps: Vec<_> = snd.apps.iter().filter(|a| st.show_system || !a.5).collect();
                    if apps.is_empty() { ui.label(RichText::new("No app is playing sound").size(13.0).color(p.muted)); }
                    for (pid, name, icon, vol, muted, _) in apps {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                            match icon { Some(t) => { ui.painter().image(*t, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); } None => { ui.painter().text(r.center(), Align2::CENTER_CENTER, "\u{E767}", FontId::proportional(15.0), p.text); } }
                            ui.add(egui::Label::new(RichText::new(name).size(13.5)).truncate());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(egui::Button::new(RichText::new(if *muted { ic::MUTE } else { ic::VOLUME[2] }).size(14.0)).frame(false).min_size(vec2(32.0, 32.0))).clicked() { out.push(Act::AppMute(*pid, !*muted)); }
                            });
                        });
                        if let Some(x) = slider(ui, &format!("app-{pid}"), "", if *muted { 0.0 } else { *vol }) { out.push(Act::AppVolume(*pid, x)); }
                        ui.add_space(6.0);
                    }
                });
            }
            List::Display => {
                let Some(d) = v.display.clone() else { return };
                if d.installed { group(ui, &mut |ui| tablets(ui, &d, out)); }
                if let Some(st) = d.status.as_ref().filter(|_| d.blocked()) {
                    group(ui, &mut |ui| {
                        let url = !st.driver_url.is_empty();
                        let line = if st.driver_busy { "Installing the driver…" } else if st.driver_can_install { "Extending needs a small display driver. Windows asks for permission once." } else { "Extending needs a small display driver. Until then the tablet can duplicate your screen." };
                        let label = if st.driver_busy { None } else if st.driver_can_install { Some("Install") } else if url { Some("Get it") } else { None };
                        if text_row(ui, "\u{E7BA}", p.muted, "Driver missing", line, label) { out.push(Act::DisplayDriver); }
                    });
                }
                if d.monitors.names.len() > 1 { group(ui, &mut |ui| monitors(ui, &d.monitors, out)); }
                if !d.installed { return; }
                group(ui, &mut |ui| {
                    ui.label(RichText::new("Mode").size(13.0).color(p.muted));
                    let mut m = match d.mode.as_str() { "Mirror" => 1, "Window" => 2, _ => 0 };
                    if super::segmented(ui, &mut m, &[(0, "Extend"), (1, "Duplicate")]) { out.push(Act::DisplaySet("mode", if m == 1 { "mirror" } else { "extend" })); }
                    if d.mode == "Extend" {
                        ui.add_space(8.0);
                        ui.label(RichText::new("Tablet position").size(13.0).color(p.muted));
                        // a mini map: the laptop in the middle, three places for the tablet
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover());
                        let lap = Rect::from_center_size(pos2(r.center().x, r.bottom() - 30.0), vec2(80.0, 50.0));
                        ui.painter().rect_filled(lap, 6.0, Color32::from_white_alpha(40));
                        ui.painter().text(lap.center(), Align2::CENTER_CENTER, "\u{E7F8}", FontId::proportional(18.0), p.text);
                        for (key, label, place) in [("left", "Left", Rect::from_center_size(pos2(lap.left() - 52.0, lap.center().y), vec2(60.0, 40.0))),
                            ("right", "Right", Rect::from_center_size(pos2(lap.right() + 52.0, lap.center().y), vec2(60.0, 40.0))),
                            ("above", "Above", Rect::from_center_size(pos2(lap.center().x, lap.top() - 26.0), vec2(56.0, 36.0)))] {
                            let on = d.arrange == label;
                            let resp = ui.interact(place, Id::unique(("disp-pos", key)), Sense::click());
                            ui.painter().rect_filled(place, 6.0, if on { p.accent } else if resp.hovered() { Color32::from_white_alpha(46) } else { Color32::from_white_alpha(22) });
                            ui.painter().text(place.center(), Align2::CENTER_CENTER, "\u{E70A}", FontId::proportional(14.0), if on { p.on_accent } else { p.text });
                            if resp.on_hover_text(label).clicked() && !on { out.push(Act::DisplaySet("arrange", key)); }
                        }
                    }
                });
                group(ui, &mut |ui| {
                    ui.label(RichText::new(if d.on_ac { "Quality and delay (plugged in)" } else { "Quality and delay (on battery)" }).size(13.0).color(p.muted));
                    let mut q = match d.preset.as_str() { "Battery" => 0, "Smooth" => 2, _ => 1 };
                    if super::segmented(ui, &mut q, &[(0, "Battery · 30 fps"), (1, "Balanced"), (2, "Smooth 60")]) {
                        let v = ["battery", "balanced", "smooth"][q];
                        out.push(Act::DisplaySet(if d.on_ac { "preset_ac" } else { "preset_battery" }, v));
                    }
                    ui.label(RichText::new(match q { 0 => "1600 × 960 · up to 30 fps · least battery", 2 => "2000 × 1200 · 60 fps · smoothest, a little more delay on Wi-Fi", _ => "2000 × 1200 · up to 60 fps" }).size(12.0).color(p.muted));
                });
                group(ui, &mut |ui| {
                    ui.horizontal(|ui| {
                        ui.set_min_height(48.0);
                        ui.label(RichText::new("Touch & pen input").size(15.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut o = d.input;
                            if super::switch(ui, &mut o).changed() { out.push(Act::DisplaySet("input", if o { "on" } else { "off" })); }
                        });
                    });
                });
            }
            List::Perf => {
                let live = |ui: &mut egui::Ui, out: &mut Vec<Act>| group(ui, &mut |ui| { ui.horizontal(|ui| {
                    ui.set_min_height(32.0);
                    ui.label(RichText::new("Show live in the Now Bar").size(15.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut o = v.now_perf;
                        if super::switch(ui, &mut o).changed() { out.push(Act::NowPerf(o)); }
                    });
                }); });
                let Some(n) = v.perf else { return };
                if n.saver { group(ui, &mut |ui| { text_row(ui, "\u{EBA6}", p.text, "Energy saver is on", "It holds the PC back whatever is chosen here, until it is switched off.", None); }); }
                group(ui, &mut |ui| for m in Mode::ALL {
                    let on = n.mode == Some(m);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::click());
                    if resp.hovered() { ui.painter().rect_filled(r, 12.0, Color32::from_white_alpha(10)); }
                    // the chosen one lights up, the last one fades out
                    let t = ui.ctx().animate_bool_with_time(Id::unique(("perf", m.label())), on, 0.15);
                    let c = pos2(r.left() + 22.0, r.center().y);
                    ui.painter().circle_filled(c, 20.0, Color32::from_white_alpha(22).lerp_to_gamma(p.accent, t));
                    ui.painter().text(c, Align2::CENTER_CENTER, m.icon(), FontId::proportional(17.0), Color32::WHITE.lerp_to_gamma(p.on_accent, if super::accent_white() { t } else { 0.0 }));
                    ui.painter().text(pos2(r.left() + 54.0, r.center().y - 9.0), Align2::LEFT_CENTER, n.name(m), FontId::proportional(15.0), p.text);
                    ui.painter().text(pos2(r.left() + 54.0, r.center().y + 11.0), Align2::LEFT_CENTER, m.hint(), FontId::proportional(12.5), p.muted);
                    ui.painter().text(pos2(r.right() - 14.0, r.center().y), Align2::CENTER_CENTER, "\u{E73E}", FontId::proportional(15.0), p.accent_text.gamma_multiply(t));
                    if resp.clicked() && !on { out.push(Act::Perf(m)); }
                });
                let line = if n.on_ac { "Chosen for when it is plugged in. On battery Windows uses its own choice." } else { "Chosen for battery. Plugged in, Windows uses its own choice." };
                let line = match n.samsung_name() {
                    Some(s) if n.follows => format!("Samsung's own mode is {s}. {line}"),
                    Some(s) => format!("Samsung's own mode did not follow and is still {s}. Restarting the PC can help. {line}"),
                    None => line.into(),
                };
                ui.add(egui::Label::new(RichText::new(line).size(12.5).color(p.muted)).wrap());
                ui.add_space(4.0);
                live(ui, out);
            }
            List::KbLight => {
                let Some(k) = v.kblight else { return };
                group(ui, &mut |ui| for (n, name) in crate::kblight::LEVELS.iter().enumerate() {
                    let on = k.level as usize == n;
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                    if resp.hovered() { ui.painter().rect_filled(r, 12.0, Color32::from_white_alpha(10)); }
                    let t = ui.ctx().animate_bool_with_time(Id::unique(("kblight", n)), on, 0.15);
                    let c = pos2(r.left() + 22.0, r.center().y);
                    ui.painter().circle_filled(c, 20.0, Color32::from_white_alpha(22).lerp_to_gamma(p.accent, t));
                    // the symbol is as bright as the keys would be
                    let ink = Color32::WHITE.gamma_multiply([0.35, 0.55, 0.78, 1.0][n]);
                    ui.painter().text(c, Align2::CENTER_CENTER, "\u{ED39}", FontId::proportional(17.0), ink.lerp_to_gamma(p.on_accent, if super::accent_white() { t } else { 0.0 }));
                    ui.painter().text(pos2(r.left() + 54.0, r.center().y), Align2::LEFT_CENTER, *name, FontId::proportional(15.0), p.text);
                    ui.painter().text(pos2(r.right() - 14.0, r.center().y), Align2::CENTER_CENTER, "\u{E73E}", FontId::proportional(15.0), p.accent_text.gamma_multiply(t));
                    if resp.clicked() && !on { out.push(Act::KbLight(n as u8)); }
                });
                let line = if k.answers { "The light steps through its levels like with the Fn key, so it can pass a brighter one on the way." }
                    else { "Samsung's background program didn't answer the last time. Signing out and in can help. Details opens Samsung Settings." };
                ui.add(egui::Label::new(RichText::new(line).size(12.5).color(p.muted)).wrap());
            }
            List::None => {}
        }
    });
    if list == List::Sound { st.sound_h = above + body.content_size.y + bottom + ui.spacing().item_spacing.y + 2.0 * (POP_INSET + crate::ui::panel::PAD); }
    // Details | OK
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, bottom - 8.0), Sense::hover());
    let half = |x0: f32| Rect::from_min_size(pos2(x0, r.top()), vec2(w / 2.0, r.height()));
    let (dr, okr) = (half(r.left()), half(r.left() + w / 2.0));
    ui.painter().vline(r.center().x, (r.top() + 12.0)..=(r.bottom() - 12.0), egui::Stroke::new(1.0, Color32::from_white_alpha(40)));
    let d = ui.interact(dr, Id::unique("cc-detail-details"), Sense::click());
    let o = ui.interact(okr, Id::unique("cc-detail-ok"), Sense::click());
    ui.painter().text(dr.center(), Align2::CENTER_CENTER, "Details", FontId::proportional(15.0), if d.hovered() { p.accent_text } else { p.text });
    ui.painter().text(okr.center(), Align2::CENTER_CENTER, "OK", FontId::proportional(15.0), if o.hovered() { p.accent_text } else { p.text });
    if d.clicked() { out.push(Act::Details(list)); }
    if o.clicked() { close_detail(ui, st); }
}
