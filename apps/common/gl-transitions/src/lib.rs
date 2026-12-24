//! GL Transitions (gl-transitions.com, MIT): a registry of transition shaders.
//!
//! Each transition is a WGSL module. We convert it to HLSL with naga (in-process), patch the
//! sampler declaration for Direct3D 11, and compile it with the OS shader compiler. Bytecode is
//! cached on disk, so each shader is converted and compiled once per machine.
//! Sources: a built-in set embedded in the exe, plus the pack that Cosmos Studio can download
//! (`pack_dir`, packs.rs there); Cosmos Motion offers it too.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

mod builtin { include!("../assets/builtin.rs"); }

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Param { #[serde(rename = "type")] pub ty: Option<String>, pub default: Option<serde_json::Value> }

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Uniform { pub name: String, #[serde(rename = "type")] pub ty: String, pub offset: u32 }

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Meta {
    pub name: String,
    #[serde(default)] pub author: String,
    #[serde(default)] pub license: String,
    #[serde(default)] pub description: String,
    #[serde(default)] pub tags: Vec<String>,
    #[serde(default)] pub params: BTreeMap<String, Param>,
    #[serde(default)] pub uniforms: Vec<Uniform>,
}

#[derive(Clone)]
pub enum Source { Builtin(&'static str), File(PathBuf) }

#[derive(Clone)]
pub struct Entry { pub meta: Meta, pub source: Source, pub builtin: bool }

pub fn pack_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("Video").join("packs").join("gl-transitions")
}
fn cache_dir() -> PathBuf { pack_dir().with_file_name("shader-cache") }

static REG: OnceLock<RwLock<Arc<Vec<Entry>>>> = OnceLock::new();

fn load() -> Vec<Entry> {
    let mut v: Vec<Entry> = Vec::new();
    if let Ok(metas) = serde_json::from_str::<Vec<Meta>>(builtin::BUILTIN_META) {
        for m in metas {
            if let Some((_, src)) = builtin::BUILTIN.iter().find(|(n, _)| *n == m.name) {
                v.push(Entry { meta: m, source: Source::Builtin(src), builtin: true });
            }
        }
    }
    // downloaded pack: meta.json + wgsl/<name>.wgsl
    let dir = pack_dir();
    if let Ok(b) = std::fs::read(dir.join("meta.json"))
        && let Ok(metas) = serde_json::from_slice::<Vec<Meta>>(&b) {
            for m in metas {
                if !safe_name(&m.name) || v.iter().any(|e| e.meta.name == m.name) { continue; }
                let f = dir.join("wgsl").join(format!("{}.wgsl", m.name));
                if f.exists() { v.push(Entry { meta: m, source: Source::File(f), builtin: false }); }
            }
        }
    v
}

fn reg() -> &'static RwLock<Arc<Vec<Entry>>> { REG.get_or_init(|| RwLock::new(Arc::new(load()))) }

/// All transitions (built-in first, then the pack). Shared, not copied: the Inspector and the
/// Library call this every frame (it used to deep-copy ~480 entries each time).
pub fn all() -> Arc<Vec<Entry>> { reg().read().map(|r| r.clone()).unwrap_or_default() }
pub fn get(name: &str) -> Option<Entry> { reg().read().ok()?.iter().find(|e| e.meta.name == name).cloned() }
pub fn count() -> (usize, usize) {
    let r = reg().read();
    r.map(|r| (r.iter().filter(|e| e.builtin).count(), r.iter().filter(|e| !e.builtin).count())).unwrap_or((0, 0))
}
/// Re-read the pack folder (after install / removal).
pub fn reload() {
    if let Ok(mut w) = reg().write() { *w = Arc::new(load()); }
    GENERATION.fetch_add(1, Ordering::Relaxed);
}
static GENERATION: AtomicU32 = AtomicU32::new(0);
/// Goes up when the pack was installed or removed, so nobody keeps an outdated transition.
pub fn generation() -> u32 { GENERATION.load(Ordering::Relaxed) }
/// Names become file names: letters, digits, "_", "-" and "." only.
pub fn safe_name(name: &str) -> bool { !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) }

/// Readable name: "CrossZoom" → "Cross Zoom".
pub fn pretty(name: &str) -> String {
    let mut s = String::new();
    let cs: Vec<char> = name.chars().collect();
    for (i, c) in cs.iter().enumerate() {
        if i > 0 && c.is_uppercase() && (cs[i - 1].is_lowercase() || cs.get(i + 1).is_some_and(|n| n.is_lowercase())) { s.push(' '); }
        s.push(*c);
    }
    s
}

/// WGSL → HLSL (Shader Model 5) for Direct3D 11.
pub fn to_hlsl(wgsl: &str) -> Result<String, String> {
    use naga::back::hlsl;
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.message().to_string())?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module).map_err(|e| format!("{e}"))?;
    let options = hlsl::Options { shader_model: hlsl::ShaderModel::V5_0, fake_missing_bindings: true, ..Default::default() };
    let pipeline = hlsl::PipelineOptions { entry_point: None, multisampled: false };
    let mut out = String::new();
    let mut w = hlsl::Writer::new(&mut out, &options, &pipeline);
    w.write(&module, &info, None).map_err(|e| format!("{e}"))?;
    Ok(fix_samplers(&out))
}

/// naga declares samplers through a DX12-style sampler heap; D3D11 needs a plain register.
fn fix_samplers(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let t = line.trim_start();
        if t.starts_with("SamplerState nagaSamplerHeap") || t.starts_with("SamplerComparisonState nagaComparisonSamplerHeap")
            || t.starts_with("StructuredBuffer<uint> nagaGroup") { continue; }
        if let Some(rest) = t.strip_prefix("static const SamplerState ") {
            // static const SamplerState NAME = nagaSamplerHeap[nagaGroup0SamplerIndexArray[N]];
            if let Some((name, _)) = rest.split_once(" = ") {
                out.push_str(&format!("SamplerState {name} : register(s0);\n"));
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    "v1".hash(&mut h); // bump when the conversion changes
    h.finish()
}

/// Is this a complete shader file (a crash or a full disk may have cut it short)? The header has its size.
fn whole(b: &[u8]) -> bool { b.starts_with(b"DXBC") && b.get(24..28).is_some_and(|s| s == (b.len() as u32).to_le_bytes()) }

/// Pixel-shader bytecode for a transition (converted + compiled once, then cached on disk).
pub fn bytecode(e: &Entry) -> Result<Vec<u8>, String> {
    let src = match &e.source { Source::Builtin(s) => s.to_string(), Source::File(p) => std::fs::read_to_string(p).map_err(|x| x.to_string())? };
    let cache = cache_dir().join(format!("{}-{:016x}.cso", e.meta.name, hash(&src)));
    if let Ok(b) = std::fs::read(&cache) && whole(&b) { return Ok(b); }
    let hlsl = to_hlsl(&src)?;
    let bc = galaxy_gfx::compile_now(&hlsl, "main", "ps_5_0")?;
    let _ = std::fs::create_dir_all(cache_dir());
    let tmp = cache.with_extension(format!("{}.tmp", std::process::id())); // Studio and Motion may both be at it
    if std::fs::write(&tmp, &bc).and_then(|_| std::fs::rename(&tmp, &cache)).is_err() { let _ = std::fs::remove_file(&tmp); }
    Ok(bc)
}

/// Constant buffer bytes: progress, aspect ratio and every parameter at its default.
pub fn uniforms(m: &Meta, progress: f32, ratio: f32) -> Vec<u8> {
    let size = m.uniforms.iter().map(|u| u.offset + match u.ty.as_str() { "vec2" | "ivec2" => 8, "vec3" => 12, "vec4" => 16, _ => 4 }).max().unwrap_or(8);
    let mut b = vec![0u8; (size.div_ceil(16) * 16).max(16) as usize];
    let put_f = |b: &mut Vec<u8>, off: usize, v: f32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    let put_i = |b: &mut Vec<u8>, off: usize, v: i32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    for u in &m.uniforms {
        let off = u.offset as usize;
        match u.name.as_str() {
            "progress" => { put_f(&mut b, off, progress); continue; }
            "ratio" => { put_f(&mut b, off, ratio); continue; }
            _ => {}
        }
        let def = m.params.get(&u.name).and_then(|p| p.default.clone());
        let nums: Vec<f64> = match &def {
            Some(serde_json::Value::Number(n)) => vec![n.as_f64().unwrap_or(0.0)],
            Some(serde_json::Value::Bool(x)) => vec![*x as i32 as f64],
            Some(serde_json::Value::Array(a)) => a.iter().map(|x| x.as_f64().or_else(|| x.as_bool().map(|b| b as i32 as f64)).unwrap_or(0.0)).collect(),
            _ => vec![],
        };
        let n = match u.ty.as_str() { "vec2" | "ivec2" => 2, "vec3" => 3, "vec4" => 4, _ => 1 };
        for i in 0..n {
            let v = nums.get(i).copied().unwrap_or(0.0);
            let o = off + i * 4;
            if o + 4 > b.len() { break; }
            match u.ty.as_str() { "int" | "ivec2" | "bool" => put_i(&mut b, o, v as i32), _ => put_f(&mut b, o, v as f32) }
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_transition_compiles() {
        for (name, src) in builtin::BUILTIN {
            let hlsl = to_hlsl(src).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!hlsl.contains("nagaSamplerHeap"), "{name}");
            let code = match galaxy_gfx::compile_now(&hlsl, "main", "ps_5_0") {
                Ok(c) => c,
                // Wine's own compiler doesn't know every function yet
                Err(e) if e.contains("E5005: Function") => { eprintln!("not checked here: {name}: {e}"); continue; }
                Err(e) => panic!("{name}: {e}"),
            };
            assert!(whole(&code) && !whole(&code[..code.len() - 1]), "{name}");
        }
    }

    #[test]
    fn names_and_numbers() {
        assert_eq!(pretty("CrossZoom"), "Cross Zoom");
        assert_eq!(pretty("TVStatic"), "TV Static");
        assert!(safe_name("Cross-Zoom_2.b") && !safe_name("../x") && !safe_name("") && !safe_name("a/b") && !safe_name(".x"));
        let m = all().iter().find(|e| e.meta.name == "Fade").unwrap().meta.clone();
        let b = uniforms(&m, 0.25, 1.5);
        let at = |n: &str| m.uniforms.iter().find(|u| u.name == n).map(|u| f32::from_le_bytes(b[u.offset as usize..][..4].try_into().unwrap()));
        assert_eq!((b.len() % 16, at("progress")), (0, Some(0.25)));
    }
}
