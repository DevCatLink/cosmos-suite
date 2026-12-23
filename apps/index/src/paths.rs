//! Where Cosmos Index keeps its data: `%LOCALAPPDATA%\GalaxyStudio\Index\`.

use std::path::PathBuf;

pub fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

pub fn suite_dir() -> PathBuf { local_appdata().join("GalaxyStudio") }
pub fn data_dir() -> PathBuf { suite_dir().join("Index") }
pub fn models_dir() -> PathBuf { data_dir().join("models") }
pub fn pack_dir(pack: &str) -> PathBuf { models_dir().join(pack) }
/// Qualcomm SNPE runtime files for the Hexagon DSP (the user installs them; see HOW TO USE.md).
pub fn qnn_dir() -> PathBuf { data_dir().join("qnn") }
/// ONNX Runtime with Qualcomm's files for the AI chip of the Snapdragon X (`--install-models npu` there).
pub fn npu_dir() -> PathBuf { data_dir().join("npu") }
/// ONNX Runtime + DirectML DLLs downloaded by `--install-models runtime`.
pub fn runtime_dir() -> PathBuf { data_dir().join("runtime") }

pub fn settings_file() -> PathBuf { data_dir().join("settings.json") }
pub fn bench_file() -> PathBuf { data_dir().join("bench.json") }
pub fn perf_file() -> PathBuf { data_dir().join("perf.jsonl") }
/// What the worker is doing right now (for the one-line status in Cosmos Settings).
pub fn state_file() -> PathBuf { data_dir().join("state.json") }
/// Progress of "Index all drives now", and the note its command line leaves for the worker.
pub fn all_drives_file() -> PathBuf { data_dir().join("all-drives.json") }
pub fn all_drives_cmd() -> PathBuf { data_dir().join("all-drives.cmd") }
pub fn log_file() -> PathBuf { data_dir().join("worker.log") }

pub fn images_vec() -> PathBuf { data_dir().join("images.vec") }
pub fn images_meta() -> PathBuf { data_dir().join("images.jsonl") }
pub fn docs_vec() -> PathBuf { data_dir().join("docs.vec") }
pub fn docs_meta() -> PathBuf { data_dir().join("docs.jsonl") }
/// OCR text per image, extracted text + extractive summary per document.
pub fn text_file() -> PathBuf { data_dir().join("text.jsonl") }
/// Abstractive (LLM) summaries, written by the server when the user taps "Summarize" and by the worker.
pub fn summaries_file() -> PathBuf { data_dir().join("summaries.jsonl") }
/// CLIP text embeddings of the fixed prompts used to decide which photos are worth OCR.
pub fn prompts_file() -> PathBuf { data_dir().join("prompts.f32") }

/// Cosmos Gallery's shared index and thumbnails (we never scan the disk for photos ourselves).
pub fn gallery_index() -> PathBuf { suite_dir().join("Gallery").join("index.jsonl") }

/// The user's Documents / Downloads / Desktop (default document folders).
pub fn default_doc_folders() -> Vec<PathBuf> {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    ["Documents", "Downloads", "Desktop"].iter().map(|d| home.join(d)).filter(|p| p.is_dir()).collect()
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default()
}

pub fn ensure() {
    let _ = std::fs::create_dir_all(data_dir());
}
