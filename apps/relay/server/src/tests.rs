//! End-to-end tests: the real daemon on localhost (plain listener as nginx would use it, TLS LAN
//! listener with a pinned certificate) and two clients (phone, laptop) using galaxy_relay.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use galaxy_relay::api::{DeviceEntry, DevicesFile, SentState};
use galaxy_relay::client::{Access, Client, Error};
use galaxy_relay::crypto::{Keypair, Meta};
use galaxy_relay::sync::{Deliver, Event, OutState, Peer, Relay, SyncOpts, ToFolder};
use galaxy_relay::{new_id, sha256_hex, CHUNK};

use crate::config::Config;
use crate::serve::Server;
use crate::store::Store;

struct Dev { id: String, token: String, keys: Keypair, name: String }

impl Dev {
    fn new(name: &str) -> Dev { Dev { id: new_id(), token: galaxy_relay::b64(&galaxy_relay::random::<32>()), keys: Keypair::generate(), name: name.into() } }
    fn peer(&self) -> Peer { Peer { id: self.id.clone(), name: self.name.clone(), pk: self.keys.pk.clone() } }
    fn entry(&self) -> DeviceEntry { DeviceEntry { id: self.id.clone(), name: self.name.clone(), kind: String::new(), token_sha256: sha256_hex(self.token.as_bytes()), added_ms: 0 } }
}

struct Env { dir: PathBuf, srv: Arc<Server>, local: String, lan: String, lan_fp: String, free: Arc<AtomicU64>, phone: Dev, laptop: Dev }

impl Env {
    fn new(tag: &str, quota_mb: u64, max_item_mb: u64) -> Env {
        let dir = std::env::temp_dir().join(format!("galaxy-relay-test-{tag}-{}", new_id()));
        std::fs::create_dir_all(dir.join("etc")).unwrap();
        let (phone, laptop) = (Dev::new("Galaxy Z Flip7"), Dev::new("Galaxy Book S"));
        let devices = DevicesFile { v: 1, devices: vec![phone.entry(), laptop.entry()] };
        std::fs::write(dir.join("etc/devices.json"), serde_json::to_vec(&devices).unwrap()).unwrap();
        // LAN certificate like `gen-cert` makes it
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let cert = rcgen::CertificateParams::new(vec!["galaxy-relay".into(), "127.0.0.1".into()]).unwrap().self_signed(&key).unwrap();
        std::fs::write(dir.join("etc/lan-cert.der"), cert.der()).unwrap();
        std::fs::write(dir.join("etc/lan-key.der"), key.serialize_der()).unwrap();
        let cfg = Config {
            data_dir: dir.join("data"), devices_file: dir.join("etc/devices.json"),
            lan_cert: dir.join("etc/lan-cert.der"), lan_key: dir.join("etc/lan-key.der"),
            quota_mb, max_item_mb, min_free_mb: 10 * 1024, ..Config::default()
        };
        let free = Arc::new(AtomicU64::new(100 << 30));
        let f2 = free.clone();
        let store = Store::open(cfg.clone(), Box::new(move || f2.load(Ordering::Relaxed))).unwrap();
        let srv = Server::new(cfg.clone(), store);
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let local = format!("http://{}", l.local_addr().unwrap());
        { let s = srv.clone(); std::thread::spawn(move || s.serve_local(l)); }
        let l2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let lan = l2.local_addr().unwrap().to_string();
        let tls = crate::serve::lan_tls(&cfg).unwrap();
        { let s = srv.clone(); std::thread::spawn(move || s.serve_lan(l2, tls)); }
        Env { lan_fp: galaxy_relay::cert_fingerprint(cert.der()), dir, srv, local, lan, free, phone, laptop }
    }

    fn access(&self, d: &Dev, lan: bool, public: bool) -> Access {
        Access {
            device_id: d.id.clone(), token: d.token.clone(),
            lan: if lan { self.lan.clone() } else { String::new() }, lan_fp: self.lan_fp.clone(),
            public_url: if public { self.local.clone() } else { String::new() },
        }
    }

    fn relay(&self, d: &Dev, other: &Dev, name: &str) -> Relay {
        Relay::open(&self.dir.join(name), d.id.clone(), d.keys.clone(), vec![other.peer()]).unwrap()
    }
}

impl Drop for Env { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }

fn data(n: usize, seed: u8) -> Vec<u8> { (0..n).map(|i| (i as u32).wrapping_mul(2654435761).rotate_left(seed as u32) as u8).collect() }

fn opts() -> SyncOpts { SyncOpts { download: true, upload: true } }

#[test]
fn phone_to_laptop_end_to_end() {
    let env = Env::new("e2e", 3 * 1024, 2 * 1024);
    let mut phone = env.relay(&env.phone, &env.laptop, "phone");
    let mut laptop = env.relay(&env.laptop, &env.phone, "laptop");
    let payload = data(2 * CHUNK + 12345, 3);
    // phone (spooled, like Android) over the LAN listener with the pinned certificate
    let id = phone.queue_spooled(&mut &payload[..], "Urlaub 2026.mp4", payload.len() as u64, "video/mp4", &env.laptop.id).unwrap();
    let mut pc = Client::new(env.access(&env.phone, true, false));
    let mut events = Vec::new();
    let rep = phone.sync(&mut pc, &opts(), &mut ToFolder(env.dir.join("phone-dl")), &mut |e| events.push(e)).unwrap();
    assert_eq!(rep.uploaded, 1);
    assert_eq!(pc.route, Some(galaxy_relay::client::Route::Lan));
    assert_eq!(phone.outs()[0].state, OutState::Waiting);
    assert!(!phone.outs()[0].source.exists(), "spool copy is removed once the server has it");
    // the server only has ciphertext: the name and the content are not in the blob
    let blob = std::fs::read(env.dir.join("data/items").join(format!("{}.blob", phone.outs()[0].server_id.as_ref().unwrap()))).unwrap();
    assert!(!blob.windows(6).any(|w| w == b"Urlaub"));
    assert!(!blob.windows(64).any(|w| w == &payload[1000..1064]));

    // laptop at "home" but the LAN listener answers with an unexpected cert -> falls back to the public URL
    let mut acc = env.access(&env.laptop, true, true);
    acc.lan_fp = "00".repeat(32);
    let mut lc = Client::new(acc);
    let mut got = Vec::new();
    let rep = laptop.sync(&mut lc, &opts(), &mut ToFolder(env.dir.join("Galaxy Share")), &mut |e| got.push(e)).unwrap();
    assert_eq!(rep.received, 1);
    assert_eq!(lc.route, Some(galaxy_relay::client::Route::Public));
    let out = std::fs::read(env.dir.join("Galaxy Share/Urlaub 2026.mp4")).unwrap();
    assert_eq!(out, payload);
    assert!(got.iter().any(|e| matches!(e, Event::Received { name, from, .. } if name == "Urlaub 2026.mp4" && from == "Galaxy Z Flip7")));
    assert!(std::fs::read_dir(env.dir.join("laptop/in")).unwrap().next().is_none(), "no partial left behind");

    // the phone learns it was delivered; the server deleted the data
    phone.sync(&mut pc, &opts(), &mut ToFolder(env.dir.join("phone-dl")), &mut |_| {}).unwrap();
    let o = phone.outs().iter().find(|o| o.local_id == id).unwrap();
    assert_eq!(o.state, OutState::Delivered);
    assert_eq!(env.srv.store.used(), 0);
    assert!(std::fs::read_dir(env.dir.join("data/items")).unwrap().all(|e| !e.unwrap().path().to_string_lossy().ends_with(".blob")));

    // laptop -> phone (plaintext source, sealed on the fly), empty file included
    let f = env.dir.join("notes.txt");
    std::fs::write(&f, b"hallo handy").unwrap();
    let e = env.dir.join("empty.bin");
    std::fs::write(&e, b"").unwrap();
    laptop.queue_file(&f, &env.phone.id, "text/plain").unwrap();
    laptop.queue_file(&e, &env.phone.id, "").unwrap();
    laptop.sync(&mut lc, &opts(), &mut ToFolder(env.dir.join("x")), &mut |_| {}).unwrap();
    phone.sync(&mut pc, &opts(), &mut ToFolder(env.dir.join("phone-dl")), &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(env.dir.join("phone-dl/notes.txt")).unwrap(), b"hallo handy");
    assert_eq!(std::fs::read(env.dir.join("phone-dl/empty.bin")).unwrap(), b"");
}

#[test]
fn token_auth_and_rate_limit() {
    let env = Env::new("auth", 3 * 1024, 2 * 1024);
    let mut ok = Client::new(env.access(&env.phone, false, true));
    assert!(ok.status().is_ok());
    // wrong token
    let mut acc = env.access(&env.phone, false, true);
    acc.token = galaxy_relay::b64(&galaxy_relay::random::<32>());
    let mut bad = Client::new(acc);
    assert_eq!(bad.status().unwrap_err(), Error::Api(401, "unknown device or wrong token".into()));
    // unknown device id
    let mut acc = env.access(&env.phone, false, true);
    acc.device_id = new_id();
    assert!(matches!(Client::new(acc).status(), Err(Error::Api(401, _))));
    // unknown recipient
    assert!(matches!(ok.create(&new_id(), 10), Err(Error::Api(404, _))));
    // someone else's item
    let st = ok.create(&env.laptop.id, 100).unwrap();
    let mut laptop = Client::new(env.access(&env.laptop, false, true));
    assert!(matches!(laptop.put(&st.id, 0, b"x"), Err(Error::Api(403, _))));
    assert!(matches!(laptop.download(&st.id, 0, &mut |_| Ok(())), Err(Error::Api(404 | 403, _))), "not visible before done");
    // no directory listing / no other paths
    let raw = |req: &str| {
        let mut s = TcpStream::connect(env.local.trim_start_matches("http://")).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    };
    assert!(raw("GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").starts_with("HTTP/1.1 404"));
    assert!(raw("GET /v1/items/../../etc/passwd HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").starts_with("HTTP/1.1 401"));
    assert!(raw("POST /v1/items HTTP/1.1\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").starts_with("HTTP/1.1 411"));
    // 10 failures from one address (nginx passes X-Real-IP) -> blocked, even with a good token
    for _ in 0..10 { let _ = raw("GET /v1/status HTTP/1.1\r\nX-Real-IP: 203.0.113.9\r\nAuthorization: Bearer x.y\r\nConnection: close\r\n\r\n"); }
    let good = format!("GET /v1/status HTTP/1.1\r\nX-Real-IP: 203.0.113.9\r\nAuthorization: Bearer {}.{}\r\nConnection: close\r\n\r\n", env.phone.id, env.phone.token);
    assert!(raw(&good).starts_with("HTTP/1.1 429"));
    assert!(ok.status().is_ok(), "other addresses are not affected");
}

#[test]
fn quota_limits_and_expiry() {
    let env = Env::new("quota", 10, 8);
    let mut pc = Client::new(env.access(&env.phone, false, true));
    assert!(matches!(pc.create(&env.laptop.id, 9 << 20), Err(Error::Api(413, _))), "per-item limit");
    let a = pc.create(&env.laptop.id, 6 << 20).unwrap();
    assert!(matches!(pc.create(&env.laptop.id, 5 << 20), Err(Error::Api(507, _))), "total quota (reserved space counts)");
    // low disk: refuse new items
    env.free.store(9 << 30, Ordering::Relaxed);
    assert!(matches!(pc.create(&env.laptop.id, 1 << 20), Err(Error::Api(507, _))));
    assert!(!pc.status().unwrap().accepting);
    env.free.store(100 << 30, Ordering::Relaxed);
    // more bytes than announced / wrong offset
    // (the server refuses before reading the body and closes, so the client may only see the reset)
    assert!(matches!(pc.put(&a.id, 0, &vec![0u8; (6 << 20) + 1]), Err(Error::Api(400, _)) | Err(Error::Net(_))));
    assert_eq!(pc.upload_state(&a.id).unwrap().received, 0);
    assert!(matches!(pc.put(&a.id, 5, b"x"), Err(Error::Api(409, _))));
    assert!(matches!(pc.done(&a.id), Err(Error::Api(409, _))), "incomplete upload can't be finished");
    // a real item that is never picked up expires
    let mut phone = env.relay(&env.phone, &env.laptop, "phone");
    let d = data(1000, 1);
    phone.queue_spooled(&mut &d[..], "a.bin", 1000, "", &env.laptop.id).unwrap();
    phone.sync(&mut pc, &opts(), &mut ToFolder(env.dir.join("x")), &mut |_| {}).unwrap();
    let sid = phone.outs()[0].server_id.clone().unwrap();
    env.srv.store.age(&sid, 15 * 86_400_000);
    env.srv.store.age(&a.id, 2 * 86_400_000); // stale (no progress for > 24 h)
    assert_eq!(env.srv.store.sweep(), 2);
    assert_eq!(env.srv.store.used(), 0);
    phone.sync(&mut pc, &opts(), &mut ToFolder(env.dir.join("x")), &mut |_| {}).unwrap();
    assert_eq!(phone.outs()[0].state, OutState::Failed);
    assert_eq!(phone.outs()[0].error.as_deref(), Some("Not picked up in time"));
    let mut lc = Client::new(env.access(&env.laptop, false, true));
    assert!(lc.poll(None, 0).unwrap().inbox.is_empty());
    // a restart keeps waiting items and their resume points
    let b = pc.create(&env.laptop.id, 100).unwrap();
    pc.put(&b.id, 0, &[1u8; 40]).unwrap();
    let cfg = env.srv.cfg.clone();
    let reopened = Store::open(cfg, Box::new(|| 100 << 30)).unwrap();
    assert_eq!(reopened.upload_state(&env.phone.id, &b.id).unwrap().received, 40);
    let sent = lc.poll(None, 0).unwrap().sent;
    assert!(sent.is_empty());
    let p = pc.poll(None, 0).unwrap();
    assert!(p.sent.iter().any(|s| s.id == sid && s.state == SentState::Expired));
}

/// A raw PUT that announces more bytes than it sends, then drops (like a phone losing Wi-Fi).
fn torn_put(env: &Env, dev: &Dev, id: &str, offset: u64, announce: usize, send: &[u8]) {
    let mut s = TcpStream::connect(env.local.trim_start_matches("http://")).unwrap();
    let h = format!("PUT /v1/items/{id}?offset={offset} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}.{}\r\nContent-Length: {announce}\r\n\r\n", dev.id, dev.token);
    s.write_all(h.as_bytes()).unwrap();
    s.write_all(send).unwrap();
    s.flush().unwrap();
    drop(s);
    std::thread::sleep(Duration::from_millis(200));
}

struct Counting(ToFolder, usize);
impl Deliver for Counting {
    fn deliver(&mut self, p: &Path, m: &Meta, f: &Peer) -> std::io::Result<String> { self.1 += 1; self.0.deliver(p, m, f) }
}

#[test]
fn interrupted_upload_and_download_resume() {
    let env = Env::new("resume", 3 * 1024, 2 * 1024);
    let mut phone = env.relay(&env.phone, &env.laptop, "phone");
    let mut laptop = env.relay(&env.laptop, &env.phone, "laptop");
    let payload = data(3 * CHUNK + 999, 7);
    let src = env.dir.join("big.bin");
    std::fs::write(&src, &payload).unwrap();
    laptop.queue_file(&src, &env.phone.id, "").unwrap();
    // First attempt: create on the server, then the connection drops in the middle of chunk 0.
    let mut lc = Client::new(env.access(&env.laptop, false, true));
    let total = laptop.outs()[0].total;
    let st = lc.create(&env.phone.id, total).unwrap();
    // Seed the queue with the server id as if the app had crashed right after `create`.
    let mut q: serde_json::Value = serde_json::from_slice(&std::fs::read(env.dir.join("laptop/queue.json")).unwrap()).unwrap();
    q["outs"][0]["server_id"] = serde_json::Value::String(st.id.clone());
    std::fs::write(env.dir.join("laptop/queue.json"), serde_json::to_vec(&q).unwrap()).unwrap();
    let mut laptop = env.relay(&env.laptop, &env.phone, "laptop");
    let sealer = galaxy_relay::crypto::Sealer::from_state(laptop.outs()[0].seal.as_ref().unwrap()).unwrap();
    let prefix = sealer.bytes_at(0, |_, _| Ok(())).unwrap();
    let mut first = prefix.clone();
    first.extend_from_slice(&sealer.bytes_at(prefix.len() as u64, |o, b| { b.copy_from_slice(&payload[o as usize..o as usize + b.len()]); Ok(()) }).unwrap()[..1_000_000]);
    torn_put(&env, &env.laptop, &st.id, 0, prefix.len() + CHUNK + 16, &first);
    let have = lc.upload_state(&st.id).unwrap().received;
    assert_eq!(have, first.len() as u64, "bytes before the drop are kept");
    // The app resumes from the server's count (mid-chunk) and finishes.
    let rep = laptop.sync(&mut lc, &opts(), &mut ToFolder(env.dir.join("x")), &mut |_| {}).unwrap();
    assert_eq!(rep.uploaded, 1);
    assert_eq!(laptop.outs()[0].state, OutState::Waiting);

    // Download on the phone is stopped after the first chunk, then resumed.
    let mut pc = Client::new(env.access(&env.phone, true, false));
    let stop = phone.stop.clone();
    let mut dl = Counting(ToFolder(env.dir.join("phone-dl")), 0);
    let r = phone.sync(&mut pc, &opts(), &mut dl, &mut |e| if let Event::In { done, .. } = e { if done >= CHUNK as u64 { stop.store(true, Ordering::Relaxed); } });
    assert!(r.is_err() || dl.1 == 0);
    let done = phone.ins()[0].chunks_done;
    assert!(done >= 1 && done < 4, "partial download kept ({done} chunks)");
    phone.stop.store(false, Ordering::Relaxed);
    let mut asked_from = Vec::new();
    let rep = phone.sync(&mut pc, &opts(), &mut dl, &mut |e| if let Event::In { done, .. } = e { asked_from.push(done) }).unwrap();
    assert_eq!(rep.received, 1);
    assert!(asked_from[0] > CHUNK as u64, "resumed, not restarted");
    assert_eq!(std::fs::read(env.dir.join("phone-dl/big.bin")).unwrap(), payload);
    assert_eq!(dl.1, 1);
}

#[test]
fn long_poll_wakes_on_new_item() {
    let env = Env::new("poll", 3 * 1024, 2 * 1024);
    let mut lc = Client::new(env.access(&env.laptop, true, true));
    let mut laptop = env.relay(&env.laptop, &env.phone, "laptop");
    laptop.sync(&mut lc, &opts(), &mut ToFolder(env.dir.join("dl")), &mut |_| {}).unwrap();
    let acc = env.access(&env.phone, false, true);
    let (laptop_id, dir) = (env.laptop.peer(), env.dir.clone());
    let phone_keys = env.phone.keys.clone();
    let phone_id = env.phone.id.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        let mut phone = Relay::open(&dir.join("phone"), phone_id, phone_keys, vec![laptop_id.clone()]).unwrap();
        phone.queue_spooled(&mut &b"ping"[..], "ping.txt", 4, "text/plain", &laptop_id.id).unwrap();
        phone.sync(&mut Client::new(acc), &opts(), &mut ToFolder(dir.join("x")), &mut |_| {}).unwrap();
    });
    let t0 = Instant::now();
    assert!(laptop.wait_changes(&mut lc, 20).unwrap());
    let waited = t0.elapsed();
    assert!(waited >= Duration::from_millis(500) && waited < Duration::from_secs(10), "woke after {waited:?}");
    t.join().unwrap();
    let rep = laptop.sync(&mut lc, &opts(), &mut ToFolder(env.dir.join("dl")), &mut |_| {}).unwrap();
    assert_eq!(rep.received, 1);
    // metered: only report, don't download
    let mut phone = env.relay(&env.phone, &env.laptop, "phone2");
    phone.queue_spooled(&mut &b"later"[..], "later.txt", 5, "", &env.laptop.id).unwrap();
    phone.sync(&mut Client::new(env.access(&env.phone, false, true)), &opts(), &mut ToFolder(env.dir.join("x")), &mut |_| {}).unwrap();
    let rep = laptop.sync(&mut lc, &SyncOpts { download: false, upload: false }, &mut ToFolder(env.dir.join("dl")), &mut |_| {}).unwrap();
    assert_eq!((rep.skipped, rep.received), (1, 0));
    assert!(!env.dir.join("dl/later.txt").exists());
}

#[test]
fn devices_file_reload_and_removal() {
    let env = Env::new("devs", 3 * 1024, 2 * 1024);
    let mut pc = Client::new(env.access(&env.phone, false, true));
    assert!(pc.status().is_ok());
    // the laptop re-registers without the phone (unpaired)
    let devices = DevicesFile { v: 1, devices: vec![env.laptop.entry()] };
    std::thread::sleep(Duration::from_millis(1100)); // distinct mtime
    std::fs::write(env.dir.join("etc/devices.json"), serde_json::to_vec(&devices).unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(2100));
    assert!(matches!(pc.status(), Err(Error::Api(401, _))));
    // an invalid file keeps the previous list instead of locking everyone out
    std::thread::sleep(Duration::from_millis(1100));
    std::fs::write(env.dir.join("etc/devices.json"), b"{broken").unwrap();
    std::thread::sleep(Duration::from_millis(2100));
    assert!(Client::new(env.access(&env.laptop, false, true)).status().is_ok());
    let mut bad = DevicesFile { v: 1, devices: vec![env.laptop.entry()] };
    bad.devices[0].id = "../x".into();
    assert!(bad.validate().is_err());
}

/// A file edited (same size) before its first byte went out gets a new key: the old key may have
/// sealed the old content already, and one key must never seal two contents.
#[test]
fn changed_waiting_file_gets_a_new_key() {
    let env = Env::new("newkey", 3 * 1024, 2 * 1024);
    let mut laptop = env.relay(&env.laptop, &env.phone, "laptop");
    let mut phone = env.relay(&env.phone, &env.laptop, "phone");
    let src = env.dir.join("note.bin");
    std::fs::write(&src, data(5000, 1)).unwrap();
    laptop.queue_file(&src, &env.phone.id, "").unwrap();
    let old = laptop.outs()[0].seal.as_ref().unwrap().key.clone();
    let f = std::fs::File::options().write(true).open(&src).unwrap();
    std::io::Write::write_all(&mut &f, &data(5000, 2)).unwrap();
    f.set_modified(std::time::SystemTime::now() + Duration::from_secs(5)).unwrap();
    drop(f);
    let mut lc = Client::new(env.access(&env.laptop, false, true));
    assert_eq!(laptop.sync(&mut lc, &opts(), &mut ToFolder(env.dir.join("x")), &mut |_| {}).unwrap().uploaded, 1);
    assert_ne!(laptop.outs()[0].seal.as_ref().unwrap().key, old);
    let mut pc = Client::new(env.access(&env.phone, true, false));
    phone.sync(&mut pc, &opts(), &mut ToFolder(env.dir.join("dl")), &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(env.dir.join("dl/note.bin")).unwrap(), data(5000, 2));
}
