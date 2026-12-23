//! The language model file: Gemma 4 E4B by Google (Apache 2.0), 4 bit. Downloaded once, on the user's click, from
//! Docker's public model catalogue, where a file is addressed by its own SHA-256. It is used only after that
//! checksum matched, so it doesn't matter who delivers it. Nothing else in the helper uses the network.
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::util::data_dir;

pub const SIZE: u64 = 4_215_695_776;
const SHA256: &str = "df0fd4ee07072c607c29a0a1cb4f98918426cca12f45a2776bdd6ee6d09a4de3";
const REPO: &str = "ai/gemma4";
const NO_WINDOW: u32 = 0x0800_0000;

fn dir() -> PathBuf { data_dir().join("models") }
fn large() -> PathBuf { dir().join("gemma-4-E4B-it-qat-Q4.gguf") }
fn part() -> PathBuf { dir().join("gemma-4-E4B-it-qat-Q4.gguf.part") }

/// Gemma 4 E2B, which versions 0.3.0 to 0.3.2 downloaded. It is used as long as the larger one isn't there.
const SMALL_SIZE: u64 = 2_620_370_976;
fn small() -> PathBuf { dir().join("gemma-4-E2B-it-qat-Q4.gguf") }

fn has(file: PathBuf, size: u64) -> bool { std::fs::metadata(file).is_ok_and(|m| m.len() == size) }
pub fn ready() -> bool { has(large(), SIZE) || only_small() }
pub fn only_small() -> bool { !has(large(), SIZE) && has(small(), SMALL_SIZE) }
pub fn file() -> PathBuf { if only_small() { small() } else { large() } }

/// Part of the file is already here from an earlier try.
pub fn begun() -> bool { std::fs::metadata(part()).is_ok_and(|m| m.len() > 0) }

pub fn forget() -> std::io::Result<()> {
    let _ = std::fs::remove_file(part());
    for f in [large(), small()] { if f.exists() { std::fs::remove_file(f)?; } }
    Ok(())
}

pub enum Step { Progress(f32), Checking, Done, Failed(String) }

/// The curl that is part of Windows: it resumes and checks certificates.
fn curl(args: &[&str]) -> std::io::Result<Child> {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32\\curl.exe");
    Command::new(exe).args(args).creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
}

/// An anonymous read token, as every visitor gets one.
fn token() -> Option<String> {
    let url = format!("https://auth.docker.io/token?service=registry.docker.io&scope=repository:{REPO}:pull");
    let out = curl(&["-sS", "--fail", "--max-time", "30", &url]).ok()?.wait_with_output().ok()?;
    serde_json::from_slice::<serde_json::Value>(&out.stdout).ok()?.get("token")?.as_str().map(String::from)
}

fn hash_matches(stop: &AtomicBool) -> std::io::Result<bool> {
    let mut f = std::fs::File::open(part())?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if stop.load(Ordering::Relaxed) { return Err(std::io::Error::other("stopped")); }
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == SHA256)
}

fn free_space() -> Option<u64> {
    let d = crate::util::wide(&dir().to_string_lossy());
    let mut free = 0u64;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows::core::PCWSTR(d.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Runs on its own thread; `tell` gets every step. Setting `stop` ends it and keeps what is there for next time.
pub fn download(stop: Arc<AtomicBool>, tell: impl Fn(Step)) {
    let have = || std::fs::metadata(part()).map(|m| m.len()).unwrap_or(0);
    if let Err(e) = std::fs::create_dir_all(dir()) { return tell(Step::Failed(format!("The folder for the model can't be created: {e}"))); }
    if have() > SIZE { let _ = std::fs::remove_file(part()); }
    if free_space().is_some_and(|f| f < SIZE - have() + (1 << 30)) { return tell(Step::Failed("Not enough free disk space: the model needs 4.2 GB and 1 GB to spare.".into())); }
    let mut tries = 0;
    while have() < SIZE {
        if tries == 5 { return tell(Step::Failed("The download stopped. Check the internet connection and press Continue.".into())); }
        let before = have();
        if let Some(t) = token() {
            let (auth, url, to) = (format!("Authorization: Bearer {t}"), format!("https://registry-1.docker.io/v2/{REPO}/blobs/sha256:{SHA256}"), part().to_string_lossy().into_owned());
            // a stalled line ends after 30 s and is tried again
            if let Ok(mut c) = curl(&["-sSL", "--fail", "--speed-limit", "1000", "--speed-time", "30", "-C", "-", "-H", &auth, "-o", &to, &url]) {
                while matches!(c.try_wait(), Ok(None)) {
                    if stop.load(Ordering::Relaxed) { let _ = c.kill(); let _ = c.wait(); return; }
                    tell(Step::Progress(have() as f32 / SIZE as f32));
                    std::thread::sleep(Duration::from_millis(400));
                }
            }
        }
        if stop.load(Ordering::Relaxed) { return; }
        if have() > before { tries = 0; } else { tries += 1; std::thread::sleep(Duration::from_secs(2)); }
    }
    tell(Step::Checking);
    match hash_matches(&stop) {
        Ok(true) => match std::fs::rename(part(), large()) {
            Ok(()) => tell(Step::Done),
            Err(e) => tell(Step::Failed(format!("The model can't be saved: {e}"))),
        },
        Ok(false) => { let _ = std::fs::remove_file(part()); tell(Step::Failed("The downloaded file was damaged, so it was removed. Please try again.".into())); }
        Err(_) if stop.load(Ordering::Relaxed) => {}
        Err(e) => tell(Step::Failed(format!("The model can't be read: {e}"))),
    }
}
