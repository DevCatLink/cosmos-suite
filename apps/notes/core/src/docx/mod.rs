//! Word files. Reading keeps text, styles, lists, tables, pictures, text boxes, page setup, header and
//! footer, and names what it can't keep. Writing makes a file that Word and LibreOffice open.

mod read;
mod write;

pub use read::read;
pub use write::{Export, Picture, write};

use crate::model::Style;

/// Word's names for our styles.
const NAMES: [(Style, &str, &str); 9] = [
    (Style::Normal, "Normal", "Normal"), (Style::Title, "Title", "Title"), (Style::Subtitle, "Subtitle", "Subtitle"), (Style::H1, "Heading1", "heading 1"), (Style::H2, "Heading2", "heading 2"),
    (Style::H3, "Heading3", "heading 3"), (Style::H4, "Heading4", "heading 4"), (Style::Quote, "Quote", "Quote"), (Style::Code, "Code", "Code"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Pos;
    use crate::model::*;
    use std::sync::Arc;

    pub fn sample() -> Doc {
        let mut d = crate::text::from_markdown("# Heading\n\nSome **bold** and *slanted* [link](https://example.com/?a=1&b=2) text.\n\n- one\n    - deeper\n- two\n\n1. first\n2. second\n\nBetween\n\n3. third\n\n- [x] done\n- [ ] open\n\n> quoted\n\n| A | B |\n| --- | --- |\n| 1 | <2> |\n\nEnd\n");
        d.para(0).style = Style::Title;
        d.para(1).align = Align::Justify;
        d.para(1).push("\u{2028}next line", Fmt { size: Some(16.0), color: Some([200, 0, 0]), mark: Some([255, 235, 59]), script: 1, ..Default::default() });
        let m = d.id();
        d.media.insert(m, Arc::new(Media { ext: "png".into(), bytes: PNG.to_vec() }));
        let n = d.paras.len() - 1;
        d.insert_picture(Pos::new(n, 3), m, 40.0, 30.0);
        d.para(n).break_before = true;
        d.para(n).indent = 36.0;
        d.page.numbers = true;
        d.page.header = "Top & centre".into();
        let id = d.id();
        d.items.push(Arc::new(Item { id, page: 0, anchor: None, kind: Kind::Text { rect: [300.0, 400.0, 150.0, 60.0], fill: Some([255, 249, 196]) } }));
        d.normalize();
        let k = d.paras.len() - 1;
        d.insert(Pos::new(k, 0), "in the box", &Fmt::default());
        let id = d.id();
        d.items.push(Arc::new(Item { id, page: 0, anchor: None, kind: Kind::Image { media: m, rect: [100.0, 500.0, 80.0, 60.0] } }));
        d
    }
    /// 1 x 1, red
    const PNG: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130];

    #[test]
    fn there_and_back() {
        let d = sample();
        let b = write(&d, &Export { pages: 3, page_para: vec![Some(0), Some(d.paras.len() - 2), None], ink: vec![Picture { page: 2, rect: [50.0, 50.0, 90.0, 40.0], png: PNG.to_vec() }] }).unwrap();
        if let Ok(p) = std::env::var("DOCX_OUT") { std::fs::write(p, &b).unwrap(); }
        let (e, lost) = read(&b).unwrap();
        assert!(lost.is_empty(), "{lost:?}");
        let body = |d: &Doc| d.paras.iter().filter(|p| !matches!(p.place, Place::Box(_))).cloned().collect::<Vec<_>>();
        let (x, y) = (body(&d), body(&e));
        assert_eq!(y.len(), x.len() + 1, "one empty paragraph for the page with only ink");
        for (p, q) in x.iter().zip(&y) {
            assert_eq!((&p.text, p.style, p.align, p.list, p.indent, p.break_before), (&q.text, q.style, q.align, q.list, q.indent, q.break_before));
            let f = |p: &Para| p.spans.iter().map(|s| { let mut f = s.fmt.clone(); if let Some(o) = &mut f.obj { o.media = 0; } (s.len, f) }).collect::<Vec<_>>();
            assert_eq!(f(p), f(q), "{}", p.text);
        }
        assert_eq!(d.numbers(), e.numbers()[..d.numbers().len()]);
        assert_eq!((d.page.header.as_str(), true), (e.page.header.as_str(), e.page.numbers));
        assert!((d.page.w - e.page.w).abs() < 0.1 && (d.page.left - e.page.left).abs() < 0.1);
        assert_eq!(e.tables.values().next(), d.tables.values().next());
        assert_eq!(e.styles.get(&Style::H1), Some(&StyleDef::builtin(Style::H1)));
        assert_eq!(e.items.iter().filter(|i| matches!(i.kind, Kind::Image { .. })).count(), 2);
        assert_eq!(e.paras.last().unwrap().text, "in the box");
    }
}
