//! The StartupApproved value Task Manager and Windows Settings use for startup apps
//! (`HKCU|HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\<list>\<name>`):
//! 12 bytes; byte 0 even (02, 06) = enabled, odd (03, 07) = disabled; bytes 4..12 = FILETIME of the
//! change when disabled (zeros when enabled). A missing value means enabled.

/// The bytes to write. `filetime` = 100-ns intervals since 1601 (GetSystemTimeAsFileTime).
pub fn encode(enabled: bool, filetime: u64) -> Vec<u8> {
    let mut b = vec![0u8; 12];
    if enabled { b[0] = 2; } else {
        b[0] = 3;
        b[4..12].copy_from_slice(&filetime.to_le_bytes());
    }
    b
}

/// Enabled state of stored bytes (`None` / empty = no value = enabled).
pub fn is_enabled(b: Option<&[u8]>) -> bool {
    match b { Some(b) if !b.is_empty() => b[0] & 1 == 0, _ => true }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_is_02_and_zeros() {
        assert_eq!(encode(true, 123), vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(is_enabled(Some(&encode(true, 0))));
    }

    #[test]
    fn disabled_carries_filetime() {
        let ft = 0x01DB_5A3C_1234_5678u64;
        let b = encode(false, ft);
        assert_eq!(b.len(), 12);
        assert_eq!(b[0], 3);
        assert_eq!(&b[1..4], &[0, 0, 0]);
        assert!(!is_enabled(Some(&b)));
        assert_eq!(u64::from_le_bytes(b[4..12].try_into().unwrap()), ft);
    }

    #[test]
    fn windows_variants_and_missing() {
        assert!(is_enabled(None));
        assert!(is_enabled(Some(&[])));
        assert!(is_enabled(Some(&[6, 0, 0, 0])));
        assert!(!is_enabled(Some(&[7, 0, 0, 0])));
    }
}
