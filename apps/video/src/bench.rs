//! Test build only (feature "selftest"): how fast is this PC? `--selftest <GalaxyVideo.exe to compare> <folder> bench`
//! makes its own films, then times starts, playback, scrubbing, optimized media and exports. The
//! app itself runs on a hidden desktop with a data folder of its own. Results: results.txt.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, PostMessageW, WM_CLOSE};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

use crate::export::{Codec, Export, Settings};
use crate::gfx::RenderTarget;
use crate::media::{Library, decoder::DecoderPool};
use crate::model::*;
use crate::render::Compositor;
use crate::tune::{self, Tier};

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(name: PCWSTR, dev: *const u16, mode: *const u8, flags: u32, access: u32, sec: *const u8) -> isize;
    fn CloseDesktop(d: isize) -> BOOL;
    fn EnumDesktopWindows(d: isize, f: unsafe extern "system" fn(HWND, LPARAM) -> BOOL, l: LPARAM) -> BOOL;
}

static PEAK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

struct Log(PathBuf, String);
impl Log {
    fn say(&mut self, s: String) { self.1.push_str(&s); self.1.push('\n'); let _ = std::fs::write(&self.0, &self.1); }
}

pub fn run(old: PathBuf, dir: PathBuf, what: &str) {
    let _ = std::fs::create_dir_all(&dir);
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    // a data folder of its own, for this process and the ones it starts
    unsafe { std::env::set_var("LOCALAPPDATA", dir.join("data")); }
    let mut log = Log(dir.join(if what == "bench" { "results.txt".into() } else { format!("{what}.txt") }), String::new());
    crate::power::keep_awake(&mut crate::power::Awake::No, crate::power::Awake::Screen);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match what { "exports" => exports(&dir, &mut log), "drops" => drops(&old, &dir, &mut log), "av1" => av1(&dir, &mut log), "numbers" => numbers(&old, &dir, &mut log), _ => all(&old, &dir, &mut log) }));
    log.say(if r.is_ok() { "finished".into() } else { "PANIC".into() });
}

struct Rig { d: ID3D11Device, c: ID3D11DeviceContext, egui: egui::Context }

impl Rig {
    fn finish(&self) {
        unsafe {
            let mut q = None;
            let _ = self.d.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q));
            let q: ID3D11Query = q.unwrap();
            self.c.End(&q);
            self.c.Flush();
            let mut done = 0i32;
            while done == 0 && self.c.GetData(&q, Some(&mut done as *mut i32 as _), 4, 0).is_ok() { std::hint::spin_loop(); }
        }
    }

    /// Import `f`; seconds until it can be used, and until its optimized copy was there.
    fn import(&self, f: &Path) -> (Library, f32, f32) {
        let mut lib = Library::new();
        lib.import(f.to_path_buf());
        let t0 = Instant::now();
        let mut ready = 0.0;
        loop {
            lib.poll(&self.egui, &self.d);
            if ready == 0.0 && lib.items[0].ready { ready = t0.elapsed().as_secs_f32(); }
            // the optimizer starts a moment after the import
            if ready > 0.0 && t0.elapsed().as_secs_f32() > ready + 1.0 && !lib.busy() || t0.elapsed().as_secs() > 150 { break; }
            std::thread::sleep(Duration::from_millis(5));
        }
        let all = t0.elapsed().as_secs_f32();
        (lib, ready, all)
    }
}

fn stats(mut ms: Vec<f32>) -> String {
    ms.sort_by(f32::total_cmp);
    let n = ms.len().max(1);
    format!("average {:.1} ms, 95% under {:.1}, slowest {:.1}", ms.iter().sum::<f32>() / n as f32, ms.get(n * 95 / 100).unwrap_or(&0.0), ms.last().unwrap_or(&0.0))
}

fn clip(id: u32, kind: ClipKind, track: usize, len: f64) -> Clip { let mut c = Clip::new(id, kind, track, 0.0, len); c.media = Some(0); c }

fn simple(w: u32, h: u32, fps: f64, len: f64) -> Project {
    Project { fps, width: w, height: h, auto_format: false, clips: vec![clip(1, ClipKind::Video, 0, len), clip(2, ClipKind::Audio, 1, len)], ..Default::default() }
}

/// Three pictures at once with effects, and a title.
fn busy(w: u32, h: u32, fps: f64, len: f64) -> Project {
    let mut p = simple(w, h, fps, len);
    for n in 3..6 { let t = Track { name: format!("Video {n}"), audio: false, ..p.tracks[0].clone() }; p.tracks.push(t); }
    p.clips[0].fx.push(Effect::new(FxKind::ColorCorrect));
    for (i, x) in [(0u32, -0.25f32), (1, 0.25)] {
        let mut c = clip(3 + i, ClipKind::Video, 2 + i as usize, len);
        c.zoom = 0.4;
        c.pos = [x * w as f32, 0.2 * h as f32];
        c.src_in = 1.0 + i as f64;
        c.dur = len - 3.0;
        c.fx.push(Effect::new(if i == 0 { FxKind::Glow } else { FxKind::Sharpen }));
        p.clips.push(c);
    }
    p
}

/// A picture with edges, gradients and grain, so the encoders have something to do.
fn picture(path: &Path, w: u32, h: u32) {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    let mut r = 0x2545_F491u32;
    for y in 0..h {
        for x in 0..w {
            r ^= r << 13; r ^= r >> 17; r ^= r << 5;
            let block = ((x / 97 * 31 + y / 71 * 57) % 200) as i32;
            let g = (r % 13) as i32 - 6;
            let v = |k: i32| (block * k / 3 + 20 + g).clamp(0, 255) as u8;
            px.extend([v(1) / 2 + (x * 127 / w) as u8, v(2), v(3) / 2 + (y * 127 / h) as u8, 255]);
        }
    }
    let mut o = b"BM".to_vec();
    for v in [54 + px.len() as u32, 0, 54, 40, w, (-(h as i32)) as u32, 1 | 32 << 16, 0, px.len() as u32, 0, 0, 0, 0] { o.extend(v.to_le_bytes()); }
    o.extend(px);
    let _ = std::fs::write(path, o);
}

fn export(g: &Rig, p: &Project, lib: &Library, s: Settings) -> Result<(f64, u64, [f64; 4]), String> {
    let mut comp = Compositor::new(&g.d, &g.c)?;
    let mut dec = DecoderPool::new(&g.d, &g.c);
    dec.cache_on = false;
    let t = Instant::now();
    let mut e = Export::begin(&g.d, dec.manager(), p, s)?;
    let mut peak = 0u32;
    while e.step(&g.c, &mut comp, &mut dec, lib, 100.0)? {
        peak = peak.max(memory(&g.d));
        if t.elapsed().as_secs() > 240 { return Err(format!("given up after 90 s at picture {:.0} of {}, memory {peak} MB, {:?}", e.progress() * e.total as f32, e.total, e.surfaces())); }
    }
    PEAK.store(peak, std::sync::atomic::Ordering::Relaxed);
    Ok((t.elapsed().as_secs_f64(), e.total, e.spent))
}

fn all(old: &Path, dir: &Path, log: &mut Log) {
    let (d, c) = crate::selftest::device();
    let own = unsafe {
        use windows::core::Interface;
        d.cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>().unwrap().GetAdapter().unwrap().GetDesc().unwrap()
    };
    tune::init(own.DedicatedVideoMemory as u64);
    let pw = crate::power::read();
    log.say(format!("graphics: {}, own memory {} MB, shared {} MB, sorted as {:?}; plugged in {}, battery {:?}, saver {}", String::from_utf16_lossy(&own.Description).trim_end_matches('\0'),
        own.DedicatedVideoMemory >> 20, own.SharedSystemMemory >> 20, tune::tier(), pw.on_ac, pw.percent, pw.saver));
    let g = Rig { d, c, egui: egui::Context::default() };
    let me = std::env::current_exe().unwrap();

    log.say("== start, milliseconds from process start (first one without any cache)".into());
    for (name, exe) in [("compared", old), ("new", me.as_path())] {
        let data = dir.join(format!("start-{name}"));
        for _ in 0..6 { let l = app(exe, "--perf", &data, 4.0, &[]); log.say(format!("{name}: {l}")); }
    }

    // ---- films
    let bmp = dir.join("picture.bmp");
    picture(&bmp, 3840, 2160);
    let (still, ..) = g.import(&bmp);
    let films = [("4k60-hevc", Codec::Hevc, 3840, 2160, 60.0, 50000), ("4k30-h264", Codec::H264, 3840, 2160, 30.0, 45000), ("1080p60-h264", Codec::H264, 1920, 1080, 60.0, 16000), ("screen60-h264", Codec::H264, 2880, 1800, 60.0, 20000)];
    log.say("== films made".into());
    for (name, codec, w, h, fps, kbps) in films {
        let mut p = simple(w, h, fps, 12.0);
        p.clips.truncate(1);
        crate::perf::animate_for_test(&mut p);
        p.clips[0].zoom = 1.2;
        let path = dir.join(format!("{name}.mp4"));
        if path.exists() { continue; }
        let r = export(&g, &p, &still, Settings { path, codec, width: w, height: h, fps, bitrate_kbps: kbps, audio_kbps: 192, hardware: true });
        log.say(format!("{name}: {}", said(r)));
    }

    // ---- preview, in the size it has on a 2880x1800 screen
    let mut rt = RenderTarget::default();
    for (name, _, w, h, fps, _) in films {
        let f = dir.join(format!("{name}.mp4"));
        for tier in [Tier::Small, Tier::Middle] {
            tune::force(tier);
            let (lib, ready, done) = g.import(&f);
            let m = &lib.items[0];
            log.say(format!("== {name}, as {tier:?}: usable after {ready:.2} s, everything after {done:.1} s, optimized copy {}, error {:?}", m.proxy.is_some(), m.error));
            if !m.ready { continue; }
            let mut comp = Compositor::new(&g.d, &g.c).unwrap();
            let mut dec = DecoderPool::new(&g.d, &g.c);
            let len = m.duration - 0.2;
            for copy in [false, true] {
                if copy && m.proxy.is_none() || !copy && tier == Tier::Small && name != "1080p60-h264" { continue; }
                comp.use_proxy = copy;
                let what = if copy { "optimized" } else { "original" };
                for (view, vw, vh) in [("half", 800u32, 450u32), ("full", 1600, 900)] {
                    if (view == "half") != (tier == Tier::Small) { continue; }
                    rt.ensure(&g.d, vw, vh);
                    dec.clear();
                    for (kind, p) in [("one clip", simple(w, h, fps, len)), ("three clips with effects", busy(w, h, fps, len))] {
                        let mut ms = Vec::new();
                        for n in 0..240 {
                            let t = Instant::now();
                            comp.render(&p, &lib, &mut dec, n as f64 / fps, &rt, false, false);
                            g.finish();
                            if n > 2 { ms.push(t.elapsed().as_secs_f32() * 1000.0); }
                        }
                        log.say(format!("  play {what}, {view} size, {kind}: {}", stats(ms)));
                        dec.clear();
                    }
                    let p = simple(w, h, fps, len);
                    for (kind, fast) in [("scrub (nearest key picture)", true), ("jump (exact picture)", false)] {
                        let (mut ms, mut x) = (Vec::new(), 0.37f64);
                        dec.cache_on = !fast;
                        for n in 0..41 {
                            x = (x + 0.618_034).fract();
                            let t = Instant::now();
                            comp.render(&p, &lib, &mut dec, x * len, &rt, false, fast);
                            g.finish();
                            if n > 0 { ms.push(t.elapsed().as_secs_f32() * 1000.0); }
                        }
                        log.say(format!("  {kind} {what}: {}", stats(ms)));
                    }
                    let mut ms = Vec::new();
                    for n in (300..330).rev() {
                        let t = Instant::now();
                        comp.render(&p, &lib, &mut dec, (n as f64 + 0.3) / fps, &rt, false, false);
                        g.finish();
                        ms.push(t.elapsed().as_secs_f32() * 1000.0);
                    }
                    dec.cache_on = false;
                    log.say(format!("  step back picture by picture {what}: {}", stats(ms)));
                    if name == "4k30-h264" || name == "1080p60-h264" {
                        for (kind, s, draft) in [("draft", Smooth::Fast, true), ("fast", Smooth::Fast, false), ("best", Smooth::Best, false)] {
                            let mut p = simple(w, h, 60.0, len);
                            p.clips[0].smooth = s;
                            p.clips[0].speed = 0.4;
                            comp.draft = draft;
                            dec.clear();
                            comp.render(&p, &lib, &mut dec, 0.0, &rt, true, false); // compiles the shaders
                            let mut ms = Vec::new();
                            for n in 0..180 {
                                let t = Instant::now();
                                comp.render(&p, &lib, &mut dec, n as f64 / 60.0, &rt, false, false);
                                g.finish();
                                if n > 2 { ms.push(t.elapsed().as_secs_f32() * 1000.0); }
                            }
                            log.say(format!("  smooth motion {kind} {what}: {}", stats(ms)));
                        }
                        comp.draft = false;
                    }
                }
            }
        }
    }

    // ---- export
    log.say("== export, seconds for: pictures, conversion, sound, handing to the encoder".into());
    tune::force(Tier::Middle);
    let (lib, ..) = g.import(&dir.join("4k60-hevc.mp4"));
    for (kind, make) in [("one clip", simple as fn(u32, u32, f64, f64) -> Project), ("three clips with effects", busy)] {
        for (codec, cn) in [(Codec::H264, "h264"), (Codec::Hevc, "hevc"), (Codec::Av1, "av1")] {
            for (w, h) in [(1920, 1080), (3840, 2160)] {
                let r = export(&g, &make(3840, 2160, 60.0, 8.0), &lib, Settings { path: dir.join(format!("out-{cn}-{h}.mp4")), codec, width: w, height: h, fps: 60.0, bitrate_kbps: h * 20, audio_kbps: 192, hardware: true });
                log.say(format!("{cn} {w}x{h} 60 fps, {kind}: {}", said(r)));
            }
        }
    }
    drop((lib, still));

    // ---- the app itself, on the hidden desktop
    log.say("== the app itself".into());
    for (name, ..) in films {
        let f = dir.join(format!("{name}.mp4"));
        let film = films.iter().find(|x| x.0 == name).unwrap();
        for (kind, make) in [("one clip", simple as fn(u32, u32, f64, f64) -> Project), ("three clips with effects", busy)] {
            let mut p = make(film.2, film.3, film.4, 11.5);
            p.media_paths = vec![f.to_string_lossy().into_owned()];
            let file = dir.join(format!("{name}-{}.galaxyvideo", kind.split(' ').next().unwrap()));
            let _ = std::fs::write(&file, p.to_json().unwrap());
            for (who, exe) in [("compared", old), ("new", me.as_path())] {
                let data = dir.join(format!("play-{who}"));
                app(exe, &format!("--perf \"{}\"", file.display()), &data, 14.0, &[]); // lets it make its optimized copy
                let l = app(exe, &format!("--perf --perf-play \"{}\"", file.display()), &data, 10.0, &[]);
                log.say(format!("play {name}, {kind}, {who}: {l}"));
            }
        }
    }
    for (who, vsync) in [("waiting for the screen", "1"), ("not waiting", "0")] {
        let file = dir.join("4k60-hevc-one.galaxyvideo");
        let l = app(&me, &format!("--perf --perf-export \"{}\"", file.display()), &dir.join("play-new"), 60.0, &[("GX_VSYNC", vsync)]);
        log.say(format!("export inside the app, {who}: {l}"));
    }
}

fn said(r: Result<(f64, u64, [f64; 4]), String>) -> String {
    match r { Ok((s, n, p)) => format!("{n} pictures in {s:.2} s = {:.0} per second; {:.2} {:.2} {:.2} {:.2}", n as f64 / s, p[0], p[1], p[2], p[3]) + &format!("; graphics memory up to {} MB", PEAK.load(std::sync::atomic::Ordering::Relaxed)), Err(e) => format!("failed: {e}") }
}

/// Run the app on a hidden desktop for `secs` (or until it ends), close it, and sum up its perf.jsonl.
fn app(exe: &Path, args: &str, data: &Path, secs: f64, env: &[(&str, &str)]) -> String {
    unsafe extern "system" fn close(h: HWND, _: LPARAM) -> BOOL {
        let mut b = [0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut b) } as usize;
        if String::from_utf16_lossy(&b[..n]) == "GalaxyStudio.Video" { let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) }; }
        true.into()
    }
    let perf = data.join("GalaxyStudio").join("Video").join("perf.jsonl");
    let _ = std::fs::remove_file(&perf); // our own, from the run before
    let before = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    let mut end = "closed by itself".to_string();
    unsafe {
        let name = HSTRING::from("GalaxyStudioBench");
        let desk = CreateDesktopW(PCWSTR(name.as_ptr()), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null());
        if desk == 0 { return "no hidden desktop".into(); }
        std::env::set_var("LOCALAPPDATA", data);
        for (k, v) in env { std::env::set_var(k, v); }
        let mut dn: Vec<u16> = "GalaxyStudioBench\0".encode_utf16().collect();
        let mut cmd: Vec<u16> = format!("\"{}\" {args}\0", exe.display()).encode_utf16().collect();
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(dn.as_mut_ptr()), ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        let r = CreateProcessW(PCWSTR::null(), Some(PWSTR(cmd.as_mut_ptr())), None, None, false, PROCESS_CREATION_FLAGS(0), None, PCWSTR::null(), &si, &mut pi);
        std::env::set_var("LOCALAPPDATA", before);
        for (k, _) in env { std::env::remove_var(k); }
        if let Err(e) = r { let _ = CloseDesktop(desk); return format!("can't start: {e}"); }
        if WaitForSingleObject(pi.hProcess, (secs * 1000.0) as u32) != WAIT_OBJECT_0 {
            let t = Instant::now();
            let _ = EnumDesktopWindows(desk, close, LPARAM(0));
            if WaitForSingleObject(pi.hProcess, 8000) == WAIT_OBJECT_0 { end = format!("closed in {} ms", t.elapsed().as_millis()); }
            else { let _ = TerminateProcess(pi.hProcess, 9); end = "DID NOT CLOSE".into(); }
        }
        let _ = CloseHandle(pi.hProcess);
        let _ = CloseHandle(pi.hThread);
        let _ = CloseDesktop(desk);
    }
    let text = std::fs::read_to_string(&perf).unwrap_or_default();
    let lines: Vec<serde_json::Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let steps = lines.iter().find(|l| l["start_steps_ms"].is_array()).map(|l| l["start_steps_ms"].as_array().unwrap().iter().map(|s| format!("{} {:.0}", s[0].as_str().unwrap_or(""), s[1].as_f64().unwrap_or(0.0))).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let export = lines.iter().find(|l| l["export"].is_object()).map(|l| l["export"].to_string()).unwrap_or_default();
    let start = lines.iter().find_map(|l| l["start_ms"].as_f64()).unwrap_or(-1.0);
    let playing: Vec<&serde_json::Value> = lines.iter().filter(|l| l["ops"]["playing"] == true).skip(1).collect();
    let col = |f: &dyn Fn(&serde_json::Value) -> Option<f64>| playing.iter().filter_map(|l| f(l)).map(|v| format!("{v:.1}")).collect::<Vec<_>>().join(" ");
    let mut s = format!("first picture {start:.0} ms, {end}");
    if !steps.is_empty() { s += &format!(" [{steps}]"); }
    if !playing.is_empty() {
        s += &format!("\n    shown pictures per second {}\n    real time {}\n    picture ms {}\n    cpu % {}\n    memory MB {}", col(&|l| l["ops"]["program_frames"].as_f64()), col(&|l| l["ops"]["realtime"].as_f64()),
            col(&|l| l["ops"]["render_avg_ms"].as_f64()), col(&|l| l["cpu_pct"].as_f64()), col(&|l| l["ws_mb"].as_f64()));
    }
    if !export.is_empty() { s += &format!(" export {export}"); }
    s
}

/// Graphics memory this process uses, own and shared, in MB.
fn memory(d: &ID3D11Device) -> u32 {
    use windows::Win32::Graphics::Dxgi::*;
    use windows::core::Interface;
    let Ok(a) = d.cast::<IDXGIDevice>().and_then(|x| unsafe { x.GetAdapter() }).and_then(|a| a.cast::<IDXGIAdapter3>()) else { return 0 };
    [DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL].iter().map(|g| {
        let mut i = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let _ = unsafe { a.QueryVideoMemoryInfo(0, *g, &mut i) };
        (i.CurrentUsage >> 20) as u32
    }).sum()
}

/// Only 4K exports, with the films of an earlier run in `dir`: is the memory limit kept, and does it cost speed?
fn exports(dir: &Path, log: &mut Log) {
    let (d, c) = crate::selftest::device();
    let g = Rig { d, c, egui: egui::Context::default() };
    tune::force(Tier::Middle);
    let (lib, ..) = g.import(&dir.join("4k60-hevc.mp4"));
    log.say(format!("film ready {}, memory before {} MB", lib.items[0].ready, memory(&g.d)));
    type Make = fn(u32, u32, f64, f64) -> Project;
    let mut one = |what: &str, make: Make, codec, h: u32| {
        let w = h / 9 * 16;
        let r = export(&g, &make(3840, 2160, 60.0, 8.0), &lib, Settings { path: dir.join("out-again.mp4"), codec, width: w, height: h, fps: 60.0, bitrate_kbps: h * 20, audio_kbps: 192, hardware: true });
        log.say(format!("{what}: {}", said(r)));
    };
    // the limits in turn, so battery, heat and other programs hit all of them alike
    for round in 1..=3 {
        for limit in ["6", "24", "1000"] {
            unsafe { std::env::set_var("GX_BEHIND", limit); }
            for (n, codec) in [("h264", Codec::H264), ("hevc", Codec::Hevc)] {
                one(&format!("{round}: limit {limit}, {n} 1080p, one clip"), simple, codec, 1080);
                one(&format!("{round}: limit {limit}, {n} 1080p, three clips with effects"), busy, codec, 1080);
            }
        }
    }
    unsafe { std::env::remove_var("GX_BEHIND"); }
    for (n, codec) in [("hevc", Codec::Hevc), ("h264", Codec::H264), ("av1", Codec::Av1)] {
        one(&format!("{n} 4K, three clips with effects"), busy, codec, 2160);
    }
}

/// Does the encoder leave out pictures, and which setting stops that? `project`: a real project to export as well.
fn drops(project: &Path, dir: &Path, log: &mut Log) {
    let (d, c) = crate::selftest::device();
    let g = Rig { d, c, egui: egui::Context::default() };
    tune::force(Tier::Middle);
    let (lib, ..) = g.import(&dir.join("4k60-hevc.mp4"));
    // moving pictures, black gaps, a faint still title on black, a fade
    let mut p = simple(2560, 1440, 60.0, 2.5);
    p.clips.clear();
    for (i, start) in [0.0, 4.0, 8.0, 12.0].into_iter().enumerate() {
        let mut c = clip(10 + i as u32, ClipKind::Video, 0, if i == 3 { 0.3 } else { 2.5 });
        c.start = start;
        c.src_in = i as f64 * 2.0;
        c.fade_out = if i == 1 { 1.0 } else { 0.0 };
        if i == 2 { c.zoom = 0.02; }
        p.clips.push(c);
    }
    let mut one = |what: String, p: &Project, lib: &Library, codec, kbps| {
        let path = dir.join("out-drops.mp4");
        let r = export(&g, p, lib, Settings { path: path.clone(), codec, width: 2560, height: 1440, fps: 60.0, bitrate_kbps: kbps, audio_kbps: 192, hardware: true });
        let total = r.as_ref().map_or(0, |x| x.1);
        let has = crate::media::mp4::pictures(&path).unwrap_or(0) as u64;
        let mb = std::fs::metadata(&path).map_or(0.0, |m| m.len() as f64 / 1e6);
        log.say(format!("{what}: missing {} of {total}, {mb:.1} MB; {}", total as i64 - has as i64, said(r)));
    };
    for (n, codec) in [("hevc", Codec::Hevc), ("h264", Codec::H264), ("av1", Codec::Av1)] {
        for mode in ["0", "1", "2", "3", "4"] {
            unsafe { std::env::set_var("GX_ENC", mode); }
            one(format!("gaps, {n}, mode {mode}"), &p, &lib, codec, 26000);
        }
    }
    let Some(mut p) = std::fs::read(project).ok().and_then(|b| serde_json::from_slice::<Project>(&b).ok()) else { return };
    let mut lib = Library::new();
    let at: Vec<usize> = p.media_paths.iter().map(|m| lib.import(PathBuf::from(m))).collect();
    for c in &mut p.clips { c.media = c.media.and_then(|m| at.get(m).copied()); }
    p.sanitize(lib.items.len());
    let t = Instant::now();
    while lib.items.iter().any(|m| m.importing()) && t.elapsed().as_secs() < 180 { lib.poll(&g.egui, &g.d); std::thread::sleep(Duration::from_millis(5)); }
    let bad = lib.items.iter().filter(|m| m.error.is_some() || !m.ready).count();
    one_project(&p, &lib, bad, &mut one);
}

/// Films whose picture number stands in eight white or black columns: does the app show the right one, in order,
/// after jumps, and from optimized media? `clips`: their folder. First as before 1.6.0, then as now.
fn numbers(clips: &Path, dir: &Path, log: &mut Log) {
    let (d, c) = crate::selftest::device();
    let egui = egui::Context::default();
    let mut films: Vec<PathBuf> = std::fs::read_dir(clips).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("num"))).collect();
    films.sort();
    let (w, h) = (640u32, 360u32);
    for old in [true, false] {
        // optimized media made by the other round must not be used again
        unsafe {
            if old { std::env::set_var("GX_OLD_RATE", "1") } else { std::env::remove_var("GX_OLD_RATE") }
            std::env::set_var("LOCALAPPDATA", dir.join(if old { "numbers-old" } else { "numbers-new" }));
        }
        for f in &films {
            let mut lib = Library::new();
            lib.import(f.clone());
            let t = Instant::now();
            while (t.elapsed().as_secs() < 3 || lib.busy()) && t.elapsed().as_secs() < 90 { lib.poll(&egui, &d); std::thread::sleep(Duration::from_millis(20)); }
            let it = &lib.items[0];
            let mut p = Project { fps: it.fps, width: w, height: h, auto_format: false, ..Default::default() };
            p.clips.push(clip(1, ClipKind::Video, 0, it.duration));
            // "vfr": 30 a second, every third picture left out, so the one before it stays on
            let vfr = f.to_string_lossy().contains("vfr");
            let fps = if vfr { 30.0 } else { it.fps };
            let n = (it.duration * fps + 0.01) as usize;
            let mut comp = match Compositor::new(&d, &c) { Ok(x) => x, Err(e) => { log.say(e); return } };
            let mut rt = RenderTarget::default();
            rt.ensure(&d, w, h);
            let mut said = String::new();
            for proxy in [false, true] {
                if proxy && it.proxy.is_none() { continue; }
                comp.use_proxy = proxy;
                let mut dec = DecoderPool::new(&d, &c);
                let mut wrong = |order: Vec<usize>| {
                    let bad: Vec<(usize, u32)> = order.into_iter().filter_map(|i| {
                        comp.render(&p, &lib, &mut dec, i as f64 / fps, &rt, !proxy, false);
                        let px = crate::selftest::read(&d, &c, &rt);
                        let seen = (0..8).filter(|b| px[((h / 2 * w + w / 16 + b * w / 8) * 4 + 1) as usize] > 128).map(|b| 1u32 << b).sum::<u32>();
                        let i = if vfr && i % 3 == 2 { i - 1 } else { i };
                        (seen != i as u32 % 256).then_some((i, seen))
                    }).collect();
                    format!("{} wrong {:?}", bad.len(), &bad[..bad.len().min(6)])
                };
                said += &format!("; {}in order {}, jumping {}", if proxy { "optimized: " } else { "" }, wrong((0..n).collect()), wrong((0..n).map(|i| i * 47 % n).collect()));
            }
            log.say(format!("{}, {}: {:.3} fps, {n} pictures{said}", if old { "before" } else { "now" }, f.file_name().unwrap_or_default().to_string_lossy(), it.fps));
        }
    }
}

/// How many pictures does a player get to see? Windows' own reader decodes the whole file.
fn decoded(path: &Path) -> windows::core::Result<(u32, i64, i64)> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None)?;
        let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        r.SetStreamSelection(video, true)?;
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        r.SetCurrentMediaType(video, None, &t)?;
        let (mut n, mut widest, mut last) = (0, 0, -1i64);
        loop {
            let (mut flags, mut time, mut s) = (0u32, 0i64, None);
            r.ReadSample(video, 0, None, Some(&mut flags), Some(&mut time), Some(&mut s))?;
            if s.is_some() { n += 1; if last >= 0 { widest = widest.max(time - last); } last = time; }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { return Ok((n, widest / 10, last / 10)); }
        }
    }
}

/// Which setting gets every AV1 picture into the file? H.264 and H.265 beside it, to trust the count.
fn av1(dir: &Path, log: &mut Log) {
    let (d, c) = crate::selftest::device();
    let g = Rig { d, c, egui: egui::Context::default() };
    tune::force(Tier::Middle);
    let (lib, ..) = g.import(&dir.join("4k60-hevc.mp4"));
    let tries = [(Codec::Hevc, "3"), (Codec::H264, "3"), (Codec::Av1, "0"), (Codec::Av1, "3"), (Codec::Av1, "5"), (Codec::Av1, "6"), (Codec::Av1, "7")];
    for (h, fps) in [(1080, 60.0), (2160, 60.0), (1080, 24.0)] {
        for (codec, mode) in tries {
            unsafe { std::env::set_var("GX_ENC", mode); }
            let path = dir.join(format!("av1-{codec:?}-{mode}-{h}-{fps:.0}.mp4"));
            let r = export(&g, &busy(3840, 2160, fps, 4.0), &lib, Settings { path: path.clone(), codec, width: h / 9 * 16, height: h, fps, bitrate_kbps: h * 10, audio_kbps: 192, hardware: true });
            let mb = std::fs::metadata(&path).map_or(0.0, |m| m.len() as f64 / 1e6);
            log.say(format!("{codec:?}, mode {mode}, {h}p {fps}: samples {:?}, decoded (pictures, widest gap us, last us) {:?}, {mb:.1} MB; {}", crate::media::mp4::pictures(&path), decoded(&path), said(r)));
        }
    }
}

fn one_project(p: &Project, lib: &Library, bad: usize, one: &mut dyn FnMut(String, &Project, &Library, Codec, u32)) {
    for mode in ["0", "1", "2", "3"] {
        unsafe { std::env::set_var("GX_ENC", mode); }
        one(format!("project ({} files, {bad} not usable), hevc, mode {mode}", lib.items.len()), p, lib, Codec::Hevc, 26000);
    }
}
