//! Content packs: free, openly licensed add-ons downloaded on demand.
//!
//! GL Transitions (gl-transitions.com, MIT): the npm package is fetched straight from the npm
//! registry, its WGSL shaders are converted to HLSL and compiled for this GPU one by one (each is
//! validated; any that don't compile are left out), then the library picks them up.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use egui::{RichText, vec2};

use crate::app::App;
use crate::ui::{accent, accent_text, bg, bold, MUTED, TEXT};

#[derive(Clone, Debug, Default)]
pub enum Status {
    #[default]
    Idle,
    Working { step: String, done: usize, total: usize },
    Done { installed: usize, skipped: usize, version: String },
    Failed(String),
}

static STATE: Mutex<Status> = Mutex::new(Status::Idle);

fn set(s: Status) { if let Ok(mut g) = STATE.lock() { *g = s; } }
fn get() -> Status { STATE.lock().map(|g| g.clone()).unwrap_or_default() }

fn download(url: &str, to: &Path) -> Result<(), String> {
    use windows::Win32::System::Com::Urlmon::URLDownloadToFileW;
    use windows::core::HSTRING;
    let _ = std::fs::remove_file(to);
    unsafe { URLDownloadToFileW(None, &HSTRING::from(url), &HSTRING::from(to.as_os_str()), 0, None) }
        .map_err(|e| format!("download failed: {} ({url})", e.message()))
}

/// Installed pack version (from version.txt), if any.
pub fn installed_version() -> Option<String> {
    std::fs::read_to_string(galaxy_transitions::pack_dir().join("version.txt")).ok().map(|s| s.trim().to_string())
}

fn install() -> Result<(usize, usize, String), String> {
    let dir = galaxy_transitions::pack_dir();
    let tmp = dir.with_file_name("gl-transitions.download");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    set(Status::Working { step: "Looking up the latest version…".into(), done: 0, total: 0 });
    let latest = tmp.join("latest.json");
    download("https://registry.npmjs.org/gl-transitions/latest", &latest)?;
    let info: serde_json::Value = serde_json::from_slice(&std::fs::read(&latest).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let version = info["version"].as_str().unwrap_or("?").to_string();
    let tarball = info["dist"]["tarball"].as_str().ok_or("no tarball in the registry answer")?.to_string();

    set(Status::Working { step: format!("Downloading version {version} (about 5 MB)…"), done: 0, total: 0 });
    let tgz = tmp.join("pack.tgz");
    download(&tarball, &tgz)?;

    set(Status::Working { step: "Unpacking…".into(), done: 0, total: 0 });
    let staging = tmp.join("pack");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(staging.join("wgsl")).map_err(|e| e.to_string())?;
    let f = std::fs::File::open(&tgz).map_err(|e| e.to_string())?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(f));
    let (mut catalog, mut layouts) = (Vec::new(), Vec::new());
    for entry in ar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
        let mut buf = Vec::new();
        match path.as_str() {
            "package/gl-transitions.json" => { entry.read_to_end(&mut catalog).map_err(|e| e.to_string())?; }
            "package/layouts.json" => { entry.read_to_end(&mut layouts).map_err(|e| e.to_string())?; }
            "package/LICENSE" => { entry.read_to_end(&mut buf).map_err(|e| e.to_string())?; let _ = std::fs::write(staging.join("LICENSE"), &buf); }
            p if p.starts_with("package/wgsl/") && p.ends_with(".wgsl") => {
                // file name only (never trust paths inside an archive)
                let name = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-') {
                    entry.read_to_end(&mut buf).map_err(|e| e.to_string())?;
                    std::fs::write(staging.join("wgsl").join(name), &buf).map_err(|e| e.to_string())?;
                }
            }
            _ => {}
        }
    }
    let catalog: Vec<serde_json::Value> = serde_json::from_slice(&catalog).map_err(|e| format!("catalog: {e}"))?;
    let layouts: serde_json::Value = serde_json::from_slice(&layouts).map_err(|e| format!("layouts: {e}"))?;

    // convert + compile each transition; keep the ones that work on this GPU's compiler
    let total = catalog.len();
    let mut metas = Vec::new();
    let mut skipped = 0;
    for (i, t) in catalog.iter().enumerate() {
        let name = t["name"].as_str().unwrap_or("").to_string();
        set(Status::Working { step: format!("Converting for your graphics: {}", galaxy_transitions::pretty(&name)), done: i, total });
        let wgsl = staging.join("wgsl").join(format!("{name}.wgsl"));
        let has_textures = t["textures"].as_array().is_some_and(|a| !a.is_empty());
        if !galaxy_transitions::safe_name(&name) || has_textures || !wgsl.exists() { skipped += 1; continue; }
        let mut params = serde_json::Map::new();
        if let Some(p) = t["params"].as_object() {
            for (k, v) in p { params.insert(k.clone(), serde_json::json!({ "type": v["type"], "default": v["default"] })); }
        }
        let meta = serde_json::json!({
            "name": name, "author": t["author"], "license": t["license"], "description": t["description"],
            "tags": t["tags"], "params": params, "uniforms": layouts[&name]["uniforms"],
        });
        let Ok(m) = serde_json::from_value::<galaxy_transitions::Meta>(meta.clone()) else { skipped += 1; continue };
        let entry = galaxy_transitions::Entry { meta: m, source: galaxy_transitions::Source::File(wgsl.clone()), builtin: false };
        match galaxy_transitions::bytecode(&entry) {
            Ok(_) => metas.push(meta),
            Err(e) => { skipped += 1; crate::media::log(&format!("pack: {name} skipped: {e}")); }
        }
    }
    std::fs::write(staging.join("meta.json"), serde_json::to_vec(&metas).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::write(staging.join("version.txt"), &version).map_err(|e| e.to_string())?;

    // swap in atomically-ish: old pack out, new pack in
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&staging, &dir).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&tmp);
    galaxy_transitions::reload();
    Ok((metas.len(), skipped, version))
}

fn start_install() {
    if matches!(get(), Status::Working { .. }) { return; }
    set(Status::Working { step: "Starting…".into(), done: 0, total: 0 });
    std::thread::Builder::new().name("pack-install".into()).spawn(|| {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            crate::power::background_thread();
        }
        match install() {
            Ok((installed, skipped, version)) => set(Status::Done { installed, skipped, version }),
            Err(e) => set(Status::Failed(e)),
        }
    }).ok();
}

fn remove() -> Result<(), String> {
    let d: PathBuf = galaxy_transitions::pack_dir();
    if d.exists() { std::fs::remove_dir_all(&d).map_err(|e| e.to_string())?; }
    galaxy_transitions::reload();
    Ok(())
}

pub fn ui(ui: &mut egui::Ui, _app: &mut App) {
    let st = get();
    if matches!(st, Status::Working { .. }) { ui.ctx().request_repaint_after(std::time::Duration::from_millis(150)); }
    let (nb, np) = galaxy_transitions::count();
    egui::Frame::new().fill(bg(3)).corner_radius(crate::ui::R_GROUP).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(bold("GL Transitions", 16.0));
            ui.label(RichText::new("MIT licence · gl-transitions.com").color(MUTED).size(12.0));
        });
        ui.label(RichText::new("About 480 community transitions (cube, doorway, page curl, glitch, ink, film burn…). Downloaded from the npm registry (~5 MB), converted to Direct3D shaders and tested on this GPU. They appear in Library → Transitions.").color(TEXT).size(13.0));
        ui.add_space(6.0);
        match installed_version() {
            Some(v) => ui.label(RichText::new(format!("Installed: version {v} · {np} transitions (+{nb} built in)")).color(accent_text()).size(12.5)),
            None => ui.label(RichText::new(format!("Not installed · {nb} transitions are built in")).color(MUTED).size(12.5)),
        };
        ui.add_space(6.0);
        match &st {
            Status::Working { step, done, total } => {
                ui.label(RichText::new(step).size(12.5));
                let f = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(f).fill(accent()).desired_width(ui.available_width()).text(if *total > 0 { format!("{done} / {total}") } else { String::new() }));
            }
            Status::Done { installed, skipped, version } => {
                ui.label(RichText::new(format!("Installed version {version}: {installed} transitions ready{}.", if *skipped > 0 { format!(" ({skipped} need features this GPU path doesn't support and were left out)") } else { String::new() })).color(accent_text()).size(12.5));
            }
            Status::Failed(e) => { ui.label(RichText::new(format!("Couldn't install: {e}")).color(crate::ui::DANGER).size(12.5)); }
            Status::Idle => {}
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let busy = matches!(st, Status::Working { .. });
            let label = if installed_version().is_some() { "Update" } else { "Download and install" };
            if ui.add_enabled(!busy, egui::Button::new(RichText::new(label).color(crate::ui::pal().on_accent)).fill(accent()).min_size(vec2(170.0, 30.0))).clicked() { start_install(); }
            if installed_version().is_some() && ui.add_enabled(!busy, egui::Button::new("Remove")).clicked() {
                match remove() { Ok(()) => set(Status::Idle), Err(e) => set(Status::Failed(e)) }
            }
            if ui.button("Open pack folder").clicked() {
                let d = galaxy_transitions::pack_dir();
                let _ = std::fs::create_dir_all(&d);
                let _ = std::process::Command::new("explorer").arg(d).spawn();
            }
        });
    });
    ui.add_space(10.0);
    egui::Frame::new().fill(bg(3)).corner_radius(crate::ui::R_GROUP).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(bold("More packs", 15.0));
        ui.label(RichText::new("LUT colour grades and title templates are planned as packs too.").color(MUTED).size(12.5));
    });
}
