//! Test build only (feature "selftest"): decodes a clip, checks and times smooth motion and exports
//! without a window. `--selftest <clip> <folder>` writes results.txt, pictures and videos there.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::Interface;

use crate::export::{Codec, Export, Settings};
use crate::gfx::RenderTarget;
use crate::media::{Library, decoder::DecoderPool};
use crate::model::*;
use crate::render::Compositor;

pub fn read(d: &ID3D11Device, c: &ID3D11DeviceContext, rt: &RenderTarget) -> Vec<u8> {
    unsafe {
        let mut t = D3D11_TEXTURE2D_DESC::default();
        let src = rt.tex.as_ref().unwrap();
        src.GetDesc(&mut t);
        t.Usage = D3D11_USAGE_STAGING;
        t.BindFlags = 0;
        t.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut s = None;
        d.CreateTexture2D(&t, None, Some(&mut s)).unwrap();
        let s: ID3D11Texture2D = s.unwrap();
        c.CopyResource(&s, src);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let mut o = Vec::new();
        for y in 0..rt.h { o.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), rt.w as usize * 4)); }
        c.Unmap(&s, 0);
        o
    }
}

fn bmp(p: &Path, px: &[u8], w: u32, h: u32) {
    let mut o = b"BM".to_vec();
    for v in [54 + px.len() as u32, 0, 54, 40, w, (-(h as i32)) as u32, 1 | 32 << 16, 0, px.len() as u32, 0, 0, 0, 0] { o.extend(v.to_le_bytes()); }
    o.extend(px);
    let _ = std::fs::write(p, o);
}

fn diff(a: &[u8], b: &[u8]) -> f64 { a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / a.len() as f64 }

pub fn run(clip: PathBuf, dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = DIR.set(dir.clone());
    if clip.is_dir() { sync(&clip, &dir); return; }
    let mut log = String::new();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&clip, &dir, &mut log)));
    if r.is_err() { log.push_str("PANIC\n"); }
    let _ = std::fs::write(dir.join("results.txt"), &log);
}

pub fn device() -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c))
            .or_else(|_| D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c))).unwrap();
        let d: ID3D11Device = d.unwrap();
        if let Ok(m) = d.cast::<ID3D11Multithread>() { let _ = m.SetMultithreadProtected(true); }
        (d, c.unwrap())
    }
}

fn test(clip: &Path, dir: &Path, log: &mut String) {
    macro_rules! say { ($($a:tt)*) => {{ let _ = writeln!(log, $($a)*); let _ = std::fs::write(dir.join("results.txt"), &log); }} }
    let (d, c) = device();
    unsafe {
        let desc = d.cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>().unwrap().GetAdapter().unwrap().GetDesc().unwrap();
        crate::tune::init(desc.DedicatedVideoMemory as u64);
        say!("gpu {} ({} MB)", String::from_utf16_lossy(&desc.Description).trim_end_matches('\0'), desc.DedicatedVideoMemory >> 20);
    }
    let finish = || unsafe {
        let mut q = None;
        let _ = d.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q));
        let q: ID3D11Query = q.unwrap();
        c.End(&q);
        c.Flush();
        let mut done = 0i32;
        while done == 0 && c.GetData(&q, Some(&mut done as *mut i32 as _), 4, 0).is_ok() { std::thread::sleep(Duration::from_micros(200)); }
    };
    let egui = egui::Context::default();
    let mut lib = Library::new();
    let m = lib.import(clip.to_path_buf());
    let t0 = Instant::now();
    while lib.busy() && t0.elapsed().as_secs() < 90 { lib.poll(&egui, &d); std::thread::sleep(Duration::from_millis(20)); }
    let it = &lib.items[m];
    say!("clip {}x{} {:.3} fps {:.2} s ready {} error {:?} audio {} proxy {} after {:.1} s", it.w, it.h, it.fps, it.duration, it.ready, it.error, it.audio.is_some(), it.proxy.is_some(), t0.elapsed().as_secs_f32());
    let (src_fps, src_dur) = (it.fps, it.duration);
    let mut comp = Compositor::new(&d, &c).unwrap();
    comp.use_proxy = false;
    let mut dec = DecoderPool::new(&d, &c);
    say!("hardware decoding {}", dec.hardware);
    let project = |speed: f64, smooth: Smooth, fps: f64, len: f64| {
        let mut p = Project { fps, auto_format: false, ..Default::default() };
        for (id, kind, track) in [(1, ClipKind::Video, 0), (2, ClipKind::Audio, 1)] {
            let mut k = Clip::new(id, kind, track, 0.0, len.min(src_dur / speed));
            k.media = Some(m);
            k.speed = speed;
            k.smooth = smooth;
            k.link = 1;
            p.clips.push(k);
        }
        p
    };
    let mut rt = RenderTarget::default();
    rt.ensure(&d, 1920, 1080);
    // pictures: double the clip's frame rate (odd frames are new ones)
    let two = src_fps * 2.0;
    for (name, s, draft) in [("off", Smooth::Off, false), ("draft", Smooth::Fast, true), ("fast", Smooth::Fast, false), ("best", Smooth::Best, false)] {
        comp.draft = draft;
        let p = project(1.0, s, two, 8.0);
        for f in [41, 42, 43, 121] {
            comp.render(&p, &lib, &mut dec, (f as f64 + 0.01) / two, &rt, true, false);
            bmp(&dir.join(format!("{name}-{f}.bmp")), &read(&d, &c, &rt), 1920, 1080);
        }
    }
    // the same moment must look the same however we get there: playing, stepping back, jumping
    let p = project(0.25, Smooth::Fast, two, 20.0);
    let at = |f: usize| (f as f64 + 0.3) / two;
    let mut seq = Vec::new();
    dec.clear();
    for f in 100..124 { comp.render(&p, &lib, &mut dec, at(f), &rt, true, false); seq.push(read(&d, &c, &rt)); }
    dec.cache_on = true;
    let mut worst: f64 = 0.0;
    for f in (100..124).rev() { comp.render(&p, &lib, &mut dec, at(f), &rt, true, false); worst = worst.max(diff(&seq[f - 100], &read(&d, &c, &rt))); }
    say!("stepping back: largest difference {worst:.3} (0..255)");
    worst = 0.0;
    for f in [113, 101, 122, 107, 119, 100] { comp.render(&p, &lib, &mut dec, at(f), &rt, true, false); worst = worst.max(diff(&seq[f - 100], &read(&d, &c, &rt))); }
    say!("jumping: largest difference {worst:.3}");
    dec.cache_on = false;
    let step: Vec<f64> = seq.windows(2).map(|w| diff(&w[0], &w[1])).collect();
    say!("change per picture in slow motion: smallest {:.3} largest {:.3}", step.iter().copied().fold(f64::MAX, f64::min), step.iter().copied().fold(0.0, f64::max));
    drop(seq);
    // first use while playing: must not hold up the picture
    let mut fresh = Compositor::new(&d, &c).unwrap();
    fresh.use_proxy = false;
    let p = project(0.25, Smooth::Fast, two, 6.0);
    dec.clear();
    fresh.render(&p, &lib, &mut dec, 0.0, &rt, false, false);
    let t0 = Instant::now();
    let (mut slowest, mut f) = (0f32, 1);
    let mut waited = true;
    while waited && t0.elapsed().as_secs() < 20 {
        let t = Instant::now();
        dec.deadline = None;
        fresh.render(&p, &lib, &mut dec, (f as f64 + 0.3) / two, &rt, false, false);
        finish();
        slowest = slowest.max(t.elapsed().as_secs_f32() * 1000.0);
        waited = fresh.smooth_pending;
        f = f % 300 + 1;
        std::thread::sleep(Duration::from_millis(8));
    }
    say!("first use: ready after {:.1} s, slowest picture meanwhile {slowest:.1} ms", t0.elapsed().as_secs_f32());
    drop(fresh);
    // speed: how long one picture takes, decoding and graphics chip included
    for (speed, fps) in [(1.0, two), (0.25, two)] {
        for (name, s, draft) in [("off", Smooth::Off, false), ("draft", Smooth::Fast, true), ("fast", Smooth::Fast, false), ("best", Smooth::Best, false)] {
            comp.draft = draft;
            let p = project(speed, s, fps, 6.0);
            dec.clear();
            comp.render(&p, &lib, &mut dec, 0.0, &rt, true, false);
            finish();
            let mut ms = Vec::new();
            for f in 1..150 {
                let t = Instant::now();
                comp.render(&p, &lib, &mut dec, f as f64 / fps, &rt, true, false);
                finish();
                ms.push(t.elapsed().as_secs_f32() * 1000.0);
            }
            ms.sort_by(f32::total_cmp);
            say!("speed {speed} at {fps:.0} fps, {name}: average {:.1} ms, 95% under {:.1} ms, slowest {:.1} ms", ms.iter().sum::<f32>() / ms.len() as f32, ms[ms.len() * 95 / 100], ms[ms.len() - 1]);
        }
    }
    // real exports, slow motion and sound included
    for (name, codec, s, rate) in [("h264-off-60", Codec::H264, Smooth::Off, 60.0), ("h264-fast-60", Codec::H264, Smooth::Fast, 60.0), ("hevc-fast-120", Codec::Hevc, Smooth::Fast, 120.0),
        ("h264-fast-120", Codec::H264, Smooth::Fast, 120.0), ("h264-fast-29.97", Codec::H264, Smooth::Fast, 30000.0 / 1001.0), ("h264-fast-24", Codec::H264, Smooth::Fast, 24.0)] {
        let p = project(1.0, s, 30.0, 4.0);
        let path = dir.join(format!("{name}.mp4"));
        let set = Settings { path: path.clone(), codec, width: 1920, height: 1080, fps: rate, bitrate_kbps: 16000, audio_kbps: 192, hardware: true };
        let t = Instant::now();
        let r = Export::begin(&d, dec.manager(), &p, set).and_then(|mut e| loop { match e.step(&c, &mut comp, &mut dec, &lib, 100.0) { Ok(true) => {} Ok(false) => return Ok(()), Err(x) => return Err(x) } });
        say!("export {name}: {:?} in {:.1} s, {} KB", r, t.elapsed().as_secs_f32(), std::fs::metadata(&path).map_or(0, |m| m.len() / 1024));
    }
    say!("finished");
}

/// When do the flashes show in the viewer (original and optimized media), what are the first and last
/// picture lines, how does the export come out?
fn shown(f: &Path, log: &mut String) {
    let (d, c) = device();
    let egui = egui::Context::default();
    let mut lib = Library::new();
    let m = lib.import(f.to_path_buf());
    let t0 = Instant::now();
    while lib.busy() && t0.elapsed().as_secs() < 60 { lib.poll(&egui, &d); std::thread::sleep(Duration::from_millis(20)); }
    // optimized media starts a moment later, and only with enough battery
    let t0 = Instant::now();
    while (t0.elapsed().as_secs() < 3 || lib.busy()) && t0.elapsed().as_secs() < 60 { lib.poll(&egui, &d); std::thread::sleep(Duration::from_millis(20)); }
    let it = &lib.items[m];
    if !it.ready { return; }
    let _ = writeln!(log, "  app: {}x{} {:.3} fps {:.3} s, shift {:.4}, proxy {} shift {:.4}", it.w, it.h, it.fps, it.duration, it.shift, it.proxy.is_some(), it.proxy_shift);
    let mut p = Project { fps: it.fps, width: it.w, height: it.h, auto_format: false, ..Default::default() };
    for (id, kind, track) in [(1, ClipKind::Video, 0), (2, ClipKind::Audio, 1)] {
        let mut k = Clip::new(id, kind, track, 0.0, it.duration);
        k.media = Some(m);
        p.clips.push(k);
    }
    let mut comp = Compositor::new(&d, &c).unwrap();
    let mut dec = DecoderPool::new(&d, &c);
    let (w, h) = (it.w, it.h);
    let mut rt = RenderTarget::default();
    rt.ensure(&d, w, h);
    for proxy in [false, true] {
        if proxy && it.proxy.is_none() { continue; }
        comp.use_proxy = proxy;
        dec.clear();
        let (mut out, mut was) = (Vec::new(), false);
        for n in 0..(it.duration * it.fps) as usize {
            let t = n as f64 / it.fps;
            comp.render(&p, &lib, &mut dec, t, &rt, !proxy, false);
            let px = read(&d, &c, &rt);
            if n == 0 { let row = |y: u32| px[((y * w + w / 2) * 4 + 1) as usize]; let _ = writeln!(log, "  lines from the top {:?}, from the bottom {:?}", (0..12).map(row).collect::<Vec<_>>(), (0..12).map(|y| row(h - 1 - y)).collect::<Vec<_>>()); }
            let on = px[((h / 2 * w + w / 2) * 4 + 1) as usize] > 128;
            if on && !was { out.push((t * 1e6) as i64); }
            was = on;
        }
        let _ = writeln!(log, "  app video{}: flashes {out:?} us", if proxy { " (optimized)" } else { "" });
    }
    // numbered pictures: exported here, checked elsewhere
    let name = f.file_stem().unwrap().to_string_lossy().into_owned();
    if !name.starts_with("num") { return; }
    for (codec, cn) in [(Codec::H264, "h264"), (Codec::Hevc, "hevc")] {
        for (rate, hardware, w, h) in [(it.fps, true, w, h), (24.0, true, w, h), (60.0, true, w, h), (it.fps, true, 1280, 720), (60.0, true, 3840, 2160), (it.fps, false, w, h)] {
            let path = DIR.get().unwrap().join(format!("{name}-{cn}-{rate:.0}-{h}{}.mp4", if hardware { "" } else { "-software" }));
            let set = Settings { path: path.clone(), codec, width: w, height: h, fps: rate, bitrate_kbps: 12000, audio_kbps: 192, hardware };
            let t = Instant::now();
            let r = Export::begin(&d, dec.manager(), &p, set).and_then(|mut e| { let mut g = e.surfaces(); loop { match e.step(&c, &mut comp, &mut dec, &lib, 100.0) { Ok(true) => g = e.surfaces().or(g), Ok(false) => return Ok(g), Err(x) => return Err(x) } } });
            let _ = writeln!(log, "  export {}: surfaces on the graphics chip {r:?}, {:.1} s, {:.0} MB of memory in use", path.file_name().unwrap().to_string_lossy(), t.elapsed().as_secs_f32(), crate::working_set_mb());
        }
    }
}
static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// `clip` is a folder of films that flash white and beep at exactly 1 s and 2 s: when do we see and
/// hear that? "reader" is what Media Foundation says, "app" what the timeline uses.
fn sync(clips: &Path, dir: &Path) {
    use crate::media::probe::*;
    use windows::Win32::Media::MediaFoundation::*;
    let mut log = String::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(clips).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mp4" || e == "mkv" || e == "mov" || e == "mp3")).collect();
    files.sort();
    for f in files {
        let _ = writeln!(log, "{}", f.file_name().unwrap().to_string_lossy());
        let p = match probe(&f) { Ok(p) => p, Err(e) => { let _ = writeln!(log, "  can't open: {e}"); continue } };
        let _ = writeln!(log, "  {p:?}");
        unsafe {
            let a = attrs(1).unwrap();
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).unwrap();
            let r = open_reader(&f, Some(&a)).unwrap();
            let mt = MFCreateMediaType().unwrap();
            mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
            mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).unwrap();
            let e = r.SetCurrentMediaType(VIDEO_STREAM, None, &mt);
            let (mut first, mut flash, mut was) = (Vec::new(), Vec::new(), false);
            while e.is_ok() {
                let (mut flags, mut ts, mut s) = (0u32, 0i64, None);
                if r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).is_err() || flags & 3 != 0 { break; }
                let Some(s) = s else { continue };
                if first.len() < 4 { first.push(ts / 10); }
                let b = s.ConvertToContiguousBuffer().unwrap();
                let Some((ptr, _)) = lock_2d(&b) else { continue };
                let on = *ptr.add(1) > 128;
                unlock_2d(&b);
                if on && !was { flash.push(ts / 10); }
                was = on;
            }
            let mut far = 0i64;
            let _ = r.SetCurrentPosition(&windows::core::GUID::zeroed(), &windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from(35_000_000i64));
            for _ in 0..200 { let (mut flags, mut ts, mut s) = (0u32, 0i64, None); if r.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).is_err() || flags & 3 != 0 { break; } if s.is_some() { far = ts / 10; } }
            let _ = writeln!(log, "  last picture after a jump to 3.5 s: {far} us");
            let _ = writeln!(log, "  reader video: first {first:?} us, flashes {flash:?} us {}", e.err().map(|e| e.to_string()).unwrap_or_default());
            let r = open_reader(&f, None).unwrap();
            let mt = MFCreateMediaType().unwrap();
            mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).unwrap();
            mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).unwrap();
            mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).unwrap();
            let e = r.SetCurrentMediaType(AUDIO_STREAM, None, &mt);
            if let Err(e) = e { let _ = writeln!(log, "  no audio: {e}"); continue; }
            let cur = r.GetCurrentMediaType(AUDIO_STREAM).unwrap();
            let (rate, ch) = (cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap() as i64, cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap() as usize);
            let (mut first, mut by_ts, mut by_n, mut n, mut quiet) = (Vec::new(), Vec::new(), Vec::new(), 0i64, 1_000_000i64);
            loop {
                let (mut flags, mut ts, mut s) = (0u32, 0i64, None);
                if r.ReadSample(AUDIO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).is_err() || flags & 3 != 0 { break; }
                let Some(s) = s else { continue };
                if first.len() < 4 { first.push(ts / 10); }
                let b = s.ConvertToContiguousBuffer().unwrap();
                let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
                b.Lock(&mut ptr, None, Some(&mut len)).unwrap();
                let d = std::slice::from_raw_parts(ptr as *const i16, len as usize / 2);
                for (i, x) in d.chunks_exact(ch).enumerate() {
                    if x[0].unsigned_abs() > 3000 { if quiet > rate / 4 { by_ts.push(ts / 10 + i as i64 * 1_000_000 / rate); by_n.push((n + i as i64) * 1_000_000 / rate); } quiet = 0; } else { quiet += 1; }
                }
                n += (d.len() / ch) as i64;
                let _ = b.Unlock();
            }
            let _ = writeln!(log, "  reader audio ({rate} Hz, {ch} ch): first {first:?} us, beeps {by_ts:?} us by time, {by_n:?} us by counting");
        }
        let cache = dir.join("sync.pcm");
        match decode_audio(&f, &cache, || true) {
            Ok(_) => {
                let b = std::fs::read(&cache).unwrap();
                let (mut out, mut quiet) = (Vec::new(), 1_000_000);
                for (i, x) in b.chunks_exact(4).enumerate() {
                    if i16::from_le_bytes([x[0], x[1]]).unsigned_abs() > 3000 { if quiet > 12000 { out.push(i as i64 * 1_000_000 / 48000); } quiet = 0; } else { quiet += 1; }
                }
                let _ = writeln!(log, "  app audio: beeps {out:?} us, length {:.3} s", b.len() as f64 / 192000.0);
            }
            Err(e) => { let _ = writeln!(log, "  app audio: {e}"); }
        }
        if p.has_video { shown(&f, &mut log); }
        let _ = std::fs::write(dir.join("results.txt"), &log);
    }
    let _ = std::fs::remove_file(dir.join("sync.pcm"));
    let _ = std::fs::remove_file(dir.join("sync.peaks"));
    log.push_str("done\n");
    let _ = std::fs::write(dir.join("results.txt"), &log);
}
