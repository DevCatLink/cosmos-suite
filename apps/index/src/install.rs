//! Model packs: downloaded on demand from huggingface.co (and NuGet / Qualcomm for the optional
//! runtimes), verified, converted on the laptop where that is cheap, then the originals deleted.
//!
//! `GalaxyIndex.exe --install-models <pack> [--force-metered] [--yes]` prints JSON progress lines on
//! stdout (`{"t":"plan"|"progress"|"verified"|"done"|"error",...}`) so Cosmos Settings can show them.
//!
//! Verification: every LFS file has the SHA-256 recorded below (copied from the Hugging Face repo
//! listings on 2026-12-21). If a download doesn't match, the current listing is fetched from the
//! HF API: a match there is accepted and reported as `verified: "hf-listing"` (the repo was updated
//! since), anything else is deleted and reported as an error. Small non-LFS files (tokenizer.json,
//! config.json) have no SHA-256 in the listing: they are checked by exact size and by parsing.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::paths;

pub struct Remote {
    pub repo: &'static str,
    /// Commit to download from ("main" when none was recorded).
    pub rev: &'static str,
    pub path: &'static str,
    pub size: u64,
    /// Recorded LFS SHA-256 (None for small git files).
    pub sha256: Option<&'static str>,
}

impl Remote {
    pub fn url(&self) -> String { format!("https://huggingface.co/{}/resolve/{}/{}", self.repo, self.rev, self.path) }
    fn url_main(&self) -> String { format!("https://huggingface.co/{}/resolve/main/{}", self.repo, self.path) }
}

pub struct Pack {
    pub name: &'static str,
    pub title: &'static str,
    pub what: &'static str,
    pub files: &'static [Remote],
    /// Size on disk after conversion (MB, approximate).
    pub disk_mb: u32,
    pub licence: &'static str,
}

const CLIP_REPO: &str = "sentence-transformers/clip-ViT-B-32";
const MCLIP_REPO: &str = "sentence-transformers/clip-ViT-B-32-multilingual-v1";
const MINILM_REPO: &str = "sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2";

pub const PACKS: &[Pack] = &[
    Pack {
        name: "vision", title: "Photo search (CLIP ViT-B/32 + multilingual text encoder)",
        what: "Find photos by what's in them, in English or German (\"cat on a tree\", \"Katze auf einem Baum\").",
        files: &[
            Remote { repo: CLIP_REPO, rev: "327ab6726d33c0e22f920c83f2ff9e4bd38ca37f", path: "0_CLIPModel/model.safetensors", size: 605_157_884,
                sha256: Some("99d28a652e6ec46629ab7047a0ac82c69b1fe11e0ce672c43af65d3a9a3fc05d") },
            Remote { repo: MCLIP_REPO, rev: "58edf8cada9e398793dca955574a48cbb7f18be2", path: "model.safetensors", size: 538_947_416,
                sha256: Some("7b968c09938603158413ea2c91af82e82158ebb6db901a6cf97c28ce7d7ebc6d") },
            Remote { repo: MCLIP_REPO, rev: "58edf8cada9e398793dca955574a48cbb7f18be2", path: "2_Dense/model.safetensors", size: 1_572_984,
                sha256: Some("d12568dc7300970a4d3dbb49068ad16cd89b99840b74b026f8e48071e9414f74") },
            Remote { repo: MCLIP_REPO, rev: "58edf8cada9e398793dca955574a48cbb7f18be2", path: "tokenizer.json", size: 1_961_847, sha256: None },
            Remote { repo: MCLIP_REPO, rev: "58edf8cada9e398793dca955574a48cbb7f18be2", path: "config.json", size: 572, sha256: None },
        ],
        disk_mb: 450,
        licence: "Image encoder: OpenAI CLIP ViT-B/32 weights, MIT licence (github.com/openai/CLIP); the Hugging Face repo \
                  sentence-transformers/clip-ViT-B-32 carries no licence tag. Text encoder: sentence-transformers/clip-ViT-B-32-multilingual-v1, Apache-2.0.",
    },
    Pack {
        name: "text", title: "Document meaning search (multilingual MiniLM-L12)",
        what: "Find PDFs and documents by meaning, not only exact words (50+ languages incl. German).",
        files: &[
            Remote { repo: MINILM_REPO, rev: "main", path: "model.safetensors", size: 470_641_600,
                sha256: Some("eaa086f0ffee582aeb45b36e34cdd1fe2d6de2bef61f8a559a1bbc9bd955917b") },
            Remote { repo: MINILM_REPO, rev: "main", path: "tokenizer.json", size: 9_081_518,
                sha256: Some("2c3387be76557bd40970cec13153b3bbf80407865484b209e655e5e4729076b8") },
            Remote { repo: MINILM_REPO, rev: "main", path: "config.json", size: 645, sha256: None },
        ],
        disk_mb: 240,
        licence: "sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2, Apache-2.0.",
    },
    Pack {
        name: "llm-small", title: "AI summaries, small (Qwen2.5-0.5B-Instruct, 4-bit)",
        what: "Writes 3-5 sentence summaries of PDFs in their language (fast, simpler wording).",
        files: &[
            Remote { repo: "Qwen/Qwen2.5-0.5B-Instruct-GGUF", rev: "main", path: "qwen2.5-0.5b-instruct-q4_k_m.gguf", size: 491_400_032,
                sha256: Some("74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db") },
            Remote { repo: "Qwen/Qwen2.5-0.5B-Instruct", rev: "main", path: "tokenizer.json", size: 7_031_645, sha256: None },
        ],
        disk_mb: 476,
        licence: "Qwen2.5-0.5B-Instruct, Apache-2.0 (Alibaba Cloud).",
    },
    Pack {
        name: "llm-base", title: "AI summaries, better (Qwen2.5-1.5B-Instruct, 4-bit)",
        what: "Better summaries; about 3x slower than the small model.",
        files: &[
            Remote { repo: "Qwen/Qwen2.5-1.5B-Instruct-GGUF", rev: "main", path: "qwen2.5-1.5b-instruct-q4_k_m.gguf", size: 1_117_320_736,
                sha256: Some("6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e") },
            Remote { repo: "Qwen/Qwen2.5-0.5B-Instruct", rev: "main", path: "tokenizer.json", size: 7_031_645, sha256: None },
        ],
        disk_mb: 1072,
        licence: "Qwen2.5-1.5B-Instruct, Apache-2.0 (Alibaba Cloud).",
    },
    Pack {
        name: "onnx", title: "Image encoder for ONNX Runtime (GPU via DirectML, CPU int8, NPU conversion input)",
        what: "Only needed for the graphics chip or the AI chip; the CPU path doesn't need it.",
        files: &[
            Remote { repo: "Xenova/clip-vit-base-patch32", rev: "main", path: "onnx/vision_model.onnx", size: 351_685_709,
                sha256: Some("fd6e1402a588279d1723c7534d4bcba5bc0b14b47dfab0e46f8c47b8270d7d40") },
            Remote { repo: "Xenova/clip-vit-base-patch32", rev: "main", path: "onnx/vision_model_quantized.onnx", size: 89_117_001,
                sha256: Some("583fd1110a514667812fee7d684952aaf82a99b959760c8d7dca7e0ab9839299") },
        ],
        disk_mb: 420,
        licence: "ONNX export of OpenAI CLIP ViT-B/32 by Xenova (MIT, same weights as the vision pack).",
    },
];

/// What "Download AI search" installs (≈ 2.1 GB download, ≈ 1.2 GB on disk).
pub const RECOMMENDED: &[&str] = &["vision", "text", "llm-small"];

pub fn pack(name: &str) -> Option<&'static Pack> { PACKS.iter().find(|p| p.name == name) }

/// `--models-info <pack|recommended>`: `{"installed","missing":[..],"download_mb"}` (only what is missing).
pub fn info(name: &str) -> Option<Value> {
    let packs: Vec<&Pack> = if name == "recommended" { RECOMMENDED.iter().filter_map(|p| pack(p)).collect() } else { vec![pack(name)?] };
    let missing: Vec<&Pack> = packs.into_iter().filter(|p| !installed(p.name)).collect();
    let bytes: u64 = missing.iter().flat_map(|p| p.files).map(|f| f.size).sum();
    Some(json!({ "installed": missing.is_empty(), "missing": missing.iter().map(|p| p.name).collect::<Vec<_>>(), "download_mb": bytes / 1_000_000 }))
}

/// Is `pack` installed (its manifest exists)?
pub fn installed(name: &str) -> bool { paths::pack_dir(name).join("pack.json").exists() }

fn emit(v: Value) {
    use std::io::Write;
    println!("{v}");
    let _ = std::io::stdout().flush();
}

fn sha256_file(p: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 4 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Current LFS SHA-256 of `path` from the Hugging Face API (None if unavailable).
fn hf_listing_sha(repo: &str, path: &str) -> Option<String> {
    let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let url = format!("https://huggingface.co/api/models/{repo}/tree/main/{dir}");
    let body = crate::net::get(&url, 4 << 20).ok()?;
    let v: Value = serde_json::from_slice(&body).ok()?;
    v.as_array()?.iter().find(|e| e["path"].as_str() == Some(path)).and_then(|e| e["lfs"]["oid"].as_str().map(str::to_string))
}

/// Download one file into `dir` and verify it. Returns how it was verified.
fn fetch(r: &Remote, dir: &Path, pack: &str) -> Result<(PathBuf, &'static str), String> {
    let dest = dir.join(r.path.replace('/', "__"));
    let label = format!("{}/{}", r.repo, r.path);
    let progress = |done: u64, total: u64| emit(json!({ "t": "progress", "pack": pack, "file": label, "done": done, "total": total }));
    if !(dest.exists() && std::fs::metadata(&dest).map(|m| m.len() == r.size).unwrap_or(false)) {
        let res = crate::net::download(&r.url(), &dest, Some(r.size), progress);
        if let Err(e) = res {
            if r.rev == "main" { return Err(e); }
            // The pinned commit can't be served (repo rewritten?): fall back to main, verified the same way.
            crate::sys::log(&format!("{label}: pinned revision failed ({e}), trying main"));
            crate::net::download(&r.url_main(), &dest, Some(r.size), |d, t| emit(json!({ "t": "progress", "pack": pack, "file": label, "done": d, "total": t })))?;
        }
    }
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    let how = match r.sha256 {
        Some(want) => {
            let got = sha256_file(&dest)?;
            if got == want { "sha256" } else if hf_listing_sha(r.repo, r.path).as_deref() == Some(got.as_str()) { "hf-listing" } else {
                let _ = std::fs::remove_file(&dest);
                return Err(format!("{label}: SHA-256 mismatch (got {got}, expected {want}); the download was deleted"));
            }
        }
        None => {
            if size != r.size { let _ = std::fs::remove_file(&dest); return Err(format!("{label}: size {size} != {}", r.size)); }
            let b = std::fs::read(&dest).map_err(|e| e.to_string())?;
            serde_json::from_slice::<Value>(&b).map_err(|_| format!("{label}: not valid JSON"))?;
            "size+parse"
        }
    };
    emit(json!({ "t": "verified", "pack": pack, "file": label, "how": how }));
    Ok((dest, how))
}

/// Install a pack. `force_metered`: the user explicitly allowed downloading over the phone hotspot.
pub fn install(name: &str, force_metered: bool) -> Result<(), String> {
    // two downloads at once would write into the same files
    static LOCK: std::sync::OnceLock<Option<crate::sys::Instance>> = std::sync::OnceLock::new();
    if LOCK.get_or_init(|| crate::sys::single_instance("GalaxyIndex-Install")).is_none() { return Err("The AI models are already being downloaded.".into()); }
    // The one button on the simple settings page: photo search + document search + small summaries.
    if name == "recommended" {
        for p in RECOMMENDED { if !installed(p) { install(p, force_metered)?; } }
        return Ok(());
    }
    if name == "runtime" { return install_runtime(force_metered); }
    #[cfg(target_arch = "aarch64")]
    if name == "npu" { return if crate::sys::new_npu() { install_qnn(force_metered) } else { install_npu(force_metered) }; }
    #[cfg(not(target_arch = "aarch64"))]
    if name == "npu" { return Err("The npu pack is for Snapdragon laptops only.".into()); }
    let p = pack(name).ok_or_else(|| format!("Unknown pack '{name}'. Packs: vision, text, llm-small, llm-base, onnx, runtime, npu"))?;
    check_metered(force_metered)?;
    let total: u64 = p.files.iter().map(|f| f.size).sum();
    emit(json!({ "t": "plan", "pack": p.name, "title": p.title, "what": p.what, "download_mb": total / 1_000_000, "disk_mb": p.disk_mb, "licence": p.licence,
        "files": p.files.iter().map(|f| json!({ "url": f.url(), "size": f.size })).collect::<Vec<_>>() }));
    let out = paths::pack_dir(p.name);
    let dl = paths::models_dir().join("_download").join(p.name);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dl).map_err(|e| e.to_string())?;
    let mut got = Vec::new();
    for f in p.files { got.push((f, fetch(f, &dl, p.name)?)); }
    // exact repo path → downloaded file
    let find = |path: &str| got.iter().find(|(f, _)| f.path == path || (path == ".gguf" && f.path.ends_with(".gguf"))).map(|(_, (pth, _))| pth.clone()).unwrap();
    emit(json!({ "t": "converting", "pack": p.name }));
    match p.name {
        "vision" => {
            let clip = crate::st::File::open(&find("0_CLIPModel/model.safetensors"))?;
            crate::st::convert(&clip, &out.join("clip_vision.safetensors"), true, |k| {
                (k.starts_with("vision_model.") || k.starts_with("visual_projection.")).then(|| k.to_string())
            })?;
            // logit scale for zero-shot prompts
            if let Some(s) = clip.f32("logit_scale") { let _ = std::fs::write(out.join("logit_scale.txt"), format!("{}", s[0].exp())); }
            drop(clip);
            let mclip = crate::st::File::open(&find("model.safetensors"))?;
            crate::st::convert(&mclip, &out.join("mclip_text.safetensors"), true, |k| Some(k.to_string()))?;
            drop(mclip);
            std::fs::copy(find("2_Dense/model.safetensors"), out.join("mclip_dense.safetensors")).map_err(|e| e.to_string())?;
            std::fs::copy(find("tokenizer.json"), out.join("mclip_tokenizer.json")).map_err(|e| e.to_string())?;
            std::fs::copy(find("config.json"), out.join("mclip_config.json")).map_err(|e| e.to_string())?;
        }
        "text" => {
            let m = crate::st::File::open(&find("model.safetensors"))?;
            crate::st::convert(&m, &out.join("minilm.safetensors"), true, |k| Some(k.to_string()))?;
            drop(m);
            std::fs::copy(find("tokenizer.json"), out.join("minilm_tokenizer.json")).map_err(|e| e.to_string())?;
            std::fs::copy(find("config.json"), out.join("minilm_config.json")).map_err(|e| e.to_string())?;
        }
        "llm-small" | "llm-base" => {
            let g = find(".gguf");
            check_gguf(&g)?;
            let _ = std::fs::remove_file(out.join("model.gguf"));
            std::fs::rename(&g, out.join("model.gguf")).map_err(|e| e.to_string())?;
            std::fs::copy(find("tokenizer.json"), out.join("tokenizer.json")).map_err(|e| e.to_string())?;
        }
        "onnx" => {
            for (f, (pth, _)) in &got {
                let name = Path::new(f.path).file_name().unwrap();
                let _ = std::fs::remove_file(out.join(name));
                std::fs::rename(pth, out.join(name)).map_err(|e| e.to_string())?;
            }
        }
        _ => {}
    }
    let files: Vec<Value> = got.iter().map(|(f, (_, how))| json!({ "url": f.url(), "size": f.size, "sha256": f.sha256, "verified": how })).collect();
    let manifest = json!({ "pack": p.name, "title": p.title, "licence": p.licence, "installed": crate::sys::now_unix(), "files": files });
    std::fs::write(out.join("pack.json"), serde_json::to_string_pretty(&manifest).unwrap()).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&dl);
    emit(json!({ "t": "done", "pack": p.name, "disk_mb": dir_mb(&out) }));
    Ok(())
}

fn check_metered(force: bool) -> Result<(), String> {
    if crate::sys::metered() && !force && !crate::settings::Settings::load().allow_metered {
        let msg = "You're on a metered connection (phone hotspot or mobile data), so nothing was downloaded. \
                   Connect to Wi-Fi, or run again with --force-metered to use phone data.";
        emit(json!({ "t": "error", "metered": true, "error": msg }));
        return Err(msg.into());
    }
    Ok(())
}

fn check_gguf(p: &Path) -> Result<(), String> {
    use std::io::Read;
    let mut b = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).map_err(|e| e.to_string())?;
    if &b != b"GGUF" { return Err(format!("{} is not a GGUF file", p.display())); }
    Ok(())
}

fn dir_mb(d: &Path) -> u64 {
    std::fs::read_dir(d).map(|r| r.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum::<u64>() / 1_000_000).unwrap_or(0)
}

/// Uninstall a pack (frees disk; the index itself is kept).
pub fn remove(name: &str) -> Result<(), String> {
    let d = if name == "runtime" { paths::runtime_dir() } else if name == "npu" && crate::sys::new_npu() { paths::npu_dir() } else { paths::pack_dir(name) };
    std::fs::remove_dir_all(&d).map_err(|e| e.to_string())
}

/// Installed packs + their sizes, for `--status` and the pipe's status answer.
/// Plain name for settings pages ("Photo search"); `title` keeps the model details for "More".
pub fn label(pack: &str) -> &'static str {
    match pack {
        "vision" => "Photo search",
        "text" => "Document search",
        "llm-small" => "AI summaries",
        "llm-base" => "Better AI summaries",
        "onnx" => "Faster photo search (graphics chip)",
        "npu" => "Faster photo search (AI chip)",
        _ => "AI add-on",
    }
}

pub fn summary() -> Value {
    let mut v = serde_json::Map::new();
    for p in PACKS {
        let d = paths::pack_dir(p.name);
        v.insert(p.name.into(), json!({ "installed": installed(p.name), "disk_mb": if d.exists() { dir_mb(&d) } else { 0 },
            "download_mb": p.files.iter().map(|f| f.size).sum::<u64>() / 1_000_000, "title": p.title, "label": label(p.name), "licence": p.licence }));
    }
    v.insert("runtime".into(), json!({ "installed": paths::runtime_dir().join("onnxruntime.dll").exists() }));
    v.insert("onnx-int8-cal".into(), json!({ "installed": paths::pack_dir("onnx-int8-cal").join("vision_model_int8cal.onnx").exists() }));
    #[cfg(target_arch = "aarch64")]
    if crate::sys::new_npu() {
        v.insert("npu".into(), json!({ "installed": npu_files_there() && installed("onnx"), "model": installed("onnx"), "possible": null, "note": null }));
    } else {
    // Whether the DSP runs Qualcomm's (unsigned-only) v66 code is what `--npu-smoke` measured.
    let smoke = crate::npu_smoke::saved_result();
    v.insert("npu".into(), json!({ "installed": crate::npu_smoke::RUNTIME_FILES.iter().filter(|f| f.1).all(|f| paths::qnn_dir().join(f.0).exists()),
        "model": paths::pack_dir("npu").join("clip_vision.dlc").exists(),
        "possible": smoke.as_ref().map(|s| s.0),
        "pd": smoke.as_ref().and_then(|s| s.1.clone()),
        "note": match smoke { Some((true, _)) => json!("The Hexagon DSP runs Qualcomm's v66 runtime on this laptop."),
            Some((false, _)) => json!("The NPU test found that this laptop's DSP doesn't run Qualcomm's v66 runtime (details: Index\\npu-smoke.txt)."),
            None => json!(null) } }));
    }
    Value::Object(v)
}

/// `--export-quant-kit [dir]`: what the build machine needs to make the `onnx-int8-cal` pack:
/// vision_model.onnx (fp32) + calibration inputs from the user's thumbnails + a manifest with SHA-256s.
pub fn export_quant_kit(out: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let src = paths::pack_dir("onnx").join("vision_model.onnx");
    if !src.exists() { return Err("Install the onnx pack first (GalaxyIndex.exe --install-models onnx).".into()); }
    let onnx = out.join("vision_model.onnx");
    std::fs::copy(&src, &onnx).map_err(|e| e.to_string())?;
    let calib_dir = out.join("calibration");
    let n = crate::indexer::export_calibration(&calib_dir, 200, false)?;
    let tar_path = out.join("calibration.tar");
    {
        let mut t = tar::Builder::new(std::fs::File::create(&tar_path).map_err(|e| e.to_string())?);
        t.append_dir_all("calibration", &calib_dir).map_err(|e| e.to_string())?;
        t.into_inner().map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_dir_all(&calib_dir);
    let mut files = Vec::new();
    for p in [&onnx, &tar_path] {
        files.push(json!({ "file": p.file_name().unwrap().to_string_lossy(), "bytes": std::fs::metadata(p).map(|m| m.len()).unwrap_or(0), "sha256": sha256_file(p)? }));
    }
    let m = json!({ "kind": "quant-kit", "calibration_images": n, "calibration_layout": "float32 NCHW 1x3x224x224, CLIP-normalized", "files": files, "created": crate::sys::now_unix() });
    std::fs::write(out.join("manifest.json"), serde_json::to_string_pretty(&m).unwrap()).map_err(|e| e.to_string())?;
    emit(json!({ "t": "done", "pack": "quant-kit", "dir": out, "files": m["files"] }));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// ONNX Runtime + DirectML from NuGet (only for the GPU/ORT backends).

const NUGET_ORT: &str = "microsoft.ml.onnxruntime.directml";
const NUGET_DML: &str = "microsoft.ai.directml";

/// (version, package URL, base64 SHA-512) of the newest stable version from the NuGet registration.
fn nuget_latest(id: &str) -> Result<(String, String, String), String> {
    let idx: Value = serde_json::from_slice(&crate::net::get(&format!("https://api.nuget.org/v3/registration5-semver1/{id}/index.json"), 16 << 20)?)
        .map_err(|e| e.to_string())?;
    let mut leaves: Vec<Value> = Vec::new();
    for page in idx["items"].as_array().cloned().unwrap_or_default() {
        let items = match page["items"].as_array() {
            Some(i) => i.clone(),
            None => {
                let pv: Value = serde_json::from_slice(&crate::net::get(page["@id"].as_str().unwrap_or(""), 16 << 20)?).map_err(|e| e.to_string())?;
                pv["items"].as_array().cloned().unwrap_or_default()
            }
        };
        leaves.extend(items);
    }
    let parse = |v: &str| v.split('.').map(|x| x.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    let best = leaves.iter()
        .filter(|l| l["catalogEntry"]["version"].as_str().is_some_and(|v| !v.contains('-')) && l["catalogEntry"]["listed"].as_bool() != Some(false))
        .max_by_key(|l| parse(l["catalogEntry"]["version"].as_str().unwrap()))
        .ok_or("no stable version on NuGet")?;
    let ver = best["catalogEntry"]["version"].as_str().unwrap().to_string();
    let url = best["packageContent"].as_str().ok_or("no package URL")?.to_string();
    let cat: Value = serde_json::from_slice(&crate::net::get(best["catalogEntry"]["@id"].as_str().ok_or("no catalog entry")?, 4 << 20)?).map_err(|e| e.to_string())?;
    let hash = cat["packageHash"].as_str().ok_or("no package hash")?.to_string();
    if cat["packageHashAlgorithm"].as_str() != Some("SHA512") { return Err("unexpected hash algorithm".into()); }
    Ok((ver, url, hash))
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { if i <= c.len() { s.push(T[(n >> (18 - 6 * i)) as usize & 63] as char); } else { s.push('='); } }
    }
    s
}

fn install_runtime(force_metered: bool) -> Result<(), String> {
    check_metered(force_metered)?;
    let out = paths::runtime_dir();
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let mut versions = serde_json::Map::new();
    // native DLLs for the architecture this exe was built for (laptop arm64, desktop x64)
    #[cfg(target_arch = "x86_64")]
    let (ort_dll, dml_dll) = ("runtimes/win-x64/native/onnxruntime.dll", "bin/x64-win/DirectML.dll");
    #[cfg(not(target_arch = "x86_64"))]
    let (ort_dll, dml_dll) = ("runtimes/win-arm64/native/onnxruntime.dll", "bin/arm64-win/DirectML.dll");
    for (id, want) in [(NUGET_ORT, &[ort_dll, "LICENSE", "ThirdPartyNotices.txt"][..]),
                       (NUGET_DML, &[dml_dll, "LICENSE.txt", "ThirdPartyNotices.txt"][..])] {
        let (ver, url, hash) = nuget_latest(id)?;
        emit(json!({ "t": "plan", "pack": "runtime", "package": id, "version": ver, "url": url }));
        let tmp = paths::models_dir().join("_download").join(format!("{id}.{ver}.nupkg"));
        crate::net::download(&url, &tmp, None, |d, t| emit(json!({ "t": "progress", "pack": "runtime", "file": id, "done": d, "total": t })))?;
        let bytes = std::fs::read(&tmp).map_err(|e| e.to_string())?;
        let got = b64(&sha2::Sha512::digest(&bytes));
        if got != hash { let _ = std::fs::remove_file(&tmp); return Err(format!("{id}: SHA-512 mismatch with nuget.org catalog")); }
        emit(json!({ "t": "verified", "pack": "runtime", "file": id, "how": "nuget-sha512" }));
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
        for w in want {
            let Ok(mut e) = z.by_name(w) else { if w.ends_with(".dll") { return Err(format!("{id} {ver} has no {w}")); } continue };
            let name = Path::new(w).file_name().unwrap().to_string_lossy().to_string();
            let name = if name.ends_with(".dll") { name } else { format!("{}-{name}", if id == NUGET_ORT { "onnxruntime" } else { "DirectML" }) };
            let mut f = std::fs::File::create(out.join(&name)).map_err(|e| e.to_string())?;
            std::io::copy(&mut e, &mut f).map_err(|e| e.to_string())?;
        }
        let _ = std::fs::remove_file(&tmp);
        versions.insert(id.into(), json!(ver));
    }
    std::fs::write(out.join("runtime.json"), serde_json::to_string_pretty(&Value::Object(versions)).unwrap()).map_err(|e| e.to_string())?;
    emit(json!({ "t": "done", "pack": "runtime" }));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// AI chip of the Snapdragon X: Microsoft's package of ONNX Runtime with Qualcomm's QNN files.

#[cfg(target_arch = "aarch64")]
const NUGET_QNN: &str = "microsoft.ml.onnxruntime.qnn";
/// The version whose contents and licence were looked at, with its SHA-512 from nuget.org (2026-12-22).
pub const QNN_VERSION: &str = "1.24.4";
#[cfg(target_arch = "aarch64")]
const QNN_SHA512: &str = "gz0zPSYJexR1lfscxfspOPXLa+wz7WPs9DzoIdRS82vK2tTY59/81RHLEuA4OmRSl4eWPPI76xWsY4vT5UA7mQ==";
/// QnnHtpPrepare.dll is needed to prepare the model on the laptop. v73 = the AI chip of the Snapdragon X.
#[cfg(target_arch = "aarch64")]
const QNN_FILES: &[&str] = &["onnxruntime.dll", "onnxruntime_providers_qnn.dll", "onnxruntime_providers_shared.dll",
    "QnnHtp.dll", "QnnHtpPrepare.dll", "QnnSystem.dll", "QnnHtpV73Stub.dll", "libQnnHtpV73Skel.so", "libqnnhtpv73.cat"];
#[cfg(target_arch = "aarch64")]
const QNN_LICENCES: &[&str] = &["LICENSE", "Qualcomm_LICENSE.pdf", "ThirdPartyNotices.txt", "Privacy.md"];

/// `npu.json` is written last, so half an installation doesn't count.
pub fn npu_files_there() -> bool { paths::npu_dir().join("npu.json").exists() }

#[cfg(target_arch = "aarch64")]
fn install_qnn(force_metered: bool) -> Result<(), String> {
    check_metered(force_metered)?;
    if !installed("onnx") { install("onnx", force_metered)?; }
    let out = paths::npu_dir();
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let url = format!("https://api.nuget.org/v3-flatcontainer/{NUGET_QNN}/{QNN_VERSION}/{NUGET_QNN}.{QNN_VERSION}.nupkg");
    emit(json!({ "t": "plan", "pack": "npu", "version": QNN_VERSION, "url": url, "download_mb": 97, "disk_mb": 240,
        "licence": "ONNX Runtime: MIT. QnnHtp and the other Qualcomm files: Qualcomm_LICENSE.pdf in the package." }));
    let tmp = paths::models_dir().join("_download").join(format!("{NUGET_QNN}.{QNN_VERSION}.nupkg"));
    crate::net::download(&url, &tmp, None, |d, t| emit(json!({ "t": "progress", "pack": "npu", "file": NUGET_QNN, "done": d, "total": t })))?;
    let bytes = std::fs::read(&tmp).map_err(|e| e.to_string())?;
    if b64(&sha2::Sha512::digest(&bytes)) != QNN_SHA512 { let _ = std::fs::remove_file(&tmp); return Err("The download for the AI chip is damaged. Please try again.".into()); }
    emit(json!({ "t": "verified", "pack": "npu", "file": NUGET_QNN, "how": "sha512" }));
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    for f in ["npu.json", "starting.txt"] { let _ = std::fs::remove_file(out.join(f)); }
    let _ = std::fs::remove_dir_all(out.join("prepared"));
    for (dir, name) in QNN_FILES.iter().map(|f| ("runtimes/win-arm64/native/", f)).chain(QNN_LICENCES.iter().map(|f| ("", f))) {
        let mut e = z.by_name(&format!("{dir}{name}")).map_err(|e| format!("{name}: {e}"))?;
        let mut f = std::fs::File::create(out.join(name)).map_err(|e| format!("{name}: {e}. If it is in use, wait until indexing has stopped and try again."))?;
        std::io::copy(&mut e, &mut f).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_file(&tmp);
    crate::sys::write_atomic(&out.join("npu.json"), json!({ "package": NUGET_QNN, "version": QNN_VERSION, "installed": crate::sys::now_unix() }).to_string().as_bytes()).map_err(|e| e.to_string())?;
    emit(json!({ "t": "done", "pack": "npu", "next": "GalaxyIndex.exe --bench (prepares the model, compares it with the processor and picks the faster one)" }));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Qualcomm SNPE DSP runtime (Hexagon 690 = v66): three files out of the public QAIRT SDK zip,
// fetched with HTTP range requests so only a few MB are downloaded instead of the whole SDK.


/// Public QAIRT community releases, newest first (version.build; the build is the release date).
/// Builds not in this list are found by `--probe-qairt` scanning the dates around the guess.
const QAIRT_KNOWN: &[&str] = &[
    "2.42.0.251225", "2.41.0.251128", "2.40.0.251030", "2.39.0.250926", "2.38.0.250901", "2.37.1.250807", "2.37.0.250724",
    "2.36.0.250627", "2.35.0.250530", "2.34.0.250424", "2.33.0.250327", "2.32.0.250228", "2.31.0.250130", "2.30.0.250109",
    "2.29.0.241129", "2.28.0.241029", "2.27.0.240926", "2.26.0.240828", "2.25.0.240728", "2.24.0.240626", "2.23.0.240531",
    "2.22.0.240425", "2.21.0.240401", "2.20.0.240223", "2.19.0.240124", "2.18.0.240101", "2.17.0.231124", "2.16.0.231029",
    "2.15.0.230926", "2.14.0.230828", "2.13.0.230730", "2.12.0.230626", "2.11.0.230603", "2.10.0.230425",
];

/// A version ("2.31.0.250130") or a full https URL of any SNPE/QAIRT zip (e.g. an old standalone SNPE release).
fn qairt_url(ver: &str) -> String {
    if ver.starts_with("https://") { return ver.to_string(); }
    format!("https://softwarecenter.qualcomm.com/api/download/software/sdks/Qualcomm_AI_Runtime_Community/All/{ver}/v{ver}.zip")
}

/// What one release offers for the SC8180X's Hexagon v66 DSP on Windows.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct QairtProbe {
    pub version: String,
    pub snpe_dll: Option<String>,
    /// Windows ARM64 user-mode stub for the v66 DSP.
    pub v66_stub: Option<String>,
    /// Every v66 skel in the zip (the folder says signed/unsigned).
    pub v66_skels: Vec<String>,
    /// Other Windows files mentioning DSP/V66 (in case the stub was renamed).
    pub windows_dsp_files: Vec<String>,
    /// AIP / HTA (Hexagon Tensor Accelerator) runtime files, any platform (old SNPE 1.x used the HTA via AIP).
    #[serde(default)]
    pub aip_hta_files: Vec<String>,
}

impl QairtProbe {
    fn signed_skel(&self) -> Option<&String> { self.v66_skels.iter().find(|s| !s.to_lowercase().contains("/unsigned/")) }
    pub fn complete(&self) -> bool { self.snpe_dll.is_some() && self.v66_stub.is_some() && self.signed_skel().is_some() }
    fn usable_unsigned(&self) -> bool { self.snpe_dll.is_some() && self.v66_stub.is_some() && !self.v66_skels.is_empty() }
}

/// Read only the central directory of one release (a few MB of range requests).
fn probe_version(ver: &str) -> Result<QairtProbe, String> {
    let rz = RangeZip::open(&qairt_url(ver))?;
    let names: Vec<&str> = rz.entries.iter().map(|e| e.0.as_str()).filter(|n| !n.ends_with('/')).collect();
    let low = |n: &str| n.to_lowercase();
    let win = |n: &str| low(n).contains("aarch64-windows");
    let file = |n: &str| low(n.rsplit('/').next().unwrap_or(""));
    Ok(QairtProbe {
        version: ver.into(),
        snpe_dll: names.iter().find(|n| win(n) && file(n) == "snpe.dll").map(|s| s.to_string()),
        v66_stub: names.iter().find(|n| win(n) && file(n).contains("v66") && file(n).ends_with("stub.dll") && file(n).contains("snpe")).map(|s| s.to_string()),
        v66_skels: names.iter().filter(|n| (low(n).contains("hexagon-v66") || file(n).contains("v66")) && file(n).contains("skel")).map(|s| s.to_string()).collect(),
        windows_dsp_files: names.iter().filter(|n| win(n) && (file(n).contains("dsp") || file(n).contains("v66"))).map(|s| s.to_string()).collect(),
        aip_hta_files: names.iter().filter(|n| { let f = file(n); f.contains("aip") || f.contains("hta") }).take(40).map(|s| s.to_string()).collect(),
    })
}

/// Candidate build strings for a known version whose recorded build fails: same version,
/// release dates ±12 days around the recorded one.
fn date_window(ver: &str) -> Vec<String> {
    let p: Vec<&str> = ver.split('.').collect();
    if p.len() != 4 { return vec![]; }
    let Ok(n) = p[3].parse::<i32>() else { return vec![] };
    let (y, m, day) = (n / 10000, n / 100 % 100, n % 100);
    let mut out = Vec::new();
    for delta in -12i32..=12 {
        if delta == 0 { continue; }
        let (mut yy, mut mm, mut dd) = (y, m, day + delta);
        if dd < 1 { mm -= 1; if mm < 1 { mm = 12; yy -= 1; } dd += 31; }
        if dd > 31 { mm += 1; if mm > 12 { mm = 1; yy += 1; } dd -= 31; }
        if !(1..=31).contains(&dd) { continue; }
        out.push(format!("{}.{}.{}.{yy:02}{mm:02}{dd:02}", p[0], p[1], p[2]));
    }
    out
}

/// `--probe-qairt [versions or URLs…]`: walk releases (newest first) until one has a Windows v66
/// stub and a v66 skel outside an "unsigned" folder. Prints one JSON line per release and saves
/// the result (qnn\qairt-probe.json) for the npu pack.
pub fn probe_qairt(versions: &[String]) -> Result<Option<QairtProbe>, String> {
    let list: Vec<String> = if versions.is_empty() { QAIRT_KNOWN.iter().map(|s| s.to_string()).collect() } else { versions.to_vec() };
    let mut results = Vec::new();
    let mut best: Option<QairtProbe> = None;
    for v in &list {
        let mut r = probe_version(v);
        if r.is_err() && versions.is_empty() {
            for alt in date_window(v) {
                if let Ok(p) = probe_version(&alt) { r = Ok(p); break; }
            }
        }
        match r {
            Ok(p) => {
                emit(json!({ "t": "probe", "version": p.version, "snpe_dll": p.snpe_dll, "v66_stub": p.v66_stub, "v66_skels": p.v66_skels,
                    "windows_dsp_files": p.windows_dsp_files, "aip_hta_files": p.aip_hta_files, "signed_skel": p.signed_skel().is_some(), "complete": p.complete() }));
                let done = p.complete();
                if (best.is_none() && p.usable_unsigned()) || done { best = Some(p.clone()); }
                results.push(p);
                if done { break; }
            }
            Err(e) => emit(json!({ "t": "probe", "version": v, "error": e })),
        }
    }
    std::fs::create_dir_all(paths::qnn_dir()).map_err(|e| e.to_string())?;
    let summary = json!({ "probed": results, "best": best, "complete": best.as_ref().is_some_and(|b| b.complete()), "t": crate::sys::now_unix() });
    std::fs::write(paths::qnn_dir().join("qairt-probe.json"), serde_json::to_string_pretty(&summary).unwrap()).map_err(|e| e.to_string())?;
    emit(json!({ "t": "done", "pack": "probe", "best": best.as_ref().map(|b| b.version.clone()), "complete": summary["complete"] }));
    Ok(best)
}

fn saved_probe() -> Option<QairtProbe> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(paths::qnn_dir().join("qairt-probe.json")).ok()?).ok()?;
    serde_json::from_value(v["best"].clone()).ok()
}

/// Release for the npu pack and the converter kit (they must match): GALAXY_QAIRT_VERSION, else the
/// installed runtime's, else the probe's best.
fn qairt_version() -> Option<String> {
    if let Ok(v) = std::env::var("GALAXY_QAIRT_VERSION") { return Some(v); }
    let installed: Option<String> = std::fs::read(paths::qnn_dir().join("qairt.json")).ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v["version"].as_str().map(str::to_string));
    installed.or_else(|| saved_probe().map(|p| p.version))
}

/// The release the npu pack installs: QAIRT 2.41.0.251128 is the last one with the Windows v66
/// stubs (2.42 dropped them). GALAXY_QAIRT_VERSION overrides it.
pub const QAIRT_NPU_VERSION: &str = "2.41.0.251128";

/// (path inside `qairt/<ver>/`, required) for the npu pack: the SNPE runtime, the QNN DSP backend
/// and Qualcomm's calculator test pair that `--npu-smoke` uses to see whether the DSP runs v66 code.
#[cfg(target_arch = "aarch64")]
const NPU_FILES: &[(&str, bool)] = &[
    ("lib/aarch64-windows-msvc/SNPE.dll", true),
    ("lib/aarch64-windows-msvc/SnpeDspV66Stub.dll", true),
    ("lib/hexagon-v66/unsigned/libSnpeDspV66Skel.so", true),
    ("lib/aarch64-windows-msvc/QnnDsp.dll", false),
    ("lib/aarch64-windows-msvc/QnnDspV66Stub.dll", false),
    ("lib/hexagon-v66/unsigned/libQnnDspV66Skel.so", false),
    ("lib/aarch64-windows-msvc/QnnDspV66CalculatorStub.dll", false),
    ("lib/hexagon-v66/unsigned/libCalculator_skel.so", false),
];

#[cfg(target_arch = "aarch64")]
fn install_npu(force_metered: bool) -> Result<(), String> {
    check_metered(force_metered)?;
    let ver = std::env::var("GALAXY_QAIRT_VERSION").unwrap_or_else(|_| QAIRT_NPU_VERSION.into());
    let url = qairt_url(&ver);
    let out = paths::qnn_dir();
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let mut rz = RangeZip::open(&url)?;
    // the SDK's own licence text goes next to the files (small top-level files with "licen" in the name)
    let licences: Vec<String> = rz.entries.iter().filter(|e| {
        let rest = e.0.split_once(&format!("{ver}/")).map(|x| x.1).unwrap_or("");
        !rest.is_empty() && !rest.contains('/') && rest.to_lowercase().contains("licen") && e.3 < 8 << 20
    }).map(|e| e.0.clone()).collect();
    emit(json!({ "t": "plan", "pack": "npu", "version": ver, "url": url, "files": NPU_FILES.iter().map(|f| f.0).collect::<Vec<_>>(), "licence_files": licences,
        "note": "Qualcomm ships the Hexagon v66 skels only in its 'unsigned' folder. GalaxyIndex.exe --npu-smoke tests whether this laptop's DSP runs them.",
        "licence": "Qualcomm AI Runtime SDK licence (Qualcomm Technologies). You accepted it by passing --accept-qualcomm-licence. The files are installed for this laptop only." }));
    let mut installed = Vec::new();
    for (want, required) in NPU_FILES {
        let name = Path::new(want).file_name().unwrap().to_string_lossy().to_string();
        let suffix = format!("{ver}/{want}");
        let Some(entry) = rz.entries.iter().find(|e| e.0.ends_with(&suffix)).cloned() else {
            if *required { return Err(format!("{want} is not in QAIRT {ver}")); }
            emit(json!({ "t": "skipped", "pack": "npu", "file": name, "why": "not in this release" }));
            continue;
        };
        let dest = out.join(&name);
        // already there and identical (size + CRC-32 from the zip directory): keep it
        if std::fs::metadata(&dest).map(|m| m.len()).ok() == Some(entry.3) && std::fs::read(&dest).map(|b| crc32(&b)).ok() == Some(entry.5) {
            emit(json!({ "t": "verified", "pack": "npu", "file": name, "bytes": entry.3, "how": "already installed (size + crc32)" }));
            installed.push(json!({ "file": name, "from": entry.0, "bytes": entry.3 }));
            continue;
        }
        let data = rz.extract_suffix(&suffix).map_err(|e| format!("{want}: {e}"))?;
        let ok = if name.ends_with(".dll") { data.starts_with(b"MZ") } else { data.starts_with(b"\x7fELF") };
        if !ok { return Err(format!("{name}: unexpected file contents")); }
        let tmp = out.join(format!("{name}.part"));
        std::fs::write(&tmp, &data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &dest).map_err(|e| format!("{name}: {e} (is Cosmos Index still running?)"))?;
        emit(json!({ "t": "verified", "pack": "npu", "file": name, "bytes": data.len(), "how": "zip-crc32+header" }));
        installed.push(json!({ "file": name, "from": entry.0, "bytes": data.len() }));
    }
    for l in &licences {
        if let Ok(d) = rz.extract_suffix(l) {
            let _ = std::fs::write(out.join(format!("QAIRT-{}", Path::new(l).file_name().unwrap().to_string_lossy())), d);
        }
    }
    std::fs::write(out.join("qairt.json"), serde_json::to_string_pretty(&json!({ "version": ver, "url": url, "files": installed,
        "skels": "hexagon-v66/unsigned (Qualcomm publishes no signed v66 skel)", "installed": crate::sys::now_unix() })).unwrap()).map_err(|e| e.to_string())?;
    emit(json!({ "t": "done", "pack": "npu", "version": ver, "files": installed.len(),
        "next": "GalaxyIndex.exe --npu-smoke (tests the DSP), then the converted clip_vision.dlc into models\\npu, then --bench" }));
    Ok(())
}

#[cfg(target_arch = "aarch64")]
/// `--probe-stubs [versions or zip URLs…]`: the laptop's FastRPC client (Samsung's 2020 libcdsprpc.dll)
/// lacks functions newer Qualcomm stubs import (remote_session_control, …). Walk QAIRT releases newest
/// first, fetch only their Windows DSP stub DLLs (range requests, a few hundred KB each), and check
/// which ones import nothing this libcdsprpc.dll is missing. Result: `qnn\\stub-probe.json`.
pub fn probe_stubs(versions: &[String]) -> Result<Option<String>, String> {
    let exports = crate::npu_smoke::cdsprpc_export_list();
    if exports.is_empty() { return Err("libcdsprpc.dll not found (no Qualcomm FastRPC driver?)".into()); }
    let list: Vec<String> = if versions.is_empty() { QAIRT_KNOWN.iter().map(|s| s.to_string()).collect() } else { versions.to_vec() };
    let tmp = paths::qnn_dir().join("_stubprobe");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    let mut best = None;
    for v in &list {
        let mut rz = match RangeZip::open(&qairt_url(v)) {
            Ok(z) => z,
            Err(e) => { emit(json!({ "t": "stubprobe", "version": v, "error": e })); rows.push(json!({ "version": v, "error": e })); continue; }
        };
        let stubs: Vec<String> = rz.entries.iter().map(|e| e.0.clone()).filter(|n| {
            let l = n.to_lowercase();
            l.contains("windows") && l.ends_with(".dll") && l.contains("stub") && (l.contains("dsp") || l.contains("v66"))
        }).collect();
        let mut files = Vec::new();
        let mut snpe_ok = false;
        for name in &stubs {
            let file = name.rsplit('/').next().unwrap_or(name).to_string();
            let r = rz.extract_suffix(name).and_then(|d| {
                let p = tmp.join(&file);
                std::fs::write(&p, &d).map_err(|e| e.to_string())?;
                let miss = crate::npu_smoke::unresolved_rpc_imports(&p, &exports).unwrap_or_default();
                let _ = std::fs::remove_file(&p);
                Ok(miss)
            });
            match r {
                Ok(miss) => {
                    if file.to_lowercase().contains("snpe") && file.to_lowercase().contains("v66") && miss.is_empty() { snpe_ok = true; }
                    files.push(json!({ "file": name, "missing_in_libcdsprpc": miss }));
                }
                Err(e) => files.push(json!({ "file": name, "error": e })),
            }
        }
        let row = json!({ "version": v, "stubs": files, "snpe_v66_stub_binds": snpe_ok });
        emit(json!({ "t": "stubprobe", "row": row }));
        rows.push(row);
        if snpe_ok { best = Some(v.clone()); break; }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    let out = json!({ "libcdsprpc_exports": exports, "probed": rows, "best": best, "t": crate::sys::now_unix() });
    std::fs::write(paths::qnn_dir().join("stub-probe.json"), serde_json::to_string_pretty(&out).unwrap()).map_err(|e| e.to_string())?;
    emit(json!({ "t": "done", "pack": "stubprobe", "best": best }));
    Ok(best)
}

/// Read single entries of a remote zip (central directory at the end, then one range per entry).
struct RangeZip { url: String, size: u64, entries: Vec<(String, u64, u64, u64, u16, u32, u32)> } // name, local hdr off, comp size, uncomp size, method, crc, external attrs

impl RangeZip {
    fn open(url: &str) -> Result<RangeZip, String> {
        let size = crate::net::remote_size(url)?;
        let tail_len = size.min(1 << 20);
        let tail = crate::net::get_range(url, size - tail_len, size - 1)?;
        let le16 = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let le32 = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let le64 = |b: &[u8], o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        let eocd = (0..tail.len().saturating_sub(21)).rev().find(|&i| le32(&tail, i) == 0x0605_4b50).ok_or("not a zip")?;
        let (mut cd_off, mut cd_size) = (le32(&tail, eocd + 16) as u64, le32(&tail, eocd + 12) as u64);
        // zip64 (the SDK is several GB)
        if cd_off == 0xFFFF_FFFF || cd_size == 0xFFFF_FFFF {
            let loc = (0..eocd).rev().find(|&i| le32(&tail, i) == 0x0706_4b50).ok_or("zip64 locator missing")?;
            let z64 = le64(&tail, loc + 8);
            let rec = if z64 >= size - tail_len { tail[(z64 - (size - tail_len)) as usize..].to_vec() } else { crate::net::get_range(url, z64, z64 + 55)? };
            cd_size = le64(&rec, 40);
            cd_off = le64(&rec, 48);
        }
        let cd = if cd_off >= size - tail_len { tail[(cd_off - (size - tail_len)) as usize..][..cd_size as usize].to_vec() } else { crate::net::get_range(url, cd_off, cd_off + cd_size - 1)? };
        let mut entries = Vec::new();
        let mut i = 0usize;
        while i + 46 <= cd.len() && le32(&cd, i) == 0x0201_4b50 {
            let method = le16(&cd, i + 10);
            let crc = le32(&cd, i + 16);
            let (mut csz, mut usz) = (le32(&cd, i + 20) as u64, le32(&cd, i + 24) as u64);
            let (nlen, elen, clen) = (le16(&cd, i + 28) as usize, le16(&cd, i + 30) as usize, le16(&cd, i + 32) as usize);
            let ext = le32(&cd, i + 38);
            let mut off = le32(&cd, i + 42) as u64;
            let name = String::from_utf8_lossy(&cd[i + 46..i + 46 + nlen]).to_string();
            // zip64 extra field: values present only for fields that are 0xFFFFFFFF, in this order
            let mut e = i + 46 + nlen;
            let eend = e + elen;
            while e + 4 <= eend {
                let (id, sz) = (le16(&cd, e), le16(&cd, e + 2) as usize);
                if id == 1 {
                    let mut p = e + 4;
                    if usz == 0xFFFF_FFFF { usz = le64(&cd, p); p += 8; }
                    if csz == 0xFFFF_FFFF { csz = le64(&cd, p); p += 8; }
                    if off == 0xFFFF_FFFF { off = le64(&cd, p); }
                }
                e += 4 + sz;
            }
            entries.push((name, off, csz, usz, method, crc, ext));
            i += 46 + nlen + elen + clen;
        }
        if entries.is_empty() { return Err("empty zip directory".into()); }
        Ok(RangeZip { url: url.into(), size, entries })
    }

    // used by the Snapdragon-only npu pack and stub probe
    #[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
    fn extract_suffix(&mut self, suffix: &str) -> Result<Vec<u8>, String> {
        let (_, off, csz, usz, method, crc, _) = self.entries.iter().find(|e| e.0.ends_with(suffix)).cloned().ok_or("not in the SDK zip")?;
        let lh = crate::net::get_range(&self.url, off, (off + 29).min(self.size - 1))?;
        let nlen = u16::from_le_bytes([lh[26], lh[27]]) as u64;
        let elen = u16::from_le_bytes([lh[28], lh[29]]) as u64;
        let start = off + 30 + nlen + elen;
        let comp = crate::net::get_range(&self.url, start, start + csz - 1)?;
        inflate(&comp, method, usz, crc)
    }

    /// Extract many entries with few requests: entries that lie close together in the zip are
    /// fetched as one range (≤ 64 MB) and split locally. `sink(name, data, unix_mode)`.
    fn extract_many(&self, picks: &[usize], mut sink: impl FnMut(&str, Vec<u8>, u32) -> Result<(), String>, mut progress: impl FnMut(u64)) -> Result<(), String> {
        let mut idx: Vec<usize> = picks.to_vec();
        idx.sort_by_key(|&i| self.entries[i].1);
        let mut k = 0;
        let mut fetched = 0u64;
        while k < idx.len() {
            let start = self.entries[idx[k]].1;
            let mut j = k;
            // header (30 + name + extra, ≤ 64 KiB more) + data of each entry in this run
            let end_of = |i: usize| self.entries[i].1 + 30 + 65_536 + self.entries[i].2;
            let mut end = end_of(idx[k]);
            while j + 1 < idx.len() {
                let n = idx[j + 1];
                if self.entries[n].1 > end + (1 << 20) || end_of(n) - start > 64 << 20 { break; }
                j += 1;
                end = end.max(end_of(n));
            }
            let end = end.min(self.size - 1);
            let buf = crate::net::get_range(&self.url, start, end)?;
            fetched += buf.len() as u64;
            progress(fetched);
            for &i in &idx[k..=j] {
                let (name, off, csz, usz, method, crc, ext) = &self.entries[i];
                let o = (off - start) as usize;
                let h = buf.get(o..o + 30).ok_or("short read")?;
                if u32::from_le_bytes(h[..4].try_into().unwrap()) != 0x0403_4b50 { return Err(format!("{name}: bad local header")); }
                let nlen = u16::from_le_bytes([h[26], h[27]]) as usize;
                let elen = u16::from_le_bytes([h[28], h[29]]) as usize;
                let d0 = o + 30 + nlen + elen;
                let comp = buf.get(d0..d0 + *csz as usize).ok_or("short read")?;
                let data = inflate(comp, *method, *usz, *crc).map_err(|e| format!("{name}: {e}"))?;
                sink(name, data, ext >> 16)?;
            }
            k = j + 1;
        }
        Ok(())
    }
}

fn inflate(comp: &[u8], method: u16, usz: u64, crc: u32) -> Result<Vec<u8>, String> {
    let data = match method {
        0 => comp.to_vec(),
        8 => {
            use std::io::Read;
            let mut out = Vec::with_capacity(usz as usize);
            flate2::read::DeflateDecoder::new(comp).read_to_end(&mut out).map_err(|e| e.to_string())?;
            out
        }
        m => return Err(format!("unsupported zip method {m}")),
    };
    if data.len() as u64 != usz || crc32(&data) != crc { return Err("damaged (CRC mismatch)".into()); }
    Ok(data)
}

// ---------------------------------------------------------------------------------------------
// `--fetch-converter`: the laptop can reach Qualcomm and Hugging Face, the (x86-64 Linux) build
// machine that converts the model can't. So the laptop fetches exactly what the conversion needs and
// packs it in ≤ 400 MB files that can be copied over:
//   qairt-x86_64-linux-<n>.tar.gz   SDK files for snpe-onnx-to-dlc / qairt-converter / snpe-dlc-quantize
//   vision_model.onnx               the CLIP image encoder (same as the onnx pack)
//   calibration.tar                 100 of the user's Gallery thumbnails as CLIP inputs (raw f32, NCHW)
//   manifest.json                   versions, file list, SHA-256 of every output file

/// Which SDK entries the x86-64 Linux converter + quantizer need (Python package, tools, host
/// libraries); hardware backends/simulators and docs/examples are left out.
fn converter_entry(name: &str) -> bool {
    if name.ends_with('/') { return false; }
    let keep = name.contains("/bin/x86_64-linux-clang/") || name.contains("/lib/x86_64-linux-clang/") || name.contains("/lib/python/")
        || name.ends_with("/bin/envsetup.sh") || name.ends_with("/bin/check-python-dependency") || name.ends_with("/bin/check-linux-dependency.sh");
    let file = name.rsplit('/').next().unwrap_or("");
    let skip = ["libQnnHtp", "libQnnLpai", "libQnnHta", "libQnnDsp", "libQnnGpu", "libSnpeHtp", "libSnpeDsp", "libQnnGenAi", "libGenie"]
        .iter().any(|p| file.starts_with(p)) || name.ends_with(".a") || name.contains("/examples/") || name.contains("/docs/");
    keep && !skip
}

const PART_LIMIT: u64 = 350 << 20; // uncompressed bytes per tar.gz part (compressed parts stay < 400 MB)

pub fn fetch_converter(out: &Path, force_metered: bool) -> Result<(), String> {
    check_metered(force_metered)?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    // same release as the installed DSP runtime (the DLC must match the runtime)
    let ver = qairt_version().unwrap_or_else(|| QAIRT_NPU_VERSION.into());
    let url = qairt_url(&ver);
    let rz = RangeZip::open(&url)?;
    let picks: Vec<usize> = (0..rz.entries.len()).filter(|&i| converter_entry(&rz.entries[i].0)).collect();
    if picks.is_empty() { return Err("the SDK zip has no x86_64-linux converter files".into()); }
    let csz: u64 = picks.iter().map(|&i| rz.entries[i].2).sum();
    let usz: u64 = picks.iter().map(|&i| rz.entries[i].3).sum();
    emit(json!({ "t": "plan", "pack": "converter", "qairt": ver, "url": url, "files": picks.len(), "download_mb": csz / 1_000_000, "unpacked_mb": usz / 1_000_000,
        "licence": "Qualcomm AI Runtime SDK licence; for converting Cosmos Index's model for this laptop only." }));
    // tar.gz parts
    let mut part_no = 0u32;
    let mut part_bytes = 0u64;
    let mut parts: Vec<PathBuf> = Vec::new();
    let mut tw: Option<tar::Builder<flate2::write::GzEncoder<std::fs::File>>> = None;
    let mut list = Vec::new();
    rz.extract_many(&picks, |name, data, mode| {
        if tw.is_none() || part_bytes + data.len() as u64 > PART_LIMIT {
            if let Some(t) = tw.take() { t.into_inner().and_then(|g| g.finish()).map_err(|e| e.to_string())?; }
            part_no += 1;
            part_bytes = 0;
            let p = out.join(format!("qairt-x86_64-linux-{part_no}.tar.gz"));
            let f = std::fs::File::create(&p).map_err(|e| e.to_string())?;
            parts.push(p);
            tw = Some(tar::Builder::new(flate2::write::GzEncoder::new(f, flate2::Compression::fast())));
        }
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        let exec = name.contains("/bin/") || name.ends_with(".so") || name.contains(".so.");
        h.set_mode(if mode & 0o777 != 0 { mode & 0o777 } else if exec { 0o755 } else { 0o644 });
        h.set_mtime(0);
        h.set_cksum();
        tw.as_mut().unwrap().append_data(&mut h, name, &data[..]).map_err(|e| e.to_string())?;
        part_bytes += data.len() as u64;
        list.push(json!({ "name": name, "size": data.len() }));
        Ok(())
    }, |done| emit(json!({ "t": "progress", "pack": "converter", "file": "QAIRT SDK (selected files)", "done": done, "total": csz })))?;
    if let Some(t) = tw.take() { t.into_inner().and_then(|g| g.finish()).map_err(|e| e.to_string())?; }
    // the model to convert
    let onnx_dst = out.join("vision_model.onnx");
    let onnx_src = paths::pack_dir("onnx").join("vision_model.onnx");
    if onnx_src.exists() {
        std::fs::copy(&onnx_src, &onnx_dst).map_err(|e| e.to_string())?;
    } else {
        let r = &pack("onnx").unwrap().files[0];
        let (p, _) = fetch(r, out, "converter")?;
        std::fs::rename(&p, &onnx_dst).map_err(|e| e.to_string())?;
    }
    // calibration inputs from the user's own photos (they stay on the PC; nothing is uploaded)
    let calib_dir = out.join("calibration");
    let n = crate::indexer::export_calibration(&calib_dir, 100, false).unwrap_or(0);
    let mut calib = None;
    if n > 0 {
        let p = out.join("calibration.tar");
        let f = std::fs::File::create(&p).map_err(|e| e.to_string())?;
        let mut t = tar::Builder::new(f);
        t.append_dir_all("calibration", &calib_dir).map_err(|e| e.to_string())?;
        t.into_inner().map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&calib_dir);
        calib = Some(p);
    }
    let mut files = Vec::new();
    for p in parts.iter().chain(Some(&onnx_dst)).chain(calib.as_ref()) {
        files.push(json!({ "file": p.file_name().unwrap().to_string_lossy(), "bytes": std::fs::metadata(p).map(|m| m.len()).unwrap_or(0), "sha256": sha256_file(p)? }));
    }
    let manifest = json!({ "qairt_version": ver, "url": url, "created": crate::sys::now_unix(), "calibration_images": n,
        "calibration_layout": "float32 NCHW 1x3x224x224, CLIP-normalized", "files": files, "sdk_entries": list });
    std::fs::write(out.join("manifest.json"), serde_json::to_string_pretty(&manifest).unwrap()).map_err(|e| e.to_string())?;
    emit(json!({ "t": "done", "pack": "converter", "dir": out, "files": manifest["files"] }));
    Ok(())
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 { c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; }
        *t = c;
    }
    let mut c = 0xFFFF_FFFFu32;
    for &b in data { c = table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8); }
    !c
}
