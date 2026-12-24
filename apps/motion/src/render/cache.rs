//! RAM preview: rendered frames kept as GPU textures (bounded by a memory budget), so a
//! complex composition plays back at full frame rate after one rendering pass.
//! Any change to the project, resolution or view options invalidates the whole cache.

use std::collections::{HashMap, VecDeque};

use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use galaxy_gfx::RenderTarget;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct CacheKey {
    pub comp: u64,
    /// Project revision (bumped on every edit).
    pub rev: u64,
    pub w: u32,
    pub h: u32,
    /// View options that change pixels (transparency grid, region of interest).
    pub look: u64,
}

pub struct FrameCache {
    key: CacheKey,
    frames: HashMap<i64, RenderTarget>,
    /// Insertion order (oldest first) for eviction.
    order: VecDeque<i64>,
    spare: Option<RenderTarget>,
    /// Memory budget in bytes.
    pub budget: u64,
}

impl FrameCache {
    pub fn new(budget_mb: u32) -> Self {
        FrameCache { key: CacheKey::default(), frames: HashMap::new(), order: VecDeque::new(), spare: None, budget: budget_mb as u64 * 1024 * 1024 }
    }

    pub fn validate(&mut self, key: CacheKey) {
        if key != self.key {
            self.clear();
            self.key = key;
        }
    }

    pub fn clear(&mut self) {
        // keep one texture around so the next frame doesn't allocate
        if let Some((_, rt)) = self.frames.drain().next() { self.spare = Some(rt); }
        self.frames.clear();
        self.order.clear();
    }

    pub fn get(&self, f: i64) -> Option<&RenderTarget> { self.frames.get(&f) }
    pub fn contains(&self, f: i64) -> bool { self.frames.contains_key(&f) }
    pub fn len(&self) -> usize { self.frames.len() }
    pub fn frames(&self) -> impl Iterator<Item = &i64> { self.frames.keys() }
    fn frame_bytes(&self) -> u64 { self.key.w as u64 * self.key.h as u64 * 4 }
    pub fn bytes(&self) -> u64 { self.frames.len() as u64 * self.frame_bytes() }
    /// How many frames fit (at least 2: the one shown and the one being rendered).
    pub fn capacity(&self) -> usize { (self.budget / self.frame_bytes().max(1)).max(2) as usize }

    /// Forget a frame (it was rendered incomplete, e.g. video still decoding).
    pub fn remove(&mut self, f: i64) {
        if let Some(rt) = self.frames.remove(&f) {
            self.order.retain(|x| *x != f);
            self.spare = Some(rt);
        }
    }

    /// A render target for frame `f`, evicting the oldest frames (never `keep`) when full.
    pub fn slot(&mut self, device: &ID3D11Device, f: i64, keep: i64) -> &RenderTarget {
        if !self.frames.contains_key(&f) {
            let (w, h) = (self.key.w, self.key.h);
            let mut rt = None;
            // more than one when the budget got smaller
            while self.frames.len() + 1 > self.capacity() {
                let Some(old) = self.order.iter().position(|x| *x != keep).and_then(|p| self.order.remove(p)) else { break };
                rt = self.frames.remove(&old);
            }
            let mut rt = rt.or_else(|| self.spare.take()).unwrap_or_default();
            rt.ensure(device, w, h);
            self.frames.insert(f, rt);
            self.order.push_back(f);
        }
        &self.frames[&f]
    }
}
