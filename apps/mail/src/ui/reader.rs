//! Reading pane: the conversation as One UI cards (older messages collapsed), safe HTML rendering
//! (blocks from `mail::html`, only visible blocks are laid out), remote images off by default,
//! attachments with "Open in Cosmos Gallery / Photo", "Show in Cosmos Files" and "Share", and the
//! floating Reply / Reply all / Forward bar.

use std::collections::HashMap;
use std::path::PathBuf;

use egui::{RichText, Sense, Stroke, Ui, vec2};

use super::*;
use crate::app::{App, RemoteImages};
use crate::mail::html::{Block, Doc, Kind, Span};
use crate::mail::mime::{self, Body};
use crate::mail::store::{Db, Msg};
use crate::mail::util;

pub struct Rendered {
    pub body: Body,
    pub doc: Doc,
    heights: Vec<Option<f32>>,
    width: f32,
}

pub struct OpenMsg {
    pub msg: Msg,
    pub expanded: bool,
    pub body: Option<Rendered>,
    pub loading: bool,
    pub error: Option<String>,
    pub show_quote: bool,
    pub images_on: bool,
    pub details: bool,
}

pub enum Img { Loading, Ready(egui::TextureHandle, [f32; 2]), Failed }

pub struct Open {
    pub key: String,
    /// The mails its row in the list stood for; `msgs` also has the ones from other folders.
    pub ids: Vec<i64>,
    pub msgs: Vec<OpenMsg>,
    pub images: HashMap<String, Img>,
}

fn render(raw: &[u8]) -> Rendered {
    let body = mime::parse_body(raw);
    let doc = match (&body.html, &body.text) {
        (Some(h), _) => crate::mail::html::parse(h),
        (None, Some(t)) => crate::mail::html::from_text(t),
        _ => Doc::default(),
    };
    let n = doc.blocks.len();
    Rendered { body, doc, heights: vec![None; n], width: 0.0 }
}

impl Open {
    pub fn new(key: String, ids: Vec<i64>, msgs: Vec<Msg>, app: &mut App) -> Open {
        let n = msgs.len();
        let trusted = |m: &Msg| app.s.trusted_senders.contains(&m.from_addr.to_lowercase());
        let mut out: Vec<OpenMsg> = msgs.into_iter().enumerate().map(|(i, m)| OpenMsg {
            expanded: i + 1 == n || !m.seen,
            images_on: !app.metered && (app.s.remote_images == RemoteImages::Always || (app.s.remote_images == RemoteImages::Ask && trusted(&m))),
            msg: m, body: None, loading: false, error: None, show_quote: false, details: false,
        }).collect();
        for m in out.iter_mut().filter(|m| m.expanded) { load(m, app); }
        Open { key, ids, msgs: out, images: HashMap::new() }
    }

    /// The engine stored a body we were waiting for.
    pub fn body_ready(&mut self, id: i64, db: &Db) {
        if let Some(m) = self.msgs.iter_mut().find(|m| m.msg.id == id)
            && let Some(raw) = db.body(id) {
                m.body = Some(render(&raw));
                m.loading = false;
            }
    }

    pub fn body_failed(&mut self, id: i64, err: String) {
        if let Some(m) = self.msgs.iter_mut().find(|m| m.msg.id == id) { m.loading = false; m.error = Some(err); }
    }

    /// Flags changed in the cache (read, flagged): refresh what the cards show.
    pub fn refresh_meta(&mut self, db: &Db) {
        for m in &mut self.msgs { if let Some(n) = db.msg(m.msg.id) { m.msg = n; } }
    }
}

/// Load the body from the cache, or ask the engine (interactive connection) for it.
fn load(m: &mut OpenMsg, app: &mut App) {
    if m.body.is_some() || m.loading { return; }
    match app.db.body(m.msg.id) {
        Some(raw) => m.body = Some(render(&raw)),
        None => { m.loading = true; m.error = None; app.engine.fetch_body(&m.msg.account, m.msg.id); }
    }
}

pub fn ui(ui: &mut Ui, app: &mut App) {
    // finished image decodes → textures
    while let Ok(d) = app.images.rx.try_recv() {
        let Some(o) = &mut app.open else { continue };
        let img = match d.result {
            Ok((w, h, px)) => {
                let t = ui.ctx().load_texture(&d.key, egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &px), egui::TextureOptions::LINEAR);
                Img::Ready(t, [w as f32, h as f32])
            }
            Err(_) => Img::Failed,
        };
        o.images.insert(d.key, img);
    }
    let Some(open) = &app.open else { return };
    let subject = open.msgs.last().map(|m| m.msg.subject.clone()).unwrap_or_default();
    let mut act: Option<&'static str> = None;
    // ---- top bar
    ui.horizontal(|ui| {
        if (app.narrow || app.compose.is_some()) && icon_button(ui, ic::BACK, "Back").clicked() { act = Some("close"); }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let more = icon_button(ui, ic::MORE, "More");
            egui::Popup::menu(&more).show(|ui| {
                one_ui_menu(ui);
                let o = app.open.as_ref().unwrap();
                let flagged = o.msgs.iter().any(|m| m.msg.flagged);
                let unread = o.msgs.iter().any(|m| !m.msg.seen);
                if ui.button(format!("{}   {}", if unread { ic::READ } else { ic::UNREAD }, if unread { "Mark as read" } else { "Mark as unread" })).clicked() { act = Some("toggle_read"); ui.close(); }
                if ui.button(format!("{}   {}", ic::FLAG, if flagged { "Remove flag" } else { "Flag" })).clicked() { act = Some("flag"); ui.close(); }
                if ui.button(format!("{}   Open in browser", ic::GLOBE)).clicked() { act = Some("browser"); ui.close(); }
                if ui.button(format!("{}   Save as .eml", ic::SAVE)).clicked() { act = Some("save_eml"); ui.close(); }
                if ui.button(format!("{}   Move to…", ic::MOVE)).clicked() { act = Some("move"); ui.close(); }
                if ui.button(format!("{}   Mark as spam", ic::SPAM)).clicked() { act = Some("spam"); ui.close(); }
                let unsub = app.open.as_ref().and_then(|o| o.msgs.last()).and_then(|m| m.body.as_ref()).and_then(|b| b.body.list_unsubscribe.clone());
                if let Some(u) = unsub.filter(|u| u.starts_with("https://"))
                    && ui.button(format!("{}   Unsubscribe (opens the sender's page)", ic::CLOSE)).clicked() { crate::sys::open_uri(&u); ui.close(); }
            });
            if icon_button(ui, ic::DELETE, "Delete").clicked() { act = Some("delete"); }
            if icon_button(ui, ic::ARCHIVE, "Archive (E)").clicked() { act = Some("archive"); }
        });
    });
    ui.add_space(8.0);
    ui.add(egui::Label::new(bold(if subject.is_empty() { "(no subject)" } else { &subject }, 22.0)).wrap());
    ui.add_space(12.0);

    let area = ui.available_rect_before_wrap();
    let mut card_act: Option<(usize, CardAct)> = None;
    egui::ScrollArea::vertical().id_salt(("reader", app.open.as_ref().map(|o| o.key.clone()))).auto_shrink([false, false]).show(ui, |ui| {
        let n = app.open.as_ref().map(|o| o.msgs.len()).unwrap_or(0);
        for i in 0..n {
            if let Some(a) = message_card(ui, app, i) { card_act = Some((i, a)); }
            ui.add_space(12.0);
        }
        ui.add_space(80.0); // room above the floating reply bar
    });
    // ---- floating reply bar
    let pos = egui::pos2(area.center().x, area.bottom() - 6.0);
    egui::Area::new(egui::Id::unique("replybar")).order(egui::Order::Foreground).fixed_pos(pos).pivot(egui::Align2::CENTER_BOTTOM).show(ui.ctx(), |ui| {
        floating_bar().show(ui, |ui| {
            ui.horizontal(|ui| {
                if bar_pill(ui, &format!("{}  Reply", ic::REPLY), TEXT).clicked() { act = Some("reply"); }
                if bar_pill(ui, &format!("{}  Reply all", ic::REPLY_ALL), TEXT).clicked() { act = Some("reply_all"); }
                if bar_pill(ui, &format!("{}  Forward", ic::FORWARD), TEXT).clicked() { act = Some("forward"); }
            });
        });
    });
    if let Some((i, a)) = card_act { card_action(app, i, a); }
    match act {
        Some("close") => app.open = None,
        Some("browser") => { let last = app.open.as_ref().map(|o| o.msgs.len() - 1).unwrap_or(0); card_action(app, last, CardAct::Browser); }
        Some("save_eml") => { let last = app.open.as_ref().map(|o| o.msgs.len() - 1).unwrap_or(0); card_action(app, last, CardAct::SaveEml); }
        Some("move") => app.move_ids = Some(app.targets()),
        Some(a) => crate::shortcuts::run(a, app),
        None => {}
    }
}

enum CardAct { Toggle, Details, Images, TrustSender, Quote, Link(String), Attach(usize, AttAct), Reply(bool), Forward, EditDraft, Browser, SaveEml, Retry }

#[derive(Clone, Copy)]
enum AttAct { Open, Save, SaveAs, Gallery, Photo, Files, Share }

fn message_card(ui: &mut Ui, app: &mut App, i: usize) -> Option<CardAct> {
    let mut out = None;
    let metered = app.metered;
    let siblings = app.siblings;
    let accounts_n = app.s.accounts.len();
    let my_addrs: Vec<String> = app.s.accounts.iter().map(|a| a.email.to_lowercase()).collect();
    let is_draft = { let o = app.open.as_ref().unwrap(); app.folder(o.msgs[i].msg.folder).is_some_and(|f| f.role == "drafts") };
    let fill = glass(bg(2), app);
    let o = app.open.as_mut().unwrap();
    let images = &mut o.images;
    let m = &mut o.msgs[i];
    egui::Frame::new().fill(fill).corner_radius(26).inner_margin(egui::Margin { left: 16, right: 16, top: 16, bottom: 16 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // header
        let head = ui.horizontal(|ui| {
            let name = if m.msg.from_name.is_empty() { m.msg.from_addr.clone() } else { m.msg.from_name.clone() };
            avatar(ui, &name, 40.0, false);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(bold(&name, 15.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if m.expanded {
                            ui.menu_button(RichText::new(ic::MORE).size(14.0), |ui| {
                                one_ui_menu(ui);
                                if ui.button(format!("{}   Reply", ic::REPLY)).clicked() { out = Some(CardAct::Reply(false)); ui.close(); }
                                if ui.button(format!("{}   Reply all", ic::REPLY_ALL)).clicked() { out = Some(CardAct::Reply(true)); ui.close(); }
                                if ui.button(format!("{}   Forward", ic::FORWARD)).clicked() { out = Some(CardAct::Forward); ui.close(); }
                            });
                        }
                        ui.label(RichText::new(util::short_date(m.msg.date)).size(12.0).color(MUTED));
                        if m.msg.flagged { ui.label(RichText::new(ic::FLAG).size(13.0).color(FLAG_COLOR)); }
                    });
                });
                if m.expanded {
                    let to = mime::parse_addresses(&m.msg.to);
                    let to_s: Vec<String> = to.iter().map(|(n, a)| if my_addrs.contains(&a.to_lowercase()) { "me".to_string() } else if n.is_empty() { a.clone() } else { n.split_whitespace().next().unwrap_or(n).to_string() }).collect();
                    let cc_n = mime::parse_addresses(&m.msg.cc).len();
                    let line = format!("to {}{}  {}", to_s.join(", "), if cc_n > 0 { format!(" +{cc_n} cc") } else { String::new() }, if m.details { ic::UP } else { ic::DOWN });
                    if ui.add(egui::Label::new(RichText::new(line).size(12.5).color(MUTED)).sense(Sense::click())).clicked() { out = Some(CardAct::Details); }
                } else {
                    let snip = if m.msg.snippet.is_empty() { "…".to_string() } else { m.msg.snippet.clone() };
                    ui.add(egui::Label::new(RichText::new(snip).size(12.5).color(MUTED)).truncate());
                }
            });
        });
        if head.response.interact(Sense::click()).clicked() && out.is_none() { out = Some(CardAct::Toggle); }
        if !m.expanded { return; }
        if m.details {
            ui.add_space(6.0);
            egui::Frame::new().fill(bg(3)).corner_radius(16).inner_margin(12).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let row = |ui: &mut Ui, k: &str, v: &str| { if !v.is_empty() { ui.horizontal_wrapped(|ui| { ui.label(RichText::new(k).size(12.5).color(MUTED)); ui.label(RichText::new(v).size(12.5)); }); } };
                row(ui, "From", &format!("{} <{}>", m.msg.from_name, m.msg.from_addr));
                row(ui, "To", &m.msg.to);
                row(ui, "Cc", &m.msg.cc);
                row(ui, "Date", &util::long_date(m.msg.date));
                row(ui, "Size", &util::size_label(m.msg.size as u64));
                if accounts_n > 1 { row(ui, "Account", &m.msg.account); }
            });
        }
        ui.add_space(12.0);
        if is_draft && accent_pill(ui, &format!("{}  Edit draft", ic::PEN)).clicked() { out = Some(CardAct::EditDraft); }
        let Some(r) = &mut m.body else {
            if let Some(e) = &m.error {
                ui.label(RichText::new(e).color(DANGER));
                if chip(ui, "Try again", false).clicked() { out = Some(CardAct::Retry); }
            } else {
                ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new(if metered { "Downloading this message (phone data)…" } else { "Downloading…" }).color(MUTED)); });
            }
            return;
        };
        // remote-images banner
        if r.doc.remote_images > 0 && !m.images_on {
            egui::Frame::new().fill(pal().accent_bg).corner_radius(16).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{}  {}", ic::SHIELD, if metered { "Images are off on phone data." } else { "Images are hidden to protect your privacy." })).size(12.5).color(accent_text()));
                    if chip(ui, "Show images", false).clicked() { out = Some(CardAct::Images); }
                    if !metered && chip(ui, "Always from this sender", false).clicked() { out = Some(CardAct::TrustSender); }
                });
            });
            ui.add_space(8.0);
        }
        // body
        let width = ui.available_width();
        if (r.width - width).abs() > 1.0 { r.width = width; r.heights.iter_mut().for_each(|h| *h = None); }
        let clip = ui.clip_rect();
        let end = if m.show_quote { r.doc.blocks.len() } else { r.doc.quote_start.unwrap_or(r.doc.blocks.len()) };
        let msgid = m.msg.id;
        for bi in 0..end {
            let top = ui.cursor().top();
            if let Some(h) = r.heights[bi]
                && (top + h < clip.top() - 200.0 || top > clip.bottom() + 200.0) { ui.add_space(h); continue; }
            if let Some(a) = block(ui, &r.doc.blocks[bi], &r.doc.links, &r.body, images, m.images_on, msgid) { out = Some(a); }
            r.heights[bi] = Some(ui.cursor().top() - top);
        }
        if r.doc.quote_start.is_some() {
            ui.add_space(4.0);
            if chip(ui, if m.show_quote { "Hide quoted text" } else { "•••  Show quoted text" }, false).clicked() { out = Some(CardAct::Quote); }
        }
        // attachments
        let atts: Vec<(usize, &mime::Attachment)> = r.body.attachments.iter().enumerate().filter(|(_, a)| !a.inline).collect();
        if !atts.is_empty() {
            ui.add_space(16.0);
            ui.label(RichText::new(format!("{}  {} attachment{}", ic::ATTACH, atts.len(), if atts.len() == 1 { "" } else { "s" })).size(13.0).color(MUTED));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for (idx, a) in atts {
                    let key = format!("att:{msgid}:{idx}");
                    let tile = if a.is_image() && a.size < 30_000_000 {
                        let st = images.entry(key.clone()).or_insert_with(|| { IMG_REQ.with(|q| q.borrow_mut().push((key.clone(), a.data.clone()))); Img::Loading });
                        match st {
                            Img::Ready(t, s) => {
                                let sz = egui::vec2(120.0, 120.0 * (s[1] / s[0]).clamp(0.5, 1.5));
                                Some(ui.add(egui::Image::new((t.id(), sz)).corner_radius(16).sense(Sense::click())))
                            }
                            _ => None,
                        }
                    } else { None };
                    let resp = match tile {
                        Some(r) => r.on_hover_text(format!("{} · {}", a.name, util::size_label(a.size as u64))),
                        None => {
                            let icon = if a.is_image() { ic::PHOTO } else if a.is_video() { ic::VIDEO } else { ic::ATTACH };
                            ui.add(egui::Button::new(RichText::new(format!("{icon}  {}  ·  {}", a.name, util::size_label(a.size as u64))).size(13.0)).fill(bg(3)).corner_radius(PILL).min_size(vec2(0.0, 40.0)).truncate()).on_hover_text(&a.name)
                        }
                    };
                    let (img, vid) = (a.is_image(), a.is_video());
                    egui::Popup::menu(&resp).show(|ui| {
                        one_ui_menu(ui);
                        let mut pick = |ui: &mut Ui, label: String, act: AttAct| if ui.button(label).clicked() { out = Some(CardAct::Attach(idx, act)); ui.close(); };
                        pick(ui, format!("{}   Open", ic::OPEN), AttAct::Open);
                        pick(ui, format!("{}   Save to Downloads", ic::SAVE), AttAct::Save);
                        pick(ui, format!("{}   Save as…", ic::SAVE), AttAct::SaveAs);
                        if (img || vid) && siblings.gallery { pick(ui, format!("{}   Open in Cosmos Gallery", ic::PHOTO), AttAct::Gallery); }
                        if img && siblings.photo { pick(ui, format!("{}   Edit in Cosmos Photo", ic::EDIT), AttAct::Photo); }
                        pick(ui, format!("{}   Show in {}", ic::FOLDER, if siblings.files { "Cosmos Files" } else { "Explorer" }), AttAct::Files);
                        if siblings.share { pick(ui, format!("{}   Share with Cosmos Share", ic::SHARE), AttAct::Share); }
                    });
                }
            });
        }
    });
    // queued image decodes (requested while the card borrowed the state)
    let reqs: Vec<(String, Vec<u8>)> = IMG_REQ.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for (k, b) in reqs { app.images.request(k, crate::images::Src::Bytes(b)); }
    let urls: Vec<(String, String)> = URL_REQ.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for (k, u) in urls { app.images.request(k, crate::images::Src::Url(u)); }
    out
}

// Decode requests collected while a card holds a borrow of the open conversation; sent afterwards.
thread_local! {
    static IMG_REQ: std::cell::RefCell<Vec<(String, Vec<u8>)>> = const { std::cell::RefCell::new(Vec::new()) };
    static URL_REQ: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn text_job(spans: &[Span], size: f32, mono_all: bool) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for s in spans {
        let family = if s.bold { egui::FontFamily::Name("bold".into()) } else if s.mono || mono_all { egui::FontFamily::Monospace } else { egui::FontFamily::Proportional };
        let color = if s.link.is_some() { accent_text() } else { TEXT };
        let mut f = egui::TextFormat { font_id: egui::FontId::new(if s.mono || mono_all { size - 1.5 } else { size }, family), color, italics: s.italic, line_height: Some(size * 1.45), ..Default::default() };
        if s.underline || s.link.is_some() { f.underline = Stroke::new(1.0, color.gamma_multiply(0.6)); }
        if s.strike { f.strikethrough = Stroke::new(1.0, color); }
        job.append(&s.text, 0.0, f);
    }
    job.wrap.max_width = f32::INFINITY;
    job
}

fn block(ui: &mut Ui, b: &Block, links: &[String], body: &Body, images: &mut HashMap<String, Img>, images_on: bool, msgid: i64) -> Option<CardAct> {
    let mut out = None;
    let quote = b.quote();
    let draw = |ui: &mut Ui, out: &mut Option<CardAct>, images: &mut HashMap<String, Img>| match b {
        Block::Rule => { ui.add_space(6.0); ui.separator(); ui.add_space(6.0); }
        Block::Text { kind, spans, .. } => {
            if spans.is_empty() { ui.add_space(8.0); return; }
            let (size, indent, marker) = match kind {
                Kind::Heading(1) => (22.0, 0.0, None), Kind::Heading(2) => (19.0, 0.0, None), Kind::Heading(_) => (16.5, 0.0, None),
                Kind::Item { depth, marker } => (15.0, 18.0 * (*depth as f32 - 1.0) + 4.0, Some(marker.clone())),
                _ => (15.0, 0.0, None),
            };
            let pre = matches!(kind, Kind::Pre);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if indent > 0.0 { ui.add_space(indent); }
                if let Some(m) = marker { ui.label(RichText::new(format!("{m}  ")).size(size).color(accent_text())); }
                // runs of spans: links are separate clickable labels, everything else one galley
                let mut start = 0;
                while start < spans.len() {
                    let link = spans[start].link;
                    let mut end = start + 1;
                    while end < spans.len() && spans[end].link == link && (link.is_some() || spans[end].link.is_none()) { end += 1; }
                    let job = text_job(&spans[start..end], size, pre);
                    match link {
                        Some(li) => {
                            let url = links.get(li).cloned().unwrap_or_default();
                            let r = ui.add(egui::Label::new(job).sense(Sense::click())).on_hover_text(&url);
                            if r.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
                            if r.clicked() { *out = Some(CardAct::Link(url)); }
                        }
                        None => { ui.add(egui::Label::new(job).wrap()); }
                    }
                    start = end;
                }
            });
            ui.add_space(if matches!(kind, Kind::Heading(_)) { 8.0 } else { 6.0 });
        }
        Block::Image { src, alt, width, height, link, .. } => {
            let cid = src.strip_prefix("cid:");
            let allowed = cid.is_some() || src.starts_with("data:") || images_on;
            if !allowed {
                if !alt.is_empty() { ui.label(RichText::new(format!("{}  {alt}", ic::PHOTO)).size(12.0).color(MUTED)); }
                return;
            }
            let key = match cid { Some(c) => format!("cid:{msgid}:{c}"), None => format!("url:{src}") };
            if !images.contains_key(&key) {
                images.insert(key.clone(), Img::Loading);
                match cid {
                    Some(c) => if let Some(a) = body.attachments.iter().find(|a| a.cid.as_deref() == Some(c)) { IMG_REQ.with(|q| q.borrow_mut().push((key.clone(), a.data.clone()))); } else { images.insert(key.clone(), Img::Failed); },
                    None => URL_REQ.with(|q| q.borrow_mut().push((key.clone(), src.clone()))),
                }
            }
            let maxw = ui.available_width();
            match images.get(&key) {
                Some(Img::Ready(t, s)) => {
                    let w = width.unwrap_or(s[0]).min(s[0]).min(maxw);
                    let h = w * s[1] / s[0];
                    let r = ui.add(egui::Image::new((t.id(), vec2(w, h))).corner_radius(6).sense(Sense::click()));
                    if let Some(l) = link.and_then(|l| links.get(l)) {
                        let r = r.on_hover_text(l);
                        if r.clicked() { *out = Some(CardAct::Link(l.clone())); }
                    }
                }
                Some(Img::Loading) => {
                    let h = height.unwrap_or(48.0).min(240.0);
                    let w = width.unwrap_or(maxw).min(maxw);
                    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                    ui.painter().rect_filled(r, 6.0, bg(3));
                }
                _ => { if !alt.is_empty() { ui.label(RichText::new(format!("{}  {alt}", ic::PHOTO)).size(12.0).color(MUTED)); } }
            }
        }
    };
    if quote == 0 {
        draw(ui, &mut out, images);
    } else {
        let r = egui::Frame::new().inner_margin(egui::Margin { left: 14 * quote.min(4) as i8, ..Default::default() }).show(ui, |ui| draw(ui, &mut out, images));
        let rect = r.response.rect;
        for q in 0..quote.min(4) {
            let x = rect.left() + 4.0 + 14.0 * q as f32;
            ui.painter().vline(x, rect.y_range(), Stroke::new(2.5, accent().gamma_multiply(0.45)));
        }
    }
    out
}

fn card_action(app: &mut App, i: usize, a: CardAct) {
    let Some(o) = &mut app.open else { return };
    let Some(m) = o.msgs.get_mut(i) else { return };
    match a {
        CardAct::Toggle => {
            m.expanded = !m.expanded;
            if m.expanded { let mut mm = std::mem::replace(m, placeholder()); load(&mut mm, app); app.open.as_mut().unwrap().msgs[i] = mm; }
        }
        CardAct::Retry => { m.error = None; let mut mm = std::mem::replace(m, placeholder()); load(&mut mm, app); app.open.as_mut().unwrap().msgs[i] = mm; }
        CardAct::Details => m.details = !m.details,
        CardAct::Quote => m.show_quote = !m.show_quote,
        CardAct::Images => m.images_on = true,
        CardAct::TrustSender => {
            m.images_on = true;
            let s = m.msg.from_addr.to_lowercase();
            app.s.trusted_senders.insert(s);
            app.save_settings();
        }
        CardAct::Link(url) => open_link(app, &url),
        CardAct::Attach(idx, act) => attachment(app, i, idx, act),
        CardAct::Reply(all) => {
            let c = super::compose::Compose::reply(app, i, all);
            app.new_compose(c);
        }
        CardAct::Forward => super::compose::Compose::start_forward(app, i),
        CardAct::EditDraft => {
            let msg = m.msg.clone();
            let Some(raw) = app.db.body(msg.id) else { app.toast("The draft is still downloading. Try again in a moment."); return };
            let path = app.folder(msg.folder).map(|f| f.path.clone()).unwrap_or_default();
            match super::compose::Compose::from_raw(&msg.account, &raw, Some((path, msg.uid, msg.id))) { Ok(c) => app.new_compose(c), Err(e) => app.toast(e) }
        }
        CardAct::Browser => open_in_browser(app, i),
        CardAct::SaveEml => {
            let msg = m.msg.clone();
            let Some(raw) = app.db.body(msg.id) else { app.toast("The message isn't downloaded yet."); return };
            let name = format!("{}.eml", mime::sanitize_filename(if msg.subject.is_empty() { "message" } else { &msg.subject }));
            if let Some(p) = crate::sys::save_dialog(&name) {
                match std::fs::write(&p, raw) { Ok(()) => app.toast_action("Saved", "Show", crate::app::ToastAction::Reveal(p)), Err(e) => app.toast(format!("Couldn't save: {e}")) }
            }
        }
    }
}

fn placeholder() -> OpenMsg {
    OpenMsg { msg: Msg::default(), expanded: false, body: None, loading: false, error: None, show_quote: false, images_on: false, details: false }
}

fn open_link(app: &mut App, url: &str) {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("mailto:") { app.handle_args(&[url.to_string()]); return; }
    if lower.starts_with("https://") || lower.starts_with("http://") { crate::sys::open_uri(url); return; }
    app.toast("Cosmos Mail only opens web and e-mail links.");
}

/// Write an attachment to disk: a private temp folder for "open"-style actions, Downloads for saving.
fn write_attachment(app: &App, i: usize, idx: usize, to_downloads: bool) -> Option<PathBuf> {
    let o = app.open.as_ref()?;
    let m = o.msgs.get(i)?;
    let a = m.body.as_ref()?.body.attachments.get(idx)?;
    let dir = if to_downloads { crate::sys::downloads_dir() } else { crate::sys::temp_dir().join(m.msg.id.to_string()).join(idx.to_string()) };
    let _ = std::fs::create_dir_all(&dir);
    let p = if to_downloads { crate::sys::unique_path(&dir, &a.name) } else { dir.join(&a.name) };
    std::fs::write(&p, &a.data).ok()?;
    crate::sys::mark_from_internet(&p);
    Some(p)
}

fn attachment(app: &mut App, i: usize, idx: usize, act: AttAct) {
    let downloads = matches!(act, AttAct::Save | AttAct::Files);
    if let AttAct::SaveAs = act {
        let name = app.open.as_ref().and_then(|o| o.msgs.get(i)).and_then(|m| m.body.as_ref()).and_then(|b| b.body.attachments.get(idx)).map(|a| a.name.clone()).unwrap_or_default();
        let Some(dest) = crate::sys::save_dialog(&name) else { return };
        let data = app.open.as_ref().and_then(|o| o.msgs.get(i)).and_then(|m| m.body.as_ref()).and_then(|b| b.body.attachments.get(idx)).map(|a| a.data.clone()).unwrap_or_default();
        match std::fs::write(&dest, data) { Ok(()) => { crate::sys::mark_from_internet(&dest); app.toast_action(format!("Saved {name}"), "Show", crate::app::ToastAction::Reveal(dest)) } Err(e) => app.toast(format!("Couldn't save: {e}")) }
        return;
    }
    let Some(p) = write_attachment(app, i, idx, downloads) else { app.toast("Couldn't write the attachment."); return };
    let arg = vec![p.as_os_str().to_owned()];
    let r = match act {
        AttAct::Open => { crate::sys::open_path(&p); Ok(()) }
        AttAct::Save => { app.toast_action(format!("Saved to Downloads: {}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), "Show", crate::app::ToastAction::Reveal(p.clone())); Ok(()) }
        AttAct::Gallery => crate::sys::launch("GalaxyGallery", "Cosmos Gallery", &arg),
        AttAct::Photo => crate::sys::launch("GalaxyPhoto", "Cosmos Photo", &arg),
        AttAct::Files => { crate::sys::reveal(&p); Ok(()) }
        AttAct::Share => crate::sys::launch("GalaxyShare", "Cosmos Share", &[std::ffi::OsString::from("--send"), p.as_os_str().to_owned()]),
        AttAct::SaveAs => Ok(()),
    };
    if let Err(e) = r { app.toast(e); }
}

/// "Open in browser" for complex newsletters: the HTML goes to a temp file with inline images
/// written next to it; the browser then decides about remote content, but runs no scripts from the mail.
fn open_in_browser(app: &mut App, i: usize) {
    let Some(m) = app.open.as_ref().and_then(|o| o.msgs.get(i)) else { return };
    let Some(r) = &m.body else { app.toast("The message isn't downloaded yet."); return };
    let dir = crate::sys::temp_dir().join(format!("view{}", m.msg.id));
    let _ = std::fs::create_dir_all(&dir);
    let mut html = match (&r.body.html, &r.body.text) {
        (Some(h), _) => h.clone(),
        (None, Some(t)) => format!("<pre style=\"white-space:pre-wrap;font:15px Segoe UI\">{}</pre>", t.replace('&', "&amp;").replace('<', "&lt;")),
        _ => String::new(),
    };
    // longest ids first: "cid:image1" is also the start of "cid:image10"
    let mut cids: Vec<(usize, &str, &mime::Attachment)> = r.body.attachments.iter().enumerate().filter_map(|(k, a)| Some((k, a.cid.as_deref().filter(|c| !c.is_empty())?, a))).collect();
    cids.sort_by_key(|x| std::cmp::Reverse(x.1.len()));
    for (k, cid, a) in cids {
        // (a plain name: "%" or "#" in the original one would mean something else in a link)
        let ext: String = a.name.rsplit_once('.').map_or("bin", |x| x.1).chars().filter(char::is_ascii_alphanumeric).take(5).collect();
        let name = format!("{k}.{ext}");
        if std::fs::write(dir.join(&name), &a.data).is_ok() { html = html.replace(&format!("cid:{cid}"), &name); }
    }
    let page = format!("<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'; frame-src 'none'\"><title>{}</title>{html}", m.msg.subject.replace('<', "&lt;"));
    let p = dir.join("message.html");
    match std::fs::write(&p, page) { Ok(()) => crate::sys::open_path(&p), Err(e) => app.toast(format!("Couldn't open it: {e}")) }
}
