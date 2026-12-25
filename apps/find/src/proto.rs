//! What goes through the pipe: one JSON object per line, one answer per connection.
//!
//! `{"t":"search","q":"holiday","root":"C:\\Users","hidden":false,"limit":24}` →
//! `{"dirs":["C:\\Users\\…"],"hits":[[0,"Holiday.jpg",0]],"more":false}`; the last number of a hit is 1 for a
//! folder, 2 for hidden, 3 for both. `{"t":"warm"}` brings the lists up to date before the first question,
//! `{"t":"status"}` tells what is there. An `"error"` is one of the codes below.

use serde::{Deserialize, Serialize};

pub const PIPE: &str = r"\\.\pipe\CosmosFind";
/// A request may not be longer than this.
pub const MAX_REQUEST: usize = 16 * 1024;
pub const MAX_HITS: usize = 20_000;

/// The drive or folder isn't in the list (network, USB stick, not NTFS, a link to elsewhere).
pub const NOT_COVERED: &str = "not_covered";
/// The list is being made; only right after switching on, or after a long time without it.
pub const BUILDING: &str = "building";
/// The drive couldn't be read. Tried again every few minutes.
pub const FAILED: &str = "failed";
pub const BAD_REQUEST: &str = "bad_request";

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Request {
    Search {
        q: String,
        #[serde(default)]
        root: Option<String>,
        #[serde(default)]
        hidden: bool,
        #[serde(default = "few")]
        limit: usize,
    },
    Warm,
    Status,
}
fn few() -> usize { 24 }

#[derive(Serialize, Default)]
pub struct Found { pub dirs: Vec<String>, pub hits: Vec<(u32, String, u8)>, pub more: bool }

#[derive(Serialize)]
pub struct Drive { pub drive: String, pub ready: bool, pub failed: bool, pub files: usize, pub memory: usize }

#[derive(Serialize)]
pub struct Status { pub version: &'static str, pub drives: Vec<Drive> }

/// `C:\Users\Mia` → drive `C` and the rest. Only plain paths with a drive letter.
pub fn split_root(root: &str) -> Option<(char, &str)> {
    let b = root.as_bytes();
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' || (b.len() > 2 && b[2] != b'\\' && b[2] != b'/') { return None; }
    let rest = &root[2..];
    if rest.split(['\\', '/']).any(|p| p == "." || p == "..") { return None; }
    Some((b[0].to_ascii_uppercase() as char, rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requests_and_roots() {
        assert!(matches!(serde_json::from_str(r#"{"t":"search","q":"x"}"#), Ok(Request::Search { limit: 24, hidden: false, root: None, .. })));
        assert!(matches!(serde_json::from_str(r#"{"t":"warm"}"#), Ok(Request::Warm)));
        assert!(serde_json::from_str::<Request>(r#"{"t":"delete"}"#).is_err());
        assert_eq!(split_root(r"c:\Users\Mia"), Some(('C', r"\Users\Mia")));
        assert_eq!((split_root("D:"), split_root("D:\\")), (Some(('D', "")), Some(('D', "\\"))));
        for bad in [r"\\server\x", r"\\?\C:\x", "C:x", "", r"C:\a\..\b", "ä:\\"] { assert_eq!(split_root(bad), None, "{bad}"); }
    }
}
