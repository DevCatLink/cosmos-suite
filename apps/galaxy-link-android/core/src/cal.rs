//! Calendar sync (phone -> laptop). Java reads CalendarContract (recurring events expanded through
//! Instances for -30…+365 days); this module turns the full snapshot into a diff against what the
//! laptop already has, so a ContentObserver change costs a few events on the wire, not the year.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use galaxy_link_proto::{Calendar, Event, Msg};

/// ContentObserver bursts (a sync adapter writes many rows) are debounced to one `cal_changed`.
pub const DEBOUNCE: Duration = Duration::from_secs(5);

fn event_hash(e: &Event) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&e.cal_id, &e.title, e.start_ms, e.end_ms, e.all_day, &e.location, &e.notes, &e.rrule, &e.reminders_min).hash(&mut h);
    h.finish()
}

/// Build `cal_data`. `full` (no `since_ms` from the laptop) resends everything.
/// `sent` is updated to the new state; `now_ms` stamps changed events' `updated_ms`.
pub fn diff(calendars: Vec<Calendar>, events: Vec<Event>, sent: &mut HashMap<String, u64>, full: bool, now_ms: i64) -> Msg {
    if full { sent.clear(); }
    let mut fresh = HashMap::with_capacity(events.len());
    let mut changed = Vec::new();
    for mut e in events {
        let h = event_hash(&e);
        if sent.get(&e.id) != Some(&h) {
            e.updated_ms = now_ms;
            changed.push(e.clone());
        }
        fresh.insert(e.id.clone(), h);
    }
    let mut deleted: Vec<String> = sent.keys().filter(|k| !fresh.contains_key(*k)).cloned().collect();
    deleted.sort();
    *sent = fresh;
    Msg::CalData { calendars, events: changed, deleted }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, title: &str) -> Event {
        Event { id: id.into(), cal_id: "1".into(), title: title.into(), start_ms: 0, end_ms: 1, ..Default::default() }
    }

    #[test]
    fn only_changes_travel() {
        let mut sent = HashMap::new();
        let Msg::CalData { events, deleted, .. } = diff(vec![], vec![ev("a", "A"), ev("b", "B")], &mut sent, true, 5) else { panic!() };
        assert_eq!(events.len(), 2);
        assert!(deleted.is_empty());
        let Msg::CalData { events, deleted, .. } = diff(vec![], vec![ev("a", "A2")], &mut sent, false, 6) else { panic!() };
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].title, "A2");
        assert_eq!(events[0].updated_ms, 6);
        assert_eq!(deleted, vec!["b".to_string()]);
        let Msg::CalData { events, deleted, .. } = diff(vec![], vec![ev("a", "A2")], &mut sent, false, 7) else { panic!() };
        assert!(events.is_empty() && deleted.is_empty());
    }
}
