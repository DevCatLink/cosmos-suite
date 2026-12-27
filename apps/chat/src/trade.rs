//! The way to Cosmos Trade, our app for trading with play money: it answers one question per connection on a named pipe,
//! a line of JSON there, a line back. The local AI uses it (agent/charts.rs), and the race in the helper (assist/race.rs).
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

pub const PIPE: &str = if cfg!(test) { r"\\.\pipe\GalaxyStudio.Trade.Test" } else { r"\\.\pipe\GalaxyStudio.Trade" };
pub const LOADING: &str = "Cosmos Trade is open, but doesn't answer. It may be an older version: tell the user to close it and open it again, or to update it.";
const UNSURE: &str = "Cosmos Trade didn't confirm this, so it isn't certain whether it was done. Look with read_account before you try again.";

/// `arg`: "" for its window, "--race" for the race alone.
pub fn start(arg: &str) -> Result<(), String> {
    let exe = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.parent()?.join("GalaxyTrade").join("GalaxyTrade.exe"))).filter(|f| f.is_file())
        .ok_or("Cosmos Trade, the app with the charts, isn't on this PC.")?;
    let mut c = std::process::Command::new(&exe);
    if !arg.is_empty() { c.arg(arg); }
    c.current_dir(exe.parent().unwrap_or(&exe)).spawn().map(|_| ()).map_err(|e| format!("Cosmos Trade can't be started: {e}"))
}

/// None: nobody is there to ask.
pub fn call(pipe: &str, r: &Value, stop: &AtomicBool) -> Result<Option<Value>, String> {
    const BUSY: i32 = 231;
    let mut tries = 0;
    let mut f = loop {
        // the other side may learn who we are, but not act in our name
        match std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(0x0001_0000).open(pipe) {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(BUSY) && tries < 30 => { tries += 1; std::thread::sleep(Duration::from_millis(100)); if stop.load(Relaxed) { return Err("Stopped.".into()); } }
            Err(e) if e.raw_os_error() == Some(BUSY) => return Err(LOADING.into()),
            Err(_) => return Ok(None),
        }
    };
    let line = format!("{r}\n");
    let (tx, rx) = channel();
    if r["op"] == "show" {
        // else Windows only lets the button in the taskbar blink
        let mut id = 0;
        unsafe { if GetNamedPipeServerProcessId(HANDLE(f.as_raw_handle()), &mut id).is_ok() { let _ = AllowSetForegroundWindow(id); } }
    }
    let changes = ["order", "cancel"].iter().any(|o| r["op"] == *o) || r["targets"].is_object();
    std::thread::spawn(move || {
        let read = || -> std::io::Result<Vec<u8>> {
            f.write_all(line.as_bytes())?;
            let mut b = Vec::new();
            BufReader::new((&f).take(256 << 10)).read_until(b'\n', &mut b)?;
            Ok(b)
        };
        let _ = tx.send({ let mut read = read; read() });
    });
    let t = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(b)) => return serde_json::from_slice(&b).map(Some).map_err(|_| if changes { UNSURE } else { "Cosmos Trade gave no readable answer." }.into()),
            Err(RecvTimeoutError::Timeout) if stop.load(Relaxed) => return Err("Stopped.".into()),
            Err(RecvTimeoutError::Timeout) if t.elapsed() < Duration::from_secs(15) => {}
            _ => return Err(if changes { UNSURE } else { LOADING }.into()),
        }
    }
}
