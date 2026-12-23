//! Renaming several files at once. `plan` works out the new names and what is wrong with them
//! (pure, runs while the user types); `rename_all` does it: never over another file, names can be
//! swapped among the files, and when one of them fails everything goes back to how it was.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};

/// One selected item: its folder, name and extension with the dot ("" for folders).
pub struct Item { pub dir: PathBuf, pub name: String, pub ext: String }

impl Item {
    fn stem(&self) -> &str { self.name.strip_suffix(self.ext.as_str()).unwrap_or(&self.name) }
    pub fn path(&self) -> PathBuf { self.dir.join(&self.name) }
}

#[derive(Clone, PartialEq)]
pub enum Rule {
    /// "Holiday 01", "Holiday 02" … The first number as typed: "001" stands for three digits.
    Number { name: String, first: String },
    Replace { find: String, with: String, case: bool },
}

pub struct Row { pub new: String, pub problem: Option<String> }

/// New names for `items`. `there`: lower-case names already in a folder, as far as they are known.
/// Extensions stay as they are.
pub fn plan(items: &[Item], rule: &Rule, there: &HashSet<String>) -> Vec<Row> {
    let mut rows: Vec<Row> = match rule {
        Rule::Number { name, first } => {
            // (the box takes nine digits)
            let from = first.trim().parse::<u32>().unwrap_or(1) as u64;
            let width = first.trim().len().max((from + items.len() as u64).saturating_sub(1).to_string().len());
            let name = name.trim();
            items.iter().zip(from..).map(|(it, n)| {
                let gap = if name.is_empty() { "" } else { " " };
                Row { new: format!("{name}{gap}{n:0width$}{}", it.ext), problem: None }
            }).collect()
        }
        Rule::Replace { find, with, case } => items.iter().map(|it| {
            let stem = replace(it.stem(), find, with, *case);
            // (a name without the text stays exactly as it is)
            let stem = if stem == it.stem() { stem } else if it.ext.is_empty() { stem.trim_start().trim_end_matches([' ', '.']).to_string() } else { stem.trim().to_string() };
            Row { problem: stem.is_empty().then(|| "Nothing would be left of this name.".into()), new: format!("{stem}{}", it.ext) }
        }).collect(),
    };
    // whose name is it afterwards, and who gives up a name that is taken now
    let key = |it: &Item, name: &str| (it.dir.clone(), name.to_lowercase());
    let mut after: HashMap<(PathBuf, String), u32> = HashMap::new();
    for (it, r) in items.iter().zip(&rows) { *after.entry(key(it, &r.new)).or_default() += 1; }
    let ours: HashSet<(PathBuf, String)> = items.iter().map(|it| key(it, &it.name)).collect();
    for (it, r) in items.iter().zip(&mut rows) {
        if r.new == it.name || r.problem.is_some() { continue; }
        let k = key(it, &r.new);
        r.problem = if let Err(e) = super::check_name(&r.new) { Some(e) }
            else if r.new.encode_utf16().count() > 255 { Some("This name is too long.".into()) }
            else if after[&k] > 1 { Some("Two items would get this name.".into()) }
            else if there.contains(&k.1) && !ours.contains(&k) { Some("There is already an item with this name.".into()) }
            else { None };
    }
    rows
}

/// Every `find` in `s` → `with`. Without `case`, "IMG" also finds "img".
fn replace(s: &str, find: &str, with: &str, case: bool) -> String {
    if find.is_empty() { return s.into(); }
    if case { return s.replace(find, with); }
    let want: Vec<char> = find.chars().flat_map(char::to_lowercase).collect();
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    'next: while let Some(c) = rest.chars().next() {
        let mut n = 0;
        for (i, ch) in rest.char_indices() {
            for l in ch.to_lowercase() {
                if want.get(n) != Some(&l) { out.push(c); rest = &rest[c.len_utf8()..]; continue 'next; }
                n += 1;
            }
            if n == want.len() { out.push_str(with); rest = &rest[i + ch.len_utf8()..]; continue 'next; }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn lower(p: &Path) -> String { p.to_string_lossy().to_lowercase() }

/// Fails if something is already there (std's rename would replace it).
fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    unsafe { MoveFileExW(&super::long_path(from), &super::long_path(to), MOVE_FILE_FLAGS(0)) }.map_err(|e| {
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match e.code().0 as u32 & 0xFFFF {
            2 | 3 => format!("\"{}\" isn't there any more.", name(from)),
            5 => format!("Windows doesn't allow \"{}\" to be renamed.", name(from)),
            32 | 33 => format!("\"{}\" is open in another program.", name(from)),
            80 | 183 => format!("there is already an item called \"{}\".", name(to)),
            _ => format!("\"{}\": {}", name(from), e.message()),
        }
    })
}

/// Rename every pair (from → to, each inside its own folder), all or nothing.
pub fn rename_all(pairs: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let mut did: Vec<(PathBuf, PathBuf)> = Vec::new();
    let r = steps(pairs, &mut did);
    let Err(e) = r else { return Ok(()) };
    let stuck = did.iter().rev().filter(|(from, to)| move_file(to, from).is_err()).count();
    Err(match stuck {
        0 => format!("{e} All names are as they were."),
        n => format!("{e} {n} item{} couldn't get the old name back.", if n == 1 { "" } else { "s" }),
    })
}

fn steps(pairs: &[(PathBuf, PathBuf)], did: &mut Vec<(PathBuf, PathBuf)>) -> Result<(), String> {
    // where each one is now; a name still in use by another one of them has to be freed first
    let mut at: Vec<PathBuf> = pairs.iter().map(|p| p.0.clone()).collect();
    let mut holder: HashMap<String, usize> = pairs.iter().enumerate().map(|(i, p)| (lower(&p.0), i)).collect();
    let mut open = vec![true; pairs.len()];
    let mut go = |from: &Path, to: &Path| move_file(from, to).map(|()| did.push((from.to_path_buf(), to.to_path_buf())));
    for first in 0..pairs.len() {
        let mut chain = vec![first];
        let mut waiting: HashSet<usize> = HashSet::from([first]);
        while let Some(&i) = chain.last() {
            if !open[i] { chain.pop(); continue; }
            let to = &pairs[i].1;
            match holder.get(&lower(to)).copied().filter(|&j| j != i && open[j]) {
                // a circle (a → b → a): this one steps aside for a moment
                Some(j) if waiting.contains(&j) => {
                    let aside = super::unique_name(at[j].parent().unwrap_or(Path::new("")), &format!("~renaming-{}-{j}.tmp", std::process::id()));
                    go(&at[j], &aside)?;
                    holder.remove(&lower(&at[j]));
                    at[j] = aside;
                }
                Some(j) => { chain.push(j); waiting.insert(j); }
                None => {
                    if at[i] != *to { go(&at[i], to)?; }
                    holder.remove(&lower(&at[i]));
                    open[i] = false;
                    chain.pop();
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<Item> {
        names.iter().map(|n| {
            let ext = match n.rfind('.') { Some(i) if i > 0 => &n[i..], _ => "" };
            Item { dir: PathBuf::from(r"C:\x"), name: n.to_string(), ext: ext.into() }
        }).collect()
    }
    fn number(name: &str, first: &str) -> Rule { Rule::Number { name: name.into(), first: first.into() } }
    fn swap(find: &str, with: &str, case: bool) -> Rule { Rule::Replace { find: find.into(), with: with.into(), case } }
    fn news(names: &[&str], rule: &Rule) -> Vec<String> { plan(&items(names), rule, &HashSet::new()).into_iter().map(|r| r.new).collect() }
    fn bad(names: &[&str], rule: &Rule, there: &[&str]) -> Vec<bool> {
        plan(&items(names), rule, &there.iter().map(|s| s.to_string()).collect()).iter().map(|r| r.problem.is_some()).collect()
    }

    #[test]
    fn new_names() {
        assert_eq!(news(&["a.JPG", "b.png", "dir"], &number("Holiday", "1")), ["Holiday 1.JPG", "Holiday 2.png", "Holiday 3"]);
        assert_eq!(news(&["a.jpg", "b.jpg"], &number(" Trip ", "009")), ["Trip 009.jpg", "Trip 010.jpg"]);
        assert_eq!(news(&["a", "b"], &number("x", "9")), ["x 09", "x 10"]);
        assert_eq!(news(&["a.txt"], &number("", "")), ["1.txt"]);
        assert_eq!(news(&["a"], &number("x", "999999999")), ["x 999999999"]);
        assert_eq!(news(&["IMG_1.img", "img_IMG.jpg", "Größe.txt"], &swap("img", "Foto", false)), ["Foto_1.img", "Foto_Foto.jpg", "Größe.txt"]);
        assert_eq!(news(&["IMG_1.jpg", "img.jpg"], &swap("img", "Foto", true)), ["IMG_1.jpg", "Foto.jpg"]);
        assert_eq!(news(&["GRÖSSE 1.txt"], &swap("größe", "x", false)), ["GRÖSSE 1.txt"]);
        assert_eq!(news(&["ÄÖ İx.txt"], &swap("äö", "-", false)), ["- İx.txt"]);
        assert_eq!(news(&["aab.txt"], &swap("ab", "", false)), ["a.txt"]);
        assert_eq!(news(&[" keep .txt"], &swap("zz", "", false)), [" keep .txt"]);
    }

    #[test]
    fn clashes() {
        assert_eq!(bad(&["a1.txt", "a2.txt"], &swap("1", "2", false), &["a1.txt", "a2.txt"]), [true, false]);
        assert_eq!(bad(&["a.txt", "b.txt"], &number("x", "1"), &["a.txt", "b.txt", "x 2.txt"]), [false, true]);
        // a name that one of them gives up is free
        assert_eq!(bad(&["x 2.txt", "x 1.txt"], &number("X", "1"), &["x 1.txt", "x 2.txt"]), [false, false]);
        assert_eq!(bad(&["ab.txt", "b.txt"], &swap("b", "", false), &[]), [false, true]);
        assert_eq!(bad(&["ab", "b"], &swap("b", "?", false), &[]), [true, true]);
    }

    #[test]
    fn rename_on_disk() {
        let d = std::env::temp_dir().join(format!("galaxy-files-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap_or_default();
        let set = |v: &[(&str, &str)]| -> Vec<(PathBuf, PathBuf)> { v.iter().map(|(a, b)| (d.join(a), d.join(b))).collect() };
        for n in ["1", "2", "3", "4", "keep"] { std::fs::write(d.join(n), n).unwrap(); }
        // a chain, a circle and a change of case
        std::fs::write(d.join("case.txt"), "case").unwrap();
        let p = set(&[("1", "2"), ("2", "3"), ("3", "1"), ("4", "5"), ("case.txt", "CASE.txt")]);
        rename_all(&p).unwrap();
        assert_eq!([read("2"), read("3"), read("1"), read("5"), read("CASE.txt")], ["1", "2", "3", "4", "case"]);
        println!("case changed: {}", std::fs::read_dir(&d).unwrap().flatten().any(|e| e.file_name() == "CASE.txt"));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 6);
        // back again
        let back: Vec<_> = p.iter().map(|(a, b)| (b.clone(), a.clone())).collect();
        rename_all(&back).unwrap();
        assert_eq!([read("1"), read("2"), read("3"), read("4")], ["1", "2", "3", "4"]);
        // the last one is taken: nothing changes, nothing is lost
        let e = rename_all(&set(&[("1", "2"), ("2", "1"), ("3", "x"), ("4", "keep")])).unwrap_err();
        assert!(e.contains("keep") && e.contains("as they were"), "{e}");
        assert_eq!([read("1"), read("2"), read("3"), read("4"), read("keep")], ["1", "2", "3", "4", "keep"]);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 6);
        // many, each into the next one's name
        let many: Vec<_> = (0..3000).map(|i| (d.join(format!("m{i}")), d.join(format!("m{}", i + 1)))).collect();
        for (i, p) in many.iter().enumerate() { std::fs::write(&p.0, i.to_string()).unwrap(); }
        rename_all(&many).unwrap();
        assert_eq!([read("m1"), read("m3000"), read("m0")], ["0", "2999", ""]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
