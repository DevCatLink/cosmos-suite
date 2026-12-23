//! A TLS connection shared by one blocking reader thread and any number of writers.
//! rustls connections are plain state machines, so the socket is split: the reader blocks in
//! `recv` without holding a lock, then feeds the bytes in under `conn`. Writers take `out` (which
//! keeps their TLS records in order), encrypt under `conn` and write to the socket holding only
//! `out`: a phone that stops reading blocks writers, never the reader or `close`.
//! Idle connections cost nothing (no polling).

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Mutex;
use std::time::Duration;

use galaxy_link_proto::frame::{encode, Decoder, Frame, FrameError};
use galaxy_link_proto::Msg;

pub struct Chan {
    conn: Mutex<rustls::Connection>,
    /// Held while TLS records are taken from `conn` and written. Lock order: `out`, then `conn`.
    out: Mutex<()>,
    sock: TcpStream,
}

/// A phone that takes nothing for this long is gone.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Written to the socket per call, so the timeout applies to a piece and not to a whole frame.
const PIECE: usize = 64 * 1024;

fn tls_err(e: rustls::Error) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, e) }
fn frame_err(e: FrameError) -> io::Error { match e { FrameError::Io(e) => e, o => io::Error::new(io::ErrorKind::InvalidData, o.to_string()) } }

impl Chan {
    /// Run the handshake on the blocking socket, then return the shared channel and a reader socket.
    pub fn establish(mut conn: rustls::Connection, mut sock: TcpStream) -> io::Result<(Chan, TcpStream)> {
        sock.set_nodelay(true).ok();
        sock.set_write_timeout(Some(WRITE_TIMEOUT)).ok();
        // frames are up to 1 MiB; rustls would refuse more than 64 KB of unsent data by default
        conn.set_buffer_limit(None);
        while conn.is_handshaking() {
            conn.complete_io(&mut sock)?;
        }
        // TLS 1.3 servers still owe session tickets after the handshake: send them now
        while conn.wants_write() { conn.write_tls(&mut sock)?; }
        let reader = sock.try_clone()?;
        Ok((Chan { conn: Mutex::new(conn), out: Mutex::new(()), sock }, reader))
    }

    /// SHA-256 fingerprint of the peer's certificate.
    pub fn peer_fp(&self) -> Option<String> {
        let c = self.conn.lock().unwrap();
        galaxy_link_proto::tls::peer_fingerprint(c.peer_certificates())
    }

    /// Write what TLS has ready. The caller holds `out`; `conn` is only locked to fetch the bytes.
    fn flush(&self) -> io::Result<()> {
        let mut tls = Vec::new();
        {
            let mut c = self.conn.lock().unwrap();
            while c.wants_write() { c.write_tls(&mut tls)?; }
        }
        let mut s = &self.sock;
        for piece in tls.chunks(PIECE) { s.write_all(piece)?; }
        Ok(())
    }

    pub fn send(&self, msg: &Msg, payload: &[u8]) -> io::Result<()> {
        let bytes = encode(msg, payload).map_err(frame_err)?;
        let _out = self.out.lock().unwrap();
        self.conn.lock().unwrap().writer().write_all(&bytes)?;
        self.flush()
    }

    pub fn close(&self) {
        // a blocked writer holds `out`: skip the goodbye, the shutdown below ends its write
        if let Ok(_out) = self.out.try_lock() {
            self.sock.set_write_timeout(Some(Duration::from_secs(1))).ok();
            self.conn.lock().unwrap().send_close_notify();
            let _ = self.flush();
        }
        let _ = self.sock.shutdown(Shutdown::Both);
    }

    /// Feed received bytes (may be empty) through TLS and the frame decoder.
    /// Returns true when the peer sent close_notify.
    fn pump(&self, data: &[u8], plain: &mut [u8], dec: &mut Decoder) -> io::Result<bool> {
        let mut closed = false;
        let mut c = self.conn.lock().unwrap();
        let mut rd = data;
        loop {
            if !rd.is_empty() { c.read_tls(&mut rd)?; }
            c.process_new_packets().map_err(tls_err)?;
            // drain plaintext each round: rustls bounds its plaintext buffer
            loop {
                match c.reader().read(plain) {
                    Ok(0) => { closed = true; break; }
                    Ok(k) => dec.push(&plain[..k]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => return Err(e),
                }
            }
            if rd.is_empty() { break; }
        }
        let answer = c.wants_write(); // key updates / alerts
        drop(c);
        // a busy writer takes them along
        if answer { if let Ok(_out) = self.out.try_lock() { self.flush()?; } }
        Ok(closed)
    }

    /// Read frames until the peer closes (Ok) or the connection fails (Err). `on_frame` gets the
    /// socket being read as well: on Windows a read timeout set on a clone doesn't reach it.
    pub fn read_loop(&self, mut rsock: TcpStream, mut on_frame: impl FnMut(Frame, &TcpStream) -> io::Result<()>) -> io::Result<()> {
        let mut buf = vec![0u8; 64 * 1024];
        let mut plain = vec![0u8; 64 * 1024];
        let mut dec = Decoder::new();
        // The first application data (the phone's pair_req or hello) often arrives in the same
        // packet as the end of the handshake and is already inside rustls: handle it before
        // blocking on the socket, or we'd wait for a message we already have.
        let mut data: &[u8] = &[];
        loop {
            let closed = self.pump(data, &mut plain, &mut dec)?;
            loop {
                match dec.next() {
                    Ok(Some(f)) => on_frame(f, &rsock)?,
                    Ok(None) => break,
                    Err(FrameError::BadHeader(e)) => crate::log(&format!("link: skipped a frame: {e}")),
                    Err(e) => return Err(frame_err(e)),
                }
            }
            if closed { return Ok(()); }
            let n = rsock.read(&mut buf)?;
            if n == 0 { return Ok(()); }
            data = &buf[..n];
        }
    }
}
