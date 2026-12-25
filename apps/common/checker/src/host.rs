//! The side that asks: starts the engine when it's needed and ends it when it has been quiet.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use crate::{Ask, Issue, Options, TIMEOUT};

struct Running { child: Child, stdin: ChildStdin, answers: Receiver<String> }

pub struct Host {
    /// GalaxyWrite.exe
    exe: PathBuf,
    /// The engine ends after this long without a question.
    rest: Duration,
    run: Option<Running>,
    used: Option<Instant>,
    /// The text that made the engine crash or hang: not asked again. (Kept in memory only.)
    bad: Option<String>,
    pub last_ms: f32,
}

impl Host {
    pub fn new(exe: PathBuf, rest: Duration) -> Host { Host { exe, rest, run: None, used: None, bad: None, last_ms: 0.0 } }

    fn start(&self) -> Option<Running> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = Command::new(&self.exe).arg("--engine").creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let (stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
        let (tx, answers) = channel();
        std::thread::spawn(move || { for l in BufReader::new(stdout).lines() { let Ok(l) = l else { break }; if tx.send(l).is_err() { break; } } });
        Some(Running { child, stdin, answers })
    }

    pub fn running(&self) -> bool { self.run.is_some() }

    pub fn stop(&mut self) {
        if let Some(mut r) = self.run.take() { drop(r.stdin); let _ = r.child.kill(); let _ = r.child.wait(); }
    }

    /// Ends the engine when it has been quiet; returns when to look again.
    pub fn idle(&mut self) -> Option<Duration> {
        self.run.as_ref()?;
        let quiet = self.used.map_or(self.rest, |u| u.elapsed());
        if quiet >= self.rest { self.stop(); None } else { Some(self.rest - quiet) }
    }

    /// None: the engine isn't working (missing, crashed on this text).
    pub fn check(&mut self, text: &str, options: &Options) -> Option<Vec<Issue>> {
        if self.bad.as_deref() == Some(text) { return None; }
        let t = Instant::now();
        let mut line = serde_json::to_vec(&Ask { text: text.into(), options: options.clone() }).ok()?;
        line.push(b'\n');
        let mut waiting = self.run.is_some();
        let answer = loop {
            if self.run.is_none() { self.run = self.start(); }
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
