//! Fixed 60-sample ring buffer (one sample per second = the last minute). Graphs and the
//! "What's slowing me down?" averages read from these; nothing older is kept.

pub const LEN: usize = 60;

#[derive(Clone, Debug)]
pub struct Ring { v: [f32; LEN], head: usize, len: usize, sum: f64 }

impl Default for Ring { fn default() -> Self { Ring { v: [0.0; LEN], head: 0, len: 0, sum: 0.0 } } }

impl Ring {
    pub fn push(&mut self, x: f32) {
        if self.len == LEN { self.sum -= self.v[self.head] as f64; } else { self.len += 1; }
        self.v[self.head] = x;
        self.sum += x as f64;
        self.head = (self.head + 1) % LEN;
        // once a minute from scratch, so rounding can't add up
        if self.head == 0 { self.sum = self.iter().map(f64::from).sum(); }
    }
    pub fn len(&self) -> usize { self.len }
    /// Oldest → newest.
    pub fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        let start = (self.head + LEN - self.len) % LEN;
        (0..self.len).map(move |i| self.v[(start + i) % LEN])
    }
    pub fn last(&self) -> f32 { if self.len == 0 { 0.0 } else { self.v[(self.head + LEN - 1) % LEN] } }
    pub fn avg(&self) -> f32 { if self.len == 0 { 0.0 } else { (self.sum / self.len as f64) as f32 } }
    pub fn max(&self) -> f32 { self.iter().fold(0.0, f32::max) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps() {
        let mut r = Ring::default();
        for i in 0..100 { r.push(i as f32); }
        assert_eq!(r.len(), LEN);
        assert_eq!(r.last(), 99.0);
        assert_eq!(r.iter().next(), Some(40.0));
        assert!((r.avg() - 69.5).abs() < 1e-3);
    }
    /// A draining battery is negative all the time, and one huge value mustn't leave a rest behind.
    #[test]
    fn averages() {
        let mut r = Ring::default();
        for _ in 0..70 { r.push(-7.0); }
        assert_eq!(r.avg(), -7.0);
        r.push(3e9);
        for _ in 0..LEN { r.push(0.1); }
        assert!((r.avg() - 0.1).abs() < 1e-4, "{}", r.avg());
    }
}
