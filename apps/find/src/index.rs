//! The names of all files on one drive.
//!
//! A file is known by its record number in the drive's file table (MFT). Two arrays, indexed by that
//! number, hold the record of its folder and where its name is; the names lie one after the other in
//! one block. That is 8 bytes per record plus the name and 3 bytes.

/// Record number of the drive's root folder on NTFS.
pub const ROOT: u32 = 5;
/// Records below this are NTFS's own files ($MFT, $Bitmap, …).
const FIRST_USER: u32 = 16;
/// `$Extend`, the folder with more of NTFS's own files.
const EXTEND: u32 = 11;
/// Far more records than any real drive has; a higher number is ignored instead of filling the memory.
const MAX_RECORD: u64 = 1 << 29;

pub const DIR: u8 = 1;
/// Hidden or system, both of which Cosmos Files hides.
pub const HIDDEN: u8 = 2;
/// The name has characters outside ASCII.
pub const WIDE: u8 = 4;
/// A folder that may lead somewhere else (junction, mounted drive; also OneDrive's folders).
pub const LINK: u8 = 8;

const HEAD: usize = 3;

#[derive(Default)]
pub struct Index {
    pub(crate) parent: Vec<u32>,
    /// Position of the entry in `names`; 0 = no such file.
    pub(crate) at: Vec<u32>,
    /// flags, length (2 bytes), name in UTF-8. The byte at 0 is unused.
    pub(crate) names: Vec<u8>,
    pub(crate) count: u32,
    /// Bytes of `names` that belong to files that are gone.
    pub(crate) waste: usize,
}

#[derive(Clone, Copy)]
pub struct Item<'a> { pub parent: u32, pub flags: u8, pub name: &'a str }

impl Item<'_> {
    pub fn is_dir(&self) -> bool { self.flags & DIR != 0 }
    pub fn is_hidden(&self) -> bool { self.flags & HIDDEN != 0 }
}

/// The record number in a file reference (the upper 16 bits count how often it was reused).
pub fn record(reference: u64) -> Option<u32> {
    let n = reference & 0xFFFF_FFFF_FFFF;
    (n < MAX_RECORD).then_some(n as u32)
}

impl Index {
    /// `records`: how many the drive has, if known, so the arrays don't grow in steps.
    pub fn new(records: usize) -> Index {
        let n = records.min(MAX_RECORD as usize);
        let mut names = Vec::with_capacity(1 + n * 28);
        names.push(0);
        Index { parent: Vec::with_capacity(n), at: Vec::with_capacity(n), names, count: 0, waste: 0 }
    }

    pub fn len(&self) -> usize { self.count as usize }
    pub fn is_empty(&self) -> bool { self.count == 0 }
    pub fn records(&self) -> u32 { self.at.len() as u32 }
    pub fn memory(&self) -> usize { self.parent.capacity() * 4 + self.at.capacity() * 4 + self.names.capacity() }

    /// A file is there with this name in this folder, new or changed.
    pub fn put(&mut self, rec: u32, parent: u32, name: &str, flags: u8) {
        // the root is the end of every path, not an entry; NTFS's own files never show
        if rec < FIRST_USER || parent == EXTEND || name.is_empty() || name.len() > u16::MAX as usize { return; }
        let flags = (flags & (DIR | HIDDEN | LINK)) | if name.is_ascii() { 0 } else { WIDE };
        let i = rec as usize;
        if i >= self.at.len() {
            grow(&mut self.parent, i + 1);
            grow(&mut self.at, i + 1);
        }
        self.parent[i] = parent;
        if let Some(old) = self.get(rec) {
            if old.name == name { // renamed into another folder, or only its attributes changed
                let at = self.at[i] as usize;
                self.names[at] = flags;
                return;
            }
        }
        self.drop_entry(i);
        let at = self.names.len();
        if at > u32::MAX as usize - (1 << 17) { return; } // 4 GB of names: can't happen on a real drive
        self.names.push(flags);
        self.names.extend_from_slice(&(name.len() as u16).to_le_bytes());
        self.names.extend_from_slice(name.as_bytes());
        self.at[i] = at as u32;
        self.count += 1;
        if self.waste > 4 << 20 && self.waste * 5 > self.names.len() { self.tidy(); }
    }

    pub fn remove(&mut self, rec: u32) { if (rec as usize) < self.at.len() { self.drop_entry(rec as usize); } }

    fn drop_entry(&mut self, i: usize) {
        let at = self.at[i] as usize;
        if at == 0 { return; }
        self.waste += HEAD + self.name_len(at);
        self.at[i] = 0;
        self.count -= 1;
    }

    #[inline]
    fn name_len(&self, at: usize) -> usize { u16::from_le_bytes([self.names[at + 1], self.names[at + 2]]) as usize }

    /// Flags and name as bytes, for the search loop.
    #[inline]
    pub(crate) fn raw(&self, i: usize) -> Option<(u8, &[u8])> {
        let at = self.at[i] as usize;
        if at == 0 { return None; }
        Some((self.names[at], &self.names[at + HEAD..at + HEAD + self.name_len(at)]))
    }

    pub fn get(&self, rec: u32) -> Option<Item<'_>> {
        let i = rec as usize;
        if i >= self.at.len() { return None; }
        let (flags, name) = self.raw(i)?;
        Some(Item { parent: self.parent[i], flags, name: std::str::from_utf8(name).ok()? })
    }

    /// Closes the gaps that deleted and renamed files left, and gives spare memory back.
    pub fn tidy(&mut self) {
        let mut names = Vec::with_capacity(self.names.len() - self.waste + (1 << 20));
        names.push(0);
        for i in 0..self.at.len() {
            let at = self.at[i] as usize;
            if at == 0 { continue; }
            let end = at + HEAD + self.name_len(at);
            self.at[i] = names.len() as u32;
            names.extend_from_slice(&self.names[at..end]);
        }
        self.names = names;
        self.waste = 0;
        self.parent.shrink_to(self.parent.len() + (1 << 14));
        self.at.shrink_to(self.at.len() + (1 << 14));
    }

    /// Path from the root folder, with `\` between the parts and none in front. `None` when a folder
    /// on the way isn't known.
    pub fn path(&self, rec: u32) -> Option<String> {
        let mut parts = Vec::new();
        let mut at = rec;
        while at != ROOT {
            let e = self.get(at)?;
            parts.push(e.name);
            at = e.parent;
            if parts.len() > 512 { return None; }
        }
        parts.reverse();
        Some(parts.join("\\"))
    }

    /// The folder with this path below the root ("" = the root itself), upper and lower case alike.
    pub fn find_dir(&self, path: &str) -> Option<u32> {
        let mut dir = ROOT;
        for part in path.split(['\\', '/']).filter(|p| !p.is_empty()) {
            let want = part.to_lowercase();
            dir = (0..self.at.len()).find(|&i| {
                self.parent[i] == dir && self.get(i as u32).is_some_and(|e| e.is_dir() && (e.name.eq_ignore_ascii_case(part) || e.flags & WIDE != 0 && e.name.to_lowercase() == want))
            })? as u32;
        }
        Some(dir)
    }

    /// The folder is a link to a place this list doesn't have. (OneDrive's folders are marked like links
    /// too, but what is in them is really there.)
    pub fn leads_away(&self, rec: u32) -> bool {
        self.get(rec).is_some_and(|e| e.flags & LINK != 0) && !(0..self.at.len()).any(|i| self.parent[i] == rec && self.at[i] != 0)
    }

    /// Everything in `at` points inside `names` at a whole UTF-8 name (checked after loading from disk).
    pub(crate) fn check(&self) -> bool {
        if self.names.first() != Some(&0) || self.parent.len() != self.at.len() { return false; }
        let mut n = 0u32;
        for &at in &self.at {
            let at = at as usize;
            if at == 0 { continue; }
            if at + HEAD > self.names.len() { return false; }
            let end = at + HEAD + self.name_len(at);
            if end > self.names.len() || std::str::from_utf8(&self.names[at + HEAD..end]).is_err() { return false; }
            n += 1;
        }
        n == self.count
    }
}

fn grow(v: &mut Vec<u32>, len: usize) {
    if len > v.capacity() { v.reserve_exact(len - v.len() + (len / 8).max(1 << 14)); }
    v.resize(len, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_move_rename_remove() {
        let mut x = Index::new(0);
        x.put(40, ROOT, "Users", DIR);
        x.put(41, 40, "Mia", DIR);
        x.put(50, 41, "Größe.txt", 0);
        assert_eq!(x.path(50).as_deref(), Some("Users\\Mia\\Größe.txt"));
        x.put(50, 40, "Größe.txt", HIDDEN);
        assert_eq!((x.path(50).as_deref(), x.len(), x.waste), (Some("Users\\Größe.txt"), 3, 0));
        assert!(x.get(50).unwrap().is_hidden());
        x.put(50, 40, "b.txt", 0);
        x.put(41, 40, "Mía", DIR);
        assert_eq!((x.find_dir("users\\MÍA"), x.find_dir(""), x.find_dir("users\\b.txt")), (Some(41), Some(ROOT), None));
        x.remove(40);
        x.remove(40);
        x.remove(9_999_999);
        assert_eq!((x.path(50), x.len()), (None, 2));
        x.tidy();
        assert_eq!((x.get(50).unwrap().name, x.waste), ("b.txt", 0));
        assert!(x.check());
    }

    #[test]
    fn own_files_of_ntfs_and_loops() {
        let mut x = Index::new(0);
        x.put(0, ROOT, "$MFT", HIDDEN);
        x.put(ROOT, ROOT, ".", DIR);
        x.put(30, EXTEND, "$UsnJrnl", HIDDEN);
        assert!(x.is_empty());
        x.put(20, 21, "a", DIR);
        x.put(21, 20, "b", DIR);
        assert_eq!(x.path(20), None);
        x.put(60, ROOT, "Link", DIR | LINK);
        x.put(61, ROOT, "OneDrive", DIR | LINK);
        x.put(62, 61, "a.txt", 0);
        assert_eq!((x.leads_away(60), x.leads_away(61), x.leads_away(ROOT)), (true, false, false));
        assert_eq!((record(0x0003_0000_0000_0032), record(0xFFFF_FFFF_FFFF)), (Some(50), None));
    }
}
