//! The signed update list (`<channel>/manifest.json` + `manifest.json.sig`), shared by the
//! Windows apps and the Android apps. No OS code in here.
//!
//! manifest.json:
//! ```json
//! {"format":1,"channel":"stable","updated":1766300000,
//!  "releases":[{"app":"Video","platform":"windows-arm64","version":"1.0.1","dir":"Video/1.0.1",
//!               "notes":"Faster export","published":1766300000,
//!               "files":[{"path":"GalaxyVideo.exe","size":6223360,"sha256":"…"}]}]}
//! ```
//! manifest.json.sig: the Ed25519 signature of the exact manifest.json bytes, as 128 hex digits.
//!
//! Architectures: the laptop (ARM64) and the Android apps read `manifest.json`; x64 PCs (the owner's
//! desktop) read `manifest-x64.json` in the same channel folder, with `"platform":"windows-x64"`
//! releases in `<App>/<version>-x64`. Clients up to 1.1.2 reject unknown platforms, so x64
//! releases never go into `manifest.json`: those clients keep working unchanged.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::version;

pub const FORMAT: u32 = 1;
pub const PLATFORM_WINDOWS_ARM64: &str = "windows-arm64";
pub const PLATFORM_WINDOWS_X64: &str = "windows-x64";
pub const PLATFORM_ANDROID: &str = "android";
/// The Windows platform this build installs: x64 builds take x64 releases, everything else
/// (the ARM64 laptop, and host-side tests) the ARM64 ones.
#[cfg(all(windows, target_arch = "x86_64"))]
pub const PLATFORM_WINDOWS: &str = PLATFORM_WINDOWS_X64;
#[cfg(not(all(windows, target_arch = "x86_64")))]
pub const PLATFORM_WINDOWS: &str = PLATFORM_WINDOWS_ARM64;

/// The update list that holds `platform`'s releases, in the channel folder.
pub fn list_name(platform: &str) -> &'static str {
    if platform == PLATFORM_WINDOWS_X64 { "manifest-x64.json" } else { "manifest.json" }
}

/// Folder-name suffix after the version, so one version number can exist for every platform.
pub fn dir_suffix(platform: &str) -> &'static str {
    match platform { PLATFORM_ANDROID => "-android", PLATFORM_WINDOWS_X64 => "-x64", _ => "" }
}

/// Public half of the Cosmos Studio signing key, compiled into every app.
/// `keys/update_public.key` is a placeholder nobody has the private half of: it trusts no update. For your
/// own server, build with `COSMOS_UPDATE_KEY=<path of your update_public.key>` (see INTEGRATION.md).
pub const PUBLIC_KEY: &[u8; 32] = include_bytes!(concat!(env!("OUT_DIR"), "/update_public.key"));

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FileEntry { pub path: String, pub size: u64, pub sha256: String }

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Release {
    pub app: String,
    pub platform: String,
    pub version: String,
    /// Folder of the files, relative to the channel folder (`Video/1.0.1`, `Link/1.2.0-android`).
    pub dir: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub published: u64,
    pub files: Vec<FileEntry>,
    /// Android only: package name and versionCode of the APK.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_code: Option<u64>,
}

impl Release {
    pub fn size(&self) -> u64 { self.files.iter().map(|f| f.size).sum() }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Manifest { pub format: u32, pub channel: String, pub updated: u64, pub releases: Vec<Release> }

impl Manifest {
    pub fn empty(channel: &str) -> Manifest { Manifest { format: FORMAT, channel: channel.into(), updated: 0, releases: vec![] } }

    pub fn find(&self, app: &str, platform: &str) -> Option<&Release> {
        self.releases.iter().find(|r| r.app == app && r.platform == platform)
    }

    /// Replace this app's entry for that platform (one current release per app and platform).
    pub fn upsert(&mut self, r: Release) {
        self.releases.retain(|x| !(x.app == r.app && x.platform == r.platform));
        self.releases.push(r);
        self.releases.sort_by(|a, b| (&a.app, &a.platform).cmp(&(&b.app, &b.platform)));
    }

    /// The release to install, if it's newer than `current` and wasn't rolled back before.
    pub fn update_for(&self, app: &str, platform: &str, current: &str, skipped: &[String]) -> Option<Release> {
        self.find(app, platform).filter(|r| version::newer(&r.version, current) && !skipped.contains(&r.version)).cloned()
    }

    pub fn to_bytes(&self) -> Vec<u8> { serde_json::to_vec_pretty(self).unwrap_or_default() }
}

// ---------------------------------------------------------------- validation
// Everything below comes from the server, so names are checked before they become local paths.

pub fn valid_app(s: &str) -> bool { !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric()) }
pub fn valid_channel(s: &str) -> bool { !s.is_empty() && s.len() <= 16 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') }

/// A relative file path inside a release: `/`-separated, no `..`, no drive letters, plain characters.
pub fn valid_rel_path(p: &str) -> bool {
    !p.is_empty() && p.len() <= 200 && !p.starts_with('/')
        && p.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != ".." && !seg.starts_with('.')
            && seg.chars().all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c)) && !seg.ends_with(' ') && !seg.ends_with('.'))
}

pub fn release_dir(app: &str, version: &str, platform: &str) -> String { format!("{app}/{version}{}", dir_suffix(platform)) }

fn check_release(r: &Release) -> Result<()> {
    let bad = |m: String| Err(Error::BadManifest(m));
    if !valid_app(&r.app) { return bad(format!("bad app name {:?}", r.app)); }
    if !version::valid(&r.version) { return bad(format!("bad version {:?} for {}", r.version, r.app)); }
    if ![PLATFORM_WINDOWS_ARM64, PLATFORM_WINDOWS_X64, PLATFORM_ANDROID].contains(&r.platform.as_str()) { return bad(format!("unknown platform {:?}", r.platform)); }
    if r.dir != release_dir(&r.app, &r.version, &r.platform) { return bad(format!("unexpected folder {:?}", r.dir)); }
    if r.files.is_empty() { return bad(format!("{} {} has no files", r.app, r.version)); }
    for f in &r.files {
        if !valid_rel_path(&f.path) { return bad(format!("bad file name {:?}", f.path)); }
        if f.sha256.len() != 64 || !f.sha256.chars().all(|c| c.is_ascii_hexdigit()) { return bad(format!("bad checksum for {}", f.path)); }
    }
    Ok(())
}

/// Parse and validate (no signature check: use `parse_verified` for anything from the network).
pub fn parse(bytes: &[u8]) -> Result<Manifest> {
    let m: Manifest = serde_json::from_slice(bytes).map_err(|e| Error::BadManifest(e.to_string()))?;
    if m.format != FORMAT { return Err(Error::BadManifest(format!("format {} isn't supported, update Cosmos Update first", m.format))); }
    if !valid_channel(&m.channel) { return Err(Error::BadManifest("bad channel name".into())); }
    for r in &m.releases { check_release(r)?; }
    Ok(m)
}

pub fn parse_verified(bytes: &[u8], sig_hex: &str, public: &[u8; 32]) -> Result<Manifest> {
    verify(bytes, sig_hex, public)?;
    parse(bytes)
}

// ---------------------------------------------------------------- signatures and hashes

pub fn verify(bytes: &[u8], sig_hex: &str, public: &[u8; 32]) -> Result<()> {
    let sig = unhex(sig_hex.trim()).filter(|s| s.len() == 64).ok_or(Error::BadSignature)?;
    let sig = Signature::from_slice(&sig).map_err(|_| Error::BadSignature)?;
    let key = VerifyingKey::from_bytes(public).map_err(|_| Error::BadSignature)?;
    // verify_strict rejects malleable / small-order signatures
    key.verify_strict(bytes, &sig).map_err(|_| Error::BadSignature)
}

pub fn sign(bytes: &[u8], seed: &[u8; 32]) -> String { hex(&SigningKey::from_bytes(seed).sign(bytes).to_bytes()) }

pub fn public_from_seed(seed: &[u8; 32]) -> [u8; 32] { SigningKey::from_bytes(seed).verifying_key().to_bytes() }

pub fn sha256_hex(bytes: &[u8]) -> String { hex(&Sha256::digest(bytes)) }

/// Streams the file (APKs and exes can be tens of MB).
pub fn sha256_file(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

/// The file at `path` is exactly the one described by `entry`.
pub fn file_matches(path: &std::path::Path, entry: &FileEntry) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == entry.size)
        && sha256_file(path).is_ok_and(|h| h.eq_ignore_ascii_case(&entry.sha256))
}

pub fn hex(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b { s.push(D[(x >> 4) as usize] as char); s.push(D[(x & 15) as usize] as char); }
    s
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}
