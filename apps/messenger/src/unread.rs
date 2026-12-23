//! "New message" notifications from the unread count alone.
//!
//! WhatsApp Web doesn't always hand its notifications to us: WebView2 reports only those made with
//! `new Notification()` (NotificationReceived), not the ones a page shows through its service worker, and
//! sometimes the page makes none at all. The count in the page title still goes up, so a rise while the
//! window isn't in front becomes a plain "New message" toast. If WhatsApp's own notification does arrive
//! around the same time, that one is shown and this one is dropped.
//!
//! Only the count is known here: no sender, no text, and no second toast for more messages in a chat that
//! is already unread.
use std::time::{Duration, Instant};

/// Time WhatsApp's own notification has to show up before ours is used.
pub const WAIT: Duration = Duration::from_millis(1500);
/// After a (re)load the count climbs to what was unread already: nothing new.
const LOADING: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct Watch {
    loaded_at: Option<Instant>,
    page_notified_at: Option<Instant>,
    /// A rise is waiting for WhatsApp's own notification.
    pending: bool,
    /// Our toast is (probably) still in the notification center.
    pub shown: bool,
}

impl Watch {
    pub fn page_loaded(&mut self, now: Instant) { self.loaded_at = Some(now); self.pending = false; }

    /// WhatsApp showed its own notification: ours isn't needed.
    pub fn page_notified(&mut self, now: Instant) { self.page_notified_at = Some(now); self.pending = false; }

    /// The count went from `old` to `new`. True: call `due` after `WAIT`.
    pub fn count_changed(&mut self, old: u32, new: u32, in_front: bool, now: Instant) -> bool {
        if new <= old { if new == 0 { self.pending = false; } return false; }
        let since = |t: Option<Instant>| t.map(|t| now.saturating_duration_since(t));
        if in_front || since(self.loaded_at).is_none_or(|d| d < LOADING) || since(self.page_notified_at).is_some_and(|d| d < WAIT) { return false; }
        self.pending = true;
        true
    }

    /// The wait is over: show our toast?
    pub fn due(&mut self, unread: u32, in_front: bool) -> bool {
        std::mem::take(&mut self.pending) && unread > 0 && !in_front
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: Duration = Duration::from_secs(1);

    fn ready() -> (Watch, Instant) {
        let t = Instant::now();
        let mut w = Watch::default();
        w.page_loaded(t);
        (w, t + LOADING + S)
    }

    #[test]
    fn rise_in_background_notifies_once() {
        let (mut w, t) = ready();
        assert!(w.count_changed(0, 1, false, t));
        assert!(w.due(1, false));
        assert!(!w.due(1, false));
        assert!(w.count_changed(1, 2, false, t + S));
    }
    #[test]
    fn quiet_in_front_while_loading_and_when_falling() {
        let (mut w, t) = ready();
        assert!(!w.count_changed(0, 1, true, t));
        assert!(!w.count_changed(3, 2, false, t));
        w.page_loaded(t);
        assert!(!w.count_changed(0, 5, false, t + S));
        assert!(!Watch::default().count_changed(0, 5, false, t));
    }
    #[test]
    fn whatsapps_own_notification_wins() {
        let (mut w, t) = ready();
        assert!(w.count_changed(0, 1, false, t)); // title first, then the notification
        w.page_notified(t + Duration::from_millis(300));
        assert!(!w.due(1, false));
        w.page_notified(t + S * 10); // notification first, then the title
        assert!(!w.count_changed(1, 2, false, t + S * 10 + Duration::from_millis(200)));
        assert!(w.count_changed(2, 3, false, t + S * 20));
    }
    #[test]
    fn read_or_opened_during_the_wait() {
        let (mut w, t) = ready();
        assert!(w.count_changed(0, 1, false, t));
        w.count_changed(1, 0, false, t);
        assert!(!w.due(0, false));
        assert!(w.count_changed(0, 1, false, t + S));
        assert!(!w.due(1, true));
    }
}
