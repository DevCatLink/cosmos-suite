//! UDP video out: encrypted chunks + parity (see galaxy_display_proto::udp). The tablet's address
//! is learned from its authenticated hello packets, which it repeats every second; a listener
//! thread picks them up so the stream loop never polls the socket.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use galaxy_display_proto::udp::{self, Crypt, DIR_LAPTOP, KIND_HELLO};

pub struct UdpOut {
    sock: UdpSocket,
    crypt: Crypt,
    peer: Arc<Mutex<Option<SocketAddr>>>,
    quit: Arc<AtomicBool>,
    pub port: u16,
}

impl UdpOut {
    pub fn bind(key: [u8; 16]) -> std::io::Result<UdpOut> {
        let sock = UdpSocket::bind(("0.0.0.0", galaxy_display_proto::UDP_PORT)).or_else(|_| UdpSocket::bind(("0.0.0.0", 0)))?;
        let port = sock.local_addr()?.port();
        let peer = Arc::new(Mutex::new(None));
        let quit = Arc::new(AtomicBool::new(false));
        let (rs, p2, q2) = (sock.try_clone()?, peer.clone(), quit.clone());
        rs.set_read_timeout(Some(Duration::from_millis(500)))?;
        std::thread::Builder::new().name("udp-hello".into()).spawn(move || {
            let opener = Crypt::new(&key, DIR_LAPTOP);
            let mut buf = [0u8; 256];
            while !q2.load(Ordering::Relaxed) {
                let (n, from) = match rs.recv_from(&mut buf) {
                    Ok(x) => x,
                    Err(e) => {
                        // anything but the time limit returns at once (e.g. the tablet's port is closed)
                        if !matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) { std::thread::sleep(Duration::from_millis(50)); }
                        continue;
                    }
                };
                if let Some(p) = opener.open(&buf[..n]) {
                    if p.first() == Some(&KIND_HELLO) { *p2.lock().unwrap() = Some(from); }
                }
            }
        })?;
        Ok(UdpOut { sock, crypt: Crypt::new(&key, DIR_LAPTOP), peer, quit, port })
    }

    /// Send one access unit. false = no tablet address yet (frame dropped; ask for a key frame).
    pub fn send(&mut self, sid: u32, id: u32, ts: i64, key: bool, data: &[u8]) -> bool {
        let Some(to) = *self.peer.lock().unwrap() else { return false };
        for p in udp::packetize(sid, id, ts, key, data) {
            let pkt = self.crypt.seal(&p);
            // a full socket buffer drops this packet; parity or a key frame request covers it
            let _ = self.sock.send_to(&pkt, to);
        }
        true
    }
}

impl Drop for UdpOut {
    fn drop(&mut self) { self.quit.store(true, Ordering::Relaxed); }
}
