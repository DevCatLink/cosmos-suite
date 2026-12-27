//! The Now Bar on Windows' lock screen: the small widget `GalaxyLockBar.exe` (its own package)
//! shows what this module writes to `GalaxyStudio\LockBar\now.json`.
//! Nothing is written unless that widget is in use (marker file `live\lockbar.on`).
//!
//! Anyone who walks past can read a lock screen, so only a chosen set of facts leaves the
//! taskbar: song and artist, "Recording since 19:42", an app's name with its percentage,
//! "Phone call". Never message texts, callers' names or file names.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;

use crate::art::Art;
use crate::nowbar::{Activity, Source};

/// What the widget shows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Shown {
    pub title: String,
    pub text: String,
    /// Done, in steps of 5 % so that a transfer doesn't redraw the lock screen all the time.
    pub percent: Option<u8>,
    pub art: Option<Arc<Art>>,
    /// Waves run through the background (something plays).
    pub waves: bool,
    /// Background colour when there is no cover.
    pub color: [u8; 3],
}

const RED: [u8; 3] = [0x8c, 0x1d, 0x22];
const GREEN: [u8; 3] = [0x1b, 0x6b, 0x3a];
const BLUE: [u8; 3] = [0x1f, 0x4f, 0x9c];

/// The one activity worth the lock screen; `clock` formats a Unix time (ms) as local "19:42".
pub fn pick(acts: &[Activity], clock: impl Fn(i64) -> String) -> Shown {
    let mut v: Vec<&Activity> = acts.iter().filter(|a| !a.low && a.load.is_none()).collect();
    // of several players the one that plays
    v.sort_by_key(|a| (a.rank(), a.media.is_some() && !a.playing));
    let Some(a) = v.first() else { return Shown { title: "Nothing playing".into(), color: crate::art::NEUTRAL, ..Default::default() } };
    if let Source::PhoneCall(_) = a.source {
        return Shown { title: "Phone call".into(), text: "On your phone".into(), color: GREEN, ..Default::default() };
    }
    if let Some(m) = &a.media {
        let text = match (a.text.is_empty(), a.playing) { (false, true) => a.text.clone(), (false, false) => format!("{} \u{b7} Paused", a.text), (true, true) => m.app_name.clone(), (true, false) => "Paused".into() };
        return Shown { title: a.title.clone(), text, art: m.art.clone(), waves: a.playing, color: crate::art::NEUTRAL, ..Default::default() };
    }
    if let Some(r) = a.rec.as_ref().filter(|r| r.call) {
        return Shown { title: "Call".into(), text: format!("Since {}", clock(r.at_ms - r.clock_ms)), color: GREEN, ..Default::default() };
    }
    if let Some(r) = &a.rec {
        let text = if r.paused { format!("Paused at {}", crate::nowbar::clock_text(r.clock_ms)) } else { format!("Since {}", clock(r.at_ms - r.clock_ms)) };
        return Shown { title: if r.live { "Live stream" } else { "Recording" }.into(), text, color: RED, ..Default::default() };
    }
    let Source::App(app) = &a.source else { return Shown { title: "Nothing playing".into(), color: crate::art::NEUTRAL, ..Default::default() } };
    // (its step can name a file or a window)
    if a.agent() {
        let text = if a.urgent { "Has a question" } else if a.stoppable() { "Working" } else { "Finished" };
        return Shown { title: "Cosmos AI".into(), text: text.into(), color: BLUE, ..Default::default() };
    }
    let percent = a.progress.map(|p| ((p * 20.0) as u8).min(20) * 5);
    Shown { title: crate::config::shown_name(&format!("Cosmos {app}")), text: percent.map_or("In progress".into(), |p| format!("{p} %")), percent, color: BLUE, ..Default::default() }
}

/// Is the widget in use?
pub fn wanted() -> bool { crate::nowbar::live_dir().join("lockbar.on").exists() }

/// Draws and writes off the UI thread; only what changed since the last time.
pub struct Publisher { tx: Sender<Shown>, last: Option<Shown> }

impl Publisher {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        std::thread::Builder::new().name("lockbar".into()).spawn(move || work(rx)).ok();
        Self { tx, last: None }
    }
    pub fn show(&mut self, s: Shown) {
        if self.last.as_ref() == Some(&s) { return; }
        self.last = Some(s.clone());
        let _ = self.tx.send(s);
    }
}

/// The file's contents for the widget. Needs COM on the calling thread.
fn file(s: &Shown) -> String {
    let uri = |(w, h, px): &(u32, u32, Vec<u8>)| crate::icons::encode_png(*w, *h, px).map(|b| format!("data:image/png;base64,{}", base64(&b))).unwrap_or_default();
    serde_json::json!({
        // the widget goes back to its empty look when this process is gone
        "pid": std::process::id(), "title": s.title, "text": s.text,
        "cover": s.art.as_ref().map(|a| uri(&cover(&a.thumb))).unwrap_or_default(),
        "bar": s.percent.map(|p| uri(&bar(p))).unwrap_or_default(),
        "back": uri(&background(s)),
    }).to_string()
}

fn work(rx: Receiver<Shown>) {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    while let Ok(mut s) = rx.recv() {
        while let Ok(newer) = rx.try_recv() { s = newer; } // only the newest counts
        let dir = crate::config::suite_dir().join("LockBar");
        let _ = std::fs::create_dir_all(&dir);
        // written aside and renamed: the widget never reads half a file
        let tmp = dir.join("now.tmp");
        if std::fs::write(&tmp, file(&s)).is_ok() { let _ = std::fs::rename(&tmp, dir.join("now.json")); }
    }
}

const W: u32 = 300;
const H: u32 = 150;

/// Gradient in the cover's colours, with waves along the bottom while something plays. Opaque.
fn background(s: &Shown) -> (u32, u32, Vec<u8>) {
    let c = s.art.as_ref().map_or(s.color, |a| a.color);
    let waves = s.art.as_ref().map_or([[255; 3]; 2], |a| a.waves);
    let mut px = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            let (fx, fy) = (x as f32 / W as f32, y as f32 / H as f32);
            let k = 1.0 - 0.45 * (fx * 0.35 + fy * 0.65);
            let mut p = c.map(|v| v as f32 * k);
            if s.waves {
                for (i, (amp, len, shift, base)) in [(9.0, 1.6, 0.4, 0.80), (7.0, 2.3, 2.1, 0.87)].into_iter().enumerate() {
                    let edge = base * H as f32 + amp * (fx * len * std::f32::consts::TAU + shift).sin();
                    let cover = (y as f32 - edge + 0.5).clamp(0.0, 1.0) * 0.22;
                    for (v, w) in p.iter_mut().zip(waves[i]) { *v += (w as f32 - *v) * cover; }
                }
            }
            px.extend([p[0] as u8, p[1] as u8, p[2] as u8, 255]);
        }
    }
    (W, H, px)
}

/// How much of a pixel lies inside a rounded rectangle.
fn inside(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (dx, dy) = ((r - x).max(x - (w - r)).max(0.0), (r - y).max(y - (h - r)).max(0.0));
    (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0)
}

/// The cover, square, at most 112 px, with round corners. Premultiplied.
fn cover(t: &(u32, u32, Vec<u8>)) -> (u32, u32, Vec<u8>) {
    let side = t.0.min(t.1);
    let n = side.min(112);
    if n == 0 { return (0, 0, vec![]); }
    let (ox, oy) = ((t.0 - side) / 2, (t.1 - side) / 2);
    let mut px = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            // average of the source pixels under this one
            let (x0, x1) = (x * side / n, ((x + 1) * side).div_ceil(n));
            let (y0, y1) = (y * side / n, ((y + 1) * side).div_ceil(n));
            let mut sum = [0u32; 4];
            for sy in y0..y1 { for sx in x0..x1 {
                let i = (((sy + oy) * t.0 + sx + ox) * 4) as usize;
                for (s, v) in sum.iter_mut().zip(&t.2[i..i + 4]) { *s += *v as u32; }
            } }
            let k = inside(x as f32 + 0.5, y as f32 + 0.5, n as f32, n as f32, n as f32 * 0.16) / ((x1 - x0) * (y1 - y0)) as f32;
            px.extend(sum.map(|v| (v as f32 * k).round() as u8));
        }
    }
    (n, n, px)
}

/// The progress line, white on see-through white. Premultiplied.
fn bar(percent: u8) -> (u32, u32, Vec<u8>) {
    let (w, h) = (264u32, 6u32);
    let done = w as f32 * percent as f32 / 100.0;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let full = if done >= h as f32 { inside(fx, fy, done, h as f32, h as f32 / 2.0) } else { 0.0 };
            let a = inside(fx, fy, w as f32, h as f32, h as f32 / 2.0) * 0.28;
            px.extend([((full + a * (1.0 - full)) * 255.0).round() as u8; 4]);
        }
    }
    (w, h, px)
}

fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { o.push(if i <= c.len() { A[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); }
    }
    o
}

/// Unix time (ms) as local time, "19:42".
pub fn local_clock(ms: i64) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    let t = ((ms + 11_644_473_600_000).max(0) as u64) * 10_000;
    let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut utc, mut loc) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = windows::Win32::System::Time::FileTimeToSystemTime(&ft, &mut utc);
        let _ = windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc);
    }
    format!("{}:{:02}", loc.wHour, loc.wMinute)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nowbar::{MediaInfo, RecInfo};

    fn act(source: Source, title: &str, text: &str) -> Activity {
        Activity { id: title.into(), source, icon: String::new(), title: title.into(), text: text.into(), progress: None, accent: None, actions: vec![], urgent: false,
            playing: false, expires_ms: None, low: false, media: None, rec: None, load: None, busy: false }
    }
    fn song(title: &str, playing: bool) -> Activity { Activity { playing, media: Some(MediaInfo::default()), ..act(Source::WinMedia, title, "Artist") } }
    fn go(a: &[Activity]) -> Shown { pick(a, |ms| format!("t{ms}")) }

    #[test]
    fn nothing_private_reaches_the_lock_screen() {
        let call = Activity { urgent: true, ..act(Source::PhoneCall("k".into()), "Aunt Secret", "+49 123") };
        let send = Activity { progress: Some(0.43), ..act(Source::App("Share".into()), "secret.pdf", "to Secret's phone") };
        let rec = Activity { rec: Some(RecInfo { clock_ms: 5, at_ms: 12, ..Default::default() }), ..act(Source::App("Record".into()), "secret.mp4", "Secret window") };
        for a in [call, send, rec] {
            let s = go(&[a]);
            assert!(!format!("{s:?}").to_lowercase().contains("secret") && !s.text.contains("49"), "{s:?}");
        }
    }

    #[test]
    fn picks_what_matters() {
        assert_eq!(go(&[]).title, "Nothing playing");
        assert_eq!(go(&[Activity { low: true, ..act(Source::App("Update".into()), "u", "") }]).title, "Nothing playing");
        assert_eq!(go(&[song("a", false), song("b", true)]).title, "b");
        assert_eq!(go(&[song("a", false)]).text, "Artist \u{b7} Paused");
        let s = go(&[song("b", true), Activity { rec: Some(RecInfo { clock_ms: 5, at_ms: 12, ..Default::default() }), ..act(Source::App("Record".into()), "", "") }]);
        assert_eq!((s.title.as_str(), s.text.as_str()), ("Recording", "Since t7"));
        let s = go(&[Activity { progress: Some(0.43), ..act(Source::App("Share".into()), "", "") }]);
        assert_eq!((s.title.as_str(), s.text.as_str(), s.percent), ("Cosmos Share", "40 %", Some(40)));
        let s = go(&[Activity { actions: vec![("stop".into(), "Stop".into())], ..act(Source::App("Chat".into()), "Cosmos AI is working", "Reading secret.txt") }]);
        assert_eq!((s.title.as_str(), s.text.as_str()), ("Cosmos AI", "Working"));
    }

    #[test]
    fn pictures() {
        assert_eq!((base64(b""), base64(b"M"), base64(b"Ma"), base64(b"Man")), ("".into(), "TQ==".into(), "TWE=".into(), "TWFu".into()));
        let (w, h, px) = cover(&(200, 120, vec![255; 200 * 120 * 4]));
        assert_eq!((w, h, px.len()), (112, 112, 112 * 112 * 4));
        assert!(px[3] == 0 && px[(56 * 112 + 56) * 4 + 3] == 255);
        assert_eq!(cover(&(48, 48, vec![9; 48 * 48 * 4])).0, 48);
        let b = bar(50).2;
        assert!(b[(3 * 264 + 60) * 4] == 255 && b[(3 * 264 + 200) * 4] < 90);
        assert!(background(&go(&[song("b", true)])).2.chunks(4).all(|p| p[3] == 255));
    }

    #[test]
    fn png_round_trip() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let b = bar(50);
        let png = crate::icons::encode_png(b.0, b.1, &b.2).expect("encoded");
        let (w, h, px) = crate::icons::decode_image(&png, 1000).expect("decoded");
        assert_eq!((w, h), (b.0, b.1));
        assert!(px.iter().zip(&b.2).all(|(a, b)| a.abs_diff(*b) <= 2));
        let back = background(&go(&[song("b", true)]));
        let n = crate::icons::encode_png(back.0, back.1, &back.2).unwrap().len();
        assert!(n < 60_000, "{n} bytes");
    }

    /// Writes sample files to %LOCKBAR_SAMPLES% (to look at the card in a browser).
    #[test]
    fn samples() {
        let Some(dir) = std::env::var_os("LOCKBAR_SAMPLES").map(std::path::PathBuf::from) else { return };
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let mut px = Vec::new();
        for y in 0..160u32 { for x in 0..160u32 { let d = (x as i32 - 90).pow(2) + (y as i32 - 70).pow(2); px.extend(if d < 1600 { [250, 190, 70, 255] } else { [(150 - y / 2) as u8, 40, (90 + x / 2) as u8, 255] }); } }
        let mut m = song("A song with quite a long title that has to be cut", true);
        m.media.as_mut().unwrap().art = Some(crate::art::prepare(160, 160, px));
        let list = [("song", vec![m]), ("transfer", vec![Activity { progress: Some(0.43), ..act(Source::App("Share".into()), "", "") }]),
            ("recording", vec![Activity { rec: Some(RecInfo { clock_ms: 5, at_ms: 1_700_000_000_000, ..Default::default() }), ..act(Source::App("Record".into()), "", "") }]),
            ("call", vec![Activity { urgent: true, ..act(Source::PhoneCall("k".into()), "x", "y") }]), ("empty", vec![])];
        for (n, a) in list { std::fs::write(dir.join(format!("{n}.json")), file(&pick(&a, local_clock))).unwrap(); }
    }
}
