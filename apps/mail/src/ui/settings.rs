//! Settings, kept short: Accounts, Notifications, Appearance and "More" (Sync & storage, Reading &
//! privacy, Keyboard shortcuts, Default e-mail app, Sign-in apps for Google/Microsoft, About).

use egui::{RichText, Ui, vec2};

use super::*;
use super::accounts::{AccountForm, EditForm};
use crate::app::{App, Backdrop, Confirm, RemoteImages, Swipe};
use crate::keymap::{ACTIONS, Binding, Keymap};
use crate::mail::account::GOOGLE_SECRET_TARGET;
use crate::mail::{creds, util};

#[derive(Default)]
pub struct SettingsState {
    pub page: usize,
    /// Sub-page of "More".
    pub sub: Option<usize>,
    pub add: Option<AccountForm>,
    pub edit: Option<EditForm>,
    pub msg: String,
    google_secret: String,
}

impl SettingsState {
    pub fn add_account() -> Self { SettingsState { page: 0, add: Some(AccountForm::default()), ..Default::default() } }
}

const PAGES: [(&str, &str); 4] = [(ic::PEOPLE, "Accounts"), (ic::BELL, "Notifications"), (ic::PAINT, "Appearance"), (ic::MORE, "More")];

/// Sub-pages of "More": (icon, title, one-line description).
const MORE: [(&str, &str, &str); 6] = [
    (ic::SYNC, "Sync & storage", "How often to check and how much to keep"),
    (ic::SHIELD, "Reading & privacy", "Images, conversations, swipe actions"),
    (ic::KEYBOARD, "Keyboard shortcuts", "Change the keys for actions"),
    (ic::MAIL, "Default e-mail app", "Open e-mail links with Cosmos Mail"),
    (ic::KEY, "Sign-in apps", "Your own Google / Microsoft app for \"Sign in with\""),
    (ic::INFO, "About", "Version, storage used, performance test"),
];
pub const SIGNIN_SUB: usize = 4;

pub fn window(ctx: &egui::Context, app: &mut App) {
    if app.settings.is_none() { app.key_listen = None; return; }
    // with no account yet the add-account form is the welcome screen itself (ui::welcome)
    if app.s.accounts.is_empty() && app.settings.as_ref().is_some_and(|s| s.add.is_some()) { return; }
    let mut open = true;
    let screen = ctx.content_rect();
    // a fixed width and a height that follows the page (no resize grip, no empty space below)
    let w = 860.0_f32.min(screen.width() - 48.0);
    let max_h = (screen.height() - 140.0).max(240.0);
    egui::Window::new(bold("Settings", 22.0))
        .id(egui::Id::unique("settings_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .min_width(w)
        .max_width(w)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(egui::Frame::window(&ctx.global_style()).fill(bg(1)).corner_radius(26).inner_margin(24).stroke(egui::Stroke::new(1.0, MENU_EDGE)))
        .show(ctx, |ui| {
            let narrow = ui.available_width() < 640.0;
            let page = app.settings.as_ref().map(|s| s.page).unwrap_or(0);
            let mut pick: Option<usize> = None;
            let content = |ui: &mut Ui, app: &mut App| {
                egui::ScrollArea::vertical().id_salt(("settings", page)).auto_shrink([false, true]).max_height(max_h).show(ui, |ui| {
                    match page {
                        0 => accounts_page(ui, app),
                        1 => notifications(ui, app),
                        2 => appearance(ui, app),
                        _ => more(ui, app),
                    }
                });
            };
            if narrow {
                ui.horizontal_wrapped(|ui| { for (i, (_, name)) in PAGES.iter().enumerate() { if chip(ui, name, page == i).clicked() { pick = Some(i); } } });
                ui.add_space(16.0);
                content(ui, app);
            } else {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(200.0);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for (i, (icon, name)) in PAGES.iter().enumerate() {
                            let on = page == i;
                            let (r, resp) = ui.allocate_exact_size(vec2(200.0, 48.0), egui::Sense::click());
                            if on || resp.hovered() { ui.painter().rect_filled(r, PILL, if on { pal().accent_bg } else { bg(3) }); }
                            ui.painter().text(r.left_center() + vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, *icon, egui::FontId::proportional(17.0), if on { accent_text() } else { MUTED });
                            ui.painter().text(r.left_center() + vec2(48.0, 0.0), egui::Align2::LEFT_CENTER, *name, egui::FontId::proportional(15.0), if on { accent_text() } else { TEXT });
                            if resp.clicked() { pick = Some(i); }
                        }
                    });
                    ui.add_space(16.0);
                    ui.vertical(|ui| content(ui, app));
                });
            }
            if let Some(i) = pick {
                if let Some(s) = &mut app.settings { s.page = i; s.sub = None; s.msg.clear(); s.add = None; s.edit = None; }
                app.key_listen = None;
            }
        });
    if !open {
        // never leave a typed password in memory longer than needed
        app.settings = None;
        app.key_listen = None;
    }
}

/// One UI list group: radius 20, 16 px padding, 12 px apart.
pub fn group(ui: &mut Ui, fill: egui::Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(fill).corner_radius(20).inner_margin(16).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui); });
    ui.add_space(12.0);
}

// ---------------------------------------------------------------- more

fn more(ui: &mut Ui, app: &mut App) {
    let sub = app.settings.as_ref().and_then(|s| s.sub);
    let Some(sub) = sub else {
        heading(ui, "More", "");
        for (i, (icon, title, desc)) in MORE.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), egui::Sense::click());
            ui.painter().rect_filled(r, 20.0, if resp.hovered() { bg(3) } else { glass(bg(2), app) });
            ui.painter().text(r.left_center() + vec2(20.0, 0.0), egui::Align2::LEFT_CENTER, *icon, egui::FontId::proportional(18.0), MUTED);
            ui.painter().text(r.left_center() + vec2(56.0, -10.0), egui::Align2::LEFT_CENTER, *title, egui::FontId::proportional(15.0), TEXT);
            ui.painter().text(r.left_center() + vec2(56.0, 10.0), egui::Align2::LEFT_CENTER, *desc, egui::FontId::proportional(13.0), MUTED);
            ui.painter().text(r.right_center() - vec2(20.0, 0.0), egui::Align2::RIGHT_CENTER, "\u{E76C}", egui::FontId::proportional(12.0), MUTED);
            if resp.clicked() { if let Some(s) = &mut app.settings { s.sub = Some(i); s.msg.clear(); } }
            ui.add_space(8.0);
        }
        if app.upd.settings_card(ui) { app.quit = true; }
        return;
    };
    if chip(ui, &format!("{}  More", ic::BACK), false).clicked() { if let Some(s) = &mut app.settings { s.sub = None; } app.key_listen = None; return; }
    ui.add_space(12.0);
    match sub {
        0 => sync_page(ui, app),
        1 => privacy(ui, app),
        2 => shortcuts(ui, app),
        3 => default_app(ui, app),
        4 => signin_apps(ui, app),
        _ => about(ui, app),
    }
}

// ---------------------------------------------------------------- accounts

fn accounts_page(ui: &mut Ui, app: &mut App) {
    if app.settings.as_ref().is_some_and(|s| s.add.is_some()) { super::accounts::add_form(ui, app); return; }
    if app.settings.as_ref().is_some_and(|s| s.edit.is_some()) { super::accounts::edit_form(ui, app); return; }
    heading(ui, "Accounts", "Passwords and sign-ins are stored in Windows Credential Manager, never in a file.");
    for a in app.s.accounts.clone() {
        let st = app.status.get(&a.id).cloned().unwrap_or_default();
        group(ui, glass(bg(2), app), |ui| {
            ui.horizontal(|ui| {
                avatar(ui, &a.email, 40.0, false);
                ui.vertical(|ui| {
                    ui.label(bold(&a.email, 15.0));
                    let how = match a.auth { crate::mail::account::AuthKind::Password => "App password".to_string(), crate::mail::account::AuthKind::OAuth(p) => format!("Signed in with {}", p.name()) };
                    ui.label(RichText::new(format!("{} · {how}{}", crate::mail::account::preset(&a.provider).label, if a.enabled { "" } else { " · paused" })).size(13.0).color(MUTED));
                    if st.error { ui.label(RichText::new(&st.text).size(13.0).color(DANGER)); }
                    else if st.last_ok > 0 { ui.label(RichText::new(format!("Synced {}{}", util::short_date(st.last_ok), if st.push { " · push on" } else { "" })).size(13.0).color(MUTED)); }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button(RichText::new(ic::MORE).size(16.0), |ui| {
                        one_ui_menu(ui);
                        if ui.button(format!("{}   Sign in again", ic::KEY)).clicked() { if let Some(s) = &mut app.settings { s.add = Some(AccountForm::reauth(&a)); } ui.close(); }
                        if ui.button(RichText::new(format!("{}   Remove", ic::DELETE)).color(DANGER)).clicked() { app.confirm = Some(Confirm::RemoveAccount(a.id.clone())); ui.close(); }
                    });
                    if st.auth_failed && accent_pill(ui, "Sign in again").clicked() { if let Some(s) = &mut app.settings { s.add = Some(AccountForm::reauth(&a)); } }
                    else if !st.auth_failed && chip(ui, "Edit", false).clicked() { if let Some(s) = &mut app.settings { s.edit = Some(EditForm::new(&a)); } }
                });
            });
        });
    }
    ui.add_space(4.0);
    if accent_pill(ui, &format!("{}  Add account", ic::ADD)).clicked() { if let Some(s) = &mut app.settings { s.add = Some(AccountForm::default()); } }
}

/// Remove an account: workers stop, secrets and cached mail are deleted (nothing on the server).
pub fn remove_account(app: &mut App, id: &str) {
    app.s.accounts.retain(|a| a.id != id);
    app.open = None;
    app.compose = app.compose.take().filter(|c| c.account != id);
    // stop its workers first, or a sync in progress writes the deleted mails back
    app.apply_engine_settings(false);
    creds::delete_account(id);
    crate::mail::oauth::forget(id);
    app.db.delete_account(id);
    super::compose::delete_drafts(&app.db, id);
    app.set_scope(crate::mail::store::Scope::Unified);
    app.toast("Account removed");
}

// ---------------------------------------------------------------- sync

fn pick<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (v, label) in options { if chip(ui, label, *value == *v).clicked() && *value != *v { *value = *v; changed = true; } }
    });
    changed
}

fn sync_page(ui: &mut Ui, app: &mut App) {
    heading(ui, "Sync & storage", "");
    let fill = glass(bg(2), app);
    let mut restart = false;
    let mut changed = false;
    group(ui, fill, |ui| {
        setting_row(ui, "Instant new mail", "New mail shows up within seconds, without using battery while waiting.", |ui| { if switch(ui, &mut app.s.push).changed() { restart = true; } });
        ui.label(RichText::new("Check other folders every").size(14.0));
        changed |= pick(ui, &mut app.s.interval_min, &[(5, "5 min"), (15, "15 min"), (30, "30 min"), (60, "1 hour")]);
        ui.label(RichText::new("Less often with battery saver on.").size(13.0).color(MUTED));
    });
    group(ui, fill, |ui| {
        ui.label(RichText::new("Messages to download per folder at first").size(14.0));
        changed |= pick(ui, &mut app.s.initial, &[(250, "250"), (1000, "1,000"), (5000, "5,000"), (100_000, "All")]);
        ui.add_space(8.0);
        ui.label(RichText::new("Get new messages ready ahead of time").size(14.0));
        changed |= pick(ui, &mut app.s.prefetch, &[(0, "Off"), (20, "Newest 20"), (40, "Newest 40"), (100, "Newest 100")]);
        ui.label(RichText::new("Opens them instantly. Paused on phone data and battery saver.").size(13.0).color(MUTED));
        ui.add_space(8.0);
        ui.label(RichText::new("Space for downloaded mail").size(14.0));
        changed |= pick(ui, &mut app.s.cache_mb, &[(256, "256 MB"), (512, "512 MB"), (1024, "1 GB"), (4096, "4 GB")]);
    });
    group(ui, fill, |ui| {
        ui.label(bold(format!("{}  Phone hotspot", ic::PHONE), 15.0));
        ui.label(RichText::new("On your phone's hotspot only the message list updates; messages load when you open them.").size(13.0).color(MUTED));
        ui.label(RichText::new(if app.metered { "Right now: metered connection." } else { "Right now: unmetered connection." }).size(13.0).color(accent_text()));
    });
    if chip(ui, &format!("{}  Sync now", ic::SYNC), false).clicked() { app.sync_now(); }
    if restart || changed { app.apply_engine_settings(restart); }
}

// ---------------------------------------------------------------- notifications

fn notifications(ui: &mut Ui, app: &mut App) {
    heading(ui, "Notifications", "");
    let fill = glass(bg(2), app);
    let mut save = false;
    group(ui, fill, |ui| {
        setting_row(ui, "New mail notifications", "A Windows notification for each new message.", |ui| save |= switch(ui, &mut app.s.notify).changed());
        setting_row(ui, "Show a preview", "Subject and first line in the notification.", |ui| save |= switch(ui, &mut app.s.notify_preview).changed());
        setting_row(ui, "Sound", "", |ui| save |= switch(ui, &mut app.s.notify_sound).changed());
        setting_row(ui, "Keep running after closing", "Stays by the clock so new mail still arrives.", |ui| save |= switch(ui, &mut app.s.tray).changed());
        let mut sw = crate::sys::start_with_windows();
        setting_row(ui, "Start with Windows", "Starts quietly by the clock.", |ui| { if switch(ui, &mut sw).changed() { crate::sys::set_start_with_windows(sw); } });
    });
    if chip(ui, "Send a test notification", false).clicked() {
        crate::sys::ensure_start_menu_shortcut();
        crate::notify::toast(app.hwnd, "Cosmos Mail", &["Notifications work.".into()], "galaxymail:inbox", app.s.notify_sound);
    }
    if save { app.save_settings(); app.update_tray(); if app.s.notify { crate::sys::ensure_start_menu_shortcut(); } }
}

// ---------------------------------------------------------------- privacy & reading

fn privacy(ui: &mut Ui, app: &mut App) {
    heading(ui, "Reading & privacy", "");
    let fill = glass(bg(2), app);
    let mut save = false;
    group(ui, fill, |ui| {
        ui.label(bold("Remote images", 15.0));
        ui.label(RichText::new("Pictures from the internet tell senders when you opened their mail.").size(13.0).color(MUTED));
        save |= pick(ui, &mut app.s.remote_images, &[(RemoteImages::Ask, "Ask first"), (RemoteImages::Always, "Always show"), (RemoteImages::Never, "Never")]);
        if !app.s.trusted_senders.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("Always load images from:").size(13.0));
            let mut remove = None;
            for s in &app.s.trusted_senders {
                ui.horizontal(|ui| { ui.label(RichText::new(s).size(13.0)); if chip(ui, "Remove", false).clicked() { remove = Some(s.clone()); } });
            }
            if let Some(r) = remove { app.s.trusted_senders.remove(&r); save = true; }
        }
    });
    group(ui, fill, |ui| {
        setting_row(ui, "Conversation view", "Group replies into one conversation.", |ui| { if switch(ui, &mut app.s.conversations).changed() { save = true; app.list_dirty = true; app.open = None; } });
        setting_row(ui, "Mark as read when opened", "", |ui| save |= switch(ui, &mut app.s.mark_read_on_open).changed());
    });
    group(ui, fill, |ui| {
        ui.label(bold("Swipe actions", 15.0));
        ui.label(RichText::new("Swipe a message left").size(13.5));
        let opts: Vec<(Swipe, &str)> = Swipe::ALL.iter().map(|s| (*s, s.name())).collect();
        save |= pick(ui, &mut app.s.swipe_left, &opts);
        ui.label(RichText::new("Swipe a message right").size(13.5));
        save |= pick(ui, &mut app.s.swipe_right, &opts);
    });
    if save { app.save_settings(); }
}

// ---------------------------------------------------------------- appearance

fn appearance(ui: &mut Ui, app: &mut App) {
    heading(ui, "Appearance", "Shared by every Cosmos Suite app. Changes apply instantly.");
    let fill = glass(bg(2), app);
    group(ui, fill, |ui| {
        ui.label(bold("Window material", 15.0));
        ui.horizontal(|ui| {
            for b in Backdrop::ALL {
                let enabled = b == Backdrop::Solid || app.translucent_ok;
                ui.add_enabled_ui(enabled, |ui| {
                    if chip(ui, b.name(), app.backdrop == b).clicked() { app.backdrop = b; crate::app::save_look(app.backdrop, app.palette); }
                });
            }
        });
        ui.label(RichText::new("Solid (true black) uses the least power. Mica tints panels with your wallpaper; Acrylic is frosted glass.").color(MUTED).size(13.0));
    });
    group(ui, fill, |ui| {
        ui.label(bold("Colours", 15.0));
        ui.horizontal_wrapped(|ui| {
            for (i, n) in PALETTE_NAMES.iter().enumerate() {
                let p = &PALETTES[i];
                let (r, resp) = ui.allocate_exact_size(vec2(170.0, 74.0), egui::Sense::click());
                let on = app.palette == i;
                ui.painter().rect_filled(r, 14.0, p.bg[1]);
                ui.painter().rect_stroke(r, 14.0, egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { p.accent } else { p.line }), egui::StrokeKind::Inside);
                ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(44.0, 20.0)), PILL, p.accent);
                ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(62.0, 12.0), vec2(44.0, 20.0)), PILL, p.bg[3]);
                ui.painter().text(r.min + vec2(12.0, 44.0), egui::Align2::LEFT_TOP, *n, egui::FontId::proportional(12.5), TEXT);
                if resp.clicked() && !on {
                    app.palette = i;
                    set_palette(i);
                    apply_visuals(ui.ctx());
                    crate::app::save_look(app.backdrop, app.palette);
                }
            }
        });
    });
}

// ---------------------------------------------------------------- shortcuts

fn label_of(id: &str) -> &'static str { ACTIONS.iter().find(|a| a.0 == id).map(|a| a.1).unwrap_or("?") }

fn shortcuts(ui: &mut Ui, app: &mut App) {
    heading(ui, "Keyboard shortcuts", "Click a shortcut, then press the new keys. Esc cancels.");
    let mut msg = app.settings.as_ref().map(|s| s.msg.clone()).unwrap_or_default();
    if let Some(action) = app.key_listen {
        let got = ui.ctx().input(|i| i.events.iter().find_map(|e| match e {
            egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
            _ => None,
        }));
        if let Some((key, mods)) = got {
            if key == egui::Key::Escape && mods.is_none() {
                app.key_listen = None;
            } else {
                let b = Binding::new(egui::Modifiers { command: mods.command || mods.ctrl, ctrl: mods.command || mods.ctrl, ..mods }, key);
                msg.clear();
                if let Some(owner) = app.keymap.owner(&b).filter(|o| *o != action) {
                    if let Some(v) = app.keymap.map.get_mut(owner) { v.retain(|x| *x != b); }
                    msg = format!("{} was moved from “{}”.", b.label(), label_of(owner));
                }
                if let Some(v) = app.keymap.map.get_mut(action) { v.clear(); v.push(b); }
                app.key_listen = None;
                app.save_settings();
            }
            ui.ctx().input_mut(|i| i.events.clear());
        }
    }
    ui.horizontal(|ui| {
        if chip(ui, "Reset all to defaults", false).clicked() { app.keymap = Keymap::defaults(); app.key_listen = None; app.save_settings(); msg = "All shortcuts reset.".into(); }
        if !msg.is_empty() { ui.label(RichText::new(&msg).color(accent_text()).size(13.0)); }
    });
    let mut cat = "";
    for (id, label, category, _) in ACTIONS {
        if *category != cat {
            cat = category;
            ui.add_space(16.0);
            ui.label(bold(*category, 13.0).color(MUTED));
        }
        ui.horizontal(|ui| {
            ui.add_sized(vec2(240.0, 36.0), egui::Label::new(RichText::new(*label).size(14.0)).wrap());
            let listening = app.key_listen == Some(*id);
            let keys = app.keymap.map.get(id).cloned().unwrap_or_default();
            let text = if listening { "Press keys…".to_string() } else if keys.is_empty() { "—".into() } else { keys.iter().map(|b| b.label()).collect::<Vec<_>>().join("  ·  ") };
            let b = egui::Button::new(RichText::new(text).size(13.0).color(if listening { pal().on_accent } else { TEXT }))
                .fill(if listening { accent() } else { bg(3) }).corner_radius(PILL).min_size(vec2(170.0, 36.0));
            if ui.add(b).clicked() { app.key_listen = Some(*id); msg.clear(); }
            let def = Keymap::defaults().map.get(id).cloned().unwrap_or_default();
            if keys != def && chip(ui, "Reset", false).clicked() {
                for b in &def { if let Some(o) = app.keymap.owner(b) { if let Some(v) = app.keymap.map.get_mut(o) { v.retain(|x| x != b); } } }
                app.keymap.map.insert(id, def);
                app.save_settings();
            }
        });
    }
    if let Some(s) = &mut app.settings { s.msg = msg; }
}

// ---------------------------------------------------------------- sign-in apps (OAuth client IDs)

fn signin_apps(ui: &mut Ui, app: &mut App) {
    heading(ui, "Sign-in apps", "\"Sign in with Google/Microsoft\" needs an app registration of your own. Cosmos Mail has no built-in client ID.");
    let fill = glass(bg(2), app);
    let mut save = false;
    group(ui, fill, |ui| {
        ui.label(bold("Google (Gmail)", 15.0));
        ui.label(RichText::new("Google Cloud Console → APIs & Services → Credentials → Create OAuth client ID → Application type \"Desktop app\". Enable the Gmail API and add yourself as a test user. Paste the client ID and client secret here. Step-by-step: HOW TO USE.md.").size(13.0).color(MUTED));
        ui.horizontal(|ui| { ui.label("Client ID"); save |= ui.add(egui::TextEdit::singleline(&mut app.s.google_client_id).desired_width(420.0).hint_text("….apps.googleusercontent.com")).changed(); });
        let has_secret = creds::load(GOOGLE_SECRET_TARGET).is_some();
        let st = app.settings.as_mut().unwrap();
        ui.horizontal(|ui| {
            ui.label("Client secret");
            ui.add(egui::TextEdit::singleline(&mut st.google_secret).password(true).desired_width(300.0).hint_text(if has_secret { "saved in Credential Manager" } else { "GOCSPX-…" }));
            if !st.google_secret.is_empty() && chip(ui, "Save", true).clicked() {
                let r = creds::store(GOOGLE_SECRET_TARGET, "google", st.google_secret.trim());
                st.google_secret.clear();
                st.msg = match r { Ok(()) => "Google client secret saved in Credential Manager.".into(), Err(e) => e };
                save = true;
            }
        });
        if chip(ui, &format!("{}  Open Google Cloud Console", ic::GLOBE), false).clicked() { crate::sys::open_uri("https://console.cloud.google.com/apis/credentials"); }
    });
    group(ui, fill, |ui| {
        ui.label(bold("Microsoft (Outlook.com / Microsoft 365)", 15.0));
        ui.label(RichText::new("Microsoft Entra admin center → App registrations → New registration → \"Accounts in any organizational directory and personal Microsoft accounts\". Add platform \"Mobile and desktop applications\" with redirect URI http://localhost. API permissions: IMAP.AccessAsUser.All, SMTP.Send, offline_access. Paste the Application (client) ID here.").size(13.0).color(MUTED));
        ui.horizontal(|ui| { ui.label("Client ID"); save |= ui.add(egui::TextEdit::singleline(&mut app.s.microsoft_client_id).desired_width(420.0).hint_text("00000000-0000-0000-0000-000000000000")).changed(); });
        if chip(ui, &format!("{}  Open App registrations", ic::GLOBE), false).clicked() { crate::sys::open_uri("https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade"); }
    });
    if let Some(s) = &app.settings { if !s.msg.is_empty() { ui.label(RichText::new(&s.msg).color(accent_text()).size(13.0)); } }
    if save { *app.engine.shared.clients.write().unwrap() = app.s.clients(); app.save_settings(); }
}

// ---------------------------------------------------------------- default app

fn default_app(ui: &mut Ui, app: &mut App) {
    heading(ui, "Default e-mail app", "E-mail links and the other Cosmos apps open Cosmos Mail.");
    group(ui, glass(bg(2), app), |ui| {
        let default = crate::sys::is_default_mailto();
        let registered = crate::sys::mailto_registered();
        ui.label(RichText::new(if default { "Cosmos Mail is your e-mail app." } else if registered { "Registered — pick Cosmos Mail for MAILTO in Windows Settings." } else { "Not registered yet." }).size(14.0));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if accent_pill(ui, "Set as default").clicked() {
                match crate::sys::register_mailto() { Ok(()) => app.toast("Windows Settings opened: choose Cosmos Mail for MAILTO."), Err(e) => app.toast(e) }
            }
            if registered && chip(ui, "Unregister", false).clicked() { crate::sys::unregister_mailto(); app.toast("Cosmos Mail was removed from Default apps."); }
        });
        ui.label(RichText::new("Windows 11 asks you to confirm the choice in Settings → Apps → Default apps. Only your user account is changed.").size(13.0).color(MUTED));
    });
}

// ---------------------------------------------------------------- about

fn about(ui: &mut Ui, app: &mut App) {
    heading(ui, "About Cosmos Mail", concat!("Version ", env!("CARGO_PKG_VERSION"), " · part of Cosmos Suite"));
    group(ui, glass(bg(2), app), |ui| {
        let db = crate::mail::store::db_path();
        let size = std::fs::metadata(&db).map(|m| m.len()).unwrap_or(0) + std::fs::metadata(db.with_extension("db-wal")).map(|m| m.len()).unwrap_or(0);
        ui.label(RichText::new(format!("Downloaded mail: {}", util::size_label(size))).size(14.0));
        ui.label(RichText::new(crate::mail::data_dir().display().to_string()).size(13.0).color(MUTED));
        ui.horizontal(|ui| {
            if chip(ui, "Open data folder", false).clicked() {
                let d = crate::mail::data_dir();
                if crate::sys::launch("GalaxyFiles", "Cosmos Files", &[d.as_os_str().to_owned()]).is_err() { crate::sys::open_path(&d); }
            }
            if chip(ui, "Free space (remove downloaded bodies)", false).clicked() { app.db.trim_bodies(0); app.list_dirty = true; app.toast("Downloaded message bodies removed; they load again when opened."); }
        });
    });
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Performance test", 15.0));
        ui.label(RichText::new("Start GalaxyMail.exe --perf to log start time, frame times, memory, CPU and open-message time once per second to perf.jsonl in the data folder. Ctrl+Shift+P shows a live overlay.").size(13.0).color(MUTED));
    });
}
