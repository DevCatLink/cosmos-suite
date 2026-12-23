//! Drives Cosmos Index' "index all drives" run and its AI model download (formats: pure/indexall.rs).

use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::pure::indexall::{Download, Models, Status};
use crate::sys::shell;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn command(args: &[&str]) -> Command {
    let mut c = Command::new(shell::sibling("GalaxyIndex"));
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    c
}

pub fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// The progress file as it is now (None = unreadable just now).
pub fn read() -> Option<Status> {
    match std::fs::read_to_string(shell::suite_dir().join("Index").join("all-drives.json")) {
        Ok(t) => Status::parse(Some(&t), now_ms()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Status::parse(None, 0),
        Err(_) => None,
    }
}

/// Wait for a child, but not forever.
fn wait(c: &mut Child, limit: Duration) -> Option<i32> {
    let t = Instant::now();
    loop {
        match c.try_wait() { Ok(Some(s)) => return Some(s.code().unwrap_or(-1)), Ok(None) => {} Err(_) => return None }
        if t.elapsed() > limit { return None; }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `--index-all start|pause|stop` (blocking: call on a worker). Cosmos Index answers at once.
pub fn send(cmd: &str) -> Result<(), String> {
    let mut c = command(&["--index-all", cmd]).spawn().map_err(|e| format!("Couldn't start Cosmos Index: {e}"))?;
    match wait(&mut c, Duration::from_secs(20)) {
        // no answer yet: the progress file shows whether it works
        Some(0) | None => Ok(()),
        Some(e) => Err(format!("Cosmos Index refused that (code {e}).")),
    }
}

/// Which recommended AI models are missing, and does this Cosmos Index know the command? (blocking)
pub fn models() -> Option<Models> {
    let mut c = command(&["--models-info", "recommended"]).stdout(Stdio::piped()).spawn().ok()?;
    let mut out = c.stdout.take()?;
    let rd = std::thread::spawn(move || { let mut s = Vec::new(); let _ = out.read_to_end(&mut s); String::from_utf8_lossy(&s).into_owned() });
    if wait(&mut c, Duration::from_secs(20)).is_none() { let _ = c.kill(); return None; }
    rd.join().ok().map(|s| Models::parse(&s))
}

/// A running model download. It ends with Cosmos Settings; the next one continues where it stopped.
pub struct Job { pub state: Arc<Mutex<Download>>, child: Arc<Mutex<Child>>, cancelled: Arc<AtomicBool> }

pub enum End { Ok, Cancelled, Metered, Failed(String) }

impl Job {
    pub fn start(download_mb: u64, phone_data: bool, repaint: impl Fn() + Send + 'static, end: impl FnOnce(End) + Send + 'static) -> Result<Job, String> {
        let mut args = vec!["--install-models", "recommended"];
        if phone_data { args.push("--force-metered"); }
        let mut c = command(&args).stdout(Stdio::piped()).spawn().map_err(|e| format!("Couldn't start Cosmos Index: {e}"))?;
        let out = c.stdout.take().ok_or("Couldn't read from Cosmos Index")?;
        let state = Arc::new(Mutex::new(Download::new(download_mb)));
        let child = Arc::new(Mutex::new(c));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (s, ch, ca) = (state.clone(), child.clone(), cancelled.clone());
        crate::power::spawn("models", move || {
            let mut last = Instant::now();
            for l in BufReader::new(out).split(b'\n') {
                let Ok(l) = l else { break };
                s.lock().unwrap().line(&String::from_utf8_lossy(&l));
                // Cosmos Index may report far more often than anyone can read
                if last.elapsed() > Duration::from_millis(400) { last = Instant::now(); repaint(); }
            }
            let mut code = None;
            while code.is_none() {
                match ch.lock().unwrap().try_wait() { Ok(Some(x)) => code = Some(x.code().unwrap_or(-1)), Ok(None) => {} Err(_) => code = Some(-1) }
                if code.is_none() { std::thread::sleep(Duration::from_millis(50)); }
            }
            let d = s.lock().unwrap().clone();
            end(if ca.load(Ordering::Relaxed) { End::Cancelled } else if code == Some(0) { End::Ok } else if d.metered { End::Metered }
                else if d.error.is_empty() { End::Failed("Cosmos Index stopped unexpectedly.".into()) } else { End::Failed(d.error) });
        });
        Ok(Job { state, child, cancelled })
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let _ = self.child.lock().unwrap().kill();
    }
}

impl Drop for Job {
    /// Only ends the process this job started; a finished one is left alone by `kill`.
    fn drop(&mut self) { let _ = self.child.lock().unwrap().kill(); }
}

/// State of the "Index all drives now" row.
#[derive(Default)]
pub struct View {
    pub status: Status,
    /// None while the question is still open.
    pub models: Option<Models>,
    pub asked: bool,
    pub job: Option<Job>,
    /// Command sent and when; the buttons wait until the progress file reacts.
    pub sent: Option<(&'static str, Instant, Status)>,
    pub polled: Option<Instant>,
}
