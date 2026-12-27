//! Project model: compositions, layers, masks, effects and their animatable properties.
//! Plain data (serde) — saved as `.galaxymotion` JSON. Layer index 0 is the TOP layer (like AE).

pub mod anim;
pub mod fx;
pub mod geom;

use serde::{Deserialize, Serialize};

pub use anim::{Ease, Interp, Key, Prop, V4};
pub use fx::{Effect, FxKind, PKind};
pub use geom::Affine;

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Project {
    pub name: String,
    pub comps: Vec<Comp>,
    #[serde(default)] pub footage: Vec<FootageRef>,
    pub next_id: u64,
    /// Composition shown when the project opens.
    #[serde(default)] pub open_comp: u64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct FootageRef { pub id: u64, pub path: String }

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Comp {
    pub id: u64,
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub duration: f64,
    pub bg: [f32; 4],
    pub layers: Vec<Layer>,
    /// Work area (B / N): what RAM preview plays and the render queue renders by default.
    pub work: [f64; 2],
    /// Motion blur for the layers that have it switched on.
    #[serde(default)] pub motion_blur: bool,
    /// Shutter angle in degrees: 180 blurs over half a frame, 360 over a whole one.
    #[serde(default = "half_shutter")] pub shutter: f32,
}
fn half_shutter() -> f32 { 180.0 }
/// Largest shutter angle (two frames, like After Effects).
pub const MAX_SHUTTER: f32 = 720.0;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum Blend { #[default] Normal, Add, Multiply, Screen, Overlay, SoftLight, HardLight, Darken, Lighten, Difference, ColorDodge, ColorBurn }

impl Blend {
    pub const ALL: [Blend; 12] = [Blend::Normal, Blend::Add, Blend::Multiply, Blend::Screen, Blend::Overlay, Blend::SoftLight, Blend::HardLight,
        Blend::Darken, Blend::Lighten, Blend::Difference, Blend::ColorDodge, Blend::ColorBurn];
    pub fn name(self) -> &'static str {
        match self {
            Blend::Normal => "Normal", Blend::Add => "Add", Blend::Multiply => "Multiply", Blend::Screen => "Screen", Blend::Overlay => "Overlay",
            Blend::SoftLight => "Soft Light", Blend::HardLight => "Hard Light", Blend::Darken => "Darken", Blend::Lighten => "Lighten",
            Blend::Difference => "Difference", Blend::ColorDodge => "Color Dodge", Blend::ColorBurn => "Color Burn",
        }
    }
    /// Index used by the blend shader.
    pub fn shader_id(self) -> f32 { Blend::ALL.iter().position(|b| *b == self).unwrap_or(0) as f32 }
}

/// Track matte: the layer directly above is used as this layer's matte (and is hidden).
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum Matte { #[default] None, Alpha, AlphaInverted, Luma, LumaInverted }

impl Matte {
    pub const ALL: [Matte; 5] = [Matte::None, Matte::Alpha, Matte::AlphaInverted, Matte::Luma, Matte::LumaInverted];
    pub fn name(self) -> &'static str {
        match self { Matte::None => "No matte", Matte::Alpha => "Alpha matte", Matte::AlphaInverted => "Alpha inverted", Matte::Luma => "Luma matte", Matte::LumaInverted => "Luma inverted" }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Transform { pub anchor: Prop, pub pos: Prop, pub scale: Prop, pub rot: Prop, pub opacity: Prop }

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum ShapeKind { Rect, Ellipse, Polygon, Star }

impl ShapeKind {
    pub const ALL: [ShapeKind; 4] = [ShapeKind::Rect, ShapeKind::Ellipse, ShapeKind::Polygon, ShapeKind::Star];
    pub fn name(self) -> &'static str { match self { ShapeKind::Rect => "Rectangle", ShapeKind::Ellipse => "Ellipse", ShapeKind::Polygon => "Polygon", ShapeKind::Star => "Star" } }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct ShapeData {
    pub kind: ShapeKind,
    pub size: Prop,
    pub round: Prop,
    pub points: Prop,
    /// Star inner radius as % of the outer radius.
    pub inner: Prop,
    pub fill_on: bool,
    pub fill: Prop,
    pub stroke_on: bool,
    pub stroke: Prop,
    pub stroke_w: Prop,
    /// Trim paths (stroke only), in % of the outline length.
    pub trim_start: Prop,
    pub trim_end: Prop,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum Align { Left, #[default] Center, Right }

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct TextData {
    pub text: String,
    pub font: String,
    pub bold: bool,
    pub italic: bool,
    pub align: Align,
    pub size: Prop,
    pub color: Prop,
    /// AE tracking units: 1/1000 em.
    pub tracking: Prop,
    /// Line spacing in % of the font size.
    pub leading: Prop,
    #[serde(default)] pub animator: Option<TextAnimator>,
}

/// Per-character animator with a range selector (start/end/offset in % of the characters).
/// Characters inside the range get the animated offsets — e.g. animate Range Start 0→100 % with
/// Char Opacity 0 % for a typewriter, or Char Position (0, 80) for a rolling reveal.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct TextAnimator { pub start: Prop, pub end: Prop, pub offset: Prop, pub pos: Prop, pub scale: Prop, pub rot: Prop, pub opacity: Prop }

impl TextAnimator {
    pub fn new() -> Self {
        TextAnimator { start: Prop::f(0.0), end: Prop::f(100.0), offset: Prop::f(0.0), pos: Prop::xy(0.0, 0.0), scale: Prop::f(100.0), rot: Prop::f(0.0), opacity: Prop::f(0.0) }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub enum LayerKind {
    Solid { color: Prop, w: u32, h: u32 },
    Shape(ShapeData),
    Text(TextData),
    Footage { id: u64 },
    Precomp { comp: u64 },
    Adjustment { w: u32, h: u32 },
    Null,
}

impl LayerKind {
    pub fn label(&self) -> &'static str {
        match self {
            LayerKind::Solid { .. } => "Solid", LayerKind::Shape(_) => "Shape", LayerKind::Text(_) => "Text", LayerKind::Footage { .. } => "Footage",
            LayerKind::Precomp { .. } => "Precomp", LayerKind::Adjustment { .. } => "Adjustment", LayerKind::Null => "Null",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum MaskMode { None, #[default] Add, Subtract, Intersect, Difference, Lighten, Darken }

impl MaskMode {
    pub const ALL: [MaskMode; 7] = [MaskMode::None, MaskMode::Add, MaskMode::Subtract, MaskMode::Intersect, MaskMode::Difference, MaskMode::Lighten, MaskMode::Darken];
    pub fn name(self) -> &'static str {
        match self { MaskMode::None => "None", MaskMode::Add => "Add", MaskMode::Subtract => "Subtract", MaskMode::Intersect => "Intersect", MaskMode::Difference => "Difference", MaskMode::Lighten => "Lighten", MaskMode::Darken => "Darken" }
    }
}

/// Bezier vertex in layer space; `i`/`o` are tangents relative to `p`.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub struct Vtx { pub p: [f32; 2], #[serde(default)] pub i: [f32; 2], #[serde(default)] pub o: [f32; 2] }

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Mask {
    pub name: String,
    pub verts: Vec<Vtx>,
    pub closed: bool,
    pub mode: MaskMode,
    pub inverted: bool,
    pub feather: Prop,
    pub opacity: Prop,
    pub expansion: Prop,
}

impl Mask {
    pub fn new(name: String, verts: Vec<Vtx>) -> Self {
        Mask { name, verts, closed: true, mode: MaskMode::Add, inverted: false, feather: Prop::f(0.0), opacity: Prop::f(100.0), expansion: Prop::f(0.0) }
    }
    pub fn rect(name: String, x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        let v = |x, y| Vtx { p: [x, y], i: [0.0; 2], o: [0.0; 2] };
        Mask::new(name, vec![v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1)])
    }
    pub fn ellipse(name: String, x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        let (cx, cy, rx, ry) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5, (x1 - x0).abs() * 0.5, (y1 - y0).abs() * 0.5);
        const K: f32 = 0.552_284_8; // circle by four cubic beziers
        let verts = vec![
            Vtx { p: [cx, cy - ry], i: [-rx * K, 0.0], o: [rx * K, 0.0] },
            Vtx { p: [cx + rx, cy], i: [0.0, -ry * K], o: [0.0, ry * K] },
            Vtx { p: [cx, cy + ry], i: [rx * K, 0.0], o: [-rx * K, 0.0] },
            Vtx { p: [cx - rx, cy], i: [0.0, ry * K], o: [0.0, -ry * K] },
        ];
        Mask::new(name, verts)
    }
}

/// GL Transition that blends from the layers below into this layer at its in point.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Transition { pub name: String, pub dur: f32 }

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Layer {
    pub id: u64,
    pub name: String,
    pub kind: LayerKind,
    #[serde(default = "yes")] pub visible: bool,
    #[serde(default)] pub solo: bool,
    /// Sound of videos and nested compositions: on or off, and how loud (in %).
    #[serde(default = "yes")] pub audio: bool,
    #[serde(default = "full")] pub volume: Prop,
    #[serde(default)] pub locked: bool,
    /// Layer time 0 in composition time (keyframes and footage are relative to it).
    pub start: f64,
    pub in_pt: f64,
    pub out_pt: f64,
    #[serde(default)] pub parent: Option<u64>,
    #[serde(default)] pub blend: Blend,
    #[serde(default)] pub matte: Matte,
    pub tf: Transform,
    #[serde(default)] pub masks: Vec<Mask>,
    #[serde(default)] pub fx: Vec<Effect>,
    #[serde(default)] pub label: u8,
    #[serde(default)] pub transition: Option<Transition>,
    #[serde(default)] pub motion_blur: bool,
}
fn yes() -> bool { true }
fn full() -> Prop { Prop::f(100.0) }

/// Address of one animatable property inside a layer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Debug)]
pub enum PropRef { Anchor, Position, Scale, Rotation, Opacity, Content(u8), Anim(u8), Mask(u16, u8), Fx(u16, u8) }

pub const TRANSFORM_PROPS: [PropRef; 5] = [PropRef::Anchor, PropRef::Position, PropRef::Scale, PropRef::Rotation, PropRef::Opacity];

pub struct PMeta { pub name: &'static str, pub kind: PKind }

const fn m(name: &'static str, kind: PKind) -> PMeta { PMeta { name, kind } }
const PX: PKind = PKind::Num { min: 0.0, max: 500.0, unit: "px" };

impl Layer {
    pub fn new(id: u64, name: String, kind: LayerKind, comp: &Comp) -> Self {
        let (cx, cy) = (comp.w as f32 * 0.5, comp.h as f32 * 0.5);
        // sized layers rotate and scale around their centre; shapes, text and nulls around their origin
        let anchor = match &kind {
            LayerKind::Solid { w, h, .. } | LayerKind::Adjustment { w, h } => Prop::xy(*w as f32 * 0.5, *h as f32 * 0.5),
            LayerKind::Precomp { .. } | LayerKind::Footage { .. } => Prop::xy(0.0, 0.0), // set by the caller once the size is known
            _ => Prop::xy(0.0, 0.0),
        };
        Layer {
            id, name, kind, visible: true, solo: false, audio: true, volume: full(), locked: false, start: 0.0, in_pt: 0.0, out_pt: comp.duration,
            parent: None, blend: Blend::Normal, matte: Matte::None,
            tf: Transform { anchor, pos: Prop::xy(cx, cy), scale: Prop::xy(100.0, 100.0), rot: Prop::f(0.0), opacity: Prop::f(100.0) },
            masks: Vec::new(), fx: Vec::new(), label: (id % 8) as u8, transition: None, motion_blur: false,
        }
    }

    pub fn active(&self, t: f64) -> bool { t >= self.in_pt - 1e-9 && t < self.out_pt - 1e-9 }

    /// Transform of this layer alone (layer space → parent space) at composition time `t`.
    pub fn local(&self, t: f64) -> Affine {
        let lt = t - self.start;
        let a = self.tf.anchor.at2(lt);
        let p = self.tf.pos.at2(lt);
        let s = self.tf.scale.at2(lt);
        let r = self.tf.rot.at1(lt);
        Affine::translate(p[0], p[1]).mul(&Affine::rotate_deg(r)).mul(&Affine::scale(s[0] / 100.0, s[1] / 100.0)).mul(&Affine::translate(-a[0], -a[1]))
    }

    pub fn prop(&self, r: PropRef) -> Option<&Prop> {
        Some(match r {
            PropRef::Anchor => &self.tf.anchor,
            PropRef::Position => &self.tf.pos,
            PropRef::Scale => &self.tf.scale,
            PropRef::Rotation => &self.tf.rot,
            PropRef::Opacity => &self.tf.opacity,
            PropRef::Content(i) => match &self.kind {
                LayerKind::Footage { .. } | LayerKind::Precomp { .. } if i == 0 => &self.volume,
                LayerKind::Solid { color, .. } if i == 0 => color,
                LayerKind::Shape(s) => match i { 0 => &s.size, 1 => &s.round, 2 => &s.points, 3 => &s.inner, 4 => &s.fill, 5 => &s.stroke, 6 => &s.stroke_w, 7 => &s.trim_start, 8 => &s.trim_end, _ => return None },
                LayerKind::Text(t) => match i { 0 => &t.size, 1 => &t.color, 2 => &t.tracking, 3 => &t.leading, _ => return None },
                _ => return None,
            },
            PropRef::Anim(i) => {
                let LayerKind::Text(t) = &self.kind else { return None };
                let a = t.animator.as_ref()?;
                match i { 0 => &a.start, 1 => &a.end, 2 => &a.offset, 3 => &a.pos, 4 => &a.scale, 5 => &a.rot, 6 => &a.opacity, _ => return None }
            }
            PropRef::Mask(i, j) => {
                let mk = self.masks.get(i as usize)?;
                match j { 0 => &mk.feather, 1 => &mk.opacity, 2 => &mk.expansion, _ => return None }
            }
            PropRef::Fx(i, j) => self.fx.get(i as usize)?.p.get(j as usize)?,
        })
    }

    pub fn prop_mut(&mut self, r: PropRef) -> Option<&mut Prop> {
        Some(match r {
            PropRef::Anchor => &mut self.tf.anchor,
            PropRef::Position => &mut self.tf.pos,
            PropRef::Scale => &mut self.tf.scale,
            PropRef::Rotation => &mut self.tf.rot,
            PropRef::Opacity => &mut self.tf.opacity,
            PropRef::Content(i) => match &mut self.kind {
                LayerKind::Footage { .. } | LayerKind::Precomp { .. } if i == 0 => &mut self.volume,
                LayerKind::Solid { color, .. } if i == 0 => color,
                LayerKind::Shape(s) => match i { 0 => &mut s.size, 1 => &mut s.round, 2 => &mut s.points, 3 => &mut s.inner, 4 => &mut s.fill, 5 => &mut s.stroke, 6 => &mut s.stroke_w, 7 => &mut s.trim_start, 8 => &mut s.trim_end, _ => return None },
                LayerKind::Text(t) => match i { 0 => &mut t.size, 1 => &mut t.color, 2 => &mut t.tracking, 3 => &mut t.leading, _ => return None },
                _ => return None,
            },
            PropRef::Anim(i) => {
                let LayerKind::Text(t) = &mut self.kind else { return None };
                let a = t.animator.as_mut()?;
                match i { 0 => &mut a.start, 1 => &mut a.end, 2 => &mut a.offset, 3 => &mut a.pos, 4 => &mut a.scale, 5 => &mut a.rot, 6 => &mut a.opacity, _ => return None }
            }
            PropRef::Mask(i, j) => {
                let mk = self.masks.get_mut(i as usize)?;
                match j { 0 => &mut mk.feather, 1 => &mut mk.opacity, 2 => &mut mk.expansion, _ => return None }
            }
            PropRef::Fx(i, j) => self.fx.get_mut(i as usize)?.p.get_mut(j as usize)?,
        })
    }

    pub fn meta(&self, r: PropRef) -> PMeta {
        match r {
            PropRef::Anchor => m("Anchor Point", PKind::Point),
            PropRef::Position => m("Position", PKind::Point),
            PropRef::Scale => m("Scale", PKind::Pair { unit: "%" }),
            PropRef::Rotation => m("Rotation", PKind::Angle),
            PropRef::Opacity => m("Opacity", PKind::Percent),
            PropRef::Content(i) => match (&self.kind, i) {
                (LayerKind::Footage { .. } | LayerKind::Precomp { .. }, _) => m("Volume", PKind::Num { min: 0.0, max: 200.0, unit: "%" }),
                (LayerKind::Solid { .. }, _) => m("Color", PKind::Color),
                (LayerKind::Shape(_), 0) => m("Size", PKind::Pair { unit: "px" }),
                (LayerKind::Shape(_), 1) => m("Roundness", PX),
                (LayerKind::Shape(_), 2) => m("Points", PKind::Num { min: 3.0, max: 40.0, unit: "" }),
                (LayerKind::Shape(_), 3) => m("Inner Radius", PKind::Percent),
                (LayerKind::Shape(_), 4) => m("Fill Color", PKind::Color),
                (LayerKind::Shape(_), 5) => m("Stroke Color", PKind::Color),
                (LayerKind::Shape(_), 6) => m("Stroke Width", PKind::Num { min: 0.0, max: 100.0, unit: "px" }),
                (LayerKind::Shape(_), 7) => m("Trim Start", PKind::Percent),
                (LayerKind::Shape(_), _) => m("Trim End", PKind::Percent),
                (LayerKind::Text(_), 0) => m("Font Size", PKind::Num { min: 4.0, max: 600.0, unit: "px" }),
                (LayerKind::Text(_), 1) => m("Fill Color", PKind::Color),
                (LayerKind::Text(_), 2) => m("Tracking", PKind::Num { min: -200.0, max: 1000.0, unit: "" }),
                (LayerKind::Text(_), _) => m("Line Spacing", PKind::Percent),
                _ => m("?", PKind::Percent),
            },
            PropRef::Anim(i) => match i {
                0 => m("Range Start", PKind::Percent), 1 => m("Range End", PKind::Percent), 2 => m("Range Offset", PKind::Num { min: -100.0, max: 100.0, unit: "%" }),
                3 => m("Char Position", PKind::Point), 4 => m("Char Scale", PKind::Percent), 5 => m("Char Rotation", PKind::Angle), _ => m("Char Opacity", PKind::Percent),
            },
            PropRef::Mask(_, j) => match j { 0 => m("Mask Feather", PX), 1 => m("Mask Opacity", PKind::Percent), _ => m("Mask Expansion", PKind::Num { min: -200.0, max: 200.0, unit: "px" }) },
            PropRef::Fx(i, j) => {
                let Some(e) = self.fx.get(i as usize) else { return m("?", PKind::Percent) };
                let ps = e.kind.params();
                let d = &ps[(j as usize).min(ps.len() - 1)];
                m(d.name, d.kind)
            }
        }
    }

    /// Kind-specific properties ("Contents" / "Text" group).
    pub fn content_props(&self) -> Vec<PropRef> {
        let ids: &[u8] = match &self.kind {
            LayerKind::Solid { .. } | LayerKind::Footage { .. } | LayerKind::Precomp { .. } => &[0],
            LayerKind::Shape(s) => match s.kind {
                ShapeKind::Rect => &[0, 1, 4, 5, 6, 7, 8],
                ShapeKind::Ellipse => &[0, 4, 5, 6, 7, 8],
                ShapeKind::Polygon => &[0, 2, 4, 5, 6, 7, 8],
                ShapeKind::Star => &[0, 2, 3, 4, 5, 6, 7, 8],
            },
            LayerKind::Text(_) => &[0, 1, 2, 3],
            _ => &[],
        };
        ids.iter().map(|i| PropRef::Content(*i)).collect()
    }

    pub fn anim_props(&self) -> Vec<PropRef> {
        match &self.kind { LayerKind::Text(t) if t.animator.is_some() => (0..7).map(PropRef::Anim).collect(), _ => vec![] }
    }

    /// Every property of the layer (for "U", keyframe navigation and box selection).
    pub fn all_props(&self) -> Vec<PropRef> {
        let mut v = self.content_props();
        v.extend(self.anim_props());
        for i in 0..self.masks.len() { for j in 0..3 { v.push(PropRef::Mask(i as u16, j)); } }
        for (i, e) in self.fx.iter().enumerate() { for j in 0..e.p.len() { v.push(PropRef::Fx(i as u16, j as u8)); } }
        v.extend(TRANSFORM_PROPS);
        v
    }

    /// Move the layer in time (bar drag): keys and footage follow.
    pub fn shift_time(&mut self, dt: f64) { self.start += dt; self.in_pt += dt; self.out_pt += dt; }
}

impl Comp {
    pub fn new(id: u64, name: String, w: u32, h: u32, fps: f64, duration: f64) -> Self {
        Comp { id, name, w, h, fps, duration, bg: [0.0, 0.0, 0.0, 1.0], layers: Vec::new(), work: [0.0, duration], motion_blur: false, shutter: half_shutter() }
    }
    pub fn frame(&self) -> f64 { 1.0 / self.fps.max(1.0) }
    pub fn snap(&self, t: f64) -> f64 { (t * self.fps).round() / self.fps.max(1.0) }
    pub fn layer(&self, id: u64) -> Option<&Layer> { self.layers.iter().find(|l| l.id == id) }
    pub fn layer_mut(&mut self, id: u64) -> Option<&mut Layer> { self.layers.iter_mut().find(|l| l.id == id) }
    pub fn index(&self, id: u64) -> Option<usize> { self.layers.iter().position(|l| l.id == id) }

    /// Index of the layer used as track matte by layer `i` (the one directly above it).
    pub fn matte_source(&self, i: usize) -> Option<usize> {
        (i > 0 && self.layers.get(i).is_some_and(|l| l.matte != Matte::None)).then(|| i - 1)
    }

    /// `ids` without the track mattes of layers that are listed too: copying a layer brings its matte.
    pub fn without_mattes(&self, ids: &[u64]) -> Vec<u64> {
        ids.iter().copied().filter(|id| match self.index(*id) {
            Some(i) => !(self.matte_source(i + 1).is_some() && ids.contains(&self.layers[i + 1].id)),
            None => false,
        }).collect()
    }

    /// Copies of the layers `ids` in layer order, each with its track matte.
    pub fn copy_layers(&self, ids: &[u64]) -> Vec<Layer> {
        (0..self.layers.len()).filter(|&i| {
            ids.contains(&self.layers[i].id) || (self.matte_source(i + 1).is_some() && ids.contains(&self.layers[i + 1].id))
        }).map(|i| self.layers[i].clone()).collect()
    }

    /// Insert `copy` (made from layer `i`) above it. A matte belongs to the layer right below it, so
    /// the copy takes over the existing matte and layer `i` gets its own (with id `matte_id`).
    pub fn insert_copy(&mut self, i: usize, copy: Layer, matte_id: u64) {
        if let Some(m) = self.matte_source(i) {
            let mut mt = self.layers[m].clone();
            mt.id = matte_id;
            self.layers.insert(i, mt);
        }
        self.layers.insert(i, copy);
    }

    /// Layer space → composition space at time `t`, including the parent chain.
    pub fn world(&self, id: u64, t: f64) -> Affine {
        let mut m = Affine::ID;
        let mut cur = Some(id);
        for _ in 0..32 {
            let Some(l) = cur.and_then(|i| self.layer(i)) else { break };
            m = l.local(t).mul(&m);
            cur = l.parent;
        }
        m
    }

    /// Times the shutter is open around `t` for layer `l`: first and last. None without motion blur.
    pub fn shutter_span(&self, l: &Layer, t: f64) -> Option<(f64, f64)> {
        let half = self.shutter as f64 / 720.0 * self.frame();
        (self.motion_blur && l.motion_blur && half > 0.0).then_some((t - half, t + half))
    }

    /// Matrices and layer times of the pictures that make up layer `l`'s motion blur at `t`: enough
    /// that `rect` (layer space) moves at most `step` pixels from one to the next, at most `max`.
    /// None when it doesn't move (or has no motion blur): one picture is enough. `s`: render scale.
    pub fn blur_steps(&self, l: &Layer, t: f64, s: f32, rect: [f32; 4], step: f32, max: usize) -> Option<Vec<(Affine, f64)>> {
        let (a, b) = self.shutter_span(l, t)?;
        let at = |t: f64| (Affine::scale(s, s).mul(&self.world(l.id, t)), t - l.start);
        let corners = |m: &Affine| [[rect[0], rect[1]], [rect[2], rect[1]], [rect[0], rect[3]], [rect[2], rect[3]]].map(|p| m.apply(p));
        // length of the way, measured in pieces: a full turn ends where it began
        const PIECES: usize = 8;
        let mut way = [0f32; 4];
        let mut last = corners(&at(a).0);
        for i in 1..=PIECES {
            let c = corners(&at(a + (b - a) * i as f64 / PIECES as f64).0);
            for k in 0..4 { way[k] += (c[k][0] - last[k][0]).hypot(c[k][1] - last[k][1]); }
            last = c;
        }
        let mut way = way.into_iter().fold(0.0, f32::max);
        // a shape or text can also change by itself
        let lt = t - l.start;
        let looks = !matches!(l.kind, LayerKind::Footage { .. } | LayerKind::Precomp { .. }); // the volume of those doesn't show
        let changes = looks && l.content_props().into_iter().chain(l.anim_props()).filter_map(|r| l.prop(r)).any(|p| p.animated() && p.at(lt + a - t) != p.at(lt + b - t));
        if changes { way = way.max(step * max as f32 * 0.5); }
        if way < 0.25 { return None; }
        let n = ((way / step).ceil() as usize).clamp(2, max.max(2));
        Some((0..n).map(|i| at(a + (b - a) * (i as f64 + 0.5) / n as f64)).collect())
    }

    /// World transform of a layer's parent (identity without parent).
    pub fn parent_world(&self, id: u64, t: f64) -> Affine {
        match self.layer(id).and_then(|l| l.parent) { Some(p) => self.world(p, t), None => Affine::ID }
    }

    /// Would parenting `child` to `parent` create a loop?
    pub fn parent_loop(&self, child: u64, parent: u64) -> bool {
        let mut cur = Some(parent);
        for _ in 0..64 {
            match cur {
                Some(c) if c == child => return true,
                Some(c) => cur = self.layer(c).and_then(|l| l.parent),
                None => return false,
            }
        }
        true
    }
}

impl Project {
    pub fn new() -> Self {
        let mut p = Project { name: "Untitled".into(), comps: Vec::new(), footage: Vec::new(), next_id: 1, open_comp: 0 };
        let id = p.alloc_id();
        p.comps.push(Comp::new(id, "Comp 1".into(), 1920, 1080, 30.0, 10.0));
        p.open_comp = id;
        p
    }
    pub fn alloc_id(&mut self) -> u64 { let i = self.next_id; self.next_id += 1; i }
    pub fn comp(&self, id: u64) -> Option<&Comp> { self.comps.iter().find(|c| c.id == id) }
    pub fn comp_mut(&mut self, id: u64) -> Option<&mut Comp> { self.comps.iter_mut().find(|c| c.id == id) }

    /// Can a layer of this kind go into composition `comp`? Not when it would contain itself.
    pub fn can_hold(&self, comp: u64, kind: &LayerKind) -> bool {
        !matches!(kind, LayerKind::Precomp { comp: c } if self.uses_comp(*c, comp))
    }

    /// Does composition `outer` (directly or nested) use composition `inner`?
    pub fn uses_comp(&self, outer: u64, inner: u64) -> bool {
        let mut todo = vec![outer];
        let mut i = 0;
        while let Some(&id) = todo.get(i) {
            if id == inner { return true; }
            for l in self.comp(id).map(|c| c.layers.as_slice()).unwrap_or_default() {
                if let LayerKind::Precomp { comp } = l.kind { if !todo.contains(&comp) { todo.push(comp); } }
            }
            i += 1;
        }
        false
    }

    /// Fix up data from older, damaged or hand-edited files (missing effect params, id counter,
    /// impossible sizes and times, compositions that contain themselves).
    pub fn sanitize(&mut self) {
        let mut max = 0;
        // the app always shows a composition
        if self.comps.is_empty() {
            let id = self.next_id.max(self.footage.iter().map(|f| f.id).max().unwrap_or(0) + 1);
            self.comps.push(Comp::new(id, "Comp 1".into(), 1920, 1080, 30.0, 10.0));
        }
        for c in &mut self.comps {
            max = max.max(c.id);
            c.fps = c.fps.clamp(1.0, 240.0);
            c.w = c.w.clamp(16, 8192);
            c.h = c.h.clamp(16, 8192);
            c.duration = c.duration.clamp(c.frame(), 86_400.0);
            c.work[1] = c.work[1].clamp(c.frame(), c.duration);
            c.work[0] = c.work[0].clamp(0.0, c.work[1] - c.frame());
            c.shutter = c.shutter.clamp(0.0, MAX_SHUTTER);
            for l in &mut c.layers {
                max = max.max(l.id);
                for e in &mut l.fx { e.fix_params(); }
            }
        }
        for i in 0..self.comps.len() {
            let id = self.comps[i].id;
            let bad: Vec<u64> = self.comps[i].layers.iter().filter(|l| !self.can_hold(id, &l.kind)).map(|l| l.id).collect();
            self.comps[i].layers.retain(|l| !bad.contains(&l.id));
        }
        for f in &self.footage { max = max.max(f.id); }
        self.next_id = self.next_id.max(max + 1);
        if self.comp(self.open_comp).is_none() { self.open_comp = self.comps.first().map(|c| c.id).unwrap_or(0); }
    }
}

pub fn default_shape(kind: ShapeKind, w: f32, h: f32) -> ShapeData {
    ShapeData {
        kind, size: Prop::xy(w, h), round: Prop::f(0.0), points: Prop::f(5.0), inner: Prop::f(45.0),
        fill_on: true, fill: Prop::new([0.294, 0.655, 1.0, 1.0]), stroke_on: false, stroke: Prop::new([1.0, 1.0, 1.0, 1.0]),
        stroke_w: Prop::f(6.0), trim_start: Prop::f(0.0), trim_end: Prop::f(100.0),
    }
}

pub fn default_text(text: &str) -> TextData {
    TextData {
        text: text.into(), font: "Segoe UI".into(), bold: true, italic: false, align: Align::Center,
        size: Prop::f(120.0), color: Prop::new([1.0, 1.0, 1.0, 1.0]), tracking: Prop::f(0.0), leading: Prop::f(120.0), animator: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp_with(mattes: &[Matte]) -> Comp {
        let mut c = Comp::new(1, "t".into(), 100, 100, 30.0, 10.0);
        for (i, m) in mattes.iter().enumerate() {
            let mut l = Layer::new(10 + i as u64, format!("L{i}"), LayerKind::Null, &c);
            l.matte = *m;
            c.layers.push(l);
        }
        c
    }
    fn ids(c: &Comp) -> Vec<u64> { c.layers.iter().map(|l| l.id).collect() }

    #[test]
    fn copying_a_matted_layer_keeps_both_mattes() {
        let mut c = comp_with(&[Matte::None, Matte::Alpha]);
        let mut l = c.layers[1].clone();
        l.id = 20;
        c.insert_copy(1, l, 21);
        assert_eq!(ids(&c), [10, 20, 21, 11]); // matte, copy, matte copy, original
        assert_eq!((c.matte_source(1), c.matte_source(3)), (Some(0), Some(2)));
        assert_eq!(c.matte_source(2), None);
    }

    #[test]
    fn copying_a_plain_layer_adds_one() {
        let mut c = comp_with(&[Matte::None, Matte::None]);
        let mut l = c.layers[1].clone();
        l.id = 20;
        c.insert_copy(1, l, 21);
        assert_eq!(ids(&c), [10, 20, 11]);
    }

    #[test]
    fn copied_layers_bring_their_matte() {
        let c = comp_with(&[Matte::None, Matte::Luma, Matte::None]);
        let copy = |ids: &[u64]| c.copy_layers(ids).iter().map(|l| l.id).collect::<Vec<_>>();
        assert_eq!(copy(&[11]), [10, 11]);
        assert_eq!(copy(&[12, 11, 10]), [10, 11, 12]);
        assert_eq!(copy(&[12]), [12]);
    }

    #[test]
    fn a_composition_cant_contain_itself() {
        let mut p = Project::new();
        let (a, b) = (p.comps[0].id, p.alloc_id());
        p.comps.push(Comp::new(b, "B".into(), 100, 100, 30.0, 10.0));
        let l = Layer::new(p.alloc_id(), "B".into(), LayerKind::Precomp { comp: b }, &p.comps[0]);
        p.comps[0].layers.push(l); // A uses B
        assert!(p.can_hold(a, &LayerKind::Precomp { comp: b }));
        assert!(!p.can_hold(a, &LayerKind::Precomp { comp: a }));
        assert!(!p.can_hold(b, &LayerKind::Precomp { comp: a }));
        assert!(p.can_hold(b, &LayerKind::Null));
    }

    #[test]
    fn a_damaged_file_with_a_loop_opens() {
        let mut p = Project::new();
        let (a, b) = (p.comps[0].id, p.alloc_id());
        p.comps.push(Comp::new(b, "B".into(), 0, 100_000, 0.0, -1.0));
        for (at, comp) in [(0, b), (1, a)] {
            let l = Layer::new(p.alloc_id(), String::new(), LayerKind::Precomp { comp }, &p.comps[0]);
            p.comps[at].layers.push(l);
        }
        p.sanitize();
        assert!(!(p.uses_comp(a, b) && p.uses_comp(b, a)));
        assert_eq!((p.comps[1].w, p.comps[1].h), (16, 8192));
        assert!(p.comps[1].duration > 0.0 && p.comps[1].work[0] < p.comps[1].work[1]);
    }

    #[test]
    fn mattes_travel_with_their_layer() {
        let c = comp_with(&[Matte::None, Matte::Luma, Matte::None]);
        assert_eq!(c.without_mattes(&[10, 11, 12]), [11, 12]);
        assert_eq!(c.without_mattes(&[10]), [10]);
    }

    #[test]
    fn motion_blur_takes_as_many_steps_as_the_way_needs() {
        let mut c = comp_with(&[Matte::None]);
        let r = [0.0, 0.0, 10.0, 10.0];
        let key = |t: f64, x: f32| Key::new(t, [x, 0.0, 0.0, 0.0]);
        c.layers[0].motion_blur = true;
        c.layers[0].tf.pos.keys = vec![key(0.0, 0.0), key(1.0, 1200.0)]; // 40 px a frame
        assert!(c.blur_steps(&c.layers[0], 0.5, 1.0, r, 1.0, 64).is_none(), "off in the composition");
        c.motion_blur = true;
        let s = c.blur_steps(&c.layers[0], 0.5, 1.0, r, 1.0, 64).unwrap(); // half a frame: 20 px
        assert!((20..=21).contains(&s.len()), "{}", s.len());
        let mean = s.iter().map(|x| x.0.tx).sum::<f32>() / s.len() as f32;
        assert!((mean - c.world(10, 0.5).tx).abs() < 0.1, "centred on the frame");
        assert!((10..=11).contains(&c.blur_steps(&c.layers[0], 0.5, 0.5, r, 1.0, 64).unwrap().len()), "half size, half the way");
        assert_eq!(c.blur_steps(&c.layers[0], 0.5, 1.0, r, 1.0, 16).unwrap().len(), 16);
        assert!(c.blur_steps(&c.layers[0], 5.0, 1.0, r, 1.0, 64).is_none(), "standing still");
        // a layer that hangs on a moving one moves too; a full turn isn't "still"
        let mut child = Layer::new(30, "c".into(), LayerKind::Null, &c);
        child.parent = Some(10);
        child.motion_blur = true;
        c.layers.push(child);
        assert!(c.blur_steps(&c.layers[1], 0.5, 1.0, r, 1.0, 64).is_some());
        c.layers[0].tf.pos.keys.clear();
        c.shutter = 360.0;
        c.layers[0].tf.rot.keys = vec![key(0.0, 0.0), key(1.0, 360.0 * 30.0)];
        assert!(c.blur_steps(&c.layers[0], 0.5, 1.0, r, 1.0, 64).is_some());
    }

    #[test]
    fn a_project_without_compositions_opens() {
        let mut p: Project = serde_json::from_str(r#"{"name":"x","comps":[],"footage":[{"id":7,"path":"a.png"}],"next_id":1}"#).unwrap();
        p.sanitize();
        assert_eq!(p.comps.len(), 1);
        assert_eq!(p.open_comp, p.comps[0].id);
        assert!(p.next_id > p.comps[0].id && p.comps[0].id > 7);
    }
}
