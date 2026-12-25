//! The clipboard's HTML, so that copied text keeps its look in Word, mail programs and browsers.

use cosmos_notes_core::*;

fn esc(t: &str) -> String { t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\u{2028}', "<br>") }
fn hex(c: Rgb) -> String { format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]) }

pub fn write(d: &Doc) -> String {
    let mut out = String::new();
    // open lists, by level
    let mut open: Vec<&'static str> = Vec::new();
    for p in &d.paras {
        let want = p.list.map_or(0, |l| l.level as usize + 1);
        let kind = match p.list { Some(List { kind: ListKind::Number, .. }) => "ol", _ => "ul" };
        while open.len() > want || (open.len() == want && want > 0 && open[want - 1] != kind) { out += &format!("</{}>", open.pop().unwrap()); }
        while open.len() < want { open.push(kind); out += &format!("<{kind}>"); }
        let st = d.style(p.style);
        let tag = if p.list.is_some() { "li" } else { match p.style { Style::Title | Style::H1 => "h1", Style::H2 => "h2", Style::H3 => "h3", Style::H4 => "h4", Style::Quote => "blockquote", _ => "p" } };
        let align = match p.align { Align::Left => "", Align::Center => ";text-align:center", Align::Right => ";text-align:right", Align::Justify => ";text-align:justify" };
        out += &format!("<{tag} style=\"margin:0 0 {}pt 0{align}\">", p.after.unwrap_or(st.after));
        if let Some(List { kind: ListKind::Check, checked, .. }) = p.list { out += if checked { "&#9745; " } else { "&#9744; " }; }
        for (r, f) in p.runs() {
            if f.obj.is_some() { continue; }
            let mut css = format!("font-family:'{}';font-size:{}pt", esc(f.font.as_ref().unwrap_or(&st.font)), f.size.unwrap_or(st.size));
            if f.bold.unwrap_or(st.bold) { css += ";font-weight:bold"; } else { css += ";font-weight:normal"; }
            if f.italic.unwrap_or(st.italic) { css += ";font-style:italic"; }
            match (f.underline, f.strike) { (true, true) => css += ";text-decoration:underline line-through", (true, false) => css += ";text-decoration:underline", (false, true) => css += ";text-decoration:line-through", _ => {} }
            if let Some(c) = f.color.or(st.color) { css += &format!(";color:{}", hex(c)); }
            if let Some(c) = f.mark { css += &format!(";background:{}", hex(c)); }
            let t = format!("<span style=\"{css}\">{}</span>", esc(&p.text[r]));
            let t = match f.script { 1 => format!("<sup>{t}</sup>"), -1 => format!("<sub>{t}</sub>"), _ => t };
            out += &match &f.link { Some(l) => format!("<a href=\"{}\">{t}</a>", esc(l)), None => t };
        }
        out += &format!("</{tag}>");
    }
    while let Some(k) = open.pop() { out += &format!("</{k}>"); }
    out
}
