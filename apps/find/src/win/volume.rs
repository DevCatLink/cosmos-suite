//! Reads the names of all files of an NTFS drive, and what changed since. It never writes to the drive;
//! only if the drive has no change journal yet, Windows is asked to keep one (C: always has one).

use std::collections::{HashMap, HashSet};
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

const REASONS: u32 = USN_REASON_FILE_CREATE | USN_REASON_FILE_DELETE | USN_REASON_RENAME_OLD_NAME | USN_REASON_RENAME_NEW_NAME | USN_REASON_BASIC_INFO_CHANGE | USN_REASON_HARD_LINK_CHANGE;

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
        self.further_names(&mut x, stop)?;
        x.tidy();
        Ok((x, mark))
    }

    /// `FSCTL_ENUM_USN_DATA` gives one name for each file. The others are in the file's own record, so
    /// every record is looked at once, from the last to the first.
    fn further_names(&self, x: &mut Index, stop: &dyn Fn() -> bool) -> windows::core::Result<()> {
        let mut buf = vec![0u64; 1024];
        let mut names: HashMap<u32, Vec<(u32, String)>> = HashMap::new();
        let mut n = x.records().saturating_sub(1) as u64;
        while n >= 16 {
            if n & 0xFFF == 0 && stop() { return Err(ERROR_CANCELLED.to_hresult().into()); }
            // Windows gives the next used record at or below this number
            let Some((got, rec)) = self.file_record(n, &mut buf) else { n -= 1; continue };
            if got > n { break; }
            let r = names_in(rec);
            if let Some(owner) = index::record(if r.base & 0xFFFF_FFFF_FFFF != 0 { r.base } else { got }) {
                // a second name, or names in an extra record of a file
                if r.names.len() > 1 || (r.base != 0 && !r.names.is_empty()) || (r.more && !r.names.is_empty()) { names.entry(owner).or_default().extend(r.names); }
            }
            if got == 0 { break; }
            n = got - 1;
        }
        for (rec, mut all) in names {
            let Some(e) = x.get(rec) else { continue };
            // the name we have may be in a record that has no other name
            let mine = (e.parent, e.name.to_string());
            if !all.contains(&mine) { all.push(mine); }
            if all.len() > 1 { x.set_names(rec, &all); }
        }
        Ok(())
    }

    fn file_record<'a>(&self, n: u64, buf: &'a mut [u64]) -> Option<(u64, &'a [u8])> {
        let ask = n as i64;
        let mut len = 0;
        unsafe {
            DeviceIoControl(HANDLE(self.file.as_raw_handle()), FSCTL_GET_NTFS_FILE_RECORD, Some(&ask as *const i64 as _), 8, Some(buf.as_mut_ptr() as _), (buf.len() * 8) as u32, Some(&mut len), None).ok()?;
            let b = std::slice::from_raw_parts(buf.as_ptr() as *const u8, len as usize);
            // number (8 bytes), length (4), then the record
            let n = u64::from_le_bytes(b.get(..8)?.try_into().ok()?) & 0xFFFF_FFFF_FFFF;
            let size = u32::from_le_bytes(b.get(8..12)?.try_into().ok()?) as usize;
            Some((n, b.get(12..12 + size)?))
        }
    }

    /// All names a file has now. `None` when they can't be read completely.
    fn names_now(&self, rec: u32) -> Option<Vec<(u32, String)>> {
        let mut buf = vec![0u64; 1024];
        let (got, b) = self.file_record(rec as u64, &mut buf)?;
        if got != rec as u64 { return None; }
        let r = names_in(b);
        if r.base & 0xFFFF_FFFF_FFFF != 0 || (r.more && r.extra.is_empty()) { return None; }
        let mut all = r.names;
        for e in r.extra {
            if e == rec as u64 { continue; }
            let (got, b) = self.file_record(e, &mut buf)?;
            if got != e { return None; }
            all.extend(names_in(b).names);
        }
        (!all.is_empty()).then_some(all)
    }

    /// Applies everything that happened since the mark. Takes a few milliseconds normally.
    pub fn catch_up(&self, x: &mut Index, m: &mut Mark) -> Result<(), Lost> {
        let j: USN_JOURNAL_DATA_V0 = self.ask::<(), _>(FSCTL_QUERY_USN_JOURNAL, None).map_err(|_| Lost)?;
        if j.UsnJournalID != m.journal || m.next < j.FirstUsn || m.next > j.NextUsn { return Err(Lost); }
        let mut buf = vec![0u64; 1 << 13];
        let mut linked = HashSet::new();
        // up to where the journal was at the start: a busy drive must not hold up the answer
        while m.next < j.NextUsn {
            let ask = READ_USN_JOURNAL_DATA_V0 { StartUsn: m.next, ReasonMask: REASONS, ReturnOnlyOnClose: 0, Timeout: 0, BytesToWaitFor: 0, UsnJournalID: m.journal };
            let mut n = 0;
            unsafe {
                DeviceIoControl(HANDLE(self.file.as_raw_handle()), FSCTL_READ_USN_JOURNAL, Some(&ask as *const _ as _), size_of_val(&ask) as u32,
                    Some(buf.as_mut_ptr() as _), (buf.len() * 8) as u32, Some(&mut n), None).map_err(|_| Lost)?;
            }
            let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, n as usize) };
            let next = records(bytes, |r| if let Some(rec) = apply(x, &r) { linked.insert(rec); }).ok_or(Lost)? as i64;
            if next <= m.next { break; }
            m.next = next;
        }
        for rec in linked { if x.get(rec).is_some() && let Some(all) = self.names_now(rec) { x.set_names(rec, &all); } }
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

/// The answer is a file whose names must be read again, because it has or had more than one.
pub fn apply(x: &mut Index, r: &Record) -> Option<u32> {
    let (rec, folder) = (index::record(r.file)?, index::record(r.folder)?);
    if r.reason & USN_REASON_FILE_DELETE != 0 { x.remove(rec); return None; }
    if r.reason & USN_REASON_HARD_LINK_CHANGE != 0 || x.has_links(rec) {
        if x.get(rec).is_none() { x.put(rec, folder, &r.name, r.flags()); }
        return Some(rec);
    }
    // the old name of a file that is being renamed; the new one follows
    if r.reason & USN_REASON_RENAME_OLD_NAME != 0 && r.reason & USN_REASON_RENAME_NEW_NAME == 0 {}
    else { x.put(rec, folder, &r.name, r.flags()); }
    None
}

#[derive(Default)]
struct Names {
    names: Vec<(u32, String)>,
    /// Not 0: this record is an extra one of that file.
    base: u64,
    /// The file has extra records.
    more: bool,
    /// The extra records that hold names, as far as this record says so.
    extra: Vec<u64>,
}

/// Reads the names in one record of the drive's table (NTFS "FILE" record, attributes 0x20 and 0x30).
fn names_in(b: &[u8]) -> Names {
    let u16_at = |i: usize| b.get(i..i + 2).map_or(0, |v| u16::from_le_bytes([v[0], v[1]])) as usize;
    let u32_at = |i: usize| b.get(i..i + 4).map_or(0, |v| u32::from_le_bytes(v.try_into().unwrap())) as usize;
    let u64_at = |i: usize| b.get(i..i + 8).map_or(0, |v| u64::from_le_bytes(v.try_into().unwrap()));
    let mut r = Names::default();
    if b.get(..4) != Some(b"FILE") || u16_at(0x16) & 1 == 0 { return r; }
    r.base = u64_at(0x20);
    let mut at = u16_at(0x14);
    while at + 24 <= b.len() {
        let (kind, len) = (u32_at(at), u32_at(at + 4));
        if kind == 0xFFFF_FFFF || len < 24 || at + len > b.len() { break; }
        let inside = b[at + 8] == 0;
        let (size, from) = (u32_at(at + 16), at + u16_at(at + 20));
        let content = if inside && from + size <= at + len { &b[from..from + size] } else { &[] };
        if kind == 0x20 {
            r.more = true;
            let mut e = 0;
            while e + 24 <= content.len() {
                let kind = u32::from_le_bytes(content[e..e + 4].try_into().unwrap());
                let step = u16::from_le_bytes([content[e + 4], content[e + 5]]) as usize;
                let rec = u64::from_le_bytes(content[e + 16..e + 24].try_into().unwrap()) & 0xFFFF_FFFF_FFFF;
                if kind == 0x30 && !r.extra.contains(&rec) { r.extra.push(rec); }
                if step < 24 { break; }
                e += step;
            }
        }
        // 66 bytes, then the name; the kind of name 2 is the short one from DOS times (PROGRA~1)
        if kind == 0x30 && content.len() >= 66 && content[65] != 2 && content.len() >= 66 + content[64] as usize * 2 {
            let name: Vec<u16> = content[66..66 + content[64] as usize * 2].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            if let Some(folder) = index::record(u64::from_le_bytes(content[..8].try_into().unwrap())) { r.names.push((folder, String::from_utf16_lossy(&name))); }
        }
        at += len;
    }
    r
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

    /// A record as NTFS writes it: an attribute list (optional) and names.
    fn file(base: u64, extra: &[u64], names: &[(u64, u8, &str)]) -> Vec<u8> {
        let mut b = vec![0u8; 0x38];
        b[..4].copy_from_slice(b"FILE");
        b[0x14] = 0x38;
        b[0x16] = 1;
        b[0x20..0x28].copy_from_slice(&base.to_le_bytes());
        let mut attr = |kind: u32, content: Vec<u8>| {
            let len = (24 + content.len()).next_multiple_of(8);
            let mut a = vec![0u8; len];
            a[..4].copy_from_slice(&kind.to_le_bytes());
            a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
            a[16..20].copy_from_slice(&(content.len() as u32).to_le_bytes());
            a[20] = 24;
            a[24..24 + content.len()].copy_from_slice(&content);
            b.extend(a);
        };
        if !extra.is_empty() {
            attr(0x20, extra.iter().flat_map(|e| { let mut l = vec![0u8; 32]; l[0] = 0x30; l[4] = 32; l[16..24].copy_from_slice(&e.to_le_bytes()); l }).collect());
        }
        for (folder, kind, name) in names {
            let mut c = vec![0u8; 66];
            c[..8].copy_from_slice(&folder.to_le_bytes());
            (c[64], c[65]) = (name.encode_utf16().count() as u8, *kind);
            c.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            attr(0x30, c);
        }
        b.extend(0xFFFF_FFFFu32.to_le_bytes());
        b.extend([0; 4]);
        b
    }

    #[test]
    fn names_of_a_record() {
        let s = 9u64 << 48;
        let b = file(0, &[s | 77], &[(s | 40, 1, "notepad – ü.exe"), (s | 40, 2, "NOTEPA~1.EXE"), (s | 41, 0, "notepad.exe")]);
        let r = names_in(&b);
        assert_eq!(r.names, [(40, "notepad – ü.exe".to_string()), (41, "notepad.exe".into())]);
        assert_eq!((r.base, r.more, r.extra), (0, true, vec![77]));
        assert_eq!(names_in(&file(s | 30, &[], &[(41, 3, "x")])).base, s | 30);
        for n in 0..b.len() { names_in(&b[..n]); }
        // nonsense in any byte: no crash
        for i in 0..b.len() { for v in [0, 1, 0x7F, 0xFF] { let mut c = b.clone(); c[i] = v; names_in(&c); } }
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
        assert_eq!(records(&b, |r| { apply(&mut x, &r); }), Some(77));
        assert_eq!((x.len(), x.path(31).as_deref(), x.path(32)), (2, Some("neu – ü.txt"), None));
        assert!(x.get(31).unwrap().is_hidden() && x.get(30).unwrap().is_dir());
        // cut off in the middle: no crash
        for n in 0..b.len() { records(&b[..n], |_| ()); }
    }
}
