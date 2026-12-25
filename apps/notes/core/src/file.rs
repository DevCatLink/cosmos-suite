//! `.cosmosnote`: a ZIP with note.json (text and layout), ink.bin (the points of all pen lines), the
//! pictures as they were, the PDF that is written on, and a small preview.

use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ink;
use crate::model::*;

pub const EXT: &str = "cosmosnote";
/// Raised when older versions couldn't read a new file correctly.
const VERSION: u32 = 1;
/// No single part of a note is bigger; stops files that unpack to something huge.
const MAX: u64 = 1 << 30;

#[derive(Serialize, Deserialize)]
struct Note {
    version: u32,
    app: String,
    page: Page,
    styles: std::collections::BTreeMap<Style, StyleDef>,
    paras: Vec<Arc<Para>>,
    tables: std::collections::BTreeMap<Id, Arc<Table>>,
    items: Vec<ItemRec>,
    media: Vec<(Id, String)>,
    #[serde(default)] pdf_pages: Vec<[f32; 2]>,
    min_pages: u32,
    next: Id,
}

#[derive(Serialize, Deserialize)]
struct ItemRec { id: Id, page: u32, #[serde(default, skip_serializing_if = "Option::is_none")] anchor: Option<(Id, f32)>, kind: KindRec }

#[derive(Serialize, Deserialize)]
enum KindRec {
    Stroke { pen: Pen, color: Rgb, width: f32, #[serde(default)] closed: bool },
    Image { media: Id, rect: [f32; 4] },
    Text { rect: [f32; 4], #[serde(default)] fill: Option<Rgb> },
}

/// The file's bytes. `preview` is a PNG of the first page.
pub fn write(d: &Doc, preview: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let media = d.used_media();
    let mut dots = Vec::new();
    let items = d.items.iter().map(|i| ItemRec { id: i.id, page: i.page, anchor: i.anchor, kind: match &i.kind {
        Kind::Stroke(s) => { ink::encode(s, &mut dots); KindRec::Stroke { pen: s.pen, color: s.color, width: s.width, closed: s.closed } }
        Kind::Image { media, rect } => KindRec::Image { media: *media, rect: *rect },
        Kind::Text { rect, fill } => KindRec::Text { rect: *rect, fill: *fill },
    } }).collect();
    let note = Note { version: VERSION, app: format!("Cosmos Notes {}", env!("CARGO_PKG_VERSION")), page: d.page.clone(), styles: d.styles.clone(), paras: d.paras.clone(), tables: d.tables.clone(),
        items, media: media.iter().map(|(k, m)| (*k, m.ext.clone())).collect(), pdf_pages: d.pdf_pages.clone(), min_pages: d.min_pages, next: d.next };
    let json = serde_json::to_vec(&note).map_err(|e| e.to_string())?;
    let mut z = Zip::new();
    z.add("note.json", &json, true)?;
    z.add("ink.bin", &dots, true)?;
    if let Some(p) = preview { z.add("preview.png", p, false)?; }
    for (id, m) in &media { z.add(&format!("media/{id}.{}", m.ext), &m.bytes, false)?; }
    if let Some(p) = &d.pdf { z.add("page.pdf", &p.bytes, false)?; }
    z.finish()
}

pub fn read(bytes: &[u8]) -> Result<Doc, String> {
    let mut z = Unzip::new(bytes)?;
    let json = z.get("note.json")?;
    let v: serde_json::Value = serde_json::from_slice(&json).map_err(|e| format!("This note is damaged: {e}"))?;
    if v["version"].as_u64().unwrap_or(0) > VERSION as u64 { return Err("This note was made with a newer Cosmos Notes. Update the app to open it.".into()); }
    let n: Note = serde_json::from_value(v).map_err(|e| format!("This note is damaged: {e}"))?;
    let dots = z.get("ink.bin").unwrap_or_default();
    let mut rest = &dots[..];
    let mut d = Doc { paras: n.paras, tables: n.tables, styles: n.styles, page: n.page, min_pages: n.min_pages.clamp(1, 5000), pdf_pages: n.pdf_pages, next: n.next, ..Default::default() };
    for i in n.items {
        let kind = match i.kind {
            KindRec::Stroke { pen, color, width, closed } => Kind::Stroke(Stroke { pen, color, width, closed, pts: ink::decode(&mut rest).ok_or("The ink in this note is damaged.")? }),
            KindRec::Image { media, rect } => Kind::Image { media, rect },
            KindRec::Text { rect, fill } => Kind::Text { rect, fill },
        };
        d.items.push(Arc::new(Item { id: i.id, page: i.page.min(5000), anchor: i.anchor, kind }));
    }
    for (id, ext) in n.media { if let Ok(bytes) = z.get(&format!("media/{id}.{ext}")) { d.media.insert(id, Arc::new(Media { ext, bytes })); } }
    if !d.pdf_pages.is_empty() { d.pdf = Some(Arc::new(Media { ext: "pdf".into(), bytes: z.get("page.pdf")? })); }
    mend(&mut d);
    Ok(d)
}

/// A file changed by hand or by another program must not be able to stop the app.
pub fn mend(d: &mut Doc) {
    let mut top = d.next;
    for p in &mut d.paras {
        top = top.max(p.id + 1);
        let mut at = 0;
        let ok = p.spans.iter().all(|s| { at += s.len; s.len > 0 && p.text.is_char_boundary(at.min(p.text.len())) && at <= p.text.len() }) && at == p.text.len();
        if !ok || p.text.contains('\n') { let q = Arc::make_mut(p); q.text = q.text.replace('\n', " "); q.spans = if q.text.is_empty() { Vec::new() } else { vec![Span { len: q.text.len(), fmt: Fmt::default() }] }; }
        if p.list.is_some_and(|l| l.level > 8) { Arc::make_mut(p).list.as_mut().unwrap().level = 8; }
    }
    for i in &d.items { top = top.max(i.id + 1); }
    for t in d.tables.values_mut() { if t.cols.is_empty() || t.rows == 0 || t.cols.iter().any(|c| !(*c > 0.0)) { let t = Arc::make_mut(t); t.rows = t.rows.max(1); let n = t.cols.len().max(1); t.cols = vec![1.0 / n as f32; n]; } }
    top = top.max(d.tables.keys().chain(d.media.keys()).max().map_or(0, |m| m + 1));
    let p = &mut d.page;
    if !(72.0..=5000.0).contains(&p.w) || !(72.0..=5000.0).contains(&p.h) { let q = Page::default(); (p.w, p.h) = (q.w, q.h); }
    // some width and height for the text always stays
    p.left = p.left.clamp(0.0, p.w * 0.4); p.right = p.right.clamp(0.0, p.w * 0.4);
    p.top = p.top.clamp(0.0, p.h * 0.4); p.bottom = p.bottom.clamp(0.0, p.h * 0.4);
    for s in &mut d.pdf_pages { for x in s { *x = if x.is_finite() { x.clamp(10.0, 14400.0) } else { 600.0 }; } }
    d.next = top;
    d.normalize();
}

/// Only the preview and the text: for the library, without unpacking pictures.
pub fn peek(path: &Path) -> Option<(Option<Vec<u8>>, String)> {
    let f = std::fs::File::open(path).ok()?;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).ok()?;
    let mut get = |n: &str| { let e = z.by_name(n).ok()?; let mut v = Vec::new(); e.take(64 << 20).read_to_end(&mut v).ok()?; Some(v) };
    let preview = get("preview.png");
    #[derive(Deserialize)]
    struct T { text: String }
    #[derive(Deserialize)]
    struct N { paras: Vec<T> }
    let n: N = serde_json::from_slice(&get("note.json")?).ok()?;
    Some((preview, n.paras.into_iter().map(|p| p.text).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n").replace(OBJ, "")))
}

/// Never leaves half a file behind: writes beside it, then swaps.
pub fn save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".saving");
    let tmp = std::path::PathBuf::from(tmp);
    let r = (|| { let mut f = std::fs::File::create(&tmp)?; f.write_all(bytes)?; f.sync_all()?; drop(f); std::fs::rename(&tmp, path) })();
    r.map_err(|e| { let _ = std::fs::remove_file(&tmp); format!("Couldn't save {}: {e}", path.display()) })
}

pub(crate) struct Zip(zip::ZipWriter<Cursor<Vec<u8>>>);
impl Zip {
    pub fn new() -> Zip { Zip(zip::ZipWriter::new(Cursor::new(Vec::new()))) }
    pub fn add(&mut self, name: &str, data: &[u8], pack: bool) -> Result<(), String> {
        let o = zip::write::SimpleFileOptions::default().compression_method(if pack { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored }).large_file(data.len() > 0x7fff_ffff);
        self.0.start_file(name, o).map_err(|e| e.to_string())?;
        self.0.write_all(data).map_err(|e| e.to_string())
    }
    pub fn finish(self) -> Result<Vec<u8>, String> { Ok(self.0.finish().map_err(|e| e.to_string())?.into_inner()) }
}

pub(crate) struct Unzip<'a>(zip::ZipArchive<Cursor<&'a [u8]>>);
impl<'a> Unzip<'a> {
    pub fn new(b: &'a [u8]) -> Result<Unzip<'a>, String> { zip::ZipArchive::new(Cursor::new(b)).map(Unzip).map_err(|_| "This file is damaged or not a document.".to_string()) }
    pub fn get(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let e = self.0.by_name(name).map_err(|_| format!("{name} is missing in this file."))?;
        let mut v = Vec::new();
        e.take(MAX + 1).read_to_end(&mut v).map_err(|e| format!("This file is damaged: {e}"))?;
        if v.len() as u64 > MAX { return Err("This file is too big.".into()); }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Pos;

    #[test]
    fn there_and_back() {
        let mut d = Doc::new();
        d.insert(Pos::default(), "Title\nText with ümlaut", &Fmt { bold: Some(true), ..Default::default() });
        d.insert_table(Pos::new(1, 0), 2, 3);
        let m = d.id();
        d.media.insert(m, Arc::new(Media { ext: "png".into(), bytes: vec![1, 2, 3] }));
        d.insert_picture(Pos::new(0, 5), m, 40.0, 30.0);
        for k in [Kind::Stroke(Stroke { pen: Pen::Brush, color: [1, 2, 3], width: 3.0, pts: vec![[1.0, 2.0, 1.0], [5.5, 6.25, 0.0]], closed: false }), Kind::Text { rect: [10.0, 10.0, 100.0, 20.0], fill: Some([9, 9, 9]) }] { let id = d.id(); d.items.push(Arc::new(Item { id, page: 2, anchor: Some((1, 64.0)), kind: k })); }
        d.normalize();
        d.media.insert(999, Arc::new(Media { ext: "png".into(), bytes: vec![0; 10] }));
        let b = write(&d, Some(b"png")).unwrap();
        let mut e = read(&b).unwrap();
        d.media.remove(&999);
        assert_eq!(e.media.len(), 1);
        e.next = d.next;
        assert_eq!(e, d);
        let p = std::env::temp_dir().join(format!("cosmosnote-test-{}.cosmosnote", std::process::id()));
        save(&p, &b).unwrap();
        let (prev, text) = peek(&p).unwrap();
        assert_eq!((prev.unwrap(), text.as_str()), (b"png".to_vec(), "Title\nText with ümlaut"));
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn damaged_files() {
        assert!(read(b"hello").is_err());
        let mut d = Doc::new();
        d.insert(Pos::default(), "abc", &Fmt::default());
        let good = write(&d, None).unwrap();
        for i in (0..good.len()).step_by(3) { let mut b = good.clone(); b[i] ^= 0x55; let _ = read(&b); let _ = read(&good[..i]); }
        // spans that don't fit the text
        let mut p = (*d.paras[0]).clone();
        p.spans[0].len = 77;
        d.paras[0] = Arc::new(p);
        mend(&mut d);
        assert_eq!(d.paras[0].spans[0].len, 3);
    }
}
