//! CLIP image encoder through ONNX Runtime (loaded at run time from `Index\runtime\onnxruntime.dll`,
//! installed by `--install-models runtime`; nothing ORT-related ships in the exe folder).
//!
//! Execution providers:
//! - CPU (MLAS, NEON) on the fp32 or the int8-quantized model,
//! - DirectML on the graphics chip (D3D12),
//! - QNN on the AI chip of a Snapdragon X (Hexagon HTP v73). It needs another build of ONNX Runtime, which
//!   `--install-models npu` puts in `Index\npu\`. A process can load only one, so when it is there, it is
//!   used for the CPU too, and DirectML isn't available.
//!
//! The AI chip takes no variable sizes, so its model is fixed to one photo at a time. It is the exact fp32
//! model, computed in fp16. Preparing it takes a while; the result is kept in `Index\npu\prepared\`.

use std::sync::OnceLock;

use ort::ep;
use ort::session::Session;
use ort::value::Tensor;

use super::{CLIP_DIM, ImageEncoder};

static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

pub fn dll() -> std::path::PathBuf {
    let npu = crate::paths::npu_dir().join("onnxruntime.dll");
    if crate::sys::new_npu() && npu.exists() { npu } else { crate::paths::runtime_dir().join("onnxruntime.dll") }
}

pub fn available() -> bool { dll().exists() }

fn env() -> Result<ort::environment::Environment, String> {
    ENV.get_or_init(|| {
        if !available() { return Err("ONNX Runtime isn't installed (GalaxyIndex.exe --install-models runtime)".into()); }
        // DirectML.dll must be found next to onnxruntime.dll, not the older copy in System32.
        let _ = crate::sys::load_library(&crate::paths::runtime_dir().join("DirectML.dll"));
        ort::init_from(dll()).map_err(|e| {
            let sys = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_default().join("System32");
            if sys.join("msvcp140.dll").exists() { e.to_string() }
            else { format!("Microsoft's Visual C++ Redistributable is missing on this PC. Install it, then try again. ({e})") }
        })?.with_name("GalaxyIndex").build().map_err(|e| e.to_string())
    }).clone()
}

pub struct OrtClip {
    session: Session,
    input: String,
    output: String,
    backend: String,
    batch: usize,
    /// AI chip only: open until the first photo went through.
    trial: Option<Trial>,
}

/// Remembers that the AI chip is being started. A driver that ends the whole program there would do so in every
/// pass; after the second time it is left alone until `--install-models npu` runs again.
struct Trial(std::path::PathBuf);

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
impl Trial {
    #[cfg(target_arch = "aarch64")]
    fn file() -> std::path::PathBuf { crate::paths::npu_dir().join("starting.txt") }
    fn begin(p: std::path::PathBuf) -> Result<Trial, String> {
        let n = std::fs::read(&p).map(|b| b.len()).unwrap_or(0);
        if n >= 2 { return Err("starting the AI chip ended the program twice, so it isn't used (--install-models npu tries again)".into()); }
        std::fs::write(&p, vec![b'x'; n + 1]).map_err(|e| e.to_string())?;
        Ok(Trial(p))
    }
}
impl Drop for Trial { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

#[cfg(target_arch = "aarch64")]
type Res<T> = Result<T, String>;
fn s<E: std::fmt::Display>(e: E) -> String { e.to_string() }

/// Session on the AI chip. The prepared model belongs to this model file, runtime and processor.
#[cfg(target_arch = "aarch64")]
fn npu_session(env: &ort::environment::Environment, model: &std::path::Path, threads: usize) -> Res<Session> {
    use sha2::Digest;
    let dir = crate::paths::npu_dir();
    // QnnHtp.dll loads its other files by name
    unsafe { let _ = windows::Win32::System::LibraryLoader::SetDllDirectoryW(&windows::core::HSTRING::from(dir.as_os_str())); }
    let open = |b: ort::session::builder::SessionBuilder, file: &std::path::Path| -> Res<Session> {
        b.with_intra_threads(threads).map_err(s)?.with_execution_providers([ep::QNN::default()
            .with_backend_path(dir.join("QnnHtp.dll").display())
            .with_htp_fp16_precision(true)
            .with_performance_mode(ep::qnn::PerformanceMode::Balanced) // runs for hours in the background
            .with_htp_graph_finalization_optimization_mode(3) // slow to prepare, fast to run; prepared once
            .build().error_on_failure()]).map_err(s)?.commit_from_file(file).map_err(s)
    };
    let id = format!("{}|{}|{}", std::fs::metadata(model).map_err(s)?.len(), crate::install::QNN_VERSION, crate::sys::cpu_name());
    let key: String = sha2::Sha256::digest(id.as_bytes())[..6].iter().map(|b| format!("{b:02x}")).collect();
    let cache = dir.join("prepared");
    let ready = cache.join(format!("clip_vision-{key}.onnx"));
    if ready.exists() {
        match open(Session::builder(env).map_err(s)?, &ready) {
            Ok(x) => return Ok(x),
            Err(e) => crate::sys::log(&format!("prepared AI chip model not usable ({e}); preparing it again")),
        }
    }
    let _ = std::fs::remove_dir_all(&cache); // damaged, or for another processor or runtime
    std::fs::create_dir_all(&cache).map_err(s)?;
    let tmp = cache.join("new.onnx");
    let mut b = Session::builder(env).map_err(s)?
        .with_config_entry("ep.context_enable", "1").map_err(s)?
        .with_config_entry("ep.context_embed_mode", "1").map_err(s)? // one file, so it can be renamed
        .with_config_entry("ep.context_file_path", tmp.display().to_string()).map_err(s)?;
    for (name, size) in open_dims(env, model)? { b = b.with_dimension_override(name, size).map_err(s)?; }
    let x = open(b, model)?;
    // nothing written = the AI chip took no part of the model and all of it would run on the CPU
    if !tmp.exists() { return Err("the AI chip can't run this model".into()); }
    std::fs::rename(&tmp, &ready).map_err(s)?;
    Ok(x)
}

/// The model's variable input sizes by name, with the size to fix them to: one photo of 3 × 224 × 224.
#[cfg(target_arch = "aarch64")]
fn open_dims(env: &ort::environment::Environment, model: &std::path::Path) -> Res<Vec<(String, i64)>> {
    use ort::session::builder::GraphOptimizationLevel;
    let x = Session::builder(env).map_err(s)?.with_optimization_level(GraphOptimizationLevel::Disable).map_err(s)?.commit_from_file(model).map_err(s)?;
    let ort::value::ValueType::Tensor { shape, dimension_symbols, .. } = x.inputs().first().ok_or("model has no input")?.dtype() else { return Err("unexpected model input".into()) };
    if shape.len() != 4 { return Err(format!("unexpected model input {shape:?}")); }
    let mut out = Vec::new();
    for ((have, name), want) in shape.iter().zip(dimension_symbols.iter()).zip([1, 3, 224, 224]) {
        if *have == want { continue; }
        if *have >= 0 || name.is_empty() { return Err(format!("unexpected model input {shape:?}")); }
        out.push((name.to_string(), want));
    }
    Ok(out)
}

impl OrtClip {
    pub fn load(backend: &str, threads: usize) -> Result<OrtClip, String> {
        let dir = crate::paths::pack_dir("onnx");
        let model = match backend {
            "ort-cpu-int8" => dir.join("vision_model_quantized.onnx"),
            "ort-cpu-int8cal" => crate::paths::pack_dir("onnx-int8-cal").join("vision_model_int8cal.onnx"),
            _ => dir.join("vision_model.onnx"),
        };
        if !model.exists() {
            return Err(if backend == "ort-cpu-int8cal" { "onnx-int8-cal pack not installed (made on the build machine from --export-quant-kit)".into() }
                else { "onnx pack not installed (GalaxyIndex.exe --install-models onnx)".into() });
        }
        if backend == "ort-qnn" && !crate::install::npu_files_there() { return Err("the AI chip's files aren't installed (GalaxyIndex.exe --install-models npu)".into()); }
        let env = env()?;
        let mut b = Session::builder(&env).map_err(s)?.with_intra_threads(threads).map_err(|e| e.to_string())?;
        b = match backend {
            "ort-dml" => b.with_memory_pattern(false).map_err(|e| e.to_string())?
                .with_parallel_execution(false).map_err(|e| e.to_string())?
                .with_execution_providers([ep::DirectML::default().with_device_id(0).build().error_on_failure()]).map_err(|e| e.to_string())?,
            _ => b,
        };
        #[allow(unused_mut)]
        let mut trial = None;
        let session = match backend {
            #[cfg(target_arch = "aarch64")]
            "ort-qnn" => {
                trial = Some(Trial::begin(Trial::file())?);
                npu_session(&env, &model, threads)?
            }
            _ => b.commit_from_file(&model).map_err(|e| e.to_string())?,
        };
        let input = session.inputs().first().map(|i| i.name().to_string()).ok_or("model has no input")?;
        let output = session.outputs().iter().map(|o| o.name().to_string()).find(|n| n == "image_embeds")
            .or_else(|| session.outputs().first().map(|o| o.name().to_string())).ok_or("model has no output")?;
        Ok(OrtClip { session, input, output, trial, backend: backend.into(), batch: match backend {
            // a discrete GPU (desktop RX 7900 GRE) is starved by small batches
            "ort-dml" if crate::sys::discrete_gpu() => 32,
            "ort-dml" => 16,
            _ => 8,
        } })
    }
}

impl ImageEncoder for OrtClip {
    fn name(&self) -> String { self.backend.clone() }
    fn batch(&self) -> usize { self.batch }

    fn embed(&mut self, chw: &[f32], n: usize) -> Result<Vec<f32>, String> {
        if self.backend == "ort-qnn" {
            let mut v = Vec::with_capacity(n * CLIP_DIM);
            for photo in chw.chunks_exact(3 * 224 * 224).take(n) { v.extend(self.run(photo, 1)?); }
            self.trial = None;
            return Ok(v);
        }
        self.run(chw, n)
    }
}

impl OrtClip {
    fn run(&mut self, chw: &[f32], n: usize) -> Result<Vec<f32>, String> {
        let t = Tensor::from_array(([n, 3, 224, 224], chw.to_vec())).map_err(|e| e.to_string())?;
        let out = self.session.run(ort::inputs![self.input.as_str() => t]).map_err(|e| e.to_string())?;
        let (shape, data) = out[self.output.as_str()].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        if shape.len() != 2 || shape[1] as usize != CLIP_DIM { return Err(format!("unexpected output shape {shape:?}")); }
        let mut v = data.to_vec();
        super::l2_normalize(&mut v, CLIP_DIM);
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crashing_ai_chip_is_left_alone() {
        let p = std::env::temp_dir().join(format!("gi-trial-{}", std::process::id()));
        let _ = std::fs::remove_file(&p);
        drop(Trial::begin(p.clone()).unwrap()); // went well
        assert!(!p.exists());
        for _ in 0..2 { std::mem::forget(Trial::begin(p.clone()).unwrap()); } // the program ended
        assert!(Trial::begin(p.clone()).is_err());
        let _ = std::fs::remove_file(&p);
    }
}
