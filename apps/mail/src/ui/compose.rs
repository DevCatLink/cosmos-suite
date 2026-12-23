//! Compose: From / To / Cc / Bcc with address suggestions, subject, a rich-text-lite editor
//! (**bold**, *italic*, lists, links, quotes — shown styled while you type, sent as text/plain + HTML),
//! attachments (drag & drop, Cosmos picker for photos/videos, the Windows dialog for any file),
//! autosaved local drafts, "Save to Drafts" on the server, and sending through the outbox (works offline).

use std::path::PathBuf;
use std::time::Instant;

use egui::{Color32, RichText, Stroke, Ui, vec2};
use serde::{Deserialize, Serialize};

use super::*;
use crate::app::App;
use crate::mail::mime::{self, Outgoing};
use crate::mail::store::Db;
use crate::mail::util;

#[derive(Serialize, Deserialize, Clone)]
pub struct Att { pub path: PathBuf, pub name: String, pub size: u64 }

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Compose {
    pub draft_id: i64,
    pub account: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub show_cc: bool,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<Att>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub reply_to_id: Option<i64>,
    /// The server copy in Drafts this message replaces: (folder path, uid, cache row id).
    pub server_draft: Option<(String, u32, i64)>,
    /// The account that copy is in ("" = `account`, in drafts saved before 0.2.5): "From" can change while writing.
    pub draft_account: String,
    /// The signature block the body started with: a message that is only its signature counts as empty.
    pub signature: String,
    #[serde(skip)] pub picker: Option<crate::picker::Picker>,
    #[serde(skip)] dirty: bool,
    #[serde(skip)] saved_at: Option<Instant>,
    #[serde(skip)] no_subject_ok: bool,
    #[serde(skip)] focus_to: bool,
    #[serde(skip)] link_dialog: Option<(String, String)>,
}

/// Total attachment size most providers accept.
const MAX_TOTAL: u64 = 25 * 1024 * 1024;

/// Files unpacked from forwarded mail and reopened drafts. Not in the temp folder: that one is emptied
/// at every start, and an autosaved draft would come back without its attachments.
fn files_dir() -> PathBuf { crate::mail::data_dir().join("Compose") }

/// Write a message's attachments to a folder of their own; equal names ("image.png" twice) get separate files.
fn unpack_attachments(b: &mime::Body) -> Result<Vec<Att>, String> {
    let dir = files_dir().join(util::rand_id(8));
    let mut out = Vec::new();
    for a in b.attachments.iter().filter(|a| !a.inline) {
        let p = crate::sys::unique_path(&dir, &a.name);
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&p, &a.data)).map_err(|e| format!("Couldn't unpack {}: {e}", a.name))?;
        out.push(Att { name: a.name.clone(), size: a.data.len() as u64, path: p });
    }
    Ok(out)
}

/// At start: remove unpacked files that no unsent message uses any more.
fn clear_unused_files(app: &App) {
    let Ok(dirs) = std::fs::read_dir(files_dir()) else { return };
    let mut used: Vec<PathBuf> = app.compose.iter().flat_map(|c| c.attachments.iter().map(|a| a.path.clone())).collect();
    for (_, json) in app.db.drafts() {
        if let Ok(c) = serde_json::from_str::<Compose>(&json) { used.extend(c.attachments.into_iter().map(|a| a.path)); }
    }
    for d in dirs.flatten() {
        let p = d.path();
        if !used.iter().any(|u| u.starts_with(&p)) { let _ = std::fs::remove_dir_all(p); }
    }
}

fn signature_block(app: &App, account: &str) -> String {
    app.account(account).map(|a| a.signature.trim_end().to_string()).filter(|s| !s.is_empty()).map(|s| format!("\n\n-- \n{s}")).unwrap_or_default()
}

fn quote_lines(text: &str) -> String {
    text.trim_end().lines().map(|l| if l.starts_with('>') { format!(">{l}") } else { format!("> {l}") }).collect::<Vec<_>>().join("\n")
}

impl Compose {
    pub fn new(app: &App, account_idx: usize) -> Compose {
        let account = app.s.accounts.get(account_idx).map(|a| a.id.clone()).unwrap_or_default();
        let sig = signature_block(app, &account);
        Compose { body: sig.clone(), signature: sig, focus_to: true, account, ..Default::default() }
    }

    pub fn is_empty(&self) -> bool {
        // (a new message with a signature used to count as written and was filed in Drafts on close)
        let body = self.body.trim();
        let only_sig = !self.signature.trim().is_empty() && body == self.signature.trim();
        self.to.trim().is_empty() && self.subject.trim().is_empty() && self.cc.trim().is_empty() && self.bcc.trim().is_empty()
            && self.attachments.is_empty() && (body.is_empty() || body == "--" || only_sig)
    }

    /// Reply (or reply all) to message `i` of the open conversation.
    pub fn reply(app: &mut App, i: usize, all: bool) -> Compose {
        let Some(m) = app.open.as_ref().and_then(|o| o.msgs.get(i)) else { return Compose::new(app, 0) };
        let msg = m.msg.clone();
        let body = m.body.as_ref().map(|r| mime::plain_text(&r.body)).unwrap_or_else(|| msg.snippet.clone());
        let reply_to = m.body.as_ref().map(|r| r.body.reply_to.clone()).unwrap_or_default();
        let mine: Vec<String> = app.s.accounts.iter().map(|a| a.email.to_lowercase()).collect();
        let from_me = mine.contains(&msg.from_addr.to_lowercase());
        let mut to: Vec<(String, String)> = if from_me { mime::parse_addresses(&msg.to) }
            else if !reply_to.is_empty() { reply_to } else { vec![(msg.from_name.clone(), msg.from_addr.clone())] };
        let mut cc = Vec::new();
        if all {
            if !from_me { to.extend(mime::parse_addresses(&msg.to)); }
            cc = mime::parse_addresses(&msg.cc);
        }
        let not_me = |v: Vec<(String, String)>| -> Vec<(String, String)> {
            let mut seen = std::collections::HashSet::new();
            v.into_iter().filter(|(_, a)| !mine.contains(&a.to_lowercase()) || from_me).filter(|(_, a)| seen.insert(a.to_lowercase())).collect()
        };
        let to = not_me(to);
        let to_set: std::collections::HashSet<String> = to.iter().map(|(_, a)| a.to_lowercase()).collect();
        let cc: Vec<_> = not_me(cc).into_iter().filter(|(_, a)| !to_set.contains(&a.to_lowercase())).collect();
        let mut refs: Vec<String> = msg.refs.split_whitespace().map(String::from).collect();
        if !msg.msgid.is_empty() { refs.push(msg.msgid.clone()); }
        let who = if msg.from_name.is_empty() { msg.from_addr.clone() } else { msg.from_name.clone() };
        let quote = format!("\n\nOn {}, {who} wrote:\n{}", util::quote_date(msg.date), quote_lines(&body));
        Compose {
            show_cc: !cc.is_empty(),
            to: mime::format_addresses(&to), cc: mime::format_addresses(&cc),
            subject: mime::prefixed_subject("Re:", &msg.subject),
            body: format!("{}{}", signature_block(app, &msg.account), quote),
            in_reply_to: (!msg.msgid.is_empty()).then(|| msg.msgid.clone()),
            references: refs, reply_to_id: Some(msg.id),
            account: msg.account.clone(),
            ..Default::default()
        }
    }

    /// Forward message `i`, or say why that isn't possible yet: without its text and files it would go out incomplete.
    pub fn start_forward(app: &mut App, i: usize) {
        match Self::forward(app, i) { Ok(c) => app.new_compose(c), Err(e) => app.toast(e) }
    }

    fn forward(app: &App, i: usize) -> Result<Compose, String> {
        let m = app.open.as_ref().and_then(|o| o.msgs.get(i)).ok_or("Open a message first.")?;
        let msg = m.msg.clone();
        let r = m.body.as_ref().ok_or("The message is still downloading. Try again in a moment.")?;
        let (text, atts) = (mime::plain_text(&r.body), unpack_attachments(&r.body)?);
        let head = format!("\n\n---------- Forwarded message ----------\nFrom: {} <{}>\nDate: {}\nSubject: {}\nTo: {}\n\n",
            msg.from_name, msg.from_addr, util::long_date(msg.date), msg.subject, msg.to);
        Ok(Compose {
            subject: mime::prefixed_subject("Fwd:", &msg.subject),
            body: format!("{}{head}{}", signature_block(app, &msg.account), text.trim_end()),
            attachments: atts, account: msg.account.clone(), focus_to: true,
            ..Default::default()
        })
    }

    /// Re-open a saved message (server draft, or an outbox item to edit).
    pub fn from_raw(account: &str, raw: &[u8], server_draft: Option<(String, u32, i64)>) -> Result<Compose, String> {
        let b = mime::parse_body(raw);
        let atts = unpack_attachments(&b)?;
        Ok(Compose {
            account: account.to_string(), draft_account: account.to_string(),
            to: mime::format_addresses(&b.to), cc: mime::format_addresses(&b.cc), bcc: mime::format_addresses(&b.bcc),
            show_cc: !b.cc.is_empty() || !b.bcc.is_empty(),
            subject: b.subject.clone(), body: b.text.clone().unwrap_or_else(|| mime::plain_text(&b)).replace("\r\n", "\n"),
            // the last reference is the message being answered
            in_reply_to: b.refs.last().cloned(),
            attachments: atts, references: b.refs.clone(), server_draft,
            ..Default::default()
        })
    }

    pub fn attach_path(&mut self, p: PathBuf) {
        let Ok(md) = std::fs::metadata(&p) else { return };
        if !md.is_file() || self.attachments.iter().any(|a| a.path == p) { return; }
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        self.attachments.push(Att { path: p, name, size: md.len() });
        self.dirty = true;
    }

    /// Autosave into the local drafts table (survives crashes and restarts). False = that failed.
    pub fn save_local(&mut self, db: &Db) -> bool {
        if self.is_empty() { self.forget_local(db); return true; }
        let id = db.draft_save(self.draft_id, &serde_json::to_string(self).unwrap_or_default());
        self.draft_id = id.unwrap_or(self.draft_id);
        id.is_some()
    }

    /// The local copy is no longer needed.
    pub fn forget_local(&mut self, db: &Db) { if self.draft_id > 0 { db.draft_delete(self.draft_id); self.draft_id = 0; } }

    /// Delete the copy in the server's Drafts folder that this message replaces, in the account it is in.
    fn drop_server_draft(&mut self, app: &mut App) {
        let Some((f, uid, id)) = self.server_draft.take() else { return };
        let account = if self.draft_account.is_empty() { self.account.clone() } else { self.draft_account.clone() };
        app.db.push_op(&account, "expunge", serde_json::json!({"folder": f, "uids": [uid]}), None, 0);
        app.db.hide(&[id]);
        app.engine.ops_changed(&account);
        app.list_dirty = true;
    }

    /// The message to send, or with `draft` the copy for the Drafts folder: that one keeps Bcc and the
    /// editor's own markup, so reopening it brings back everything.
    fn build(&self, app: &App, draft: bool) -> Result<(Vec<u8>, Vec<String>), String> {
        let acct = app.account(&self.account).ok_or("Choose the account to send from.")?;
        let (to, cc, bcc) = (mime::parse_addresses(&self.to), mime::parse_addresses(&self.cc), mime::parse_addresses(&self.bcc));
        // (a draft may still have a half-typed address)
        let bad: Vec<&str> = if draft { Vec::new() } else { to.iter().chain(&cc).chain(&bcc).map(|(_, a)| a.as_str()).filter(|a| !mime::valid_address(a)).collect() };
        if !bad.is_empty() { return Err(format!("Check these addresses: {}", bad.join(", "))); }
        let total: u64 = self.attachments.iter().map(|a| a.size).sum();
        if total > MAX_TOTAL { return Err(format!("Attachments are {} — most providers accept up to 25 MB. Share big files with Cosmos Share instead.", util::size_label(total))); }
        let mut files = Vec::new();
        for a in &self.attachments {
            let data = std::fs::read(&a.path).map_err(|e| format!("Can't read {}: {e}", a.name))?;
            files.push((a.name.clone(), mime::mime_of(&a.name).to_string(), data));
        }
        let raw = mime::build(Outgoing {
            from: (&acct.name, &acct.email), to: to.clone(), cc: cc.clone(), bcc: if draft { bcc.clone() } else { Vec::new() }, subject: &self.subject,
            text: if draft { self.body.replace("\r\n", "\n").replace('\n', "\r\n") } else { md_to_text(&self.body) }, html: md_to_html(&self.body), in_reply_to: self.in_reply_to.clone(),
            references: self.references.clone(), attachments: files, msgid: mime::new_msgid(&acct.email),
        });
        let rcpts = to.iter().chain(&cc).chain(&bcc).map(|(_, a)| a.clone()).collect();
        Ok((raw, rcpts))
    }

    /// Queue for sending (the outbox retries while offline).
    fn send(&mut self, app: &mut App) -> Result<(), String> {
        let (raw, rcpts) = self.build(app, false)?;
        if rcpts.is_empty() { return Err("Add at least one recipient.".into()); }
        // (the outbox only knows the sending account: a draft kept in another one goes away right now)
        let same = self.draft_account.is_empty() || self.draft_account == self.account;
        let draft = self.server_draft.as_ref().filter(|_| same).map(|(f, u, _)| (f.clone(), *u));
        if app.db.outbox_add(&self.account, &raw, &rcpts, &self.subject, self.reply_to_id, draft) == 0 { return Err("Couldn't save the message for sending: is the disk full?".into()); }
        self.forget_local(&app.db);
        if !same { self.drop_server_draft(app); }
        if let Some((.., id)) = &self.server_draft { app.db.hide(&[*id]); }
        app.engine.kick_outbox();
        app.folders_dirty = true;
        Ok(())
    }

    /// Close: keep it as a draft on the server (Drafts folder) unless it's empty.
    /// False = nothing could be saved (disk full): the message stays open.
    pub fn close_to_drafts(mut self: Box<Self>, app: &mut App) -> bool {
        if self.is_empty() { self.discard(app); return true; }
        let queued = self.build(app, true).is_ok_and(|(raw, _)| {
            let path = app.role_folder(&self.account, "drafts").map(|f| f.path.clone()).unwrap_or_else(|| "Drafts".into());
            app.db.push_op(&self.account, "append", serde_json::json!({"folder": path, "flags": "\\Draft \\Seen"}), Some(&raw), 0) != 0
        });
        if queued {
            self.drop_server_draft(app);
            self.forget_local(&app.db);
            app.engine.ops_changed(&self.account);
            app.list_dirty = true;
            app.toast("Saved to Drafts");
        } else if self.save_local(&app.db) {
            app.toast("Kept as a local draft");
        } else {
            app.toast("Couldn't save this message: is the disk full?");
            app.compose = Some(self);
            return false;
        }
        true
    }

    fn discard(&mut self, app: &mut App) {
        self.forget_local(&app.db);
        self.drop_server_draft(app);
    }
}

/// Restore an autosaved draft after a crash/restart (newest only; older ones go to Drafts).
pub fn restore(app: &mut App) {
    let drafts = app.db.drafts();
    for (k, (id, json)) in drafts.into_iter().enumerate() {
        let Ok(mut c) = serde_json::from_str::<Compose>(&json) else { app.db.draft_delete(id); continue };
        c.draft_id = id;
        if app.account(&c.account).is_none() {
            // the account list was lost (removing an account deletes its drafts): keep the text for the first one
            let Some(a) = app.s.accounts.first() else { continue };
            c.account = a.id.clone();
            c.server_draft = None;
        }
        if k == 0 { app.compose = Some(Box::new(c)); app.toast("Restored your unsent message"); }
        else {
            let first = app.compose.take();
            Box::new(c).close_to_drafts(app);
            app.compose = first;
        }
    }
    clear_unused_files(app);
}

/// The account was removed: its unsent local drafts go, too.
pub fn delete_drafts(db: &Db, account: &str) {
    for (id, json) in db.drafts() { if serde_json::from_str::<Compose>(&json).is_ok_and(|c| c.account == account) { db.draft_delete(id); } }
}

// ---------------------------------------------------------------- rich-text-lite

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

/// Inline markup → HTML: **bold**, *italic*/_italic_, [text](url), bare links.
fn inline_html(line: &str) -> String {
    let mut out = String::new();
    let c: Vec<char> = line.chars().collect();
    let mut i = 0;
    let (mut b, mut it) = (false, false);
    while i < c.len() {
        if c[i] == '*' && c.get(i + 1) == Some(&'*') { out.push_str(if b { "</b>" } else { "<b>" }); b = !b; i += 2; continue; }
        if (c[i] == '*' || c[i] == '_') && (it || c.get(i + 1).is_some_and(|n| !n.is_whitespace())) && (i == 0 || !c[i - 1].is_alphanumeric() || it) {
            out.push_str(if it { "</i>" } else { "<i>" }); it = !it; i += 1; continue;
        }
        if c[i] == '[' {
            let rest: String = c[i..].iter().collect();
            if let Some(close) = rest.find("](") {
                if let Some(end) = rest[close..].find(')') {
                    let text = &rest[1..close];
                    let url = &rest[close + 2..close + end];
                    if !url.contains(' ') {
                        out.push_str(&format!("<a href=\"{}\">{}</a>", esc(url), esc(text)));
                        i += rest[..close + end + 1].chars().count();
                        continue;
                    }
                }
            }
        }
        let rest: String = c[i..].iter().take(8).collect();
        if rest.starts_with("https://") || rest.starts_with("http://") {
            let url: String = c[i..].iter().take_while(|ch| !ch.is_whitespace()).collect();
            let url = url.trim_end_matches(['.', ',', ')', ';', '!', '?']).to_string();
            out.push_str(&format!("<a href=\"{0}\">{0}</a>", esc(&url)));
            i += url.chars().count();
            continue;
        }
        out.push_str(&esc(&c[i].to_string()));
        i += 1;
    }
    if it { out.push_str("</i>"); }
    if b { out.push_str("</b>"); }
    out
}

pub fn md_to_html(src: &str) -> String {
    let mut out = String::from("<div style=\"font-family:Segoe UI,Arial,sans-serif;font-size:14px\">");
    let mut list: Option<&str> = None;
    let mut quote = 0usize;
    let mut para = false;
    for line in src.lines() {
        let depth = line.chars().take_while(|c| *c == '>' || *c == ' ').filter(|c| *c == '>').count();
        let content = if depth > 0 { line.trim_start_matches(['>', ' ']) } else { line };
        let close_list = |out: &mut String, list: &mut Option<&str>| if let Some(l) = list.take() { out.push_str(&format!("</{l}>")); };
        if depth != quote {
            close_list(&mut out, &mut list);
            if para { out.push_str("</p>"); para = false; }
            while quote < depth { out.push_str("<blockquote style=\"margin:0 0 0 8px;border-left:2px solid #ccc;padding-left:8px;color:#555\">"); quote += 1; }
            while quote > depth { out.push_str("</blockquote>"); quote -= 1; }
        }
        let t = content.trim_start();
        let bullet = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("• "));
        let numbered = t.split_once(". ").filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).map(|x| x.1);
        if let Some(item) = bullet.or(numbered) {
            let kind = if bullet.is_some() { "ul" } else { "ol" };
            if para { out.push_str("</p>"); para = false; }
            if list != Some(kind) { close_list(&mut out, &mut list); out.push_str(&format!("<{kind}>")); list = Some(kind); }
            out.push_str(&format!("<li>{}</li>", inline_html(item)));
            continue;
        }
        close_list(&mut out, &mut list);
        if t.is_empty() { if para { out.push_str("</p>"); para = false; } continue; }
        if line == "-- " || line == "--" { if para { out.push_str("</p>"); } out.push_str("<p style=\"color:#666\">-- "); para = true; continue; }
        if para { out.push_str("<br>"); } else { out.push_str("<p style=\"margin:0 0 10px 0\">"); para = true; }
        out.push_str(&inline_html(content));
    }
    if let Some(l) = list { out.push_str(&format!("</{l}>")); }
    if para { out.push_str("</p>"); }
    for _ in 0..quote { out.push_str("</blockquote>"); }
    out.push_str("</div>");
    out
}

/// Plain-text part: markers removed, links as "text <url>".
pub fn md_to_text(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let mut l = line.replace("**", "");
        while let (Some(a), Some(b)) = (l.find('['), l.find("](")) {
            let Some(c) = l[b..].find(')') else { break };
            if a > b { break; }
            let text = l[a + 1..b].to_string();
            let url = l[b + 2..b + c].to_string();
            l = format!("{}{text} <{url}>{}", &l[..a], &l[b + c + 1..]);
        }
        out.push_str(&l);
        out.push_str("\r\n");
    }
    out
}

/// Editor highlighting: markers dimmed, **bold** bold, *italic* italic, quotes muted.
fn layout_md(ui: &Ui, text: &str, wrap: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    let base = egui::TextFormat { font_id: egui::FontId::proportional(15.0), color: TEXT, line_height: Some(22.0), ..Default::default() };
    for (li, line) in text.split('\n').enumerate() {
        if li > 0 { job.append("\n", 0.0, base.clone()); }
        let quoted = line.starts_with('>');
        let c: Vec<char> = line.chars().collect();
        let (mut b, mut it) = (false, false);
        let mut i = 0;
        let mut run = String::new();
        let fmt = |b: bool, it: bool| {
            let mut f = base.clone();
            if b { f.font_id = egui::FontId::new(15.0, egui::FontFamily::Name("bold".into())); }
            f.italics = it;
            if quoted { f.color = MUTED; }
            f
        };
        while i < c.len() {
            let marker = if c[i] == '*' && c.get(i + 1) == Some(&'*') { 2 } else if c[i] == '*' && !quoted { 1 } else { 0 };
            if marker > 0 {
                if !run.is_empty() { job.append(&std::mem::take(&mut run), 0.0, fmt(b, it)); }
                let mut f = base.clone();
                f.color = MUTED.gamma_multiply(0.7);
                job.append(&c[i..i + marker].iter().collect::<String>(), 0.0, f);
                if marker == 2 { b = !b; } else { it = !it; }
                i += marker;
                continue;
            }
            run.push(c[i]);
            i += 1;
        }
        if !run.is_empty() { job.append(&run, 0.0, fmt(b, it)); }
    }
    job.wrap.max_width = wrap;
    ui.painter().layout_job(job)
}

// ---------------------------------------------------------------- UI

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, id: &str) -> egui::Response {
    let mut resp = None;
    ui.horizontal(|ui| {
        ui.add_sized(vec2(64.0, 40.0), egui::Label::new(RichText::new(label).color(MUTED).size(14.0)));
        resp = Some(ui.add(egui::TextEdit::singleline(value).id_salt(id).hint_text(hint).frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 10))).desired_width(ui.available_width() - 8.0).font(egui::FontId::proportional(15.0))));
    });
    ui.painter().hline(ui.min_rect().x_range(), ui.cursor().top() - 2.0, Stroke::new(1.0, line()));
    resp.unwrap()
}

/// Address suggestions under a To/Cc field (from people you wrote to / heard from).
fn suggestions(ui: &mut Ui, db: &Db, value: &mut String, resp: &egui::Response) {
    if !resp.has_focus() { return; }
    let token = value.rsplit([',', ';']).next().unwrap_or("").trim().to_string();
    if token.len() < 2 || token.contains('<') { return; }
    let list = db.suggest(&token, 6);
    if list.is_empty() || list.iter().any(|(_, a)| a.eq_ignore_ascii_case(&token)) { return; }
    egui::Area::new(resp.id.with("suggest")).order(egui::Order::Foreground).fixed_pos(resp.rect.left_bottom() + vec2(0.0, 4.0)).show(ui.ctx(), |ui| {
        egui::Frame::new().fill(MENU_FILL).stroke(Stroke::new(1.0, MENU_EDGE)).corner_radius(16).inner_margin(6).shadow(egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(140) }).show(ui, |ui| {
            ui.set_min_width(resp.rect.width().min(420.0));
            for (name, addr) in list {
                let label = if name.is_empty() { addr.clone() } else { format!("{name}  ·  {addr}") };
                if ui.add_sized(vec2(ui.available_width(), 40.0), egui::Button::new(RichText::new(label).size(14.0)).fill(Color32::TRANSPARENT).corner_radius(PILL)).clicked() {
                    let keep = value.rfind([',', ';']).map(|i| value[..=i].to_string() + " ").unwrap_or_default();
                    let full = if name.is_empty() { addr } else { format!("{name} <{addr}>") };
                    *value = format!("{keep}{full}, ");
                    resp.request_focus();
                }
            }
        });
    });
}

/// Insert text where the body's cursor is (at the end if it was never clicked).
fn insert_at_cursor(ui: &Ui, body: &mut String, id: egui::Id, text: &str) {
    let st = egui::TextEdit::load_state(ui.ctx(), id);
    let at = st.as_ref().and_then(|s| s.cursor.char_range()).map(|r| r.primary.index.0).unwrap_or(usize::MAX);
    let byte = body.char_indices().nth(at).map_or(body.len(), |(i, _)| i);
    let end = body[..byte].chars().count() + text.chars().count();
    body.insert_str(byte, text);
    if let Some(mut st) = st {
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(end))));
        st.store(ui.ctx(), id);
    }
}

/// Toolbar action on the body's current selection.
fn format_selection(ui: &Ui, body: &mut String, id: egui::Id, kind: &str) {
    let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) else {
        body.push_str(match kind { "bold" => "****", "italic" => "**", "list" => "\n- ", "numbered" => "\n1. ", "quote" => "\n> ", _ => "" });
        return;
    };
    let range = st.cursor.char_range().unwrap_or_default();
    let (pa, pb) = (range.primary.index.0, range.secondary.index.0);
    let (a, b) = (pa.min(pb), pa.max(pb));
    let chars: Vec<char> = body.chars().collect();
    let (a, b) = (a.min(chars.len()), b.min(chars.len()));
    let before: String = chars[..a].iter().collect();
    let sel: String = chars[a..b].iter().collect();
    let after: String = chars[b..].iter().collect();
    let (new, cursor) = match kind {
        "bold" | "italic" => {
            let m = if kind == "bold" { "**" } else { "*" };
            (format!("{before}{m}{sel}{m}{after}"), a + m.len() + sel.chars().count() + if sel.is_empty() { 0 } else { m.len() })
        }
        "list" | "numbered" | "quote" => {
            // prefix every selected line (or the current line)
            let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
            let head = &before[..line_start];
            let block = format!("{}{sel}", &before[line_start..]);
            let mut n = 0;
            let prefixed: Vec<String> = block.split('\n').map(|l| { n += 1; match kind { "list" => format!("- {l}"), "numbered" => format!("{n}. {l}"), _ => format!("> {l}") } }).collect();
            let joined = prefixed.join("\n");
            let cur = head.chars().count() + joined.chars().count();
            (format!("{head}{joined}{after}"), cur)
        }
        _ => return,
    };
    *body = new;
    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cursor))));
    st.store(ui.ctx(), id);
}

pub fn ui(ui: &mut Ui, app: &mut App) {
    let Some(mut c) = app.compose.take() else { return };
    let mut close: Option<&str> = None;
    // ---- top bar
    ui.horizontal(|ui| {
        if icon_button(ui, ic::CLOSE, "Close (saves to Drafts)").clicked() { close = Some("drafts"); }
        ui.label(bold(if c.reply_to_id.is_some() { "Reply" } else if c.subject.starts_with("Fwd:") { "Forward" } else { "New message" }, 22.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let send = egui::Button::new(bold(format!("{}  Send", ic::SEND), 14.0).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(104.0, 40.0));
            if ui.add(send).on_hover_text("Send (Ctrl+Enter)").clicked() { close = Some("send"); }
            if icon_button(ui, ic::DELETE, "Discard").clicked() { close = Some("discard"); }
            if icon_button(ui, ic::ATTACH, "Attach files").clicked() { for p in crate::sys::pick_files() { c.attach_path(p); } }
            if icon_button(ui, ic::PHOTO, "Attach photos or videos").clicked() { c.picker = Some(crate::picker::Picker::open(crate::picker::Filter::All, true)); }
        });
    });
    ui.add_space(12.0);
    if app.metered {
        status_chip(ui, ic::PHONE, "Using phone data — attachments count against your plan", pal().accent_bg, accent_text());
        ui.add_space(8.0);
    }
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(26).inner_margin(egui::Margin { left: 16, right: 16, top: 8, bottom: 16 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // From
        if app.s.accounts.len() > 1 {
            ui.horizontal(|ui| {
                ui.add_sized(vec2(64.0, 40.0), egui::Label::new(RichText::new("From").color(MUTED).size(14.0)));
                let cur = app.account(&c.account).map(|a| a.label()).unwrap_or_default();
                let old = c.account.clone();
                egui::ComboBox::from_id_salt("from").selected_text(cur).width(320.0).show_ui(ui, |ui| {
                    for a in &app.s.accounts { ui.selectable_value(&mut c.account, a.id.clone(), a.label()); }
                });
                if old != c.account {
                    // swap the signature
                    let (o, n) = (signature_block(app, &old), signature_block(app, &c.account));
                    if !o.is_empty() && c.body.contains(&o) { c.body = c.body.replacen(&o, &n, 1); } else if !n.is_empty() && !c.body.contains(&n) { c.body.push_str(&n); }
                    c.signature = n;
                    c.dirty = true;
                }
            });
            ui.painter().hline(ui.min_rect().x_range(), ui.cursor().top() - 2.0, Stroke::new(1.0, line()));
        }
        let r = field(ui, "To", &mut c.to, "Name or e-mail", "to");
        if c.focus_to { r.request_focus(); c.focus_to = false; }
        suggestions(ui, &app.db, &mut c.to, &r);
        c.dirty |= r.changed();
        if !c.show_cc {
            ui.horizontal(|ui| {
                ui.add_space(72.0);
                if ui.add(egui::Button::new(RichText::new("Add Cc / Bcc").size(13.0).color(accent_text())).fill(Color32::TRANSPARENT).corner_radius(PILL).min_size(vec2(0.0, 32.0))).clicked() { c.show_cc = true; }
            });
        } else {
            let r = field(ui, "Cc", &mut c.cc, "", "cc");
            suggestions(ui, &app.db, &mut c.cc, &r);
            c.dirty |= r.changed();
            let r = field(ui, "Bcc", &mut c.bcc, "Hidden from other recipients", "bcc");
            suggestions(ui, &app.db, &mut c.bcc, &r);
            c.dirty |= r.changed();
        }
        c.dirty |= field(ui, "Subject", &mut c.subject, "", "subject").changed();
        ui.add_space(8.0);
        // formatting toolbar
        let body_id = egui::Id::unique("compose_body");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (icon, tip, kind) in [(ic::BOLD, "Bold (**text**)", "bold"), (ic::ITALIC, "Italic (*text*)", "italic"), (ic::LIST, "Bulleted list", "list"),
                (ic::NUMBERED, "Numbered list", "numbered"), (ic::QUOTE, "Quote", "quote"), (ic::LINK, "Link", "link")] {
                if icon_widget(ui, icon, vec2(40.0, 36.0), 15.0, bg(3), tip).clicked() {
                    if kind == "link" { c.link_dialog = Some((String::new(), "https://".into())); } else { format_selection(ui, &mut c.body, body_id, kind); c.dirty = true; }
                }
            }
        });
        if let Some((text, url)) = &mut c.link_dialog {
            let mut done = None;
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(text).hint_text("Text").desired_width(160.0));
                ui.add(egui::TextEdit::singleline(url).desired_width(240.0));
                if chip(ui, "Insert", true).clicked() { done = Some(true); }
                if chip(ui, "Cancel", false).clicked() { done = Some(false); }
            });
            if let Some(ok) = done {
                if ok && url.len() > 8 { let t = if text.is_empty() { url.clone() } else { text.clone() }; insert_at_cursor(ui, &mut c.body, body_id, &format!("[{t}]({url})")); c.dirty = true; }
                c.link_dialog = None;
            }
        }
        ui.add_space(8.0);
        // attachments
        if !c.attachments.is_empty() {
            let total: u64 = c.attachments.iter().map(|a| a.size).sum();
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for (i, a) in c.attachments.iter().enumerate() {
                    if ui.add(egui::Button::new(RichText::new(format!("{}  {}  ·  {}   {}", ic::ATTACH, a.name, util::size_label(a.size), ic::CLOSE)).size(13.0)).fill(bg(3)).corner_radius(PILL).min_size(vec2(0.0, 36.0))).on_hover_text("Remove").clicked() { remove = Some(i); }
                }
                if total > MAX_TOTAL { ui.label(RichText::new(format!("{} — over 25 MB", util::size_label(total))).color(DANGER).size(12.5)); }
            });
            if let Some(i) = remove { c.attachments.remove(i); c.dirty = true; }
            ui.add_space(8.0);
        }
        let h = (ui.available_height() - 8.0).max(200.0);
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap: f32| layout_md(ui, text.as_str(), wrap);
        let r = egui::ScrollArea::vertical().id_salt("compose_scroll").max_height(h).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut c.body).id(body_id).frame(egui::Frame::NONE).desired_width(f32::INFINITY).desired_rows(12).min_size(vec2(0.0, h - 10.0)).layouter(&mut layouter))
        }).inner;
        c.dirty |= r.changed();
    });
    // autosave every few seconds while typing
    if c.dirty && c.saved_at.is_none_or(|t| t.elapsed().as_secs() >= 3) {
        c.dirty = !c.save_local(&app.db);
        c.saved_at = Some(Instant::now());
    } else if c.dirty { ui.ctx().request_repaint_after(std::time::Duration::from_secs(3)); }
    if SEND_REQUEST.with(|s| s.replace(false)) { close = Some("send"); }
    match close {
        Some("send") => {
            if c.subject.trim().is_empty() && !c.no_subject_ok {
                c.no_subject_ok = true;
                app.toast("No subject — press Send again to send anyway.");
                app.compose = Some(c);
                return;
            }
            match c.send(app) {
                Ok(()) => app.toast(if app.metered { "Sending (phone data)…" } else { "Sending…" }),
                Err(e) => { app.toast(e); app.compose = Some(c); }
            }
        }
        Some("drafts") => { c.close_to_drafts(app); }
        Some("discard") => { c.discard(app); app.toast("Draft discarded"); }
        _ => app.compose = Some(c),
    }
}

thread_local! { static SEND_REQUEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// Ctrl+Enter / the shortcut: send on the next frame (the compose UI owns the state).
pub fn request_send() { SEND_REQUEST.with(|s| s.set(true)); }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markup() {
        let h = md_to_html("Hi **Anna**,\nsee [site](https://x.de) and *this*.\n\n- one\n- two\n\n> quoted\n");
        assert!(h.contains("<b>Anna</b>"));
        assert!(h.contains("<a href=\"https://x.de\">site</a>"));
        assert!(h.contains("<i>this</i>"));
        assert!(h.contains("<ul><li>one</li><li>two</li></ul>"));
        assert!(h.contains("<blockquote"));
        assert_eq!(md_to_text("**b** [s](https://x)"), "b s <https://x>\r\n");
    }
}
