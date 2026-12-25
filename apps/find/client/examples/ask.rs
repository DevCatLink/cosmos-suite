//! ask [--time] <text> [folder|-] [hidden] | --status | --warm | --check: one question, with the time it took.
use galaxy_find_client::*;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t = std::time::Instant::now();
    if a[0] == "--status" { println!("{:?} {:?}", state(), status()); return; }
    if a[0] == "--warm" { println!("{:?} in {:?}", warm(), t.elapsed()); return; }
    if a[0] == "--check" { check(); return; }
    // --time <text>: only the number and the time, no names
    let quiet = a[0] == "--time";
    let a = if quiet { &a[1..] } else { &a[..] };
    let r = search(&Query { text: &a[0], root: a.get(1).filter(|r| *r != "-").map(|r| r.as_ref()), hidden: a.len() > 2, limit: if quiet { MAX_HITS } else { 24 } });
    let took = t.elapsed();
    match r {
        Ok(r) => { for h in r.hits.iter().filter(|_| !quiet) { println!("{}{}", h.path.display(), if h.is_dir() { "\\" } else { "" }); } println!("{} hits, more: {}, {took:?}", r.hits.len(), r.more); }
        Err(e) => println!("{e:?}: {e} ({took:?})"),
    }
}

/// Compares the answers with the real folders and watches one test file. Prints no names, except of
/// Windows' own files that are missing.
fn check() {
    for (folder, end, deep) in [("C:\\Windows\\System32", ".exe", false), ("C:\\Windows\\System32", ".dll", false), ("C:\\Program Files", ".dll", true), ("C:\\Program Files", ".exe", true)] {
        let mut real = std::collections::HashSet::new();
        walk(folder.as_ref(), end, deep, &mut real);
        let q = format!("*{end}");
        let r = match search(&Query { text: &q, root: Some(folder.as_ref()), hidden: false, limit: MAX_HITS }) { Ok(r) => r, Err(e) => { println!("{folder} {q}: {e:?}"); continue } };
        let got: std::collections::HashSet<String> = r.hits.iter().filter(|h| !h.is_dir() && (deep || h.path.parent().is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(folder)))).map(|h| h.path.to_string_lossy().to_lowercase()).collect();
        let missing: Vec<_> = real.difference(&got).collect();
        println!("{folder} {q}: {} real, {} in the list, {} missing, {} too many", real.len(), got.len(), missing.len(), got.difference(&real).count());
        if folder.starts_with("C:\\Windows") { for m in missing.iter().take(5) { println!("  missing: {m}"); } }
    }
    let dir = std::env::temp_dir().join("cosmos-find-test");
    let _ = std::fs::create_dir_all(dir.join("sub"));
    let see = |what: &str, want: Option<&std::path::Path>| {
        let t = std::time::Instant::now();
        // the temp folder is inside a hidden one
        let r = search(&Query { text: "zzcosmosfindtest", root: None, hidden: true, limit: 24 });
        let took = t.elapsed();
        let ok = r.as_ref().is_ok_and(|r| r.hits.iter().map(|h| h.path.file_name()).eq(want.iter().map(|w| w.file_name())) && r.hits.iter().all(|h| h.path.parent().and_then(|p| p.file_name()) == want.and_then(|w| w.parent()?.file_name())));
        println!("{what}: {} ({took:?})", if ok { "right" } else { "WRONG" });
    };
    let (a, b, c, d) = (dir.join("zzcosmosfindtest1.txt"), dir.join("zzcosmosfindtest2.txt"), dir.join("sub").join("zzcosmosfindtest2.txt"), dir.join("zzcosmosfindtest3.txt"));
    let _ = std::fs::write(&a, "x"); see("new file", Some(&a));
    let _ = std::fs::rename(&a, &b); see("renamed", Some(&b));
    let _ = std::fs::rename(&b, &c); see("moved", Some(&c));
    let linked = std::fs::hard_link(&c, &d).is_ok();
    let n = search(&Query { text: "zzcosmosfindtest", root: None, hidden: true, limit: 24 }).map_or(0, |r| r.hits.len());
    println!("second name: {} (link made: {linked})", if n == 2 { "right" } else { "WRONG" });
    let _ = std::fs::remove_file(&d); see("second name deleted", Some(&c));
    let _ = std::fs::remove_file(&c); see("deleted", None);
    let _ = std::fs::remove_dir(dir.join("sub"));
    let _ = std::fs::remove_dir(&dir);
}

#[cfg(windows)]
fn walk(dir: &std::path::Path, end: &str, deep: bool, out: &mut std::collections::HashSet<String>) {
    use std::os::windows::fs::MetadataExt;
    const LEFT_OUT: [&str; 10] = ["$recycle.bin", "system volume information", "winsxs", "$windows.~bt", "$windows.~ws", "$sysreset", "config.msi", "node_modules", ".git", "__pycache__"];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        if m.file_attributes() & 6 != 0 { continue; }
        let name = e.file_name().to_string_lossy().to_lowercase();
        if m.is_dir() { if deep && m.file_attributes() & 0x400 == 0 && !LEFT_OUT.contains(&name.as_str()) { walk(&e.path(), end, deep, out); } }
        else if name.ends_with(end) { out.insert(e.path().to_string_lossy().to_lowercase()); }
    }
}
#[cfg(not(windows))]
fn walk(_: &std::path::Path, _: &str, _: bool, _: &mut std::collections::HashSet<String>) {}
