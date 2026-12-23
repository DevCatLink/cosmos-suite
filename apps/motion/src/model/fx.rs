//! Effect catalogue: kinds, categories and parameter definitions.
//! Parameter values live in `Effect::p` (one animatable `Prop` per definition, same order);
//! the compositor packs them into the shader constant buffer one float4 per parameter.

use serde::{Deserialize, Serialize};

use super::anim::{Prop, V4};

/// How a property is shown and edited.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PKind {
    /// Scalar with soft range (dragging may go beyond for unbounded values).
    Num { min: f32, max: f32, unit: &'static str },
    Percent,
    Angle,
    /// 2-D point in composition/layer pixels.
    Point,
    /// 2-D value with a link toggle (scale, size).
    Pair { unit: &'static str },
    Color,
    Check,
    Choice(&'static [&'static str]),
}

impl PKind {
    pub fn dims(self) -> usize { match self { PKind::Point | PKind::Pair { .. } => 2, PKind::Color => 4, _ => 1 } }
}

pub struct ParamDef { pub name: &'static str, pub kind: PKind, pub default: V4 }

const fn num(name: &'static str, min: f32, max: f32, d: f32, unit: &'static str) -> ParamDef { ParamDef { name, kind: PKind::Num { min, max, unit }, default: [d, 0.0, 0.0, 0.0] } }
const fn pct(name: &'static str, d: f32) -> ParamDef { ParamDef { name, kind: PKind::Percent, default: [d, 0.0, 0.0, 0.0] } }
const fn ang(name: &'static str, d: f32) -> ParamDef { ParamDef { name, kind: PKind::Angle, default: [d, 0.0, 0.0, 0.0] } }
const fn col(name: &'static str, r: f32, g: f32, b: f32) -> ParamDef { ParamDef { name, kind: PKind::Color, default: [r, g, b, 1.0] } }
const fn pt(name: &'static str, x: f32, y: f32) -> ParamDef { ParamDef { name, kind: PKind::Point, default: [x, y, 0.0, 0.0] } }
const fn chk(name: &'static str, on: bool) -> ParamDef { ParamDef { name, kind: PKind::Check, default: [on as i32 as f32, 0.0, 0.0, 0.0] } }
const fn choice(name: &'static str, opts: &'static [&'static str], d: f32) -> ParamDef { ParamDef { name, kind: PKind::Choice(opts), default: [d, 0.0, 0.0, 0.0] } }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Debug)]
pub enum FxKind {
    GaussianBlur, DirectionalBlur, Glow, DropShadow,
    Levels, Curves, HueSat, ColorCorrect, BlackWhite, Sepia, Tint, Invert,
    Fill, GradientRamp, Noise, ChromaticAberration, Glitch, WaveWarp, TurbulentDisplace,
    Sharpen, Vignette, Pixelate, Mirror, ChromaKey,
}

impl FxKind {
    pub const ALL: [FxKind; 24] = [
        FxKind::GaussianBlur, FxKind::DirectionalBlur, FxKind::Glow, FxKind::DropShadow,
        FxKind::Levels, FxKind::Curves, FxKind::HueSat, FxKind::ColorCorrect, FxKind::BlackWhite, FxKind::Sepia, FxKind::Tint, FxKind::Invert,
        FxKind::Fill, FxKind::GradientRamp, FxKind::Noise, FxKind::ChromaticAberration, FxKind::Glitch, FxKind::WaveWarp, FxKind::TurbulentDisplace,
        FxKind::Sharpen, FxKind::Vignette, FxKind::Pixelate, FxKind::Mirror, FxKind::ChromaKey,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FxKind::GaussianBlur => "Gaussian Blur", FxKind::DirectionalBlur => "Directional Blur", FxKind::Glow => "Glow",
            FxKind::DropShadow => "Drop Shadow", FxKind::Levels => "Levels", FxKind::Curves => "Curves (lite)",
            FxKind::HueSat => "Hue/Saturation", FxKind::ColorCorrect => "Color Correct", FxKind::BlackWhite => "Black & White",
            FxKind::Sepia => "Sepia", FxKind::Tint => "Tint", FxKind::Invert => "Invert", FxKind::Fill => "Fill",
            FxKind::GradientRamp => "Gradient Ramp", FxKind::Noise => "Noise / Grain", FxKind::ChromaticAberration => "Chromatic Aberration",
            FxKind::Glitch => "Glitch", FxKind::WaveWarp => "Wave Warp", FxKind::TurbulentDisplace => "Turbulent Displace",
            FxKind::Sharpen => "Sharpen", FxKind::Vignette => "Vignette", FxKind::Pixelate => "Mosaic", FxKind::Mirror => "Mirror",
            FxKind::ChromaKey => "Keylight (Chroma Key)",
        }
    }

    pub fn category(self) -> &'static str {
        match self {
            FxKind::GaussianBlur | FxKind::DirectionalBlur | FxKind::Sharpen => "Blur & Sharpen",
            FxKind::Levels | FxKind::Curves | FxKind::HueSat | FxKind::ColorCorrect | FxKind::BlackWhite | FxKind::Sepia | FxKind::Tint | FxKind::Invert => "Color Correction",
            FxKind::Glow | FxKind::DropShadow | FxKind::Vignette => "Light & Shadow",
            FxKind::Fill | FxKind::GradientRamp | FxKind::Noise => "Generate",
            FxKind::ChromaticAberration | FxKind::Glitch | FxKind::Pixelate | FxKind::Mirror => "Stylize",
            FxKind::WaveWarp | FxKind::TurbulentDisplace => "Distort",
            FxKind::ChromaKey => "Keying",
        }
    }

    pub fn params(self) -> &'static [ParamDef] {
        match self {
            FxKind::GaussianBlur => { const P: &[ParamDef] = &[num("Blurriness", 0.0, 200.0, 20.0, "px"), choice("Dimensions", &["Horizontal & vertical", "Horizontal", "Vertical"], 0.0), chk("Repeat edge pixels", false)]; P },
            FxKind::DirectionalBlur => { const P: &[ParamDef] = &[ang("Direction", 0.0), num("Blur length", 0.0, 300.0, 30.0, "px")]; P },
            FxKind::Glow => { const P: &[ParamDef] = &[pct("Threshold", 60.0), num("Radius", 0.0, 200.0, 30.0, "px"), num("Intensity", 0.0, 4.0, 1.0, ""), col("Color", 1.0, 1.0, 1.0), chk("Use glow color", false)]; P },
            FxKind::DropShadow => { const P: &[ParamDef] = &[col("Shadow color", 0.0, 0.0, 0.0), pct("Opacity", 60.0), ang("Direction", 135.0), num("Distance", 0.0, 200.0, 12.0, "px"), num("Softness", 0.0, 200.0, 16.0, "px"), chk("Shadow only", false)]; P },
            FxKind::Levels => { const P: &[ParamDef] = &[pct("Input black", 0.0), pct("Input white", 100.0), num("Gamma", 0.1, 4.0, 1.0, ""), pct("Output black", 0.0), pct("Output white", 100.0)]; P },
            FxKind::Curves => { const P: &[ParamDef] = &[num("Shadows", -50.0, 50.0, 0.0, ""), num("Midtones", -50.0, 50.0, 0.0, ""), num("Highlights", -50.0, 50.0, 0.0, "")]; P },
            FxKind::HueSat => { const P: &[ParamDef] = &[ang("Hue", 0.0), num("Saturation", -100.0, 100.0, 0.0, ""), num("Lightness", -100.0, 100.0, 0.0, "")]; P },
            FxKind::ColorCorrect => { const P: &[ParamDef] = &[num("Exposure", -4.0, 4.0, 0.0, "EV"), num("Contrast", 0.0, 3.0, 1.0, ""), num("Saturation", 0.0, 3.0, 1.0, ""), num("Temperature", -1.0, 1.0, 0.0, "")]; P },
            FxKind::BlackWhite => { const P: &[ParamDef] = &[pct("Amount", 100.0)]; P },
            FxKind::Sepia => { const P: &[ParamDef] = &[pct("Amount", 100.0)]; P },
            FxKind::Tint => { const P: &[ParamDef] = &[col("Map black to", 0.05, 0.05, 0.2), col("Map white to", 1.0, 0.85, 0.6), pct("Amount", 100.0)]; P },
            FxKind::Invert => { const P: &[ParamDef] = &[pct("Blend with original", 0.0)]; P },
            FxKind::Fill => { const P: &[ParamDef] = &[col("Color", 1.0, 0.25, 0.2), pct("Opacity", 100.0), chk("Invert", false)]; P },
            FxKind::GradientRamp => { const P: &[ParamDef] = &[pt("Start of ramp", 960.0, 0.0), col("Start color", 0.0, 0.0, 0.0), pt("End of ramp", 960.0, 1080.0), col("End color", 1.0, 1.0, 1.0), choice("Shape", &["Linear", "Radial"], 0.0), pct("Blend with original", 0.0)]; P },
            FxKind::Noise => { const P: &[ParamDef] = &[pct("Amount", 15.0), chk("Color noise", false), chk("Animated", true), num("Grain size", 1.0, 8.0, 1.0, "px")]; P },
            FxKind::ChromaticAberration => { const P: &[ParamDef] = &[num("Amount", 0.0, 60.0, 6.0, "px"), ang("Angle", 0.0), chk("Radial", true)]; P },
            FxKind::Glitch => { const P: &[ParamDef] = &[pct("Amount", 50.0), num("Block size", 4.0, 200.0, 40.0, "px"), num("Speed", 0.0, 30.0, 8.0, "/s"), num("RGB split", 0.0, 60.0, 10.0, "px")]; P },
            FxKind::WaveWarp => { const P: &[ParamDef] = &[num("Wave height", 0.0, 200.0, 10.0, "px"), num("Wave width", 4.0, 1000.0, 120.0, "px"), ang("Direction", 90.0), num("Wave speed", -10.0, 10.0, 1.0, "/s"), ang("Phase", 0.0)]; P },
            FxKind::TurbulentDisplace => { const P: &[ParamDef] = &[num("Amount", 0.0, 400.0, 50.0, ""), num("Size", 2.0, 600.0, 100.0, "px"), num("Evolution", -1000.0, 1000.0, 0.0, "°"), num("Complexity", 1.0, 6.0, 2.0, ""), chk("Animate evolution", false)]; P },
            FxKind::Sharpen => { const P: &[ParamDef] = &[num("Amount", 0.0, 5.0, 1.0, "")]; P },
            FxKind::Vignette => { const P: &[ParamDef] = &[pct("Amount", 50.0), pct("Softness", 40.0)]; P },
            FxKind::Pixelate => { const P: &[ParamDef] = &[num("Cell size", 1.0, 200.0, 20.0, "px")]; P },
            FxKind::Mirror => { const P: &[ParamDef] = &[chk("Horizontal", true), chk("Vertical", false)]; P },
            FxKind::ChromaKey => { const P: &[ParamDef] = &[col("Key color", 0.1, 0.8, 0.2), num("Tolerance", 0.0, 0.5, 0.12, ""), num("Softness", 0.0, 0.5, 0.08, ""), pct("Spill suppression", 50.0)]; P },
        }
    }

    /// Shader selector (must match the `switch` in shaders.hlsl).
    pub fn shader_id(self) -> i32 {
        match self {
            FxKind::GaussianBlur => 1, FxKind::DirectionalBlur => 2, FxKind::Glow => 3, FxKind::DropShadow => 4,
            FxKind::Levels => 5, FxKind::Curves => 6, FxKind::HueSat => 7, FxKind::ColorCorrect => 8, FxKind::BlackWhite => 9,
            FxKind::Sepia => 10, FxKind::Tint => 11, FxKind::Invert => 12, FxKind::Fill => 13, FxKind::GradientRamp => 14,
            FxKind::Noise => 15, FxKind::ChromaticAberration => 16, FxKind::Glitch => 17, FxKind::WaveWarp => 18,
            FxKind::TurbulentDisplace => 19, FxKind::Sharpen => 20, FxKind::Vignette => 21, FxKind::Pixelate => 22,
            FxKind::Mirror => 23, FxKind::ChromaKey => 24,
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Effect {
    pub kind: FxKind,
    #[serde(default = "yes")] pub on: bool,
    pub p: Vec<Prop>,
}
fn yes() -> bool { true }

impl Effect {
    pub fn new(kind: FxKind, comp_size: (u32, u32)) -> Self {
        let mut p: Vec<Prop> = kind.params().iter().map(|d| Prop::new(d.default)).collect();
        // ramp end points follow the composition size
        if kind == FxKind::GradientRamp {
            let (w, h) = (comp_size.0 as f32, comp_size.1 as f32);
            p[0].v = [w * 0.5, 0.0, 0.0, 0.0];
            p[2].v = [w * 0.5, h, 0.0, 0.0];
        }
        Effect { kind, on: true, p }
    }

    /// Make old project files with fewer parameters safe to evaluate.
    pub fn fix_params(&mut self) {
        let defs = self.kind.params();
        while self.p.len() < defs.len() { self.p.push(Prop::new(defs[self.p.len()].default)); }
        self.p.truncate(defs.len());
    }
}
