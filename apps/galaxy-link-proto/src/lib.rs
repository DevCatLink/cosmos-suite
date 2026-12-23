//! # Cosmos Link protocol (phone <-> laptop)
//!
//! Shared by Cosmos Share (Windows) and the Android Cosmos Link app. Pure Rust, no OS APIs:
//! the caller owns sockets, files, timers and UI.
//!
//! ## Wire format (inside TLS 1.3)
//! Every frame is `u32 big-endian header length` + `JSON header` (`{"t":"<type>",...}`), followed by
//! a binary payload when the header carries a `"len"` field (exactly `len` bytes). See [`frame`].
//!
//! ## Discovery
//! mDNS `_galaxylink._tcp.local.`, TXT `id=<uuid>`, `name=<device name>`, `v=1`, port 47820
//! (or any free port, advertised in the SRV record). See [`SERVICE_TYPE`], [`DEFAULT_PORT`].
//!
//! ## Pairing (see [`pair`])
//! The laptop shows a QR code `galaxylink://pair?host=<ip>:<port>&id=<uuid>&code=<6 digits>&fp=<sha256 hex>`
//! plus the 6-digit code. Each side has a self-signed ECDSA P-256 certificate (`tls::Identity`);
//! both sides present it (mutual TLS). The phone connects:
//! - scanned QR: it pins `fp` before the handshake (`tls::client_config` with `Some(fp)`);
//! - typed code: it accepts the laptop certificate once (trust on first use) and pins it if pairing succeeds.
//!
//! The phone's first message is [`Msg::PairReq`] whose `proof` = [`pair::proof`]`(code, laptop_fp, phone_fp, "phone")`.
//! The laptop recomputes it from the certificates it actually saw in TLS (a man in the middle has
//! different certificates, so the proof can't match), stores the phone fingerprint and answers
//! [`Msg::PairOk`] with `proof` = `pair::proof(code, laptop_fp, phone_fp, "laptop")`, which the phone
//! checks before pinning. Then both send [`Msg::Hello`]. Already-paired peers skip straight to `Hello`;
//! the laptop refuses any other unpaired peer (it closes the connection after [`Msg::PairFail`]).
//! [`Msg::Unpair`] tells the other side that trust was revoked.
//!
//! ## File transfer with resume (see [`transfer`])
//! `file_offer{id,name,size,mime}` -> receiver `file_accept{id,offset}` (offset = bytes it already has
//! from an earlier, interrupted attempt of the same file from the same peer) or `file_reject{id}` ->
//! sender `file_data{id,offset,len}` + `len` bytes, chunks of at most [`CHUNK`] -> `file_done{id,sha256}`
//! (sha256 of the whole file) -> receiver `file_ok{id}` or `file_reject{id,reason}` (hash mismatch:
//! the partial file is discarded). Either side may send `file_cancel{id}`.
//!
//! ## Calendar
//! `cal_sync{since_ms?}` -> `cal_data{calendars,events,deleted}`; phone pushes `cal_changed`;
//! laptop sends `cal_create` / `cal_update` / `cal_delete` (with a `req` id) -> `cal_ack{req,id,ok,error?}`.
//!
//! ## Live activities
//! `notif.category == "call"` marks an incoming call; `find_phone{stop:true}` silences Find my phone.
//!
//! ## Cosmos Relay (relay server; see the galaxy_relay crate)
//! When the laptop has the relay server set up it sends `relay_offer{laptop_id,laptop_pk,laptop_name,url,lan,lan_fp}`
//! after `hello`. The phone answers `relay_keys{id,pk,token_sha256}` (its relay device id, X25519 public key
//! and the SHA-256 of its random relay token; the token never leaves the phone). The laptop registers the
//! phone on the server over SSH and answers `relay_ready{ok,error?}`. `relay_off` = the laptop turned the
//! relay server off. Files sent through the server are sealed end-to-end with these keys; the server only
//! sees ciphertext. Older apps ignore all four messages.
//!
//! ## Local IPC (see [`ipc`])
//! Newline-delimited JSON on the laptop's per-user named pipe `\\.\pipe\GalaxyLink-<SID>`.

pub mod frame;
pub mod ipc;
pub mod msg;
pub mod pair;
pub mod transfer;
#[cfg(feature = "tls")]
pub mod tls;

pub use frame::{Decoder, Frame, FrameError};
pub use msg::*;

/// mDNS service type (with the trailing dot that mDNS libraries expect).
pub const SERVICE_TYPE: &str = "_galaxylink._tcp.local.";
/// Preferred TCP port; any free port works (it is advertised in the SRV record).
pub const DEFAULT_PORT: u16 = 47820;
/// Protocol version, sent as TXT `v`.
pub const PROTO_VERSION: u32 = 1;
/// File chunk size: 1 MiB.
pub const CHUNK: usize = 1 << 20;
/// Largest JSON header accepted (a full calendar sync can be large).
pub const MAX_HEADER: usize = 16 << 20;
/// Largest binary payload accepted in one frame (clipboard images can be several MB).
pub const MAX_PAYLOAD: usize = 32 << 20;
