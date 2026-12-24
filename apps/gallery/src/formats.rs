//! Which file types does this PC really open? Runs Gallery's own photo and video code on a folder of samples,
//! without a window and without sound:
//! `GALLERY_SAMPLES=<folder> gallery-tests.exe formats --ignored --nocapture`

use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::core::Interface;

use crate::media::{Grabber, Player};
use galaxy_picker::index::{self, Kind};
use galaxy_picker::wic;

#[test]
#[ignore = "needs a folder of samples and Windows' codecs"]
fn formats() {
    let dir = std::env::var_os("GALLERY_SAMPLES").expect("GALLERY_SAMPLES");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
        MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
        let mut dev = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None, D3D11_SDK_VERSION, Some(&mut dev), None, None).unwrap();
        let dev = dev.unwrap();
        let _ = dev.cast::<ID3D11Multithread>().unwrap().SetMultithreadProtected(true);
        let (mut token, mut m) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut m).unwrap();
        let m = m.unwrap();
        m.ResetDevice(&dev, token).unwrap();
        let mut grab = Grabber::new();
        for p in files {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            match index::kind_of(&p) {
                Some(Kind::Image) => match wic::open_file(&p).and_then(|d| { let f = d.GetFrame(0)?; wic::decode(&f, u32::MAX, 2560, wic::orientation(&f)) }) {
                    Ok(b) => println!("{name}: photo {}x{}", b.w, b.h),
                    Err(e) => println!("{name}: FAILED {} ({:#010x})", e.message(), e.code().0),
                },
                Some(Kind::Video) => {
                    let thumb = match grab.grab(&p, None, 180) { Ok((b, d)) => format!("thumbnail {}x{}, {d:.1} s", b.w, b.h), Err(e) => format!("NO thumbnail ({e})") };
                    let mut pl = Player::new(&m, || {}).unwrap();
                    pl.set_muted(true);
                    pl.open(&p);
                    pl.set_muted(true);
                    let (t, mut frames) = (Instant::now(), 0);
                    while t.elapsed() < Duration::from_secs(3) && pl.error().is_none() {
                        frames += pl.update(&dev).is_some() as u32;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    println!("{name}: {} {frames} pictures in 3 s, {}x{}, at {:.1} of {:.1} s, sound {}; {thumb}{}", if frames > 20 { "plays" } else { "FAILED" },
                        pl.size.0, pl.size.1, pl.time(), pl.duration(), pl.has_audio(), pl.error().map(|e| format!("; {e}")).unwrap_or_default());
                }
                _ => println!("{name}: not a type Gallery opens"),
            }
        }
    }
}
