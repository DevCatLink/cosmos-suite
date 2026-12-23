//! Finding the server at home when its home network address isn't set (or changed) and the router
//! doesn't lead its public name back inside. Looks for a device in the PC's own network segment that
//! answers as the server's real name with a valid certificate for it, which only the server can do.
//!
//! Only on a network Windows lists as private, never on phone data, only after every known way
//! failed, and by itself at most once a day.

use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::config::Config;
use crate::error::Error;
use crate::paths::{self, Paths};
use crate::{sys, transport, web};

const EVERY: u64 = 24 * 3600;

#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct Last { at: u64 }

/// After a failed check: look for the server at home and keep its address in update.json.
/// True = found, check again. `asked` = the user pressed "Check now".
pub fn learn(p: &Paths, e: &Error, asked: bool) -> bool {
    // GitHub isn't in the home network
    if !Config::load_from(p).github.trim().is_empty() { return false; }
    // the server answered, just not with a list we take: its address isn't the problem
    if matches!(e, Error::BadSignature | Error::BadManifest(_) | Error::NeedsCode(_) | Error::Unsafe(_)) { return false; }
    let file = p.updates().join("home-search.json");
    let last: Last = paths::read_json(&file).unwrap_or_default();
    if !asked && paths::now_secs().saturating_sub(last.at) < EVERY { return false; }
    if sys::metered() || !sys::private_network() { return false; }
    let _ = paths::write_json(&file, &Last { at: paths::now_secs() });
    search(p)
}

/// The search itself (`GalaxyUpdate --find-home`). True = found and saved.
pub fn search(p: &Paths) -> bool {
    if !sys::private_network() { return false; }
    let cfg = Config::load_from(p);
    let Some(found) = find(&cfg) else { paths::log(p, "home search: the server isn't in this network"); return false };
    paths::log(p, "home search: found the server");
    Config::change(p, |c| c.lan_host = found.to_string()).is_ok()
}

fn find(cfg: &Config) -> Option<Ipv4Addr> {
    let me = own_address()?;
    let open = open_neighbours(me, 443);
    open.into_iter().find(|a| {
        let c = Config { lan_host: a.to_string(), ..cfg.clone() };
        // the first way: the real name at this address, with the full certificate check.
        // Any answer over that connection (200, 401, 404) proves it's the server.
        transport::web_candidates(&c).into_iter().find(|w| w.resolve.is_some()).is_some_and(|w| web::answers(&w))
    })
}

/// The PC's own address towards the internet, if it's a home network one. Sends nothing.
fn own_address() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()? { SocketAddr::V4(a) if a.ip().is_private() => Some(*a.ip()), _ => None }
}

fn neighbours(me: Ipv4Addr) -> Vec<Ipv4Addr> {
    let [a, b, c, d] = me.octets();
    (1..=254).filter(|x| *x != d).map(|x| Ipv4Addr::new(a, b, c, x)).collect()
}

fn open_neighbours(me: Ipv4Addr, port: u16) -> Vec<Ipv4Addr> {
    let all = Arc::new(neighbours(me));
    let (next, hits) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(vec![])));
    let threads: Vec<_> = (0..32).map(|_| {
        let (all, next, hits) = (all.clone(), next.clone(), hits.clone());
        std::thread::spawn(move || while let Some(a) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
            if TcpStream::connect_timeout(&SocketAddr::from((*a, port)), Duration::from_millis(400)).is_ok() { hits.lock().unwrap().push(*a); }
        })
    }).collect();
    for t in threads { let _ = t.join(); }
    let mut v = std::mem::take(&mut *hits.lock().unwrap());
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_own_segment() {
        let v = neighbours(Ipv4Addr::new(10, 1, 2, 3));
        assert_eq!(v.len(), 253);
        assert!(v.iter().all(|a| a.octets()[..3] == [10, 1, 2]) && !v.contains(&Ipv4Addr::new(10, 1, 2, 3)));
    }
    #[test]
    fn a_wrong_answer_never_starts_a_search() {
        let p = Paths::at(std::env::temp_dir().join(format!("gu-home-{}", std::process::id())));
        for e in [Error::BadSignature, Error::NeedsCode(false), Error::BadManifest("x".into())] { assert!(!learn(&p, &e, true)); }
        assert!(!p.updates().join("home-search.json").exists());
    }
}
