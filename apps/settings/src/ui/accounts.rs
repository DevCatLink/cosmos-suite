//! Accounts: who's signed in, and links for the account itself (Cosmos Settings never handles
//! passwords, PINs or sign-in options).

use egui::{RichText, Ui};

use super::*;

fn display_name() -> String {
    use windows::Win32::Security::Authentication::Identity::*;
    let mut buf = [0u16; 256];
    let mut n = buf.len() as u32;
    let ok = unsafe { GetUserNameExW(NameDisplay, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n) } != 0;
    if ok && n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { std::env::var("USERNAME").unwrap_or_default() }
}

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Your account", |ui, _app| {
        let name = display_name();
        let user = std::env::var("USERNAME").unwrap_or_default();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 32.0, pal().accent_bg);
            let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, initial, egui::FontId::proportional(28.0), pal().accent_text);
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                ui.label(bold(&name, 20.0));
                ui.label(muted(format!("Signed in as {user}")));
            });
        });
        sep(ui);
        row(ui, "Your info", "Picture and Microsoft account.", |ui| link(ui, "Open in Windows Settings", "ms-settings:yourinfo"));
    });
    section(ui, app, "Sign-in options", |ui, _app| {
        ui.label(RichText::new("Windows Hello, PIN, password and security key. Cosmos Settings never asks for or stores a password.").size(13.0).color(MUTED));
        row(ui, "Sign-in options", "", |ui| link(ui, "Open in Windows Settings", "ms-settings:signinoptions"));
    });
    section(ui, app, "More", |ui, _app| {
        let links = [("Email & accounts", "Accounts other apps use.", "ms-settings:emailandaccounts"),
            ("Windows backup", "Apps, settings and passwords in your Microsoft account.", "ms-settings:backup"),
            ("Family", "", "ms-settings:family-group"), ("Other users", "", "ms-settings:otherusers")];
        for (i, (t, s, uri)) in links.iter().enumerate() {
            if i > 0 { sep(ui); }
            row(ui, t, s, |ui| link(ui, "Open in Windows Settings", uri));
        }
    });
}
