//! Adding an account: pick the provider (presets from the laptop app), then name, address and an
//! app password. The sign-in is tested (IMAP + SMTP) before anything is stored; the password goes
//! straight into the Keystore-encrypted storage on the Java side.

use std::sync::{Arc, Mutex};

use egui::{RichText, Ui};
use galaxykit::icons::Icon;
use galaxykit::jvm::{self, ui_call};
use galaxykit::text::{self, Kind};
use galaxykit::theme::*;
use galaxykit::widgets::*;
use galaxykit::Kit;
use mailengine::account::{self, Account, PRESETS};
use mailengine::net::Security;
use serde_json::json;

pub struct Setup {
    pub preset: Option<usize>,
    pub name: String,
    pub email: String,
    pub password: String,
    imap_host: String,
    imap_port: String,
    smtp_host: String,
    smtp_port: String,
    smtp_starttls: bool,
    pub testing: Arc<Mutex<Option<Result<Account, String>>>>,
    pub busy: bool,
    pub error: String,
}

pub enum Act { None, Back, Done(Account, String) }

impl Setup {
    pub fn new() -> Setup {
        Setup { preset: None, name: String::new(), email: String::new(), password: String::new(), imap_host: String::new(), imap_port: "993".into(),
                smtp_host: String::new(), smtp_port: "465".into(), smtp_starttls: false, testing: Arc::default(), busy: false, error: String::new() }
    }

    fn account(&self) -> Account {
        let p = &PRESETS[self.preset.unwrap_or(PRESETS.len() - 1)];
        let mut a = Account { id: mailengine::util::rand_id(8), name: self.name.trim().to_string(), email: self.email.trim().to_string(), ..Default::default() };
        a.apply_preset(p);
        if p.key == "other" {
            if !self.imap_host.trim().is_empty() { a.imap_host = self.imap_host.trim().into(); }
            a.imap_port = self.imap_port.trim().parse().unwrap_or(993);
            a.imap_sec = if a.imap_port == 143 { Security::StartTls } else { Security::Tls };
            if !self.smtp_host.trim().is_empty() { a.smtp_host = self.smtp_host.trim().into(); }
            a.smtp_port = self.smtp_port.trim().parse().unwrap_or(465);
            a.smtp_sec = if self.smtp_starttls || a.smtp_port == 587 { Security::StartTls } else { Security::Tls };
        }
        let palette = [[0x3E, 0x91, 0xFF], [0x4C, 0xD9, 0x7B], [0xFF, 0x8A, 0x65], [0xB3, 0x88, 0xFF], [0xFF, 0xC8, 0x57]];
        a.color = palette[(a.email.len()) % palette.len()];
        a
    }

    /// Back to the provider list: a sign-in that still runs no longer adds an account.
    pub fn cancel(&mut self) {
        self.preset = None;
        self.error.clear();
        if std::mem::take(&mut self.busy) { self.testing = Arc::default(); }
    }

    pub fn ui(&mut self, ui: &mut Ui, kit: &mut Kit) -> Act {
        if let Some(r) = self.testing.lock().unwrap().take() {
            self.busy = false;
            match r {
                Ok(a) => { let pw = std::mem::take(&mut self.password); return Act::Done(a, pw); }
                Err(e) => self.error = e,
            }
        }
        let Some(pi) = self.preset else {
            if header(ui, "Add account", true) { return Act::Back; }
            muted(ui, "Cosmos Mail signs in with an app password from your provider. Your normal password usually doesn't work for mail apps.");
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (i, p) in PRESETS.iter().enumerate() {
                    if nav_row(ui, Icon::Mail, p.label, "").clicked() { self.preset = Some(i); }
                }
            });
            return Act::None;
        };
        let p = &PRESETS[pi];
        if header(ui, p.label, true) { self.cancel(); return Act::None; }
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            muted(ui, p.help);
            if !p.app_password_url.is_empty() && flat_button(ui, "Get an app password").clicked() {
                ui_call("open_url", json!({ "href": p.app_password_url }));
            }
        });
        ui.add_space(10.0);
        if text::field(ui, &mut kit.text, "s_name", &mut self.name, Kind::Text, "Your name", "next").action.is_some() { kit.text.focus("s_email"); }
        if text::field(ui, &mut kit.text, "s_email", &mut self.email, Kind::Email, "E-mail address", "next").action.is_some() { kit.text.focus("s_pw"); }
        let pw = text::field(ui, &mut kit.text, "s_pw", &mut self.password, Kind::Password, "App password", "done");
        if pw.action.is_some() { if p.key == "other" { kit.text.focus("s_imap"); } else { kit.text.end(); } }
        if p.key == "other" {
            section(ui, "Servers");
            if text::field(ui, &mut kit.text, "s_imap", &mut self.imap_host, Kind::Url, "Incoming (IMAP) server, e.g. imap.example.com", "next").action.is_some() { kit.text.focus("s_imap_port"); }
            if text::field(ui, &mut kit.text, "s_imap_port", &mut self.imap_port, Kind::Number, "IMAP port (993)", "next").action.is_some() { kit.text.focus("s_smtp"); }
            if text::field(ui, &mut kit.text, "s_smtp", &mut self.smtp_host, Kind::Url, "Outgoing (SMTP) server, e.g. smtp.example.com", "next").action.is_some() { kit.text.focus("s_smtp_port"); }
            if text::field(ui, &mut kit.text, "s_smtp_port", &mut self.smtp_port, Kind::Number, "SMTP port (465 or 587)", "done").action.is_some() { kit.text.end(); }
            switch_row(ui, "STARTTLS for sending", "Usually with port 587", &mut self.smtp_starttls);
        }
        if !self.error.is_empty() {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(&self.error).color(WARN).size(15.0)).wrap());
        }
        ui.add_space(12.0);
        if self.busy {
            ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Signing in…").color(MUTED)); });
        } else if primary(ui, "Sign in").clicked() {
            kit.text.end();
            if !self.email.contains('@') || self.password.is_empty() {
                self.error = "Enter your e-mail address and the app password.".into();
            } else {
                self.error.clear();
                self.busy = true;
                let (a, pw, slot) = (self.account(), self.password.clone(), self.testing.clone());
                std::thread::spawn(move || {
                    let r = account::test(&a, &pw).map(|_| a);
                    *slot.lock().unwrap() = Some(r);
                    jvm::repaint();
                });
            }
        }
        Act::None
    }
}
