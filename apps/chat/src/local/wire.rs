//! The encrypted connection between two of the user's PCs: Noise (NNpsk0, X25519, ChaCha20-Poly1305, BLAKE2s) over TCP.
//! Only who knows the common key gets past the first message, and every connection has fresh keys of its own, so what
//! was recorded earlier can't be read later, not even with the common key.
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::Value;
use snow::{Builder, TransportState};

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const PIECE: usize = 65519;
/// Longest message. A chat is far smaller.
const MAX: usize = 32 << 20;
const PATIENCE: Duration = Duration::from_secs(20);

pub type Key = [u8; 32];
/// What a connection is for. It is part of the handshake, so one kind can't be passed off as the other.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What { Sync = 1, Pair = 2 }

pub struct Wire { tcp: TcpStream, noise: TransportState }

fn bad(e: impl std::fmt::Display) -> Error { Error::new(ErrorKind::InvalidData, e.to_string()) }

fn write_piece(t: &mut TcpStream, b: &[u8]) -> Result<()> {
    let mut v = Vec::with_capacity(b.len() + 2);
    v.extend_from_slice(&(b.len() as u16).to_be_bytes());
    v.extend_from_slice(b);
    t.write_all(&v)
}
fn read_piece(t: &mut TcpStream) -> Result<Vec<u8>> {
    let mut n = [0; 2];
    t.read_exact(&mut n)?;
    let mut b = vec![0; u16::from_be_bytes(n) as usize];
    t.read_exact(&mut b)?;
    Ok(b)
}
fn builder<'a>(key: &'a Key, about: &'a [u8]) -> Result<Builder<'a>> {
    Builder::new(PATTERN.parse().map_err(bad)?).prologue(about).map_err(bad)?.psk(0, key).map_err(bad)
}
fn about(what: What) -> [u8; 16] { let mut a = *b"cosmos-ai-local0"; a[15] = what as u8; a }

impl Wire {
    /// The side that called.
    pub fn call(mut tcp: TcpStream, what: What, key: &Key) -> Result<Wire> {
        Wire::ready(&tcp)?;
        let about = about(what);
        let mut h = builder(key, &about)?.build_initiator().map_err(bad)?;
        let mut b = [0; 256];
        tcp.write_all(&[what as u8])?;
        let n = h.write_message(&[], &mut b).map_err(bad)?;
        write_piece(&mut tcp, &b[..n])?;
        h.read_message(&read_piece(&mut tcp)?, &mut b).map_err(bad)?;
        Ok(Wire { tcp, noise: h.into_transport_mode().map_err(bad)? })
    }

    /// The side that was called. `key`: the key for this kind of connection, if one is expected now.
    pub fn answer(mut tcp: TcpStream, key: impl FnOnce(What) -> Option<Key>) -> Result<(Wire, What)> {
        Wire::ready(&tcp)?;
        let mut w = [0];
        tcp.read_exact(&mut w)?;
        let what = match w[0] { 1 => What::Sync, 2 => What::Pair, _ => return Err(bad("not for us")) };
        let key = key(what).ok_or_else(|| bad("not expected"))?;
        let about = about(what);
        let mut h = builder(&key, &about)?.build_responder().map_err(bad)?;
        let mut b = [0; 256];
        let m = read_piece(&mut tcp)?;
        if m.len() > 200 { return Err(bad("too long")); }
        h.read_message(&m, &mut b).map_err(bad)?;
        let n = h.write_message(&[], &mut b).map_err(bad)?;
        write_piece(&mut tcp, &b[..n])?;
        Ok((Wire { tcp, noise: h.into_transport_mode().map_err(bad)? }, what))
    }

    fn ready(t: &TcpStream) -> Result<()> { t.set_read_timeout(Some(PATIENCE))?; t.set_write_timeout(Some(PATIENCE))?; t.set_nodelay(true) }
    pub fn peer(&self) -> Option<std::net::SocketAddr> { self.tcp.peer_addr().ok() }

    pub fn send(&mut self, v: &Value) -> Result<()> {
        let data = serde_json::to_vec(v)?;
        if data.len() > MAX { return Err(bad("too long")); }
        let mut all = (data.len() as u32).to_be_bytes().to_vec();
        all.extend_from_slice(&data);
        let mut out = vec![0; PIECE + 16];
        for p in all.chunks(PIECE) {
            let n = self.noise.write_message(p, &mut out).map_err(bad)?;
            write_piece(&mut self.tcp, &out[..n])?;
        }
        Ok(())
    }

    pub fn receive(&mut self) -> Result<Value> {
        let mut data = Vec::new();
        let mut buf = vec![0; PIECE + 16];
        loop {
            let n = self.noise.read_message(&read_piece(&mut self.tcp)?, &mut buf).map_err(bad)?;
            data.extend_from_slice(&buf[..n]);
            let Some(len) = data.first_chunk::<4>().map(|b| u32::from_be_bytes(*b) as usize) else { return Err(bad("too short")) };
            if len > MAX || data.len() > len + 4 { return Err(bad("wrong length")); }
            if data.len() == len + 4 { return Ok(serde_json::from_slice(&data[4..])?); }
            if n == 0 { return Err(bad("empty")); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn pair(a: Key, b: Key, want: What) -> (Result<Wire>, Result<(Wire, What)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || Wire::answer(l.accept().unwrap().0, |w| (w == want).then_some(b)));
        (Wire::call(TcpStream::connect(addr).unwrap(), What::Sync, &a), t.join().unwrap())
    }

    #[test]
    fn talks_with_the_same_key_only() {
        let (a, b) = pair([7; 32], [7; 32], What::Sync);
        let (mut a, (mut b, _)) = (a.unwrap(), b.unwrap());
        let long = serde_json::json!({ "x": "ä".repeat(200_000) });
        let l2 = long.clone();
        let t = std::thread::spawn(move || { a.send(&l2).unwrap(); a.receive().unwrap() });
        assert_eq!(b.receive().unwrap(), long);
        b.send(&1.into()).unwrap();
        assert_eq!(t.join().unwrap(), 1);
        let (a, b) = pair([7; 32], [8; 32], What::Sync);
        assert!(a.is_err() && b.is_err());
        let (a, b) = pair([7; 32], [7; 32], What::Pair);
        assert!(a.is_err() && b.is_err());
    }
}
