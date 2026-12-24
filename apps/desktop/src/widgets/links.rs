//! Quick links: the user's own websites, folders and files as letter tiles.
//! No icons are fetched from the web; websites open in the browser, folders in Cosmos Files.

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::config::WidgetCfg;
use crate::theme::{self, ic, pal};
use crate::widgets::Action;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link { pub name: String, pub target: String }

pub const MAX_LINKS: usize = 24;
pub const TINTS: [egui::Color32; 6] = [egui::Color32::from_rgb(0x5b, 0x8c, 0xff), egui::Color32::from_rgb(0x6e, 0x54, 0x94), egui::Color32::from_rgb(0x2f, 0x9e, 0x72), egui::Color32::from_rgb(0xc7, 0x7d, 0x2e), egui::Color32::from_rgb(0xa1, 0x4d, 0x6b), egui::Color32::from_rgb(0x3a, 0x8f, 0xb7)];

#[derive(Clone, Debug, PartialEq)]
pub enum Target { Web(String), Path(String) }

/// What a typed or pasted address is, cleaned up; None for anything that isn't a web page, mail address,
/// drive path or network share (no scripts, no other URL schemes).
pub fn normalize(t: &str) -> Option<Target> {
    let t = t.trim().trim_matches('"').trim();
    if t.is_empty() { return None; }
    let l = t.to_lowercase();
    let c: Vec<char> = t.chars().collect();
    let drive = c.len() >= 2 && c[0].is_ascii_alphabetic() && c[1] == ':' && (c.len() == 2 || c[2] == '\\' || c[2] == '/');
    if drive || t.starts_with("\\\\") { return Some(Target::Path(t.replace('/', "\\"))); }
    if t.chars().any(char::is_whitespace) { return None; }
    if l.starts_with("https://") || l.starts_with("http://") {
        let host = t.split_once("://").map(|x| x.1).unwrap_or("");
        return (!host.is_empty() && !host.starts_with('/')).then(|| Target::Web(t.to_string()));
    }
    if let Some(addr) = l.strip_prefix("mailto:") { return addr.contains('@').then(|| Target::Web(t.to_string())); }
    // any other scheme ("javascript:", "file:", "ms-settings:") is refused
    let head = t.split(['/', '?', '#']).next().unwrap_or(t);
    if head.contains(':') { return None; }
    (head.contains('.') && c[0].is_alphanumeric() && !head.ends_with('.')).then(|| Target::Web(format!("https://{t}")))
}

pub fn default_name(t: &Target) -> String {
    match t {
        Target::Web(u) if u.to_lowercase().starts_with("mailto:") => u[7..].to_string(),
        Target::Web(u) => {
            let host = u.split_once("://").map(|x| x.1).unwrap_or(u).split(['/', '?', '#', ':']).next().unwrap_or("");
            let host = host.strip_prefix("www.").unwrap_or(host);
            if host.chars().all(|c| c.is_ascii_digit() || c == '.') { return host.to_string(); }
            let first = host.split('.').next().unwrap_or(host);
            let mut ch = first.chars();
            ch.next().map(|f| f.to_uppercase().chain(ch).collect()).unwrap_or_default()
        }
        Target::Path(p) => {
            let p = p.trim_end_matches('\\');
            p.rsplit('\\').next().filter(|x| !x.is_empty()).unwrap_or(p).to_string()
        }
    }
}

pub fn letter(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "•".into())
}

/// Tile colour by position: neighbours never share one.
pub fn tint(i: usize) -> egui::Color32 { TINTS[i % TINTS.len()] }

fn target_str(t: &Target) -> &str { match t { Target::Web(s) | Target::Path(s) => s } }

pub fn add(list: &mut Vec<Link>, name: &str, target: &str) -> Result<(), &'static str> {
    if list.len() >= MAX_LINKS { return Err("That's 24 already: remove one first"); }
    let t = normalize(target).ok_or("Type a web address (github.com), a folder or a file (D:\\Projects)")?;
    let ts = target_str(&t).to_string();
    if list.iter().any(|l| l.target.eq_ignore_ascii_case(&ts)) { return Err("That one is there already"); }
    let n = name.trim();
    let n = if n.is_empty() { default_name(&t) } else { n.to_string() };
    list.push(Link { name: n.chars().take(40).collect(), target: ts });
    Ok(())
}

fn open(target: &str, out: &mut Vec<Action>) {
    match normalize(target) {
        Some(Target::Path(p)) if std::path::Path::new(&p).is_dir() && crate::util::sibling_exe("GalaxyFiles").is_some() => out.push(Action::Sibling("GalaxyFiles", crate::util::quote(&p))),
        Some(t) => out.push(Action::Open(target_str(&t).to_string())),
        None => {}
    }
}

#[derive(Clone, Default)]
struct Form { open: bool, name: String, target: String, err: String }

fn form_id(widget: u32) -> egui::Id { egui::Id::unique(("links-form", widget)) }

pub fn draw(ui: &mut Ui, r: Rect, w: &mut WidgetCfg, out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let fid = form_id(w.id);
    let mut form: Form = ui.data(|m| m.get_temp(fid)).unwrap_or_default();
    let before = w.opts.links.clone();
    if form.open {
        painter.text(r.left_top(), Align2::LEFT_TOP, "ADD A LINK", theme::font_bold(11.0), p.accent_text);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(r.left_top() + vec2(0.0, 20.0), r.max)).id_salt(("links-add", w.id)));
        child.spacing_mut().item_spacing.y = 6.0;
        let t = child.add(egui::TextEdit::singleline(&mut form.target).hint_text("github.com or D:\\Projects").desired_width(r.width()));
        if t.gained_focus() || form.target.is_empty() && !t.has_focus() && form.name.is_empty() { t.request_focus(); }
        child.add(egui::TextEdit::singleline(&mut form.name).hint_text("Name (optional)").desired_width(r.width()));
        let enter = child.input(|i| i.key_pressed(egui::Key::Enter));
        child.horizontal(|ui| {
            let go = theme::pill(ui, "Add").clicked() || enter;
            if theme::pill(ui, "Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) { form = Form::default(); return; }
            if go {
                match add(&mut w.opts.links, &form.name, &form.target) { Ok(()) => form = Form::default(), Err(e) => form.err = e.into() }
            }
            if !form.err.is_empty() { ui.label(egui::RichText::new(&form.err).color(theme::ATTN).size(11.0)); }
        });
    } else if w.h < 2 {
        // pills
        let mut x = r.left();
        let y = r.center().y - 13.0;
        for (i, l) in w.opts.links.iter().enumerate() {
            let g = painter.layout_no_wrap(super::elide(&l.name, 120.0, 12.0), theme::font(12.0), p.text);
            let pr = Rect::from_min_size(pos2(x, y), vec2(g.size().x + 20.0, 26.0));
            if pr.right() > r.right() - 30.0 { break; }
            let resp = ui.interact(pr, fid.with(i), egui::Sense::click()).on_hover_text(&l.target);
            painter.rect_filled(pr, 13.0, if resp.hovered() { Color32::from_white_alpha(30) } else { Color32::from_white_alpha(14) });
            painter.galley(pos2(pr.left() + 10.0, pr.center().y - g.size().y / 2.0), g, p.text);
            if resp.clicked() { open(&l.target, out); }
            if resp.secondary_clicked() { out.push(Action::Settings(Some(w.id))); }
            x = pr.right() + 6.0;
        }
        let pr = Rect::from_min_size(pos2(x, y), vec2(26.0, 26.0));
        if pr.right() <= r.right() + 1.0 {
            let resp = ui.interact(pr, fid.with("add"), egui::Sense::click()).on_hover_text("Add a link");
            painter.rect_filled(pr, 13.0, p.accent_bg);
            painter.text(pr.center(), Align2::CENTER_CENTER, ic::ADD, theme::font(11.0), p.accent_text);
            if resp.clicked() { form.open = true; }
        }
    } else {
        painter.text(r.left_top(), Align2::LEFT_TOP, "QUICK LINKS", theme::font_bold(11.0), p.accent_text);
        let (tw, th) = (72.0, 74.0);
        let cols = ((r.width() + 4.0) / (tw + 4.0)).floor().max(1.0) as usize;
        let rows = ((r.height() - 20.0) / th).floor().max(1.0) as usize;
        let gap = if cols > 1 { (r.width() - cols as f32 * tw) / (cols - 1) as f32 } else { 0.0 };
        let slots = cols * rows;
        let shown = w.opts.links.len().min(slots.saturating_sub(1));
        for i in 0..=shown {
            let (c, row) = (i % cols, i / cols);
            let tr = Rect::from_min_size(pos2(r.left() + c as f32 * (tw + gap), r.top() + 22.0 + row as f32 * th), vec2(tw, th - 4.0));
            let sq = Rect::from_center_size(pos2(tr.center().x, tr.top() + 24.0), vec2(46.0, 46.0));
            if i == shown {
                if w.opts.links.len() >= MAX_LINKS { break; }
                let resp = ui.interact(tr, fid.with("add"), egui::Sense::click()).on_hover_text("Add a website, folder or file");
                painter.rect_filled(sq, 14.0, if resp.hovered() { Color32::from_white_alpha(30) } else { Color32::from_white_alpha(14) });
                painter.text(sq.center(), Align2::CENTER_CENTER, ic::ADD, theme::font(16.0), p.text);
                painter.text(pos2(tr.center().x, sq.bottom() + 6.0), Align2::CENTER_TOP, if w.opts.links.is_empty() { "Add a link" } else { "Add" }, theme::font(11.0), p.muted);
                if resp.clicked() { form.open = true; }
                break;
            }
            let l = &w.opts.links[i];
            let resp = ui.interact(tr, fid.with(i), egui::Sense::click()).on_hover_text(format!("{}\nRight-click: edit the list", l.target));
            let col = tint(i);
            painter.rect_filled(sq, 14.0, if resp.hovered() { col.gamma_multiply(1.25) } else { col });
            painter.text(sq.center(), Align2::CENTER_CENTER, letter(&l.name), theme::font_semibold(20.0), Color32::WHITE);
            painter.text(pos2(tr.center().x, sq.bottom() + 6.0), Align2::CENTER_TOP, super::elide(&l.name, tw, 11.0), theme::font(11.0), p.text);
            if resp.clicked() { open(&l.target, out); }
            if resp.secondary_clicked() { out.push(Action::Settings(Some(w.id))); }
        }
    }
    ui.data_mut(|m| m.insert_temp(fid, form));
    if w.opts.links != before { out.push(Action::Dirty); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        assert_eq!(normalize("https://github.com/DevCatLink/cosmos-suite"), Some(Target::Web("https://github.com/DevCatLink/cosmos-suite".into())));
        assert_eq!(normalize("  github.com "), Some(Target::Web("https://github.com".into())));
        assert_eq!(normalize("www.example.de/a?b=1"), Some(Target::Web("https://www.example.de/a?b=1".into())));
        assert_eq!(normalize("http://192.168.1.1"), Some(Target::Web("http://192.168.1.1".into())));
        assert_eq!(normalize("mailto:a@b.de"), Some(Target::Web("mailto:a@b.de".into())));
        assert_eq!(normalize("D:\\Projects"), Some(Target::Path("D:\\Projects".into())));
        assert_eq!(normalize("D:/Office/Timesheet.xlsx"), Some(Target::Path("D:\\Office\\Timesheet.xlsx".into())));
        assert_eq!(normalize("\\\\nas\\share"), Some(Target::Path("\\\\nas\\share".into())));
        assert_eq!(normalize("\"D:\\My Files\""), Some(Target::Path("D:\\My Files".into())), "quotes from 'Copy as path'");
        for bad in ["", "   ", "javascript:alert(1)", "hello world", "file:///C:/x", "cmd /c del", "ms-settings:"] { assert_eq!(normalize(bad), None, "{bad:?}"); }
    }

    #[test]
    fn names_and_letters() {
        assert_eq!(default_name(&Target::Web("https://www.github.com/x".into())), "Github");
        assert_eq!(default_name(&Target::Web("https://mail.example.com".into())), "Mail");
        assert_eq!(default_name(&Target::Web("mailto:a@b.de".into())), "a@b.de");
        assert_eq!(default_name(&Target::Path("D:\\Projects\\".into())), "Projects");
        assert_eq!(default_name(&Target::Path("D:\\".into())), "D:");
        assert_eq!(letter("github"), "G");
        assert_eq!(letter("  3D prints"), "3");
        assert_eq!(letter("Ärzte"), "Ä");
        assert_eq!(letter("!!"), "•");
        assert!((0..TINTS.len()).all(|i| tint(i) != tint(i + 1)));
        assert_eq!(tint(0), tint(TINTS.len()));
    }

    #[test]
    fn snapshots() {
        let mut d = crate::widgets::Data::default();
        let mut l = Vec::new();
        for (n, t) in [("Mail", "mail.example.com"), ("GitHub", "github.com"), ("Bank", "bank.example.de"), ("Projects", "D:\\Projects"), ("Invoices", "D:\\Office\\Invoices")] { add(&mut l, n, t).unwrap(); }
        for (w, h, name) in [(4, 2, "links-4x2"), (4, 1, "links-4x1"), (2, 2, "links-2x2")] {
            let mut c = crate::snapshot::cfg(crate::config::Kind::Links, w, h);
            c.opts.links = l.clone();
            let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut d);
            crate::snapshot::save(name, iw, ih, &img);
        }
        let mut c = crate::snapshot::cfg(crate::config::Kind::Links, 4, 2);
        let (iw, ih, img) = crate::snapshot::widget_with(&mut c, &mut d, |ctx| { ctx.data_mut(|m| m.insert_temp(form_id(1), Form { open: true, ..Default::default() })); });
        crate::snapshot::save("links-add-4x2", iw, ih, &img);
    }

    #[test]
    fn adding() {
        let mut l = Vec::new();
        assert!(add(&mut l, "", "github.com").is_ok());
        assert_eq!(l[0], Link { name: "Github".into(), target: "https://github.com".into() });
        assert!(add(&mut l, " Repo ", "https://github.com").is_err(), "the same address twice");
        assert!(add(&mut l, "x", "javascript:1").is_err());
        assert!(add(&mut l, &"n".repeat(100), "D:\\a").is_ok());
        assert_eq!(l[1].name.chars().count(), 40);
        while l.len() < MAX_LINKS { let t = format!("site{}.de", l.len()); add(&mut l, "", &t).unwrap(); }
        assert!(add(&mut l, "", "one-more.de").is_err());
    }
}
