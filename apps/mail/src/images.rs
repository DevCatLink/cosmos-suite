//! Image decoding for the reader on two worker threads: inline images (cid:, data:) and — only when
//! the user allowed it — remote images over HTTPS. WIC decodes (JPEG/PNG/GIF/WebP/HEIC with the
//! codec installed), scaled down to at most 1600 px wide.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

pub enum Src { Bytes(Vec<u8>), Url(String) }

pub struct Done { pub key: String, pub result: Result<(u32, u32, Vec<u8>), String> }

pub struct Loader { tx: Sender<(String, Src)>, pub rx: Receiver<Done> }

impl Loader {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Loader {
        let (tx, jrx) = channel::<(String, Src)>();
        let (dtx, rx) = channel();
        let jrx = Arc::new(Mutex::new(jrx));
        for i in 0..2 {
            let (jrx, dtx, wake) = (jrx.clone(), dtx.clone(), wake.clone());
            let _ = std::thread::Builder::new().name(format!("images {i}")).spawn(move || {
                unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
                loop {
                    let job = jrx.lock().unwrap().recv();
                    let Ok((key, src)) = job else { return };
                    let result = load(src);
                    if dtx.send(Done { key, result }).is_err() { return; }
                    wake();
                }
            });
        }
        Loader { tx, rx }
    }

    pub fn request(&self, key: String, src: Src) { let _ = self.tx.send((key, src)); }
}

fn load(src: Src) -> Result<(u32, u32, Vec<u8>), String> {
    let bytes = match src {
        Src::Bytes(b) => b,
        Src::Url(u) => {
            let u = if u.starts_with("//") { format!("https:{u}") } else { u };
            if let Some(d) = u.strip_prefix("data:") {
                let (meta, data) = d.split_once(',').ok_or("bad data URL")?;
                if !meta.ends_with(";base64") { return Err("unsupported data URL".into()); }
                crate::mail::util::b64_decode(data).ok_or("bad data URL")?
            } else {
                let r = crate::mail::net::request("GET", &u, &[], None, 8 << 20, true)?;
                if r.status != 200 { return Err(format!("HTTP {}", r.status)); }
                r.body
            }
        }
    };
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    use crate::picker::wic;
    let d = wic::open_memory(bytes).map_err(|e| e.to_string())?;
    let frame = unsafe { d.GetFrame(0) }.map_err(|e| e.to_string())?;
    let bmp = wic::decode(&frame, 1600, 1600, wic::orientation(&frame)).map_err(|e| e.to_string())?;
    Ok((bmp.w, bmp.h, bmp.to_rgba()))
}
