//! Settings window (from the tray): shortcut, ways to start, selection defaults, text
//! recognition languages, privacy, startup and the suite look. The UI edits copies of the
//! config; main.rs applies whatever changed.

use egui::{RichText, Stroke, Ui, vec2};

use crate::config::{Backdrop, Config, DefaultAction, Hotkey, Mode, Side, SuiteLook};
use crate::ui::{PALETTES, R_CARD, WARNING, bold, gradient_button, ic, pal, segmented, switch};

pub struct SettingsState {
    /// Waiting for the user to press a new shortcut.
    pub recording: bool,
    /// Why the shortcut in use differs from the chosen one (taken by another app).
    pub hotkey_note: Option<String>,
    pub ocr_current: Option<String>,
    pub ocr_all: Vec<String>,
    pub autostart: bool,
}

pub enum SettingsCmd {
    /// Open a URL, ms-settings: page or folder.
    Open(String),
    Record(bool),
    /// Try the selection overlay now.
    TryIt,
}

/// One UI card: section title above (13 semibold, secondary), content in a #171717 card.
fn card(ui: &mut Ui, title: &str, icon: &str, body: impl FnOnce(&mut Ui)) {
    let p = pal();
    ui.add_space(24.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new(icon).color(p.muted).size(13.0));
        ui.label(bold(title, 13.0).color(p.muted));
    });
    ui.add_space(8.0);
    egui::Frame::new().fill(p.item).corner_radius(R_CARD).inner_margin(egui::Margin::symmetric(24, 16)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        body(ui);
    });
}

/// A row with a label (and optional description) on the left and a control on the right.
/// List rows are at least 48 px; the description wraps under the label instead of pushing the control off.
fn row(ui: &mut Ui, label: &str, desc: Option<&str>, control: impl FnOnce(&mut Ui)) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        let text_w = (ui.available_width() - 200.0).max(220.0);
        ui.vertical(|ui| {
            ui.set_max_width(text_w);
            ui.label(RichText::new(label).color(p.text).size(15.0));
            if let Some(d) = desc { ui.label(RichText::new(d).color(p.muted).size(13.0)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}

fn pill(ui: &mut Ui, text: &str) -> bool {
    let p = pal();
    ui.add(egui::Button::new(RichText::new(text).color(p.text).size(13.0)).fill(p.raised).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 36.0))).clicked()
}

pub fn ui(ui: &mut Ui, cfg: &mut Config, look: &mut SuiteLook, st: &mut SettingsState, active: Option<Hotkey>) -> Vec<SettingsCmd> {
    let p = pal();
    let mut cmds = Vec::new();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // content column capped at 720 px and centred when the window is wider
        let side = ((ui.available_width() - 720.0) * 0.5).max(24.0);
        let col_w = ui.available_width() - side * 2.0;
        ui.add_space(24.0);
        ui.horizontal_top(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
            ui.set_width(col_w);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(bold("Cosmos Select", 28.0).color(p.text));
                    ui.label(RichText::new("Circle anything on your screen to search, copy or translate it").color(p.muted));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if gradient_button(ui, RichText::new(format!("{}  Try it", ic::SEARCH)), 44.0).clicked() { cmds.push(SettingsCmd::TryIt); }
                });
            });

            card(ui, "Shortcut", ic::KEYBOARD, |ui| {
                let now = active.map(|h| h.label()).unwrap_or_else(|| "None (taken by another app)".into());
                row(ui, "Start selecting with", Some("Works everywhere, also in full-screen apps"), |ui| {
                    ui.label(bold(now, 15.0).color(p.accent_text));
                });
                if let Some(n) = &st.hotkey_note { ui.label(RichText::new(format!("{}  {n}", ic::WARNING)).color(WARNING).size(13.0)); }
                ui.horizontal_wrapped(|ui| {
                    for h in [Hotkey::DEFAULT, Hotkey::FALLBACK, Hotkey { mods: crate::config::MOD_CONTROL | crate::config::MOD_SHIFT, vk: 0x20 }] {
                        let sel = cfg.hotkey == h;
                        let (fill, col) = if sel { (p.accent_bg, p.accent_text) } else { (p.raised, p.text) };
                        if ui.add(egui::Button::new(RichText::new(h.label()).color(col).size(13.0)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 36.0))).clicked() {
                            cfg.hotkey = h;
                        }
                    }
                    let label = if st.recording { "Press the new shortcut… (Esc cancels)" } else { "Record your own…" };
                    if pill(ui, label) { cmds.push(SettingsCmd::Record(!st.recording)); }
                });
                row(ui, "Print key opens Cosmos Select", Some("Instead of Windows' Snipping Tool, which stays on Win + Shift + S"), |ui| { switch(ui, &mut cfg.print_key); });
                row(ui, "Right Ctrl tap opens Cosmos Select", Some("Tap and release Right Ctrl on its own; Right Ctrl + C, V … keep working"), |ui| { switch(ui, &mut cfg.rctrl_tap); });
                if cfg.rctrl_tap {
                    row(ui, "Tap must be shorter than", None, |ui| {
                        segmented(ui, &mut cfg.rctrl_tap_ms, &[(250, "250 ms"), (400, "400 ms"), (600, "600 ms")]);
                    });
                }
            });

            card(ui, "Ways to start", ic::PEN, |ui| {
                row(ui, "Edge handle", Some("A slim blue handle on the screen edge: tap it with a finger or pen"), |ui| { switch(ui, &mut cfg.edge_handle); });
                if cfg.edge_handle {
                    row(ui, "Handle side", Some("Drag the handle up or down to move it"), |ui| {
                        segmented(ui, &mut cfg.edge_side, &[(Side::Left, "Left"), (Side::Right, "Right")]);
                    });
                }
                row(ui, "Tray icon", Some("Click the Cosmos Select icon in the taskbar corner"), |_| {});
                row(ui, "Pen button", Some("Pen & Windows Ink → pen shortcuts → \"Open a specific app\" → GalaxySelect.exe"), |ui| {
                    if pill(ui, "Pen settings") { cmds.push(SettingsCmd::Open("ms-settings:pen".into())); }
                });
                ui.label(RichText::new("Starting GalaxySelect.exe again (pen, Start menu, Cosmos Taskbar) always opens a new selection.").color(p.muted).size(12.0));
            });

            card(ui, "Selecting", ic::CIRCLE, |ui| {
                row(ui, "Start in", None, |ui| {
                    segmented(ui, &mut cfg.start_mode, &[(Mode::Circle, "Circle"), (Mode::Rectangle, "Box"), (Mode::Text, "Text")]);
                });
                ui.label(RichText::new("Default action (highlighted, also runs with Enter)").color(p.text).size(15.0));
                ui.add_space(2.0);
                let opts: Vec<(DefaultAction, &str)> = DefaultAction::ALL.iter().map(|a| (*a, a.name())).collect();
                segmented(ui, &mut cfg.default_action, &opts);
                ui.label(RichText::new("Hold the pen's barrel button while drawing to draw a box instead of a circle.").color(p.muted).size(12.0));
            });

            card(ui, "Text recognition", ic::TEXT, |ui| {
                let cur = st.ocr_current.clone().unwrap_or_else(|| "No recognition language installed".into());
                row(ui, "Reading text in", Some("Windows picks the first of your languages that it can read"), |ui| { ui.label(bold(cur, 14.0).color(p.accent_text)); });
                if !st.ocr_all.is_empty() {
                    ui.label(RichText::new(format!("Installed: {}", st.ocr_all.join(", "))).color(p.muted).size(12.0));
                }
                row(ui, "Add a language", Some("Add the language, then tick \"Optical character recognition\" in its options"), |ui| {
                    if pill(ui, "Language settings") { cmds.push(SettingsCmd::Open("ms-settings:regionlanguage".into())); }
                });
            });

            card(ui, "Privacy", ic::SHIELD, |ui| {
                ui.label(RichText::new("Everything happens on this PC. The screen picture and its text are read by Windows' built-in text recognition and QR decoding runs locally.").color(p.text));
                ui.add_space(4.0);
                ui.label(RichText::new("Nothing leaves the device unless you tap a web action: Search Google and Translate send the text you selected to Google; for Google Lens the image is only copied to your clipboard and you paste it yourself. No telemetry, no accounts, no history.").color(p.muted));
            });

            card(ui, "Startup", ic::SETTINGS, |ui| {
                row(ui, "Start with Windows", Some("Waits quietly in the tray (no CPU while idle)"), |ui| { switch(ui, &mut st.autostart); });
                row(ui, "Saved pictures", Some("Pictures\\Galaxy Select"), |ui| {
                    if pill(ui, &format!("{}  Open folder", ic::FOLDER)) { cmds.push(SettingsCmd::Open(crate::actions::pictures_dir().display().to_string())); }
                });
            });

            card(ui, "Appearance (all Cosmos Suite apps)", ic::PHOTO, |ui| {
                row(ui, "Material", None, |ui| {
                    let opts: Vec<(Backdrop, &str)> = Backdrop::ALL.iter().map(|b| (*b, b.name())).collect();
                    segmented(ui, &mut look.backdrop, &opts);
                });
                row(ui, "Colours", None, |ui| {
                    let mut idx = look.palette_index();
                    let opts: Vec<(usize, &str)> = PALETTES.iter().enumerate().map(|(i, p)| (i, p.name)).collect();
                    if segmented(ui, &mut idx, &opts) { look.palette = PALETTES[idx].name.into(); }
                });
            });
            ui.add_space(24.0);
            ui.label(RichText::new(format!("Cosmos Select {} · part of Cosmos Suite", env!("CARGO_PKG_VERSION"))).color(p.muted).size(12.0));
            ui.add_space(24.0);
            });
        });
    });
    cmds
}
