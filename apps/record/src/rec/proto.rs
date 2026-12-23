//! Messages between the controls and the engine process (one JSON object per line).
//!
//! controls → engine: `arm{spec}` (first), `go`, `stop`, `pause{on}`, `lock{on}`, `fps{v}`,
//! `mic{on}`, `cam{on}`, `cam_pos{x,y}`, `save_replay`.
//! engine → controls: `armed{notes}`, `failed{msg}`, `finished{path,secs,bytes,note,thumb}`,
//! `cancelled`, `replay_saved{path|error,thumb}`, `preview{handle}`, `preview_frame`,
//! `notice{msg}`, `tick{elapsed,fps,stats}` (1/s). Thumbnails travel as a raw BGRA file
//! (`%LOCALAPPDATA%\GalaxyStudio\Record\thumb-<pid>-<n>.bgra`) that the receiver reads and deletes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::{Event, Shared, Spec, Stats};
use crate::imaging::Bgra;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToEngine {
    Arm { spec: Spec },
    Go,
    Stop,
    Pause { on: bool },
    Lock { on: bool },
    Fps { v: u32 },
    Mic { on: bool },
    Cam { on: bool },
    CamPos { x: f32, y: f32 },
    SaveReplay,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Thumb { pub path: PathBuf, pub w: u32, pub h: u32 }

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum FromEngine {
    Armed { notes: Vec<String> },
    Failed { msg: String },
    Finished { path: PathBuf, secs: f64, bytes: u64, note: Option<String>, thumb: Option<Thumb> },
    Cancelled,
    ReplaySaved { path: Option<PathBuf>, error: Option<String>, thumb: Option<Thumb> },
    Preview { handle: i64 },
    PreviewFrame,
    Notice { msg: String },
    Tick { elapsed: f64, fps: u32, stats: Stats },
}

/// Engine side: a command from the controls.
pub fn apply(sh: &Shared, c: ToEngine) {
    let set = |a: &std::sync::atomic::AtomicBool, v: bool| a.store(v, Ordering::SeqCst);
    match c {
        ToEngine::Arm { .. } => {}
        ToEngine::Go => set(&sh.go, true),
        ToEngine::Stop => set(&sh.stop, true),
        ToEngine::Pause { on } => set(&sh.user_pause, on),
        ToEngine::Lock { on } => set(&sh.lock_pause, on),
        ToEngine::Fps { v } => sh.fps_cap.store(v.max(1), Ordering::SeqCst),
        ToEngine::Mic { on } => set(&sh.mic_on, on),
        ToEngine::Cam { on } => set(&sh.cam_on, on),
        ToEngine::CamPos { x, y } => *sh.cam_pos.lock().unwrap() = (x, y),
        ToEngine::SaveReplay => set(&sh.save_replay, true),
    }
    sh.poke();
}

fn thumb_file(img: Option<Bgra>) -> Option<Thumb> {
    static N: AtomicU32 = AtomicU32::new(0);
    let img = img?;
    let dir = crate::config::dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("thumb-{}-{}.bgra", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&path, &img.px).ok()?;
    Some(Thumb { path, w: img.w, h: img.h })
}

/// Engine side: an event as one line.
pub fn encode(e: Event) -> String {
    let m = match e {
        Event::Armed { notes } => FromEngine::Armed { notes },
        Event::Failed(msg) => FromEngine::Failed { msg },
        Event::Finished { path, thumb, secs, bytes, note } => FromEngine::Finished { path, secs, bytes, note, thumb: thumb_file(thumb) },
        Event::Cancelled => FromEngine::Cancelled,
        Event::ReplaySaved { result, thumb } => match result {
            Ok(p) => FromEngine::ReplaySaved { path: Some(p), error: None, thumb: thumb_file(thumb) },
            Err(e) => FromEngine::ReplaySaved { path: None, error: Some(e), thumb: None },
        },
        Event::Preview(h) => FromEngine::Preview { handle: h as i64 },
        Event::PreviewFrame => FromEngine::PreviewFrame,
        Event::Notice(msg) => FromEngine::Notice { msg },
        Event::Tick { elapsed, fps, stats } => FromEngine::Tick { elapsed, fps, stats },
        Event::Crashed { .. } => FromEngine::Cancelled,
    };
    serde_json::to_string(&m).unwrap_or_default()
}

fn read_thumb(t: Option<Thumb>) -> Option<Bgra> {
    let t = t?;
    let px = std::fs::read(&t.path).ok();
    let _ = std::fs::remove_file(&t.path);
    let px = px?;
    (px.len() == (t.w * t.h * 4) as usize).then_some(Bgra { w: t.w, h: t.h, px })
}

/// Client side: a line from the engine.
pub fn decode(line: &str) -> Option<Event> {
    Some(match serde_json::from_str::<FromEngine>(line).ok()? {
        FromEngine::Armed { notes } => Event::Armed { notes },
        FromEngine::Failed { msg } => Event::Failed(msg),
        FromEngine::Finished { path, secs, bytes, note, thumb } => Event::Finished { path, thumb: read_thumb(thumb), secs, bytes, note },
        FromEngine::Cancelled => Event::Cancelled,
        FromEngine::ReplaySaved { path, error, thumb } => Event::ReplaySaved {
            result: path.ok_or_else(|| error.unwrap_or_else(|| "Could not save the replay.".into())), thumb: read_thumb(thumb),
        },
        FromEngine::Preview { handle } => Event::Preview(handle as isize),
        FromEngine::PreviewFrame => Event::PreviewFrame,
        FromEngine::Notice { msg } => Event::Notice(msg),
        FromEngine::Tick { elapsed, fps, stats } => Event::Tick { elapsed, fps, stats },
    })
}
