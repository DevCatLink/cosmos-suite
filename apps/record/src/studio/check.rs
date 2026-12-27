//! `GalaxyRecord.exe --studio-check <folder> [rtmp address]`: tests this PC's encoders without a
//! window and without showing or recording anything of the user's: a drawn test picture, no sound.
//! Writes one short video per codec and a report. With an address of a server in the own network it
//! also streams to it for a few seconds. With `media` instead of the address it only tests films and pictures
//! as sources.

use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use super::engine::{Cmd, Engine, News, RecPhase};
use super::model::*;
use super::rtmp::Phase;
use crate::config::Codec;
use crate::rec::device::RecDevice;
use crate::rec::file_sink::{Encoding, FileSink, Rate};
use crate::rec::{audio, gpu};
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_SHADER_RESOURCE, D3D11_USAGE_DEFAULT};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

fn wait(max: u64, mut f: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(max);
    while Instant::now() < until { if f() { return true; } std::thread::sleep(Duration::from_millis(50)); }
    false
}

/// A picture that moves, so the encoder has something to do.
fn scene(tier: Tier) -> Studio {
    let mut s = Studio::new(tier, None, tier == Tier::Strong);
    s.sound.muted = true;
    s.mic.muted = true;
    for i in 0..6u64 {
        let id = s.add_source(format!("c{i}"), Kind::Color { color: [40 * i as u8, 220 - 30 * i as u8, 60 + 30 * i as u8] });
        s.source_mut(id).unwrap().rect = [0.02 + 0.16 * i as f32, 0.2, 0.14, 0.5];
    }
    let id = s.add_source("t".into(), Kind::Text { text: "Cosmos Record\nTest picture".into(), size: 0.09, color: [255; 3], bold: true, plate: true, tick: Tick::Running });
    let t = s.source_mut(id).unwrap();
    t.rect = [0.2, 0.35, 0.6, 0.25];
    t.placed = true;
    s
}

/// Move the picture for `secs` seconds. Returns the highest graphics time and processor load, and
/// the lowest and highest frame rate after the first two seconds.
fn play(e: &Engine, s: &mut Studio, secs: u64) -> (f32, f32, String) {
    let t = Instant::now();
    let (mut gpu, mut cpu, mut low, mut high) = (0f32, 0f32, f32::MAX, 0f32);
    while t.elapsed() < Duration::from_secs(secs) {
        let x = t.elapsed().as_secs_f32();
        for (i, src) in s.scene_mut().sources.iter_mut().enumerate() { src.rect[1] = 0.25 + 0.15 * (x * 2.0 + i as f32).sin(); }
        e.send(Cmd::Setup(Box::new(s.clone())));
        std::thread::sleep(Duration::from_millis(1000 / s.fps as u64));
        let st = e.status();
        (gpu, cpu) = (gpu.max(st.gpu_ms), cpu.max(st.cpu));
        if x > 2.2 { (low, high) = (low.min(st.fps), high.max(st.fps)); }
    }
    (gpu, cpu, format!("{low:.1} to {high:.1} fps, late {}", e.status().late))
}

const PICTURES: u32 = 240;

/// A file whose pictures carry their number (above: 16 fields, white = 1, highest first) and eight
/// plain colours (below), without the pace of a recording. Shows whether the order and colours
/// stay right when the encoder is behind. `sound`: with a tone from picture 64 on.
fn numbered(dev: &RecDevice, path: &Path, w: u32, h: u32, enc: &Encoding, way: &str, sound: bool) -> Result<String, String> {
    const COLOURS: [u32; 8] = [0xffff_0000, 0xff00_ff00, 0xff00_00ff, 0xffff_ff00, 0xffff_00ff, 0xff00_ffff, 0xff80_8080, 0xffff_ffff];
    let (tw, th) = (320u32, 180u32);
    let e = |r: windows::core::Error| r.message().to_string();
    let tex = gpu::tex2d(&dev.device, tw, th, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, 0).map_err(e)?;
    let view = gpu::srv(&dev.device, &tex).map_err(e)?;
    let mut comp = gpu::Compositor::new(&dev.device, &dev.ctx, w, h, way != "memory")?;
    let mut sink = if sound { FileSink::open(dev, path, w, h, 60, enc, 1, false)?.0 } else { FileSink::by_way(dev, path, w, h, 60, enc, way)? };
    let mut px = vec![0u32; (tw * th) as usize];
    let mut bgra = Vec::new();
    let since = Instant::now();
    for n in 0..PICTURES {
        for (i, p) in px.iter_mut().enumerate() {
            let (x, y) = (i as u32 % tw, i as u32 / tw);
            *p = if y >= th / 2 { COLOURS[(x * 8 / tw) as usize] } else if n >> (15 - x * 16 / tw) & 1 == 1 { 0xffff_ffff } else { 0xff00_0000 };
        }
        unsafe { dev.ctx.UpdateSubresource(&tex, 0, None, px.as_ptr() as _, tw * 4, 0); }
        let t = n as i64 * 10_000_000 / 60;
        if sink.gpu {
            let slot = comp.convert(&view);
            sink.video_gpu(comp.slot_texture(slot), t, 166_667).map_err(e)?;
        } else {
            if !comp.convert_rgb(&view, &mut bgra) { return Err("the picture can't be read back".into()); }
            sink.video_cpu(&bgra, t, 166_667).map_err(e)?;
        }
        if sound {
            let tone: Vec<i16> = (n * 800..(n + 1) * 800).flat_map(|i| [if n < 64 { 0 } else { ((i as f32 * 0.0576).sin() * 9_000.0) as i16 }; 2]).collect();
            sink.audio(0, &tone, t).map_err(e)?;
        }
    }
    let name = sink.encoder.clone();
    sink.finish().map_err(e)?;
    Ok(format!("{PICTURES} pictures in {} ms, {} surfaces, {name}", since.elapsed().as_millis(), comp.slots()))
}

/// Films and pictures as sources: made here, then played and recorded.
fn media(e: &Engine, base: &Studio, tier: Tier, dir: &Path, r: &mut String) {
    let _ = writeln!(r, "\nFilms as a source. Colours: red, green, blue, yellow, magenta, cyan, grey, white");
    let mut film = None;
    if let Ok(dev) = RecDevice::new() {
        for (c, _, _) in &e.status().caps.codecs {
            for (w, h) in [(1920, 1080), (3840, 2160)] {
                if w > 1920 && *c != Codec::Hevc { continue; }
                let mut s = base.clone();
                (s.advanced, s.rec_adv) = (true, Adv { codec: *c, ..Adv::recording(tier) });
                let path = dir.join(format!("film-{}-{h}.mp4", c.name().replace('.', "-")));
                match numbered(&dev, &path, w, h, &s.recording(tier), "own", true) {
                    Ok(_) => {
                        let mut u = crate::perf::Usage::new();
                        u.sample();
                        let t = super::player::try_out(path.clone(), Duration::from_secs(9));
                        let _ = writeln!(r, "  {} {w} x {h}: {t:?}, processor {:.0} %", c.name(), u.sample().0);
                        film = Some(path);
                    }
                    Err(e) => { let _ = writeln!(r, "  {} {w} x {h}: no film, {e}", c.name()); }
                }
            }
        }
    }
    // listening to a single program: tried with this one, which makes no sound
    let mixer = std::sync::Arc::new(audio::Mixer::new({ let c = audio::Clock::new(); c.start(crate::sys::qpc_100ns()); std::sync::Arc::new(c) }, 1));
    let s = audio::spawn(audio::Endpoint::Process(std::process::id()), mixer, 0, audio::Voice::default());
    std::thread::sleep(Duration::from_secs(1));
    let _ = writeln!(r, "\nSound of a single program: {}", s.error.lock().unwrap().clone().map_or("works".into(), |e| format!("fails, {e}")));
    drop(s);
    // noise is the hardest thing for an encoder: how big do the files get at worst?
    let pictures = dir.join("pictures");
    let _ = std::fs::create_dir_all(&pictures);
    let _ = std::fs::write(dir.join("held.jpg"), include_bytes!("held.jpg"));
    let mut x = 0x9E37_79B9u32;
    for i in 0..3 {
        let px = (0..1920 * 1080).flat_map(|_| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; [x as u8, (x >> 8) as u8, (x >> 16) as u8, 255] }).collect();
        let _ = crate::imaging::save_png(&crate::imaging::Bgra { w: 1920, h: 1080, px }, &pictures.join(format!("{i}.png")));
    }
    let mut s = Studio::new(tier, None, false);
    (s.sound.muted, s.mic.muted, s.fps) = (true, true, 60);
    s.add_source("slides".into(), Kind::Slides { folder: pictures.clone(), secs: 1, shuffle: false });
    if let Some(path) = film { let id = s.add_source("film".into(), Kind::Video { path, looped: true, volume: 1.0 }); let f = s.source_mut(id).unwrap(); (f.rect, f.placed) = ([0.1, 0.1, 0.4, 0.4], true); }
    let held = s.add_source("held".into(), Kind::Image { path: dir.join("held.jpg") });
    s.source_mut(held).unwrap().placed = true;
    s.source_mut(held).unwrap().rect = [0.6, 0.5, 0.3, 0.4];
    for (name, codec, rate) in [("H.264 Variable", Codec::H264, Rate::Variable), ("HEVC Variable", Codec::Hevc, Rate::Variable), ("HEVC Quality", Codec::Hevc, Rate::Quality)] {
        let _ = write!(r, "\nFilm, slideshow and noise, {name}: ");
        let mut n = s.clone();
        (n.advanced, n.rec_adv) = (true, Adv { codec, rate, ..Adv::recording(tier) });
        e.send(Cmd::Setup(Box::new(n.clone())));
        std::thread::sleep(Duration::from_secs(2));
        e.status.lock().unwrap().news.clear();
        e.send(Cmd::Record(true));
        if !wait(8, || e.status().rec == RecPhase::On) { let _ = writeln!(r, "did not start. {:?}", e.status().news); continue; }
        std::thread::sleep(Duration::from_secs(7));
        let st = e.status();
        e.send(Cmd::Record(false));
        let mut news = Vec::new();
        wait(10, || { news.append(&mut e.status.lock().unwrap().news); news.iter().any(|n| matches!(n, News::Saved { .. })) });
        for n in news {
            match n {
                News::Saved { path, secs, bytes, .. } => {
                    let to = dir.join(format!("media {name}.mp4").replace(['.', ' '], "-").replace("-mp4", ".mp4"));
                    if std::fs::rename(&path, &to).is_err() && std::fs::copy(&path, &to).is_ok() { let _ = std::fs::remove_file(&path); }
                    let _ = writeln!(r, "ok\n  {secs:.2} s, {:.1} Mbit/s, {:.0} fps, late {}, graphics {:.2} ms, processor {:.0} %", bytes as f64 * 8.0 / secs.max(0.1) / 1e6, st.fps, st.late, st.gpu_ms, st.cpu);
                }
                other => { let _ = writeln!(r, "  {other:?}"); }
            }
        }
        let _ = writeln!(r, "  photo held upright (16 x 32): {:?}, problems {:?}", st.sizes.get(&held), st.errors);
    }
    // a file must not stay open or in the way
    e.send(Cmd::Setup(Box::new(base.clone())));
    std::thread::sleep(Duration::from_millis(800));
    let _ = std::fs::remove_dir_all(&pictures);
}

pub fn main(dir: &Path, server: Option<&str>) {
    let _ = std::fs::create_dir_all(dir);
    let mut r = String::new();
    let save = |r: &str| { let _ = std::fs::write(dir.join("report.txt"), r); };
    let _ = writeln!(r, "Cosmos Record {} encoder test", env!("CARGO_PKG_VERSION"));
    let mut e = Engine::start(scene(Tier::Light), None);
    let known = wait(15, || !e.status().caps.gpu.is_empty()) && { wait(8, || e.status().caps.looked); true };
    let caps = e.status().caps;
    let _ = writeln!(r, "Graphics chip: {} ({:?})\nHardware encoders:", caps.gpu, caps.tier);
    for c in &caps.codecs { let _ = writeln!(r, "  {}: {}{}", c.0.name(), c.1, if c.2 { ", B-frames" } else { "" }); }
    if caps.codecs.is_empty() { let _ = writeln!(r, "  none"); }
    save(&r);
    let mut base = scene(caps.tier);
    if known { media(&e, &base, caps.tier, dir, &mut r); save(&r); }
    if server == Some("media") {
        e.quit();
        let _ = writeln!(r, "\nDone.");
        return save(&r);
    }
    if known {
        let mut tests: Vec<(String, Studio)> = vec![("default".into(), base.clone())];
        for (c, _, b) in &caps.codecs {
            for (rate, frames) in [(Rate::Variable, 0), (Rate::Constant, 0), (Rate::Quality, 0), (Rate::Variable, 2)] {
                if frames > 0 && !b { continue; }
                let mut s = base.clone();
                s.advanced = true;
                s.rec_adv = Adv { codec: *c, rate, b_frames: frames, ..Adv::recording(caps.tier) };
                tests.push((format!("{} {rate:?}{}", c.name(), if frames > 0 { " with 2 B-frames" } else { "" }), s));
            }
        }
        if caps.codecs.is_empty() {
            let mut s = base.clone();
            s.advanced = true;
            s.rec_adv = Adv { codec: Codec::H264, ..Adv::recording(caps.tier) };
            tests.push(("H.264".into(), s));
        }
        // does this PC hold 60 pictures a second?
        for (c, _, _) in &caps.codecs {
            let mut s = base.clone();
            (s.fps, s.advanced, s.rec_adv) = (60, true, Adv { codec: *c, ..Adv::recording(caps.tier) });
            tests.push((format!("{} at 60", c.name()), s));
        }
        // several files: a new one about every five seconds
        for c in caps.codecs.iter().map(|c| c.0) {
            let mut s = base.clone();
            (s.fps, s.advanced, s.rec_adv) = (60, true, Adv { codec: c, ..Adv::recording(caps.tier) });
            (s.split, s.split_mb) = (Split::Size, 1);
            tests.push((format!("{} in several files", c.name()), s));
        }
        for (name, mut s) in tests {
            let (w, h) = s.size.px();
            let _ = write!(r, "\n{name}, {w} x {h}, {} fps: ", s.fps);
            e.send(Cmd::Setup(Box::new(s.clone())));
            e.status.lock().unwrap().news.clear();
            e.send(Cmd::Record(true));
            if !wait(8, || e.status().rec == RecPhase::On) { let _ = writeln!(r, "did not start. {:?}", e.status().news); save(&r); continue; }
            let secs = if s.split != Split::Off { 16 } else if s.fps == 60 { 10 } else { 4 };
            let (gpu, cpu, fps) = play(&e, &mut s, secs);
            let enc = e.status().rec_encoder;
            e.send(Cmd::Record(false));
            let mut saved = None;
            let mut other = Vec::new();
            wait(10, || {
                for n in std::mem::take(&mut e.status.lock().unwrap().news) { match n { News::Saved { path, secs, bytes, note } => saved = Some((path, secs, bytes, note)), News::Trouble(t) => other.push(t), News::Picture(_) => {} } }
                saved.is_some()
            });
            match saved {
                Some((p, secs, bytes, note)) => {
                    let to = dir.join(format!("{}.mp4", name.replace(['.', ' '], "-")));
                    if std::fs::rename(&p, &to).is_err() && std::fs::copy(&p, &to).is_ok() { let _ = std::fs::remove_file(&p); }
                    let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    for i in 2..10 {
                        let part = p.with_file_name(format!("{stem} part {i}.mp4"));
                        let to = to.with_file_name(format!("{}-part-{i}.mp4", name.replace(['.', ' '], "-")));
                        if part.exists() && std::fs::rename(&part, &to).is_err() && std::fs::copy(&part, &to).is_ok() { let _ = std::fs::remove_file(&part); }
                    }
                    let _ = writeln!(r, "ok\n  {enc}\n  {secs:.2} s, {:.1} Mbit/s, {fps}, graphics {gpu:.2} ms, processor {cpu:.0} %", bytes as f64 * 8.0 / secs.max(0.1) / 1e6);
                    if let Some(n) = note { let _ = writeln!(r, "  note: {n}"); }
                }
                None => { let _ = writeln!(r, "no file"); }
            }
            for t in other { let _ = writeln!(r, "  note: {t}"); }
            save(&r);
        }
    }
    if known {
        // instant replay, with everything a source can be changed by, and a scene change on the way
        let mut s = base.clone();
        (s.replay_secs, s.transition, s.transition_ms) = (10, Transition::Slide, 1_000);
        for x in s.scene_mut().sources.iter_mut() { x.adjust = Adjust { crop: [0.1, 0.0, 0.0, 0.1], brightness: 0.1, contrast: 0.2, saturation: 0.3, sharpen: 0.5, flip_x: true, flip_y: false }; }
        let _ = write!(r, "\nInstant replay, 10 s, {} fps: ", s.fps);
        e.send(Cmd::Setup(Box::new(s.clone())));
        e.status.lock().unwrap().news.clear();
        e.send(Cmd::Keep(true));
        let (gpu, cpu, _) = play(&e, &mut s, 7);
        let mut two = s.scene().clone();
        two.id = s.id();
        two.sources.truncate(3);
        s.scenes.push(two);
        s.current = 1;
        play(&e, &mut s, 7);
        let kept = e.status().keep;
        e.send(Cmd::SaveReplay);
        let mut news = Vec::new();
        wait(10, || { news.append(&mut e.status.lock().unwrap().news); !news.is_empty() });
        match news.into_iter().next() {
            Some(News::Saved { path, secs, bytes, .. }) => {
                let to = dir.join("replay.mp4");
                if std::fs::rename(&path, &to).is_err() && std::fs::copy(&path, &to).is_ok() { let _ = std::fs::remove_file(&path); }
                let _ = writeln!(r, "ok\n  {secs:.2} s, {:.1} Mbit/s, graphics {gpu:.2} ms, processor {cpu:.0} %", bytes as f64 * 8.0 / secs.max(0.1) / 1e6);
            }
            other => { let _ = writeln!(r, "failed. In memory: {kept:?}, {other:?}"); }
        }
        e.send(Cmd::Keep(false));
        save(&r);
    }
    let _ = writeln!(r, "\nNoise suppression: {:.2} ms for 10 ms of sound", crate::rec::denoise_ms());
    save(&r);
    if let Ok(dev) = RecDevice::new() {
        let q = base.stream();
        for (name, enc) in [("chosen for this PC", base.live(caps.tier)), ("with 2 B-frames", { let mut s = base.clone(); s.advanced = true; s.live_adv.b_frames = 2; s.live(caps.tier) })] {
            let (w, h) = q.size.px();
            let _ = writeln!(r, "\nStream encoder {name}, {w} x {h}, {} fps, {} kbit/s:", q.fps, enc.kbps);
            for (i, e) in enc.attempts().iter().enumerate() {
                let res = FileSink::stream_try(&dev, &dir.join(format!("stream-{}-{i}.mp4", enc.b_frames())), w, h, q.fps, e);
                let _ = writeln!(r, "  {} B-frames, {}: {}", e.b_frames(), if e.tuned.is_some() { "with settings" } else { "its own settings" }, match res { Ok(n) => format!("works, {n}"), Err(e) => format!("fails, {e}") });
            }
        }
        save(&r);
        let _ = writeln!(r, "\nNumbered pictures as fast as the encoder takes them:");
        for (codec, _, _) in &caps.codecs {
            for (way, b_frames, w, h) in [("windows", 0, 1920, 1080), ("windows", 2, 1920, 1080), ("own", 0, 1920, 1080), ("own", 2, 1920, 1080), ("windows", 0, 960, 540), ("own", 0, 960, 540), ("windows", 0, 2880, 1800), ("own", 0, 2880, 1800), ("memory", 0, 1280, 720)] {
                if way != "own" && *codec != Codec::H264 { continue; }
                let mut s = base.clone();
                s.advanced = true;
                s.rec_adv = Adv { codec: *codec, b_frames, ..Adv::recording(caps.tier) };
                let name = format!("numbers-{}-{way}-{b_frames}-{h}", codec.name().replace('.', "-"));
                let res = numbered(&dev, &dir.join(format!("{name}.mp4")), w, h, &s.recording(caps.tier), way, false);
                let _ = writeln!(r, "  {name}: {}", res.unwrap_or_else(|e| format!("fails, {e}")));
                save(&r);
            }
        }
    }
    if let Some(a) = server {
        base.service = Service::Custom;
        base.own_server = a.into();
        let q = base.stream();
        let _ = write!(r, "\nStream, {:?} {} fps {} kbit/s: ", q.size, q.fps, q.kbps);
        e.send(Cmd::Setup(Box::new(base.clone())));
        e.send(Cmd::Live(Some("test".into())));
        if wait(15, || e.status().live == Some(Phase::Live)) {
            let (gpu, cpu, fps) = play(&e, &mut base, 6);
            let s = e.status();
            let _ = writeln!(r, "ok\n  {}\n  {} kbit/s, {fps}, graphics {gpu:.2} ms, processor {cpu:.0} %, dropped {}", s.live_encoder, s.live_kbps, s.net_dropped);
        } else { let _ = writeln!(r, "no connection. {:?} {:?}", e.status().live, e.status().news); }
        e.send(Cmd::Live(None));
        std::thread::sleep(Duration::from_millis(500));
    }
    e.quit();
    let _ = writeln!(r, "\nDone.");
    save(&r);
}
