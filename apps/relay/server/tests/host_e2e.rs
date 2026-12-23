//! The laptop host service against the real `galaxy-relay` binary: registration "over SSH"
//! (a stand-in ssh that runs the command locally), key exchange as Cosmos Link would carry it,
//! phone -> laptop delivery through the long-poll, laptop -> phone, status lines.

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use galaxy_link_proto::Msg;
use galaxy_relay::admin::SshTarget;
use galaxy_relay::client::{Access, Client};
use galaxy_relay::crypto::Keypair;
use galaxy_relay::host::{Host, HostConfig, Phase, Received};
use galaxy_relay::sync::{Peer, Relay, SyncOpts, ToFolder};

struct Daemon(Child, PathBuf);
impl Drop for Daemon { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); let _ = std::fs::remove_dir_all(&self.1); } }

fn free_port() -> u16 { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() }

fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(secs), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn laptop_host_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_galaxy-relay");
    let dir = std::env::temp_dir().join(format!("galaxy-relay-host-{}", galaxy_relay::new_id()));
    std::fs::create_dir_all(dir.join("etc/devices")).unwrap();
    let (p1, p2) = (free_port(), free_port());
    let cfg = serde_json::json!({
        "local_listen": format!("127.0.0.1:{p1}"), "lan_listen": format!("127.0.0.1:{p2}"),
        "public_url": format!("http://127.0.0.1:{p1}"), "data_dir": dir.join("data"),
        "devices_file": dir.join("etc/devices/devices.json"), "lan_cert": dir.join("etc/lan-cert.der"),
        "lan_key": dir.join("etc/lan-key.der"), "min_free_mb": 1
    });
    let cfg_path = dir.join("etc/config.json");
    std::fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
    assert!(Command::new(bin).args(["gen-cert", "--config", cfg_path.to_str().unwrap()]).status().unwrap().success());
    let child = Command::new(bin).args(["serve", "--config", cfg_path.to_str().unwrap()]).spawn().unwrap();
    let _d = Daemon(child, dir.clone());
    wait_for("daemon", 10, || std::net::TcpStream::connect(("127.0.0.1", p1)).is_ok());

    // stand-in for ssh.exe: runs the remote command locally against the test config
    let ssh = dir.join("fake-ssh.sh");
    std::fs::write(&ssh, format!("#!/bin/sh\nfor last; do :; done\nexec $last --config {}\n", cfg_path.display())).unwrap();
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("key"), b"not a key").unwrap();

    let sent: Arc<Mutex<Vec<Msg>>> = Arc::default();
    let got: Arc<Mutex<Vec<Received>>> = Arc::default();
    let (s2, g2) = (sent.clone(), got.clone());
    let host = Host::start(HostConfig {
        data_dir: dir.join("laptop/relay"), downloads: dir.join("laptop/Downloads/Galaxy Share"), device_name: "Galaxy Book S".into(),
        ssh: { let t = SshTarget { ssh_exe: ssh, key: dir.join("key"), user: "me".into(), hosts: vec!["home".into()], port: 22, remote_bin: bin.into() }; Box::new(move || Some(t.clone())) },
        on_change: Box::new(|| {}),
        on_received: Box::new(move |r| g2.lock().unwrap().push(r.clone())),
        send_link: Box::new(move |m| { s2.lock().unwrap().push(m); true }),
        log: Box::new(|_| {}),
    });
    assert_eq!(host.status().line, "Not set up"); // "Off" only after it was set up once
    host.network_changed(true, false);
    host.set_enabled(true);
    wait_for("laptop registration", 20, || host.status().phase == Phase::NeedsPhone);

    // Cosmos Link: hello -> relay_offer; the phone answers relay_keys -> laptop registers it -> relay_ready
    host.on_link_hello("link-uuid");
    let offer = sent.lock().unwrap().iter().find_map(|m| if let Msg::RelayOffer { .. } = m { Some(m.clone()) } else { None }).expect("relay_offer");
    let Msg::RelayOffer { laptop_id, laptop_pk, url, lan, lan_fp, .. } = offer else { unreachable!() };
    assert_eq!(lan, format!("127.0.0.1:{p2}"));
    let phone_keys = Keypair::generate();
    let (phone_id, token) = (galaxy_relay::new_id(), galaxy_relay::b64(&galaxy_relay::random::<32>()));
    assert!(host.on_link_msg("link-uuid", "Galaxy Z Flip7", &Msg::RelayKeys { id: phone_id.clone(), pk: phone_keys.pk.clone(), token_sha256: galaxy_relay::sha256_hex(token.as_bytes()) }));
    wait_for("relay_ready", 20, || sent.lock().unwrap().iter().any(|m| matches!(m, Msg::RelayReady { ok: true, .. })));
    wait_for("ready", 20, || host.ready() && host.status().phase == Phase::Ready);
    assert_eq!(host.status().line, "On · nothing waiting");

    // phone -> laptop, delivered through the laptop's open long-poll
    let access = Access { device_id: phone_id.clone(), token, lan, lan_fp, public_url: url };
    let laptop = Peer { id: laptop_id, name: "Galaxy Book S".into(), pk: laptop_pk };
    let mut phone = Relay::open(&dir.join("phone"), phone_id.clone(), phone_keys, vec![laptop.clone()]).unwrap();
    let mut pc = Client::new(access);
    phone.queue_spooled(&mut &b"Foto vom Handy"[..], "IMG_0001.jpg", 14, "image/jpeg", &laptop.id).unwrap();
    phone.sync(&mut pc, &SyncOpts { download: true, upload: true }, &mut ToFolder(dir.join("phone/dl")), &mut |_| {}).unwrap();
    wait_for("delivery to the laptop", 20, || !got.lock().unwrap().is_empty());
    let r = got.lock().unwrap()[0].clone();
    assert_eq!((r.name.as_str(), r.from.as_str()), ("IMG_0001.jpg", "Galaxy Z Flip7"));
    assert_eq!(std::fs::read(&r.path).unwrap(), b"Foto vom Handy");
    assert!(r.path.starts_with(dir.join("laptop/Downloads/Galaxy Share")));

    // laptop -> phone
    let f = dir.join("Bericht.pdf");
    std::fs::write(&f, b"%PDF-1.7 test").unwrap();
    host.send_files(vec![f]).unwrap();
    wait_for("upload line", 20, || host.status().items.iter().any(|i| i.line.starts_with("Waiting on relay server")));
    phone.sync(&mut pc, &SyncOpts { download: true, upload: true }, &mut ToFolder(dir.join("phone/dl")), &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(dir.join("phone/dl/Bericht.pdf")).unwrap(), b"%PDF-1.7 test");
    wait_for("delivered line", 20, || host.status().items.iter().any(|i| i.line == "Delivered via relay server"));

    // metered: report, don't download
    host.network_changed(true, true);
    phone.queue_spooled(&mut &[0u8; 3000][..], "big.mov", 3000, "", &laptop.id).unwrap();
    phone.sync(&mut pc, &SyncOpts { download: true, upload: true }, &mut ToFolder(dir.join("phone/dl")), &mut |_| {}).unwrap();
    host.network_changed(true, true); // (a metered laptop checks every 5 min; poke it like a network change would)
    wait_for("metered line", 20, || host.status().line.contains("waiting for you"));
    assert_eq!(got.lock().unwrap().len(), 1);
    host.download_now();
    wait_for("download on request", 20, || got.lock().unwrap().len() == 2);

    // cancelled while offline: the server's copy goes with the next pass
    let id = phone.queue_spooled(&mut &[1u8; 2000][..], "weg.txt", 2000, "", &laptop.id).unwrap();
    phone.sync(&mut pc, &SyncOpts { download: true, upload: true }, &mut ToFolder(dir.join("phone/dl")), &mut |_| {}).unwrap();
    let sid = phone.outs().iter().find(|o| o.local_id == id).unwrap().server_id.clone().unwrap();
    assert!(pc.upload_state(&sid).is_ok());
    phone.cancel(None, &id);
    phone.sync(&mut pc, &SyncOpts { download: true, upload: true }, &mut ToFolder(dir.join("phone/dl")), &mut |_| {}).unwrap();
    assert!(pc.upload_state(&sid).is_err());

    // a download was interrupted and its partial file is gone: it starts over
    let big: Vec<u8> = (0..3 * galaxy_relay::CHUNK + 5).map(|i| (i % 253) as u8).collect();
    let f = dir.join("Gross.bin");
    std::fs::write(&f, &big).unwrap();
    host.send_files(vec![f]).unwrap();
    wait_for("big upload", 20, || host.status().items.iter().any(|i| i.name == "Gross.bin" && i.line.starts_with("Waiting on relay server")));
    let stop = phone.stop.clone();
    let _ = phone.sync(&mut pc, &SyncOpts { download: true, upload: true }, &mut ToFolder(dir.join("phone/dl")), &mut |_| stop.store(true, std::sync::atomic::Ordering::Relaxed));
    let part = phone.ins()[0].part.clone();
    assert!(phone.ins()[0].chunks_done > 0 && part.exists());
    std::fs::remove_file(part).unwrap();
    phone.stop.store(false, std::sync::atomic::Ordering::Relaxed);
    phone.sync(&mut pc, &SyncOpts { download: true, upload: true }, &mut ToFolder(dir.join("phone/dl")), &mut |_| {}).unwrap();
    assert!(std::fs::read(dir.join("phone/dl/Gross.bin")).unwrap() == big);

    // switch off: the phone is told
    host.set_enabled(false);
    assert!(sent.lock().unwrap().iter().any(|m| matches!(m, Msg::RelayOff)));
    host.set_enabled(true);
    wait_for("ready again", 20, || host.status().phase == Phase::Ready);
    host.stop();

    // an update that no longer finds server details: a registered laptop keeps working without them
    let start = |sub: &str| Host::start(HostConfig {
        data_dir: dir.join(sub), downloads: dir.join("laptop/Downloads/Galaxy Share"), device_name: "Galaxy Book S".into(),
        ssh: Box::new(|| None), on_change: Box::new(|| {}), on_received: Box::new(|_| {}), send_link: Box::new(|_| true), log: Box::new(|_| {}),
    });
    let host = start("laptop/relay");
    host.network_changed(true, false);
    wait_for("ready without server details", 20, || host.status().phase == Phase::Ready && host.ready());
    let f = dir.join("Danach.txt");
    std::fs::write(&f, b"noch da").unwrap();
    host.send_files(vec![f]).unwrap();
    wait_for("upload without server details", 20, || host.status().items.iter().any(|i| i.name == "Danach.txt" && i.line.starts_with("Waiting on relay server")));
    phone.sync(&mut pc, &SyncOpts { download: true, upload: true }, &mut ToFolder(dir.join("phone/dl")), &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(dir.join("phone/dl/Danach.txt")).unwrap(), b"noch da");
    host.stop();

    // a PC that was never registered says so
    let host = start("other/relay");
    host.set_enabled(true);
    wait_for("not set up line", 20, || host.status().line == galaxy_relay::admin::NOT_CONFIGURED);
    assert!(!host.ready());
    host.stop();
}
