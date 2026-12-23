//! Socket helpers: non-blocking connect, TCP keepalive, poll(2), the wake pipe and peer-uid checks.

use std::io;
use std::net::{SocketAddr, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::time::Duration;

/// Kernel TCP keepalive: probe after 60 s idle, every 60 s, give up after 3 misses.
/// The kernel does this without waking our process, unlike an app-level ping timer.
/// Data the laptop doesn't acknowledge (it went to sleep) ends the connection after 150 s; the
/// kernel would keep trying for about 15 minutes. That is long enough to miss two probes.
pub fn keepalive(s: &TcpStream) {
    let fd = s.as_raw_fd();
    let on: libc::c_int = 1;
    let idle: libc::c_int = 60;
    let cnt: libc::c_int = 3;
    let unacked_ms: libc::c_int = 150_000;
    let sz = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    unsafe {
        libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_KEEPALIVE, &on as *const _ as *const _, sz);
        libc::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, &idle as *const _ as *const _, sz);
        libc::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, &idle as *const _ as *const _, sz);
        libc::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_KEEPCNT, &cnt as *const _ as *const _, sz);
        libc::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_USER_TIMEOUT, &unacked_ms as *const _ as *const _, sz);
    }
    let _ = s.set_nodelay(true);
}

/// Start a non-blocking connect; completion is signalled by POLLOUT (check [`connect_result`]).
pub fn start_connect(addr: SocketAddr) -> io::Result<TcpStream> {
    let domain = if addr.is_ipv4() { libc::AF_INET } else { libc::AF_INET6 };
    let fd = unsafe { libc::socket(domain, libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 { return Err(io::Error::last_os_error()); }
    let s = unsafe { TcpStream::from_raw_fd(fd) };
    let (sa, len) = sockaddr(addr);
    let r = unsafe { libc::connect(fd, &sa as *const _ as *const libc::sockaddr, len) };
    if r != 0 {
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::EINPROGRESS) { return Err(e); }
    }
    Ok(s)
}

pub fn connect_result(s: &TcpStream) -> io::Result<()> {
    match s.take_error()? { Some(e) => Err(e), None => s.peer_addr().map(|_| ()) }
}

fn sockaddr(addr: SocketAddr) -> (libc::sockaddr_storage, libc::socklen_t) {
    let mut ss: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let len = match addr {
        SocketAddr::V4(a) => {
            let sin = libc::sockaddr_in {
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: a.port().to_be(),
                sin_addr: libc::in_addr { s_addr: u32::from_ne_bytes(a.ip().octets()) },
                sin_zero: [0; 8],
            };
            unsafe { std::ptr::write(&mut ss as *mut _ as *mut libc::sockaddr_in, sin) };
            std::mem::size_of::<libc::sockaddr_in>()
        }
        SocketAddr::V6(a) => {
            let sin6 = libc::sockaddr_in6 {
                sin6_family: libc::AF_INET6 as libc::sa_family_t,
                sin6_port: a.port().to_be(),
                sin6_flowinfo: a.flowinfo(),
                sin6_addr: libc::in6_addr { s6_addr: a.ip().octets() },
                sin6_scope_id: a.scope_id(),
            };
            unsafe { std::ptr::write(&mut ss as *mut _ as *mut libc::sockaddr_in6, sin6) };
            std::mem::size_of::<libc::sockaddr_in6>()
        }
    };
    (ss, len as libc::socklen_t)
}

/// poll(2) wrapper. `timeout` None = wait forever (the idle state: zero wakeups).
pub fn poll(fds: &mut [libc::pollfd], timeout: Option<Duration>) -> io::Result<usize> {
    let ms = timeout.map(|d| d.as_millis().min(i32::MAX as u128) as i32).unwrap_or(-1);
    loop {
        let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
        if r >= 0 { return Ok(r as usize); }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted { return Err(e); }
    }
}

pub fn pfd(fd: RawFd, events: i16) -> libc::pollfd { libc::pollfd { fd, events, revents: 0 } }

/// Self-pipe used by JNI threads to wake the core's poll loop.
pub struct WakePipe { pub r: RawFd, pub w: RawFd }

impl WakePipe {
    pub fn new() -> io::Result<WakePipe> {
        let mut fds = [0; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(WakePipe { r: fds[0], w: fds[1] })
    }
    pub fn drain(&self) {
        let mut b = [0u8; 64];
        while unsafe { libc::read(self.r, b.as_mut_ptr() as *mut _, b.len()) } > 0 {}
    }
}

impl Drop for WakePipe {
    fn drop(&mut self) { unsafe { libc::close(self.r); libc::close(self.w); } }
}

pub fn wake(w: RawFd) { unsafe { libc::write(w, b"x".as_ptr() as *const _, 1) }; }

/// Only our own app (same Linux uid, i.e. the ":ui" process) may use the UI socket.
pub fn peer_is_self(fd: RawFd) -> bool {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut _, &mut len) };
    r == 0 && cred.uid == unsafe { libc::getuid() }
}
