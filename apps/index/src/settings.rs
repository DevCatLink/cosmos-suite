//! `settings.json` in the Index folder. Cosmos Settings may edit it; every field has a default, so
//! a missing or partial file is fine. Re-read at the start of every indexing pass.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Inference backend for the image encoder: "auto" (fastest measured by `--bench`),
    /// "candle-cpu", "ort-cpu", "ort-cpu-int8", "ort-dml", "ort-qnn", "snpe-dsp", "snpe-aip", "snpe-gpu", "snpe-cpu".
    pub backend: String,
    /// Share of wall time the indexer may compute (the rest it sleeps so the laptop stays cool).
    pub duty_cycle: f32,
    /// CPU threads for inference; 0 = auto: what `--bench` measured on this processor, else half the logical
    /// cores (8 on the desktop's 8 cores with 16 threads), or the fast ones if there are two kinds; at most 8.
    pub threads: usize,
    /// Minutes without keyboard/mouse/touch input before indexing starts.
    pub idle_minutes: f32,
    /// Never index on battery; also stop when the battery is below this (if unplugged mid-pass).
    pub min_battery: u8,
    /// Folders searched for PDFs and documents (empty = Documents, Downloads, Desktop).
    pub doc_folders: Vec<PathBuf>,
    /// Documents on all fixed drives stay in the index and are looked for once a day (`--index-all start`
    /// turns it on). Off = only `doc_folders`; what was found elsewhere is forgotten.
    pub all_drives: bool,
    /// Text recognition in photos: "auto" (screenshots + photos CLIP thinks contain text), "all", "off".
    pub ocr: String,
    /// LLM for abstractive summaries: "auto" (from bench: 1.5B if ≥ 5 tok/s, else 0.5B), "small", "base", "off".
    pub llm: String,
    /// Write LLM summaries for new PDFs while indexing (AC + idle only).
    pub llm_while_indexing: bool,
    /// Also index .txt, .md and .docx.
    pub index_text_files: bool,
    /// Download models even on a metered connection (phone hotspot).
    pub allow_metered: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            backend: "auto".into(),
            duty_cycle: 0.5,
            threads: 0,
            idle_minutes: 2.0,
            min_battery: 30,
            doc_folders: Vec::new(),
            all_drives: false,
            ocr: "auto".into(),
            llm: "auto".into(),
            llm_while_indexing: true,
            index_text_files: true,
            allow_metered: false,
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read(crate::paths::settings_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).map(|v| Self::from_json(&v)).unwrap_or_default()
    }

    /// One key at a time: a value this version doesn't understand costs only that setting, not all of them.
    fn from_json(v: &Value) -> Settings {
        let mut s = Settings::default();
        for (k, val) in v.as_object().into_iter().flatten() { if let Ok(n) = s.with(k, val) { s = n; } }
        s
    }

    fn with(&self, key: &str, val: &Value) -> Result<Settings, String> {
        let mut v = serde_json::to_value(self).map_err(|e| e.to_string())?;
        let slot = v.get_mut(key).ok_or_else(|| format!("unknown setting: {key}"))?;
        *slot = if key == "threads" && val == "auto" { 0.into() } else { val.clone() };
        serde_json::from_value(v).map_err(|e| format!("bad setting {key}: {e}"))
    }

    /// Change keys in settings.json by the suite's rules (SUITE.md "Settings change contract"): read
    /// again right before writing, touch only these keys, write + rename, then tell the other apps.
    pub fn change(changes: &[(&str, Value)]) -> Result<Settings, String> {
        crate::paths::ensure();
        let p = crate::paths::settings_file();
        let mut file = match std::fs::read(&p) {
            Ok(b) => serde_json::from_slice::<Value>(&b).ok().filter(Value::is_object)
                .ok_or_else(|| format!("{} is damaged, so nothing was changed.", p.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
            Err(e) => return Err(e.to_string()),
        };
        let mut s = Self::from_json(&file);
        for (k, val) in changes { s = s.with(k, val)?; }
        let new = serde_json::to_value(&s).map_err(|e| e.to_string())?;
        for (k, _) in changes { file[*k] = new[*k].clone(); }
        crate::sys::write_atomic(&p, serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| e.to_string())?;
        crate::sys::settings_changed();
        Ok(s)
    }

    pub fn doc_folders(&self) -> Vec<PathBuf> {
        if self.doc_folders.is_empty() { crate::paths::default_doc_folders() } else {
            // "D:/Uni" → "D:\Uni": the other apps and Windows' own file functions use backslashes
            self.doc_folders.iter().map(|p| PathBuf::from(p.to_string_lossy().replace('/', "\\"))).collect()
        }
    }

    pub fn duty(&self) -> f32 { self.duty_cycle.clamp(0.05, 1.0) }
    pub fn threads(&self) -> usize {
        if self.threads == 0 { crate::bench::best_threads("best_threads").unwrap_or_else(default_threads) } else { self.threads.clamp(1, 16) }
    }
    /// For the worker: in efficiency mode Windows uses the cores differently, so another number can be best.
    pub fn worker_threads(&self) -> usize {
        crate::bench::best_threads("best_threads_background").filter(|_| self.threads == 0).unwrap_or_else(|| self.threads())
    }
}

pub fn default_threads() -> usize {
    let d = galaxy_device_info::device();
    let n = if d.mixed_cores() { d.fast_cores() } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) / 2 };
    n.clamp(1, 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_bad_value_keeps_the_others() {
        let s = Settings::from_json(&json!({ "threads": "auto", "ocr": "off", "idle_minutes": "soon", "doc_folders": ["D:\\Uni"], "future": 1 }));
        assert_eq!((s.threads, s.ocr.as_str(), s.idle_minutes, s.doc_folders.len()), (0, "off", 2.0, 1));
        assert!(s.with("thread", &json!(4)).is_err());
        assert_eq!(s.with("threads", &json!(6)).unwrap().threads, 6);
    }
}
