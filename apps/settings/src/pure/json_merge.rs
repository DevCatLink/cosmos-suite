//! Editing another app's settings file without fighting it (SUITE.md "Settings change contract"):
//! the file is read fresh right before the write, only the given keys change, and every other key
//! (including ones this version of Cosmos Settings doesn't know) stays exactly as it was.

use serde_json::{Map, Value};

/// One edit: the key path (`["wallpaper", "mode"]`) and the new value (`None` removes the key).
pub type Edit = (Vec<String>, Option<Value>);

/// The value at `path`, if every step exists.
pub fn get_path<'a>(root: &'a Value, path: &[String]) -> Option<&'a Value> {
    let mut cur = root;
    for k in path { cur = cur.as_object()?.get(k)?; }
    Some(cur)
}

/// Set or remove the value at `path`, creating objects on the way (a non-object in the way is
/// replaced by an object only when setting). Everything else in `root` is kept.
pub fn set_path(root: &mut Value, path: &[String], v: Option<Value>) {
    let Some((last, parents)) = path.split_last() else { if let Some(v) = v { *root = v; } return };
    if !root.is_object() {
        if v.is_none() { return; }
        *root = Value::Object(Map::new());
    }
    let mut cur = root;
    for k in parents {
        let obj = cur.as_object_mut().unwrap();
        if v.is_none() && !obj.get(k).is_some_and(Value::is_object) { return; }
        let next = obj.entry(k.clone()).or_insert_with(|| Value::Object(Map::new()));
        if !next.is_object() { *next = Value::Object(Map::new()); }
        cur = next;
    }
    let obj = cur.as_object_mut().unwrap();
    match v { Some(v) => { obj.insert(last.clone(), v); } None => { obj.remove(last); } }
}

/// Apply `edits` to a file's current bytes (`None` = no file yet) and return the new file.
/// A file that exists but isn't a JSON object is never overwritten (Err), so a half-written or
/// damaged file can't be replaced by defaults.
pub fn merge_bytes(current: Option<&[u8]>, edits: &[Edit]) -> Result<Vec<u8>, String> {
    let mut root = match current {
        None => Value::Object(Map::new()),
        Some(b) if b.iter().all(u8::is_ascii_whitespace) => Value::Object(Map::new()),
        Some(b) => match serde_json::from_slice::<Value>(b) {
            Ok(v) if v.is_object() => v,
            Ok(_) => return Err("the settings file isn't a JSON object".into()),
            Err(e) => return Err(format!("the settings file can't be read ({e})")),
        },
    };
    for (p, v) in edits { set_path(&mut root, p, v.clone()); }
    serde_json::to_vec_pretty(&root).map_err(|e| e.to_string())
}

/// `"a.b"` → `["a", "b"]` (keys never contain dots in the Cosmos files).
pub fn path(dotted: &str) -> Vec<String> { dotted.split('.').map(str::to_string).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_unknown_keys() {
        let file = br#"{"align":"Center","future_key":{"x":1},"pins":[{"name":"Edge"}],"size":48}"#;
        let out = merge_bytes(Some(file), &[(path("size"), Some(json!(56)))]).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["size"], 56);
        assert_eq!(v["future_key"], json!({"x": 1}));
        assert_eq!(v["pins"][0]["name"], "Edge");
        assert_eq!(v["align"], "Center");
    }

    #[test]
    fn nested_set_and_remove() {
        let mut v = json!({"wallpaper": {"mode": "Windows", "video": "a.mp4"}, "other": true});
        set_path(&mut v, &path("wallpaper.mode"), Some(json!("Video")));
        assert_eq!(v["wallpaper"]["mode"], "Video");
        assert_eq!(v["wallpaper"]["video"], "a.mp4");
        set_path(&mut v, &path("wallpaper.video"), None);
        assert!(v["wallpaper"].get("video").is_none());
        set_path(&mut v, &path("weather.fahrenheit"), Some(json!(true)));
        assert_eq!(v["weather"]["fahrenheit"], true);
        // removing below a missing parent changes nothing
        set_path(&mut v, &path("nope.deeper"), None);
        assert!(v.get("nope").is_none());
        assert_eq!(v["other"], true);
    }

    #[test]
    fn absent_file_starts_empty_and_bad_file_is_refused() {
        let out = merge_bytes(None, &[(path("glass_tint"), Some(json!(0.4)))]).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&out).unwrap(), json!({"glass_tint": 0.4}));
        assert!(merge_bytes(Some(b"{\"size\": 4"), &[(path("size"), Some(json!(1)))]).is_err());
        assert!(merge_bytes(Some(b"[1,2]"), &[(path("size"), Some(json!(1)))]).is_err());
        assert!(merge_bytes(Some(b"  \n"), &[(path("a"), Some(json!(1)))]).is_ok());
    }

    #[test]
    fn get_path_reads_nested() {
        let v = json!({"a": {"b": 3}});
        assert_eq!(get_path(&v, &path("a.b")), Some(&json!(3)));
        assert_eq!(get_path(&v, &path("a.c")), None);
        assert_eq!(get_path(&v, &path("x.y")), None);
    }

    #[test]
    fn undo_round_trip_restores_absence() {
        // record prev (absent), set, then put prev back: the key is gone again
        let orig = br#"{"keep": 1}"#.to_vec();
        let p = path("cc_hidden");
        let prev = get_path(&serde_json::from_slice(&orig).unwrap(), &p).cloned();
        let changed = merge_bytes(Some(&orig), &[(p.clone(), Some(json!(["dnd"])))]).unwrap();
        let back = merge_bytes(Some(&changed), &[(p, prev)]).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&back).unwrap(), json!({"keep": 1}));
    }
}
