//! Sending to a phone that is in Quick Share receive mode (we are the UKEY2 client).
//! Quick Share can't resume a half-sent file, so reliability comes from retrying: connection
//! failures before the phone accepted are retried automatically; if the link drops mid-transfer,
//! the files that didn't finish are offered again once (the phone asks its user again).

use std::fs::File;
use std::io::Read;
use std::net::{Shutdown, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use prost::Message;
use sha2::{Digest, Sha512};

use super::crypto::{self, Secure};
use super::proto::connections as nc;
use super::proto::securegcm as gcm;
use super::proto::securemessage::GenericPublicKey;
use super::proto::sharing as sh;
use super::*;
use crate::hub::{self, FileItem, QsDevice, Status, TId, TextKind, Via};

const FILE_CHUNK: usize = 512 * 1024;

#[derive(Clone)]
pub enum Payload { Files(Vec<PathBuf>), Text { text: String, url: bool } }

enum Fail {
    /// Worth another attempt (network trouble).
    Retry(String),
    /// Final (declined, cancelled, phone full …).
    Final(Status),
}

/// Start sending on a background thread; progress shows up in the hub.
pub fn send(dev: QsDevice, payload: Payload) {
    let (files, text) = match &payload {
        Payload::Files(p) => (p.iter().map(|p| FileItem {
            name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            size: std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
            path: Some(p.clone()),
        }).collect(), None),
        Payload::Text { text, url } => (vec![], Some((if *url { TextKind::Url } else { TextKind::Text }, text.clone()))),
    };
    let (tid, _) = hub::new_transfer(false, Via::QuickShare, &dev.name, files, text);
    let _ = std::thread::Builder::new().name("qs-out".into()).spawn(move || {
        crate::power::background_thread();
        let mut remaining = payload;
        let mut retries_left = 3;
        let mut mid_transfer_retry = true;
        loop {
            match attempt(&dev, &remaining, tid) {
                Ok(()) => { hub::finish(tid, Status::Done); return; }
                Err((Fail::Final(s), _)) => { hub::finish(tid, s); return; }
                Err((Fail::Retry(e), sent_files)) => {
                    let started = sent_files.is_some();
                    if let (Some(done), Payload::Files(list)) = (&sent_files, &remaining) {
                        // offer only the files that didn't finish
                        remaining = Payload::Files(list.iter().filter(|p| !done.contains(p)).cloned().collect());
                    }
                    let allowed = if started { std::mem::take(&mut mid_transfer_retry) } else { retries_left > 0 };
                    if !allowed || hub::lock().transfers.iter().any(|t| t.id == tid && t.cancel.load(Ordering::Relaxed)) {
                        hub::finish(tid, Status::Failed(e));
                        return;
                    }
                    retries_left -= 1;
                    // progress restarts from the files that did arrive
                    let done_bytes: u64 = sent_files.iter().flatten().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
                    hub::update(tid, |t| { t.attempt += 1; t.status = Status::Connecting; t.bytes = done_bytes; });
                    std::thread::sleep(Duration::from_secs(if started { 1 } else { 2 }));
                }
            }
        }
    });
}

fn io_fail(e: std::io::Error) -> Fail {
    use std::io::ErrorKind::*;
    Fail::Retry(match e.kind() {
        ConnectionRefused => "The phone refused the connection. Open Quick Share on the phone and keep the screen on.".into(),
        TimedOut | WouldBlock => "Can't reach the phone. Phone and laptop must be on the same Wi-Fi (and Windows Firewall must allow Cosmos Share).".into(),
        UnexpectedEof | ConnectionReset | ConnectionAborted => "The connection to the phone was lost.".into(),
        _ => e.to_string(),
    })
}

fn proto_fail(e: impl std::fmt::Display) -> Fail { Fail::Retry(format!("Protocol error: {e}")) }

struct Out { s: TcpStream, sec: Option<Secure> }

impl Out {
    fn plain(&mut self, b: &[u8]) -> Result<(), Fail> { write_frame(&mut self.s, b).map_err(io_fail) }
    fn read(&mut self) -> Result<Vec<u8>, Fail> { read_frame(&mut self.s).map_err(io_fail) }
    fn send_offline(&mut self, f: &nc::OfflineFrame) -> Result<(), Fail> {
        let sealed = self.sec.as_mut().expect("encrypted phase").seal(f.encode_to_vec());
        self.plain(&sealed)
    }
    fn send_bytes_payload(&mut self, id: i64, body: Vec<u8>) -> Result<(), Fail> {
        use nc::payload_transfer_frame::{payload_header::PayloadType, PayloadHeader};
        let len = body.len() as i64;
        let h = PayloadHeader { id: Some(id), r#type: Some(PayloadType::Bytes.into()), total_size: Some(len), is_sensitive: Some(false), ..Default::default() };
        self.send_offline(&payload_frame(h.clone(), 0, 0, body))?;
        self.send_offline(&payload_frame(h, len, 1, vec![]))
    }
    fn send_sharing(&mut self, f: &sh::Frame) -> Result<(), Fail> { self.send_bytes_payload(random_i64(), f.encode_to_vec()) }
}

/// One connection attempt. On failure also returns the files that were completely sent (Some once sending began).
fn attempt(dev: &QsDevice, payload: &Payload, tid: TId) -> Result<(), (Fail, Option<Vec<PathBuf>>)> {
    let s = TcpStream::connect_timeout(&dev.addr, Duration::from_secs(6)).map_err(|e| (io_fail(e), None))?;
    s.set_nodelay(true).ok();
    s.set_read_timeout(Some(Duration::from_secs(90))).ok(); // the phone user may take a while to accept
    s.set_write_timeout(Some(Duration::from_secs(60))).ok();
    let mut o = Out { s, sec: None };
    let mut sent_files: Option<Vec<PathBuf>> = None;
    let r = run(&mut o, payload, tid, &mut sent_files);
    let _ = o.s.shutdown(Shutdown::Both);
    r.map_err(|f| (f, sent_files))
}

fn run(o: &mut Out, payload: &Payload, tid: TId, sent_files: &mut Option<Vec<PathBuf>>) -> Result<(), Fail> {
    let my_name = hub::lock().settings.device_name.clone();
    // 1. ConnectionRequest
    let endpoint_id: String = random_bytes::<4>().iter().map(|b| (b'A' + b % 26) as char).collect();
    let req = nc::OfflineFrame {
        version: Some(nc::offline_frame::Version::V1.into()),
        v1: Some(nc::V1Frame {
            r#type: Some(nc::v1_frame::FrameType::ConnectionRequest.into()),
            connection_request: Some(nc::ConnectionRequestFrame {
                endpoint_id: Some(endpoint_id),
                endpoint_name: Some(my_name.clone().into_bytes()),
                endpoint_info: Some(endpoint_info(&my_name, DeviceKind::Laptop)),
                mediums: vec![nc::connection_request_frame::Medium::WifiLan.into()],
                ..Default::default()
            }),
            ..Default::default()
        }),
    };
    o.plain(&req.encode_to_vec())?;

    // 2. ClientInit with a commitment to our ClientFinished
    let sk = crypto::new_secret();
    let cf_raw = gcm::Ukey2Message {
        message_type: Some(gcm::ukey2_message::Type::ClientFinish.into()),
        message_data: Some(gcm::Ukey2ClientFinished { public_key: Some(crypto::public_key_proto(&sk).encode_to_vec()) }.encode_to_vec()),
    }.encode_to_vec();
    let ci_raw = gcm::Ukey2Message {
        message_type: Some(gcm::ukey2_message::Type::ClientInit.into()),
        message_data: Some(gcm::Ukey2ClientInit {
            version: Some(1),
            random: Some(random_bytes::<32>().to_vec()),
            next_protocol: Some(crypto::NEXT_PROTOCOL.into()),
            cipher_commitments: vec![gcm::ukey2_client_init::CipherCommitment {
                handshake_cipher: Some(gcm::Ukey2HandshakeCipher::P256Sha512.into()),
                commitment: Some(Sha512::digest(&cf_raw).to_vec()),
            }],
        }.encode_to_vec()),
    }.encode_to_vec();
    o.plain(&ci_raw)?;

    // 3. ServerInit -> keys, ClientFinished, ConnectionResponse
    let si_raw = o.read()?;
    let si_msg = gcm::Ukey2Message::decode(&*si_raw).map_err(proto_fail)?;
    if si_msg.message_type() != gcm::ukey2_message::Type::ServerInit { return Err(proto_fail("expected UKEY2 server init")); }
    let si = gcm::Ukey2ServerInit::decode(si_msg.message_data()).map_err(proto_fail)?;
    if si.version() != 1 || si.handshake_cipher() != gcm::Ukey2HandshakeCipher::P256Sha512 { return Err(proto_fail("unsupported handshake")); }
    let pk = GenericPublicKey::decode(si.public_key()).map_err(proto_fail)?;
    let keys = crypto::derive(&sk, &pk, &ci_raw, &si_raw, false).map_err(proto_fail)?;
    let pin = keys.pin.clone();
    o.plain(&cf_raw)?;
    o.plain(&connection_response_accept())?;

    // 4. the phone's ConnectionResponse
    let f = nc::OfflineFrame::decode(&*o.read()?).map_err(proto_fail)?;
    let resp = f.v1.as_ref().and_then(|v| v.connection_response.as_ref()).ok_or_else(|| proto_fail("expected connection response"))?;
    if resp.response() != nc::connection_response_frame::ResponseStatus::Accept {
        return Err(Fail::Final(Status::Failed("The phone rejected the connection".into())));
    }
    o.sec = Some(Secure::new(keys));
    o.send_sharing(&paired_key_encryption())?;
    hub::update(tid, |t| t.pin = Some(pin));

    // 5. encrypted exchange
    let mut text_id = 0i64;
    let mut buffers: std::collections::HashMap<i64, Vec<u8>> = Default::default();
    loop {
        let raw = o.read()?;
        let inner = o.sec.as_mut().unwrap().open(&raw).map_err(proto_fail)?;
        let f = nc::OfflineFrame::decode(&*inner).map_err(proto_fail)?;
        let Some(v1) = f.v1 else { continue };
        match v1.r#type() {
            nc::v1_frame::FrameType::KeepAlive => o.send_offline(&keep_alive(true))?,
            nc::v1_frame::FrameType::Disconnection => return Err(Fail::Retry("The phone closed the connection".into())),
            nc::v1_frame::FrameType::PayloadTransfer => {
                let Some(pt) = v1.payload_transfer else { continue };
                let (Some(h), Some(ch)) = (pt.payload_header, pt.payload_chunk) else { continue };
                let buf = buffers.entry(h.id()).or_default();
                buf.extend_from_slice(ch.body());
                if buf.len() > MAX_FRAME { return Err(proto_fail("payload too large")); }
                if ch.flags() & 1 == 0 { continue; }
                let data = buffers.remove(&h.id()).unwrap_or_default();
                let sf = sh::Frame::decode(&*data).map_err(proto_fail)?;
                let Some(sv) = sf.v1 else { continue };
                match sv.r#type() {
                    sh::v1_frame::FrameType::PairedKeyEncryption => o.send_sharing(&paired_key_result_unable())?,
                    sh::v1_frame::FrameType::PairedKeyResult => {
                        let intro = introduction(payload, &mut text_id)?;
                        o.send_sharing(&intro)?;
                        hub::update(tid, |t| t.status = Status::WaitingPeer);
                    }
                    sh::v1_frame::FrameType::Response => {
                        use sh::connection_response_frame::Status as R;
                        let st = sv.connection_response.map(|c| c.status()).unwrap_or(R::Unknown);
                        return match st {
                            R::Accept => {
                                hub::update(tid, |t| t.status = Status::Transferring);
                                *sent_files = Some(vec![]);
                                send_payloads(o, payload, tid, text_id, sent_files)?;
                                let _ = o.send_offline(&disconnection());
                                // give the phone a moment to read the last frames before we close
                                std::thread::sleep(Duration::from_millis(300));
                                Ok(())
                            }
                            R::Reject => Err(Fail::Final(Status::Declined)),
                            R::NotEnoughSpace => Err(Fail::Final(Status::Failed("Not enough space on the phone".into()))),
                            R::UnsupportedAttachmentType => Err(Fail::Final(Status::Failed("The phone can't receive this type of file".into()))),
                            R::TimedOut => Err(Fail::Final(Status::Failed("Nobody accepted on the phone in time".into()))),
                            _ => Err(Fail::Final(Status::Failed("The phone answered with an unknown status".into()))),
                        };
                    }
                    sh::v1_frame::FrameType::Cancel => return Err(Fail::Final(Status::Cancelled)),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

pub fn mime_of(p: &std::path::Path) -> &'static str {
    let e = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match e.as_str() {
        "jpg" | "jpeg" => "image/jpeg", "png" => "image/png", "gif" => "image/gif", "webp" => "image/webp", "heic" => "image/heic",
        "heif" => "image/heif", "bmp" => "image/bmp", "dng" => "image/x-adobe-dng", "srw" => "image/x-samsung-srw",
        "mp4" => "video/mp4", "mov" => "video/quicktime", "mkv" => "video/x-matroska", "webm" => "video/webm", "3gp" => "video/3gpp",
        "mp3" => "audio/mpeg", "m4a" => "audio/mp4", "wav" => "audio/wav", "flac" => "audio/flac", "ogg" => "audio/ogg",
        "pdf" => "application/pdf", "txt" => "text/plain", "zip" => "application/zip",
        "apk" => "application/vnd.android.package-archive",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

fn introduction(payload: &Payload, text_id: &mut i64) -> Result<sh::Frame, Fail> {
    let mut intro = sh::IntroductionFrame::default();
    match payload {
        Payload::Files(paths) => {
            for p in paths {
                let size = std::fs::metadata(p).map(|m| m.len()).map_err(|e| Fail::Final(Status::Failed(format!("Can't read {}: {e}", p.display()))))?;
                let mime = mime_of(p);
                let kind = if mime.starts_with("image/") { sh::file_metadata::Type::Image } else if mime.starts_with("video/") { sh::file_metadata::Type::Video }
                    else if mime.starts_with("audio/") { sh::file_metadata::Type::Audio } else if mime.contains("android.package") { sh::file_metadata::Type::App }
                    else { sh::file_metadata::Type::Unknown };
                intro.file_metadata.push(sh::FileMetadata {
                    name: Some(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                    r#type: Some(kind.into()),
                    payload_id: Some(path_payload_id(p)),
                    size: Some(size as i64),
                    mime_type: Some(mime.into()),
                    id: Some(random_i64()),
                });
            }
        }
        Payload::Text { text, url } => {
            *text_id = random_i64();
            intro.text_metadata.push(sh::TextMetadata {
                text_title: Some(text.chars().take(60).collect()),
                r#type: Some(if *url { sh::text_metadata::Type::Url } else { sh::text_metadata::Type::Text }.into()),
                payload_id: Some(*text_id),
                size: Some(text.len() as i64),
                id: Some(random_i64()),
            });
        }
    }
    Ok(sharing_frame(sh::v1_frame::FrameType::Introduction, |v| v.introduction = Some(intro)))
}

/// Stable per-path payload id within one attempt (introduction and data must agree).
fn path_payload_id(p: &std::path::Path) -> i64 {
    let h = Sha512::digest(p.to_string_lossy().as_bytes());
    i64::from_le_bytes(h[..8].try_into().unwrap()) & i64::MAX
}

fn send_payloads(o: &mut Out, payload: &Payload, tid: TId, text_id: i64, sent_files: &mut Option<Vec<PathBuf>>) -> Result<(), Fail> {
    use nc::payload_transfer_frame::{payload_header::PayloadType, PayloadHeader};
    let cancel = hub::lock().transfers.iter().find(|t| t.id == tid).map(|t| t.cancel.clone());
    match payload {
        Payload::Text { text, .. } => o.send_bytes_payload(text_id, text.as_bytes().to_vec()),
        Payload::Files(paths) => {
            let mut buf = vec![0u8; FILE_CHUNK];
            for p in paths {
                let mut f = File::open(p).map_err(|e| Fail::Final(Status::Failed(format!("Can't read {}: {e}", p.display()))))?;
                let size = f.metadata().map(|m| m.len()).unwrap_or(0) as i64;
                let h = PayloadHeader {
                    id: Some(path_payload_id(p)), r#type: Some(PayloadType::File.into()), total_size: Some(size), is_sensitive: Some(false),
                    file_name: p.file_name().map(|n| n.to_string_lossy().into_owned()), ..Default::default()
                };
                let mut off = 0i64;
                while off < size {
                    if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                        let _ = o.send_sharing(&sharing_frame(sh::v1_frame::FrameType::Cancel, |_| {}));
                        let _ = o.send_offline(&disconnection());
                        return Err(Fail::Final(Status::Cancelled));
                    }
                    let cap = ((size - off) as usize).min(buf.len());
                    let n = f.read(&mut buf[..cap]).map_err(|e| Fail::Final(Status::Failed(format!("Can't read {}: {e}", p.display()))))?;
                    if n == 0 { return Err(Fail::Final(Status::Failed(format!("{} changed while it was being sent", p.display())))); }
                    o.send_offline(&payload_frame(h.clone(), off, 0, buf[..n].to_vec()))?;
                    off += n as i64;
                    hub::progress(tid, n as u64);
                }
                o.send_offline(&payload_frame(h, off, 1, vec![]))?;
                if let Some(v) = sent_files.as_mut() { v.push(p.clone()); }
            }
            Ok(())
        }
    }
}
