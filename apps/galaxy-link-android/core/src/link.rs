//! One TLS 1.3 connection to the laptop on a non-blocking socket, driven by the core's poll loop.
//! Outgoing frames queue here and are fed into rustls only as fast as the socket drains, which
//! also paces file transfers without extra threads.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::fd::{AsRawFd, RawFd};

use galaxy_link_proto::frame::{encode, Decoder, Frame};
use galaxy_link_proto::pair::fingerprint;
use galaxy_link_proto::Msg;
use linkshared::Transport;

/// What the session must do before it can exchange normal messages.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// TLS handshake running.
    Handshake,
    /// Client side: our handshake is done, waiting until the laptop's is too (its session tickets
    /// arrive) before the first frame. Sent together with our TLS Finished, a frame can land in the
    /// laptop's handshake read and sit unread in its TLS buffer (Cosmos Share's Chan::establish).
    Settling { recv_at: u64, until: std::time::Instant },
    /// Phone is the client and pairs with this code (laptop fp is checked by `proof`).
    PairSent { code: String, laptop_id: String },
    /// Waiting for the laptop's `hello`.
    AwaitHello,
    Ready,
}

pub struct Link {
    pub sock: TcpStream,
    pub tls: rustls::Connection,
    pub phase: Phase,
    pub transport: Transport,
    pub addr: SocketAddr,
    /// Pairing code to use once the handshake finishes (client side only).
    pub pair: Option<(String, String)>,
    dec: Decoder,
    out: VecDeque<Vec<u8>>,
    out_off: usize,
    out_bytes: usize,
    pub sent: u64,
    pub recv: u64,
    closed: bool,
}

/// Keep at most this much plaintext queued (file chunks are produced on demand below it).
pub const OUT_HIGH_WATER: usize = 2 << 20;

impl Link {
    pub fn new(sock: TcpStream, mut tls: rustls::Connection, transport: Transport, addr: SocketAddr, pair: Option<(String, String)>) -> Link {
        tls.set_buffer_limit(Some(4 << 20));
        crate::net::keepalive(&sock);
        Link { sock, tls, phase: Phase::Handshake, transport, addr, pair, dec: Decoder::new(), out: VecDeque::new(),
               out_off: 0, out_bytes: 0, sent: 0, recv: 0, closed: false }
    }

    pub fn fd(&self) -> RawFd { self.sock.as_raw_fd() }

    pub fn peer_fp(&self) -> Option<String> {
        self.tls.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c.as_ref()))
    }

    pub fn send(&mut self, msg: &Msg, payload: &[u8]) {
        match encode(msg, payload) {
            Ok(b) => { self.out_bytes += b.len(); self.out.push_back(b); }
            Err(e) => crate::log::log_warn!("encode {}: {e}", msg.kind()),
        }
    }

    pub fn queued(&self) -> usize { self.out_bytes }

    /// POLLOUT is needed while TLS records wait for the socket.
    pub fn wants_write(&self) -> bool { self.tls.wants_write() || (!self.out.is_empty() && !self.tls.is_handshaking()) }

    /// Move queued frames into rustls and TLS records into the socket until either blocks.
    pub fn flush(&mut self) -> io::Result<()> {
        loop {
            if !self.tls.is_handshaking() {
                while let Some(front) = self.out.front() {
                    let n = self.tls.writer().write(&front[self.out_off..])?;
                    if n == 0 { break; } // rustls buffer full: drain the socket first
                    self.out_off += n;
                    self.out_bytes -= n;
                    if self.out_off == front.len() { self.out.pop_front(); self.out_off = 0; }
                }
            }
            if !self.tls.wants_write() { return Ok(()); }
            match self.tls.write_tls(&mut self.sock) {
                Ok(n) => self.sent += n as u64,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }

    /// Read what the socket has; returns decoded frames. Err = the connection is gone.
    pub fn read(&mut self) -> io::Result<Vec<Frame>> {
        let mut frames = Vec::new();
        loop {
            match self.tls.read_tls(&mut self.sock) {
                Ok(0) => { self.closed = true; break; }
                Ok(n) => self.recv += n as u64,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
            if let Err(e) = self.tls.process_new_packets() {
                let _ = self.tls.write_tls(&mut self.sock); // send the alert
                return Err(io::Error::new(io::ErrorKind::InvalidData, e));
            }
            self.drain_plaintext(&mut frames)?;
        }
        if let Err(e) = self.tls.process_new_packets() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, e));
        }
        self.drain_plaintext(&mut frames)?;
        if self.closed && frames.is_empty() { return Err(io::ErrorKind::UnexpectedEof.into()); }
        Ok(frames)
    }

    fn drain_plaintext(&mut self, frames: &mut Vec<Frame>) -> io::Result<()> {
        let mut buf = [0u8; 64 * 1024];
        loop {
            match self.tls.reader().read(&mut buf) {
                Ok(0) => { self.closed = true; break; }
                Ok(n) => self.dec.push(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        loop {
            match self.dec.next() {
                Ok(Some(f)) => frames.push(f),
                Ok(None) => break,
                // A known type with bad fields: the frame was consumed, the stream is still in sync.
                Err(galaxy_link_proto::FrameError::BadHeader(e)) => crate::log::log_warn!("bad frame: {e}"),
                Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, e.to_string())),
            }
        }
        Ok(())
    }

    pub fn close(&mut self) {
        self.tls.send_close_notify();
        let _ = self.tls.write_tls(&mut self.sock);
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
    }
}
