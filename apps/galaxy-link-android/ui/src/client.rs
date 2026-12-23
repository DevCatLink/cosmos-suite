//! Connection to the service core over `<filesDir>/ui.sock`: receives UiState snapshots, sends Cmds.
//! A reader thread wakes egui only when a new snapshot arrives (no polling while idle).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use linkshared::{Cmd, UiState, UI_SOCKET};

#[derive(Default)]
struct Inner { state: UiState, connected: bool, writer: Option<UnixStream> }

#[derive(Clone)]
pub struct Client(Arc<Mutex<Inner>>);

impl Client {
    pub fn start(files_dir: PathBuf, ctx: egui::Context) -> Client {
        let c = Client(Arc::new(Mutex::new(Inner::default())));
        let me = c.clone();
        let path = files_dir.join(UI_SOCKET);
        std::thread::Builder::new().name("ui-link".into()).spawn(move || {
            let mut wait = Duration::from_millis(100);
            loop {
                // The service may still be starting (MainActivity starts it in onCreate).
                match UnixStream::connect(&path) {
                    Ok(s) => {
                        wait = Duration::from_millis(100);
                        if let Ok(w) = s.try_clone() {
                            let mut g = me.0.lock().unwrap();
                            g.writer = Some(w);
                            g.connected = true;
                        }
                        let mut lines = BufReader::new(s);
                        let mut line = String::new();
                        loop {
                            line.clear();
                            match lines.read_line(&mut line) {
                                Ok(0) | Err(_) => break,
                                Ok(_) => if let Ok(st) = serde_json::from_str::<UiState>(&line) {
                                    me.0.lock().unwrap().state = st;
                                    ctx.request_repaint();
                                },
                            }
                        }
                        let mut g = me.0.lock().unwrap();
                        g.connected = false;
                        g.writer = None;
                        ctx.request_repaint();
                    }
                    Err(_) => {}
                }
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_secs(2));
            }
        }).expect("ui-link thread");
        c
    }

    pub fn snapshot(&self) -> (UiState, bool) {
        let g = self.0.lock().unwrap();
        (g.state.clone(), g.connected)
    }

    pub fn send(&self, cmd: Cmd) {
        let mut g = self.0.lock().unwrap();
        if let Some(w) = g.writer.as_mut() {
            if let Ok(mut line) = serde_json::to_vec(&cmd) {
                line.push(b'\n');
                let _ = w.write_all(&line);
            }
        }
    }
}
