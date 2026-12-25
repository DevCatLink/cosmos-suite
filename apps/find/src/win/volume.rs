//! Reads the names of all files of an NTFS drive, and what changed since. It never writes to the drive;
//! only if the drive has no change journal yet, Windows is asked to keep one (C: always has one).

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::core::PCWSTR;

use crate::index::{self, Index};
use crate::snapshot::Mark;

const REASONS: u32 = USN_REASON_FILE_CREATE | USN_REASON_FILE_DELETE | USN_REASON_RENAME_OLD_NAME | USN_REASON_RENAME_NEW_NAME | USN_REASON_BASIC_INFO_CHANGE;

/// Drive letters of the built-in NTFS drives. USB sticks are left alone: an open handle would keep
/// them from being removed.
pub fn drives() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z').enumerate().filter(|(i, _)| mask >> i & 1 == 1).map(|(_, c)| c).filter(|&c| {
        let root = super::wide(&format!("{c}:\\"));
        let root = PCWSTR(root.as_ptr());
        let mut fs = [0u16; 16];
        const DRIVE_FIXED: u32 = 3;
        unsafe { GetDriveTypeW(root) == DRIVE_FIXED && GetVolumeInformationW(root, None, None, None, None, Some(&mut fs)).is_ok() && fs.starts_with(&[78, 84, 70, 83, 0]) }
    }).collect()
}

pub struct Volume { file: File }

/// The journal doesn't go back far enough: the drive must be read again.
pub struct Lost;

impl Volume {
    pub fn open(letter: char) -> std::io::Result<Volume> {
        let file = OpenOptions::new().access_mode(GENERIC_READ.0).share_mode(3).open(format!(r"\\.\{letter}:"))?;
        Ok(Volume { file })
    }

    fn ask<I, O: Default>(&self, code: u32, input: Option<&I>) -> windows::core::Result<O> {
        let mut out = O::default();
        let mut n = 0;
        unsafe {
            DeviceIoControl(HANDLE(self.file.as_raw_handle()), code, input.map(|i| i as *const I as _), input.map_or(0, |_| size_of::<I>() as u32),
                Some(&mut out as *mut O as _), size_of::<O>() as u32, Some(&mut n), None)?;
        }
        Ok(out)
    }

    fn journal(&self) -> windows::core::Result<USN_JOURNAL_DATA_V0> {
        self.ask::<(), _>(FSCTL_QUERY_USN_JOURNAL, None).or_else(|e| {
            if e.code() != ERROR_JOURNAL_NOT_ACTIVE.to_hresult() { return Err(e); }
            let new = CREATE_USN_JOURNAL_DATA { MaximumSize: 32 << 20, AllocationDelta: 4 << 20 };
            let mut n = 0;
            unsafe { DeviceIoControl(HANDLE(self.file.as_raw_handle()), FSCTL_CREATE_USN_JOURNAL, Some(&new as *const _ as _), size_of_val(&new) as u32, None, 0, Some(&mut n), None)?; }
            self.ask::<(), _>(FSCTL_QUERY_USN_JOURNAL, None)
        })
    }

    /// Reads the whole table. Changes made meanwhile come with the first `catch_up`, because the mark is
    /// taken before.
    pub fn read_all(&self, stop: &dyn Fn() -> bool) -> windows::core::Result<(Index, Mark)> {
        let info: NTFS_VOLUME_DATA_BUFFER = self.ask::<(), _>(FSCTL_GET_NTFS_VOLUME_DATA, None)?;
        let journal = self.journal()?;
        let mark = Mark { volume: info.VolumeSerialNumber as u64, journal: journal.UsnJournalID, next: journal.NextUsn, read_at: super::now() };
        let mut x = Index::new((info.MftValidDataLength / (info.BytesPerFileRecordSegment as i64).max(1)).max(0) as usize);
        let mut ask = MFT_ENUM_DATA_V0 { StartFileReferenceNumber: 0, LowUsn: 0, HighUsn: i64::MAX };
        let mut buf = vec![0u64; 1 << 17]; // 1 MB, aligned for the records
        loop {
            if stop() { return Err(ERROR_CANCELLED.to_hresult().into()); }
            let mut n = 0;
            let r = unsafe {
                DeviceIoControl(HANDLE(self.file.as_raw_handle()), FSCTL_ENUM_USN_DATA, Some(&ask as *const _ as _), size_of_val(&ask) as u32,
                    Some(buf.as_mut_ptr() as _), (buf.len() * 8) as u32, Some(&mut n), None)
            };
            match r {
                Err(e) if e.code() == ERROR_HANDLE_EOF.to_hresult() => break,
                r => r?,
            }
            let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, n as usize) };
            let Some(next) = records(bytes, |r| if let (Some(rec), Some(parent)) = (index::record(r.file), index::record(r.folder)) { x.put(rec, parent, &r.name, r.flags()) }) else { break };
            if next <= ask.StartFileReferenceNumber { break; }
            ask.StartFileReferenceNumber = next;
        }
        x.tidy();
        Ok((x, mark))
    }

    /// Applies everything that happened since the mark. Takes a few milliseconds normally.
    pub fn catch_up(&self, x: &mut Index, m: &mut Mark) -> Result<(), Lost> {
        let j: USN_JOURNAL_DATA_V0 = self.ask::<(), _>(FSCTL_QUERY_USN_JOURNAL, None).map_err(|_| Lost)?;
        if j.UsnJournalID != m.journal || m.next < j.FirstUsn || m.next > j.NextUsn { return Err(Lost); }
        let mut buf = vec![0u64; 1 << 13];
        // up to where the journal was at the start: a busy drive must not hold up the answer
        while m.next < j.NextUsn {
            let ask = READ_USN_JOURNAL_DATA_V0 { StartUsn: m.next, ReasonMask: REASONS, ReturnOnlyOnClose: 0, Timeout: 0, BytesToWaitFor: 0, UsnJournalID: m.journal };
            let mut n = 0;
            unsafe {
                DeviceIoControl(HANDLE(self.file.as_raw_handle()), FSCTL_READ_USN_JOURNAL, Some(&ask as *const _ as _), size_of_val(&ask) as u32,
                    Some(buf.as_mut_ptr() as _), (buf.len() * 8) as u32, Some(&mut n), None).map_err(|_| Lost)?;
            }
            let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, n as usize) };
            let next = records(bytes, |r| apply(x, &r)).ok_or(Lost)? as i64;
            if next <= m.next { break; }
            m.next = next;
        }
        Ok(())
    }

    /// The drive with this list is still the same one.
    pub fn serial(&self) -> Option<u64> {
        self.ask::<(), NTFS_VOLUME_DATA_BUFFER>(FSCTL_GET_NTFS_VOLUME_DATA, None).ok().map(|i| i.VolumeSerialNumber as u64)
    }
}

pub struct Record { pub file: u64, pub folder: u64, pub reason: u32, pub attrs: u32, pub name: String }

impl Record {
    fn flags(&self) -> u8 {
        let has = |f: FILE_FLAGS_AND_ATTRIBUTES| self.attrs & f.0 != 0;
        (if has(FILE_ATTRIBUTE_DIRECTORY) { index::DIR | if has(FILE_ATTRIBUTE_REPARSE_POINT) { index::LINK } else { 0 } } else { 0 })
            | if has(FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) { index::HIDDEN } else { 0 }
    }
}

pub fn apply(x: &mut Index, r: &Record) {
    let (Some(rec), Some(folder)) = (index::record(r.file), index::record(r.folder)) else { return };
    if r.reason & USN_REASON_FILE_DELETE != 0 { x.remove(rec); }
    // the old name of a file that is being renamed; the new one follows
    else if r.reason & USN_REASON_RENAME_OLD_NAME != 0 && r.reason & USN_REASON_RENAME_NEW_NAME == 0 {}
    else { x.put(rec, folder, &r.name, r.flags()); }
}

/// Goes through an answer of the drive: the place to go on from (8 bytes), then USN_RECORD_V2 entries.
pub fn records(b: &[u8], mut each: impl FnMut(Record)) -> Option<u64> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let u64_at = |i: usize| Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?));
    let next = u64_at(0)?;
    let mut at = 8;
    let mut name = Vec::new();
    while at + 60 <= b.len() {
        let len = u32_at(at)? as usize;
        if len < 60 || at + len > b.len() { break; }
        if u16_at(at + 4)? == 2 {
            let (n, off) = (u16_at(at + 56)? as usize, u16_at(at + 58)? as usize);
            if off + n <= len {
                name.clear();
                name.extend(b[at + off..at + off + n].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
                each(Record { file: u64_at(at + 8)?, folder: u64_at(at + 16)?, reason: u32_at(at + 40)?, attrs: u32_at(at + 52)?, name: String::from_utf16_lossy(&name) });
            }
        }
        at += len;
    }
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::ROOT;

    fn rec(file: u64, folder: u64, reason: u32, attrs: u32, name: &str) -> Vec<u8> {
        let n: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let len = (60 + n.len()).next_multiple_of(8);
        let mut b = Vec::new();
        b.extend((len as u32).to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        for v in [file, folder, 1, 0] { b.extend(v.to_le_bytes()); }
        for v in [reason, 0, 0, attrs] { b.extend(v.to_le_bytes()); }
        b.extend((n.len() as u16).to_le_bytes());
        b.extend(60u16.to_le_bytes());
        b.extend(n);
        b.resize(len, 0);
        b
    }

    /// Checks our reading against the layout in Windows' own headers.
    #[test]
    fn layout() {
        assert_eq!((std::mem::offset_of!(USN_RECORD_V2, Reason), std::mem::offset_of!(USN_RECORD_V2, FileAttributes), std::mem::offset_of!(USN_RECORD_V2, FileNameLength), std::mem::offset_of!(USN_RECORD_V2, FileName)), (40, 52, 56, 60));
    }

    #[test]
    fn journal_of_a_file() {
        let s = 3u64 << 48; // how often the record was used: must not matter
        let mut b = 77u64.to_le_bytes().to_vec();
        for r in [
            rec(s | 30, ROOT as u64, USN_REASON_FILE_CREATE, 0x10, "Ordner"),
            rec(s | 31, s | 30, USN_REASON_FILE_CREATE, 0x20, "alt.txt"),
            rec(s | 31, s | 30, USN_REASON_RENAME_OLD_NAME, 0x20, "alt.txt"),
            rec(s | 31, ROOT as u64, USN_REASON_RENAME_NEW_NAME | USN_REASON_CLOSE, 0x22, "neu – ü.txt"),
            rec(s | 32, ROOT as u64, USN_REASON_FILE_CREATE, 0x20, "weg"),
            rec(s | 32, ROOT as u64, USN_REASON_FILE_CREATE | USN_REASON_FILE_DELETE | USN_REASON_CLOSE, 0x20, "weg"),
        ] { b.extend(r); }
        let mut x = Index::new(0);
        assert_eq!(records(&b, |r| apply(&mut x, &r)), Some(77));
        assert_eq!((x.len(), x.path(31).as_deref(), x.path(32)), (2, Some("neu – ü.txt"), None));
        assert!(x.get(31).unwrap().is_hidden() && x.get(30).unwrap().is_dir());
        // cut off in the middle: no crash
        for n in 0..b.len() { records(&b[..n], |_| ()); }
    }
}
