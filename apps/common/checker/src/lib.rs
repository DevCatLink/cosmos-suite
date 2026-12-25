//! Cosmos Write's checking engine, for Write itself and for other apps. The engine (rules and
//! dictionaries for English and German) runs as `GalaxyWrite.exe --engine`: a process of its own gives
//! all the memory back when it ends, and a rule that crashes can't take the app with it.
//! Questions and answers are JSON, one line each, on its stdin and stdout.

use serde::{Deserialize, Serialize};

#[cfg(windows)] mod host;
#[cfg(windows)] mod settings;
#[cfg(windows)] pub use host::Host;
#[cfg(windows)] pub use settings::{add_word, changed, options, write_exe, write_running};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Kind { Spelling, Grammar, Comma, Capital }

/// One mistake. `start`/`len` count characters (Unicode scalars) in the checked text.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Issue {
    pub start: usize,
    pub len: usize,
    pub kind: Kind,
    pub message: String,
    pub fixes: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub english: bool,
    pub german: bool,
    /// Leave small letters and missing commas alone (chat style).
    pub casual: bool,
    /// Personal dictionary.
    pub words: Vec<String>,
}
impl Default for Options {
    fn default() -> Self { Options { english: true, german: true, casual: false, words: vec![] } }
}

/// What is sent to the engine; it answers with a list of [`Issue`].
#[derive(Serialize, Deserialize)]
pub struct Ask { pub text: String, pub options: Options }

/// Loading the rules and checking the first text takes seconds on a slow PC; longer is a hang.
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
