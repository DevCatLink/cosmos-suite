//! Calculator: type a sum, the answer shows as you type. Knows + − × ÷ ^ ( ),
//! "19 %" and "x + 19 %" (= x × 1.19), a decimal comma or point and spaces between thousands.

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};

use crate::config::WidgetCfg;
use crate::theme::{self, pal};
use crate::widgets::Action;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok { Num(f64), Op(char), Open, Close, Pct }

fn lex(s: &str) -> Result<Vec<Tok>, &'static str> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() { i += 1; continue; }
        if ch.is_ascii_digit() || ((ch == '.' || ch == ',') && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let mut t = String::new();
            let mut sep = false;
            loop {
                match c.get(i) {
                    Some(d) if d.is_ascii_digit() => { t.push(*d); i += 1; }
                    Some('.' | ',') if !sep && c.get(i + 1).is_some_and(|d| d.is_ascii_digit()) => { sep = true; t.push('.'); i += 1; }
                    Some('.' | ',') => return Err("That number has two decimal points"),
                    // "1 240": a space before exactly three digits belongs to the number
                    Some(' ' | '\u{202f}' | '\u{a0}') if !sep && (1..=3).all(|k| c.get(i + k).is_some_and(|d| d.is_ascii_digit()))
                        && !c.get(i + 4).is_some_and(|d| d.is_ascii_digit()) => { i += 1; }
                    _ => break,
                }
            }
            out.push(Tok::Num(t.parse().map_err(|_| "That number can't be read")?));
            continue;
        }
        out.push(match ch {
            '+' => Tok::Op('+'),
            '-' | '−' | '–' => Tok::Op('-'),
            '*' | '×' | '·' => Tok::Op('*'),
            '/' | '÷' | ':' => Tok::Op('/'),
            '^' => Tok::Op('^'),
            '(' => Tok::Open,
            ')' => Tok::Close,
            '%' => Tok::Pct,
            _ => return Err("Only numbers and + − × ÷ ^ ( ) %"),
        });
        i += 1;
    }
    Ok(out)
}

/// A value, and whether it was written as a percentage (for "x + 19 %").
#[derive(Clone, Copy)]
struct V { v: f64, pct: bool }

struct P { t: Vec<Tok>, i: usize, depth: u32 }

impl P {
    fn peek(&self) -> Option<Tok> { self.t.get(self.i).copied() }
    fn expr(&mut self) -> Result<V, &'static str> {
        self.depth += 1;
        if self.depth > 64 { return Err("Too many brackets"); }
        let mut a = self.term()?;
        while let Some(Tok::Op(o @ ('+' | '-'))) = self.peek() {
            self.i += 1;
            let b = self.term()?;
            let sign = if o == '+' { 1.0 } else { -1.0 };
            a = V { v: if b.pct { a.v * (1.0 + sign * b.v) } else { a.v + sign * b.v }, pct: false };
        }
        self.depth -= 1;
        Ok(a)
    }
    fn term(&mut self) -> Result<V, &'static str> {
        let mut a = self.unary()?;
        loop {
            match self.peek() {
                Some(Tok::Op('*')) => { self.i += 1; let b = self.unary()?; a = V { v: a.v * b.v, pct: false }; }
                Some(Tok::Op('/')) => {
                    self.i += 1;
                    let b = self.unary()?;
                    if b.v == 0.0 { return Err("Can't divide by zero"); }
                    a = V { v: a.v / b.v, pct: false };
                }
                Some(Tok::Open) => { let b = self.unary()?; a = V { v: a.v * b.v, pct: false }; }
                _ => return Ok(a),
            }
        }
    }
    fn unary(&mut self) -> Result<V, &'static str> {
        match self.peek() {
            Some(Tok::Op('-')) => { self.i += 1; self.depth += 1; if self.depth > 64 { return Err("Too many signs"); } let x = self.unary()?; self.depth -= 1; Ok(V { v: -x.v, pct: x.pct }) }
            Some(Tok::Op('+')) => { self.i += 1; self.unary() }
            _ => self.power(),
        }
    }
    fn power(&mut self) -> Result<V, &'static str> {
        let a = self.postfix()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.i += 1;
            self.depth += 1;
            if self.depth > 64 { return Err("Too many powers"); }
            let b = self.unary()?;
            self.depth -= 1;
            return Ok(V { v: a.v.powf(b.v), pct: false });
        }
        Ok(a)
    }
    fn postfix(&mut self) -> Result<V, &'static str> {
        let a = self.primary()?;
        if let Some(Tok::Pct) = self.peek() { self.i += 1; return Ok(V { v: a.v / 100.0, pct: true }); }
        Ok(a)
    }
    fn primary(&mut self) -> Result<V, &'static str> {
        match self.peek() {
            Some(Tok::Num(n)) => { self.i += 1; Ok(V { v: n, pct: false }) }
            Some(Tok::Open) => {
                self.i += 1;
                let v = self.expr()?;
                if self.peek() != Some(Tok::Close) { return Err("A bracket isn't closed"); }
                self.i += 1;
                Ok(V { v: v.v, pct: false })
            }
            None => Err("Something is missing at the end"),
            _ => Err("Something is missing"),
        }
    }
}

pub fn eval(s: &str) -> Result<f64, &'static str> {
    let t = lex(s)?;
    if t.is_empty() { return Err("Type a sum"); }
    let mut p = P { t, i: 0, depth: 0 };
    let v = p.expr()?;
    if p.i != p.t.len() { return Err(if p.peek() == Some(Tok::Close) { "A bracket too many" } else { "Two numbers in a row" }); }
    if !v.v.is_finite() { return Err("That is too big"); }
    Ok(v.v)
}

/// Up to ten decimals, spaces between thousands; very big or tiny numbers as 2e20.
pub fn fmt(x: f64) -> String {
    if x == 0.0 { return "0".into(); }
    let a = x.abs();
    if !(1e-9..1e15).contains(&a) { return format!("{x:e}"); }
    let s = format!("{a:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    let (int, frac) = s.split_once('.').map(|(i, f)| (i, Some(f))).unwrap_or((s, None));
    if int == "0" && frac.is_none() { return "0".into(); }
    let mut g = String::new();
    for (k, ch) in int.chars().enumerate() {
        if k > 0 && (int.len() - k) % 3 == 0 { g.push(' '); }
        g.push(ch);
    }
    format!("{}{}{}", if x < 0.0 { "-" } else { "" }, g, frac.map(|f| format!(".{f}")).unwrap_or_default())
}

/// Where a calculator keeps its input and history (egui memory: gone on restart, never on disk).
fn state_id(widget: u32) -> egui::Id { egui::Id::unique(("calc", widget)) }

#[derive(Clone, Default)]
struct St { input: String, history: Vec<(String, String)> }

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, out: &mut Vec<Action>) {
    let p = pal();
    let key = state_id(w.id);
    let mut st: St = ui.data(|m| m.get_temp(key)).unwrap_or_default();
    let painter = ui.painter().clone();
    painter.text(r.left_top(), Align2::LEFT_TOP, "CALCULATOR", theme::font_bold(11.0), p.accent_text);
    let ir = Rect::from_min_size(r.left_top() + vec2(0.0, 20.0), vec2(r.width(), 34.0));
    painter.rect_filled(ir, 12.0, Color32::from_white_alpha(16));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(ir.shrink2(vec2(12.0, 7.0))).id_salt(("calc-in", w.id)));
    let edit = egui::TextEdit::singleline(&mut st.input).frame(egui::Frame::NONE).char_limit(200)
        .hint_text(egui::RichText::new("12 × 19 + 7").color(p.muted)).font(theme::font(16.0))
        .desired_width(ir.width() - 24.0).background_color(Color32::TRANSPARENT);
    let resp = child.add(edit);
    let res = eval(&st.input);
    let ans_pos = r.left_top() + vec2(0.0, 62.0);
    match (&res, st.input.trim().is_empty()) {
        (_, true) => {}
        (Ok(v), _) => {
            let text = format!("= {}", fmt(*v));
            let g = painter.layout_no_wrap(text, theme::font_light(if w.h >= 2 && w.w >= 3 { 34.0 } else { 26.0 }), p.text);
            let ar = Rect::from_min_size(ans_pos, g.size());
            let a = ui.interact(ar.expand(4.0), key.with("ans"), egui::Sense::click()).on_hover_text("Click to copy");
            if a.hovered() { painter.rect_filled(ar.expand(4.0), 8.0, Color32::from_white_alpha(14)); }
            painter.galley(ans_pos, g, p.text);
            if a.clicked() { out.push(Action::CopyText(fmt(*v).replace(' ', ""))); }
        }
        (Err(e), _) => { painter.text(ans_pos + vec2(0.0, 6.0), Align2::LEFT_TOP, *e, theme::font(12.0), p.muted); }
    }
    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && let Ok(v) = res {
        let line = (st.input.trim().to_string(), fmt(v));
        st.history.retain(|h| *h != line);
        st.history.insert(0, line);
        st.history.truncate(5);
        st.input.clear();
        resp.request_focus();
    }
    // history as chips (bigger sizes); a click puts the answer back in the input
    if w.w >= 3 && w.h >= 2 {
        let mut x = r.left();
        let y = r.bottom() - 24.0;
        for (i, (q, a)) in st.history.clone().iter().enumerate() {
            let label = super::elide(&format!("{q} = {a}"), 180.0, 12.0);
            let g = painter.layout_no_wrap(label, theme::font(12.0), p.text);
            let cr = Rect::from_min_size(pos2(x, y), vec2(g.size().x + 20.0, 24.0));
            if cr.right() > r.right() + 1.0 { break; }
            let c = ui.interact(cr, key.with(("h", i)), egui::Sense::click()).on_hover_text("Click to use this answer");
            painter.rect_filled(cr, 12.0, if c.hovered() { Color32::from_white_alpha(30) } else { Color32::from_white_alpha(14) });
            painter.galley(pos2(cr.left() + 10.0, cr.center().y - g.size().y / 2.0), g, p.text);
            if c.clicked() { st.input = a.replace(' ', ""); }
            x = cr.right() + 6.0;
        }
    }
    ui.data_mut(|m| m.insert_temp(key, st));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> f64 { eval(s).unwrap_or_else(|e| panic!("{s}: {e}")) }

    #[test]
    fn arithmetic() {
        assert_eq!(ok("12*19+7"), 235.0);
        assert_eq!(ok("12 × 19 + 7"), 235.0);
        assert_eq!(ok("10 ÷ 4"), 2.5);
        assert_eq!(ok("10 / 4 - 0.5"), 2.0);
        assert_eq!(ok("(1+2)*3"), 9.0);
        assert_eq!(ok("2^10"), 1024.0);
        assert_eq!(ok("2^3^2"), 512.0, "powers bind from the right");
        assert_eq!(ok("-3+5"), 2.0);
        assert_eq!(ok("2*-3"), -6.0);
        assert_eq!(ok("−4 − 1"), -5.0, "the real minus sign");
        assert_eq!(ok("1,5 * 2"), 3.0, "decimal comma");
        assert_eq!(ok("1 240 * 2"), 2480.0, "spaces between thousands");
        assert_eq!(ok("2(3+1)"), 8.0, "a bracket after a number multiplies");
    }

    #[test]
    fn percent() {
        assert_eq!(ok("50%"), 0.5);
        assert!((ok("1 240 × 19 %") - 235.6).abs() < 1e-9);
        assert!((ok("100 + 19 %") - 119.0).abs() < 1e-9);
        assert!((ok("200 - 10%") - 180.0).abs() < 1e-9);
        assert!((ok("(50 + 50) + 10 %") - 110.0).abs() < 1e-9);
    }

    #[test]
    fn errors() {
        for s in ["", "  ", "2+", "abc", "(1+2", "1+2)", "1/0", "3 4", "1..2", "%"] { assert!(eval(s).is_err(), "{s:?}"); }
        assert!(eval(&"(".repeat(500)).is_err(), "deep nesting is refused, not a stack overflow");
    }

    #[test]
    fn snapshots() {
        let mut d = crate::widgets::Data::default();
        for (w, h, name, input) in [(4, 2, "calc-4x2", "1 240 × 19 % + 35"), (2, 2, "calc-2x2", "48 / 3"), (4, 2, "calc-error-4x2", "12 × (3 +")] {
            let mut c = crate::snapshot::cfg(crate::config::Kind::Calc, w, h);
            let st = St { input: input.into(), history: vec![("48 ÷ 3".into(), "16".into()), ("2^10".into(), "1 024".into())] };
            let (iw, ih, img) = crate::snapshot::widget_with(&mut c, &mut d, |ctx| { ctx.data_mut(|m| m.insert_temp(state_id(1), st)); });
            crate::snapshot::save(name, iw, ih, &img);
        }
    }

    #[test]
    fn formats() {
        assert_eq!(fmt(235.6), "235.6");
        assert_eq!(fmt(1024.0), "1 024");
        assert_eq!(fmt(0.1 + 0.2), "0.3");
        assert_eq!(fmt(-1_234_567.5), "-1 234 567.5");
        assert_eq!(fmt(1.0 / 3.0), "0.3333333333");
        assert_eq!(fmt(0.0), "0");
        assert_eq!(fmt(-0.0), "0");
        assert_eq!(fmt(2e20), "2e20");
        assert_eq!(fmt(1.5e-12), "1.5e-12");
    }
}
