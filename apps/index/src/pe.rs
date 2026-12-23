//! Minimal PE reader for the NPU smoke test: export names, imported DLLs (normal + delay-load) and
//! embedded ASCII strings of Qualcomm's DLLs, read from the file (nothing is executed). Used to find
//! the calculator stub's entry points and the FastRPC URIs the stubs open, and to name a missing
//! dependency (e.g. the Visual C++ runtime) instead of a bare "module not found".

pub struct Pe {
    pub machine: u16,
    pub exports: Vec<String>,
    pub imports: Vec<String>,
    /// (dll, imported function names; "#<n>" for ordinals), normal and delay-load imports.
    pub import_fns: Vec<(String, Vec<String>)>,
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> { b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]])) }
fn u32_at(b: &[u8], o: usize) -> Option<u32> { b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())) }

fn cstr_at(b: &[u8], o: usize) -> Option<String> {
    let s = b.get(o..)?;
    let end = s.iter().position(|&c| c == 0)?;
    Some(String::from_utf8_lossy(&s[..end]).into_owned())
}

pub fn parse(b: &[u8]) -> Result<Pe, String> {
    if b.get(..2) != Some(b"MZ") { return Err("not a PE file".into()); }
    let pe = u32_at(b, 0x3c).ok_or("truncated")? as usize;
    if b.get(pe..pe + 4) != Some(b"PE\0\0") { return Err("no PE header".into()); }
    let coff = pe + 4;
    let machine = u16_at(b, coff).ok_or("truncated")?;
    let nsec = u16_at(b, coff + 2).ok_or("truncated")? as usize;
    let opt_size = u16_at(b, coff + 16).ok_or("truncated")? as usize;
    let opt = coff + 20;
    let dd = match u16_at(b, opt).ok_or("truncated")? { 0x20b => opt + 112, 0x10b => opt + 96, m => return Err(format!("unknown optional header {m:#x}")) };
    let sections: Vec<(u32, u32, u32)> = (0..nsec).filter_map(|i| {
        let s = opt + opt_size + i * 40;
        Some((u32_at(b, s + 12)?, u32_at(b, s + 8)?.max(u32_at(b, s + 16)?), u32_at(b, s + 20)?)) // (va, size, raw ptr)
    }).collect();
    let off = |rva: u32| sections.iter().find(|(va, sz, _)| rva >= *va && rva < va + sz).map(|(va, _, raw)| (rva - va + raw) as usize);
    let dir = |i: usize| (u32_at(b, dd + i * 8).unwrap_or(0), u32_at(b, dd + i * 8 + 4).unwrap_or(0));

    let mut exports = Vec::new();
    let (rva, sz) = dir(0);
    if sz > 0 && let Some(e) = off(rva) {
        let n = u32_at(b, e + 24).unwrap_or(0) as usize;
        if let Some(names) = u32_at(b, e + 32).and_then(off) {
            for i in 0..n.min(100_000) {
                if let Some(s) = u32_at(b, names + i * 4).and_then(off).and_then(|o| cstr_at(b, o)) { exports.push(s); }
            }
        }
    }
    let pe64 = u16_at(b, opt) == Some(0x20b);
    // names behind an import lookup table (u64 entries on PE32+, u32 on PE32; high bit = ordinal)
    let thunk_names = |table_rva: u32| -> Vec<String> {
        let mut out = Vec::new();
        let Some(mut t) = off(table_rva) else { return out };
        loop {
            let (v, ord_bit, step) = if pe64 {
                let Some(v) = b.get(t..t + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap())) else { break };
                (v, 1u64 << 63, 8)
            } else {
                let Some(v) = u32_at(b, t) else { break };
                (v as u64, 1u64 << 31, 4)
            };
            if v == 0 || out.len() > 5000 { break; }
            if v & ord_bit != 0 { out.push(format!("#{}", v & 0xFFFF)); }
            else if let Some(n) = off(v as u32).and_then(|o| cstr_at(b, o + 2)) { out.push(n); }
            t += step;
        }
        out
    };
    let mut imports = Vec::new();
    let mut import_fns = Vec::new();
    let (rva, sz) = dir(1);
    if sz > 0 && let Some(mut d) = off(rva) {
        while let Some(name_rva) = u32_at(b, d + 12) {
            if name_rva == 0 { break; }
            if let Some(s) = off(name_rva).and_then(|o| cstr_at(b, o)) {
                let ilt = u32_at(b, d).filter(|&r| r != 0).or_else(|| u32_at(b, d + 16)).unwrap_or(0);
                import_fns.push((s.clone(), thunk_names(ilt)));
                imports.push(s);
            }
            d += 20;
        }
    }
    let (rva, sz) = dir(13);
    if sz > 0 && let Some(mut d) = off(rva) {
        while let Some(name_rva) = u32_at(b, d + 4) {
            if name_rva == 0 { break; }
            if let Some(s) = off(name_rva).and_then(|o| cstr_at(b, o)) {
                import_fns.push((s.clone(), u32_at(b, d + 16).map(thunk_names).unwrap_or_default()));
                imports.push(format!("{s} (delay-load)"));
            }
            d += 32;
        }
    }
    Ok(Pe { machine, exports, imports, import_fns })
}

/// Functions `pe` imports from `dll` (case-insensitive name match).
pub fn imports_from<'a>(pe: &'a Pe, dll: &str) -> Vec<&'a str> {
    pe.import_fns.iter().filter(|(d, _)| d.eq_ignore_ascii_case(dll)).flat_map(|(_, f)| f.iter().map(String::as_str)).collect()
}

/// Printable ASCII runs (≥ 6 chars) that contain `needle` (case-insensitive), deduplicated.
pub fn strings_with(b: &[u8], needle: &str) -> Vec<String> {
    let needle = needle.to_ascii_lowercase();
    let mut out: Vec<String> = Vec::new();
    let mut start = None;
    for (i, &c) in b.iter().chain(std::iter::once(&0u8)).enumerate() {
        let printable = (0x20..0x7f).contains(&c);
        match (printable, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= 6 {
                    let t = String::from_utf8_lossy(&b[s..i]).into_owned();
                    if t.to_ascii_lowercase().contains(&needle) && !out.contains(&t) { out.push(t); }
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}
