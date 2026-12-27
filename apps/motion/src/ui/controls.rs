//! Effect Controls: the selected layer's settings (contents, blending, matte, parent,
//! transition) and its effect stack with One UI cards and chunky sliders.

use egui::{RichText, Ui, vec2};

use super::widgets::*;
use super::*;
use crate::app::App;
use crate::model::*;

/// List-group card inside the panel (One UI: 20 px corners, 16/12 padding).
fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(bg(3)).corner_radius(GROUP_R).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    }).inner
}

pub fn ui(ui: &mut Ui, app: &mut App) {
    let Some(&id) = app.sel.first() else {
        ui.vertical_centered(|ui| {
            ui.add_space(32.0);
            ui.label(bold("No layer selected", 16.0));
            ui.label(RichText::new("Select a layer to see its settings and effects.").color(MUTED).size(13.5));
        });
        return;
    };
    let Some(l) = app.layer(id) else { return };
    let name = l.name.clone();
    ui.horizontal(|ui| {
        ui.label(bold(name, 16.0));
        ui.label(RichText::new(l.kind.label()).color(MUTED).size(12.0));
    });
    ui.add_space(8.0);
    content_card(ui, app, id);
    ui.add_space(12.0);
    layer_card(ui, app, id);
    ui.add_space(12.0);
    effects_cards(ui, app, id);
}

fn content_card(ui: &mut Ui, app: &mut App, id: u64) {
    let Some(l) = app.layer(id) else { return };
    let kind = l.kind.clone();
    match kind {
        LayerKind::Text(t) => card(ui, |ui| {
            ui.label(bold("Text", 14.0));
            let mut text = t.text.clone();
            if ui.add(egui::TextEdit::multiline(&mut text).desired_rows(2).desired_width(f32::INFINITY)).changed() {
                if let Some(LayerKind::Text(tt)) = app.layer_mut(id).map(|l| &mut l.kind) { tt.text = text.clone(); }
                if let Some(l) = app.layer_mut(id) { l.name = text.lines().next().unwrap_or("Text").chars().take(40).collect(); }
                app.frame_dirty = true;
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Font").color(SUBTLE).size(13.0));
                font_picker(ui, app, id, &t.font);
            });
            ui.horizontal(|ui| {
                let mut b = t.bold;
                let mut it = t.italic;
                let c1 = ui.toggle_value(&mut b, bold("B", 14.0)).changed();
                let c2 = ui.toggle_value(&mut it, RichText::new("I").italics().size(14.0)).changed();
                let sel = match t.align { Align::Left => 0, Align::Center => 1, Align::Right => 2 };
                let a = segmented(ui, &["Left", "Center", "Right"], sel);
                if c1 || c2 || a.is_some() {
                    if let Some(LayerKind::Text(tt)) = app.layer_mut(id).map(|l| &mut l.kind) {
                        tt.bold = b;
                        tt.italic = it;
                        if let Some(a) = a { tt.align = [Align::Left, Align::Center, Align::Right][a]; }
                    }
                    app.frame_dirty = true;
                }
            });
            let has_anim = t.animator.is_some();
            ui.horizontal(|ui| {
                let label = if has_anim { "Remove character animator" } else { "Add character animator" };
                if cmd(ui, label).on_hover_text("Animate characters one by one with a range selector (typewriter, cascades, bounces)").clicked() {
                    if let Some(LayerKind::Text(tt)) = app.layer_mut(id).map(|l| &mut l.kind) {
                        tt.animator = if has_anim { None } else { Some(TextAnimator::new()) };
                    }
                    app.expanded.insert((id, 0));
                    app.expanded.insert((id, 2));
                    app.frame_dirty = true;
                }
            });
            if has_anim {
                ui.label(RichText::new("Animate Range Start/End in the timeline; characters inside the range get the Char offsets.").color(MUTED).size(12.0));
            }
        }),
        LayerKind::Shape(s) => card(ui, |ui| {
            ui.label(bold("Shape", 14.0));
            let sel = ShapeKind::ALL.iter().position(|k| *k == s.kind).unwrap_or(0);
            let names: Vec<&str> = ShapeKind::ALL.iter().map(|k| k.name()).collect();
            let k = segmented(ui, &names, sel);
            ui.horizontal(|ui| {
                let (mut f, mut st) = (s.fill_on, s.stroke_on);
                let c1 = ui.checkbox(&mut f, "Fill").changed();
                let c2 = ui.checkbox(&mut st, "Stroke").changed();
                if c1 || c2 || k.is_some() {
                    if let Some(LayerKind::Shape(sd)) = app.layer_mut(id).map(|l| &mut l.kind) {
                        sd.fill_on = f;
                        sd.stroke_on = st;
                        if let Some(k) = k { sd.kind = ShapeKind::ALL[k]; }
                    }
                    app.frame_dirty = true;
                }
            });
            ui.label(RichText::new("Size, colours, roundness and trim paths are animatable in the timeline.").color(MUTED).size(12.0));
        }),
        LayerKind::Solid { w, h, .. } => card(ui, |ui| {
            ui.label(bold("Solid", 14.0));
            ui.label(RichText::new(format!("{w} × {h} px")).color(MUTED));
            prop_row(ui, app, id, PropRef::Content(0), 90.0);
        }),
        LayerKind::Footage { id: fid } => card(ui, |ui| {
            let info = app.media.get(fid).map(|f| (f.name.clone(), f.w, f.h, f.duration, f.path.clone(), f.kind));
            if let Some((n, w, h, d, path, kind)) = info {
                ui.label(bold(n, 14.0));
                ui.label(RichText::new(if kind == crate::media::Kind::Sound { format!("Sound · {}", super::project::length(d)) } else if d > 0.0 { format!("{w} × {h} · {d:.1} s") } else { format!("{w} × {h}") }).color(MUTED));
                sound_row(ui, app, id);
                if let Some(e) = app.media.get(fid).and_then(|f| f.sound_error.clone()) { ui.label(RichText::new(format!("Its sound can't be read: {e}")).color(MUTED).size(12.0)); }
                ui.horizontal_wrapped(|ui| {
                    use crate::assoc::*;
                    let r = match kind {
                        crate::media::Kind::Image if has(PHOTO) && cmd(ui, "Edit in Cosmos Photo").clicked() => Some(edit_photo(&path)),
                        crate::media::Kind::Video if has(VIDEO) && cmd(ui, "Edit in Cosmos Studio").clicked() => Some(open_video(&path)),
                        _ => None,
                    };
                    let r = r.or_else(|| (kind != crate::media::Kind::Sound && has(GALLERY) && cmd(ui, "View in Cosmos Gallery").clicked()).then(|| view_in_gallery(&path)));
                    if cmd(ui, if has(FILES) { "Show in Cosmos Files" } else { "Show in Explorer" }).clicked() { reveal(&path); }
                    if let Some(Err(e)) = r { app.status = e; }
                });
            }
        }),
        LayerKind::Precomp { comp } => card(ui, |ui| {
            let n = app.proj.comp(comp).map(|c| c.name.clone()).unwrap_or_default();
            ui.label(bold(format!("Pre-comp: {n}"), 14.0));
            sound_row(ui, app, id);
            if cmd(ui, "Open composition").clicked() { app.open_comp(comp, true); }
        }),
        LayerKind::Adjustment { .. } => card(ui, |ui| {
            ui.label(bold("Adjustment layer", 14.0));
            ui.label(RichText::new("Its effects apply to every layer below, inside its bounds and masks.").color(MUTED).size(12.5));
        }),
        LayerKind::Null => card(ui, |ui| {
            ui.label(bold("Null object", 14.0));
            ui.label(RichText::new("Invisible. Parent other layers to it to move them together.").color(MUTED).size(12.5));
        }),
    }
}

/// Volume of a layer that has a sound.
fn sound_row(ui: &mut Ui, app: &mut App, id: u64) {
    if app.layer(id).is_some_and(|l| crate::sound::has_sound(&app.proj, &app.media, l)) { prop_row(ui, app, id, PropRef::Content(0), 90.0); }
}

fn font_picker(ui: &mut Ui, app: &mut App, id: u64, cur: &str) {
    if app.fonts.is_empty() { app.fonts.push(cur.to_string()); } // filled by the runtime on first use
    let search_id = egui::Id::unique("font_search");
    egui::ComboBox::from_id_salt(("font", id)).selected_text(cur).width(200.0).height(360.0).show_ui(ui, |ui| {
        let mut q: String = ui.ctx().data(|d| d.get_temp(search_id)).unwrap_or_default();
        if ui.add(egui::TextEdit::singleline(&mut q).hint_text("Search fonts")).changed() { ui.ctx().data_mut(|d| d.insert_temp(search_id, q.clone())); }
        let ql = q.to_lowercase();
        let fonts: Vec<String> = app.fonts.iter().filter(|f| ql.is_empty() || f.to_lowercase().contains(&ql)).take(400).cloned().collect();
        for f in fonts {
            if ui.selectable_label(f == cur, RichText::new(&f)).clicked() {
                if let Some(LayerKind::Text(t)) = app.layer_mut(id).map(|l| &mut l.kind) { t.font = f.clone(); }
                app.frame_dirty = true;
            }
        }
    });
}

fn layer_card(ui: &mut Ui, app: &mut App, id: u64) {
    let Some(l) = app.layer(id) else { return };
    let (blend, matte, parent, trans) = (l.blend, l.matte, l.parent, l.transition.clone());
    let others: Vec<(u64, String)> = app.comp().layers.iter().filter(|o| o.id != id).map(|o| (o.id, o.name.clone())).collect();
    card(ui, |ui| {
        egui::CollapsingHeader::new(bold("More layer options", 14.0)).id_salt(("more_layer", id)).default_open(blend != Blend::Normal || matte != Matte::None || parent.is_some() || trans.is_some()).show(ui, |ui| {
        egui::Grid::new(("layer_grid", id)).num_columns(2).spacing(vec2(10.0, 8.0)).show(ui, |ui| {
            ui.label(RichText::new("Blend mode").color(SUBTLE).size(13.0));
            let mut b = blend;
            egui::ComboBox::from_id_salt(("blend", id)).selected_text(b.name()).width(160.0).show_ui(ui, |ui| {
                for m in Blend::ALL { ui.selectable_value(&mut b, m, m.name()); }
            });
            if b != blend { if let Some(l) = app.layer_mut(id) { l.blend = b; } app.frame_dirty = true; }
            ui.end_row();

            ui.label(RichText::new("Track matte").color(SUBTLE).size(13.0)).on_hover_text("Uses the layer directly above as a stencil; that layer is hidden");
            let mut m = matte;
            egui::ComboBox::from_id_salt(("matte", id)).selected_text(m.name()).width(160.0).show_ui(ui, |ui| {
                for x in Matte::ALL { ui.selectable_value(&mut m, x, x.name()); }
            });
            if m != matte { if let Some(l) = app.layer_mut(id) { l.matte = m; } app.frame_dirty = true; }
            ui.end_row();

            ui.label(RichText::new("Parent").color(SUBTLE).size(13.0));
            let mut p = parent;
            let pname = p.and_then(|pid| others.iter().find(|o| o.0 == pid)).map(|o| o.1.clone()).unwrap_or_else(|| "None".into());
            egui::ComboBox::from_id_salt(("parent", id)).selected_text(pname).width(160.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut p, None, "None");
                for (oid, n) in &others { ui.selectable_value(&mut p, Some(*oid), n); }
            });
            if p != parent { app.set_parent(id, p); }
            ui.end_row();

            ui.label(RichText::new("Transition in").color(SUBTLE).size(13.0)).on_hover_text("GL Transition from the layers below into this layer at its in point");
            let cur = trans.as_ref().map(|t| galaxy_transitions::pretty(&t.name)).unwrap_or_else(|| "None".into());
            let mut pick: Option<Option<String>> = None;
            egui::ComboBox::from_id_salt(("trans", id)).selected_text(cur).width(160.0).height(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(trans.is_none(), "None").clicked() { pick = Some(None); }
                for e in galaxy_transitions::all().iter() {
                    if ui.selectable_label(trans.as_ref().is_some_and(|t| t.name == e.meta.name), galaxy_transitions::pretty(&e.meta.name)).clicked() { pick = Some(Some(e.meta.name.clone())); }
                }
            });
            if let Some(p) = pick {
                if let Some(l) = app.layer_mut(id) { l.transition = p.map(|name| Transition { name, dur: trans.as_ref().map(|t| t.dur).unwrap_or(1.0) }); }
                app.frame_dirty = true;
            }
            ui.end_row();
            if let Some(t) = &trans {
                ui.label(RichText::new("Duration").color(SUBTLE).size(13.0));
                let mut d = t.dur;
                if ui.add(egui::Slider::new(&mut d, 0.1..=5.0).clamping(egui::SliderClamping::Edits).suffix(" s")).changed() {
                    if let Some(tt) = app.layer_mut(id).and_then(|l| l.transition.as_mut()) { tt.dur = d; }
                    app.frame_dirty = true;
                }
                ui.end_row();
            }
        });
        });
    });
}

fn effects_cards(ui: &mut Ui, app: &mut App, id: u64) {
    let Some(l) = app.layer(id) else { return };
    let n = l.fx.len();
    if n == 0 {
        ui.label(RichText::new("No effects yet: tap one in Effects & presets.").color(MUTED).size(13.0));
        return;
    }
    for i in 0..n {
        let Some(e) = app.layer(id).and_then(|l| l.fx.get(i)).cloned() else { break };
        let mut action: Option<&str> = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let mut on = e.on;
                if ui.checkbox(&mut on, "").on_hover_text("Effect on/off").changed() {
                    if let Some(x) = app.layer_mut(id).and_then(|l| l.fx.get_mut(i)) { x.on = on; }
                    app.frame_dirty = true;
                }
                ui.label(bold(e.kind.name(), 14.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let b = |ui: &mut Ui, s: &str, tip: &str, en: bool| ui.add_enabled(en, egui::Button::new(RichText::new(s).size(13.0)).fill(egui::Color32::TRANSPARENT).corner_radius(255).min_size(vec2(32.0, 32.0))).on_hover_text(tip);
                    if b(ui, ic::DELETE, "Remove effect", true).clicked() { action = Some("del"); }
                    if b(ui, ic::DOWN, "Move down", i + 1 < n).clicked() { action = Some("down"); }
                    if b(ui, ic::UP, "Move up", i > 0).clicked() { action = Some("up"); }
                    if b(ui, ic::RESET, "Reset parameters", true).clicked() { action = Some("reset"); }
                });
            });
            for (j, d) in e.kind.params().iter().enumerate() {
                param_row(ui, app, id, PropRef::Fx(i as u16, j as u8), d.kind);
            }
        });
        ui.add_space(12.0);
        if let Some(a) = action {
            let (w, h) = (app.comp().w, app.comp().h);
            if let Some(l) = app.layer_mut(id) {
                match a {
                    "del" => { l.fx.remove(i); }
                    "up" if i > 0 => l.fx.swap(i, i - 1),
                    "down" if i + 1 < l.fx.len() => l.fx.swap(i, i + 1),
                    "reset" => { let on = l.fx[i].on; l.fx[i] = Effect::new(l.fx[i].kind, (w, h)); l.fx[i].on = on; }
                    _ => {}
                }
            }
            // effect indices moved: drop key and graph selections that pointed into the stack
            // (a stale one made the graph editor panic)
            app.keysel.retain(|k| k.layer != id || !matches!(k.prop, PropRef::Fx(..)));
            app.sel_props.retain(|(l, p)| *l != id || !matches!(p, PropRef::Fx(..)));
            app.frame_dirty = true;
            break;
        }
    }
}

/// Effect parameter: name + value + keyframe controls, with a One UI slider for ranged numbers.
fn param_row(ui: &mut Ui, app: &mut App, layer: u64, r: PropRef, kind: PKind) {
    prop_row(ui, app, layer, r, 110.0);
    let range = match kind {
        PKind::Num { min, max, .. } => Some((min, max)),
        PKind::Percent => Some((0.0, 100.0)),
        PKind::Angle => Some((0.0, 360.0)),
        _ => None,
    };
    let Some((min, max)) = range else { return };
    let Some(l) = app.layer(layer) else { return };
    let Some(p) = l.prop(r) else { return };
    let mut v = p.at(app.time - l.start);
    let mut x = v[0];
    let w = ui.available_width() - 8.0;
    ui.spacing_mut().slider_width = w.max(60.0);
    if ui.add(egui::Slider::new(&mut x, min..=max).show_value(false).clamping(egui::SliderClamping::Never)).changed() {
        v[0] = x;
        app.set_prop(layer, r, v);
    }
}
