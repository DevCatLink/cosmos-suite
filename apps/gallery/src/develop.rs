//! Developing raw photos with a look. Cosmos Photo does the work: it runs without a window
//! (`GalaxyPhoto.exe --develop-serve`, see serve.rs there) and answers our requests as JSON lines.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::app::ImgTex;

/// The first Cosmos Photo that can do this; an older one would open its window instead.
pub const PHOTO_VERSION: (u16, u16, u16) = (0, 4, 0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sliders {
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub warmth: f32,
    pub vibrance: f32,
    pub saturation: f32,
    pub clarity: f32,
    pub sharpen: f32,
    pub noise: f32,
    pub vignette: f32,
    pub grain: f32,
}

/// A look saved in Cosmos Photo or here (`own`), or one that comes with Cosmos Photo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look { pub name: String, pub own: bool, pub sliders: Sliders }

#[derive(Debug, Deserialize)]
pub struct Finished { pub saved: Vec<PathBuf>, pub errors: Vec<String>, pub notes: Vec<String>, pub cancelled: bool }

#[derive(Debug)]
enum Answer {
    Looks(Vec<Look>),
    Preview { id: u64, w: u32, h: u32, edited: bool, px: Vec<u8> },
    NoPreview { id: u64, error: String },
    SavedLook(String),
    Progress(f32, usize),
    Finished(Finished),
    /// One request didn't work.
    Error(String),
    /// Nothing works; Cosmos Photo has ended.
    Fatal(String),
}

/// The next answer; None once the other side is gone (or talks nonsense).
fn read_answer(r: &mut impl BufRead) -> Option<Answer> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Line {
        looks: Option<Vec<Look>>, preview: Option<u64>, w: u32, h: u32, bytes: usize, edited: bool, failed: Option<u64>,
        saved_look: Option<String>, progress: Option<f32>, total: usize, finished: Option<Finished>, error: Option<String>, fatal: Option<String>,
    }
    let mut line = String::new();
    if r.read_line(&mut line).ok()? == 0 { return None; }
    let l: Line = serde_json::from_str(&line).ok()?;
    if let Some(id) = l.preview {
        // the size is checked before anything is allocated
        if l.w > 8192 || l.h > 8192 || l.bytes != l.w as usize * l.h as usize * 4 { return None; }
        let mut px = vec![0; l.bytes];
        r.read_exact(&mut px).ok()?;
        return Some(Answer::Preview { id, w: l.w, h: l.h, edited: l.edited, px });
    }
    if let Some(id) = l.failed { return Some(Answer::NoPreview { id, error: l.error.unwrap_or_default() }); }
    if let Some(v) = l.looks { return Some(Answer::Looks(v)); }
    if let Some(n) = l.saved_look { return Some(Answer::SavedLook(n)); }
    if let Some(p) = l.progress { return Some(Answer::Progress(p, l.total)); }
    if let Some(f) = l.finished { return Some(Answer::Finished(f)); }
    if let Some(e) = l.fatal { return Some(Answer::Fatal(e)); }
    Some(Answer::Error(l.error.unwrap_or_else(|| "Cosmos Photo gave an answer Cosmos Gallery doesn't know.".into())))
}

/// Cosmos Photo without its window. Dropping this closes its input: it finishes what it is saving, then ends.
struct Helper { _child: Child, input: ChildStdin, answers: Receiver<Answer> }

impl Helper {
    fn start(wake: crate::work::Wake) -> Result<Helper, String> {
        let mut child = Command::new(crate::sys::sibling("GalaxyPhoto")).arg("--develop-serve")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("Couldn't start Cosmos Photo: {e}"))?;
        let (Some(input), Some(out)) = (child.stdin.take(), child.stdout.take()) else { return Err("Couldn't talk to Cosmos Photo.".into()) };
        let (tx, answers) = channel();
        std::thread::Builder::new().name("develop".into()).spawn(move || {
            let mut r = BufReader::with_capacity(1 << 16, out);
            while let Some(a) = read_answer(&mut r) { if tx.send(a).is_err() { return; } wake(); }
            drop(tx); // the UI sees that nobody answers any more
            wake();
        }).map_err(|e| e.to_string())?;
        Ok(Helper { _child: child, input, answers })
    }
    fn ask(&mut self, v: serde_json::Value) -> bool { writeln!(self.input, "{v}").and_then(|_| self.input.flush()).is_ok() }
}

/// The Develop window.
pub struct Dialog {
    pub photos: Vec<PathBuf>,
    /// The one in the preview.
    pub pos: usize,
    pub look: Look,
    /// The photo without any look, while the button for it is held.
    pub plain: bool,
    /// Pixels the preview may take.
    pub area: (u32, u32),
    pub tex: Option<ImgTex>,
    /// Photo in `tex`.
    pub shown: Option<usize>,
    /// The photo has edits from Cosmos Photo.
    pub edited: bool,
    pub error: Option<String>,
    /// Name being typed for a new look.
    pub naming: Option<String>,
    /// The Delete button was pressed once.
    pub sure: bool,
    /// What the newest preview (asked for or shown) was made from.
    asked: Option<(usize, Look, (u32, u32))>,
    waiting: Option<u64>,
}

impl Dialog {
    fn wanted(&self) -> (usize, Look, (u32, u32)) {
        (self.pos, if self.plain { original() } else { self.look.clone() }, self.area)
    }
    pub fn busy(&self) -> bool { self.waiting.is_some() }
}

pub fn original() -> Look { Look { name: "Original".into(), own: false, sliders: Sliders::default() } }

/// What the rest of the app has to do after `poll`.
pub enum Event {
    /// New preview pixels for the GPU (BGRA).
    Preview(u32, u32, Vec<u8>),
    Finished(Finished),
    /// One request didn't work, everything goes on.
    Problem(String),
    /// Developing has ended.
    Failed(String),
}

#[derive(Default)]
pub struct Develop {
    helper: Option<Helper>,
    pub looks: Vec<Look>,
    pub dialog: Option<Dialog>,
    /// Photos being saved: (done, all).
    pub saving: Option<(f32, usize)>,
    serial: u64,
}

impl Develop {
    pub fn open(&mut self, photos: Vec<PathBuf>, look: Option<Look>, wake: crate::work::Wake) -> Result<(), String> {
        if photos.is_empty() { return Ok(()); }
        if self.helper.is_none() { self.helper = Some(Helper::start(wake)?); }
        self.ask(json!({ "op": "looks" }));
        self.dialog = Some(Dialog { photos, pos: 0, look: look.unwrap_or_else(original), plain: false, area: (0, 0), tex: None, shown: None, edited: false, error: None, naming: None, sure: false, asked: None, waiting: None });
        Ok(())
    }

    /// A failed request shows up in `poll`: the answers end.
    fn ask(&mut self, v: serde_json::Value) { if let Some(h) = &mut self.helper { h.ask(v); } }

    /// Closes the window; returns its texture, which has to be freed.
    pub fn close(&mut self) -> Option<ImgTex> {
        let t = self.dialog.take().and_then(|d| d.tex);
        if self.saving.is_none() { self.helper = None; }
        t
    }

    pub fn save_look(&mut self, name: &str) {
        let Some(d) = &self.dialog else { return };
        let v = json!({ "op": "save", "name": name, "look": d.look });
        self.ask(v);
    }

    pub fn delete_look(&mut self) {
        let Some(d) = &mut self.dialog else { return };
        if !d.look.own { return; }
        let name = std::mem::replace(&mut d.look, original()).name;
        self.ask(json!({ "op": "delete", "name": name }));
    }

    /// Save every photo with the look as a new JPEG next to it.
    pub fn save_photos(&mut self) {
        let Some(d) = &self.dialog else { return };
        if self.saving.is_some() { return; }
        let v = json!({ "op": "export", "paths": d.photos, "look": d.look, "quality": 0.95 });
        self.saving = Some((0.0, d.photos.len()));
        self.ask(v);
    }

    pub fn cancel(&mut self) { self.ask(json!({ "op": "cancel" })); }

    /// The GPU was reset: the texture is gone, make the preview again.
    pub fn forget_texture(&mut self) { if let Some(d) = &mut self.dialog { d.tex = None; d.shown = None; d.asked = None; } }

    /// Once per frame: ask for a preview when something changed. One at a time, so a dragged slider
    /// always gets the newest values next.
    pub fn refresh(&mut self) {
        let Some(d) = &mut self.dialog else { return };
        if d.waiting.is_some() || d.area.0 == 0 { return; }
        let want = d.wanted();
        if d.asked.as_ref() == Some(&want) { return; }
        self.serial += 1;
        d.waiting = Some(self.serial);
        let v = json!({ "op": "preview", "id": self.serial, "path": d.photos[want.0], "look": want.1, "w": want.2.0, "h": want.2.1 });
        d.asked = Some(want);
        self.ask(v);
    }

    pub fn poll(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        while let Some(h) = &self.helper {
            let a = match h.answers.try_recv() { Ok(a) => a, Err(TryRecvError::Empty) => break, Err(TryRecvError::Disconnected) => {
                self.helper = None;
                let lost = if self.saving.take().is_some() { " Some photos may not have been saved." } else { "" };
                out.push(Event::Failed(format!("Cosmos Photo stopped unexpectedly.{lost}")));
                break;
            } };
            match a {
                Answer::Looks(l) => {
                    if let Some(d) = &mut self.dialog {
                        // the look from last time was deleted
                        if !l.iter().any(|x| x.name == d.look.name && x.own == d.look.own) { d.look = original(); }
                    }
                    self.looks = l;
                }
                Answer::Preview { id, w, h, edited, px } => if let Some(d) = &mut self.dialog {
                    if d.waiting != Some(id) { continue; } // from a window that was closed
                    d.waiting = None;
                    d.shown = d.asked.as_ref().map(|a| a.0);
                    d.edited = edited;
                    d.error = None;
                    out.push(Event::Preview(w, h, px));
                },
                Answer::NoPreview { id, error } => if let Some(d) = &mut self.dialog {
                    if d.waiting != Some(id) { continue; }
                    d.waiting = None;
                    d.shown = d.asked.as_ref().map(|a| a.0);
                    d.error = Some(error);
                },
                Answer::SavedLook(name) => if let Some(d) = &mut self.dialog { d.look.name = name; d.look.own = true; },
                Answer::Progress(p, n) => if self.saving.is_some() { self.saving = Some((p, n)); },
                Answer::Finished(f) => {
                    self.saving = None;
                    if self.dialog.is_none() { self.helper = None; }
                    out.push(Event::Finished(f));
                }
                Answer::Error(e) => out.push(Event::Problem(e)),
                Answer::Fatal(e) => { self.helper = None; self.saving = None; out.push(Event::Failed(e)); }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers() {
        let mut b: Vec<u8> = b"{\"looks\":[{\"name\":\"Film\",\"own\":false,\"sliders\":{\"grain\":0.3}}]}\n{\"preview\":7,\"w\":1,\"h\":2,\"bytes\":8,\"edited\":true}\n".to_vec();
        b.extend([1, 2, 3, 10, 5, 6, 7, 8]); // a pixel may look like a line end
        b.extend(b"{\"failed\":8,\"error\":\"broken\"}\n{\"progress\":1.5,\"total\":3}\n{\"finished\":{\"saved\":[\"a.jpg\"],\"errors\":[],\"notes\":[],\"cancelled\":false}}\n{\"fatal\":\"no GPU\"}\n");
        let mut r = &b[..];
        assert!(matches!(read_answer(&mut r), Some(Answer::Looks(l)) if l[0].sliders.grain == 0.3 && l[0].sliders.exposure == 0.0));
        assert!(matches!(read_answer(&mut r), Some(Answer::Preview { id: 7, w: 1, h: 2, edited: true, px }) if px == [1, 2, 3, 10, 5, 6, 7, 8]));
        assert!(matches!(read_answer(&mut r), Some(Answer::NoPreview { id: 8, error }) if error == "broken"));
        assert!(matches!(read_answer(&mut r), Some(Answer::Progress(p, 3)) if p == 1.5));
        assert!(matches!(read_answer(&mut r), Some(Answer::Finished(f)) if f.saved.len() == 1));
        assert!(matches!(read_answer(&mut r), Some(Answer::Fatal(e)) if e == "no GPU"));
        assert!(read_answer(&mut r).is_none());
        // sizes that don't fit together aren't believed
        assert!(read_answer(&mut &b"{\"preview\":1,\"w\":2,\"h\":2,\"bytes\":99999999999}\n"[..]).is_none());
    }
}
