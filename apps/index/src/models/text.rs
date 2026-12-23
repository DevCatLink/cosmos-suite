//! Text encoders:
//! - `ClipText`: multilingual CLIP text encoder (DistilBERT-multilingual → mean pool → 768→512
//!   projection) trained to land next to the CLIP image embedding of the matching photo, in 50+
//!   languages. Used for photo search.
//! - `MiniLm`: paraphrase-multilingual-MiniLM-L12-v2 sentence embeddings (384-d) for documents.

use std::path::Path;

use tokenizers::Tokenizer;

use super::bert::{Encoder, Flavor};

/// Sequence cap for both encoders (their training length).
const MAX_TOKENS: usize = 128;

fn tokenizer(p: &Path) -> Result<Tokenizer, String> {
    let mut t = Tokenizer::from_file(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let _ = t.with_truncation(Some(tokenizers::TruncationParams { max_length: MAX_TOKENS, ..Default::default() }));
    t.with_padding(None);
    Ok(t)
}

fn ids(t: &Tokenizer, s: &str) -> Result<Vec<u32>, String> {
    Ok(t.encode(s, true).map_err(|e| e.to_string())?.get_ids().to_vec())
}

pub struct ClipText { tok: Tokenizer, enc: Encoder, dense: Vec<f32> }

impl ClipText {
    pub fn available() -> bool { crate::paths::pack_dir("vision").join("mclip_text.safetensors").exists() }

    pub fn load() -> Result<ClipText, String> {
        let d = crate::paths::pack_dir("vision");
        if !Self::available() { return Err("vision pack not installed".into()); }
        let enc = Encoder::load(&d.join("mclip_text.safetensors"), Flavor::DistilBert, 12, 1e-12)?;
        let dense_file = crate::st::File::open(&d.join("mclip_dense.safetensors"))?;
        let key = dense_file.tensors.iter().find(|(_, t)| t.shape == [super::CLIP_DIM, enc.dim]).map(|(k, _)| k.clone()).ok_or("bad projection")?;
        let dense = dense_file.f32(&key).ok_or("bad projection")?;
        Ok(ClipText { tok: tokenizer(&d.join("mclip_tokenizer.json"))?, enc, dense })
    }

    /// L2-normalized 512-d embedding in CLIP image space.
    pub fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
        let pooled = self.enc.embed(&ids(&self.tok, text)?)?;
        let d = self.enc.dim;
        let mut out: Vec<f32> = (0..super::CLIP_DIM).map(|o| super::dot(&self.dense[o * d..(o + 1) * d], &pooled)).collect();
        super::l2_normalize(&mut out, super::CLIP_DIM);
        Ok(out)
    }
}

pub const MINILM_DIM: usize = 384;

pub struct MiniLm { tok: Tokenizer, enc: Encoder }

impl MiniLm {
    pub fn available() -> bool { crate::paths::pack_dir("text").join("minilm.safetensors").exists() }

    pub fn load() -> Result<MiniLm, String> {
        let d = crate::paths::pack_dir("text");
        if !Self::available() { return Err("text pack not installed".into()); }
        Ok(MiniLm { tok: tokenizer(&d.join("minilm_tokenizer.json"))?, enc: Encoder::load(&d.join("minilm.safetensors"), Flavor::Bert, 12, 1e-12)? })
    }

    pub fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
        let mut v = self.enc.embed(&ids(&self.tok, text)?)?;
        super::l2_normalize(&mut v, MINILM_DIM);
        Ok(v)
    }
}

/// Cut a document into ~600-character passages on sentence boundaries (MiniLM reads 128 tokens).
pub fn chunks(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for s in crate::summarize::sentences(text) {
        if !cur.is_empty() && cur.len() + s.len() > 600 {
            out.push(std::mem::take(&mut cur));
            if out.len() >= max { return out; }
        }
        if !cur.is_empty() { cur.push(' '); }
        cur.push_str(&s);
    }
    if !cur.trim().is_empty() && out.len() < max { out.push(cur); }
    out
}
