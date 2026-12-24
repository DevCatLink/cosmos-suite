//! Store/MSIX app icons straight from the app's package, without the coloured tile.
//!
//! On Windows 10 the shell hands out a packaged app's Start-menu icon already pasted onto a tile
//! (the accent colour, or the app's BackgroundColor): Claude, ChatGPT, Store … showed up as hard
//! squares. Like OpenTaskbar, read `AppxManifest.xml`, take the app's `Square44x44Logo` and pick
//! the best MRT variant: `targetsize-N_altform-unplated` first. The ranking and the plated-tile
//! test follow OpenTaskbar's `icon_cache.rs` (MIT License, Copyright (c) 2026 OpenTaskbar
//! contributors).

use std::path::{Path, PathBuf};

/// Higher is better; compared field by field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank {
    /// Not a high-contrast asset.
    pub normal_contrast: bool,
    /// 4 targetsize + unplated, 3 targetsize + lightunplated, 2 targetsize, 1 scale, 0 plain.
    pub tier: u8,
    pub fit: i32,
    pub tiebreak: i32,
}

/// Rank one asset by its MRT qualifiers ("targetsize-32_altform-unplated", "scale-200" …).
pub fn rank(qualifiers: &str, px: u32) -> Rank {
    let lower = qualifiers.to_ascii_lowercase();
    let t: Vec<&str> = lower.split(['_', '.', '\\', '/']).filter(|t| !t.is_empty()).collect();
    let normal_contrast = !t.iter().any(|t| t.starts_with("contrast-") && *t != "contrast-standard");
    if let Some(ts) = t.iter().find_map(|t| t.strip_prefix("targetsize-")?.parse::<u32>().ok()) {
        let tier = if t.contains(&"altform-unplated") { 4 } else if t.contains(&"altform-lightunplated") { 3 } else { 2 };
        // exact size, else the smallest one above, else the largest one below
        let (fit, tiebreak) = if ts == px { (10_000, 0) } else if ts > px { (5_000 - (ts - px) as i32, ts as i32) } else { (ts as i32, -((px - ts) as i32)) };
        return Rank { normal_contrast, tier, fit, tiebreak };
    }
    if let Some(sc) = t.iter().find_map(|t| t.strip_prefix("scale-")?.parse::<u32>().ok()) {
        let fit = match sc { 200 => 500, 150 => 450, 400 => 400, 300 => 380, 125 => 300, 100 => 250, o => 100 + o.min(1000) as i32 / 10 };
        return Rank { normal_contrast, tier: 1, fit, tiebreak: sc as i32 };
    }
    Rank { normal_contrast, tier: 0, fit: 0, tiebreak: 0 }
}

/// The logo paths of `app_id` in a manifest, best first (Square44x44Logo is the taskbar size).
pub fn manifest_logos(xml: &str, app_id: &str) -> Vec<String> {
    let apps: Vec<&str> = xml.split("<Application ").skip(1).map(|s| s.split("</Application>").next().unwrap_or(s)).collect();
    let id_of = |s: &str| attr(s.split('>').next().unwrap_or(""), "Id");
    let app = apps.iter().find(|s| id_of(s).is_some_and(|i| i.eq_ignore_ascii_case(app_id))).or(if apps.len() == 1 { apps.first() } else { None });
    let Some(app) = app else { return Vec::new() };
    let Some(ve) = app.find("VisualElements").map(|i| &app[i..]) else { return Vec::new() };
    let ve = ve.split('>').next().unwrap_or(ve);
    ["Square44x44Logo", "Square30x30Logo", "SmallLogo", "Square150x150Logo"].iter().filter_map(|a| attr(ve, a)).filter(|v| !v.is_empty()).collect()
}

/// `name="value"` inside one tag (the name must stand alone, so "Logo" doesn't match "SmallLogo").
fn attr(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(i) = rest.find(name) {
        let before = rest[..i].chars().last();
        let after = &rest[i + name.len()..];
        if before.is_none_or(|c| c.is_whitespace()) && let Some(v) = after.trim_start().strip_prefix('=') {
            let v = v.trim_start();
            let q = v.chars().next()?;
            if q == '"' || q == '\'' { return v[1..].split(q).next().map(str::to_string); }
        }
        rest = &rest[i + name.len()..];
    }
    None
}

/// All PNG variants of `logo` (e.g. "Assets\Square44x44Logo.png") among `files`, best first.
/// Variants are "Square44x44Logo.targetsize-32_altform-unplated.png" or the same name inside
/// qualifier folders ("…\targetsize-32_altform-unplated\Square44x44Logo.png").
pub fn ranked(logo: &str, files: &[PathBuf], px: u32) -> Vec<(Rank, PathBuf)> {
    let norm = logo.replace('/', "\\");
    let Some(stem) = Path::new(&norm).file_stem().and_then(|s| s.to_str()).map(str::to_ascii_lowercase) else { return Vec::new() };
    let prefix = format!("{stem}.");
    let mut out: Vec<(Rank, PathBuf)> = files.iter().filter_map(|p| {
        if !p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png")) { return None; }
        let s = p.file_stem()?.to_str()?.to_ascii_lowercase();
        let mut dirs: Vec<&str> = p.ancestors().skip(1).take(2).filter_map(|d| d.file_name()?.to_str()).collect();
        dirs.reverse();
        let dirq = dirs.join("_");
        let q = if s == stem { dirq } else { let r = s.strip_prefix(&prefix)?; if dirq.is_empty() { r.to_string() } else { format!("{dirq}_{r}") } };
        Some((rank(&q, px), p.clone()))
    }).collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    out
}

/// An icon that is really a solid square tile (premultiplied RGBA): opaque almost everywhere and
/// one colour all along its edge.
pub fn is_plated(w: u32, h: u32, px: &[u8]) -> bool {
    let (w, h) = (w as usize, h as usize);
    if w < 16 || h < 16 || px.len() < w * h * 4 { return false; }
    let p = |x: usize, y: usize| { let i = (y * w + x) * 4; [px[i], px[i + 1], px[i + 2], px[i + 3]] };
    if (px.chunks(4).filter(|q| q[3] != 0).count() as f64) < 0.9 * (w * h) as f64 { return false; }
    let inset = (w.min(h) / 16).max(1);
    let r = p(w / 2, inset);
    if r[3] < 250 { return false; }
    let same = |q: [u8; 4]| q[3] >= 250 && (0..3).all(|c| q[c].abs_diff(r[c]) <= 10);
    if ![p(w / 2, 0), p(w / 2, h - 1), p(0, h / 2), p(w - 1, h / 2)].into_iter().all(same) { return false; }
    let ring = (inset..w - inset).flat_map(|x| [p(x, inset), p(x, h - 1 - inset)]).chain((inset..h - inset).flat_map(|y| [p(inset, y), p(w - 1 - inset, y)]));
    let (mut seen, mut hit) = (0, 0);
    for q in ring { if q[3] >= 250 { seen += 1; if same(q) { hit += 1; } } }
    seen > 0 && hit * 100 >= seen * 95
}

/// Install folders of a package family ("Claude_pzs8sxrjxfjjc"), from the per-user repository.
fn package_roots(family: &str) -> Vec<PathBuf> {
    use windows::Win32::System::Registry::*;
    use windows::core::HSTRING;
    const REPO: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository";
    let mut out = Vec::new();
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{REPO}\Families\{family}")), None, KEY_READ, &mut k).is_err() { return out; }
        for i in 0..32 {
            let mut buf = [0u16; 260];
            let mut n = buf.len() as u32;
            if RegEnumKeyExW(k, i, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None).is_err() { break; }
            let full = String::from_utf16_lossy(&buf[..n as usize]);
            let mut v = [0u16; 1024];
            let mut vn = (v.len() * 2) as u32;
            if RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{REPO}\Packages\{full}")), windows::core::w!("PackageRootFolder"), RRF_RT_REG_SZ, None, Some(v.as_mut_ptr() as _), Some(&mut vn)).is_ok() {
                let s = String::from_utf16_lossy(&v[..(vn as usize / 2).saturating_sub(1)]);
                if !s.is_empty() { out.push(PathBuf::from(s)); }
            }
        }
        let _ = RegCloseKey(k);
    }
    out.reverse(); // the newest version is listed last
    out
}

fn pngs(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if out.len() >= 512 { return; }
        let p = e.path();
        if p.is_file() { out.push(p); } else if depth > 0 && p.is_dir() { pngs(&p, depth - 1, out); }
    }
}

/// The app's own icon at about `px` pixels, premultiplied RGBA, without the tile when the package
/// has such a variant (None: not a package app, or nothing decodable). Needs COM on this thread.
pub fn icon(aumid: &str, px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (family, app_id) = aumid.split_once('!')?;
    let mut plated = None;
    for root in package_roots(family) {
        let Ok(xml) = std::fs::read_to_string(root.join("AppxManifest.xml")) else { continue };
        for logo in manifest_logos(&xml, app_id) {
            let norm = logo.replace('/', "\\");
            let dir = Path::new(&norm).parent().map(|d| root.join(d)).unwrap_or_else(|| root.clone());
            let mut files = Vec::new();
            pngs(&dir, 2, &mut files);
            for (r, f) in ranked(&logo, &files, px) {
                let Some(img) = crate::icons::decode_file(&f.to_string_lossy(), px) else { continue };
                if !img.2.chunks(4).any(|q| q[3] > 16) { continue; }
                if r.tier >= 3 || !is_plated(img.0, img.1, &img.2) { return Some(img); }
                plated.get_or_insert(img);
            }
        }
    }
    plated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unplated_target_size_wins() {
        let f: Vec<PathBuf> = [
            r"C:\p\Assets\Square44x44Logo.png",
            r"C:\p\Assets\Square44x44Logo.scale-200.png",
            r"C:\p\Assets\Square44x44Logo.targetsize-32.png",
            r"C:\p\Assets\Square44x44Logo.targetsize-32_altform-lightunplated.png",
            r"C:\p\Assets\Square44x44Logo.targetsize-32_altform-unplated.png",
            r"C:\p\Assets\Square44x44Logo.targetsize-48_altform-unplated.png",
            r"C:\p\Assets\Square150x150Logo.scale-200.png",
        ].iter().map(PathBuf::from).collect();
        let r = ranked(r"Assets\Square44x44Logo.png", &f, 32);
        assert_eq!(r.len(), 6, "other logos are not variants");
        assert!(r[0].1.ends_with("Square44x44Logo.targetsize-32_altform-unplated.png"), "{:?}", r[0].1);
        assert!(r[1].1.ends_with("Square44x44Logo.targetsize-48_altform-unplated.png"));
        // 35 px: the next size up beats an exact-but-plated one
        let r = ranked(r"Assets\Square44x44Logo.png", &f, 35);
        assert!(r[0].1.ends_with("Square44x44Logo.targetsize-48_altform-unplated.png"));
    }

    #[test]
    fn qualifier_folders_count() {
        let f = vec![PathBuf::from(r"C:\p\Assets\contrast-standard\targetsize-32_altform-unplated\Logo.png"), PathBuf::from(r"C:\p\Assets\Logo.scale-200.png")];
        let r = ranked(r"Assets\Logo.png", &f, 32);
        assert_eq!(r[0].0.tier, 4);
        assert!(rank("contrast-black_targetsize-32_altform-unplated", 32) < rank("targetsize-16", 32));
    }

    #[test]
    fn manifest_picks_the_right_application() {
        let xml = r#"<Package><Applications>
            <Application Id="Claude" Executable="app\Claude.exe"><uap:VisualElements DisplayName="Claude" Square150x150Logo="Assets\Square150x150Logo.png" Square44x44Logo="Assets\Square44x44Logo.png" BackgroundColor="transparent"/></Application>
            <Application Id="SshAskpass" Executable="x.exe"><uap:VisualElements Square44x44Logo="Assets\Other.png" SmallLogo="Assets\Small.png"/></Application>
        </Applications></Package>"#;
        assert_eq!(manifest_logos(xml, "Claude"), vec![r"Assets\Square44x44Logo.png".to_string(), r"Assets\Square150x150Logo.png".to_string()]);
        assert_eq!(manifest_logos(xml, "sshaskpass"), vec![r"Assets\Other.png".to_string(), r"Assets\Small.png".to_string()]);
        assert!(manifest_logos(xml, "Nope").is_empty());
    }

    /// On this PC: `cargo test --bin GalaxyTaskbar real_store_icons -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_store_icons_have_open_corners() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let mut bad = Vec::new();
        for a in ["Claude_pzs8sxrjxfjjc!Claude", "OpenAI.Codex_2p2nqsd0c76g0!App", "Microsoft.WindowsStore_8wekyb3d8bbwe!App", "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"] {
            let Some((w, h, px)) = icon(a, 35) else { println!("{a}: not installed / no icon"); continue };
            // the shell's tiles fill the corners; real logos (even WhatsApp's rounded square) don't
            let corners = [0, (w - 1) as usize, ((h - 1) * w) as usize, (h * w - 1) as usize].map(|i| px[i * 4 + 3]);
            println!("{a}: {w}x{h} corner alpha {corners:?} square tile {}", is_plated(w, h, &px));
            if corners.iter().any(|&c| c > 32) { bad.push(a); }
        }
        assert!(bad.is_empty(), "still tiles: {bad:?}");
    }

    #[test]
    fn plated_tile_is_recognised() {
        let (w, h) = (32u32, 32u32);
        let tile: Vec<u8> = (0..w * h).flat_map(|i| if (i % w) > 10 && (i % w) < 20 && (i / w) > 10 && (i / w) < 20 { [255, 255, 255, 255] } else { [16, 124, 16, 255] }).collect();
        assert!(is_plated(w, h, &tile));
        let glyph: Vec<u8> = (0..w * h).flat_map(|i| if (i % w) > 4 && (i % w) < 28 && (i / w) > 4 && (i / w) < 28 { [200, 90, 60, 255] } else { [0, 0, 0, 0] }).collect();
        assert!(!is_plated(w, h, &glyph));
    }
}
