//! The engine in its own process: `serve` is the child. The side that asks is `Host` in
//! common/checker, which other apps use too, so the lines that go back and forth mustn't change.

use std::io::{BufRead, Write};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use galaxy_checker::{Ask, Host, TIMEOUT};
use galaxy_write::engine::Engine;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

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

/// This program as the engine.
pub fn host() -> Host { Host::new(super::config::exe(), IDLE) }
