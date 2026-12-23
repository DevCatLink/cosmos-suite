//! Minimal safetensors reading/writing: validate downloads and convert them on the laptop
//! (keep only the tensors we need, f32 → f16). Streaming through a memory map, so converting a
//! 600 MB file needs no extra RAM.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub struct TensorInfo {
    pub dtype: String,
    pub shape: Vec<usize>,
    /// Byte range inside the data section.
    pub start: usize,
    pub end: usize,
}

pub struct File {
    map: memmap2::Mmap,
    data_start: usize,
    pub tensors: BTreeMap<String, TensorInfo>,
}

fn dtype_size(d: &str) -> Option<usize> {
    Some(match d { "F64" | "I64" | "U64" => 8, "F32" | "I32" | "U32" => 4, "F16" | "BF16" | "I16" | "U16" => 2, "I8" | "U8" | "BOOL" | "F8_E4M3" | "F8_E5M2" => 1, _ => return None })
}

impl File {
    /// Open and validate: header parses, every tensor lies inside the file and has the size its
    /// shape and dtype say. This is the on-device check for files without a recorded hash.
    pub fn open(path: &Path) -> Result<File, String> {
        let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let map = unsafe { memmap2::Mmap::map(&f) }.map_err(|e| e.to_string())?;
        if map.len() < 8 { return Err(format!("{} is not a safetensors file", path.display())); }
        let n = u64::from_le_bytes(map[..8].try_into().unwrap()) as usize;
        if n > 100 << 20 || 8 + n > map.len() { return Err(format!("{}: bad safetensors header", path.display())); }
        let header: Value = serde_json::from_slice(&map[8..8 + n]).map_err(|e| format!("{}: bad header: {e}", path.display()))?;
        let data_start = 8 + n;
        let data_len = map.len() - data_start;
        let mut tensors = BTreeMap::new();
        for (k, v) in header.as_object().ok_or("bad header")? {
            if k == "__metadata__" { continue; }
            let dtype = v["dtype"].as_str().ok_or("bad dtype")?.to_string();
            let shape: Vec<usize> = v["shape"].as_array().ok_or("bad shape")?.iter().map(|x| x.as_u64().unwrap_or(0) as usize).collect();
            let off = v["data_offsets"].as_array().filter(|o| o.len() == 2).ok_or("bad offsets")?;
            let (start, end) = (off[0].as_u64().unwrap_or(u64::MAX) as usize, off[1].as_u64().unwrap_or(u64::MAX) as usize);
            let elems: usize = shape.iter().product();
            let sz = dtype_size(&dtype).ok_or_else(|| format!("unknown dtype {dtype}"))?;
            if start > end || end > data_len || end - start != elems * sz {
                return Err(format!("{}: tensor {k} is damaged (file truncated?)", path.display()));
            }
            tensors.insert(k.clone(), TensorInfo { dtype, shape, start, end });
        }
        Ok(File { map, data_start, tensors })
    }

    pub fn bytes(&self, t: &TensorInfo) -> &[u8] { &self.map[self.data_start + t.start..self.data_start + t.end] }

    /// Tensor as f32 values (from F32, F16 or BF16).
    pub fn f32(&self, name: &str) -> Option<Vec<f32>> {
        let t = self.tensors.get(name)?;
        let b = self.bytes(t);
        Some(match t.dtype.as_str() {
            "F32" => b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect(),
            "F16" => b.chunks_exact(2).map(|c| half::f16::from_le_bytes(c.try_into().unwrap()).to_f32()).collect(),
            "BF16" => b.chunks_exact(2).map(|c| half::bf16::from_le_bytes(c.try_into().unwrap()).to_f32()).collect(),
            _ => return None,
        })
    }
}

/// Write `out` with the tensors of `src` for which `select(name)` returns Some(new name); float
/// tensors are stored as F16 when `to_f16`.
pub fn convert(src: &File, out: &Path, to_f16: bool, select: impl Fn(&str) -> Option<String>) -> Result<usize, String> {
    let mut plan: Vec<(String, &TensorInfo, String)> = Vec::new(); // (new name, info, out dtype)
    for (k, t) in &src.tensors {
        if let Some(nk) = select(k) {
            let od = if to_f16 && (t.dtype == "F32" || t.dtype == "BF16") { "F16".to_string() } else { t.dtype.clone() };
            plan.push((nk, t, od));
        }
    }
    if plan.is_empty() { return Err("no tensors selected".into()); }
    plan.sort_by(|a, b| a.0.cmp(&b.0));
    let mut header = serde_json::Map::new();
    header.insert("__metadata__".into(), json!({ "format": "pt", "converted_by": "GalaxyIndex" }));
    let mut off = 0usize;
    for (nk, t, od) in &plan {
        let n: usize = t.shape.iter().product::<usize>() * dtype_size(od).unwrap();
        header.insert(nk.clone(), json!({ "dtype": od, "shape": t.shape, "data_offsets": [off, off + n] }));
        off += n;
    }
    let mut h = serde_json::to_vec(&Value::Object(header)).map_err(|e| e.to_string())?;
    while (8 + h.len()) % 8 != 0 { h.push(b' '); }
    let tmp = out.with_extension("safetensors.tmp");
    let mut w = std::io::BufWriter::with_capacity(4 << 20, std::fs::File::create(&tmp).map_err(|e| e.to_string())?);
    let io = |e: std::io::Error| e.to_string();
    w.write_all(&(h.len() as u64).to_le_bytes()).map_err(io)?;
    w.write_all(&h).map_err(io)?;
    for (_, t, od) in &plan {
        let b = src.bytes(t);
        if od == &t.dtype {
            w.write_all(b).map_err(io)?;
        } else if t.dtype == "F32" {
            let mut buf = Vec::with_capacity(b.len() / 2);
            for c in b.chunks_exact(4) { buf.extend_from_slice(&half::f16::from_f32(f32::from_le_bytes(c.try_into().unwrap())).to_le_bytes()); }
            w.write_all(&buf).map_err(io)?;
        } else {
            let mut buf = Vec::with_capacity(b.len());
            for c in b.chunks_exact(2) { buf.extend_from_slice(&half::f16::from_f32(half::bf16::from_le_bytes(c.try_into().unwrap()).to_f32()).to_le_bytes()); }
            w.write_all(&buf).map_err(io)?;
        }
    }
    w.flush().map_err(io)?;
    drop(w);
    let _ = std::fs::remove_file(out);
    std::fs::rename(&tmp, out).map_err(|e| e.to_string())?;
    Ok(plan.len())
}
