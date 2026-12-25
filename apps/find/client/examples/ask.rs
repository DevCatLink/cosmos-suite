//! ask [--time] <text> [folder|-] [hidden] | --status | --warm: one question, with the time it took.
use galaxy_find_client::*;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t = std::time::Instant::now();
    if a[0] == "--status" { println!("{:?} {:?}", state(), status()); return; }
    if a[0] == "--warm" { println!("{:?} in {:?}", warm(), t.elapsed()); return; }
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
