//! Other programs: winget's own list from the old laptop, installed again on the new one.

use std::path::PathBuf;
use std::time::Duration;
use crate::model::*;
use crate::sys;

/// Parts of Windows and runtimes other installers bring along.
const SKIP: &[&str] = &["Microsoft.VCRedist", "Microsoft.VCLibs", "Microsoft.UI.Xaml", "Microsoft.WindowsAppRuntime", "Microsoft.EdgeWebView2", "Microsoft.Edge", "Microsoft.OneDrive", "Microsoft.AppInstaller",
    "Microsoft.DotNet", "Microsoft.Teams", "Microsoft.WindowsTerminal", "Microsoft.DevHome", "Microsoft.Office", "Microsoft.UpdateHealthTools"];

/// By full path: a broken PATH entry on the old laptop hides it from programs. It is an app alias, so no `is_file`.
fn winget() -> Option<PathBuf> {
    let p = sys::env_dir("LOCALAPPDATA").join(r"Microsoft\WindowsApps\winget.exe");
    std::fs::symlink_metadata(&p).is_ok().then_some(p)
}

pub fn list() -> Vec<Program> {
    let Some(w) = winget() else { return vec![] };
    let f = std::env::temp_dir().join(format!("galaxy-move-{}.json", std::process::id()));
    sys::run(&w, &["export", "-o", &f.display().to_string(), "--accept-source-agreements", "--disable-interactivity"], Duration::from_secs(180));
    let v = std::fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let _ = std::fs::remove_file(&f);
    v.map(|v| parse(&v)).unwrap_or_default()
}

fn parse(v: &serde_json::Value) -> Vec<Program> {
    let mut out = vec![];
    for s in v["Sources"].as_array().into_iter().flatten() {
        let source = s["SourceDetails"]["Name"].as_str().unwrap_or("winget").to_string();
        if !matches!(source.as_str(), "winget" | "msstore") { continue; }
        for p in s["Packages"].as_array().into_iter().flatten() {
            let Some(id) = p["PackageIdentifier"].as_str() else { continue };
            if !SKIP.iter().any(|s| id == *s || id.starts_with(&format!("{s}."))) { out.push(Program { id: id.into(), source: source.clone() }); }
        }
    }
    out.sort_by_key(|p| p.id.to_lowercase());
    out
}

fn sane(p: &Program) -> bool { !p.id.is_empty() && !p.id.starts_with('-') && p.id.chars().all(|c| c.is_alphanumeric() || ".-_+".contains(c)) && matches!(p.source.as_str(), "winget" | "msstore") }

pub fn install(list: &[Program], sh: &Shared) {
    let Some(w) = winget() else { sh.problem("Windows' program installer (winget) isn't on this laptop, so no programs were installed. The list is in the folder below."); return };
    for (i, p) in list.iter().filter(|p| sane(p)).enumerate() {
        if sh.with(|s| s.quit) { return; }
        sh.status(format!("Installing {} ({} of {}). Windows may ask for permission.", p.id, i + 1, list.len()));
        let r = sys::run(&w, &["install", "--id", &p.id, "-e", "--source", &p.source, "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"], Duration::from_secs(1800));
        match r {
            Some(0) => sh.with(|s| s.log.push(format!("Installed {}.", p.id))),
            // already installed / no newer version
            Some(c) if matches!(c as u32, 0x8A15_002B | 0x8A15_0061) => sh.with(|s| s.log.push(format!("{} was already here.", p.id))),
            Some(c) => sh.problem(format!("{} wasn't installed (winget error 0x{:08X}).", p.id, c as u32)),
            None => sh.problem(format!("{} wasn't installed: it took too long or didn't start.", p.id)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_is_read_and_filtered() {
        let v = serde_json::json!({"Sources":[{"Packages":[{"PackageIdentifier":"VideoLAN.VLC"},{"PackageIdentifier":"Microsoft.VCRedist.2015+.arm64"},{"PackageIdentifier":"Microsoft.EdgeX"}],"SourceDetails":{"Name":"winget"}},{"Packages":[{"PackageIdentifier":"x"}],"SourceDetails":{"Name":"own"}}]});
        assert_eq!(parse(&v).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["Microsoft.EdgeX", "VideoLAN.VLC"]);
        assert!(!sane(&Program { id: "--override".into(), source: "winget".into() }) && !sane(&Program { id: "a b".into(), source: "winget".into() }));
    }
}
