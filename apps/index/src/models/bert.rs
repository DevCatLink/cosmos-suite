//! A small BERT-family encoder (DistilBERT and BERT share the same block: self-attention → add &
//! LayerNorm → GELU MLP → add & LayerNorm; only the weight names differ).
//!
//! Written here instead of using candle-transformers' models because of RAM: both multilingual
//! encoders are mostly word-embedding table (120k-250k tokens). That table stays f16 in the
//! memory-mapped file and only the rows of the current text are read, so the query server needs
//! ~170 MB (CLIP text) + ~85 MB (MiniLM) instead of ~1 GB.

use candle_core::{D, Device, Module, Tensor};
use candle_nn::{LayerNorm, Linear};

use crate::st;

fn e(e: candle_core::Error) -> String { e.to_string() }

struct Layer {
    q: Linear, k: Linear, v: Linear, o: Linear,
    ln1: LayerNorm,
    up: Linear, down: Linear,
    ln2: LayerNorm,
}

pub struct Encoder {
    file: st::File,
    word: st::TensorInfo,
    pos: Tensor,
    tok_type: Option<Tensor>,
    ln: LayerNorm,
    layers: Vec<Layer>,
    heads: usize,
    pub dim: usize,
    pub max_len: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Flavor { DistilBert, Bert }

impl Encoder {
    pub fn load(path: &std::path::Path, flavor: Flavor, heads: usize, eps: f64) -> Result<Encoder, String> {
        let file = st::File::open(path)?;
        // optional "bert." / "distilbert." prefix
        let prefix = file.tensors.keys().find(|k| k.ends_with("embeddings.word_embeddings.weight"))
            .map(|k| k.trim_end_matches("embeddings.word_embeddings.weight").to_string()).ok_or("not a BERT model")?;
        let t = |name: &str| -> Result<Tensor, String> {
            let full = format!("{prefix}{name}");
            let info = file.tensors.get(&full).ok_or_else(|| format!("missing tensor {full}"))?;
            let v = file.f32(&full).ok_or_else(|| format!("bad tensor {full}"))?;
            Tensor::from_vec(v, info.shape.clone(), &Device::Cpu).map_err(e)
        };
        let lin = |n: &str| -> Result<Linear, String> { Ok(Linear::new(t(&format!("{n}.weight"))?, Some(t(&format!("{n}.bias"))?))) };
        let ln = |n: &str| -> Result<LayerNorm, String> { Ok(LayerNorm::new(t(&format!("{n}.weight"))?, t(&format!("{n}.bias"))?, eps)) };
        let word = file.tensors.get(&format!("{prefix}embeddings.word_embeddings.weight")).cloned().unwrap();
        let dim = word.shape[1];
        let mut layers = Vec::new();
        for i in 0.. {
            let (lp, has) = match flavor {
                Flavor::DistilBert => { let p = format!("transformer.layer.{i}"); let h = file.tensors.contains_key(&format!("{prefix}{p}.attention.q_lin.weight")); (p, h) }
                Flavor::Bert => { let p = format!("encoder.layer.{i}"); let h = file.tensors.contains_key(&format!("{prefix}{p}.attention.self.query.weight")); (p, h) }
            };
            if !has { break; }
            layers.push(match flavor {
                Flavor::DistilBert => Layer {
                    q: lin(&format!("{lp}.attention.q_lin"))?, k: lin(&format!("{lp}.attention.k_lin"))?,
                    v: lin(&format!("{lp}.attention.v_lin"))?, o: lin(&format!("{lp}.attention.out_lin"))?,
                    ln1: ln(&format!("{lp}.sa_layer_norm"))?,
                    up: lin(&format!("{lp}.ffn.lin1"))?, down: lin(&format!("{lp}.ffn.lin2"))?,
                    ln2: ln(&format!("{lp}.output_layer_norm"))?,
                },
                Flavor::Bert => Layer {
                    q: lin(&format!("{lp}.attention.self.query"))?, k: lin(&format!("{lp}.attention.self.key"))?,
                    v: lin(&format!("{lp}.attention.self.value"))?, o: lin(&format!("{lp}.attention.output.dense"))?,
                    ln1: ln(&format!("{lp}.attention.output.LayerNorm"))?,
                    up: lin(&format!("{lp}.intermediate.dense"))?, down: lin(&format!("{lp}.output.dense"))?,
                    ln2: ln(&format!("{lp}.output.LayerNorm"))?,
                },
            });
        }
        if layers.is_empty() { return Err("model has no layers".into()); }
        let pos = t("embeddings.position_embeddings.weight")?;
        let max_len = pos.dims()[0];
        let tok_type = if flavor == Flavor::Bert { Some(t("embeddings.token_type_embeddings.weight")?.get(0).map_err(e)?) } else { None };
        let ln0 = ln("embeddings.LayerNorm")?;
        Ok(Encoder { word, pos, tok_type, ln: ln0, layers, heads, dim, max_len, file })
    }

    /// Mean-pooled sentence embedding (not normalized) of one token sequence.
    pub fn embed(&self, ids: &[u32]) -> Result<Vec<f32>, String> {
        let ids = &ids[..ids.len().min(self.max_len)];
        let n = ids.len();
        let rows = self.word.shape[0];
        let b = self.file.bytes(&self.word);
        let mut x = Vec::with_capacity(n * self.dim);
        for &id in ids {
            let id = (id as usize).min(rows - 1);
            let row = &b[id * self.dim * 2..(id + 1) * self.dim * 2];
            x.extend(row.chunks_exact(2).map(|c| half::f16::from_le_bytes([c[0], c[1]]).to_f32()));
        }
        let dev = Device::Cpu;
        let mut h = Tensor::from_vec(x, (n, self.dim), &dev).map_err(e)?;
        h = (h + self.pos.narrow(0, 0, n).map_err(e)?).map_err(e)?;
        if let Some(tt) = &self.tok_type { h = h.broadcast_add(tt).map_err(e)?; }
        h = self.ln.forward(&h).map_err(e)?;
        let hd = self.dim / self.heads;
        let scale = 1.0 / (hd as f64).sqrt();
        for l in &self.layers {
            let split = |t: Tensor| t.reshape((n, self.heads, hd)).and_then(|t| t.transpose(0, 1)).and_then(|t| t.contiguous());
            let q = split(l.q.forward(&h).map_err(e)?).map_err(e)?;
            let k = split(l.k.forward(&h).map_err(e)?).map_err(e)?;
            let v = split(l.v.forward(&h).map_err(e)?).map_err(e)?;
            let att = (q.matmul(&k.t().map_err(e)?).map_err(e)? * scale).map_err(e)?;
            let att = candle_nn::ops::softmax_last_dim(&att).map_err(e)?;
            let ctx = att.matmul(&v).map_err(e)?.transpose(0, 1).and_then(|t| t.reshape((n, self.dim))).map_err(e)?;
            h = l.ln1.forward(&(l.o.forward(&ctx).map_err(e)? + &h).map_err(e)?).map_err(e)?;
            let f = l.down.forward(&l.up.forward(&h).map_err(e)?.gelu_erf().map_err(e)?).map_err(e)?;
            h = l.ln2.forward(&(f + &h).map_err(e)?).map_err(e)?;
        }
        h.mean(D::Minus2).and_then(|t| t.to_vec1::<f32>()).map_err(e)
    }
}
