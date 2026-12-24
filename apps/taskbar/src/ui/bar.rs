//! The bar itself: Start + Search, the Cosmos Studio group, pinned and running apps, and the
//! status area (tray, network/volume/battery, clock, show desktop). Pure drawing + hit testing;
//! everything it wants done is returned as an `Action`.

use egui::{Align2, Color32, FontId, Id, Rect, Sense, Stroke, TextureId, pos2, vec2};

use super::{ATTENTION, ic, pal};
use crate::config::{Align, Config};
use crate::power::Power;
use crate::status::{Clock, Net};
use crate::tasks::Group;

/// What the pointer is over (for tooltips and previews).
#[derive(Clone, Debug, PartialEq)]
pub enum Hit { Start, Search, Select, Group(String), Overflow, Keyboard, Now, /** A recorder button on the Now Bar pill (its label). */ NowButton(String), Phone, Recording, Net, Volume, Battery, Clock, ShowDesktop }

#[derive(Clone, Debug)]
pub enum Action {
    Start,
    /// Right-click on Start (x in bar points).
    StartMenu(f32),
    Search,
    Select,
    Activate(String),
    NewInstance(String),
    GroupMenu(String, f32),
    BarMenu(f32),
    Overflow,
    Keyboard,
    NowOpen,
    /// A button on the Now Bar pill (Cosmos Record): action id.
    NowButton(String),
    /// Scroll/swipe on the Now Bar pill: cycle activities.
    NowCycle(i32),
    QuickSettings,
    Clock,
    ShowDesktop,
    Volume(f32),
    /// Drag and drop: put `key` where `target` is.
    Move { key: String, target: String },
    DragEnd,
}

#[derive(Default)]
pub struct State {
    /// Hovered item and its rect (points, bar window space).
    pub hover: Option<(Hit, Rect)>,
    drag: Option<String>,
    /// Where the status pill and the clock were drawn (points): the app opens the Control Center /
    /// notification center from a raw tap there when egui didn't see a click (injected input).
    pub status_rect: Option<Rect>,
    pub clock_rect: Option<Rect>,
    /// The search button/box and whether it was drawn as the wide box (the panel opens above it
    /// and types into it).
    pub search_rect: Option<Rect>,
    pub search_boxed: bool,
    /// The Start button (the Start menu opens above it).
    pub start_rect: Option<Rect>,
    /// Where the Now Bar pill was drawn (the card grows out of it).
    pub now_rect: Option<Rect>,
    /// Apps just launched from the bar (key → egui time): their icon hops twice, like Windows 11.
    pub bounce: std::collections::HashMap<String, f64>,
    /// Icon motion (ui/motion.rs): per app key the start of its mouse-over effect and whether
    /// the pointer is still on it; restore hops; attention swings; arrivals; last-window dips.
    pub hover_fx: std::collections::HashMap<String, (f64, bool)>,
    pub restore: std::collections::HashMap<String, f64>,
    pub attention: std::collections::HashMap<String, f64>,
    pub appear: std::collections::HashMap<String, f64>,
    pub pin_close: std::collections::HashMap<String, f64>,
    /// Apps of the last frame: window count, icon rect and texture (for arrivals and departures).
    seen: Option<std::collections::HashMap<String, (usize, Rect, Option<TextureId>)>>,
    /// Icons that left the bar and still play their departure: key, icon rect, texture, start.
    ghosts: Vec<(String, Rect, Option<TextureId>, f64)>,
}

pub struct View<'a> {
    pub groups: &'a [Group],
    pub icons: &'a [Option<TextureId>],
    pub active: isize,
    pub clock: &'a Clock,
    pub power: Power,
    pub net: &'a Net,
    pub vol: Option<(f32, bool)>,
    pub cfg: &'a Config,
    /// The visible bar shape inside the window (points).
    pub pill: Rect,
    pub radius: f32,
    /// Window material shows through (Mica/Acrylic): only tint, DWM draws edge and corners.
    pub translucent: bool,
    pub floating: bool,
    /// Mouse-wheel notches over the bar this frame.
    pub wheel: f32,
    /// Group whose preview is open (keeps its button highlighted).
    pub peek: Option<&'a str>,
    /// Cosmos Select is installed (shows its button).
    pub select: bool,
    /// Touchscreen present: touch keyboard button.
    pub keyboard: bool,
    /// Now Bar: the activity shown, how many there are, and whether it may pulse.
    pub now: Option<&'a crate::nowbar::Activity>,
    pub now_count: usize,
    pub now_look: super::nowbar::PillLook,
    /// The card is open (or morphing): it draws the pill's shape itself.
    pub now_hidden: bool,
    /// Now Bar at the left edge (Windows' widgets corner) instead of next to the status icons.
    pub now_left: bool,
    pub bt_on: bool,
    /// Recording with Cosmos Record: seconds so far (red dot + time in the status area).
    pub recording: Option<f64>,
    /// Connected phone (Cosmos Share, hosted in-process): battery %, charging.
    pub phone: Option<(Option<u8>, bool)>,
    pub airplane: bool,
    /// The Wi-Fi is the paired phone's hotspot (Cosmos Link).
    pub hotspot: bool,
    pub pulse: bool,
    /// Windows 11-style search box instead of the magnifier button (Settings).
    pub search_box: bool,
    /// The search panel is open from the box: its text, caret and selection end (characters).
    pub search_text: Option<(&'a str, usize, usize)>,
}

/// Search box width (points; ≈ 250 px at 125 %) and height.
const SEARCH_W: f32 = 200.0;

const GAP: f32 = 4.0;

pub fn draw(ui: &mut egui::Ui, v: &View, st: &mut State, out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let pill = v.pill;
    st.hover = None;
    // the dragged app closed meanwhile: its button never reports the end of the drag
    if st.drag.is_some() && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) { st.drag = None; }

    // ---- background
    // Islands: no bar behind everything; each cluster gets its own solid pill, drawn
    // into this slot at the end once the clusters are laid out (so it sits under their items)
    let islands = v.cfg.shape == crate::config::Shape::Islands;
    let island_slot = painter.add(egui::Shape::Noop);
    if islands {
    } else if super::glass_on() {
        // One UI 9 bar: live blur from the plain blur-behind accent (docked) or the backdrop (floating), tint, highlight
        super::glass(&painter, pill, v.radius, super::Level::Bar);
    } else if v.translucent {
        // deepen the material towards true black; DWM draws the rounded edge and shadow
        painter.rect_filled(ui.max_rect(), 0.0, Color32::from_black_alpha(90));
    } else {
        if v.floating { super::shadow(&painter, pill, v.radius); }
        painter.rect_filled(pill, v.radius, p.bar);
        painter.rect_stroke(pill, v.radius, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    }
    if !v.floating && !islands && !super::glass_on() { painter.hline(pill.x_range(), pill.top() + 0.5, Stroke::new(1.0, p.line)); }
    // empty bar: right-click menu (added first so every item sits on top of it)
    let bg = ui.interact(pill, Id::unique("bar-bg"), Sense::click());
    if bg.secondary_clicked() { out.push(Action::BarMenu(bg.interact_pointer_pos().map_or(pill.center().x, |q| q.x))); }

    let h = pill.height();
    let cell = (h - 8.0).max(28.0);
    let icon = (cell * 0.6).round();
    let cy = pill.center().y;
    let inset = if v.floating { (h / 2.0).min(18.0) } else { 6.0 };

    // ---- right side, laid out from the right edge
    let mut x = pill.right() - if v.floating { inset - 4.0 } else { 0.0 };
    // show desktop: thin strip at the far corner (Fitts: fling the mouse right and click)
    let sd = Rect::from_min_max(pos2(x - 12.0, pill.top() + 6.0), pos2(x, pill.bottom() - 6.0));
    let r = ui.interact(sd, Id::unique("showdesk"), Sense::click());
    if r.hovered() { painter.rect_filled(sd, 6.0, p.hover); st.hover = Some((Hit::ShowDesktop, sd)); }
    painter.vline(sd.left() - 2.0, (cy - 9.0)..=(cy + 9.0), Stroke::new(1.0, p.line));
    if r.clicked() { out.push(Action::ShowDesktop); }
    x = sd.left() - 8.0;

    // clock
    let small = FontId::proportional(12.0);
    let tw = ui.ctx().fonts_mut(|f| {
        let a = f.layout_no_wrap(v.clock.time.clone(), FontId::proportional(13.0), p.text).size().x;
        let b = f.layout_no_wrap(v.clock.date.clone(), small.clone(), p.text).size().x;
        a.max(b)
    });
    let cr = Rect::from_min_max(pos2(x - tw - 20.0, cy - cell / 2.0), pos2(x, cy + cell / 2.0));
    let r = ui.interact(cr, Id::unique("clock"), Sense::click());
    hover_bg(&painter, cr, &r, false);
    if r.hovered() { st.hover = Some((Hit::Clock, cr)); }
    painter.text(pos2(cr.right() - 10.0, cy - 1.0), Align2::RIGHT_BOTTOM, &v.clock.time, FontId::proportional(13.0), p.text);
    painter.text(pos2(cr.right() - 10.0, cy + 1.0), Align2::RIGHT_TOP, &v.clock.date, small.clone(), p.muted);
    if r.clicked() { out.push(Action::Clock); }
    st.clock_rect = Some(cr);
    x = cr.left() - GAP;

    // status pill: network · volume · battery (one button, like Windows 11 quick settings)
    let glyph = FontId::proportional(15.0);
    let mut parts: Vec<(Hit, String, Color32, f32)> = Vec::new();
    let net_glyph = match v.net {
        // on the paired phone's hotspot: Windows' "mobile hotspot" glyph instead of the Wi-Fi fan
        Net::Wifi { .. } if v.hotspot => ic::HOTSPOT,
        Net::Wifi { bars, .. } => ic::WIFI[*bars as usize],
        Net::Ethernet { .. } => ic::ETHERNET,
        Net::Mobile { .. } => ic::MOBILE,
        Net::Other { .. } => ic::CONNECTED,
        Net::Offline => ic::WIFI[3],
    };
    let net_col = if v.net.internet() { p.text } else { p.muted };
    if v.airplane { parts.push((Hit::Net, "\u{E709}".into(), p.text, 22.0)); }
    else { parts.push((Hit::Net, net_glyph.into(), net_col, 22.0)); }
    // no internet: a small "!" badge; disconnected: a small cross (drawn, so it matches any glyph)
    let net_badge = if v.airplane { None } else if matches!(v.net, Net::Offline) { Some(false) } else if !v.net.internet() { Some(true) } else { None };
    if v.bt_on && !v.airplane { parts.push((Hit::Net, "\u{E702}".into(), p.text, 20.0)); }
    if let Some((lvl, muted)) = v.vol {
        let g = if muted { ic::MUTE } else { ic::VOLUME[((lvl * 3.0).ceil() as usize).min(3)] };
        parts.push((Hit::Volume, g.into(), p.text, 22.0));
    }
    if let Some(secs) = v.recording {
        let t = format!("{}:{:02}", secs as u64 / 60, secs as u64 % 60);
        let tw = ui.ctx().fonts_mut(|f| f.layout_no_wrap(t, small.clone(), p.text).size().x) + 4.0;
        parts.insert(0, (Hit::Recording, "\u{25CF}".into(), super::tok::RECORD, 20.0 + tw));
    }
    if let Some((b, _)) = v.phone {
        let tw = b.map(|b| ui.ctx().fonts_mut(|f| f.layout_no_wrap(format!("{b}%"), small.clone(), p.text).size().x) + 4.0).unwrap_or(0.0);
        parts.push((Hit::Phone, "\u{E8EA}".into(), p.text, 20.0 + tw));
    }
    let battery = super::battery::look(ui.ctx(), &v.power, v.cfg.battery_style, v.cfg.show_battery_percent);
    if let Some(b) = &battery { parts.push((Hit::Battery, String::new(), p.text, b.width + 8.0)); }
    let sw: f32 = parts.iter().map(|q| q.3).sum::<f32>() + 16.0;
    let sr = Rect::from_min_max(pos2(x - sw, cy - cell / 2.0), pos2(x, cy + cell / 2.0));
    let r = ui.interact(sr, Id::unique("status"), Sense::click());
    hover_bg(&painter, sr, &r, false);
    let mut px = sr.left() + 8.0;
    let net_idx = parts.iter().position(|q| q.0 == Hit::Net);
    for (i, (hit, g, col, w)) in parts.iter().enumerate() {
        let pr = Rect::from_min_size(pos2(px, sr.top()), vec2(*w, sr.height()));
        painter.text(pos2(px + 11.0, cy), Align2::CENTER_CENTER, g, glyph.clone(), *col);
        if Some(i) == net_idx && let Some(warn) = net_badge {
            let c = pos2(px + 17.0, cy + 5.0);
            painter.circle_filled(c, 5.0, if warn { super::tok::WARNING } else { p.muted });
            if warn {
                painter.vline(c.x, (c.y - 2.6)..=(c.y + 0.6), Stroke::new(1.4, Color32::BLACK));
                painter.circle_filled(pos2(c.x, c.y + 2.4), 0.8, Color32::BLACK);
            } else {
                let d = 2.2;
                painter.line_segment([c + vec2(-d, -d), c + vec2(d, d)], Stroke::new(1.3, Color32::BLACK));
                painter.line_segment([c + vec2(-d, d), c + vec2(d, -d)], Stroke::new(1.3, Color32::BLACK));
            }
        }
        if *hit == Hit::Recording && let Some(s) = v.recording { painter.text(pos2(px + 21.0, cy), Align2::LEFT_CENTER, format!("{}:{:02}", s as u64 / 60, s as u64 % 60), small.clone(), p.text); }
        if *hit == Hit::Phone && let Some((Some(b), _)) = v.phone { painter.text(pos2(px + 21.0, cy), Align2::LEFT_CENTER, format!("{b}%"), small.clone(), *col); }
        if *hit == Hit::Battery && let Some(b) = &battery { super::battery::draw(&painter, px + 4.0, cy, b); }
        if r.hover_pos().is_some_and(|q| pr.contains(q)) { st.hover = Some((hit.clone(), pr)); }
        px += w;
    }
    if r.hovered() && st.hover.is_none() { st.hover = Some((Hit::Volume, sr)); }
    if r.hovered() && v.wheel != 0.0 && v.vol.is_some() { out.push(Action::Volume(v.wheel)); }
    if r.clicked() { out.push(Action::QuickSettings); }
    st.status_rect = Some(sr);
    x = sr.left() - GAP;

    // Now Bar pill next to the status icons (the other place is the left edge, below)
    st.now_rect = None;
    if !v.now_left && let Some(a) = v.now {
        let w = ui.ctx().animate_value_with_time(Id::unique("now-w"), super::nowbar::pill_width(ui.ctx(), a, v.now_count), 0.25); // morph with content
        let pr = Rect::from_min_max(pos2(x - w, cy - cell / 2.0 + 2.0), pos2(x, cy + cell / 2.0 - 2.0));
        now_pill(ui, v, st, pr, a, out);
        x = pr.left() - GAP;
    }

    // overflow "^"
    let or = Rect::from_min_max(pos2(x - 30.0, cy - cell / 2.0), pos2(x, cy + cell / 2.0));
    let r = ui.interact(or, Id::unique("overflow"), Sense::click());
    hover_bg(&painter, or, &r, false);
    painter.text(or.center(), Align2::CENTER_CENTER, ic::CHEVRON_UP, FontId::proportional(13.0), p.text);
    if r.hovered() { st.hover = Some((Hit::Overflow, or)); }
    if r.clicked() { out.push(Action::Overflow); }
    let mut right_edge = or.left() - 8.0;
    let mut status_left = or.left();
    if v.keyboard {
        let kr = Rect::from_min_max(pos2(or.left() - GAP - 34.0, cy - cell / 2.0), pos2(or.left() - GAP, cy + cell / 2.0));
        let r = ui.interact(kr, Id::unique("keyboard"), Sense::click());
        hover_bg(&painter, kr, &r, false);
        painter.text(kr.center(), Align2::CENTER_CENTER, "\u{E765}", FontId::proportional(15.0), p.text);
        if r.hovered() { st.hover = Some((Hit::Keyboard, kr)); }
        if r.clicked() { out.push(Action::Keyboard); }
        right_edge = kr.left() - 8.0;
        status_left = kr.left();
    }

    // ---- apps cluster: Start, Search, Cosmos Studio group, pinned + running apps
    let suite: Vec<usize> = (0..v.groups.len()).filter(|&i| v.groups[i].suite).collect();
    let rest: Vec<usize> = (0..v.groups.len()).filter(|&i| !v.groups[i].suite).collect();
    let zone = |n: usize| if n == 0 { 0.0 } else { n as f32 * cell + (n - 1) as f32 * GAP };
    let suite_w = if suite.is_empty() { 0.0 } else { zone(suite.len()) + 8.0 };
    let apps_w = if suite.is_empty() { 0.0 } else { 10.0 + suite_w } + if rest.is_empty() { 0.0 } else { 10.0 + zone(rest.len()) };
    let left_min = pill.left() + inset;
    // the wide search box only when everything still fits; else the magnifier button
    let boxed = v.search_box && zone(if v.select { 3 } else { 2 }) - cell + SEARCH_W + apps_w <= right_edge - left_min;
    let search_w = if boxed { SEARCH_W } else { cell };
    let total = zone(if v.select { 3 } else { 2 }) - cell + search_w + apps_w;
    let place = |total: f32| match v.cfg.align {
        Align::Center => (pill.center().x - total / 2.0).min(right_edge - total).max(left_min),
        Align::Left => left_min,
    };
    // Icon motion: icons near the pointer grow (raised cosine around it) and widen their slot,
    // so the cluster grows with them; targets from the resting layout, eased like OpenTaskbar's spring
    let mo = &v.cfg.motion;
    let moving = mo.enabled && crate::surface::motion::full();
    let now = ui.input(|i| i.time);
    let lead = zone(if v.select { 3 } else { 2 }) - cell + search_w;
    let mut rest_c = Vec::new();
    {
        let mut xx = place(total) + lead;
        for (z, is_suite) in [(&suite, true), (&rest, false)] {
            if z.is_empty() { continue; }
            xx += 10.0 + if is_suite { 4.0 } else { 0.0 };
            for n in 0..z.len() { rest_c.push(xx + n as f32 * (cell + GAP) + cell / 2.0); }
            xx += z.len() as f32 * (cell + GAP) - GAP + if is_suite { 4.0 } else { 0.0 };
        }
    }
    let ptr = ui.ctx().pointer_hover_pos().filter(|q| pill.contains(*q) && st.drag.is_none());
    let over_apps = ptr.filter(|q| rest_c.first().is_some_and(|&a| q.x >= a - cell) && rest_c.last().is_some_and(|&b| q.x <= b + cell));
    let keys: Vec<&str> = suite.iter().chain(rest.iter()).map(|&i| v.groups[i].key.as_str()).collect();
    let scales: Vec<f32> = keys.iter().zip(&rest_c).map(|(k, &c)| {
        let target = match over_apps { Some(q) if moving => super::motion::magnify_target(mo, q.x - c, cell + GAP), _ => 1.0 };
        ui.ctx().animate_value_with_time(Id::unique(("mag", *k)), target, super::motion::magnify_follow_s(mo, over_apps.is_some()))
    }).collect();
    let extra: Vec<f32> = scales.iter().map(|s| (s - 1.0).max(0.0) * cell * super::motion::SLOT_EXPANSION).collect();
    let suite_extra: f32 = extra.iter().take(suite.len()).sum();
    let suite_w = suite_w + suite_extra;
    let mut x = place(total + extra.iter().sum::<f32>());
    let cluster_left = x;
    let clip = Rect::from_min_max(pos2(pill.left(), pill.top()), pos2(right_edge, pill.bottom()));
    let cp = painter.with_clip_rect(clip);

    // Start: the Windows 11 four-pane logo, drawn as vectors: each pane a gradient from light
    // cyan-blue (top left) to deeper blue (bottom right), thin gaps; ~20 px in the 40 px button.
    // Pressed: shrinks to 90 % and springs back.
    let r0 = Rect::from_center_size(pos2(x + cell / 2.0, cy), vec2(cell, cell));
    let r = ui.interact(r0, Id::unique("start"), Sense::click());
    hover_bg(&cp, r0, &r, false);
    let k = ui.ctx().animate_value_with_time(Id::unique("start-press"), if r.is_pointer_button_down_on() { 0.9 } else { 1.0 }, 0.12);
    win11_logo(&cp, r0.center(), (cell * 0.5).round() * k);
    if r.hovered() { st.hover = Some((Hit::Start, r0)); }
    if r.clicked() { out.push(Action::Start); }
    // right-click: the Win+X-style menu
    if r.secondary_clicked() { out.push(Action::StartMenu(r0.center().x)); }
    st.start_rect = Some(r0);
    x += cell + GAP;

    let r1 = Rect::from_min_size(pos2(x, cy - cell / 2.0), vec2(search_w, cell));
    let r = ui.interact(r1, Id::unique("search"), Sense::click());
    if boxed { search_box(ui, &cp, r1, &r, v.search_text, icon); }
    else {
        hover_bg(&cp, r1, &r, false);
        cp.text(r1.center(), Align2::CENTER_CENTER, ic::SEARCH, FontId::proportional((icon * 0.72).round()), p.text);
    }
    if r.hovered() && v.search_text.is_none() { st.hover = Some((Hit::Search, r1)); }
    if r.clicked() { out.push(Action::Search); }
    st.search_rect = Some(r1);
    st.search_boxed = boxed;
    x += search_w;

    if v.select {
        // Cosmos Select: circle-to-search for the screen (a dashed selection ring)
        x += GAP;
        let r2 = Rect::from_center_size(pos2(x + cell / 2.0, cy), vec2(cell, cell));
        let r = ui.interact(r2, Id::unique("select"), Sense::click());
        hover_bg(&cp, r2, &r, false);
        let rad = icon * 0.38;
        let n = 12;
        for i in 0..n {
            let a0 = i as f32 / n as f32 * std::f32::consts::TAU;
            let a1 = a0 + std::f32::consts::TAU / n as f32 * 0.55;
            let pt = |a: f32| r2.center() + vec2(a.cos(), a.sin()) * rad;
            cp.line_segment([pt(a0), pt(a1)], Stroke::new(2.0, p.accent));
        }
        cp.circle_filled(r2.center(), icon * 0.12, p.text);
        if r.hovered() { st.hover = Some((Hit::Select, r2)); }
        if r.clicked() { out.push(Action::Select); }
        x += cell;
    }

    let mut seen_now = std::collections::HashMap::new();
    let mut slot0 = 0usize; // index into scales/extra of the zone's first app
    for (zone_items, is_suite) in [(&suite, true), (&rest, false)] {
        if zone_items.is_empty() { continue; }
        x += 10.0;
        if is_suite {
            // the Cosmos Studio apps share one pill, like a One UI app pair
            let zr = Rect::from_min_size(pos2(x, cy - cell / 2.0 - 2.0), vec2(suite_w, cell + 4.0));
            cp.rect_filled(zr, (cell + 4.0) / 2.0, p.item);
            x += 4.0;
        }
        let rects: Vec<Rect> = {
            let mut xx = x;
            (0..zone_items.len()).map(|n| { let w = cell + extra[slot0 + n]; let rr = Rect::from_min_size(pos2(xx, cy - cell / 2.0), vec2(w, cell)); xx += w + GAP; rr }).collect()
        };
        for (n, &gi) in zone_items.iter().enumerate() {
            let g = &v.groups[gi];
            let rect = rects[n];
            let r = ui.interact(rect, Id::unique(("group", &g.key)), Sense::click_and_drag());
            let active = g.windows.iter().any(|w| w.hwnd == v.active);
            let flashing = g.windows.iter().any(|w| w.flashing);
            let dragging = st.drag.as_deref() == Some(g.key.as_str());
            if r.drag_started() { st.drag = Some(g.key.clone()); }
            let scale = scales[slot0 + n];
            if dragging
                && let Some(q) = ui.ctx().pointer_interact_pos() {
                    // live reorder: the pointer entered another button of the same zone
                    for (m, &gj) in zone_items.iter().enumerate() {
                        let other = &v.groups[gj];
                        if m != n && rects[m].x_range().contains(q.x) && other.pin.is_some() == g.pin.is_some() {
                            out.push(Action::Move { key: g.key.clone(), target: other.key.clone() });
                        }
                    }
                }
            if r.drag_stopped() { st.drag = None; out.push(Action::DragEnd); }

            if flashing { cp.rect_filled(rect, 12.0, ATTENTION.gamma_multiply(0.28)); }
            else if active || v.peek == Some(g.key.as_str()) {
                // the active app sits on a raised tile (one step lighter inside the suite pill)
                let fill = match (r.hovered(), is_suite) { (true, _) => p.line, (false, true) => p.hover, (false, false) => p.item };
                cp.rect_filled(rect, 12.0, fill);
            }
            else { hover_bg(&cp, rect, &r, is_suite); }

            // icon (lifted under the pointer while dragging)
            let mut c = rect.center() - vec2(0.0, 1.0);
            if dragging && let Some(q) = ui.ctx().pointer_interact_pos() { c = pos2(q.x, c.y - 3.0); }
            // Icon motion: magnify + mouse-over / launch / restore / attention / arrival / dip
            let pose = if moving && !dragging { icon_pose(mo, st, &g.key, r.hovered(), flashing, g.windows.len(), g.pin.is_some(), now) } else { super::motion::Pose::REST };
            if !moving { st.bounce.remove(&g.key); }
            let press = if !moving { 1.0 } else { ui.ctx().animate_value_with_time(Id::unique(("press", &g.key)),
                if r.is_pointer_button_down_on() && !dragging { super::motion::press_scale(mo.press_depth) } else { 1.0 }, 0.08) };
            let k = if dragging { 1.1 } else { press * scale };
            let lift = super::motion::magnify_lift(mo, scale, c.y - icon * scale / 2.0 - pill.top() - 2.0);
            let c = c + vec2(pose.shift, -(lift + pose.lift) + pose.sink * icon);
            let ir = Rect::from_center_size(c, vec2(icon * k * pose.scale_x, icon * k * pose.scale_y));
            let tex = v.icons.get(gi).copied().flatten();
            paint_icon(&cp, tex, ir, pose.angle_deg, pose.opacity, &g.name, icon);
            seen_now.insert(g.key.clone(), (g.windows.len(), Rect::from_center_size(rect.center() - vec2(0.0, 1.0), vec2(icon, icon)), tex));
            // running indicator: short muted pill, wide accent pill for the active window
            if !g.windows.is_empty() {
                let target = if active { 16.0 } else if r.hovered() { 10.0 } else { 6.0 };
                let w = ui.ctx().animate_value_with_time(Id::unique(("ind", &g.key)), target, 0.15);
                let col = if flashing { ATTENTION } else if active { p.accent } else { p.muted };
                cp.rect_filled(Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 1.5), vec2(w, 3.0)), 1.5, col);
            }

            if r.hovered() && st.drag.is_none() { st.hover = Some((Hit::Group(g.key.clone()), rect)); }
            if r.clicked() {
                if !active && !g.windows.is_empty() && g.windows.iter().all(|w| w.minimized) { st.restore.insert(g.key.clone(), now); }
                let shift = ui.input(|i| i.modifiers.shift);
                out.push(if shift { Action::NewInstance(g.key.clone()) } else { Action::Activate(g.key.clone()) });
            }
            if r.secondary_clicked() { out.push(Action::GroupMenu(g.key.clone(), rect.center().x)); }
            if r.middle_clicked() { out.push(Action::NewInstance(g.key.clone())); }
        }
        x = rects.last().map_or(x, |l| l.right());
        slot0 += zone_items.len();
        if is_suite { x += 4.0; }
    }
    // departures: icons that left since the last frame shrink and fade where they were
    if let Some(prev) = st.seen.take() {
        for (k, (_, ir, tex)) in &prev {
            if !seen_now.contains_key(k) && moving && super::motion::vanish_s(&mo.vanish) > 0.0 { st.ghosts.push((k.clone(), *ir, *tex, now)); }
        }
        for (k, (wins, _, _)) in &seen_now {
            match prev.get(k) {
                None if moving => { st.appear.insert(k.clone(), now); }
                Some((before, _, _)) if *before > 0 && *wins == 0 && moving => { st.pin_close.insert(k.clone(), now); }
                _ => {}
            }
        }
    }
    st.seen = Some(seen_now);
    let vs = super::motion::vanish_s(&mo.vanish);
    st.ghosts.retain(|g| now - g.3 < vs);
    for (_, ir, tex, t0) in &st.ghosts {
        let q = super::motion::vanish_pose(&mo.vanish, ((now - t0) / vs) as f32);
        let r2 = Rect::from_center_size(ir.center() + vec2(q.shift, -q.lift + q.sink * icon), ir.size() * vec2(q.scale_x, q.scale_y));
        paint_icon(&cp, *tex, r2, q.angle_deg, q.opacity, "", icon);
    }
    if !st.ghosts.is_empty() { ui.ctx().request_repaint(); }

    if islands {
        // apps island around Start … last app; status island from the overflow arrow to the edge
        let pad = ((h - cell) / 2.0).max(4.0) + 2.0;
        let apps = Rect::from_min_max(pos2(cluster_left - pad, pill.top()), pos2(x + pad, pill.bottom()));
        let status = Rect::from_min_max(pos2(status_left - pad, pill.top()), pill.right_top() + vec2(0.0, h));
        let rr = egui::CornerRadius::same(v.radius.clamp(0.0, 255.0) as u8);
        let sh = egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(100) };
        let mut shapes = Vec::new();
        for isl in [apps, status] {
            if isl.width() <= 0.0 { continue; }
            shapes.push(sh.as_shape(isl, rr).into());
            shapes.push(egui::Shape::rect_filled(isl, rr, p.bar));
            shapes.push(egui::Shape::rect_stroke(isl, rr, Stroke::new(1.0, p.line), egui::StrokeKind::Inside));
        }
        painter.set(island_slot, egui::Shape::Vec(shapes));
    }

    // Now Bar at the left edge (where Windows 11 has its widgets button); with the apps aligned
    // left it goes right after them, so it never covers Start. Nothing live: the area stays empty.
    if v.now_left && let Some(a) = v.now {
        let want = super::nowbar::pill_width(ui.ctx(), a, v.now_count);
        let (x0, limit) = match v.cfg.align {
            Align::Center => (pill.left() + 12.0, cluster_left - 12.0),
            Align::Left => (x + 12.0, right_edge - 8.0),
        };
        let w = ui.ctx().animate_value_with_time(Id::unique("now-w"), want.min(limit - x0), 0.25);
        if w >= 72.0 {
            let pr = Rect::from_min_max(pos2(x0, cy - cell / 2.0 + 2.0), pos2(x0 + w, cy + cell / 2.0 - 2.0));
            now_pill(ui, v, st, pr, a, out);
        }
    }
}

/// The Now Bar pill and its input: tap opens the card, wheel / sideways swipe cycles activities.
fn now_pill(ui: &mut egui::Ui, v: &View, st: &mut State, pr: Rect, a: &crate::nowbar::Activity, out: &mut Vec<Action>) {
    // on whole pixels, so both ends of the capsule are equally round
    let s = ui.ctx().pixels_per_point();
    let px = |v: f32| (v * s).round() / s;
    let pr = Rect::from_min_max(pos2(px(pr.left()), px(pr.top())), pos2(px(pr.right()), px(pr.bottom())));
    st.now_rect = Some(pr);
    let r = ui.interact(pr, Id::unique("now-pill"), Sense::click_and_drag());
    let shown = if v.now_hidden { 0.0 } else { super::nowbar::pill(ui, pr, a, v.now_count, v.pulse, r.hovered(), &v.now_look) };
    let mut bp = ui.painter().clone();
    bp.multiply_opacity(shown);
    if r.hovered() { st.hover = Some((Hit::Now, pr)); }
    if r.clicked() { out.push(Action::NowOpen); }
    if !v.now_hidden && let Some(rec) = &a.rec {
        for (i, b) in super::nowbar::rec_buttons(pr, rec, v.now_count).into_iter().zip(rec.buttons.iter().filter(|b| b.on_pill())) {
            let br = ui.interact(i, Id::unique(("now-rec", b.id.as_str())), Sense::click());
            super::nowbar::rec_button(&bp, i, b, br.hovered(), br.is_pointer_button_down_on());
            if br.hovered() { st.hover = Some((Hit::NowButton(b.label.clone()), pr)); }
            if br.clicked() { out.push(Action::NowButton(b.id.clone())); }
        }
        // the clock: one frame a second, none while the bar is hidden or the recording is paused
        if v.pulse && !rec.paused { ui.ctx().request_repaint_after(std::time::Duration::from_millis(rec.next_ms(crate::nowbar::unix_ms()) as u64 + 5)); }
    }
    if !v.now_hidden {
        for b in super::nowbar::music_buttons(pr, a, v.now_count) {
            let br = ui.interact(b.at, Id::unique(("now-music", b.id)), Sense::click());
            super::nowbar::music_button(&bp, &b, br.hovered(), br.is_pointer_button_down_on());
            if br.hovered() { st.hover = Some((Hit::NowButton(b.label.into()), pr)); }
            if br.clicked() { out.push(Action::NowButton(b.id.into())); }
        }
    }
    if r.hovered() && v.wheel != 0.0 { out.push(Action::NowCycle(if v.wheel > 0.0 { -1 } else { 1 })); }
    if r.drag_stopped() {
        // a sideways swipe on the pill (touch) cycles like the wheel
        let origin = ui.input(|i| i.pointer.press_origin());
        if let (Some(o), Some(q)) = (origin, r.interact_pointer_pos()) {
            let dx = q.x - o.x;
            if dx.abs() > 24.0 { out.push(Action::NowCycle(if dx < 0.0 { 1 } else { -1 })); }
        }
    }
}

/// Windows 11-style search box: a fully rounded raised pill (white ~8 % over the glass, 1 px white
/// ~10 % edge), a magnifier and "Search" in grey; while the panel is open from it, what the user types
/// (with selection and a steady caret: no blinking, so an idle bar stays idle).
fn search_box(ui: &egui::Ui, cp: &egui::Painter, cell: Rect, r: &egui::Response, text: Option<(&str, usize, usize)>, icon: f32) {
    let p = pal();
    let b = cell.shrink2(vec2(0.0, 3.0));
    let rad = b.height() / 2.0;
    let glass = super::glass_on();
    let lift = if r.is_pointer_button_down_on() { 14 } else if r.hovered() || text.is_some() { 26 } else { 20 };
    let fill = if glass { Color32::from_rgba_premultiplied(lift, lift, lift, lift) } else if r.hovered() || text.is_some() { p.hover } else { p.item };
    let edge = if glass { Color32::from_rgba_premultiplied(26, 26, 26, 26) } else { p.line };
    cp.rect_filled(b, rad, fill);
    cp.rect_stroke(b, rad, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    cp.text(pos2(b.left() + 20.0, b.center().y), Align2::CENTER_CENTER, ic::SEARCH, FontId::proportional((icon * 0.6).round()), p.text);
    let tx = b.left() + 38.0;
    let area = Rect::from_min_max(pos2(tx, b.top()), pos2(b.right() - 14.0, b.bottom()));
    let font = FontId::proportional(14.0);
    let (s, caret, other) = match text { Some((s, c, o)) => (s, c, o), None => ("", 0, 0) };
    if s.is_empty() {
        cp.text(pos2(tx, b.center().y), Align2::LEFT_CENTER, "Search", font.clone(), p.muted);
    }
    if text.is_none() { return; }
    let galley = ui.ctx().fonts_mut(|f| f.layout_no_wrap(s.to_string(), font.clone(), p.text));
    let x_at = |i: usize| galley.pos_from_cursor(egui::text::CCursor::new(i)).min.x;
    // keep the caret in view: scroll the text left once it passes the box's end
    let scroll = (x_at(caret) - area.width() + 2.0).max(0.0);
    let tp = cp.with_clip_rect(area.intersect(cp.clip_rect()));
    let y = b.center().y - galley.size().y / 2.0;
    if caret != other {
        let (a, z) = (caret.min(other), caret.max(other));
        let sel = Rect::from_min_max(pos2(tx + x_at(a) - scroll, y), pos2(tx + x_at(z) - scroll, y + galley.size().y));
        tp.rect_filled(sel, 3.0, p.accent.gamma_multiply(0.45));
    }
    tp.galley(pos2(tx - scroll, y), galley.clone(), p.text);
    let cx = (tx + x_at(caret) - scroll).round() + 0.5;
    tp.vline(cx, (b.center().y - 9.0)..=(b.center().y + 9.0), Stroke::new(1.5, p.accent));
}

/// The Windows 11 Start logo (our own vector drawing): 2×2 panes with a 1.5 px gap, each shaded
/// diagonally from #6CCBFF (top left) to #0B6BD6 (bottom right) across the whole logo.
pub fn win11_logo(p: &egui::Painter, c: egui::Pos2, size: f32) {
    let gap = (size * 0.075).max(1.0);
    let pane = (size - gap) / 2.0;
    let (light, deep) = (Color32::from_rgb(0x6c, 0xcb, 0xff), Color32::from_rgb(0x0b, 0x6b, 0xd6));
    let origin = c - vec2(size, size) / 2.0;
    // colour at a point of the logo: blend along the diagonal
    let at = |q: egui::Pos2| { let t = (((q.x - origin.x) + (q.y - origin.y)) / (2.0 * size)).clamp(0.0, 1.0); light.lerp_to_gamma(deep, t) };
    let mut mesh = egui::Mesh::default();
    for (ix, iy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let min = origin + vec2(ix * (pane + gap), iy * (pane + gap));
        let rect = Rect::from_min_size(min, vec2(pane, pane));
        let i = mesh.vertices.len() as u32;
        for q in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()] { mesh.colored_vertex(q, at(q)); }
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    }
    p.add(egui::Shape::mesh(mesh));
}

/// One UI squircle highlight under a hovered / pressed button.
fn hover_bg(painter: &egui::Painter, rect: Rect, r: &egui::Response, on_item: bool) {
    let p = pal();
    if r.is_pointer_button_down_on() { painter.rect_filled(rect, 12.0, p.line); }
    else if r.hovered() { painter.rect_filled(rect, 12.0, if on_item { p.line } else { p.hover }); }
}

/// The pose of one app icon this frame from every running effect (see ui/motion.rs); keeps the
/// effect bookkeeping in `st` and asks for the next frame while anything moves.
#[allow(clippy::too_many_arguments)]
fn icon_pose(mo: &crate::config::Motion, st: &mut State, key: &str, hovered: bool, flashing: bool, wins: usize, pinned: bool, now: f64) -> super::motion::Pose {
    use super::motion as m;
    let mut pose = m::Pose::REST;
    let mut busy = false;
    // mouse-over: entering starts one play set; it always plays out, resting never replays it
    match st.hover_fx.get_mut(key) {
        Some(e) => { e.1 = hovered; }
        None if hovered => { st.hover_fx.insert(key.to_string(), (now, true)); }
        None => {}
    }
    if let Some(&(t0, held)) = st.hover_fx.get(key) {
        match m::event_pose(&mo.mouseover, m::MOUSEOVER_JUMP, 0.0, now - t0) {
            Some(q) => { pose = pose.combine(q); busy = true; }
            None if !held => { st.hover_fx.remove(key); }
            None => {}
        }
    }
    let mut event = |map: &mut std::collections::HashMap<String, f64>, a: &crate::config::EventAnim, jump: f32, pause: f64| {
        if let Some(&t0) = map.get(key) {
            match m::event_pose(a, jump, pause, now - t0) { Some(q) => { pose = pose.combine(q); busy = true; } None => { map.remove(key); } }
        }
    };
    event(&mut st.bounce, &mo.launch, m::LAUNCH_JUMP, 0.0);
    event(&mut st.restore, &mo.restore, m::RESTORE_JUMP, 0.0);
    if flashing { st.attention.entry(key.to_string()).or_insert(now); } else { st.attention.remove(key); }
    if let Some(&t0) = st.attention.get(key) && let Some(q) = m::event_pose(&mo.attention, m::ATTENTION_JUMP, m::ATTENTION_PAUSE, now - t0) { pose = pose.combine(q); busy = true; }
    let a_s = m::appear_s(&mo.appear);
    if let Some(&t0) = st.appear.get(key) {
        if a_s > 0.0 && now - t0 < a_s { pose = pose.combine(m::appear_pose(&mo.appear, ((now - t0) / a_s) as f32)); busy = true; } else { st.appear.remove(key); }
    }
    let v_s = m::vanish_s(&mo.vanish);
    if let Some(&t0) = st.pin_close.get(key) {
        if pinned && wins == 0 && v_s > 0.0 && now - t0 < v_s { pose = pose.combine(m::pinned_close_pose(&mo.vanish, ((now - t0) / v_s) as f32)); busy = true; } else { st.pin_close.remove(key); }
    }
    if busy { REPAINT.with(|r| r.set(true)); }
    pose
}

thread_local! { static REPAINT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// An app icon (or its initial while the icon loads), turned by `angle_deg` and faded to `opacity`.
fn paint_icon(p: &egui::Painter, tex: Option<TextureId>, r: Rect, angle_deg: f32, opacity: f32, name: &str, icon: f32) {
    if REPAINT.with(|c| c.replace(false)) { p.ctx().request_repaint(); }
    if opacity <= 0.0 || r.width() <= 0.0 || r.height() <= 0.0 { return; }
    let tint = Color32::WHITE.gamma_multiply(opacity.clamp(0.0, 1.0));
    match tex {
        Some(t) => {
            let mut mesh = egui::Mesh::with_texture(t);
            mesh.add_rect_with_uv(r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
            if angle_deg != 0.0 { mesh.rotate(egui::emath::Rot2::from_angle(angle_deg.to_radians()), r.center()); }
            p.add(egui::Shape::mesh(mesh));
        }
        None if !name.is_empty() => {
            // placeholder until the loader delivers: the app's initial in a tile
            let pl = pal();
            p.rect_filled(r, r.width() * 0.28, pl.hover.gamma_multiply(opacity));
            let ch = name.chars().next().unwrap_or('?').to_uppercase().to_string();
            p.text(r.center(), Align2::CENTER_CENTER, ch, FontId::proportional(icon * 0.55 * r.width() / icon.max(1.0)), pl.text.gamma_multiply(opacity));
        }
        None => {}
    }
}
