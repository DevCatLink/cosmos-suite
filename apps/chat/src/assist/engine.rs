//! Talks to GalaxyAIEngine.exe or GalaxyAIEngineNPU.exe, the process that runs the model (see engine/engine.cpp for
//! the protocol; both speak the same).
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use super::npu::Working;

pub enum Msg { Ready, Read(f32), Text(String), Done { why: String, words_s: f32 }, Fatal(String), Gone }

pub struct Engine {
    child: Child,
    /// None: the engine was told to end.
    input: Option<ChildStdin>,
    /// Runs on the NPU.
    pub npu: bool,
    working: Option<Working>,
}

fn parse(line: &str) -> Option<(u64, Msg)> {
    let v: Value = serde_json::from_str(line).ok()?;
    let id = v["id"].as_u64().unwrap_or(0);
    let m = if v["ready"] == true { Msg::Ready }
        else if let Some(t) = v["t"].as_str() { Msg::Text(t.into()) }
        else if let Some(r) = v["read"].as_f64() { Msg::Read(r as f32) }
        else if let Some(w) = v["done"].as_str() {
            // about 0.7 words per token in the texts this is used for
            let words_s = v["out"].as_f64().unwrap_or(0.0) * 0.7 / v["out_s"].as_f64().unwrap_or(0.0).max(0.001);
            Msg::Done { why: w.into(), words_s: words_s as f32 }
        }
        else { Msg::Fatal(v["fatal"].as_str()?.into()) };
    Some((id, m))
}

impl Engine {
    /// `tell` is called on another thread with (request id, message); the last message is always `Gone`.
    pub fn start(npu: bool, tell: impl Fn(u64, Msg) + Send + 'static) -> std::io::Result<Engine> {
        let mut working = None;
        let mut cmd = if npu {
            let (exe, sdk) = crate::helper::npu_files().ok_or(std::io::ErrorKind::NotFound)?;
            working = Some(Working::new().ok_or(std::io::ErrorKind::PermissionDenied)?);
            let mut c = Command::new(exe);
            c.arg(super::model::file()).arg("--sdk").arg(sdk);
            c
        } else {
            let mut c = Command::new(std::env::current_exe()?.with_file_name("GalaxyAIEngine.exe"));
            c.arg(super::model::file());
            c
        };
        let mut child = cmd.creation_flags(0x0800_0000)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let (Some(input), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return Err(std::io::Error::other("no pipe")) };
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Some((id, m)) = parse(&line) { tell(id, m); }
            }
            tell(0, Msg::Gone);
        });
        Ok(Engine { child, input: Some(input), npu, working })
    }

    fn send(&mut self, v: Value) -> bool {
        self.input.as_mut().is_some_and(|i| i.write_all(format!("{v}\n").as_bytes()).and_then(|_| i.flush()).is_ok())
    }

    pub fn ask(&mut self, id: u64, r: &super::tasks::Request, seed: u32) -> bool {
        if self.npu && self.working.is_none() {
            self.working = Working::new();
            if self.working.is_none() { return false; }
        }
        self.send(json!({ "id": id, "system": r.system, "user": r.user, "max": 2600, "temp": r.temp, "seed": seed }))
    }
    /// The model is loaded or the answer is finished, and nothing else is waiting.
    pub fn rests(&mut self) { self.working = None; }
    pub fn cancel(&mut self, id: u64) { self.send(json!({ "cancel": id })); }
}

/// Ending the process gives the model's memory back at once.
impl Drop for Engine {
    fn drop(&mut self) {
        self.input = None;
        // the NPU gets a moment to finish its step; the engine ends itself after it
        if self.npu { for _ in 0..40 { if !matches!(self.child.try_wait(), Ok(None)) { break; } std::thread::sleep(Duration::from_millis(10)); } }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
