//! The laptop's link code path, copied from Cosmos Share (apps/share/src/link/chan.rs
//! `Chan::establish` / `read_loop` / `send`, and the pairing branch of `serve()` in mod.rs) so the
//! phone core can be tested against exactly what the laptop does, including how it reads the socket.
//! Only `crate::log` calls were dropped. Keep in sync when the laptop code changes.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Mutex;
use std::time::Duration;

use galaxy_link_proto::frame::{encode, Decoder, Frame, FrameError};
use galaxy_link_proto::pair;
use galaxy_link_proto::Msg;

pub struct Chan {
    conn: Mutex<rustls::Connection>,
    sock: TcpStream,
}

fn tls_err(e: rustls::Error) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, e) }
fn frame_err(e: FrameError) -> io::Error { match e { FrameError::Io(e) => e, o => io::Error::new(io::ErrorKind::InvalidData, o.to_string()) } }

impl Chan {
    pub fn establish(mut conn: rustls::Connection, mut sock: TcpStream) -> io::Result<(Chan, TcpStream)> {
        sock.set_nodelay(true).ok();
        while conn.is_handshaking() {
            conn.complete_io(&mut sock)?;
        }
        let reader = sock.try_clone()?;
        Ok((Chan { conn: Mutex::new(conn), sock }, reader))
    }

    pub fn peer_fp(&self) -> Option<String> {
        let c = self.conn.lock().unwrap();
        galaxy_link_proto::tls::peer_fingerprint(c.peer_certificates())
    }

    fn flush(&self, c: &mut rustls::Connection) -> io::Result<()> {
        let mut s = &self.sock;
        while c.wants_write() { c.write_tls(&mut s)?; }
        Ok(())
    }

    pub fn send(&self, msg: &Msg, payload: &[u8]) -> io::Result<()> {
        let bytes = encode(msg, payload).map_err(frame_err)?;
        let mut c = self.conn.lock().unwrap();
        c.writer().write_all(&bytes)?;
        self.flush(&mut c)
    }

    pub fn close(&self) {
        if let Ok(mut c) = self.conn.lock() {
            c.send_close_notify();
            let _ = self.flush(&mut c);
        }
        let _ = self.sock.shutdown(Shutdown::Both);
    }

    pub fn read_loop(&self, mut rsock: TcpStream, mut on_frame: impl FnMut(Frame) -> io::Result<()>) -> io::Result<()> {
        let mut buf = vec![0u8; 64 * 1024];
        let mut plain = vec![0u8; 64 * 1024];
        let mut dec = Decoder::new();
        loop {
            let n = rsock.read(&mut buf)?;
            if n == 0 { return Ok(()); }
            let mut closed = false;
            {
                let mut c = self.conn.lock().unwrap();
                let mut rd = &buf[..n];
                while !rd.is_empty() {
                    c.read_tls(&mut rd)?;
                    c.process_new_packets().map_err(tls_err)?;
                    loop {
                        match c.reader().read(&mut plain) {
                            Ok(0) => { closed = true; break; }
                            Ok(k) => dec.push(&plain[..k]),
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) => return Err(e),
                        }
                    }
                }
                self.flush(&mut c)?;
            }
            loop {
                match dec.next() {
                    Ok(Some(f)) => on_frame(f)?,
                    Ok(None) => break,
                    Err(FrameError::BadHeader(_)) => {}
                    Err(e) => return Err(frame_err(e)),
                }
            }
            if closed { return Ok(()); }
        }
    }
}

/// The laptop's `serve()` for an unknown phone while the pairing window is open (server side).
/// Returns the message kinds it received after pairing, or the error that ended the session.
pub fn serve_pairing(conn: rustls::Connection, sock: TcpStream, code: &str, laptop_fp: &str, read_timeout: Duration) -> Result<Vec<&'static str>, String> {
    sock.set_read_timeout(Some(read_timeout)).ok();
    let (chan, rsock) = Chan::establish(conn, sock).map_err(|e| format!("link handshake: {e}"))?;
    let fp = chan.peer_fp().ok_or("no phone certificate")?;
    let mut paired = false;
    let mut seen = Vec::new();
    let r = chan.read_loop(rsock, |f| {
        if paired {
            seen.push(f.msg.kind());
            if matches!(f.msg, Msg::Hello { .. }) { return Err(io::Error::other("done")); }
            return Ok(());
        }
        match f.msg {
            Msg::PairReq { proof, .. } => {
                if !pair::ct_eq(&proof, &pair::proof(code, laptop_fp, &fp, "phone")) {
                    let _ = chan.send(&Msg::PairFail { reason: "Wrong code".into() }, &[]);
                    return Err(io::Error::other("wrong pairing code"));
                }
                chan.send(&Msg::PairOk { id: "laptop-uuid".into(), name: "Galaxy Book S".into(), proof: pair::proof(code, laptop_fp, &fp, "laptop") }, &[])?;
                chan.send(&Msg::Hello { name: "Galaxy Book S".into(), model: "Samsung Galaxy Book S".into(), battery: Some(80), charging: Some(true), app_v: "1".into() }, &[])?;
                paired = true;
                Ok(())
            }
            _ => Err(io::Error::other("expected pairing request")),
        }
    });
    chan.close();
    match r {
        Err(e) if e.to_string() == "done" => Ok(seen),
        Err(e) => Err(format!("link session ended: {e}")),
        Ok(()) => Err("phone closed the connection".into()),
    }
}
