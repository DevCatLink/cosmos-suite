//! CLIP image encoder on the Hexagon 690 DSP (or Adreno GPU / CPU) through Qualcomm SNPE.
//!
//! Why SNPE: Qualcomm's newer QNN/QAIRT "HTP" backend (and ONNX Runtime's QNN EP built on it) only
//! supports Hexagon v68+. The Galaxy Book S's SC8180X has a v66 DSP, which only SNPE's DSP runtime
//! drives on Windows (Qualcomm still lists "Snapdragon 8cx Gen 2 (SC8180X) … V66" for SNPE on
//! aarch64-windows-msvc; Gen 1 and Gen 2 are the same SC8180X silicon).
//!
//! Files (the user installs them; see HOW TO USE.md, nothing Qualcomm ships with Cosmos Index):
//! - `Index\qnn\SNPE.dll`, `SnpeDspV66Stub.dll`, `libSnpeDspV66Skel.so` (+ the QNN DSP backend and
//!   the calculator test pair for `--npu-smoke`), pulled by `--install-models npu` out of the public
//!   QAIRT 2.41.0.251128 zip (the last release with a Windows v66 stub). Qualcomm ships the v66 skel
//!   only in `hexagon-v66/unsigned/`; `--npu-smoke` tests whether this DSP runs it.
//! - `Index\models\npu\clip_vision.dlc`: the vision_model.onnx of the onnx pack converted with
//!   `snpe-onnx-to-dlc` (optionally quantized with `snpe-dlc-quantize` on calibration images from
//!   `GalaxyIndex.exe --export-calibration`).
//!
//! The SNPE C API is called through function pointers looked up at run time, so the exe has no
//! link-time dependency on Qualcomm code.

use std::ffi::{CStr, CString, c_char, c_int, c_void};

use super::{CLIP_DIM, ImageEncoder};

type H = *mut c_void;

const RUNTIME_CPU: c_int = 0;
const RUNTIME_GPU: c_int = 1;
const RUNTIME_DSP: c_int = 2;
/// AIP = HTA (Hexagon Tensor Accelerator) + HVX; needs a DLC prepared with an HTA section.
const RUNTIME_AIP: c_int = 5;
const PROFILE_SUSTAINED_HIGH_PERFORMANCE: c_int = 4;

macro_rules! api {
    ($($name:ident : fn($($a:ty),*) -> $r:ty;)*) => {
        #[allow(non_snake_case)]
        struct Api { $($name: unsafe extern "C" fn($($a),*) -> $r,)* }
        impl Api {
            fn load(m: windows::Win32::Foundation::HMODULE) -> Result<Api, String> {
                Ok(Api { $($name: unsafe {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn($($a),*) -> $r>(
                        crate::sys::proc_address(m, stringify!($name)).ok_or(concat!("SNPE.dll has no ", stringify!($name)))?)
                },)* })
            }
        }
    };
}

api! {
    Snpe_Util_IsRuntimeAvailable: fn(c_int) -> c_int;
    Snpe_ErrorHandling_GetLastErrorString: fn() -> *const c_char;
    Snpe_DlContainer_Open: fn(*const c_char) -> H;
    Snpe_RuntimeList_Create: fn() -> H;
    Snpe_RuntimeList_Add: fn(H, c_int) -> c_int;
    Snpe_SNPEBuilder_Create: fn(H) -> H;
    Snpe_SNPEBuilder_SetRuntimeProcessorOrder: fn(H, H) -> c_int;
    Snpe_SNPEBuilder_SetPerformanceProfile: fn(H, c_int) -> c_int;
    Snpe_SNPEBuilder_Build: fn(H) -> H;
    Snpe_SNPEBuilder_Delete: fn(H) -> c_int;
    Snpe_SNPE_GetInputTensorNames: fn(H) -> H;
    Snpe_SNPE_GetInputDimensions: fn(H, *const c_char) -> H;
    Snpe_SNPE_ExecuteITensors: fn(H, H, H) -> c_int;
    Snpe_StringList_Size: fn(H) -> usize;
    Snpe_StringList_At: fn(H, usize) -> *const c_char;
    Snpe_TensorShape_Rank: fn(H) -> usize;
    Snpe_TensorShape_At: fn(H, usize) -> usize;
    Snpe_Util_CreateITensor: fn(H) -> H;
    Snpe_ITensor_GetData: fn(H) -> *mut c_void;
    Snpe_ITensor_GetSize: fn(H) -> usize;
    Snpe_TensorMap_Create: fn() -> H;
    Snpe_TensorMap_Add: fn(H, *const c_char, H) -> ();
    Snpe_TensorMap_GetTensorNames: fn(H) -> H;
    Snpe_TensorMap_GetTensor_Ref: fn(H, *const c_char) -> H;
    Snpe_TensorMap_Delete: fn(H) -> c_int;
}

/// Which DSP protection domain to ask SNPE for. Qualcomm ships the v66 skel only unsigned, so it
/// can only run in an unsigned PD unless the DSP image accepts it in a signed one;
/// `--npu-smoke` finds out which (saved in npu-smoke.json).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pd { Unsigned, Signed }

/// Set SNPE's platform option `unsignedPD:ON|OFF` through the optional PlatformConfig API.
unsafe fn request_pd(m: windows::Win32::Foundation::HMODULE, builder: H, pd: Pd) -> String {
    type Create = unsafe extern "C" fn() -> H;
    type SetOpts = unsafe extern "C" fn(H, *const c_char) -> c_int;
    type SetCfg = unsafe extern "C" fn(H, H) -> c_int;
    let (Some(c), Some(o), Some(s)) = (crate::sys::proc_address(m, "Snpe_PlatformConfig_Create"),
        crate::sys::proc_address(m, "Snpe_PlatformConfig_SetPlatformOptions"), crate::sys::proc_address(m, "Snpe_SNPEBuilder_SetPlatformConfig")) else {
        return "platform config API missing; SNPE default PD".into();
    };
    let opt = if pd == Pd::Unsigned { "unsignedPD:ON" } else { "unsignedPD:OFF" };
    unsafe {
        let (c, o, s): (Create, SetOpts, SetCfg) = (std::mem::transmute(c), std::mem::transmute(o), std::mem::transmute(s));
        let cfg = c();
        let copt = CString::new(opt).unwrap();
        let ok = o(cfg, copt.as_ptr());
        let set = s(builder, cfg);
        format!("platform options {opt} accepted={} applied={}", ok != 0, set == 0)
    }
}

/// PD order to try: the one the smoke test proved first, else unsigned (the only skel there is).
fn pd_order() -> Vec<Pd> {
    match crate::npu_smoke::saved_result() {
        Some((true, Some(p))) if p == "signed" => vec![Pd::Signed, Pd::Unsigned],
        _ => vec![Pd::Unsigned, Pd::Signed],
    }
}

/// `--npu-smoke` with a DLC: build on `backend` in `pd`, run 5 images, report timing.
pub fn smoke_build(backend: &str, pd: Pd) -> Result<serde_json::Value, String> {
    let t = std::time::Instant::now();
    let mut s = SnpeClip::load_pd(backend, pd)?;
    let load_ms = t.elapsed().as_millis() as u64;
    let img = vec![0.0f32; 3 * 224 * 224];
    s.embed(&img, 1)?;
    let t = std::time::Instant::now();
    for _ in 0..5 { s.embed(&img, 1)?; }
    Ok(serde_json::json!({ "backend": backend, "pd": format!("{pd:?}"), "load_ms": load_ms, "ms_per_image": t.elapsed().as_secs_f64() * 1000.0 / 5.0, "info": info() }))
}

static INFO: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Which FastRPC library and skel path the DSP backend used (for bench.json and worker.log).
pub fn info() -> Option<String> { INFO.get().cloned() }

/// The compute-DSP FastRPC client library ships with Qualcomm's driver package
/// (`qcadsprpc8180.inf_arm64_*` on the Galaxy Book S) in the DriverStore, which is not on the DLL
/// search path. Find it (read-only listing, nothing in the DriverStore is changed).
pub fn find_cdsprpc() -> Option<std::path::PathBuf> {
    let root = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32").join("DriverStore").join("FileRepository");
    let mut cands: Vec<std::path::PathBuf> = std::fs::read_dir(&root).ok()?.flatten()
        .map(|e| e.path()).filter(|p| p.join("libcdsprpc.dll").exists()).collect();
    // prefer the FastRPC driver's own package (qcadsprpc*), the SC8180X one first; newest folder wins ties
    let rank = |p: &std::path::PathBuf| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        (!n.starts_with("qcadsprpc"), !n.contains("8180"), std::cmp::Reverse(std::fs::metadata(p.join("libcdsprpc.dll")).and_then(|m| m.modified()).ok()))
    };
    cands.sort_by_key(rank);
    cands.into_iter().next().map(|d| d.join("libcdsprpc.dll"))
}

/// Load libcdsprpc.dll by full path (so SNPE's stub binds to it), put the qnn folder and the
/// driver folder on the DLL path, and point FastRPC at our skel: ADSP_LIBRARY_PATH (and
/// DSP_LIBRARY_PATH) = "<qnn dir>;" (';'-separated, FastRPC convention).
fn prepare_fastrpc(qnn: &std::path::Path) -> String {
    let sys = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("libcdsprpc.dll");
    let rpc = if sys.exists() { Some(sys) } else { find_cdsprpc() };
    let (adsp, shell) = crate::npu_smoke::fastrpc_env(qnn, true);
    let mut path_dirs = vec![qnn.display().to_string()];
    let loaded = match &rpc {
        Some(p) => {
            path_dirs.push(p.parent().unwrap().display().to_string());
            crate::sys::load_library(p).is_some()
        }
        None => false,
    };
    path_dirs.push(std::env::var("PATH").unwrap_or_default());
    // SAFETY: done once, before SNPE starts any thread.
    unsafe {
        std::env::set_var("ADSP_LIBRARY_PATH", &adsp);
        std::env::set_var("DSP_LIBRARY_PATH", &adsp);
        if let Some(sh) = &shell { std::env::set_var("SHELL_SO_PATH", sh); }
        std::env::set_var("PATH", path_dirs.join(";"));
        let _ = windows::Win32::System::LibraryLoader::SetDllDirectoryW(&windows::core::HSTRING::from(qnn.as_os_str()));
    }
    format!("libcdsprpc = {} ({}), ADSP_LIBRARY_PATH = {adsp}, SHELL_SO_PATH = {shell:?}",
        rpc.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "NOT FOUND".into()),
        if loaded { "loaded" } else { "not loaded" })
}

pub fn dlc() -> std::path::PathBuf { crate::paths::pack_dir("npu").join("clip_vision.dlc") }

/// (runtime files present, DLC present)
pub fn files_present() -> (bool, bool) { (crate::paths::qnn_dir().join("SNPE.dll").exists(), dlc().exists()) }

pub struct SnpeClip {
    api: Api,
    snpe: H,
    input_name: CString,
    input: H,
    in_map: H,
    nhwc: bool,
    backend: String,
}

// SNPE handles are used from one thread at a time (the worker's inference thread).
unsafe impl Send for SnpeClip {}

impl SnpeClip {
    /// Load on `backend`, trying the PD modes in the order the smoke test suggests.
    pub fn load(backend: &str) -> Result<SnpeClip, String> {
        let mut errs = Vec::new();
        for pd in pd_order() {
            match Self::load_pd(backend, pd) { Ok(s) => return Ok(s), Err(e) => errs.push(e) }
            if backend != "snpe-dsp" && backend != "snpe-aip" { break; }
        }
        Err(errs.join(" / "))
    }

    pub fn load_pd(backend: &str, pd: Pd) -> Result<SnpeClip, String> {
        let (rt, model) = files_present();
        if !rt { return Err("SNPE runtime not installed (GalaxyIndex.exe --install-models npu --accept-qualcomm-licence)".into()); }
        if !model { return Err(format!("{} missing (convert the ONNX model, see HOW TO USE.md)", dlc().display())); }
        let dir = crate::paths::qnn_dir();
        let info = prepare_fastrpc(&dir);
        crate::sys::log(&format!("snpe: {info}"));
        let _ = INFO.set(info);
        let m = crate::sys::load_library(&dir.join("SNPE.dll")).ok_or("SNPE.dll didn't load (missing Visual C++ runtime for ARM64?)")?;
        let api = Api::load(m)?;
        let runtime = match backend { "snpe-dsp" => RUNTIME_DSP, "snpe-aip" => RUNTIME_AIP, "snpe-gpu" => RUNTIME_GPU, _ => RUNTIME_CPU };
        unsafe {
            let last = || { let p = (api.Snpe_ErrorHandling_GetLastErrorString)(); if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() } };
            if (api.Snpe_Util_IsRuntimeAvailable)(runtime) == 0 {
                return Err(match runtime {
                    RUNTIME_DSP | RUNTIME_AIP => format!("SNPE says the {backend} runtime is unavailable ({}); GalaxyIndex.exe --npu-smoke shows why", last()),
                    _ => format!("SNPE runtime {backend} unavailable"),
                });
            }
            let path = CString::new(dlc().to_string_lossy().as_bytes()).unwrap();
            let c = (api.Snpe_DlContainer_Open)(path.as_ptr());
            if c.is_null() { return Err(format!("couldn't open the DLC: {}", last())); }
            let list = (api.Snpe_RuntimeList_Create)();
            (api.Snpe_RuntimeList_Add)(list, runtime);
            let b = (api.Snpe_SNPEBuilder_Create)(c);
            (api.Snpe_SNPEBuilder_SetRuntimeProcessorOrder)(b, list);
            (api.Snpe_SNPEBuilder_SetPerformanceProfile)(b, PROFILE_SUSTAINED_HIGH_PERFORMANCE);
            let pd = if runtime == RUNTIME_DSP || runtime == RUNTIME_AIP { request_pd(m, b, pd) } else { "n/a".into() };
            crate::sys::log(&format!("snpe: {pd}"));
            let snpe = (api.Snpe_SNPEBuilder_Build)(b);
            (api.Snpe_SNPEBuilder_Delete)(b);
            if snpe.is_null() {
                let why = last();
                crate::sys::log(&format!("snpe: build on {backend} failed: {why}"));
                return Err(format!("SNPE couldn't build the network on {backend}: {} [{pd}]",
                    if why.is_empty() { "no error text (skel rejected by the DSP?)".to_string() } else { why }));
            }
            let names = (api.Snpe_SNPE_GetInputTensorNames)(snpe);
            if names.is_null() || (api.Snpe_StringList_Size)(names) == 0 { return Err("DLC has no input".into()); }
            let input_name = CStr::from_ptr((api.Snpe_StringList_At)(names, 0)).to_owned();
            let shape = (api.Snpe_SNPE_GetInputDimensions)(snpe, input_name.as_ptr());
            let dims: Vec<usize> = (0..(api.Snpe_TensorShape_Rank)(shape)).map(|i| (api.Snpe_TensorShape_At)(shape, i)).collect();
            let nhwc = match dims.as_slice() {
                [1, 224, 224, 3] => true,
                [1, 3, 224, 224] => false,
                d => return Err(format!("DLC input must be 1x224x224x3 or 1x3x224x224, is {d:?}")),
            };
            let input = (api.Snpe_Util_CreateITensor)(shape);
            if input.is_null() || (api.Snpe_ITensor_GetSize)(input) != 3 * 224 * 224 { return Err("couldn't create the input tensor".into()); }
            let in_map = (api.Snpe_TensorMap_Create)();
            (api.Snpe_TensorMap_Add)(in_map, input_name.as_ptr(), input);
            Ok(SnpeClip { api, snpe, input_name, input, in_map, nhwc, backend: backend.into() })
        }
    }
}

impl ImageEncoder for SnpeClip {
    fn name(&self) -> String { self.backend.clone() }
    fn batch(&self) -> usize { 1 }

    fn embed(&mut self, chw: &[f32], n: usize) -> Result<Vec<f32>, String> {
        let a = &self.api;
        let per = 3 * 224 * 224;
        let mut out = Vec::with_capacity(n * CLIP_DIM);
        for i in 0..n {
            let img = &chw[i * per..(i + 1) * per];
            let data = if self.nhwc { crate::imaging::chw_to_hwc(img) } else { img.to_vec() };
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr(), (a.Snpe_ITensor_GetData)(self.input) as *mut f32, per);
                let out_map = (a.Snpe_TensorMap_Create)();
                let ok = (a.Snpe_SNPE_ExecuteITensors)(self.snpe, self.in_map, out_map) == 0;
                let res = (|| {
                    if !ok { return Err("SNPE execute failed".to_string()); }
                    let names = (a.Snpe_TensorMap_GetTensorNames)(out_map);
                    // the projected embedding is the 512-wide output (the export also has last_hidden_state)
                    for j in 0..(a.Snpe_StringList_Size)(names) {
                        let t = (a.Snpe_TensorMap_GetTensor_Ref)(out_map, (a.Snpe_StringList_At)(names, j));
                        if (a.Snpe_ITensor_GetSize)(t) == CLIP_DIM {
                            return Ok(std::slice::from_raw_parts((a.Snpe_ITensor_GetData)(t) as *const f32, CLIP_DIM).to_vec());
                        }
                    }
                    Err("DLC has no 512-wide output (convert with image_embeds as output)".into())
                })();
                (a.Snpe_TensorMap_Delete)(out_map);
                out.extend(res?);
            }
        }
        let _ = &self.input_name;
        super::l2_normalize(&mut out, CLIP_DIM);
        Ok(out)
    }
}
