//! Lines that are worked out from the prices and drawn with them: moving averages and RSI, one value for each bar.

/// The average of the last `n` prices at every bar; None before there are enough.
pub fn averages(c: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut sum = 0.0;
    c.iter().enumerate().map(|(i, v)| {
        sum += v;
        if i >= n { sum -= c[i - n]; }
        (n > 0 && i + 1 >= n).then(|| sum / n as f64)
    }).collect()
}

/// Wilder's relative strength index over 14 bars at every bar. The last value is `race::rsi`.
pub fn rsi(c: &[f64]) -> Vec<Option<f64>> {
    const N: usize = 14;
    let (mut up, mut down) = (0.0, 0.0);
    (0..c.len()).map(|i| {
        if i == 0 { return None; }
        let d = c[i] - c[i - 1];
        let (u, l) = (d.max(0.0), (-d).max(0.0));
        if i <= N { up += u / N as f64; down += l / N as f64; } else { up = (up * (N - 1) as f64 + u) / N as f64; down = (down * (N - 1) as f64 + l) / N as f64; }
        // a price that never moved is neither strong nor weak
        (i >= N).then(|| if up == 0.0 && down == 0.0 { 50.0 } else { 100.0 * up / (up + down) })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_as_one_by_one() {
        let c: Vec<f64> = (0..200).map(|i| 100.0 + (i as f64 * 0.7).sin() * 5.0 + i as f64 * 0.03).collect();
        let (a, r) = (averages(&c, 20), rsi(&c));
        for i in 0..c.len() {
            let (x, y) = (crate::race::sma(&c[..=i], 20), crate::race::rsi(&c[..=i]));
            assert_eq!((a[i].is_some(), r[i].is_some()), (x.is_some(), y.is_some()), "{i}");
            if let (Some(p), Some(q)) = (a[i], x) { assert!((p - q).abs() < 1e-9); }
            if let (Some(p), Some(q)) = (r[i], y) { assert!((p - q).abs() < 1e-9); }
        }
        assert_eq!(rsi(&[5.0; 20])[19], Some(50.0));
        assert!(averages(&[], 20).is_empty() && rsi(&[]).is_empty());
    }
}
