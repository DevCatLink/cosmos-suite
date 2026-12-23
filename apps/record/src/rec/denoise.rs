//! Noise suppression for the microphone: RNNoise, a small neural network for voices, in its Rust
//! version (nnnoiseless, BSD licence). Runs on the processor.

use nnnoiseless::DenoiseState;

use super::audio::{RATE, frames_to_100ns};

const N: usize = DenoiseState::FRAME_SIZE;
/// Sound that arrives further than this from where it was expected begins anew (100 ns).
const JUMP: i64 = 300_000;

pub struct Denoise {
    st: Box<DenoiseState<'static>>,
    /// Voice (one channel) waiting for a whole block, and when it began.
    wait: Vec<f32>,
    at: i64,
}

impl Denoise {
    pub fn new() -> Self { Denoise { st: DenoiseState::new(), wait: Vec::new(), at: 0 } }

    /// Takes interleaved stereo captured at `at` and puts what is ready into `out`. Returns when
    /// that begins: the filter runs one block (10 ms) behind.
    pub fn run(&mut self, input: &[f32], at: i64, out: &mut Vec<f32>) -> i64 {
        out.clear();
        let expected = self.at + frames_to_100ns(self.wait.len() as i64);
        if self.wait.is_empty() || (at - expected).abs() > JUMP { self.wait.clear(); self.at = at; }
        // it was trained on 16-bit numbers
        self.wait.extend(input.chunks_exact(2).map(|f| (f[0] + f[1]) * 0.5 * 32768.0));
        let begins = self.at - N as i64 * 10_000_000 / RATE as i64;
        let blocks = self.wait.len() / N;
        let mut y = [0f32; N];
        for b in 0..blocks {
            self.st.process_frame(&mut y, &self.wait[b * N..(b + 1) * N]);
            out.extend(y.iter().flat_map(|v| [v / 32768.0; 2]));
        }
        self.wait.drain(..blocks * N);
        self.at += frames_to_100ns((blocks * N) as i64);
        begins
    }
}

/// How long this PC needs for one block (10 ms of sound), for the encoder test.
pub fn cost_ms() -> f64 {
    let mut d = Denoise::new();
    let mut out = Vec::new();
    let block: Vec<f32> = (0..N * 2).map(|i| ((i * 7919) % 1000) as f32 / 10_000.0).collect();
    let since = std::time::Instant::now();
    for i in 0..200 { d.run(&block, i * 100_000, &mut out); }
    since.elapsed().as_secs_f64() * 1000.0 / 200.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_goes_and_time_stays() {
        let mut d = Denoise::new();
        let (mut x, mut low) = (1u32, 0f32);
        let mut out = Vec::new();
        let (mut before, mut after, mut got) = (0f64, 0f64, 0usize);
        // six seconds of a fan in packets as Windows sends them; the network needs a moment
        for i in 0..650i64 {
            let p: Vec<f32> = (0..441).flat_map(|_| { x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); low += (((x >> 16) as f32 / 32768.0 - 1.0) * 0.1 - low) * 0.1; [low; 2] }).collect();
            let at = 1_000_000 + frames_to_100ns(i * 441);
            let begins = d.run(&p, at, &mut out);
            assert!((begins - (1_000_000 + frames_to_100ns(got as i64) - 100_000)).abs() < 300, "{i}: {begins}");
            got += out.len() / 2;
            if i >= 450 { before += p.iter().map(|v| (v * v) as f64).sum::<f64>(); after += out.iter().map(|v| (v * v) as f64).sum::<f64>(); }
        }
        assert!(got >= 650 * 441 - N, "{got}");
        assert!(after < before / 30.0, "{before} {after}");
    }
}
