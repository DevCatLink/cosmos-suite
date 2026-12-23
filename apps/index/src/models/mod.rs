//! Inference. One trait for the image encoder (the hot path while indexing) with interchangeable
//! backends, plus the text encoders and the summarizing LLM (CPU, candle).
//!
//! Backends for the image encoder:
//! - `candle-cpu`  pure Rust (candle + gemm, NEON, 4 threads). Always available with the vision pack.
//! - `ort-cpu`, `ort-cpu-int8` (Xenova's dynamic int8), `ort-cpu-int8cal` (our mixed-precision int8,
//!   calibrated on the user's thumbnails, pack `onnx-int8-cal`), `ort-dml` (graphics chip via DirectML / D3D12): ONNX Runtime, loaded from
//!   `Index\runtime\onnxruntime.dll` if `--install-models runtime` was run.
//! - `ort-qnn`: the AI chip of a Snapdragon X, with the ONNX Runtime in `Index\npu` (`--install-models npu`).
//! - `snpe-dsp`, `snpe-gpu`, `snpe-cpu`: Qualcomm SNPE (the SDK that still supports the Hexagon 690 /
//!   v66 DSP on Windows), loaded from `Index\qnn\SNPE.dll` with a DLC model the user converts once.

pub mod bert;
pub mod clip;
pub mod text;
pub mod llm;
pub mod onnx;
#[cfg(target_arch = "aarch64")]
pub mod snpe;

/// Embedding size of CLIP ViT-B/32 (image and multilingual text).
pub const CLIP_DIM: usize = 512;

pub trait ImageEncoder: Send {
    fn name(&self) -> String;
    /// `chw`: n × 3 × 224 × 224 CLIP-normalized pixels → n × 512, L2-normalized.
    fn embed(&mut self, chw: &[f32], n: usize) -> Result<Vec<f32>, String>;
    /// Largest batch this backend handles well.
    fn batch(&self) -> usize { 8 }
}

/// Qualcomm runtimes (QNN, SNPE) exist only for Snapdragon laptops (aarch64).
#[cfg(target_arch = "aarch64")]
pub const ALL_BACKENDS: &[&str] = &["candle-cpu", "ort-cpu", "ort-cpu-int8", "ort-cpu-int8cal", "ort-dml", "ort-qnn", "snpe-dsp", "snpe-aip", "snpe-gpu", "snpe-cpu"];
#[cfg(not(target_arch = "aarch64"))]
pub const ALL_BACKENDS: &[&str] = &["candle-cpu", "ort-cpu", "ort-cpu-int8", "ort-cpu-int8cal", "ort-dml"];

/// The backends that can work on this PC at all: QNN needs the AI chip of a Snapdragon X, SNPE the older DSP.
pub fn backends() -> impl Iterator<Item = &'static str> {
    let new = crate::sys::new_npu();
    ALL_BACKENDS.iter().copied().filter(move |b| if new { !b.starts_with("snpe") } else { *b != "ort-qnn" })
}

/// Load the image encoder for `backend` ("auto" = fastest that passed the last `--bench`).
pub fn image_encoder(backend: &str, threads: usize) -> Result<Box<dyn ImageEncoder>, String> {
    let b = if backend == "auto" { crate::bench::best_backend().unwrap_or_else(|| "candle-cpu".into()) } else { backend.to_string() };
    let r = open_backend(&b, threads);
    match r {
        Ok(e) => Ok(e),
        // A broken accelerator (driver update, missing DLL) must never stop indexing: fall back to the CPU.
        Err(e) if b != "candle-cpu" => {
            crate::sys::log(&format!("backend {b} failed ({e}); using candle-cpu"));
            open_backend("candle-cpu", threads)
        }
        Err(e) => Err(e),
    }
}

pub fn open_backend(b: &str, threads: usize) -> Result<Box<dyn ImageEncoder>, String> {
    match b {
        "candle-cpu" => Ok(Box::new(clip::CandleClip::load()?)),
        "ort-cpu" | "ort-cpu-int8" | "ort-cpu-int8cal" | "ort-dml" => Ok(Box::new(onnx::OrtClip::load(b, threads)?)),
        #[cfg(target_arch = "aarch64")]
        "ort-qnn" => Ok(Box::new(onnx::OrtClip::load(b, threads)?)),
        #[cfg(target_arch = "aarch64")]
        "snpe-dsp" | "snpe-aip" | "snpe-gpu" | "snpe-cpu" => Ok(Box::new(snpe::SnpeClip::load(b)?)),
        _ => Err(format!("unknown backend {b}")),
    }
}

pub fn l2_normalize(v: &mut [f32], dim: usize) {
    for row in v.chunks_mut(dim) {
        let n = row.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        row.iter_mut().for_each(|x| *x /= n);
    }
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 { a.iter().zip(b).map(|(x, y)| x * y).sum() }

/// Make candle use `n` threads (read once by candle at first use, so call before loading models).
pub fn set_threads(n: usize) {
    // SAFETY: called at startup before any other thread exists.
    unsafe { std::env::set_var("RAYON_NUM_THREADS", n.to_string()); }
}
