//! CLIP ViT-B/32 image encoder on the CPU with candle (weights stored f16 on disk, f32 in RAM:
//! ~350 MB while the worker is indexing; the server never loads it).

use candle_core::{DType, Device, Module, Tensor};
use candle_transformers::models::clip::vision_model::{ClipVisionConfig, ClipVisionTransformer};

use super::{CLIP_DIM, ImageEncoder};

pub struct CandleClip {
    vision: ClipVisionTransformer,
    proj: candle_nn::Linear,
}

fn e(e: candle_core::Error) -> String { e.to_string() }

impl CandleClip {
    pub fn load() -> Result<CandleClip, String> {
        let p = crate::paths::pack_dir("vision").join("clip_vision.safetensors");
        if !p.exists() { return Err("vision pack not installed".into()); }
        let vb = unsafe { candle_nn::VarBuilder::from_mmaped_safetensors(&[p], DType::F32, &Device::Cpu) }.map_err(e)?;
        let vision = ClipVisionTransformer::new(vb.pp("vision_model"), &ClipVisionConfig::vit_base_patch32()).map_err(e)?;
        let proj = candle_nn::linear_no_bias(768, CLIP_DIM, vb.pp("visual_projection")).map_err(e)?;
        Ok(CandleClip { vision, proj })
    }
}

impl ImageEncoder for CandleClip {
    fn name(&self) -> String { "candle-cpu".into() }

    fn embed(&mut self, chw: &[f32], n: usize) -> Result<Vec<f32>, String> {
        let x = Tensor::from_slice(chw, (n, 3, 224, 224), &Device::Cpu).map_err(e)?;
        let pooled = self.vision.forward(&x).map_err(e)?;
        let y = self.proj.forward(&pooled).map_err(e)?;
        let mut v = y.flatten_all().and_then(|t| t.to_vec1::<f32>()).map_err(e)?;
        super::l2_normalize(&mut v, CLIP_DIM);
        Ok(v)
    }
}
