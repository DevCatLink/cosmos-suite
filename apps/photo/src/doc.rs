//! The editable document: develop settings, retouching, layers. Everything is parametric
//! (numbers, curves, brush dabs and shapes in source-pixel coordinates), so the whole edit
//! fits in a small sidecar JSON next to the photo and re-opening restores it exactly.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Point operations shared by Develop and adjustment layers. Sliders are -1..1 unless noted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tone {
    /// Stops, -5..5.
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    /// Raw: Kelvin (2000..25000). Other files and adjustment layers: relative -100..100.
    pub temp: f32,
    /// Raw: -150..150 (Lightroom-like). Other: -100..100.
    pub tint: f32,
    pub vibrance: f32,
    pub saturation: f32,
    /// Per colour band (red, orange, yellow, green, aqua, blue, purple, magenta):
    /// hue shift in degrees (-30..30), saturation (-1..1), luminance (-1..1).
    pub hsl: [[f32; 3]; 8],
    pub curves: Curves,
}

impl Default for Tone {
    fn default() -> Self {
        Tone { exposure: 0.0, contrast: 0.0, highlights: 0.0, shadows: 0.0, whites: 0.0, blacks: 0.0, temp: 0.0, tint: 0.0,
            vibrance: 0.0, saturation: 0.0, hsl: [[0.0; 3]; 8], curves: Curves::default() }
    }
}

/// Tone curves: control points (x, y) in 0..1, sorted by x. Master first, then R, G, B.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Curves { pub master: Vec<[f32; 2]>, pub r: Vec<[f32; 2]>, pub g: Vec<[f32; 2]>, pub b: Vec<[f32; 2]> }

impl Default for Curves {
    fn default() -> Self { let l = vec![[0.0, 0.0], [1.0, 1.0]]; Curves { master: l.clone(), r: l.clone(), g: l.clone(), b: l } }
}
impl Curves {
    pub fn is_identity(&self) -> bool { *self == Curves::default() }
    pub fn channel_mut(&mut self, i: usize) -> &mut Vec<[f32; 2]> { match i { 1 => &mut self.r, 2 => &mut self.g, 3 => &mut self.b, _ => &mut self.master } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Detail {
    pub clarity: f32,
    /// 0..1
    pub sharpen: f32,
    /// Pixels, 0.5..3
    pub sharpen_radius: f32,
    /// 0..1: 0 sharpens everywhere, 1 only strong edges.
    pub sharpen_masking: f32,
    pub nr_luma: f32,
    pub nr_chroma: f32,
}
impl Default for Detail {
    fn default() -> Self { Detail { clarity: 0.0, sharpen: 0.0, sharpen_radius: 1.0, sharpen_masking: 0.0, nr_luma: 0.0, nr_chroma: 0.0 } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    /// -1 (dark) .. 1 (light)
    pub vignette: f32,
    /// Where the vignette starts, 0..1.
    pub vignette_mid: f32,
    /// 0 follows the frame, 1 = circle.
    pub vignette_round: f32,
    pub grain: f32,
    /// Grain size in output pixels, 1..4.
    pub grain_size: f32,
}
impl Default for Effects {
    fn default() -> Self { Effects { vignette: 0.0, vignette_mid: 0.5, vignette_round: 0.0, grain: 0.0, grain_size: 1.5 } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lens {
    /// Index into color::LENSES + 1; 0 = none; -1 = automatic (from the file's lens id).
    pub profile: i32,
    /// Focal length for the profile (mm); from EXIF when known.
    pub focal: f32,
    /// Manual distortion (-1 barrel fix .. 1 pincushion fix).
    pub distortion: f32,
    /// Manual vignetting correction 0..1.
    pub vignetting: f32,
    /// Manual chromatic aberration (red/blue scale) -1..1.
    pub ca: f32,
}
impl Default for Lens { fn default() -> Self { Lens { profile: -1, focal: 0.0, distortion: 0.0, vignetting: 0.0, ca: 0.0 } } }

/// Crop aspect presets.
pub const ASPECTS: &[(&str, f32)] = &[("Free", 0.0), ("Original", -1.0), ("1:1", 1.0), ("3:2", 1.5), ("4:3", 4.0 / 3.0), ("16:9", 16.0 / 9.0), ("5:4", 1.25), ("4:5", 0.8), ("2:3", 2.0 / 3.0), ("9:16", 9.0 / 16.0)];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Geometry {
    /// Quarter turns clockwise.
    pub rot90: u8,
    pub flip_h: bool,
    pub flip_v: bool,
    /// Straighten angle in degrees (-45..45).
    pub angle: f32,
    /// Crop in the rotated/flipped photo: centre x, y and size w, h (fractions of its width/height).
    pub crop: [f32; 4],
    /// Index into ASPECTS.
    pub aspect: usize,
}
impl Default for Geometry { fn default() -> Self { Geometry { rot90: 0, flip_h: false, flip_v: false, angle: 0.0, crop: [0.5, 0.5, 1.0, 1.0], aspect: 0 } } }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Develop {
    pub tone: Tone,
    pub detail: Detail,
    pub effects: Effects,
    pub lens: Lens,
    pub geom: Geometry,
}

/// One brush dab in source pixels: x, y, radius, strength (flow × pen pressure).
pub type Dab = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShapeKind { Ellipse, Rect }

/// A selection shape in source pixels (rotated box).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub kind: ShapeKind,
    pub center: [f32; 2],
    pub half: [f32; 2],
    /// Radians.
    pub angle: f32,
    /// Feather width in source pixels.
    pub feather: f32,
    /// Everything outside the shape.
    #[serde(default)] pub invert: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Geom {
    /// Brush stroke. `Arc` keeps history snapshots cheap: only new strokes allocate.
    Dabs(Arc<Vec<Dab>>),
    Shape(Shape),
    /// Linear gradient: full at `a`, nothing at `b`, unlimited to both sides (source pixels).
    Linear { a: [f32; 2], b: [f32; 2] },
}

/// A paint/mask operation: draw `value` (mask 0..1) or `color` (pixel layer) with `geom`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub geom: Geom,
    /// Brush hardness 0..1 (dabs).
    #[serde(default)] pub hardness: f32,
    /// Mask value, or straight sRGB colour for pixel layers; alpha = opacity.
    pub color: [f32; 4],
    /// Remove instead of add (pixel layer eraser).
    #[serde(default)] pub erase: bool,
    /// Limited to this selection.
    #[serde(default)] pub clip: Option<Shape>,
}

impl Op {
    /// Something the Gradient tool can edit: a linear gradient or an ellipse (also one from a selection).
    pub fn is_gradient(&self) -> bool { matches!(self.geom, Geom::Linear { .. } | Geom::Shape(Shape { kind: ShapeKind::Ellipse, .. })) }
    /// On a mask: hides instead of shows.
    pub fn subtracts(&self) -> bool { self.erase || self.color[0] < 0.5 }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mask {
    /// Starting value: 1 = shows everything, 0 = hides everything.
    pub base: f32,
    pub ops: Vec<Op>,
    #[serde(default = "yes")] pub enabled: bool,
    /// Show where the mask hides and hide where it shows.
    #[serde(default)] pub inverted: bool,
}
fn yes() -> bool { true }

/// Clone / heal stroke on the photo: copy from `offset` away (source pixels).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Retouch {
    pub dabs: Arc<Vec<Dab>>,
    pub offset: [f32; 2],
    pub hardness: f32,
    /// Healing (match surrounding colour/brightness) instead of a plain clone.
    pub heal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blend { Normal, Multiply, Screen, Overlay, SoftLight, HardLight, Darken, Lighten, ColorDodge, ColorBurn, Difference, Add, Hue, Saturation, Color, Luminosity }

impl Blend {
    pub const ALL: [Blend; 16] = [Blend::Normal, Blend::Multiply, Blend::Screen, Blend::Overlay, Blend::SoftLight, Blend::HardLight, Blend::Darken, Blend::Lighten,
        Blend::ColorDodge, Blend::ColorBurn, Blend::Difference, Blend::Add, Blend::Hue, Blend::Saturation, Blend::Color, Blend::Luminosity];
    pub fn name(self) -> &'static str {
        match self {
            Blend::Normal => "Normal", Blend::Multiply => "Multiply", Blend::Screen => "Screen", Blend::Overlay => "Overlay", Blend::SoftLight => "Soft Light",
            Blend::HardLight => "Hard Light", Blend::Darken => "Darken", Blend::Lighten => "Lighten", Blend::ColorDodge => "Colour Dodge", Blend::ColorBurn => "Colour Burn",
            Blend::Difference => "Difference", Blend::Add => "Add", Blend::Hue => "Hue", Blend::Saturation => "Saturation", Blend::Color => "Colour", Blend::Luminosity => "Luminosity",
        }
    }
    /// Shader index (matches `blend()` in shaders.hlsl).
    pub fn index(self) -> u32 { Blend::ALL.iter().position(|b| *b == self).unwrap_or(0) as u32 }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LayerKind {
    /// The Develop tone controls as a layer over everything below.
    Adjust(Tone),
    /// Painted pixels (brush strokes and filled selections).
    Pixel(Vec<Op>),
    /// Another image placed on top: centre (source px), width in source px, rotation (rad).
    Image { path: String, center: [f32; 2], width: f32, angle: f32 },
    /// Text that stays editable.
    Text(TextLayer),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextAlign { Left, #[default] Center, Right }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextLayer {
    pub text: String,
    /// Font family as Windows names it.
    pub font: String,
    /// Font size (em) in source pixels.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub align: TextAlign,
    /// Extra space between letters, as a fraction of the font size.
    pub spacing: f32,
    /// sRGB.
    pub color: [f32; 3],
    /// Centre of the text's box (source pixels) and its rotation (rad).
    pub center: [f32; 2],
    pub angle: f32,
}
impl Default for TextLayer {
    fn default() -> Self {
        TextLayer { text: String::new(), font: "Segoe UI".into(), size: 100.0, bold: false, italic: false, align: TextAlign::Center, spacing: 0.0, color: [1.0; 3], center: [0.0; 2], angle: 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: u32,
    pub name: String,
    pub kind: LayerKind,
    pub visible: bool,
    pub opacity: f32,
    pub blend: Blend,
    pub mask: Option<Mask>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Doc {
    pub develop: Develop,
    pub retouch: Vec<Retouch>,
    /// Bottom to top, above the photo.
    pub layers: Vec<Layer>,
    pub next_id: u32,
}

impl Doc {
    pub fn alloc_id(&mut self) -> u32 { self.next_id += 1; self.next_id }
    pub fn layer(&self, id: u32) -> Option<&Layer> { self.layers.iter().find(|l| l.id == id) }
    pub fn layer_mut(&mut self, id: u32) -> Option<&mut Layer> { self.layers.iter_mut().find(|l| l.id == id) }
}

/// The sidecar file `<photo file name>.galaxyphoto.json`.
#[derive(Serialize, Deserialize)]
pub struct Sidecar {
    pub app: String,
    pub version: u32,
    /// The photo's file name (for humans; the sidecar sits next to it).
    pub photo: String,
    pub doc: Doc,
}

pub fn sidecar_path(photo: &std::path::Path) -> std::path::PathBuf {
    let mut s = photo.as_os_str().to_owned();
    s.push(".galaxyphoto.json");
    std::path::PathBuf::from(s)
}

/// The saved edits, or Ok(None) when there are none. Edits that exist but can't be read are an
/// error: a copy is kept, because the next edit writes a new sidecar over them.
pub fn load_sidecar(photo: &std::path::Path) -> Result<Option<Doc>, String> {
    let p = sidecar_path(photo);
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let b = match std::fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("The saved edits ({name}) couldn't be read: {e}")),
    };
    if let Ok(s) = serde_json::from_slice::<Sidecar>(&b) { return Ok(Some(s.doc)); }
    Err(match keep_unreadable(&p, &b) {
        Ok(copy) => format!("The saved edits are damaged. A copy was kept as {}.", copy.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
        Err(e) => format!("The saved edits ({name}) are damaged and couldn't be copied: {e}"),
    })
}

/// Copy a damaged sidecar to `<sidecar>.unreadable` (`.unreadable-2`, … when that name holds
/// something else). Opening the photo again doesn't add more copies.
fn keep_unreadable(sidecar: &std::path::Path, bytes: &[u8]) -> std::io::Result<std::path::PathBuf> {
    let mut n = 1;
    loop {
        let mut s = sidecar.as_os_str().to_owned();
        s.push(if n == 1 { ".unreadable".to_string() } else { format!(".unreadable-{n}") });
        let copy = std::path::PathBuf::from(s);
        match std::fs::read(&copy) {
            Ok(b) if b == bytes => return Ok(copy),
            Ok(_) => n += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => { write_file(&copy, bytes)?; return Ok(copy); }
            Err(e) => return Err(e),
        }
    }
}

/// Write to `<file>.tmp`, then rename: a crash, a full disk or a power cut never leaves an empty or
/// half-written file (nor the temporary one).
pub fn write_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, bytes)?;
        f.sync_all() // on the disk before the rename, or a power cut can leave an empty file
    };
    let r = write().and_then(|_| std::fs::rename(&tmp, path));
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

pub fn save_sidecar(photo: &std::path::Path, doc: &Doc) -> std::io::Result<()> {
    let sc = Sidecar { app: "Cosmos Photo".into(), version: 1, photo: photo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), doc: doc.clone() };
    let bytes = serde_json::to_vec(&sc).map_err(std::io::Error::other)?;
    write_file(&sidecar_path(photo), &bytes)
}

// ---------------------------------------------------------------------------------------------- presets

/// A develop look (no white balance, geometry or lens: those belong to the individual photo).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub tone: Tone,
    pub detail: Detail,
    pub effects: Effects,
    /// Warmer (+) or cooler (-) than the photo's own white balance, -1..1. Looks saved in Cosmos Gallery have it.
    #[serde(default)] pub warmth: f32,
}

/// `temp` made warmer or cooler by `w` (-1..1): equal steps look equally strong at any Kelvin value.
pub fn warmed(temp: f32, w: f32) -> f32 {
    if temp < 1000.0 { return (temp + w * 50.0).clamp(-100.0, 100.0); } // JPEG and PNG: not in Kelvin
    (1e6 / (1e6 / temp - w * 60.0).max(20.0)).clamp(2000.0, 25000.0).round()
}

impl Preset {
    pub fn from_develop(name: &str, d: &Develop) -> Self { Preset { name: name.into(), tone: d.tone.clone(), detail: d.detail.clone(), effects: d.effects.clone(), warmth: 0.0 } }
    /// `as_shot`: the photo's own white balance, where a warmer or cooler look starts from.
    pub fn apply(&self, d: &mut Develop, as_shot: f32) {
        let temp = if self.warmth == 0.0 { d.tone.temp } else { warmed(as_shot, self.warmth) };
        let tint = d.tone.tint;
        d.tone = self.tone.clone();
        d.tone.temp = temp;
        d.tone.tint = tint;
        d.detail = self.detail.clone();
        d.effects = self.effects.clone();
    }
}

pub fn builtin_presets() -> Vec<Preset> {
    let base = Develop::default();
    let mk = |name: &str, f: &dyn Fn(&mut Develop)| { let mut d = base.clone(); f(&mut d); Preset::from_develop(name, &d) };
    vec![
        mk("Natural", &|d| { d.tone.vibrance = 0.15; d.tone.contrast = 0.05; d.tone.highlights = -0.15; d.tone.shadows = 0.1; d.detail.clarity = 0.05; d.detail.sharpen = 0.25; }),
        mk("Vivid", &|d| { d.tone.vibrance = 0.35; d.tone.saturation = 0.1; d.tone.contrast = 0.2; d.tone.highlights = -0.25; d.tone.shadows = 0.15; d.tone.blacks = -0.1; d.detail.clarity = 0.15; d.detail.sharpen = 0.35; }),
        mk("B&W", &|d| {
            d.tone.saturation = -1.0; d.tone.contrast = 0.25; d.tone.whites = 0.1; d.tone.blacks = -0.15; d.detail.clarity = 0.2; d.detail.sharpen = 0.3;
            // classic orange-filter mix: brighter skin, darker skies
            d.tone.hsl[1][2] = 0.2; d.tone.hsl[5][2] = -0.35; d.tone.hsl[4][2] = -0.15;
            d.effects.grain = 0.15;
        }),
        mk("Film", &|d| {
            d.tone.contrast = -0.1; d.tone.highlights = -0.3; d.tone.saturation = -0.12; d.tone.vibrance = 0.1;
            // faded blacks and soft whites, slightly warm shadows
            d.tone.curves.master = vec![[0.0, 0.06], [0.25, 0.24], [0.75, 0.8], [1.0, 0.95]];
            d.tone.curves.r = vec![[0.0, 0.02], [1.0, 1.0]];
            d.tone.curves.b = vec![[0.0, 0.0], [1.0, 0.96]];
            d.effects.grain = 0.3; d.effects.grain_size = 1.8; d.effects.vignette = -0.2;
        }),
    ]
}

pub fn presets_dir() -> std::path::PathBuf { crate::app::data_dir().join("presets") }

pub fn user_presets() -> Vec<Preset> {
    let mut v: Vec<Preset> = std::fs::read_dir(presets_dir()).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice(&b).ok()))
        .collect();
    v.sort_by_key(|p| p.name.to_lowercase());
    v
}

pub fn save_user_preset(p: &Preset) -> std::io::Result<()> {
    let _ = std::fs::create_dir_all(presets_dir());
    let file: String = p.name.chars().map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' }).collect();
    write_file(&presets_dir().join(format!("{file}.json")), &serde_json::to_vec_pretty(p).map_err(std::io::Error::other)?)
}

pub fn delete_user_preset(name: &str) {
    for e in std::fs::read_dir(presets_dir()).into_iter().flatten().flatten() {
        if let Ok(b) = std::fs::read(e.path()) {
            if serde_json::from_slice::<Preset>(&b).is_ok_and(|p| p.name == name) { let _ = std::fs::remove_file(e.path()); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sidecar_roundtrip() {
        let mut d = Doc::default();
        d.develop.tone.exposure = 0.7;
        let id = d.alloc_id();
        d.layers.push(Layer { id, name: "Curves".into(), kind: LayerKind::Adjust(Tone::default()), visible: true, opacity: 0.8, blend: Blend::SoftLight,
            mask: Some(Mask { base: 0.0, enabled: true, inverted: false, ops: vec![Op { geom: Geom::Dabs(Arc::new(vec![[10.0, 20.0, 30.0, 0.5]])), hardness: 0.5, color: [1.0; 4], erase: false, clip: None }] }) });
        d.retouch.push(Retouch { dabs: Arc::new(vec![[1.0, 2.0, 3.0, 1.0]]), offset: [5.0, 6.0], hardness: 0.7, heal: true });
        let dir = std::env::temp_dir().join("galaxyphoto_test");
        let _ = std::fs::create_dir_all(&dir);
        let photo = dir.join("SAM_0001.SRW");
        save_sidecar(&photo, &d).unwrap();
        assert_eq!(load_sidecar(&photo).unwrap().unwrap(), d);
        // older/newer sidecars with missing fields still load
        let partial: Doc = serde_json::from_str(r#"{"develop":{"tone":{"exposure":1.0}}}"#).unwrap();
        assert_eq!(partial.develop.tone.exposure, 1.0);
        assert_eq!(partial.develop.detail.sharpen_radius, 1.0);
    }

    #[test]
    fn warm_looks() {
        // a look saved before looks had a warmth still loads and keeps the white balance
        let mut json = serde_json::to_value(Preset::from_develop("Old", &Develop::default())).unwrap();
        json.as_object_mut().unwrap().remove("warmth");
        let mut p: Preset = serde_json::from_value(json).unwrap();
        let mut d = Develop::default();
        d.tone.temp = 4000.0;
        p.apply(&mut d, 5500.0);
        assert_eq!(d.tone.temp, 4000.0);
        // applying a warm look twice doesn't make it warmer still
        p.warmth = 0.5;
        p.apply(&mut d, 5500.0);
        let once = d.tone.temp;
        p.apply(&mut d, 5500.0);
        assert!(once > 5500.0 && d.tone.temp == once);
        assert_eq!(warmed(5500.0, 0.0), 5500.0);
        assert!(warmed(5500.0, -1.0) < 5500.0 && warmed(0.0, 1.0) == 50.0);
    }

    #[test]
    fn older_edits_open_unchanged() {
        // layers as 0.2.9 wrote them
        let old = r#"{"layers":[{"id":1,"name":"Adjustment 1","kind":{"Adjust":{}},"visible":true,"opacity":1.0,"blend":"Normal","mask":{"base":0.0,"ops":[
            {"geom":{"Shape":{"kind":"Ellipse","center":[10.0,20.0],"half":[5.0,6.0],"angle":0.0,"feather":3.0,"invert":false}},"hardness":1.0,"color":[1.0,1.0,1.0,1.0],"erase":false,"clip":null},
            {"geom":{"Dabs":[[1.0,2.0,3.0,0.5]]},"hardness":0.5,"color":[1.0,1.0,1.0,1.0],"erase":false,"clip":null}],"enabled":true,"inverted":false}},
            {"id":2,"name":"b.jpg","kind":{"Image":{"path":"b.jpg","center":[1.0,2.0],"width":3.0,"angle":0.0}},"visible":true,"opacity":1.0,"blend":"Normal","mask":null}],"next_id":2}"#;
        let d: Doc = serde_json::from_str(old).unwrap();
        assert_eq!(d.layers[0].mask.as_ref().unwrap().ops.len(), 2);
        assert!(matches!(d.layers[1].kind, LayerKind::Image { .. }));
    }

    #[test]
    fn gradients_and_text_roundtrip() {
        let mut d = Doc::default();
        let op = Op { geom: Geom::Linear { a: [1.0, 2.0], b: [3.0, 4.0] }, hardness: 1.0, color: [1.0; 4], erase: false, clip: None };
        d.layers.push(Layer { id: 1, name: "Caption".into(), kind: LayerKind::Text(TextLayer { text: "Grüße\n2026".into(), align: TextAlign::Right, ..Default::default() }), visible: true, opacity: 1.0,
            blend: Blend::Normal, mask: Some(Mask { base: 0.0, ops: vec![op], enabled: true, inverted: false }) });
        assert_eq!(serde_json::from_slice::<Doc>(&serde_json::to_vec(&d).unwrap()).unwrap(), d);
        // later versions may add more settings
        let t: LayerKind = serde_json::from_str(r#"{"Text":{"text":"Hi","glow":1}}"#).unwrap();
        assert!(matches!(t, LayerKind::Text(t) if t.text == "Hi" && t.font == "Segoe UI"));
    }

    #[test]
    fn damaged_sidecar_is_kept() {
        let dir = std::env::temp_dir().join("galaxyphoto_test_damaged");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("SAM_0002.SRW");
        assert_eq!(load_sidecar(&photo), Ok(None));
        let copies = || std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".unreadable")).count();
        std::fs::write(sidecar_path(&photo), b"{\"app\":\"Gal").unwrap();
        assert!(load_sidecar(&photo).is_err());
        assert!(load_sidecar(&photo).is_err());
        assert_eq!(copies(), 1);
        std::fs::write(sidecar_path(&photo), b"other").unwrap();
        assert!(load_sidecar(&photo).is_err());
        assert_eq!(copies(), 2);
        // a new edit replaces the sidecar and leaves the copies alone
        save_sidecar(&photo, &Doc::default()).unwrap();
        assert_eq!(load_sidecar(&photo), Ok(Some(Doc::default())));
        assert_eq!(std::fs::read(dir.join("SAM_0002.SRW.galaxyphoto.json.unreadable")).unwrap(), b"{\"app\":\"Gal");
    }

    #[test]
    fn failed_write_leaves_nothing() {
        let dir = std::env::temp_dir().join("galaxyphoto_test_write");
        let _ = std::fs::remove_dir_all(&dir);
        // a folder in place of the file: the rename fails
        std::fs::create_dir_all(dir.join("a.json").join("x")).unwrap();
        assert!(write_file(&dir.join("a.json"), b"1").is_err());
        assert!(!dir.join("a.json.tmp").exists());
    }
}
