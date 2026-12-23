//! Writing mail: new, reply, reply all, forward; attachments from the Android picker;
//! "Continue on laptop" hands the draft to Cosmos Mail on the laptop through Cosmos Link.

use std::sync::Arc;

use egui::{pos2, vec2, CornerRadius, Rect, RichText, Sense, Ui};
use galaxykit::icons::{self, Icon};
use galaxykit::text::{self, Kind};
use galaxykit::theme::*;
use galaxykit::widgets::*;
use galaxykit::Kit;
use mailengine::account::Account;
use mailengine::mime;
use mailengine::store::Head;
use mailengine::util;

use crate::reader::Parsed;
use crate::worker::Outgoing;

#[derive(Clone)]
pub struct PickedFile {
    /// Content URI from the picker; empty for an attachment of a forwarded message.
    pub uri: String,
    pub name: String,
    pub size: u64,
    pub mime: String,
    /// The bytes themselves (forwarded attachments).
    pub data: Option<Arc<Vec<u8>>>,
}

pub struct Compose {
    pub id: u64,
    pub acct: usize,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub show_cc: bool,
    pub subject: String,
    pub body: String,
    pub atts: Vec<PickedFile>,
    pub in_reply_to: Option<String>,
    pub refs: Vec<String>,
    /// The message this answers (account id, folder, uid): marked as answered once sent.
    pub reply: Option<(String, String, u32)>,
    pub sending: bool,
    pub title: &'static str,
}

pub enum Act { None, Back, Send, Laptop, Attach, PickAccount(egui::Pos2) }

impl Compose {
    pub fn new(acct: usize, a: Option<&Account>) -> Compose {
        let sig = a.map(|a| a.signature.trim().to_string()).filter(|s| !s.is_empty()).map(|s| format!("\n\n-- \n{s}")).unwrap_or_default();
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Compose { id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed), acct, to: String::new(), cc: String::new(), bcc: String::new(), show_cc: false, subject: String::new(), body: sig,
                  atts: Vec::new(), in_reply_to: None, refs: Vec::new(), reply: None, sending: false, title: "New message" }
    }

    /// Reply / reply all / forward of an open message.
    pub fn respond(acct: usize, a: &Account, folder: &str, h: &Head, p: &Parsed, kind: &str) -> Compose {
        let mut c = Compose::new(acct, Some(a));
        let who = if h.from_name.is_empty() { h.from_addr.clone() } else { h.from_name.clone() };
        let quoted: String = p.text.lines().map(|l| format!("> {l}\n")).collect();
        let header = format!("On {}, {who} wrote:\n", util::quote_date(h.date));
        let fmt = |v: &[(String, String)]| mime::format_addresses(v);
        let me = a.email.to_ascii_lowercase();
        match kind {
            "forward" => {
                c.title = "Forward";
                c.subject = mime::prefixed_subject("Fwd:", &h.subject);
                c.body = format!("{}\n\n---------- Forwarded message ----------\nFrom: {who} <{}>\nDate: {}\nSubject: {}\nTo: {}\n\n{}", c.body.trim_end(), h.from_addr,
                                 util::long_date(h.date), h.subject, p.to, p.text);
                c.atts = p.atts.iter().map(|a| PickedFile { uri: String::new(), name: a.name.clone(), size: a.size as u64, mime: a.ctype.clone(), data: Some(a.data.clone()) }).collect();
            }
            _ => {
                c.title = if kind == "all" { "Reply all" } else { "Reply" };
                c.subject = mime::prefixed_subject("Re:", &h.subject);
                let to = if p.reply_to.is_empty() { vec![(h.from_name.clone(), h.from_addr.clone())] } else { p.reply_to.clone() };
                c.to = fmt(&to);
                if kind == "all" {
                    let cc: Vec<(String, String)> = p.to_list.iter().chain(&p.cc_list)
                        .filter(|x| x.1.to_ascii_lowercase() != me && !to.iter().any(|t| t.1.eq_ignore_ascii_case(&x.1))).cloned().collect();
                    c.cc = fmt(&cc);
                    c.show_cc = !cc.is_empty();
                }
                c.body = format!("\n{}\n\n{header}{quoted}", c.body.trim_end());
                c.in_reply_to = (!h.msgid.is_empty()).then(|| h.msgid.clone());
                c.refs = p.refs.clone();
                if !h.msgid.is_empty() { c.refs.push(h.msgid.clone()); }
                c.reply = Some((a.id.clone(), folder.to_string(), h.uid));
            }
        }
        c
    }

    pub fn from_mailto(acct: usize, a: Option<&Account>, url: &str) -> Compose {
        let mut c = Compose::new(acct, a);
        if let Some(m) = mime::parse_mailto(url) {
            c.to = m.to; c.cc = m.cc; c.bcc = m.bcc; c.subject = m.subject;
            c.show_cc = !c.cc.is_empty() || !c.bcc.is_empty();
            if !m.body.is_empty() { c.body = format!("{}{}", m.body, c.body); }
        }
        c
    }

    pub fn has_content(&self) -> bool {
        !self.to.trim().is_empty() || !self.subject.trim().is_empty() || !self.atts.is_empty() || self.body.trim().lines().any(|l| l.trim() != "--")
    }

    /// Ok(outgoing) or a sentence explaining what's missing.
    pub fn outgoing(&self) -> Result<Outgoing, String> {
        let to = mime::parse_addresses(&self.to);
        let cc = mime::parse_addresses(&self.cc);
        let bcc = mime::parse_addresses(&self.bcc);
        if to.is_empty() && cc.is_empty() && bcc.is_empty() { return Err("Add at least one recipient".into()); }
        if let Some(bad) = to.iter().chain(&cc).chain(&bcc).find(|p| !mime::valid_address(&p.1)) { return Err(format!("Check the address \"{}\"", bad.1)); }
        Ok(Outgoing {
            id: self.id, to, cc, bcc, subject: self.subject.clone(), text: self.body.clone(), in_reply_to: self.in_reply_to.clone(), refs: self.refs.clone(),
            atts: self.atts.clone(),
        })
    }

    /// `galaxystudio:compose?...` for Cosmos Mail on the laptop (see galaxy-link-android/API.md).
    pub fn laptop_url(&self) -> String {
        let mut q = vec![("to", self.to.clone()), ("cc", self.cc.clone()), ("bcc", self.bcc.clone()), ("subject", self.subject.clone()), ("body", self.body.clone())];
        q.retain(|(_, v)| !v.trim().is_empty());
        for a in &self.atts { q.push(("attach", a.name.clone())); }
        let qs: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", util::pct(v))).collect();
        format!("galaxystudio:compose?{}", qs.join("&"))
    }

    pub fn ui(&mut self, ui: &mut Ui, kit: &mut Kit, accounts: &[Account], laptop: bool) -> Act {
        let mut act = Act::None;
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Close, 44.0).clicked() { act = Act::Back; }
            ui.label(RichText::new(self.title).size(24.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(96.0, 44.0), Sense::click());
                let fill = if self.sending { INNER } else if resp.is_pointer_button_down_on() { ACCENT.gamma_multiply(0.8) } else { ACCENT };
                ui.painter().rect_filled(r, CornerRadius::same(22), fill);
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, if self.sending { "Sending…" } else { "Send" }, egui::FontId::proportional(16.5), egui::Color32::WHITE);
                if resp.clicked() && !self.sending { act = Act::Send; }
            });
        });
        ui.add_space(8.0);
        let from = accounts.get(self.acct).map(|a| a.label()).unwrap_or_default();
        if accounts.len() > 1 {
            let r = nav_row(ui, Icon::Person, "From", &from);
            if r.clicked() { act = Act::PickAccount(r.rect.left_bottom()); }
        } else {
            ui.label(RichText::new(format!("From  {from}")).color(MUTED).size(14.5));
            ui.add_space(4.0);
        }
        let to = text::field(ui, &mut kit.text, "c_to", &mut self.to, Kind::Email, "To", "next");
        if to.action.is_some() { kit.text.focus(if self.show_cc { "c_cc" } else { "c_subject" }); }
        if self.show_cc {
            if text::field(ui, &mut kit.text, "c_cc", &mut self.cc, Kind::Email, "Cc", "next").action.is_some() { kit.text.focus("c_bcc"); }
            if text::field(ui, &mut kit.text, "c_bcc", &mut self.bcc, Kind::Email, "Bcc", "next").action.is_some() { kit.text.focus("c_subject"); }
        } else if ui.add(egui::Label::new(RichText::new("Add Cc / Bcc").color(ACCENT_TEXT).size(14.5)).sense(Sense::click())).clicked() {
            self.show_cc = true;
        }
        if text::field(ui, &mut kit.text, "c_subject", &mut self.subject, Kind::Text, "Subject", "next").action.is_some() { kit.text.focus("c_body"); }
        text::field(ui, &mut kit.text, "c_body", &mut self.body, Kind::Multiline, "Write your message", "none");
        let mut remove = None;
        for (i, a) in self.atts.iter().enumerate() {
            let w = ui.available_width();
            let (r, _) = ui.allocate_exact_size(vec2(w, 52.0), Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(R_ITEM), INNER);
            icons::paint(ui.painter(), Rect::from_min_size(pos2(r.left() + 12.0, r.center().y - 11.0), vec2(22.0, 22.0)), Icon::Attach, ACCENT_TEXT);
            text1(ui.painter(), pos2(r.left() + 44.0, r.center().y - 10.0), &format!("{} · {}", a.name, size(a.size)), 15.0, TEXT, w - 100.0);
            let x = Rect::from_min_size(pos2(r.right() - 48.0, r.top() + 4.0), vec2(44.0, 44.0));
            if ui.interact(x, ui.scope_id().with(("rm", i)), Sense::click()).clicked() { remove = Some(i); }
            icons::paint(ui.painter(), x.shrink(14.0), Icon::Close, MUTED);
        }
        if let Some(i) = remove { self.atts.remove(i); }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if flat_button(ui, "Attach files").clicked() { act = Act::Attach; }
            if laptop && flat_button(ui, "Continue on laptop").clicked() { act = Act::Laptop; }
        });
        act
    }
}
