//! The language model files: Gemma 4 by Google (Apache 2.0), 4 bit. E4B is for everything, the larger 26B only for the
//! local AI and only if the user picks it, and the same for the versions of both that don't refuse and for Qwen4 by
//! Alibaba (Apache 2.0), which writes programs on PCs with a large graphics card. Downloaded once, on
//! the user's click, from Docker's public model catalogue or Hugging Face. So are the parts that see and draw pictures. A file is used only after its SHA-256
//! matched, so it doesn't matter who delivers it. Nothing else in the helper uses the network.
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::util::data_dir;

/// `page`: where it is on Hugging Face, with the version. Empty: in Docker's catalogue. `rest`: its second file.
pub struct Model { file: &'static str, size: u64, sha256: &'static str, page: &'static str, rest: Option<&'static Model> }
pub static E4B: Model = Model { page: "", file: "gemma-4-E4B-it-qat-Q4.gguf", size: 4_215_695_776, rest: None, sha256: "df0fd4ee07072c607c29a0a1cb4f98918426cca12f45a2776bdd6ee6d09a4de3" };
/// A mixture of experts: for every word it uses only a small part of itself, so most of it can stay on the SSD.
pub static B26: Model = Model { page: "", file: "gemma-4-26B-A4B-it-qat-Q4.gguf", size: 14_249_047_104, rest: None, sha256: "a7c5bc715f5ff8e99a3e8901ce7d2b42b402c669bf24f7c5250747633d0f5891" };
/// The same two with the refusals taken out, by others (Apache 2.0, made with Heretic from Google's files for 4 bit).
/// Same layout, so they run on the NPU and from the SSD just the same.
#[allow(dead_code)]
pub static E4B_FREE: Model = Model { page: "SC117/gemma-4-E4B-it-heretic-QAT-GGUF/resolve/a1c4106d3e4ebc487a3744d93142bc9d4f9be840/gemma-4-E4B-it-heretic-QAT-UD-Q4_K_XL.gguf",
    file: "gemma-4-E4B-it-qat-heretic-Q4.gguf", size: 4_255_261_568, rest: None, sha256: "063b60c663f52221172f1b7c1a3d929c423134bef16b3f61fae3c64bc7ff0c30" };
#[allow(dead_code)]
pub static B26_FREE: Model = Model { page: "OS-Software/gemma-4-26B-A4B-it-qat-q4_0-uncensored-heretic-v2-GGUF/resolve/754b6d40a6505ca990a3f42bc013b1aabdc88ac1/gemma-4-26B-A4B-it-qat-q4_0-uncensored-heretic-v2-Q4_0.gguf",
    file: "gemma-4-26B-A4B-it-qat-heretic-Q4.gguf", size: 14_249_046_784, rest: None, sha256: "b838ac279cbdee56ae9da9df8aab9d34792a1e96dbbb07967f1b46be031e1d50" };
/// Qwen4 35B-A3B, 4 bit. The second file is a table of word pairs that stays on the SSD; the engine finds it by its name.
#[allow(dead_code)]
pub static QWEN: Model = Model { page: "unsloth/Qwen4-35B-A3B-GGUF/resolve/3260a77d6f04ad2a5b227b1915b6a1d148140fad/UD-Q4_K_M/Qwen4-35B-A3B-UD-Q4_K_M-00001-of-00002.gguf",
    file: "Qwen4-35B-A3B-UD-Q4_K_M-00001-of-00002.gguf", size: 23_664_328_800, sha256: "d37d19099ff3c2eebc58c0bea9e0919fb4a1a4697d61e6081660762489b5f433", rest: Some(&QWEN_TABLE) };
static QWEN_TABLE: Model = Model { page: "unsloth/Qwen4-35B-A3B-GGUF/resolve/3260a77d6f04ad2a5b227b1915b6a1d148140fad/UD-Q4_K_M/Qwen4-35B-A3B-UD-Q4_K_M-00002-of-00002.gguf",
    file: "Qwen4-35B-A3B-UD-Q4_K_M-00002-of-00002.gguf", size: 11_520_258_240, sha256: "419b93856e79a6f2338160d98d3b6b75042c57786af92c3010405b7b808dc4b4", rest: None };
/// The part of each model that sees pictures (Apache 2.0). It fits the changed versions too: those changed only the text part.
#[allow(dead_code)]
pub static E4B_EYES: Model = Model { page: "ggml-org/gemma-4-E4B-it-GGUF/resolve/8903cb408c7df39cde2ed15fac397e6d7be92951/mmproj-gemma-4-E4B-it-Q8_0.gguf",
    file: "gemma-4-E4B-it-eyes-Q8.gguf", size: 559_874_848, sha256: "9257f21a0f5358204b4a612cff83fad2e56412f4f607f0049331ce60c0cf9d34", rest: None };
#[allow(dead_code)]
pub static B26_EYES: Model = Model { page: "ggml-org/gemma-4-26B-A4B-it-GGUF/resolve/1ca99aae748b4b01f609fa51eb23682ee5f00b85/mmproj-gemma-4-26B-A4B-it-Q8_0.gguf",
    file: "gemma-4-26B-A4B-it-eyes-Q8.gguf", size: 806_408_320, sha256: "cc4e855736da450bf1e162d8cccfe0ad685727d0c9e04ef7dd8d884f3121039b", rest: None };
#[allow(dead_code)]
pub static QWEN_EYES: Model = Model { page: "unsloth/Qwen4-35B-A3B-GGUF/resolve/3260a77d6f04ad2a5b227b1915b6a1d148140fad/mmproj-BF16.gguf",
    file: "Qwen4-35B-A3B-eyes-BF16.gguf", size: 902_822_144, sha256: "db3ccef727493272bd338ca87a3e186caaf5fe442118de1c561f7e07ac15a70e", rest: None };
/// Draws pictures: FLUX.2 klein 4B by Black Forest Labs, with Qwen3 4B, which reads the description, and the part that
/// makes the finished picture (all Apache 2.0). GalaxyAIEngineDraw.exe uses them, see draw.rs.
#[allow(dead_code)]
pub static DRAW: Model = Model { page: "leejet/FLUX.2-klein-4B-GGUF/resolve/3b1f5a9dc3abb32238b053aeb3d823c30afdacbd/flux-2-klein-4b-Q4_0.gguf",
    file: "flux-2-klein-4b-Q4_0.gguf", size: 2_460_378_560, sha256: "d1023499ef3f2f82ff7c50e6778495195c1b6cc34835741778868428111f9ff4", rest: Some(&DRAW_READS) };
pub static DRAW_READS: Model = Model { page: "unsloth/Qwen3-4B-GGUF/resolve/22c9fc8a8c7700b76a1789366280a6a5a1ad1120/Qwen3-4B-Q4_0.gguf",
    file: "Qwen3-4B-Q4_0.gguf", size: 2_375_773_472, sha256: "92f4a83cdfe691b216a949f915e47f35f0ed85b833aa03490c719160ac5cdf7a", rest: Some(&DRAW_LAST) };
pub static DRAW_LAST: Model = Model { page: "black-forest-labs/FLUX.2-small-decoder/resolve/a3efc24f613ef42d9428af62fdbd6f5fd8856c4a/full_encoder_small_decoder.safetensors",
    file: "flux-2-small-decoder.safetensors", size: 249_519_092, sha256: "ea4273f02d1fafbf8e1d1c2cf6018ed8748652eb0bf34f2dd91171f16f15ab62", rest: None };
/// "Large" in versions 0.5.1 to 0.5.6. Only for deleting what was downloaded of it.
static B12: Model = Model { page: "", file: "gemma-4-12B-it-qat-Q4.gguf", size: 6_716_356_800, rest: None, sha256: "" };
impl Model {
    pub fn path(&self) -> PathBuf { dir().join(self.file) }
    fn part(&self) -> PathBuf { dir().join(format!("{}.part", self.file)) }
    /// The 26B's experts once more, in the form this processor reads fastest: written by the engine at the first start (12.9 GB).
    #[allow(dead_code)]
    pub fn experts(&self) -> PathBuf { self.path().with_extension("experts") }
    fn files(&self) -> impl Iterator<Item = &Model> { std::iter::successors(Some(self), |m| m.rest) }
    /// Its size for the page, all files together.
    #[allow(dead_code)]
    pub fn gb(&self) -> String { let g = self.files().map(|f| f.size).sum::<u64>() as f64 / 1e9; if g < 1.0 { format!("{g:.2} GB") } else { format!("{g:.1} GB") } }
    pub fn here(&self) -> bool { self.files().all(|f| has(f.path(), f.size)) }
    /// Part of the file is already here from an earlier try.
    pub fn begun(&self) -> bool { !self.here() && self.files().any(|f| f.have() > 0) }
    /// What is here of this one file.
    fn have(&self) -> u64 { if has(self.path(), self.size) { self.size } else { std::fs::metadata(self.part()).map_or(0, |m| m.len()) } }
}
const REPO: &str = "ai/gemma4";
const NO_WINDOW: u32 = 0x0800_0000;

fn dir() -> PathBuf { data_dir().join("models") }

/// Gemma 4 E2B, which versions 0.3.0 to 0.3.2 downloaded. It is used as long as the larger one isn't there.
const SMALL_SIZE: u64 = 2_620_370_976;
fn small() -> PathBuf { dir().join("gemma-4-E2B-it-qat-Q4.gguf") }

fn has(file: PathBuf, size: u64) -> bool { std::fs::metadata(file).is_ok_and(|m| m.len() == size) }
pub fn ready() -> bool { E4B.here() || only_small() }
pub fn only_small() -> bool { !E4B.here() && has(small(), SMALL_SIZE) }
pub fn file() -> PathBuf { if only_small() { small() } else { E4B.path() } }

/// Where the agent keeps what this model remembers of the fixed part of its prompt.
#[allow(dead_code)]
pub fn state(model: &std::path::Path, thinks: bool) -> PathBuf { model.with_extension(if thinks { "think.state" } else { "state" }) }

pub fn begun() -> bool { [&E4B, &B26, &E4B_FREE, &B26_FREE, &QWEN].iter().any(|m| m.begun()) }

pub fn forget() -> std::io::Result<()> {
    for m in [&E4B, &B26, &B12, &E4B_FREE, &B26_FREE, &QWEN, &QWEN_TABLE] { let _ = std::fs::remove_file(m.part()); }
    for e in [B26.experts(), B26_FREE.experts()] { for f in [e.with_extension("experts.part"), e] { let _ = std::fs::remove_file(f); } }
    for f in [E4B.path(), B26.path(), B12.path(), E4B_FREE.path(), B26_FREE.path(), QWEN.path(), QWEN_TABLE.path(), small()] {
        for t in [false, true] { let _ = std::fs::remove_file(state(&f, t)); }
        if f.exists() { std::fs::remove_file(f)?; }
    }
    for f in [&E4B_EYES, &B26_EYES, &QWEN_EYES, &DRAW, &DRAW_READS, &DRAW_LAST] { let _ = std::fs::remove_file(f.part()); if f.path().exists() { std::fs::remove_file(f.path())?; } }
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

fn hash_matches(file: PathBuf, sha256: &str, stop: &AtomicBool) -> std::io::Result<bool> {
    let mut f = std::fs::File::open(file)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if stop.load(Ordering::Relaxed) { return Err(std::io::Error::other("stopped")); }
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == sha256)
}

fn free_space() -> Option<u64> {
    let d = crate::util::wide(&dir().to_string_lossy());
    let mut free = 0u64;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows::core::PCWSTR(d.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Held by the program that is downloading.
struct Only(windows::Win32::Foundation::HANDLE);
impl Only {
    fn new() -> Option<Only> {
        use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
        unsafe {
            let h = windows::Win32::System::Threading::CreateMutexW(None, false, windows::core::w!("GalaxyStudio.AI.ModelDownload")).ok()?;
            let o = Only(h);
            (GetLastError() != ERROR_ALREADY_EXISTS).then_some(o)
        }
    }
}
impl Drop for Only {
    fn drop(&mut self) { unsafe { let _ = windows::Win32::Foundation::CloseHandle(self.0); } }
}

/// Runs on its own thread; `tell` gets every step. Setting `stop` ends it and keeps what is there for next time.
pub fn download(which: &'static Model, stop: Arc<AtomicBool>, tell: impl Fn(Step)) {
    // the helper and the main window can both download it, but not at the same time into the same file
    let _only = match Only::new() { Some(o) => o, None => return tell(Step::Failed("The model is being downloaded already, in another window of Cosmos AI.".into())) };
    if std::ptr::eq(which, &B26) { // it takes the place of the 12B, which nothing uses any more
        for f in [B12.part(), B12.path(), state(&B12.path(), false), state(&B12.path(), true)] { let _ = std::fs::remove_file(f); }
    }
    if let Err(e) = std::fs::create_dir_all(dir()) { return tell(Step::Failed(format!("The folder for the model can't be created: {e}"))); }
    let all: u64 = which.files().map(|f| f.size).sum();
    for f in which.files() { if f.have() > f.size { let _ = std::fs::remove_file(f.part()); } }
    let missing = all - which.files().map(|f| f.have()).sum::<u64>();
    if free_space().is_some_and(|f| f < missing + (1 << 30)) { return tell(Step::Failed(format!("Not enough free disk space: the model needs {:.1} GB and 1 GB to spare.", all as f64 / 1e9))); }
    for f in which.files() {
        if has(f.path(), f.size) { continue; }
        let others: u64 = which.files().filter(|o| !std::ptr::eq(*o, f)).map(|o| if has(o.path(), o.size) { o.size } else { 0 }).sum();
        if !fetch(f, &stop, &tell, others, all) { return; }
    }
    tell(Step::Done);
}

/// One file; `others` bytes of `all` are here already. False: it told why it isn't there, or was stopped.
fn fetch(which: &Model, stop: &AtomicBool, tell: &impl Fn(Step), others: u64, all: u64) -> bool {
    let (part, total) = (which.part(), which.size);
    let have = || std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let failed = |why: String| { tell(Step::Failed(why)); false };
    let mut tries = 0;
    while have() < total {
        if tries == 5 { return failed("The download stopped. Check the internet connection and press Continue.".into()); }
        let before = have();
        let from = if which.page.is_empty() { token().map(|t| (format!("Authorization: Bearer {t}"), format!("https://registry-1.docker.io/v2/{REPO}/blobs/sha256:{}", which.sha256))) }
            else { Some(("Accept: */*".into(), format!("https://huggingface.co/{}", which.page))) };
        if let Some((head, url)) = from {
            let to = part.to_string_lossy().into_owned();
            // a stalled line ends after 30 s and is tried again
            if let Ok(mut c) = curl(&["-sSL", "--fail", "--speed-limit", "1000", "--speed-time", "30", "-C", "-", "-H", &head, "-o", &to, &url]) {
                while matches!(c.try_wait(), Ok(None)) {
                    if stop.load(Ordering::Relaxed) { let _ = c.kill(); let _ = c.wait(); return false; }
                    tell(Step::Progress((others + have()) as f32 / all as f32));
                    std::thread::sleep(Duration::from_millis(400));
                }
            }
        }
        if stop.load(Ordering::Relaxed) { return false; }
        if have() > before { tries = 0; } else { tries += 1; std::thread::sleep(Duration::from_secs(2)); }
    }
    tell(Step::Checking);
    match hash_matches(part.clone(), which.sha256, stop) {
        Ok(true) => match std::fs::rename(&part, which.path()) {
            Ok(()) => true,
            Err(e) => failed(format!("The model can't be saved: {e}")),
        },
        Ok(false) => { let _ = std::fs::remove_file(&part); failed("The downloaded file was damaged, so it was removed. Please try again.".into()) }
        Err(_) if stop.load(Ordering::Relaxed) => false,
        Err(e) => failed(format!("The model can't be read: {e}")),
    }
}
