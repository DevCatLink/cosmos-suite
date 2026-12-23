//! Shared update logic for the Android companion apps (phone + tablet): they fetch the same
//! signed manifest over HTTPS (Java side, see ANDROID.md) and let this module decide.
//! Same manifest format, same Ed25519 key, same version rules as the laptop.
//!
//! With the `android-jni` feature this exports two JNI functions for the Java class
//! `com.galaxystudio.update.GalaxyUpdate`:
//! - `static native String nativeCheck(String manifestPath, String sigPath, String app, String currentVersion, String base, String channel)`
//!   → `""` (up to date), `"ERR\t<message>"`, or `"OK\t<version>\t<apk url>\t<sha256>\t<size>\t<notes>"`
//! - `static native boolean nativeVerifyFile(String path, String sha256)`

use crate::error::{Error, Result};
use crate::manifest::{self, Manifest, PLATFORM_ANDROID};

#[derive(Clone, Debug, PartialEq)]
pub struct ApkUpdate { pub version: String, pub url: String, pub sha256: String, pub size: u64, pub notes: String, pub version_code: Option<u64> }

fn base(b: &str) -> String { format!("{}/", b.trim().trim_end_matches('/')) }

/// `<base>/<channel>/manifest.json`
pub fn manifest_url(https_base: &str, channel: &str) -> String { format!("{}{channel}/manifest.json", base(https_base)) }
pub fn sig_url(https_base: &str, channel: &str) -> String { format!("{}{channel}/manifest.json.sig", base(https_base)) }

/// Signature first, then parsing (`public` = `manifest::PUBLIC_KEY` in the apps).
pub fn verify_manifest(bytes: &[u8], sig: &str, channel: &str, public: &[u8; 32]) -> Result<Manifest> {
    let m = manifest::parse_verified(bytes, sig, public)?;
    if m.channel != channel { return Err(Error::BadManifest("it belongs to another channel".into())); }
    Ok(m)
}

/// The APK to install for `app`, if the manifest has a newer Android release than `current`.
pub fn find_apk(m: &Manifest, https_base: &str, app: &str, current: &str) -> Option<ApkUpdate> {
    let r = m.update_for(app, PLATFORM_ANDROID, current, &[])?;
    let f = r.files.iter().find(|f| f.path.ends_with(".apk"))?;
    Some(ApkUpdate {
        version: r.version.clone(), url: format!("{}{}/{}/{}", base(https_base), m.channel, r.dir, f.path),
        sha256: f.sha256.clone(), size: f.size, notes: r.notes.clone(), version_code: r.version_code,
    })
}

/// Whole check from downloaded files; the result string is what `nativeCheck` returns.
pub fn check_files(manifest_path: &str, sig_path: &str, app: &str, current: &str, https_base: &str, channel: &str) -> String {
    check_files_with(manifest_path, sig_path, app, current, https_base, channel, manifest::PUBLIC_KEY)
}

pub fn check_files_with(manifest_path: &str, sig_path: &str, app: &str, current: &str, https_base: &str, channel: &str, public: &[u8; 32]) -> String {
    let run = || -> Result<Option<ApkUpdate>> {
        let bytes = std::fs::read(manifest_path)?;
        let sig = std::fs::read_to_string(sig_path)?;
        let m = verify_manifest(&bytes, &sig, channel, public)?;
        Ok(find_apk(&m, https_base, app, current))
    };
    match run() {
        Ok(None) => String::new(),
        Ok(Some(u)) => format!("OK\t{}\t{}\t{}\t{}\t{}", u.version, u.url, u.sha256, u.size, u.notes.replace(['\t', '\n'], " ")),
        Err(e) => format!("ERR\t{e}"),
    }
}

pub fn verify_file(path: &str, sha256: &str) -> bool {
    manifest::sha256_file(std::path::Path::new(path)).is_ok_and(|h| h.eq_ignore_ascii_case(sha256.trim()))
}

/// Minimal hand-written JNI (no extra crates): only string in/out is needed.
#[cfg(feature = "android-jni")]
mod jni {
    use std::ffi::{CStr, CString, c_char, c_void};

    type Env = *mut *const *const c_void; // JNIEnv* → function table
    type JString = *mut c_void;

    // indices into JNINativeInterface (jni.h)
    const NEW_STRING_UTF: usize = 167;
    const GET_STRING_UTF_CHARS: usize = 169;
    const RELEASE_STRING_UTF_CHARS: usize = 170;

    unsafe fn f(env: Env, i: usize) -> *const c_void { unsafe { *(*env).add(i) } }

    unsafe fn string(env: Env, s: JString) -> String {
        if s.is_null() { return String::new(); }
        unsafe {
            let get: extern "system" fn(Env, JString, *mut u8) -> *const c_char = std::mem::transmute(f(env, GET_STRING_UTF_CHARS));
            let rel: extern "system" fn(Env, JString, *const c_char) = std::mem::transmute(f(env, RELEASE_STRING_UTF_CHARS));
            let p = get(env, s, std::ptr::null_mut());
            if p.is_null() { return String::new(); }
            let out = CStr::from_ptr(p).to_string_lossy().into_owned();
            rel(env, s, p);
            out
        }
    }

    unsafe fn jstring(env: Env, s: &str) -> JString {
        unsafe {
            let new: extern "system" fn(Env, *const c_char) -> JString = std::mem::transmute(f(env, NEW_STRING_UTF));
            let c = CString::new(s.replace('\0', " ")).unwrap_or_default();
            new(env, c.as_ptr())
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_com_galaxystudio_update_GalaxyUpdate_nativeCheck(
        env: Env, _cls: *mut c_void, manifest: JString, sig: JString, app: JString, current: JString, base: JString, channel: JString,
    ) -> JString {
        unsafe {
            let r = super::check_files(&string(env, manifest), &string(env, sig), &string(env, app), &string(env, current), &string(env, base), &string(env, channel));
            jstring(env, &r)
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_com_galaxystudio_update_GalaxyUpdate_nativeVerifyFile(env: Env, _cls: *mut c_void, path: JString, sha: JString) -> u8 {
        unsafe { super::verify_file(&string(env, path), &string(env, sha)) as u8 }
    }
}
