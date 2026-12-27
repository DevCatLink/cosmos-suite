//! SHA-256 of a file, to compare a download with the number on its website.

use std::io::Read;
use std::path::Path;

use windows::Win32::Security::Cryptography::*;

/// In hexadecimal. `stop` is asked after every megabyte; None when it said so.
pub fn sha256(p: &Path, stop: impl Fn() -> bool) -> Result<Option<String>, String> {
    let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut h = BCRYPT_HASH_HANDLE::default();
    unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0) }.ok().map_err(|e| e.message())?;
    let mut run = || {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if stop() { return Ok(None); }
            let n = f.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 { break; }
            unsafe { BCryptHashData(h, &buf[..n], 0) }.ok().map_err(|e| e.message())?;
        }
        let mut out = [0u8; 32];
        unsafe { BCryptFinishHash(h, &mut out, 0) }.ok().map_err(|e| e.message())?;
        Ok(Some(out.iter().map(|b| format!("{b:02x}")).collect()))
    };
    let r = run();
    unsafe { let _ = BCryptDestroyHash(h); }
    r
}

/// The SHA-256 in a text, if it holds exactly one: the number alone, or a line such as "<number>  file.zip".
pub fn in_text(t: &str) -> Option<String> {
    let mut v: Vec<String> = t.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.len() == 64 && w.bytes().all(|b| b.is_ascii_hexdigit())).map(|w| w.to_ascii_lowercase()).collect();
    v.dedup();
    if v.len() == 1 { v.pop() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_numbers() {
        let p = std::env::temp_dir().join(format!("files-sha-{}", std::process::id()));
        std::fs::write(&p, "abc").unwrap();
        assert_eq!(sha256(&p, || false).unwrap().unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::write(&p, vec![b'a'; 3_000_000]).unwrap();
        assert_eq!(sha256(&p, || false).unwrap().unwrap(), "2a152c894398719c0570f83fac34ac03a0f6e8e474b995c2403aa5434f7b9dd4");
        assert_eq!(sha256(&p, || true).unwrap(), None);
        std::fs::remove_file(&p).unwrap();
        assert!(sha256(&p, || false).is_err());
    }

    #[test]
    fn copied_numbers() {
        let n = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert_eq!(in_text(n), Some(n.to_lowercase()));
        assert_eq!(in_text(&format!("sha256:{n}  a.zip\n")), Some(n.to_lowercase()));
        assert_eq!(in_text("hello"), None);
        assert_eq!(in_text(&format!("{n}\n{}", n.replace('B', "C"))), None);
    }
}
