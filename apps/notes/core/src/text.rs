//! Plain text and Markdown.

use crate::edit::Pos;
use crate::model::*;

pub fn to_plain(d: &Doc) -> String { paras_plain(d.paras.iter().map(|p| &**p), &d.numbers()) }

/// Paragraphs as text; `numbers` for numbered lists (may be shorter).
pub fn paras_plain<'a>(v: impl Iterator<Item = &'a Para>, numbers: &[u32]) -> String {
    let mut out = String::new();
    let mut last: Option<Place> = None;
    for (i, p) in v.enumerate() {
        // cells of a row stand side by side
        if let Some(l) = last { match (l, p.place) { (Place::Cell { table: a, row: r, col: c }, Place::Cell { table: b, row: s, col: d }) if a == b && r == s && c != d => out.push('\t'), _ => out.push_str("\r\n") } }
        if let Some(l) = p.list {
            for _ in 0..l.level { out.push_str("    "); }
            match l.kind { ListKind::Bullet => out.push_str("• "), ListKind::Check => out.push_str(if l.checked { "☑ " } else { "☐ " }), ListKind::Number => { out += &number_label(numbers.get(i).copied().unwrap_or(1), l.level); out.push(' '); } }
        }
        out.extend(p.text.chars().filter(|c| *c != OBJ));
        last = Some(p.place);
    }
    out
}

pub fn to_markdown(d: &Doc) -> String {
    let numbers = d.numbers();
    let mut out = String::new();
    let mut in_list = false;
    let mut code = false;
    let mut i = 0;
    while i < d.paras.len() {
        let p = &d.paras[i];
        if code && p.style != Style::Code { out.push_str("```\n\n"); code = false; }
        if in_list && p.list.is_none() { out.push('\n'); in_list = false; }
        if let Place::Cell { table, .. } = p.place {
            let Some(t) = d.tables.get(&table) else { i += 1; continue };
            for r in 0..t.rows {
                for c in 0..t.cols.len() as u16 {
                    let cell: Vec<String> = d.paras.iter().filter(|p| p.place == Place::Cell { table, row: r, col: c }).map(|p| inline(p).replace('|', "\\|")).collect();
                    out += &format!("| {} ", cell.join("<br>"));
                }
                out.push_str("|\n");
                if r == 0 { out += &"| --- ".repeat(t.cols.len()); out.push_str("|\n"); }
            }
            out.push('\n');
            while i < d.paras.len() && matches!(d.paras[i].place, Place::Cell { table: x, .. } if x == table) { i += 1; }
            continue;
        }
        if p.style == Style::Code { if !code { out.push_str("```\n"); code = true; } out += &p.text; out.push('\n'); i += 1; continue; }
        if let Some(l) = p.list {
            out += &"    ".repeat(l.level as usize);
            out += &match l.kind { ListKind::Bullet => "- ".into(), ListKind::Check => format!("- [{}] ", if l.checked { "x" } else { " " }), ListKind::Number => format!("{}. ", numbers[i]) };
            out += &inline(p);
            out.push('\n');
            in_list = true;
        } else if !p.text.is_empty() {
            out += match p.style { Style::Title | Style::H1 => "# ", Style::H2 => "## ", Style::H3 => "### ", Style::H4 => "#### ", Style::Quote => "> ", _ => "" };
            out += &inline(p);
            out.push_str("\n\n");
        }
        i += 1;
    }
    if code { out.push_str("```\n"); }
    out.trim_end().to_string() + "\n"
}

fn inline(p: &Para) -> String {
    let mut out = String::new();
    for (r, f) in p.runs() {
        if f.obj.is_some() { out.push_str("*[picture]*"); continue; }
        let t = &p.text[r];
        let core = t.trim();
        if core.is_empty() { out += t; continue; }
        let lead = &t[..t.len() - t.trim_start().len()];
        let tail = &t[t.trim_end().len()..];
        let mut s = String::new();
        for c in core.chars() { if matches!(c, '*' | '_' | '`' | '[' | ']' | '\\') { s.push('\\'); } s.push(c); }
        if f.strike { s = format!("~~{s}~~"); }
        if f.italic == Some(true) { s = format!("*{s}*"); }
        if f.bold == Some(true) { s = format!("**{s}**"); }
        if let Some(l) = &f.link { s = format!("[{s}]({l})"); }
        out += lead; out += &s; out += tail;
    }
    out
}

pub fn from_plain(t: &str) -> Doc { let mut d = Doc::new(); d.insert(Pos::default(), t.trim_start_matches('\u{feff}').trim_end_matches(['\r', '\n']), &Fmt::default()); d }

/// The common part of Markdown: headings, lists, check boxes, quotes, code, bold, italic, struck out, links, tables.
pub fn from_markdown(t: &str) -> Doc {
    let mut d = Doc::new();
    let mut out: Vec<Para> = Vec::new();
    let mut code = false;
    let mut join = false;
    let lines: Vec<&str> = t.trim_start_matches('\u{feff}').lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let s = line.trim_start();
        if s.starts_with("```") { code = !code; join = false; continue; }
        let mut p = Para { id: d.id(), ..Default::default() };
        if code { p.style = Style::Code; p.push(line, Fmt::default()); out.push(p); continue; }
        if s.is_empty() { join = false; continue; }
        // a table: a row, then the line of dashes
        let rule = |l: &str| l.contains('-') && l.contains('|') && l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '));
        if s.starts_with('|') && lines.get(i).is_some_and(|l| rule(l)) {
            let cells = |l: &str| l.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect::<Vec<_>>();
            let mut rows = vec![cells(s)];
            i += 1;
            while i < lines.len() && lines[i].trim_start().starts_with('|') { rows.push(cells(lines[i])); i += 1; }
            let (n, table) = (rows[0].len().clamp(1, 60), d.id());
            d.tables.insert(table, std::sync::Arc::new(Table { cols: vec![1.0 / n as f32; n], rows: rows.len() as u16, header: true, border: true }));
            for (r, row) in rows.iter().enumerate() { for (c, x) in row.iter().take(n).enumerate() {
                let mut p = Para { id: d.id(), after: Some(0.0), place: Place::Cell { table, row: r as u16, col: c as u16 }, ..Default::default() };
                spans(&mut p, x);
                out.push(p);
            } }
            join = false;
            continue;
        }
        let hashes = s.chars().take_while(|c| *c == '#').count();
        let mut body = s;
        let mut own = true;
        let level = ((line.len() - s.len()) / 2).min(8) as u8;
        let level = if level > 1 { level / 2 + level % 2 } else { level };
        if (1..=6).contains(&hashes) && s[hashes..].starts_with(' ') { p.style = [Style::H1, Style::H2, Style::H3, Style::H4][hashes.min(4) - 1]; body = s[hashes..].trim(); }
        else if let Some(r) = s.strip_prefix("- ").or(s.strip_prefix("* ")).or(s.strip_prefix("+ ")) {
            let (kind, checked, r) = if let Some(r) = r.strip_prefix("[ ] ") { (ListKind::Check, false, r) } else if let Some(r) = r.strip_prefix("[x] ").or(r.strip_prefix("[X] ")) { (ListKind::Check, true, r) } else { (ListKind::Bullet, false, r) };
            p.list = Some(List { kind, level, checked, start: None });
            body = r;
        }
        else if let Some((n, r)) = s.split_once(". ").and_then(|(n, r)| Some((n.parse::<u32>().ok()?, r))) {
            let first = !matches!(out.last().and_then(|q| q.list), Some(l) if l.kind == ListKind::Number);
            p.list = Some(List { kind: ListKind::Number, level, start: (first && n != 1).then_some(n), ..Default::default() });
            body = r;
        }
        else if let Some(r) = s.strip_prefix('>') { p.style = Style::Quote; body = r.trim(); }
        else { own = false; }
        // lines of one paragraph belong together
        if !own && join { let q = out.last_mut().unwrap(); q.push(" ", Fmt::default()); spans(q, body.trim_end()); continue; }
        spans(&mut p, body.trim_end());
        join = p.style == Style::Normal || p.style == Style::Quote;
        out.push(p);
    }
    if !out.is_empty() { d.paras = out.into_iter().map(std::sync::Arc::new).collect(); }
    d.normalize();
    d
}

fn spans(p: &mut Para, t: &str) {
    let mut f = Fmt::default();
    let mut buf = String::new();
    let mut i = 0;
    while i < t.len() {
        let r = &t[i..];
        let toggle = |p: &mut Para, f: &mut Fmt, buf: &mut String, on: fn(&mut Fmt)| { p.push(&std::mem::take(buf), f.clone()); on(f); };
        if let Some(c) = r.strip_prefix('\\').and_then(|r| r.chars().next()).filter(|c| c.is_ascii_punctuation()) { buf.push(c); i += 1 + c.len_utf8(); continue; }
        if let Some(rest) = r.strip_prefix("**") { if f.bold.is_some() || rest.contains("**") { toggle(p, &mut f, &mut buf, |f| f.bold = if f.bold.is_some() { None } else { Some(true) }); i += 2; continue; } }
        if let Some(rest) = r.strip_prefix("~~") { if f.strike || rest.contains("~~") { toggle(p, &mut f, &mut buf, |f| f.strike = !f.strike); i += 2; continue; } }
        if let Some(rest) = r.strip_prefix('*') {
            let opens = !rest.starts_with([' ', '*']) && rest.contains('*');
            if f.italic.is_some() || opens { toggle(p, &mut f, &mut buf, |f| f.italic = if f.italic.is_some() { None } else { Some(true) }); i += 1; continue; }
        }
        if let Some((c, _)) = r.strip_prefix('`').and_then(|x| x.split_once('`')) {
            p.push(&std::mem::take(&mut buf), f.clone());
            p.push(c, Fmt { font: Some("Consolas".into()), ..f.clone() });
            i += c.len() + 2;
            continue;
        }
        if r.starts_with('[') && let Some((label, rest)) = r[1..].split_once("](") && let Some((url, _)) = rest.split_once(')') && !label.contains('[') {
            p.push(&std::mem::take(&mut buf), f.clone());
            p.push(label, Fmt { link: Some(url.into()), underline: true, color: Some(LINK), ..f.clone() });
            i += label.len() + url.len() + 4;
            continue;
        }
        let c = r.chars().next().unwrap();
        buf.push(c);
        i += c.len_utf8();
    }
    p.push(&buf, f);
}

pub const LINK: Rgb = [0x0B, 0x61, 0xD6];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_there_and_back() {
        let md = "# Plan\n\nSome **bold**, *slanted* and [linked](https://example.com) text, 2 \\* 3\n\n- one\n    - deeper\n- [x] done\n\n1. first\n2. second\n\n> said so\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n```\nlet x = 1;\n  y\n```\n";
        let d = from_markdown(md);
        assert_eq!(to_markdown(&d), md.replace("- [x] done\n\n1.", "- [x] done\n1."));
        assert_eq!(d.tables.len(), 1);
    }

    #[test]
    fn odd_markdown() {
        for t in ["*", "**", "a * b", "[x](", "`", "~~", "\\", "|", "1. ", "#", "- ", "``` ", "|a|\n|-|"] { let d = from_markdown(t); for p in &d.paras { assert_eq!(p.spans.iter().map(|s| s.len).sum::<usize>(), p.text.len()); } }
        assert_eq!(from_markdown("a * b").paras[0].text, "a * b");
        assert_eq!(to_plain(&from_plain("a\r\nb\n")), "a\r\nb");
    }
}
