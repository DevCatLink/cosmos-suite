//! The list of one drive as a file, so a restart of Windows needn't read the whole table again.
//! Only the service writes and reads it; anything unexpected in it means: read the drive again.

use std::io::{Read, Write};

use crate::index::{Index, Links};

const MAGIC: &[u8; 8] = b"CFIND\0\0\x02";

/// Where in the drive's change journal the list stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    pub volume: u64,
    pub journal: u64,
    pub next: i64,
    /// When the drive was last read completely (seconds since 1970).
    pub read_at: u64,
}

struct Sum(u64);
impl Sum {
    fn add(&mut self, b: &[u8]) {
        let mut c = b.chunks_exact(8);
        for w in &mut c { self.word(u64::from_le_bytes(w.try_into().unwrap())); }
        let mut last = [0u8; 8];
        last[..c.remainder().len()].copy_from_slice(c.remainder());
        self.word(u64::from_le_bytes(last));
    }
    fn word(&mut self, w: u64) { self.0 = (self.0 ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29); }
}

pub fn write(w: &mut impl Write, x: &Index, m: &Mark) -> std::io::Result<()> {
    let mut head = Vec::with_capacity(64);
    head.extend_from_slice(MAGIC);
    for v in [m.volume, m.journal, m.next as u64, m.read_at, x.at.len() as u64, x.names.len() as u64, x.count as u64, x.waste as u64, x.links.at.len() as u64] { head.extend_from_slice(&v.to_le_bytes()); }
    let mut sum = Sum(1);
    let mut put = |b: &[u8]| { sum.add(b); w.write_all(b) };
    put(&head)?;
    let mut buf = Vec::with_capacity(1 << 16);
    for array in [&x.parent, &x.at, &x.links.parent, &x.links.at, &x.links.of] {
        for part in array.chunks(1 << 14) {
            buf.clear();
            for v in part { buf.extend_from_slice(&v.to_le_bytes()); }
            put(&buf)?;
        }
    }
    for part in x.names.chunks(1 << 16) { put(part)?; }
    let end = sum.0.to_le_bytes();
    w.write_all(&end)
}

/// `size`: of the file, so a broken header can't ask for more memory than that.
pub fn read(r: &mut impl Read, size: u64) -> Option<(Index, Mark)> {
    let mut head = [0u8; 80];
    r.read_exact(&mut head).ok()?;
    if &head[..8] != MAGIC { return None; }
    let v = |i: usize| u64::from_le_bytes(head[8 + i * 8..16 + i * 8].try_into().unwrap());
    let (records, names, count, waste) = (v(4), v(5), v(6), v(7));
    let links = v(8);
    if records.checked_mul(8)?.checked_add(links.checked_mul(12)?)?.checked_add(names)?.checked_add(88)? != size || count > records || waste > names { return None; }
    let mut sum = Sum(1);
    sum.add(&head);
    let mut array = |r: &mut dyn Read, records: u64| -> Option<Vec<u32>> {
        let mut out = Vec::with_capacity(records as usize + (1 << 14));
        let mut buf = vec![0u8; 1 << 16];
        while out.len() < records as usize {
            let part = &mut buf[..((records as usize - out.len()) * 4).min(1 << 16)];
            r.read_exact(part).ok()?;
            sum.add(part);
            out.extend(part.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())));
        }
        Some(out)
    };
    let (parent, at) = (array(r, records)?, array(r, records)?);
    let further = Links::from_disk(array(r, links)?, array(r, links)?, array(r, links)?);
    let mut text = Vec::with_capacity(names as usize + (1 << 20));
    text.resize(names as usize, 0);
    r.read_exact(&mut text).ok()?;
    for part in text.chunks(1 << 16) { sum.add(part); }
    let mut end = [0u8; 8];
    r.read_exact(&mut end).ok()?;
    if u64::from_le_bytes(end) != sum.0 { return None; }
    let x = Index { parent, at, names: text, count: count as u32, links: further, waste: waste as usize };
    x.check().then_some((x, Mark { volume: v(0), journal: v(1), next: v(2) as i64, read_at: v(3) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{DIR, ROOT};

    #[test]
    fn round_trip_and_damage() {
        let mut x = Index::new(0);
        x.put(20, ROOT, "Users", DIR);
        x.put(70_000, 20, "Größe.txt", 0);
        x.put(70_000, 20, "b.txt", 0);
        x.put(30, 20, "one", 0);
        x.set_names(30, &[(20, "one".into()), (ROOT, "two".into())]);
        let m = Mark { volume: 7, journal: 9, next: -3, read_at: 11 };
        let mut f = Vec::new();
        write(&mut f, &x, &m).unwrap();
        let (y, n) = read(&mut &f[..], f.len() as u64).unwrap();
        assert_eq!((n, y.len(), y.waste, y.path(70_000)), (m, 3, x.waste, x.path(70_000)));
        assert_eq!((y.has_links(30), y.path(1 << 31).as_deref()), (true, Some("two")));
        for i in [0, 8, 41, 60, 100, f.len() / 2, f.len() - 30, f.len() - 1] {
            let mut g = f.clone();
            g[i] ^= 0x10;
            assert!(read(&mut &g[..], g.len() as u64).is_none(), "damage at {i} not seen");
        }
        assert!(read(&mut &f[..f.len() - 1], f.len() as u64 - 1).is_none());
    }
}
