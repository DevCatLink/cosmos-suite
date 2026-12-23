//! The engine in its own process: `serve` is the child, `Host` the side that asks. A process of its
//! own gives all the memory back when it ends, and a rule that crashes can't take the app with it.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use galaxy_write::engine::{Engine, Issue, Options};
use serde::{Deserialize, Serialize};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

#[derive(Serialize, Deserialize)]
struct Ask { text: String, options: Options }

/// Loading the rules and checking the first text takes seconds on a slow PC; longer is a hang.
const TIMEOUT: Duration = Duration::from_secs(30);
/// The engine ends after this long without a question.
const IDLE: Duration = Duration::from_secs(300);
/// Unused pages go back to Windows after this long.
const TRIM: Duration = Duration::from_secs(20);

pub fn serve() {
    // loading the rules recurses deeper than the 1 MB stack Windows gives a program
    let _ = std::thread::Builder::new().stack_size(16 << 20).spawn(answer).map(|t| t.join());
}

fn answer() {
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines() { let Ok(l) = l else { break }; if tx.send(l).is_err() { break; } }
        drop(tx);
        // the app is gone: answer() ends by itself, unless a rule never comes back
        std::thread::sleep(TIMEOUT);
        std::process::exit(0);
    });
    let mut engine = Engine::new(super::config::german_dir());
    let mut trimmed = true;
    let mut out = std::io::stdout();
    loop {
        match rx.recv_timeout(if trimmed { Duration::from_secs(3600) } else { TRIM }) {
            Ok(l) => {
                // always an answer, or the app would wait for it
                let found = serde_json::from_str::<Ask>(&l).map_or(vec![], |q| engine.check(&q.text, &q.options));
                let mut a = serde_json::to_vec(&found).unwrap_or_else(|_| b"[]".to_vec());
                a.push(b'\n');
                if out.write_all(&a).and_then(|_| out.flush()).is_err() { return; }
                trimmed = false;
            }
            Err(RecvTimeoutError::Timeout) => { unsafe { let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX); } trimmed = true; }
            Err(RecvTimeoutError::Disconnected) => return, // the app that asked is gone
        }
    }
}

struct Running { child: Child, stdin: ChildStdin, answers: Receiver<String> }

#[derive(Default)]
pub struct Host {
    run: Option<Running>,
    used: Option<Instant>,
    /// The text that made the engine crash or hang: not asked again. (Kept in memory only.)
    bad: Option<String>,
    pub last_ms: f32,
}

impl Host {
    fn start() -> Option<Running> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = Command::new(super::config::exe()).arg("--engine").creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let (stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
        let (tx, answers) = channel();
        std::thread::spawn(move || { for l in BufReader::new(stdout).lines() { let Ok(l) = l else { break }; if tx.send(l).is_err() { break; } } });
        Some(Running { child, stdin, answers })
    }

    pub fn stop(&mut self) {
        if let Some(mut r) = self.run.take() { drop(r.stdin); let _ = r.child.kill(); let _ = r.child.wait(); }
    }

    /// Ends the engine when it has been quiet; returns when to look again.
    pub fn idle(&mut self) -> Option<Duration> {
        self.run.as_ref()?;
        let quiet = self.used.map_or(IDLE, |u| u.elapsed());
        if quiet >= IDLE { self.stop(); None } else { Some(IDLE - quiet) }
    }

    /// None: the engine isn't working (missing, crashed on this text).
    pub fn check(&mut self, text: &str, options: &Options) -> Option<Vec<Issue>> {
        if self.bad.as_deref() == Some(text) { return None; }
        let t = Instant::now();
        let mut line = serde_json::to_vec(&Ask { text: text.into(), options: options.clone() }).ok()?;
        line.push(b'\n');
        let mut waiting = self.run.is_some();
        let answer = loop {
            if self.run.is_none() { self.run = Self::start(); }
            let r = self.run.as_mut()?;
            let sent = r.stdin.write_all(&line).and_then(|_| r.stdin.flush());
            let answer = if sent.is_ok() { r.answers.recv_timeout(TIMEOUT) } else { Err(RecvTimeoutError::Disconnected) };
            // an engine from before may have been ended by someone else: that isn't this text's fault
            if waiting && answer == Err(RecvTimeoutError::Disconnected) { waiting = false; self.stop(); continue; }
            break answer.ok();
        };
        self.used = Some(Instant::now());
        self.last_ms = t.elapsed().as_secs_f32() * 1000.0;
        match answer.and_then(|a| serde_json::from_str(&a).ok()) {
            Some(v) => Some(v),
            None => { self.stop(); self.bad = Some(text.into()); None }
        }
    }
}
impl Drop for Host { fn drop(&mut self) { self.stop(); } }
