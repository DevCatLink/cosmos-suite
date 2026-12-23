//! A TLS connection shared by one blocking reader thread and any number of writers.
//!
//! rustls connections are plain state machines, so the socket is split:
//! - the reader blocks in `recv` holding no lock, then feeds the bytes in under the state lock;
//! - a writer takes the *write* lock (keeps record order), encrypts under the state lock (µs),
//!   releases it, and only then writes to the socket.
//!
//! So a large video frame crawling over a weak Wi-Fi link never delays the processing of
//! incoming pen input, and an idle connection costs nothing (no polling, no timers).
//! TLS records the reader side produces (key updates) wait in the state machine and leave with
//! the next write, which keeps their order intact.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Mutex;

use crate::frame::{encode, Decoder, Frame, FrameError};
use crate::Msg;

pub struct Chan {
    state: Mutex<rustls::Connection>,
    out: Mutex<TcpStream>,
    /// Same socket, used only to shut it down without waiting for a stuck writer.
    ctl: TcpStream,
    peer: Option<SocketAddr>,
    local: Option<SocketAddr>,
}

fn tls_err(e: rustls::Error) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, e) }
fn frame_err(e: FrameError) -> io::Error {
    match e { FrameError::Io(e) => e, o => io::Error::new(io::ErrorKind::InvalidData, o.to_string()) }
}

impl Chan {
    /// Run the handshake on the blocking socket, then return the shared channel and the reader socket.
    pub fn establish(mut conn: rustls::Connection, mut sock: TcpStream) -> io::Result<(Chan, TcpStream)> {
        sock.set_nodelay(true).ok();
        // a peer that vanished (Wi-Fi gone) must not block a writer for minutes
        sock.set_write_timeout(Some(std::time::Duration::from_secs(3))).ok();
        conn.set_buffer_limit(None); // whole video frames are queued at once; we bound frames in flight instead
        while conn.is_handshaking() { conn.complete_io(&mut sock)?; }
        while conn.wants_write() { conn.write_tls(&mut sock)?; }
        let reader = sock.try_clone()?;
        let ctl = sock.try_clone()?;
        let (peer, local) = (sock.peer_addr().ok(), sock.local_addr().ok());
        Ok((Chan { state: Mutex::new(conn), out: Mutex::new(sock), ctl, peer, local }, reader))
    }

    pub fn peer_addr(&self) -> Option<SocketAddr> { self.peer }
    pub fn local_addr(&self) -> Option<SocketAddr> { self.local }

    /// SHA-256 fingerprint of the peer's certificate.
    pub fn peer_fp(&self) -> Option<String> {
        let c = self.state.lock().unwrap();
        crate::tls::peer_fingerprint(c.peer_certificates())
    }

    /// 16-byte key for the UDP video channel, bound to this TLS session (RFC 8446 exporter).
    pub fn udp_key(&self) -> Option<[u8; 16]> {
        let c = self.state.lock().unwrap();
        c.export_keying_material([0u8; 16], b"galaxy-display udp v1", None).ok()
    }

    pub fn send(&self, msg: &Msg, payload: &[u8]) -> io::Result<()> {
        let bytes = encode(msg, payload).map_err(frame_err)?;
        let mut out = self.out.lock().unwrap();
        let mut records = Vec::with_capacity(bytes.len() + 64);
        {
            let mut c = self.state.lock().unwrap();
            c.writer().write_all(&bytes)?;
            while c.wants_write() { c.write_tls(&mut records)?; }
        }
        out.write_all(&records)
    }

    /// Close without ever blocking: a polite close_notify if no writer is busy, then shut the
    /// socket down (which also wakes a writer or reader stuck on it).
    pub fn close(&self) {
        if let Ok(mut out) = self.out.try_lock() {
            let mut records = Vec::new();
            if let Ok(mut c) = self.state.lock() {
                c.send_close_notify();
                while c.wants_write() { if c.write_tls(&mut records).is_err() { break; } }
            }
            let _ = out.set_write_timeout(Some(std::time::Duration::from_millis(200)));
            let _ = out.write_all(&records);
        }
        let _ = self.ctl.shutdown(Shutdown::Both);
    }

    /// Read frames until the peer closes (Ok) or the connection fails (Err).
    pub fn read_loop(&self, mut rsock: TcpStream, mut on_frame: impl FnMut(Frame) -> io::Result<()>) -> io::Result<()> {
        let mut buf = vec![0u8; 64 * 1024];
        let mut plain = vec![0u8; 64 * 1024];
        let mut dec = Decoder::new();
        // the handshake may already have taken in the first message: look at that before waiting
        let mut n = 0;
        loop {
            let mut closed = false;
            {
                let mut c = self.state.lock().unwrap();
                let mut rd = &buf[..n];
                loop {
                    if !rd.is_empty() {
                        c.read_tls(&mut rd)?;
                        c.process_new_packets().map_err(tls_err)?;
                    }
                    loop {
                        match c.reader().read(&mut plain) {
                            Ok(0) => { closed = true; break; }
                            Ok(k) => dec.push(&plain[..k]),
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) => return Err(e),
                        }
                    }
                    if rd.is_empty() { break; }
                }
            }
            loop {
                match dec.next() {
                    Ok(Some(f)) => on_frame(f)?,
                    Ok(None) => break,
                    Err(FrameError::BadHeader(_)) => {} // a newer peer's variant of a known message: skip it
                    Err(e) => return Err(frame_err(e)),
                }
            }
            if closed { return Ok(()); }
            n = rsock.read(&mut buf)?;
            if n == 0 { return Ok(()); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tls::{client_config, server_config, server_name, Identity};
    use std::net::TcpListener;
    use std::sync::Arc;

    #[test]
    fn duplex_and_exporter() {
        let laptop = Identity::generate("Book").unwrap();
        let tab = Identity::generate("Tab").unwrap();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let scfg = server_config(&laptop).unwrap();
        let srv = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let conn = rustls::Connection::Server(rustls::ServerConnection::new(scfg).unwrap());
            let (chan, rs) = Chan::establish(conn, s).unwrap();
            let chan = Arc::new(chan);
            let key = chan.udp_key().unwrap();
            let mut got = vec![];
            let c2 = chan.clone();
            chan.read_loop(rs, |f| {
                got.push(f.msg.clone());
                if let Msg::Ping { ts } = f.msg { c2.send(&Msg::Pong { ts, peer: 1 }, &[]).unwrap(); }
                if got.len() == 2 { return Err(io::Error::other("done")); }
                Ok(())
            }).ok();
            (got, key, chan.peer_fp().unwrap())
        });
        let ccfg = client_config(&tab, Some(&laptop.fingerprint())).unwrap();
        let conn = rustls::Connection::Client(rustls::ClientConnection::new(ccfg, server_name()).unwrap());
        let (chan, rs) = Chan::establish(conn, TcpStream::connect(addr).unwrap()).unwrap();
        let big = vec![7u8; 300_000];
        chan.send(&Msg::Video { sid: 1, id: 1, ts: 0, key: true, len: big.len() as u64 }, &big).unwrap();
        chan.send(&Msg::Ping { ts: 42 }, &[]).unwrap();
        let mut pong = None;
        chan.read_loop(rs, |f| { pong = Some(f.msg); Err(io::Error::other("done")) }).ok();
        let (got, key, fp) = srv.join().unwrap();
        assert!(matches!(got[0], Msg::Video { len: 300_000, .. }));
        assert_eq!(got[1], Msg::Ping { ts: 42 });
        assert_eq!(pong, Some(Msg::Pong { ts: 42, peer: 1 }));
        assert_eq!(chan.udp_key().unwrap(), key, "both ends derive the same UDP key");
        assert_eq!(fp, tab.fingerprint());
    }

    /// The other side's first message may arrive in one piece with the end of the handshake. It
    /// must be delivered at once, not when some later message happens to follow.
    #[test]
    fn message_right_after_the_handshake() {
        let laptop = Identity::generate("Book").unwrap();
        let tab = Identity::generate("Tab").unwrap();
        let scfg = server_config(&laptop).unwrap();
        for _ in 0..30 {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            let conn = rustls::Connection::Server(rustls::ServerConnection::new(scfg.clone()).unwrap());
            let srv = std::thread::spawn(move || {
                let (s, _) = l.accept().unwrap();
                s.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
                let (chan, rs) = Chan::establish(conn, s).unwrap();
                let mut got = None;
                chan.read_loop(rs, |f| { got = Some(f.msg); Err(io::Error::other("done")) }).ok();
                got
            });
            let ccfg = client_config(&tab, None).unwrap();
            let conn = rustls::Connection::Client(rustls::ClientConnection::new(ccfg, server_name()).unwrap());
            let (chan, _rs) = Chan::establish(conn, TcpStream::connect(addr).unwrap()).unwrap();
            chan.send(&Msg::KeyReq, &[]).unwrap();
            assert_eq!(srv.join().unwrap(), Some(Msg::KeyReq));
        }
    }
}
