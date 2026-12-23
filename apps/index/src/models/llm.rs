//! Abstractive summaries with Qwen2.5-Instruct (0.5B or 1.5B, GGUF Q4_K_M) on the CPU with candle's
//! quantized kernels (NEON + dotprod on ARM). Greedy decoding with a mild repetition
//! penalty: deterministic, and summaries don't benefit from sampling.

use std::time::Instant;

use candle_core::{Device, Tensor};
use candle_core::quantized::gguf_file;
use candle_transformers::models::quantized_qwen2::ModelWeights;
use tokenizers::Tokenizer;

fn e(e: candle_core::Error) -> String { e.to_string() }

pub struct Llm {
    model: ModelWeights,
    tok: Tokenizer,
    stop: Vec<u32>,
    pub pack: &'static str,
    pub name: String,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct GenStats {
    pub prompt_tokens: usize,
    pub prompt_tok_s: f64,
    pub gen_tokens: usize,
    pub gen_tok_s: f64,
    pub load_ms: f64,
}

impl Llm {
    pub fn installed(pack: &str) -> bool { crate::paths::pack_dir(pack).join("model.gguf").exists() }

    /// Which pack to use: setting "small"/"base"/"auto" (auto: 1.5B if `--bench` measured ≥ 5 tok/s for it).
    pub fn choose(setting: &str) -> Option<&'static str> {
        let small = Self::installed("llm-small");
        let base = Self::installed("llm-base");
        match setting {
            "off" => None,
            "small" if small => Some("llm-small"),
            "base" if base => Some("llm-base"),
            _ => {
                let fast_enough = crate::bench::llm_tok_s("llm-base").is_none_or(|t| t >= 5.0);
                if base && (fast_enough || !small) { Some("llm-base") } else if small { Some("llm-small") } else { None }
            }
        }
    }

    pub fn load(pack: &'static str) -> Result<(Llm, f64), String> {
        let t = Instant::now();
        let d = crate::paths::pack_dir(pack);
        let mut f = std::fs::File::open(d.join("model.gguf")).map_err(|e| e.to_string())?;
        let content = gguf_file::Content::read(&mut f).map_err(e)?;
        let model = ModelWeights::from_gguf(content, &mut f, &Device::Cpu).map_err(e)?;
        let tok = Tokenizer::from_file(d.join("tokenizer.json")).map_err(|e| e.to_string())?;
        let stop = ["<|im_end|>", "<|endoftext|>"].iter().filter_map(|s| tok.token_to_id(s)).collect();
        let name = if pack == "llm-base" { "qwen2.5-1.5b-instruct-q4_k_m" } else { "qwen2.5-0.5b-instruct-q4_k_m" }.to_string();
        Ok((Llm { model, tok, stop, pack, name }, t.elapsed().as_secs_f64() * 1000.0))
    }

    /// Chat completion for one user message. `should_stop` is polled between tokens (the worker
    /// aborts when the user starts using the laptop).
    /// Chat completion with Qwen's chat template.
    pub fn complete(&mut self, system: &str, user: &str, max_new: usize, should_stop: &dyn Fn() -> bool) -> Result<(String, GenStats), String> {
        let prompt = format!("<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n");
        let ids = self.tok.encode(prompt, false).map_err(|e| e.to_string())?.get_ids().to_vec();
        self.model.clear_kv_cache();
        let dev = Device::Cpu;
        let t0 = Instant::now();
        // Prompt in slices of 128 tokens: bounds the attention scratch memory on long documents.
        let mut logits = None;
        let mut pos = 0;
        for chunk in ids.chunks(128) {
            let x = Tensor::new(chunk, &dev).and_then(|t| t.unsqueeze(0)).map_err(e)?;
            logits = Some(self.model.forward(&x, pos).map_err(e)?);
            pos += chunk.len();
            if should_stop() { return Err("stopped".into()); }
        }
        let prompt_s = t0.elapsed().as_secs_f64();
        let mut logits = logits.ok_or("empty prompt")?;
        let mut out: Vec<u32> = Vec::new();
        let t1 = Instant::now();
        for _ in 0..max_new {
            let l = logits.squeeze(0).and_then(|t| t.to_dtype(candle_core::DType::F32)).map_err(e)?;
            let l = candle_transformers::utils::apply_repeat_penalty(&l, 1.15, &out[out.len().saturating_sub(64)..]).map_err(e)?;
            let next = l.argmax(0).and_then(|t| t.to_scalar::<u32>()).map_err(e)?;
            if self.stop.contains(&next) { break; }
            out.push(next);
            if should_stop() { return Err("stopped".into()); }
            let x = Tensor::new(&[next], &dev).and_then(|t| t.unsqueeze(0)).map_err(e)?;
            logits = self.model.forward(&x, pos).map_err(e)?;
            pos += 1;
        }
        let gen_s = t1.elapsed().as_secs_f64();
        let text = self.tok.decode(&out, true).map_err(|e| e.to_string())?.trim().to_string();
        Ok((text, GenStats {
            prompt_tokens: ids.len(), prompt_tok_s: ids.len() as f64 / prompt_s.max(1e-6),
            gen_tokens: out.len(), gen_tok_s: out.len() as f64 / gen_s.max(1e-6), load_ms: 0.0,
        }))
    }

    /// 2–3 sentence summary of `text` in `lang`. Err if the model copied the document instead of
    /// summarizing it (callers then show the extractive summary).
    pub fn summarize(&mut self, text: &str, lang: &str, should_stop: &dyn Fn() -> bool) -> Result<(String, GenStats), String> {
        // ~1200 tokens of input: the 0.5B model reads the prompt at tens of tok/s on the oldest laptop.
        let input = crate::summarize::llm_input(text, 3600);
        let (system, user) = crate::summarize::llm_messages(&input, lang);
        let (raw, st) = self.complete(&system, &user, 96, should_stop)?;
        let s = crate::summarize::trim_to_sentence(&raw);
        let copy = crate::summarize::copy_ratio(&s, text);
        crate::perf::event("llm", serde_json::json!({ "model": self.name, "prompt_tokens": st.prompt_tokens,
            "prompt_tok_s": crate::perf::round1(st.prompt_tok_s), "gen_tokens": st.gen_tokens, "tok_s": crate::perf::round1(st.gen_tok_s),
            "copy_ratio": crate::perf::round1(copy as f64) }));
        if copy > 0.5 || s.chars().count() < 20 {
            crate::sys::log(&format!("{}: summary rejected (copy ratio {copy:.2})", self.name));
            return Err(format!("summary rejected: copies the document ({:.0} %)", copy * 100.0));
        }
        Ok((s, st))
    }
}
