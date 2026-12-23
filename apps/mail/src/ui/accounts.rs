//! Add an account (provider tiles → details → test sign-in → save) and edit an account.
//! The password is typed into our own form, tested, then stored only in Windows Credential Manager.
//! "Sign in with Google/Microsoft" runs the OAuth browser flow with your own client ID.

use std::sync::mpsc::{Receiver, channel};

use egui::{RichText, Ui, vec2};

use super::*;
use super::settings::group;
use crate::app::App;
use crate::mail::account::{self, Account, AuthKind, PRESETS, Secret};
use crate::mail::net::Security;
use crate::mail::{creds, oauth, util};

const COLORS: [[u8; 3]; 6] = [[0x3E, 0x91, 0xFF], [0x2E, 0xB8, 0x8A], [0xF0, 0x8A, 0x3C], [0x8E, 0x6C, 0xFF], [0xE0, 0x5A, 0x7A], [0x3C, 0xB4, 0xD8]];

#[derive(Default)]
pub struct AccountForm {
    step: u8,
    acct: Account,
    password: Password,
    oauth: bool,
    advanced: bool,
    /// Re-sign-in of an existing account (keeps its id and cache).
    reauth: bool,
    testing: Option<Receiver<Result<Option<String>, String>>>,
    pending: Option<oauth::Pending>,
    error: String,
}

impl AccountForm {
    pub fn reauth(a: &Account) -> Self {
        AccountForm { step: 1, oauth: matches!(a.auth, AuthKind::OAuth(_)), acct: a.clone(), reauth: true, ..Default::default() }
    }
}

/// A typed password, overwritten in memory when the form goes away (however it is closed).
#[derive(Default)]
struct Password(String);

impl Password {
    fn wipe(&mut self) {
        // SAFETY: overwriting ASCII-zero bytes keeps the String valid UTF-8
        unsafe { self.0.as_bytes_mut().iter_mut().for_each(|b| *b = 0); }
        self.0.clear();
    }
}
impl Drop for Password { fn drop(&mut self) { self.wipe(); } }

/// Spaces around a pasted address or server name would only make the sign-in fail.
fn trim(a: &mut Account) {
    for s in [&mut a.email, &mut a.imap_host, &mut a.imap_user, &mut a.smtp_host, &mut a.smtp_user] { if s.trim().len() != s.len() { *s = s.trim().to_string(); } }
}

/// Tile text and monogram colour per provider (a coloured initial, no trademark logos).
fn tile_look(key: &str) -> (&'static str, &'static str, &'static str, egui::Color32) {
    use egui::Color32 as C;
    match key {
        "gmail" => ("Gmail", "Google Mail", "G", C::from_rgb(0xEA, 0x43, 0x35)),
        "outlook" => ("Outlook", "Outlook.com, Hotmail, Microsoft 365", "O", C::from_rgb(0x0F, 0x6C, 0xBD)),
        "gmx" => ("GMX", "gmx.de, gmx.net", "G", C::from_rgb(0x1C, 0x44, 0x9B)),
        "webde" => ("WEB.DE", "web.de", "W", C::from_rgb(0xD9, 0xA4, 0x00)),
        "icloud" => ("iCloud Mail", "icloud.com, me.com", "i", C::from_rgb(0x36, 0x93, 0xF3)),
        "yahoo" => ("Yahoo Mail", "yahoo.com, yahoo.de", "Y", C::from_rgb(0x72, 0x1F, 0xD6)),
        _ => ("Other", "Any IMAP account", "@", C::from_rgb(0x5C, 0x5C, 0x60)),
    }
}

/// Provider grid: two columns of 64 px tiles (one column when narrow); titles never truncate,
/// the second line is shortened with "…" if it has to be.
fn provider_grid(ui: &mut Ui, fill: egui::Color32) -> Option<&'static account::Preset> {
    let w = ui.available_width();
    let cols = if w >= 440.0 { 2 } else { 1 };
    let gap = 12.0;
    let tw = ((w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let mut picked = None;
    for row in PRESETS.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for p in row {
                let (title, sub, mono, color) = tile_look(p.key);
                let (r, resp) = ui.allocate_exact_size(vec2(tw, 64.0), egui::Sense::click());
                let painter = ui.painter_at(r);
                painter.rect_filled(r, 20.0, if resp.hovered() { bg(3) } else { fill });
                let c = r.left_center() + vec2(36.0, 0.0);
                painter.circle_filled(c, 20.0, color);
                painter.text(c, egui::Align2::CENTER_CENTER, mono, egui::FontId::new(if mono == "@" { 17.0 } else { 18.0 }, egui::FontFamily::Name("bold".into())), egui::Color32::WHITE);
                let x = r.left() + 68.0;
                let max = r.right() - 16.0 - x;
                let t = painter.layout(title.to_string(), egui::FontId::proportional(15.0), TEXT, max);
                let mut job = egui::text::LayoutJob::simple_singleline(sub.to_string(), egui::FontId::proportional(13.0), MUTED);
                job.wrap = egui::text::TextWrapping { max_width: max.max(10.0), max_rows: 1, break_anywhere: false, overflow_character: Some('…') };
                let sg = painter.layout_job(job);
                let total = t.size().y + 2.0 + sg.size().y;
                let y = r.center().y - total / 2.0;
                painter.galley(egui::pos2(x, y), t.clone(), TEXT);
                painter.galley(egui::pos2(x, y + t.size().y + 2.0), sg, MUTED);
                if resp.clicked() { picked = Some(p); }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    picked
}

/// A form text field: 40 px tall, 12 px inner padding.
fn field(s: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(s).desired_width(width).margin(egui::Margin::symmetric(12, 8))
}

fn sec_pick(ui: &mut Ui, s: &mut Security) {
    for v in [Security::Tls, Security::StartTls] { if chip(ui, v.label(), *s == v).clicked() { *s = v; } }
}

pub fn add_form(ui: &mut Ui, app: &mut App) {
    let fill = glass(bg(2), app);
    let n_accounts = app.s.accounts.len();
    let mut finish: Option<(Account, Option<String>)> = None;
    let mut cancel = false;
    let clients = app.s.clients();
    let Some(st) = app.settings.as_mut() else { return };
    let Some(f) = st.add.as_mut() else { return };
    // ---- poll background work (OAuth browser sign-in, connection test)
    if let Some(p) = &f.pending {
        if let Ok(r) = p.rx.try_recv() {
            f.pending = None;
            match r {
                Ok(t) => {
                    // test with the fresh access token before saving anything
                    let (tx, rx) = channel();
                    let a = f.acct.clone();
                    std::thread::spawn(move || {
                        let r = account::test(&a, &Secret::Bearer(t.access.clone())).map(|_| t.refresh.clone());
                        if r.is_ok() { oauth::remember(&a.id, &t.access, t.expires_in); }
                        let _ = tx.send(r);
                    });
                    f.testing = Some(rx);
                }
                Err(e) => f.error = e,
            }
        } else { ui.ctx().request_repaint_after(std::time::Duration::from_millis(300)); }
    }
    if let Some(rx) = &f.testing {
        match rx.try_recv() {
            Ok(Ok(refresh)) => { f.testing = None; finish = Some((f.acct.clone(), refresh)); }
            Ok(Err(e)) => { f.testing = None; f.error = e; }
            Err(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(200)),
        }
    }
    let busy = f.testing.is_some() || f.pending.is_some();

    if f.step == 0 {
        if n_accounts == 0 { heading(ui, "Add your e-mail", "Pick your provider. You can add more accounts later."); }
        else { heading(ui, "Add account", "Choose your e-mail provider."); }
        if let Some(p) = provider_grid(ui, fill) {
            f.acct = Account { id: util::rand_id(8), color: COLORS[n_accounts % COLORS.len()], ..Default::default() };
            f.acct.apply_preset(p);
            f.oauth = p.oauth.is_some() && p.key == "outlook";
            f.step = 1;
            f.error.clear();
        }
        if n_accounts > 0 {
            ui.add_space(8.0);
            if chip(ui, "Cancel", false).clicked() { cancel = true; }
        }
    } else {
        let preset = account::preset(&f.acct.provider);
        heading(ui, if f.reauth { "Sign in again" } else { preset.label }, "");
        group(ui, fill, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                // 1. how to sign in (only for providers that offer both), with the provider's hint
                if let Some(prov) = preset.oauth {
                    ui.horizontal(|ui| {
                        if chip(ui, "App password", !f.oauth).clicked() { f.oauth = false; }
                        if chip(ui, &format!("Sign in with {}", prov.name()), f.oauth).clicked() { f.oauth = true; }
                    });
                    ui.add_space(8.0);
                }
                egui::Frame::new().fill(pal().accent_bg).corner_radius(16).inner_margin(12).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(preset.help).size(13.0).color(accent_text()));
                    let link = !preset.app_password_url.is_empty() && !f.oauth;
                    if link || f.oauth {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if link && chip(ui, &format!("{}  Create an app password", ic::GLOBE), false).clicked() { crate::sys::open_uri(preset.app_password_url); }
                            if f.oauth && chip(ui, "Set up my client ID (Settings → Sign-in apps)", false).clicked() { st_page_to_signin(); }
                        });
                    }
                });
                ui.add_space(16.0);
                // 2. the fields, in one aligned grid
                let field_w = (ui.available_width() - 150.0).clamp(200.0, 360.0);
                egui::Grid::new("acct_form").num_columns(2).spacing(vec2(16.0, 12.0)).show(ui, |ui| {
                    ui.label("Your name");
                    ui.add(field(&mut f.acct.name, field_w).hint_text("Shown to people you write to"));
                    ui.end_row();
                    ui.label("E-mail address");
                    let r = ui.add_enabled(!f.reauth, field(&mut f.acct.email, field_w).hint_text("you@example.com"));
                    if r.changed() {
                        let keep = (f.acct.name.clone(), f.acct.id.clone(), f.acct.color);
                        let guess = account::guess_preset(&f.acct.email);
                        let p = if f.acct.provider == "other" || guess.key != "other" { guess } else { preset };
                        f.acct.apply_preset(p);
                        (f.acct.name, f.acct.id, f.acct.color) = keep;
                    }
                    ui.end_row();
                    if !f.oauth {
                        ui.label("App password");
                        ui.add(field(&mut f.password.0, field_w).password(true).hint_text("never stored in a file"));
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                egui::CollapsingHeader::new(RichText::new("Server settings").size(13.0)).open(if f.advanced { Some(true) } else { None }).show(ui, |ui| {
                    egui::Grid::new("servers").num_columns(2).spacing(vec2(10.0, 8.0)).show(ui, |ui| {
                        ui.label("IMAP server"); ui.horizontal(|ui| { ui.add(egui::TextEdit::singleline(&mut f.acct.imap_host).desired_width(220.0)); ui.add(egui::DragValue::new(&mut f.acct.imap_port).range(1..=65535)); sec_pick(ui, &mut f.acct.imap_sec); }); ui.end_row();
                        ui.label("User name"); ui.add(egui::TextEdit::singleline(&mut f.acct.imap_user).desired_width(300.0)); ui.end_row();
                        ui.label("SMTP server"); ui.horizontal(|ui| { ui.add(egui::TextEdit::singleline(&mut f.acct.smtp_host).desired_width(220.0)); ui.add(egui::DragValue::new(&mut f.acct.smtp_port).range(1..=65535)); sec_pick(ui, &mut f.acct.smtp_sec); }); ui.end_row();
                        ui.label("SMTP user"); ui.add(egui::TextEdit::singleline(&mut f.acct.smtp_user).hint_text("same as IMAP").desired_width(300.0)); ui.end_row();
                    });
                    ui.checkbox(&mut f.acct.server_saves_sent, "The server files sent mail in Sent by itself");
                });
            });
        });
        if !f.error.is_empty() { ui.label(RichText::new(&f.error).color(DANGER)); ui.add_space(6.0); }
        ui.horizontal(|ui| {
            if busy {
                ui.spinner();
                ui.label(RichText::new(if f.pending.is_some() { "Finish signing in in your browser…" } else { "Checking sign-in and sending…" }).color(MUTED));
                if chip(ui, "Cancel", false).clicked() {
                    f.pending = None;
                    f.testing = None;
                }
                return;
            }
            let ready = f.acct.email.contains('@') && !f.acct.imap_host.is_empty() && !f.acct.smtp_host.is_empty() && (f.oauth || !f.password.0.is_empty());
            if ui.add_enabled(ready, egui::Button::new(bold("Sign in", 14.0).color(pal().on_accent)).fill(accent()).stroke(egui::Stroke::NONE).corner_radius(PILL).min_size(vec2(120.0, 40.0))).clicked() {
                f.error.clear();
                trim(&mut f.acct);
                if f.acct.name.trim().is_empty() { f.acct.name = f.acct.email.split('@').next().unwrap_or("").to_string(); }
                if f.acct.imap_user.is_empty() { f.acct.imap_user = f.acct.email.clone(); }
                if f.oauth {
                    let p = account::preset(&f.acct.provider).oauth.unwrap_or(oauth::Provider::Google);
                    f.acct.auth = AuthKind::OAuth(p);
                    f.acct.imap_user = f.acct.email.clone();
                    f.acct.smtp_user.clear();
                    f.pending = Some(oauth::begin(p, clients.get(p).clone(), f.acct.email.clone(), |u| crate::sys::open_uri(u)));
                } else {
                    f.acct.auth = AuthKind::Password;
                    let (tx, rx) = channel();
                    let a = f.acct.clone();
                    let pw = f.password.0.clone();
                    std::thread::spawn(move || { let _ = tx.send(account::test(&a, &Secret::Password(pw)).map(|_| None)); });
                    f.testing = Some(rx);
                }
            }
            if chip(ui, "Back", false).clicked() { if f.reauth { cancel = true; } else { f.step = 0; f.password.wipe(); } }
        });
    }
    if SIGNIN_PAGE.with(|c| c.replace(false)) { st.page = 3; st.sub = Some(super::settings::SIGNIN_SUB); st.add = None; return; }
    if cancel { st.add = None; return; }
    if let Some((acct, refresh)) = finish {
        // store the secret only now that sign-in worked
        let f = st.add.as_mut().unwrap();
        let stored = match acct.auth {
            AuthKind::Password => creds::store(&creds::target(&acct.id, "password"), &acct.imap_user, &f.password.0),
            AuthKind::OAuth(_) => match refresh { Some(rt) => creds::store(&creds::target(&acct.id, "refresh"), &acct.email, &rt), None => Ok(()) },
        };
        if let Err(e) = stored { f.error = e; return; }
        let reauth = f.reauth;
        st.add = None;
        match app.s.accounts.iter_mut().find(|a| a.id == acct.id) { Some(a) => *a = acct.clone(), None => app.s.accounts.push(acct.clone()) }
        app.apply_engine_settings(reauth);
        app.toast(if reauth { "Signed in again — syncing" } else { "Account added — syncing your mail" });
        if !reauth && app.s.accounts.len() == 1 { app.settings = None; }
    }
}

thread_local! { static SIGNIN_PAGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
fn st_page_to_signin() { SIGNIN_PAGE.with(|c| c.set(true)); }

// ---------------------------------------------------------------- edit

pub struct EditForm { acct: Account, password: Password }

impl EditForm { pub fn new(a: &Account) -> Self { EditForm { acct: a.clone(), password: Password::default() } } }

pub fn edit_form(ui: &mut Ui, app: &mut App) {
    let fill = glass(bg(2), app);
    let Some(st) = app.settings.as_mut() else { return };
    let Some(f) = st.edit.as_mut() else { return };
    let mut done: Option<bool> = None;
    heading(ui, &f.acct.email.clone(), "");
    group(ui, fill, |ui| {
        egui::Grid::new("edit").num_columns(2).spacing(vec2(12.0, 10.0)).show(ui, |ui| {
            ui.label("Your name"); ui.add(egui::TextEdit::singleline(&mut f.acct.name).desired_width(340.0)); ui.end_row();
            ui.label("Signature"); ui.add(egui::TextEdit::multiline(&mut f.acct.signature).desired_rows(3).desired_width(340.0)); ui.end_row();
            ui.label("Colour");
            ui.horizontal(|ui| {
                for c in COLORS {
                    let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::click());
                    ui.painter().circle_filled(r.center(), 12.0, egui::Color32::from_rgb(c[0], c[1], c[2]));
                    if f.acct.color == c { ui.painter().circle_stroke(r.center(), 14.0, egui::Stroke::new(2.0, TEXT)); }
                    if resp.clicked() { f.acct.color = c; }
                }
            });
            ui.end_row();
        });
        setting_row(ui, "Sync this account", "Turn off to pause it without removing it.", |ui| { switch(ui, &mut f.acct.enabled); });
        setting_row(ui, "Notifications", "", |ui| { switch(ui, &mut f.acct.notify); });
        setting_row(ui, "The server files sent mail by itself", "On for Gmail, Outlook and Yahoo. Off means Cosmos Mail puts a copy into Sent.", |ui| { switch(ui, &mut f.acct.server_saves_sent); });
    });
    egui::CollapsingHeader::new(RichText::new("Server settings").size(14.0)).show(ui, |ui| {
        egui::Grid::new("edit_srv").num_columns(2).spacing(vec2(10.0, 8.0)).show(ui, |ui| {
            ui.label("IMAP"); ui.horizontal(|ui| { ui.add(egui::TextEdit::singleline(&mut f.acct.imap_host).desired_width(220.0)); ui.add(egui::DragValue::new(&mut f.acct.imap_port).range(1..=65535)); sec_pick(ui, &mut f.acct.imap_sec); }); ui.end_row();
            ui.label("User name"); ui.add(egui::TextEdit::singleline(&mut f.acct.imap_user).desired_width(300.0)); ui.end_row();
            ui.label("SMTP"); ui.horizontal(|ui| { ui.add(egui::TextEdit::singleline(&mut f.acct.smtp_host).desired_width(220.0)); ui.add(egui::DragValue::new(&mut f.acct.smtp_port).range(1..=65535)); sec_pick(ui, &mut f.acct.smtp_sec); }); ui.end_row();
            ui.label("SMTP user"); ui.add(egui::TextEdit::singleline(&mut f.acct.smtp_user).hint_text("same as IMAP").desired_width(300.0)); ui.end_row();
            if f.acct.auth == AuthKind::Password {
                ui.label("New app password"); ui.add(egui::TextEdit::singleline(&mut f.password.0).password(true).hint_text("leave empty to keep").desired_width(300.0)); ui.end_row();
            }
        });
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if accent_pill(ui, "Save").clicked() { done = Some(true); }
        if chip(ui, "Cancel", false).clicked() { done = Some(false); }
    });
    match done {
        Some(true) => {
            trim(&mut f.acct);
            let mut restart = false;
            if !f.password.0.is_empty() {
                if let Err(e) = creds::store(&creds::target(&f.acct.id, "password"), &f.acct.imap_user, &f.password.0) { app.toast(e); return; }
                restart = true;
            }
            let f = st.edit.take().unwrap();
            if let Some(a) = app.s.accounts.iter_mut().find(|a| a.id == f.acct.id) {
                restart |= a.imap_host != f.acct.imap_host || a.imap_port != f.acct.imap_port || a.imap_user != f.acct.imap_user || a.imap_sec != f.acct.imap_sec;
                *a = f.acct;
            }
            app.apply_engine_settings(restart);
            app.toast("Account saved");
        }
        Some(false) => st.edit = None,
        None => {}
    }
}
