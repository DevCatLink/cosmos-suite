//! The wireless display receiver against a PC simulated here: the control messages, RTSP, and a
//! real H.264 transport stream (tests/data, made with ffmpeg) with packets swapped and lost.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::mpsc::{channel, Receiver as Rx};
use std::sync::Arc;
use std::time::Duration;

use galaxy_display_proto::wfd::*;

const TS: &[u8] = include_bytes!("data/wfd.ts");
const ES: &[u8] = include_bytes!("data/wfd.h264");

fn next(rx: &Rx<Event>) -> Event { rx.recv_timeout(Duration::from_secs(5)).expect("an event") }

fn ready(port: u16, name: &str) -> Vec<u8> {
    let name: Vec<u8> = name.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let mut b = vec![1, 1, 0];
    b.extend((name.len() as u16).to_be_bytes());
    b.extend(name);
    b.extend([2, 0, 2]);
    b.extend(port.to_be_bytes());
    b.extend([3, 0, 16]);
    b.extend([7; 16]);
    let mut m = ((b.len() + 2) as u16).to_be_bytes().to_vec();
    m.extend(b);
    m
}

struct Pc { r: BufReader<TcpStream>, w: TcpStream, n: u32 }

impl Pc {
    fn read(&mut self) -> (String, String) {
        let (mut head, mut n) = (String::new(), 0);
        loop {
            let mut l = String::new();
            self.r.read_line(&mut l).unwrap();
            if l.trim().is_empty() { break; }
            if let Some(v) = l.to_lowercase().strip_prefix("content-length:") { n = v.trim().parse().unwrap(); }
            head += &l;
        }
        let mut b = vec![0; n];
        self.r.read_exact(&mut b).unwrap();
        (head, String::from_utf8(b).unwrap())
    }
    fn ask(&mut self, line: &str, body: &str) {
        self.n += 1;
        write!(self.w, "{line} RTSP/1.0\r\nCSeq: {}\r\nContent-Length: {}\r\n\r\n{body}", self.n, body.len()).unwrap();
    }
    fn ok(&mut self, req: &str, extra: &str) {
        let c = req.lines().find(|l| l.starts_with("CSeq")).unwrap();
        write!(self.w, "RTSP/1.0 200 OK\r\n{c}\r\n{extra}\r\n").unwrap();
    }
}

fn negotiate(l: &TcpListener) -> (Pc, u16) {
    let (s, _) = l.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut pc = Pc { r: BufReader::new(s.try_clone().unwrap()), w: s, n: 0 };
    pc.ask("OPTIONS *", "");
    assert!(pc.read().0.contains("org.wfa.wfd1.0"));
    let m2 = pc.read().0;
    assert!(m2.starts_with("OPTIONS * RTSP/1.0"));
    pc.ok(&m2, "Public: org.wfa.wfd1.0\r\n");
    pc.ask("GET_PARAMETER rtsp://localhost/wfd1.0", "wfd_video_formats\r\nwfd_audio_codecs\r\nwfd_client_rtp_ports\r\nwfd_display_edid\r\nwfd_unknown\r\n");
    let caps = pc.read().1;
    assert!(caps.contains("wfd_audio_codecs: none") && !caps.contains("unknown"), "{caps}");
    let edid = caps.lines().find_map(|l| l.strip_prefix("wfd_display_edid: 0001 ")).unwrap();
    let edid: Vec<u8> = (0..edid.len() / 2).map(|i| u8::from_str_radix(&edid[2 * i..2 * i + 2], 16).unwrap()).collect();
    assert_eq!((edid.len(), edid.iter().fold(0u8, |s, b| s.wrapping_add(*b))), (128, 0));
    if let Ok(f) = std::env::var("EDID_OUT") { std::fs::write(f, &edid).unwrap(); }
    pc.ask("SET_PARAMETER rtsp://localhost/wfd1.0", "wfd_video_formats: 00 00 02 10 00000000 20000000 00000000 00 0000 0000 00 none none\r\nwfd_presentation_URL: rtsp://127.0.0.1/wfd1.0/streamid=0 none\r\n");
    pc.read();
    pc.ask("SET_PARAMETER rtsp://localhost/wfd1.0", "wfd_trigger_method: SETUP\r\n");
    pc.read();
    let setup = pc.read().0;
    assert!(setup.starts_with("SETUP rtsp://127.0.0.1/wfd1.0/streamid=0 "), "{setup}");
    let port = setup.split("client_port=").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
    pc.ok(&setup, "Session: 12345678;timeout=30\r\nTransport: RTP/AVP/UDP;unicast;client_port=1;server_port=2\r\n");
    let play = pc.read().0;
    assert!(play.starts_with("PLAY") && play.contains("Session: 12345678\r\n"), "{play}");
    pc.ok(&play, "");
    assert!(pc.read().1.contains("microsoft_latency"));
    (pc, port)
}

fn packets() -> Vec<Vec<u8>> {
    TS.chunks(188 * 7).enumerate().map(|(i, d)| {
        let mut p = vec![0x80, 33];
        p.extend((65530u16.wrapping_add(i as u16)).to_be_bytes());
        p.extend([0; 8]);
        p.extend(d);
        p
    }).collect()
}

#[test]
fn a_pc_projects() {
    let (tx, rx) = channel();
    let r = Receiver::start(0, "Galaxy Tab", vec![], Arc::new(move |e| { let _ = tx.send(e); })).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut mice = TcpStream::connect(("127.0.0.1", r.port())).unwrap();
    mice.write_all(&ready(l.local_addr().unwrap().port(), "Büro\u{7}-PC")).unwrap();
    assert!(matches!(next(&rx), Event::Ask { name } if name == "Büro-PC"));
    r.accept();
    let (mut pc, port) = negotiate(&l);
    assert!(matches!(next(&rx), Event::Started { .. }));

    // everything arrives, two packets in the wrong order
    let out = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut ps = packets();
    ps.swap(3, 4);
    for p in &ps { out.send_to(p, ("127.0.0.1", port)).unwrap(); std::thread::sleep(Duration::from_micros(200)); }
    let (mut es, mut keys, mut n) = (vec![], 0, 0);
    assert!(matches!(next(&rx), Event::Format { w: 1920, h: 1200, .. }));
    while n < 12 {
        match next(&rx) { Event::Frame { data, key, .. } => { es.extend(data); n += 1; keys += key as u32; } _ => panic!("no frame") }
    }
    assert_eq!(keys, 2);
    assert!(es == ES, "the pictures arrive unchanged");

    // the PC keeps the session alive, then stops
    pc.ask("GET_PARAMETER rtsp://localhost/wfd1.0", "");
    assert!(pc.read().0.starts_with("RTSP/1.0 200"));
    pc.ask("SET_PARAMETER rtsp://localhost/wfd1.0", "wfd_trigger_method: TEARDOWN\r\n");
    assert!(matches!(next(&rx), Event::Ended(None)));

    // known by now: no question the second time, and the tablet can end it too
    mice.write_all(&ready(l.local_addr().unwrap().port(), "Büro-PC")).unwrap();
    let (mut pc, _) = negotiate(&l);
    assert!(matches!(next(&rx), Event::Started { .. }));
    r.stop();
    assert!(pc.read().0.starts_with("TEARDOWN"));
    assert!(matches!(next(&rx), Event::Ended(None)));
}

#[test]
fn a_loss_waits_for_the_next_key_frame() {
    let (tx, rx) = channel();
    let r = Receiver::start(0, "Tab", vec!["PC".into()], Arc::new(move |e| { let _ = tx.send(e); })).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut mice = TcpStream::connect(("127.0.0.1", r.port())).unwrap();
    mice.write_all(&ready(l.local_addr().unwrap().port(), "PC")).unwrap();
    let (mut pc, port) = negotiate(&l);
    let out = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut ps = packets();
    let gone = ps.len() / 4; // in the first group of pictures
    ps.remove(gone);
    for p in &ps { out.send_to(p, ("127.0.0.1", port)).unwrap(); std::thread::sleep(Duration::from_millis(2)); }
    let mut keys = vec![];
    while let Ok(e) = rx.recv_timeout(Duration::from_millis(500)) { if let Event::Frame { key, .. } = e { keys.push(key); } }
    let second = keys.iter().rposition(|k| *k).unwrap();
    assert!(second > 0 && second < 6 && keys.len() - second == 6, "{keys:?}");
    let ask = pc.read();
    assert!(ask.1.contains("wfd_idr_request"), "{ask:?}");
    // the PC goes away
    drop(mice);
    r.stop();
}
