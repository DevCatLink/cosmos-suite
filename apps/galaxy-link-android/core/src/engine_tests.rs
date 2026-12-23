//! End-to-end test of the core against a fake laptop on 127.0.0.1: real TLS 1.3 with pinning,
//! QR pairing (both proofs), hello, ping/pong, and an outgoing file resumed at an offset.
//! Without a JVM the Java bridge calls are no-ops, so this runs on the build host.

use std::io::Write;
use std::net::TcpListener;
use std::os::fd::IntoRawFd;
use std::sync::atomic::Ordering;
use std::time::Duration;

use galaxy_link_proto::frame::{read_frame, write_frame};
use galaxy_link_proto::pair::{proof, PairInfo};
use galaxy_link_proto::tls::{peer_fingerprint, server_config, Identity};
use galaxy_link_proto::Msg;
use sha2::{Digest, Sha256};

use super::*;

fn next(tls: &mut rustls::StreamOwned<rustls::ServerConnection, std::net::TcpStream>) -> (Msg, Vec<u8>) {
    loop {
        let f = read_frame(tls).expect("read").expect("frame");
        if !matches!(f.msg, Msg::Battery { .. } | Msg::Media { .. }) { return (f.msg, f.payload); }
    }
}

#[test]
fn pair_hello_ping_and_resumed_send() {
    let dir = std::env::temp_dir().join(format!("glink-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let laptop = Identity::generate("Galaxy Book S").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let info = PairInfo { host: format!("127.0.0.1:{port}"), id: "laptop-uuid".into(), code: "123456".into(), fp: laptop.fingerprint() };

    let core = Core::new(&dir, "Z Flip7".into(), "SM-F766B".into(), "1.0".into()).unwrap();
    RUNNING.store(true, Ordering::Release);
    let th = std::thread::spawn(move || core.run());
    post(Ev::Cmd(Cmd::Net { wifi: true, hotspot_ip: None }));
    post(Ev::Cmd(Cmd::PairQr { url: info.to_url() }));

    // ---- laptop side
    let (sock, _) = listener.accept().unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let conn = rustls::ServerConnection::new(server_config(&laptop).unwrap()).unwrap();
    let mut tls = rustls::StreamOwned::new(conn, sock);
    let (m, _) = next(&mut tls);
    let phone_fp = peer_fingerprint(tls.conn.peer_certificates()).expect("phone presented a certificate");
    let Msg::PairReq { proof: p, name, .. } = m else { panic!("expected pair_req, got {m:?}") };
    assert_eq!(name, "Z Flip7");
    assert_eq!(p, proof("123456", &laptop.fingerprint(), &phone_fp, "phone"), "phone proof binds code + both certs");
    write_frame(&mut tls, &Msg::PairOk { id: "laptop-uuid".into(), name: "Galaxy Book S".into(),
        proof: proof("123456", &laptop.fingerprint(), &phone_fp, "laptop") }, &[]).unwrap();
    tls.flush().unwrap();
    let (m, _) = next(&mut tls);
    assert!(matches!(m, Msg::Hello { .. }), "phone says hello after pairing, got {m:?}");
    write_frame(&mut tls, &Msg::Hello { name: "Galaxy Book S".into(), model: "NP767XMA".into(), battery: Some(77), charging: Some(false), app_v: "1".into() }, &[]).unwrap();
    write_frame(&mut tls, &Msg::Ping, &[]).unwrap();
    tls.flush().unwrap();
    assert_eq!(next(&mut tls).0, Msg::Pong);

    // Trust was stored with the laptop's fingerprint.
    let trust: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("trust.json")).unwrap()).unwrap();
    assert_eq!(trust["peers"][0]["fp"], laptop.fingerprint());

    // ---- phone -> laptop file, resumed at 1000 bytes (as if an earlier attempt broke off)
    let data: Vec<u8> = (0..(3 * galaxy_link_proto::CHUNK + 1234)).map(|i| (i * 7 % 251) as u8).collect();
    let path = dir.join("src.bin");
    std::fs::write(&path, &data).unwrap();
    let fd = std::fs::File::open(&path).unwrap().into_raw_fd();
    post(Ev::Cmd(Cmd::SendFiles { files: vec![SendFile { fd, name: "clip.mp4".into(), size: data.len() as u64, mime: "video/mp4".into() }] }));
    let (m, _) = next(&mut tls);
    let Msg::FileOffer { id, name, size, .. } = m else { panic!("expected file_offer, got {m:?}") };
    assert_eq!((name.as_str(), size), ("clip.mp4", data.len() as u64));
    write_frame(&mut tls, &Msg::FileAccept { id: id.clone(), offset: 1000 }, &[]).unwrap();
    tls.flush().unwrap();
    let mut got = data[..1000].to_vec();
    loop {
        match next(&mut tls) {
            (Msg::FileData { offset, len, .. }, payload) => {
                assert_eq!(offset as usize, got.len());
                assert_eq!(len as usize, payload.len());
                got.extend_from_slice(&payload);
            }
            (Msg::FileDone { sha256, .. }, _) => {
                let want: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
                assert_eq!(sha256, want, "checksum covers the resumed prefix too");
                break;
            }
            (m, _) => panic!("unexpected {m:?}"),
        }
    }
    assert_eq!(got, data);

    // Laptop reports a checksum mismatch: the phone must offer the file again, once.
    write_frame(&mut tls, &Msg::FileReject { id: id.clone(), reason: Some("checksum mismatch".into()) }, &[]).unwrap();
    tls.flush().unwrap();
    let (m, _) = next(&mut tls);
    assert!(matches!(&m, Msg::FileOffer { id: again, .. } if *again == id), "re-offer after checksum reject, got {m:?}");
    write_frame(&mut tls, &Msg::FileAccept { id: id.clone(), offset: 0 }, &[]).unwrap();
    tls.flush().unwrap();
    let mut total = 0usize;
    loop {
        match next(&mut tls) {
            (Msg::FileData { .. }, payload) => total += payload.len(),
            (Msg::FileDone { .. }, _) => break,
            (m, _) => panic!("unexpected {m:?}"),
        }
    }
    assert_eq!(total, data.len());
    write_frame(&mut tls, &Msg::FileOk { id }, &[]).unwrap();
    tls.flush().unwrap();

    post(Ev::Cmd(Cmd::Shutdown));
    th.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pair against the laptop's real read path (laptop_sim = copy of Cosmos Share's Chan/serve).
/// Repeated because the original bug depended on how TCP segments were coalesced.
#[test]
fn pairs_with_the_laptops_actual_read_path() {
    for round in 0..5 {
        let dir = std::env::temp_dir().join(format!("glink-sim-{}-{round}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let laptop = Identity::generate("Galaxy Book S").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let info = PairInfo { host: format!("127.0.0.1:{port}"), id: "laptop-uuid".into(), code: "654321".into(), fp: laptop.fingerprint() };

        let core = Core::new(&dir, "Z Flip7".into(), "SM-F766B".into(), "1.0".into()).unwrap();
        RUNNING.store(true, Ordering::Release);
        let th = std::thread::spawn(move || core.run());
        post(Ev::Cmd(Cmd::PairQr { url: info.to_url() }));

        let (sock, _) = listener.accept().unwrap();
        let conn = rustls::ServerConnection::new(server_config(&laptop).unwrap()).unwrap();
        let r = crate::laptop_sim::serve_pairing(rustls::Connection::Server(conn), sock, "654321", &laptop.fingerprint(), Duration::from_secs(5));
        post(Ev::Cmd(Cmd::Shutdown));
        th.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let seen = r.unwrap_or_else(|e| panic!("round {round}: {e}"));
        assert!(seen.contains(&"hello"), "round {round}: phone's hello reached the laptop: {seen:?}");
    }
}

/// Wrong code -> "Laptop rejected the code"; nothing listening -> "Couldn't reach <addr>".
#[test]
fn pairing_errors_are_explained() {
    let dir = std::env::temp_dir().join(format!("glink-err-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let laptop = Identity::generate("Galaxy Book S").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let core = Core::new(&dir, "Z Flip7".into(), "SM-F766B".into(), "1.0".into()).unwrap();
    RUNNING.store(true, Ordering::Release);
    let th = std::thread::spawn(move || core.run());

    // The phone uses 111111, the laptop expects 222222.
    let info = PairInfo { host: format!("127.0.0.1:{port}"), id: "l".into(), code: "111111".into(), fp: laptop.fingerprint() };
    post(Ev::Cmd(Cmd::PairQr { url: info.to_url() }));
    let (sock, _) = listener.accept().unwrap();
    let conn = rustls::ServerConnection::new(server_config(&laptop).unwrap()).unwrap();
    let r = crate::laptop_sim::serve_pairing(rustls::Connection::Server(conn), sock, "222222", &laptop.fingerprint(), Duration::from_secs(5));
    assert!(r.unwrap_err().contains("wrong pairing code"));

    // Nothing listens on this port any more.
    drop(listener);
    let info = PairInfo { host: format!("127.0.0.1:{port}"), id: "l".into(), code: "111111".into(), fp: laptop.fingerprint() };
    std::thread::sleep(Duration::from_millis(300));
    post(Ev::Cmd(Cmd::PairQr { url: info.to_url() }));
    std::thread::sleep(Duration::from_millis(500));
    post(Ev::Cmd(Cmd::Shutdown));
    th.join().unwrap();
    let log = std::fs::read_to_string(dir.join("link.log")).unwrap();
    assert!(log.contains("Laptop rejected the code"), "{log}");
    assert!(log.contains(&format!("Couldn't reach 127.0.0.1:{port}")), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another computer answers on the laptop's last address: one try there, then mDNS, no busy loop.
#[test]
fn wrong_laptop_is_not_hammered() {
    let dir = std::env::temp_dir().join(format!("glink-wrong-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (laptop, other) = (Identity::generate("Galaxy Book S").unwrap(), Identity::generate("Other PC").unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let store = Store::new(&dir);
    let mut trust = TrustStore::default();
    trust.trust(galaxy_link_proto::pair::TrustedPeer { id: "l".into(), name: "Galaxy Book S".into(), model: String::new(), fp: laptop.fingerprint(), paired_ms: 0 });
    store.save_trust(&trust);
    store.save_peer_extra(&PeerExtra { last_addr: addr, model: String::new() });
    let core = Core::new(&dir, "Z Flip7".into(), "SM-F766B".into(), "1.0".into()).unwrap();
    RUNNING.store(true, Ordering::Release);
    let th = std::thread::spawn(move || core.run());
    post(Ev::Cmd(Cmd::Net { wifi: true, hotspot_ip: None }));
    listener.set_nonblocking(true).unwrap();
    let (mut tries, t) = (0, Instant::now());
    while t.elapsed() < Duration::from_secs(2) {
        let Ok((sock, _)) = listener.accept() else { std::thread::sleep(Duration::from_millis(5)); continue };
        tries += 1;
        sock.set_nonblocking(false).unwrap();
        let mut conn = rustls::ServerConnection::new(server_config(&other).unwrap()).unwrap();
        let _ = conn.complete_io(&mut &sock);
    }
    post(Ev::Cmd(Cmd::Shutdown));
    th.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(tries, 1);
}
