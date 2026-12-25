//! Spelling with Windows' own dictionaries, on this PC only. A paragraph is checked in each language the
//! user has; the one with the fewest mistakes is taken for its language.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use cosmos_notes_core::Para;
use windows::Win32::Globalization::*;
use windows::Win32::System::Com::*;
use windows::core::HSTRING;

type Key = usize;
type Wrong = Vec<Range<usize>>;

pub struct Spell { ask: Sender<Arc<Para>>, got: Receiver<(Arc<Para>, Wrong)>, /** Kept with the paragraph, so its address stays its own. */ known: HashMap<Key, (Arc<Para>, Wrong)>, asked: HashMap<Key, Arc<Para>>, checkers: Option<Vec<ISpellChecker>>, pub rev: u64 }

fn checkers() -> Vec<ISpellChecker> {
    unsafe {
        let Ok(f): windows::core::Result<ISpellCheckerFactory> = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) else { return Vec::new() };
        let mut b = [0u16; 85];
        let n = GetUserDefaultLocaleName(&mut b).max(1) as usize - 1;
        let mut tags = vec![String::from_utf16_lossy(&b[..n])];
        for t in ["de-DE", "en-US"] { if !tags.iter().any(|x| x.get(..2) == t.get(..2)) { tags.push(t.into()); } }
        tags.iter().filter_map(|t| { let t = HSTRING::from(t.as_str()); if f.IsSupported(&t).ok()?.as_bool() { f.CreateSpellChecker(&t).ok() } else { None } }).collect()
    }
}

fn check(c: &ISpellChecker, text: &str) -> Wrong {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::new();
    unsafe {
        let Ok(e) = c.Check(&HSTRING::from_wide(&wide)) else { return Vec::new() };
        loop {
            let mut x = None;
            if e.Next(&mut x).0 != 0 { break; }
            let Some(x) = x else { break };
            let (Ok(a), Ok(n)) = (x.StartIndex(), x.Length()) else { break };
            out.push((a as usize, a as usize + n as usize));
        }
    }
    // UTF-16 positions to bytes
    let mut map = Vec::with_capacity(wide.len() + 1);
    for (i, c) in text.char_indices() { for _ in 0..c.len_utf16() { map.push(i); } }
    map.push(text.len());
    out.into_iter().filter_map(|(a, b)| Some(*map.get(a)?..*map.get(b)?)).filter(|r| r.start < r.end).collect()
}

impl Spell {
    pub fn new(ctx: &egui::Context) -> Spell {
        let (ask, jobs) = channel::<Arc<Para>>();
        let (out, got) = channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("spelling".into()).spawn(move || {
            galaxy_power::background_thread();
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let mut list: Option<Vec<ISpellChecker>> = None;
            while let Ok(p) = jobs.recv() {
                let l = list.get_or_insert_with(checkers);
                let best = l.iter().map(|c| check(c, &p.text)).min_by_key(|w| w.len()).unwrap_or_default();
                if out.send((p, best)).is_err() { return; }
                ctx.request_repaint();
            }
        });
        Spell { ask, got, known: HashMap::new(), asked: HashMap::new(), checkers: None, rev: 0 }
    }

    pub fn poll(&mut self) { while let Ok((p, w)) = self.got.try_recv() { let k = Arc::as_ptr(&p) as usize; self.asked.remove(&k); self.known.insert(k, (p, w)); self.rev += 1; } }

    /// The mistakes in a paragraph, asked for when not known yet.
    pub fn wrong(&mut self, p: &Arc<Para>) -> &[Range<usize>] {
        let k = Arc::as_ptr(p) as usize;
        if !self.known.contains_key(&k) {
            if self.asked.insert(k, p.clone()).is_none() { let _ = self.ask.send(p.clone()); }
            return &[];
        }
        &self.known[&k].1
    }
    pub fn tidy(&mut self) { if self.known.len() > 4000 { self.known.retain(|_, v| Arc::strong_count(&v.0) > 1); } }

    fn all(&mut self) -> &[ISpellChecker] { self.checkers.get_or_insert_with(checkers) }
    pub fn suggest(&mut self, word: &str) -> Vec<String> {
        let mut out = Vec::new();
        for c in self.all() {
            unsafe {
                let Ok(e) = c.Suggest(&HSTRING::from(word)) else { continue };
                for _ in 0..4 {
                    let (mut p, mut n) = ([windows::core::PWSTR::null()], 0);
                    if e.Next(&mut p, Some(&mut n)).0 != 0 || n == 0 { break; }
                    if let Ok(s) = p[0].to_string() && s != word && !out.contains(&s) { out.push(s); }
                    CoTaskMemFree(Some(p[0].0 as _));
                }
            }
        }
        out.truncate(6);
        out
    }
    pub fn add(&mut self, word: &str) { for c in self.all() { unsafe { let _ = c.Add(&HSTRING::from(word)); } } self.known.clear(); self.rev += 1; }
}

