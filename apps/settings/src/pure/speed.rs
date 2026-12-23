//! Speed of a processor core right now.

/// Rated speed × "% Processor Performance"; without that counter, what the power manager says.
/// Not the counter "Processor Frequency" × that: on Snapdragon X it follows the current speed
/// already, so the slowdown would count twice.
pub fn mhz_now(max: f32, current: f32, perf: Option<f32>) -> f32 {
    match perf { Some(p) if max > 0.0 => max * p / 100.0, _ => current }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds() {
        // read on a Galaxy Book4 Edge: an idle core said 710 MHz and 20.8 %
        assert_eq!(mhz_now(3417.0, 710.0, Some(20.8)).round(), 711.0);
        assert_eq!(mhz_now(3417.0, 710.0, None), 710.0);
        // turbo goes above the rated speed
        assert_eq!(mhz_now(3400.0, 3400.0, Some(130.0)).round(), 4420.0);
        // no rated speed: the power manager's value, 0 = unknown
        assert_eq!(mhz_now(0.0, 0.0, Some(80.0)), 0.0);
    }
}
