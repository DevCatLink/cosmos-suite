//! Writes documents on a thread of its own, one after the other, so saving never stops the typing.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use cosmos_notes_core::{Doc, docx, file, text};

use crate::editor::Format;

pub struct Job { pub key: u64, pub rev: u64, pub doc: Doc, pub format: Format, pub path: PathBuf, pub preview: Option<Vec<u8>>, pub word: docx::Export }

pub struct Done { pub key: u64, pub rev: u64, pub path: PathBuf, pub result: Result<(), String> }

pub struct Saver { jobs: Option<Sender<Job>>, done: Receiver<Done>, thread: Option<JoinHandle<()>>, pub waiting: usize }

pub fn write(j: &Job) -> Result<(), String> {
    let bytes = match j.format {
        Format::Note => file::write(&j.doc, j.preview.as_deref())?,
        Format::Word => docx::write(&j.doc, &j.word)?,
        Format::Plain => text::to_plain(&j.doc).replace('\n', "\r\n").into_bytes(),
        Format::Markdown => text::to_markdown(&j.doc).into_bytes(),
    };
    if let Some(d) = j.path.parent() { let _ = std::fs::create_dir_all(d); }
    file::save(&j.path, &bytes)
}

impl Saver {
    pub fn new(ctx: &egui::Context) -> Saver {
        let (jobs, rx) = channel::<Job>();
        let (tx, done) = channel();
        let ctx = ctx.clone();
        let thread = std::thread::Builder::new().name("save".into()).spawn(move || {
            while let Ok(j) = rx.recv() {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write(&j))).unwrap_or_else(|_| Err("The file couldn't be written.".into()));
                let _ = tx.send(Done { key: j.key, rev: j.rev, path: j.path, result });
                ctx.request_repaint();
            }
        }).ok();
        Saver { jobs: Some(jobs), done, thread, waiting: 0 }
    }
    pub fn send(&mut self, j: Job) { if self.jobs.as_ref().is_some_and(|s| s.send(j).is_ok()) { self.waiting += 1; } }
    pub fn poll(&mut self) -> Vec<Done> { let v: Vec<Done> = self.done.try_iter().collect(); self.waiting -= v.len().min(self.waiting); v }
    /// Wait until everything is written (before closing).
    pub fn finish(&mut self) -> Vec<Done> { self.jobs = None; if let Some(t) = self.thread.take() { let _ = t.join(); } self.poll() }
}
