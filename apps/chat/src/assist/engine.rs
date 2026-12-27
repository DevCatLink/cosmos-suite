//! Talks to the process that runs the model: GalaxyAIEngine.exe, or its version for the NPU or the graphics card (see
//! engine/engine.cpp for the protocol; all of them speak the same).
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use super::npu::Working;

#[allow(dead_code)] // only the local AI shows `Prepare`
pub enum Msg { Prepare(f32), Ready, Read(f32), Text(String), Done { why: String, words_s: f32 }, Fatal(String), Gone }

/// What computes the model.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Place {
    #[default]
    Processor,
    /// The whole model, through Qualcomm's GenieX.
    Npu,
    /// A model that is larger than the memory: what is always used on the NPU, the experts on the processor and the SSD.
    #[allow(dead_code)] // only the local AI has such a model
    NpuShared,
    /// The graphics card, through Vulkan.
    Card,
}

impl Place {
    pub fn npu(self) -> bool { matches!(self, Place::Npu | Place::NpuShared) }

    /// The engine for this place and the folder it needs, if they came with the app.
    pub fn files(self) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        let here = std::env::current_exe().ok()?;
        // it comes with the graphics driver; without it Windows would show an error instead of starting the engine
        if self == Place::Card && !std::path::Path::new(&std::env::var_os("SystemRoot")?).join(r"System32\vulkan-1.dll").is_file() { return None; }
        let (exe, folder, needs) = match self {
            Place::Processor => ("GalaxyAIEngine.exe", "", ""),
            Place::Npu => ("GalaxyAIEngineNPU.exe", "npu", "geniex.dll"),
            // not beside the other engines: its ggml-base.dll must not be found by GenieX, which has its own
            Place::NpuShared => (r"npu-large\GalaxyAIEngineLarge.exe", r"npu\llama_cpp", "ggml-hexagon.dll"),
            Place::Card => ("GalaxyAIEngineGPU.exe", "", ""),
        };
        let (exe, folder) = (here.with_file_name(exe), here.with_file_name(folder));
        (exe.is_file() && (needs.is_empty() || folder.join(needs).is_file())).then_some((exe, folder))
    }
}

pub struct Engine {
    child: Child,
    /// None: the engine was told to end.
    input: Option<ChildStdin>,
    pub place: Place,
    working: Option<Working>,
}

fn parse(line: &str) -> Option<(u64, Msg)> {
    let v: Value = serde_json::from_str(line).ok()?;
    let id = v["id"].as_u64().unwrap_or(0);
    let m = if v["ready"] == true { Msg::Ready }
        else if let Some(p) = v["prepare"].as_f64() { Msg::Prepare(p as f32) }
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
    pub fn start(place: Place, model: &std::path::Path, extra: &[&str], tell: impl Fn(u64, Msg) + Send + 'static) -> std::io::Result<Engine> {
        let mut working = None;
        let (exe, folder) = place.files().ok_or(std::io::ErrorKind::NotFound)?;
        if place.npu() { working = Some(Working::new().ok_or(std::io::ErrorKind::PermissionDenied)?); }
        let mut cmd = Command::new(exe);
        cmd.arg(model);
        match place {
            Place::Processor => {}
            Place::Npu => { cmd.arg("--sdk").arg(folder); }
            Place::NpuShared => { cmd.arg("--npu").arg(folder); }
            Place::Card => { cmd.args(["--gpu", "1"]); }
        }
        let mut child = cmd.args(extra).creation_flags(0x0800_0000)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let (Some(input), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return Err(std::io::Error::other("no pipe")) };
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Some((id, m)) = parse(&line) { tell(id, m); }
            }
            tell(0, Msg::Gone);
        });
        Ok(Engine { child, input: Some(input), place, working })
    }

    /// The person's own programs come first.
    #[allow(dead_code)] // for work nobody is waiting for
    pub fn step_back(&self) {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, SetPriorityClass};
        unsafe { let _ = SetPriorityClass(windows::Win32::Foundation::HANDLE(self.child.as_raw_handle()), BELOW_NORMAL_PRIORITY_CLASS); }
    }

    fn send(&mut self, v: Value) -> bool {
        self.input.as_mut().is_some_and(|i| i.write_all(format!("{v}\n").as_bytes()).and_then(|_| i.flush()).is_ok())
    }

    /// Marks that the NPU works from now on. False: the mark can't be saved.
    fn begins(&mut self) -> bool {
        if self.place.npu() && self.working.is_none() { self.working = Working::new(); }
        !self.place.npu() || self.working.is_some()
    }

    #[allow(dead_code)] // the agent uses `ask_parts`
    pub fn ask(&mut self, id: u64, r: &super::tasks::Request, seed: u32) -> bool {
        self.begins() && self.send(json!({ "id": id, "system": r.system, "user": r.user, "max": 2600, "temp": r.temp, "seed": seed }))
    }
    /// The agent's form: the whole prompt in pieces, `[text, may hold control tokens]` or `{"image": path}`. The answer shows control tokens
    /// too and ends after the token `until`. `temp`: 0 takes the likeliest word each time.
    #[allow(dead_code)] // the writing helper doesn't use it
    pub fn ask_parts(&mut self, id: u64, parts: &[Value], until: &str, max: u32, temp: f32) -> bool {
        self.begins() && self.send(json!({ "id": id, "parts": parts, "until": until, "max": max, "temp": temp, "top_k": 20, "seed": id }))
    }
    /// Lets the model read the start of its prompts ahead of time. What it remembers of it is kept in the file `state`,
    /// and the next start takes it from there at once.
    #[allow(dead_code)]
    pub fn read_ahead(&mut self, id: u64, text: &str, state: &std::path::Path) -> bool {
        self.begins() && self.send(json!({ "id": id, "parts": [(text, true)], "max": 0, "state": state.to_string_lossy() }))
    }
    /// The model is loaded or the answer is finished, and nothing else is waiting.
    #[allow(dead_code)]
    pub fn rests(&mut self) { self.working = None; }
    pub fn cancel(&mut self, id: u64) { self.send(json!({ "cancel": id })); }
}

/// Ending the process gives the model's memory back at once.
impl Drop for Engine {
    fn drop(&mut self) {
        self.input = None;
        // the NPU gets a moment to finish its step; the engine ends itself after it
        if self.place.npu() { for _ in 0..40 { if !matches!(self.child.try_wait(), Ok(None)) { break; } std::thread::sleep(Duration::from_millis(10)); } }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
