//! When to load the page again after its renderer process crashed or stopped answering.
//! Shared by Cosmos Messenger and Cosmos Lounge (`#[path]`).
use std::time::{Duration, Instant};

/// More crashes than this within a minute: loading it again doesn't help.
const MAX_CRASHES: usize = 3;
/// A busy page (a first sync, waking from standby) is reported as not answering too.
/// Loading it again would throw that work, a running call and any unsent text away, so only a long hang counts.
const HANG: Duration = Duration::from_secs(30);
/// Reports of the same hang come about every 15 seconds; after this long it is a new one.
const HANG_GAP: Duration = Duration::from_secs(40);

#[derive(Default)]
pub struct Recover {
    crashes: Vec<Instant>,
    /// First and latest report of the current hang.
    hang: Option<(Instant, Instant)>,
}

impl Recover {
    /// The renderer crashed. True: load the page again.
    pub fn crashed(&mut self, now: Instant) -> bool {
        self.hang = None;
        self.crashes.retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(60));
        if self.crashes.len() >= MAX_CRASHES { return false; }
        self.crashes.push(now);
        true
    }

    /// The renderer doesn't answer. True: it has been like that for too long, load the page again.
    pub fn hanging(&mut self, now: Instant) -> bool {
        let first = self.hang.filter(|(_, last)| now.saturating_duration_since(*last) < HANG_GAP).map_or(now, |(first, _)| first);
        let reload = now.saturating_duration_since(first) >= HANG;
        self.hang = (!reload).then_some((first, now));
        reload
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: Duration = Duration::from_secs(1);

    #[test]
    fn crash_loop_ends() {
        let (mut r, t) = (Recover::default(), Instant::now());
        assert!((0..3).all(|i| r.crashed(t + S * i)));
        assert!(!r.crashed(t + S * 4));
        assert!(r.crashed(t + S * 70));
    }
    #[test]
    fn only_a_long_hang_reloads() {
        let (mut r, t) = (Recover::default(), Instant::now());
        assert!((0..6).all(|i| !r.hanging(t + S * 5 * i)));
        assert!(r.hanging(t + S * 30));
        assert!(!r.hanging(t + S * 35)); // counts from the start again
        assert!(!r.hanging(t + S * 100)); // another hang, much later
    }
}
