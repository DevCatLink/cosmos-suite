//! Receiving from a phone over Quick Share (we are the UKEY2 server).
//! One blocking thread per connection reads frames; the consent decision comes from the UI thread
//! through `Transfer::respond`, which writes to the same connection under the mutex.

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use prost::Message;
use sha2::{Digest, Sha512};

use super::crypto::{self, Secure};
use super::proto::connections as nc;
use super::proto::securegcm as gcm;
use super::proto::securemessage::GenericPublicKey;
use super::proto::sharing as sh;
use super::*;
use crate::hub::{self, FileItem, Status, TId, TextKind, Via};

/// `index`: position in the transfer's file list.
struct InFile { file: File, part: PathBuf, dest: PathBuf, index: usize, size: u64, written: u64 }

struct Conn {
    w: TcpStream,
    sec: Secure,
    files: HashMap<i64, InFile>,
    /// Small "bytes" payloads (sharing frames, text) being assembled.
    buffers: HashMap<i64, Vec<u8>>,
    text: Option<(i64, TextKind, String)>,
    tid: Option<TId>,
    accepted: bool,
    done: bool,
}

impl Conn {
    fn send_offline(&mut self, f: &nc::OfflineFrame) -> std::io::Result<()> {
        let sealed = self.sec.seal(f.encode_to_vec());
        write_frame(&mut self.w, &sealed)
    }

    /// Sharing frames travel as a "bytes" payload: one data chunk + an empty last chunk.
    fn send_sharing(&mut self, f: &sh::Frame) -> std::io::Result<()> {
        use nc::payload_transfer_frame::{payload_header::PayloadType, PayloadHeader};
        let body = f.encode_to_vec();
        let len = body.len() as i64;
        let h = PayloadHeader { id: Some(random_i64()), r#type: Some(PayloadType::Bytes.into()), total_size: Some(len), is_sensitive: Some(false), ..Default::default() };
        self.send_offline(&payload_frame(h.clone(), 0, 0, body))?;
        self.send_offline(&payload_frame(h, len, 1, vec![]))
    }

    fn respond(&mut self, status: sh::connection_response_frame::Status) -> std::io::Result<()> {
        self.send_sharing(&sharing_frame(sh::v1_frame::FrameType::Response, |v| {
            v.connection_response = Some(sh::ConnectionResponseFrame { status: Some(status.into()) });
        }))
    }

    fn cleanup_partials(&mut self) {
        for (_, f) in self.files.drain() { drop(f.file); let _ = std::fs::remove_file(&f.part); }
    }
}

/// Accept loop (runs forever on its own EcoQoS thread).
pub fn serve(l: TcpListener) {
    crate::power::background_thread();
    for s in l.incoming() {
        // e.g. out of sockets: don't spin until it's over
        let Ok(s) = s else { std::thread::sleep(Duration::from_millis(500)); continue };
        let _ = std::thread::Builder::new().name("qs-in".into()).spawn(move || {
            crate::power::background_thread();
            let peer = s.peer_addr().ok();
            if let Err(e) = handle(s) {
                crate::log(&format!("quick share inbound from {peer:?}: {e}"));
            }
        });
    }
}

fn bad(e: impl std::fmt::Display) -> String { e.to_string() }

fn handle(mut r: TcpStream) -> Result<(), String> {
    r.set_nodelay(true).ok();
    // Phones send keep-alives every few seconds; silence this long means the link is gone.
    r.set_read_timeout(Some(Duration::from_secs(60))).ok();
    let mut w = r.try_clone().map_err(bad)?;
    w.set_write_timeout(Some(Duration::from_secs(60))).ok();

    // 1. ConnectionRequest: who is sending
    let f = nc::OfflineFrame::decode(&*read_frame(&mut r).map_err(bad)?).map_err(bad)?;
    let req = f.v1.as_ref().and_then(|v| v.connection_request.as_ref()).ok_or("expected a connection request")?;
    let (kind, name) = parse_endpoint_info(req.endpoint_info()).ok_or("bad endpoint info")?;
    let _ = kind;

    // 2. UKEY2 ClientInit -> ServerInit
    let ci_raw = read_frame(&mut r).map_err(bad)?;
    let ci_msg = gcm::Ukey2Message::decode(&*ci_raw).map_err(bad)?;
    if ci_msg.message_type() != gcm::ukey2_message::Type::ClientInit { return Err("expected UKEY2 client init".into()); }
    let ci = gcm::Ukey2ClientInit::decode(ci_msg.message_data()).map_err(bad)?;
    if ci.version() != 1 || ci.random().len() != 32 { return Err("unsupported UKEY2 version".into()); }
    if ci.next_protocol() != crypto::NEXT_PROTOCOL { return Err(format!("unsupported cipher {}", ci.next_protocol())); }
    let commitment = ci.cipher_commitments.iter()
        .find(|c| c.handshake_cipher() == gcm::Ukey2HandshakeCipher::P256Sha512)
        .map(|c| c.commitment().to_vec()).ok_or("phone offered no P-256 handshake")?;
    let sk = crypto::new_secret();
    let si = gcm::Ukey2ServerInit {
        version: Some(1),
        random: Some(random_bytes::<32>().to_vec()),
        handshake_cipher: Some(gcm::Ukey2HandshakeCipher::P256Sha512.into()),
        public_key: Some(crypto::public_key_proto(&sk).encode_to_vec()),
    };
    let si_raw = gcm::Ukey2Message { message_type: Some(gcm::ukey2_message::Type::ServerInit.into()), message_data: Some(si.encode_to_vec()) }.encode_to_vec();
    write_frame(&mut w, &si_raw).map_err(bad)?;

    // 3. ClientFinished: check the commitment, derive keys
    let cf_raw = read_frame(&mut r).map_err(bad)?;
    if Sha512::digest(&cf_raw).as_slice() != commitment.as_slice() { return Err("UKEY2 commitment mismatch".into()); }
    let cf_msg = gcm::Ukey2Message::decode(&*cf_raw).map_err(bad)?;
    if cf_msg.message_type() != gcm::ukey2_message::Type::ClientFinish { return Err("expected UKEY2 client finish".into()); }
    let cf = gcm::Ukey2ClientFinished::decode(cf_msg.message_data()).map_err(bad)?;
    let peer_key = GenericPublicKey::decode(cf.public_key()).map_err(bad)?;
    let keys = crypto::derive(&sk, &peer_key, &ci_raw, &si_raw, true)?;

    // 4. plain ConnectionResponse both ways, then everything is encrypted
    let f = nc::OfflineFrame::decode(&*read_frame(&mut r).map_err(bad)?).map_err(bad)?;
    if f.v1.as_ref().map(|v| v.r#type()) != Some(nc::v1_frame::FrameType::ConnectionResponse) { return Err("expected connection response".into()); }
    write_frame(&mut w, &connection_response_accept()).map_err(bad)?;
    let conn = Arc::new(Mutex::new(Conn { w, sec: Secure::new(keys), files: HashMap::new(), buffers: HashMap::new(), text: None, tid: None, accepted: false, done: false }));
    conn.lock().unwrap().send_sharing(&paired_key_encryption()).map_err(bad)?;

    // 5. encrypted frames until done
    let result = (|| -> Result<(), String> {
        loop {
            let raw = read_frame(&mut r).map_err(|e| match e.kind() {
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted =>
                    "The phone closed the connection".to_string(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock =>
                    "The phone stopped responding (phone and laptop must stay on the same Wi-Fi)".to_string(),
                _ => e.to_string(),
            })?;
            let mut c = conn.lock().unwrap();
            let inner = c.sec.open(&raw)?;
            let f = nc::OfflineFrame::decode(&*inner).map_err(bad)?;
            let Some(v1) = f.v1 else { continue };
            match v1.r#type() {
                nc::v1_frame::FrameType::KeepAlive => { c.send_offline(&keep_alive(true)).map_err(bad)?; }
                nc::v1_frame::FrameType::Disconnection => {
                    return if c.done { Ok(()) } else { Err("The phone cancelled the transfer".into()) };
                }
                nc::v1_frame::FrameType::PayloadTransfer => {
                    let Some(pt) = v1.payload_transfer else { continue };
                    if on_payload(&mut c, &conn, &name, pt)? { break; }
                }
                _ => {}
            }
            if let Some(id) = c.tid { if hub::lock().transfers.iter().any(|t| t.id == id && t.cancel.load(std::sync::atomic::Ordering::Relaxed)) {
                let _ = c.respond(sh::connection_response_frame::Status::Reject);
                let _ = c.send_offline(&disconnection());
                c.cleanup_partials();
                hub::finish(id, Status::Cancelled);
                return Ok(());
            } }
        }
        Ok(())
    })();

    let mut c = conn.lock().unwrap();
    if let Err(e) = &result {
        c.cleanup_partials();
        if let Some(id) = c.tid { hub::finish(id, Status::Failed(e.clone())); }
    }
    let _ = c.w.shutdown(Shutdown::Both);
    result
}

/// Returns Ok(true) when the whole transfer is complete.
fn on_payload(c: &mut Conn, conn: &Arc<Mutex<Conn>>, peer: &str, pt: nc::PayloadTransferFrame) -> Result<bool, String> {
    use nc::payload_transfer_frame::payload_header::PayloadType;
    let (Some(h), Some(chunk)) = (pt.payload_header, pt.payload_chunk) else { return Ok(false) };
    let id = h.id();
    let last = chunk.flags() & 1 == 1;
    match h.r#type() {
        PayloadType::Bytes => {
            if h.total_size() > MAX_FRAME as i64 { return Err("payload too large".into()); }
            if c.buffers.len() >= 16 && !c.buffers.contains_key(&id) { return Err("too many unfinished payloads".into()); }
            let buf = c.buffers.entry(id).or_default();
            if chunk.offset() != buf.len() as i64 { return Err("bytes payload out of order".into()); }
            buf.extend_from_slice(chunk.body());
            if buf.len() > MAX_FRAME { return Err("payload too large".into()); }
            if !last { return Ok(false); }
            let data = c.buffers.remove(&id).unwrap_or_default();
            if let Some((tid_payload, kind, _)) = c.text.clone() {
                if tid_payload == id {
                    let text = String::from_utf8_lossy(&data).trim_end_matches('\0').to_string();
                    let tid = c.tid.unwrap_or(0);
                    hub::update(tid, |t| { if let Some(x) = &mut t.text { x.1 = format_text(kind, &x.1, &text); } t.bytes = t.total; });
                    c.done = true;
                    hub::finish(tid, Status::Done);
                    let _ = c.send_offline(&disconnection());
                    return Ok(true);
                }
            }
            let f = sh::Frame::decode(&*data).map_err(bad)?;
            on_sharing(c, conn, peer, f)?;
            Ok(false)
        }
        PayloadType::File => {
            let tid = c.tid.ok_or("file data before introduction")?;
            if !c.accepted { return Err("file data before acceptance".into()); }
            let f = c.files.get_mut(&id).ok_or("unknown file payload")?;
            if chunk.offset() as u64 != f.written { return Err("file data out of order".into()); }
            let body = chunk.body();
            if f.written + body.len() as u64 > f.size { return Err("file larger than announced".into()); }
            if !body.is_empty() {
                f.file.write_all(body).map_err(|e| format!("Couldn't write {}: {e}", f.dest.display()))?;
                f.written += body.len() as u64;
                hub::progress(tid, body.len() as u64);
            }
            if last {
                let f = c.files.remove(&id).unwrap();
                f.file.sync_all().ok();
                drop(f.file);
                let dest = unique(&f.dest);
                std::fs::rename(&f.part, &dest).map_err(|e| format!("Couldn't save {}: {e}", dest.display()))?;
                hub::update(tid, |t| { if let Some(fi) = t.files.get_mut(f.index) { fi.path = Some(dest.clone()); } });
                if c.files.is_empty() {
                    c.done = true;
                    hub::finish(tid, Status::Done);
                    let _ = c.send_offline(&disconnection());
                    return Ok(true);
                }
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

fn format_text(kind: TextKind, title: &str, payload: &str) -> String {
    match kind { TextKind::Wifi => format!("{title}: {}", payload.trim()), _ => payload.to_string() }
}

fn on_sharing(c: &mut Conn, conn: &Arc<Mutex<Conn>>, peer: &str, f: sh::Frame) -> Result<(), String> {
    let Some(v1) = f.v1 else { return Ok(()) };
    match v1.r#type() {
        sh::v1_frame::FrameType::Cancel => Err("The phone cancelled the transfer".into()),
        sh::v1_frame::FrameType::PairedKeyEncryption => c.send_sharing(&paired_key_result_unable()).map_err(bad),
        sh::v1_frame::FrameType::Introduction => {
            let intro = v1.introduction.ok_or("empty introduction")?;
            introduction(c, conn, peer, intro)
        }
        _ => Ok(()),
    }
}

/// `dest` if free, else "name (1).ext", "name (2).ext", …
pub fn unique(dest: &Path) -> PathBuf {
    if !dest.exists() { return dest.to_path_buf(); }
    let stem = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..).map(|i| dest.with_file_name(format!("{stem} ({i}){ext}"))).find(|p| !p.exists()).unwrap()
}

/// Keep phone-supplied names inside the download folder.
pub fn safe_name(n: &str) -> String {
    use galaxy_relay::sync::safe_name as safe;
    safe(safe(n).trim_start_matches('.')) // no hidden files
}

fn introduction(c: &mut Conn, conn: &Arc<Mutex<Conn>>, peer: &str, intro: sh::IntroductionFrame) -> Result<(), String> {
    let dir = hub::lock().settings.downloads();
    let (files, text) = if !intro.file_metadata.is_empty() {
        let mut items = vec![];
        for m in &intro.file_metadata {
            let dest = dir.join(safe_name(m.name()));
            items.push((m.payload_id(), FileItem { name: m.name().to_string(), size: m.size().max(0) as u64, path: Some(dest) }));
        }
        (items, None)
    } else if let Some(t) = intro.text_metadata.first() {
        let kind = if t.r#type() == sh::text_metadata::Type::Url { TextKind::Url } else { TextKind::Text };
        c.text = Some((t.payload_id(), kind, String::new()));
        (vec![], Some((kind, t.text_title().to_string())))
    } else if let Some(wf) = intro.wifi_credentials_metadata.first() {
        c.text = Some((wf.payload_id(), TextKind::Wifi, String::new()));
        (vec![], Some((TextKind::Wifi, wf.ssid().to_string())))
    } else {
        c.respond(sh::connection_response_frame::Status::UnsupportedAttachmentType).map_err(bad)?;
        return Err("The phone sent something Cosmos Share can't receive (e.g. an app)".into());
    };
    let (tid, _) = hub::new_transfer(true, Via::QuickShare, peer, files.iter().map(|(_, f)| f.clone()).collect(), text);
    c.tid = Some(tid);
    let pin = c.sec.pin().to_string();
    let payload_ids: Vec<(i64, FileItem)> = files;
    let weak = Arc::downgrade(conn);
    let decide = move |yes: bool| {
        let Some(conn) = weak.upgrade() else { return };
        // The reader thread only holds the lock while handling a frame, never while waiting.
        let mut c = conn.lock().unwrap();
        if c.accepted || c.done { return; }
        if !yes {
            let _ = c.respond(sh::connection_response_frame::Status::Reject);
            let _ = c.send_offline(&disconnection());
            c.done = true;
            hub::finish(tid, Status::Declined);
            let _ = c.w.shutdown(Shutdown::Both);
            return;
        }
        for (index, (pid, item)) in payload_ids.iter().enumerate() {
            let dest = item.path.clone().unwrap();
            // the payload id keeps two files with the same name apart
            let part = dest.with_file_name(format!(".{}.{pid:x}.galaxyshare-part", dest.file_name().unwrap_or_default().to_string_lossy()));
            match File::create(&part) {
                Ok(file) => { c.files.insert(*pid, InFile { file, part, dest, index, size: item.size, written: 0 }); }
                Err(e) => {
                    c.cleanup_partials();
                    let _ = c.respond(sh::connection_response_frame::Status::NotEnoughSpace);
                    hub::finish(tid, Status::Failed(format!("Couldn't create files in {}: {e}", dest.parent().unwrap_or(&dest).display())));
                    return;
                }
            }
        }
        c.accepted = true;
        hub::update(tid, |t| t.status = Status::Transferring);
        if c.respond(sh::connection_response_frame::Status::Accept).is_err() {
            hub::finish(tid, Status::Failed("Connection lost while accepting".into()));
        }
    };
    let auto = hub::lock().settings.auto_accept.iter().any(|n| n.eq_ignore_ascii_case(peer));
    hub::update(tid, |t| { t.pin = Some(pin); t.status = Status::Consent; });
    if auto {
        // run after we release the lock (decide locks the connection itself)
        std::thread::spawn(move || decide(true));
    } else {
        hub::update(tid, |t| t.respond = Some(Box::new(decide)));
        hub::toast(hub::Toast::Consent(tid));
    }
    Ok(())
}
