//! Offline cache of the phone's calendars (Samsung account, Google, Exchange …):
//! %LOCALAPPDATA%\GalaxyStudio\Share\calendar.json. Pipe clients (notification center, widgets)
//! get it as one `cal_data` message.

use galaxy_link_proto::{Calendar, Event, Msg};
use serde::{Deserialize, Serialize};

use crate::settings::{data_dir, write_atomic};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Cache {
    pub calendars: Vec<Calendar>,
    pub events: Vec<Event>,
    /// Phone time of the newest change we have (for `cal_sync{since_ms}`).
    pub synced_ms: i64,
}

impl Cache {
    pub fn load() -> Cache {
        std::fs::read(data_dir().join("calendar.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) { let _ = write_atomic(&data_dir().join("calendar.json"), &serde_json::to_vec(self).unwrap_or_default()); }

    /// Apply a `cal_data` from the phone. A sync without `since_ms` is complete: it replaces
    /// everything; an incremental one upserts and deletes.
    pub fn merge(&mut self, calendars: Vec<Calendar>, events: Vec<Event>, deleted: Vec<String>, full: bool) {
        if !calendars.is_empty() || full { self.calendars = calendars; }
        if full { self.events.clear(); }
        self.events.retain(|e| !deleted.contains(&e.id));
        for e in events {
            self.synced_ms = self.synced_ms.max(e.updated_ms);
            match self.events.iter_mut().find(|x| x.id == e.id && x.start_ms == e.start_ms) {
                Some(x) => *x = e,
                None => self.events.push(e),
            }
        }
        // only calendars that still exist
        let ids: Vec<&String> = self.calendars.iter().map(|c| &c.id).collect();
        if !ids.is_empty() { self.events.retain(|e| ids.contains(&&e.cal_id)); }
        self.events.sort_by_key(|e| e.start_ms);
    }

    pub fn as_msg(&self) -> Msg { Msg::CalData { calendars: self.calendars.clone(), events: self.events.clone(), deleted: vec![] } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, cal: &str, t: i64) -> Event { Event { id: id.into(), cal_id: cal.into(), title: id.into(), start_ms: t, end_ms: t + 1, updated_ms: t, ..Default::default() } }

    #[test]
    fn full_then_incremental() {
        let cal = |id: &str| Calendar { id: id.into(), name: id.into(), account: String::new(), account_type: String::new(), color: 0, writable: true };
        let mut c = Cache::default();
        c.merge(vec![cal("1")], vec![ev("a", "1", 20), ev("b", "1", 10)], vec![], true);
        assert_eq!(c.events.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        c.merge(vec![], vec![ev("c", "1", 30), Event { title: "new".into(), ..ev("a", "1", 20) }], vec!["b".into()], false);
        assert_eq!(c.events.len(), 2);
        assert_eq!(c.events.iter().find(|e| e.id == "a").unwrap().title, "new");
        assert_eq!(c.synced_ms, 30);
        // calendar removed on the phone: its events go too
        c.merge(vec![cal("2")], vec![], vec![], false);
        assert!(c.events.is_empty());
    }
}
