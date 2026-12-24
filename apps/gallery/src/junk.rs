//! Junk detection: tells real photos and videos apart from thumbnails, caches and app/game assets.
//! All heuristics live here so they are easy to read and tune.
//!
//! Two levels:
//! 1. [`skip_dir`] — folders that are not walked at all: Windows and program folders, AppData (browser
//!    profiles, app caches incl. our own), recycle bin, dev dependencies (node_modules, .git…), game
//!    launcher libraries, caches/thumbnail folders, and hidden/system folders and junctions.
//! 2. [`classify`] — files that are found but flagged with a reason. They are hidden in the gallery
//!    (Sidebar → "Hidden: N" shows them). Reasons: lives in an app/game/emulator asset folder, tiny image,
//!    tiny file, icon/sprite-like square PNG, thumbnail by name, hash/UUID-named file in a cache-like
//!    folder, video shorter than 1 s.
//!
//! Positive signals override the weak reasons: camera EXIF (Make/Model, e.g. "SAMSUNG NX300M") and
//! photo-ish folders (DCIM, Camera, Camera Roll, Screenshots, Captures…).
//! User overrides (Settings → Folders): "Always include" folders are walked and never flagged;
//! "Excluded" folders are skipped.

use galaxy_picker::index::{Entry, Kind};

/// Folder names (lower case) that are never walked.
const SKIP_DIRS: &[&str] = &[
    // Windows and installed programs
    "windows", "program files", "program files (x86)", "programdata", "appdata", "windowsapps", "msocache",
    "$recycle.bin", "system volume information", "$windows.~bt", "$windows.~ws", "$sysreset", "$winreagent",
    "$getcurrent", "recovery", "perflogs", "inetpub", "intel", "amd", "nvidia", "drivers", "onedrivetemp",
    "msys64", "cygwin64", "anaconda3", "miniconda3",
    // developer dependencies and tool caches
    "node_modules", "bower_components", ".git", ".svn", ".hg", "__pycache__", ".venv", "venv", "site-packages",
    ".gradle", ".m2", ".cargo", ".rustup", ".nuget", ".npm", ".android", ".dotnet", ".vscode", ".idea", "obj",
    // caches and generated thumbnails
    "cache", "caches", ".cache", "temp", "tmp", "thumbnails", ".thumbnails", "thumbs", "__macosx",
    // game libraries
    "steamapps", "steamlibrary", "steam", "epic games", "riot games", "origin games", "ea games",
    "ubisoft game launcher", "gog games", "xboxgames", "battle.net",
];

/// Folder names (lower case) whose images are app/game/emulator assets rather than photos.
const ASSET_DIRS: &[&str] = &[
    "assets", "asset", "sprites", "sprite", "textures", "texture", "icons", "icon", "emoji", "emojis", "stickers",
    "res", "resources", "drawable", "mipmap", "build", "dist", "target", "bin", "fonts", "skins", "themes", "mods",
    "shaders", "gui", "ui", "static", "public", "www", "help", "doc", "docs", "samples", "examples", "test", "tests",
    "fixtures", "roms", "retroarch", "yuzu", "ryujinx", "dolphin emulator", "citra", "rpcs3", "pcsx2", "ppsspp",
    "cemu", "xenia", "duckstation", "mame",
];

/// Folder names (lower case) that mean "these are real photos/videos".
const PHOTO_DIRS: &[&str] = &[
    "dcim", "camera", "camera roll", "screenshots", "screenshot", "captures", "photos", "100photo", "nx300m",
    "whatsapp images", "whatsapp video", "telegram images", "telegram video",
];

/// Folder names that make hash-like file names suspicious.
const CACHEISH: &[&str] = &["cache", "temp", "tmp", "data", "storage", "blob", "files", "media"];

/// Should the walker skip this folder? `name` is the folder name; `attrs` its file attributes.
pub fn skip_dir(name: &str, attrs: u32) -> bool {
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    const REPARSE: u32 = 0x400; // junctions/symlinks ("My Documents", "Application Data"…): avoid loops
    if attrs & (HIDDEN | SYSTEM | REPARSE) != 0 { return true; }
    if name.starts_with('.') || name.starts_with('$') { return true; }
    let n = name.to_lowercase();
    SKIP_DIRS.contains(&n.as_str())
}

fn components(path_lower: &str) -> impl Iterator<Item = &str> {
    // folders only (drop the file name)
    let dir = path_lower.rsplit_once('\\').map(|x| x.0).unwrap_or("");
    dir.split('\\')
}

fn looks_hashed(stem: &str) -> bool {
    let s = stem.to_lowercase();
    let hex = s.chars().all(|c| c.is_ascii_hexdigit());
    if hex && s.len() >= 16 { return true; }
    // UUID 8-4-4-4-12
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() == 5 && [8, 4, 4, 4, 12].iter().zip(&parts).all(|(n, p)| p.len() == *n && p.chars().all(|c| c.is_ascii_hexdigit())) { return true; }
    // long random token (letters + many digits, no spaces)
    let digits = s.chars().filter(|c| c.is_ascii_digit()).count();
    s.len() >= 24 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && digits * 4 >= s.len() && !s.starts_with("img") && !s.starts_with("vid")
}

/// Has a real-photo signal (camera EXIF or a photo-ish folder).
pub fn positive(e: &Entry, path_lower: &str) -> bool {
    !e.camera.is_empty() || components(path_lower).any(|c| PHOTO_DIRS.contains(&c) || c.starts_with("dcim") || c.contains("nx300"))
}

/// Why `e` looks like junk, or None for a real photo/video. `path_lower` = lower-cased full path.
pub fn classify(e: &Entry, path_lower: &str) -> Option<String> {
    let name = path_lower.rsplit('\\').next().unwrap_or("");
    let stem = name.rsplit_once('.').map(|x| x.0).unwrap_or(name);
    let good = positive(e, path_lower);
    let camera = !e.camera.is_empty();

    if stem.ends_with("_thumb") || stem.ends_with("-thumb") || stem.ends_with(".thumb") || stem.starts_with("thumb_") || stem.contains("thumbnail") {
        if !camera { return Some("thumbnail".into()); }
    }
    if e.kind == Kind::Video {
        if e.duration > 0.0 && e.duration < 1.0 && !camera { return Some(format!("very short video ({:.1} s)", e.duration)); }
    } else {
        if e.width > 0 && e.width.max(e.height) < 256 && !camera { return Some(format!("tiny image ({}×{})", e.width, e.height)); }
        if e.size < 20 * 1024 && !good { return Some(format!("tiny file ({} KB)", e.size.div_ceil(1024))); }
        let ext = name.rsplit('.').next().unwrap_or("");
        if matches!(ext, "png" | "gif" | "bmp" | "webp") && e.width == e.height && e.width.is_power_of_two() && e.width <= 512 && !good {
            return Some(format!("icon or sprite ({}×{})", e.width, e.height));
        }
    }
    if good { return None; }
    if let Some(c) = components(path_lower).find(|c| ASSET_DIRS.contains(c)) {
        return Some(format!("app or game files (folder \"{c}\")"));
    }
    if looks_hashed(stem) && components(path_lower).any(|c| CACHEISH.iter().any(|k| c.contains(k))) {
        return Some("cache file (random name)".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(kind: Kind, size: u64, w: u32, h: u32) -> Entry { Entry { kind, size, width: w, height: h, ..Default::default() } }
    #[test]
    fn rules() {
        assert!(classify(&e(Kind::Image, 3_000_000, 5472, 3648), r"c:\users\l\pictures\nx300m\sam_0001.jpg").is_none());
        assert!(classify(&e(Kind::Image, 9_000, 64, 64), r"c:\users\l\pictures\a.png").is_some());
        assert!(classify(&e(Kind::Image, 900_000, 1920, 1080), r"c:\games\foo\assets\bg.png").is_some());
        assert!(classify(&e(Kind::Image, 900_000, 1920, 1080), r"d:\data\cache2\0f1e2d3c4b5a69788796a5b4.jpg").is_some());
        assert!(classify(&e(Kind::Image, 900_000, 1920, 1080), r"d:\dcim\100photo\sam_1234.jpg").is_none());
        assert!(looks_hashed("3f2504e0-4f89-11d3-9a0c-0305e82c3301"));
        assert!(!looks_hashed("IMG_20240101_120000"));
    }
}
