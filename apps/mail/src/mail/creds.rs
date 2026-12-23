//! Secrets live only in Windows Credential Manager (generic credentials of the signed-in user, kept on
//! this PC: CRED_PERSIST_LOCAL_MACHINE). Nothing secret is ever written to settings.json or a log.
//!
//! Targets: `GalaxyStudio.Mail/<account id>/password`, `…/refresh` (OAuth refresh token),
//! `GalaxyStudio.Mail/oauth/google-secret`. A credential blob holds at most 2560 bytes, so longer
//! secrets (Microsoft refresh tokens can be long) are split into `target`, `target#1`, `target#2`, ….

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Security::Credentials::*;
use windows::core::{HSTRING, PWSTR};

const CHUNK: usize = 2048;
const MAX_CHUNKS: usize = 8;

pub fn target(account: &str, what: &str) -> String { format!("GalaxyStudio.Mail/{account}/{what}") }

fn write_one(target: &str, user: &str, blob: &[u8]) -> Result<(), String> {
    let mut t: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
    let mut u: Vec<u16> = user.encode_utf16().chain(Some(0)).collect();
    let mut data = blob.to_vec();
    let cred = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(t.as_mut_ptr()),
        Comment: PWSTR::null(),
        LastWritten: FILETIME::default(),
        CredentialBlobSize: data.len() as u32,
        CredentialBlob: data.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: PWSTR::null(),
        UserName: PWSTR(u.as_mut_ptr()),
    };
    let r = unsafe { CredWriteW(&cred, 0) };
    data.iter_mut().for_each(|b| *b = 0);
    r.map_err(|e| format!("Windows Credential Manager refused to store the secret: {e}"))
}

fn read_one(target: &str) -> Option<Vec<u8>> {
    unsafe {
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        CredReadW(&HSTRING::from(target), CRED_TYPE_GENERIC, None, &mut p).ok()?;
        let c = &*p;
        let v = if c.CredentialBlob.is_null() { Vec::new() } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec() };
        CredFree(p as _);
        Some(v)
    }
}

fn delete_one(target: &str) {
    unsafe { let _ = CredDeleteW(&HSTRING::from(target), CRED_TYPE_GENERIC, None); }
}

/// Store a secret (replaces any older value, including extra chunks).
pub fn store(target: &str, user: &str, secret: &str) -> Result<(), String> {
    let b = secret.as_bytes();
    if b.len() > CHUNK * MAX_CHUNKS { return Err("secret too long".into()); }
    for (i, chunk) in b.chunks(CHUNK).enumerate() {
        let t = if i == 0 { target.to_string() } else { format!("{target}#{i}") };
        write_one(&t, user, chunk)?;
    }
    if b.is_empty() { write_one(target, user, &[])?; }
    // only now drop what is left of a longer older value, so a refused write never costs the old secret
    for i in b.len().div_ceil(CHUNK).max(1)..MAX_CHUNKS { delete_one(&format!("{target}#{i}")); }
    Ok(())
}

pub fn load(target: &str) -> Option<String> {
    let mut v = read_one(target)?;
    for i in 1..MAX_CHUNKS {
        match read_one(&format!("{target}#{i}")) { Some(more) => v.extend(more), None => break }
    }
    String::from_utf8(v).ok()
}

pub fn delete(target: &str) {
    delete_one(target);
    for i in 1..MAX_CHUNKS { delete_one(&format!("{target}#{i}")); }
}

/// Remove every secret of an account (when the account is removed).
pub fn delete_account(account: &str) {
    for w in ["password", "smtp-password", "refresh"] { delete(&target(account, w)); }
}
