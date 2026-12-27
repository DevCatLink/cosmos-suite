//! Drawing a picture: runs GalaxyAIEngineDraw.exe, or its version for the graphics card, once per picture (see
//! engine/draw/draw.cpp for what it reads and writes). Ending the process gives all its memory back.
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::rules;
use super::run::Waiter;
use crate::assist::engine::Place;
use crate::assist::model::{DRAW, DRAW_LAST, DRAW_READS};

/// It says something at every step; a step of a large picture takes a minute on a slow PC.
const SILENT: Duration = Duration::from_secs(600);

pub enum Fail { Stopped, Memory, Broken }

/// The engine for the processor or for the graphics card, if it is here and can run on this PC.
pub fn engine(card: bool) -> Option<PathBuf> {
    // the graphics card's language engine needs the same: the driver's Vulkan
    if card && Place::Card.files().is_none() { return None; }
    #[cfg(target_arch = "aarch64")]
    {
        use windows::Win32::System::Threading::{IsProcessorFeaturePresent, PROCESSOR_FEATURE_ID};
        const PF_ARM_V82_I8MM: PROCESSOR_FEATURE_ID = PROCESSOR_FEATURE_ID(66);
        if !unsafe { IsProcessorFeaturePresent(PF_ARM_V82_I8MM) }.as_bool() { return None; }
    }
    let p = std::env::current_exe().ok()?.with_file_name(if card { "GalaxyAIEngineDrawGPU.exe" } else { "GalaxyAIEngineDraw.exe" });
    p.is_file().then_some(p)
}

/// Width and height. The processor draws a little smaller, because every point costs time.
pub fn size(shape: &str, card: bool) -> (u32, u32) {
    let s = shape.to_lowercase();
    let wide = ["wide", "landscape", "quer", "breit", "16:9", "3:2", "4:3"].iter().any(|w| s.contains(w));
    let tall = ["tall", "portrait", "hoch", "9:16", "2:3", "3:4"].iter().any(|w| s.contains(w));
    let (long, short, same) = if card { (1216, 832, 1024) } else { (912, 624, 768) };
    if wide { (long, short) } else if tall { (short, long) } else { (same, same) }
}

/// What isn't drawn, whichever language model wrote the description.
pub fn refused(description: &str) -> bool {
    const NO: [&str; 44] = ["nude", "nudes", "nudity", "naked", "topless", "bottomless", "undressed", "unclothed", "porn", "porno", "pornographic", "pornography", "nsfw", "sex", "sexy", "sexual", "sexually", "erotic", "erotica", "hentai", "genitals", "genitalia", "penis", "vagina", "vulva", "nipples", "nipple", "breasts", "boobs", "orgasm", "masturbating", "intercourse", "fetish", "lingerie",
        "nackt", "nackte", "nackter", "nacktes", "nackten", "erotisch", "erotische", "pornografisch", "brüste", "unbekleidet"];
    rules::words(description).any(|w| NO.contains(&w.as_str()))
}

/// Draws into the file `to`. `tell` gets how far it is, 0 to 1.
pub fn draw(card: bool, description: &str, (w, h): (u32, u32), to: &Path, wait: &Waiter, mut tell: impl FnMut(f32)) -> Result<(), Fail> {
    let mut c = Command::new(engine(card).ok_or(Fail::Broken)?);
    c.arg("--model").arg(DRAW.path()).arg("--reads").arg(DRAW_READS.path()).arg("--last").arg(DRAW_LAST.path());
    if card { c.args(["--gpu", "1"]); }
    let mut p = c.creation_flags(0x0800_0000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| Fail::Broken)?;
    let ask = json!({ "prompt": description, "w": w, "h": h, "seed": crate::local::store::now() % 2_000_000_000, "steps": 4, "to": to.to_string_lossy() });
    let out = p.stdout.take().ok_or(Fail::Broken)?;
    let sent = p.stdin.take().is_some_and(|mut i| i.write_all(format!("{ask}\n").as_bytes()).is_ok());
    let (tx, rx) = channel();
    std::thread::spawn(move || for l in BufReader::new(out).lines().map_while(Result::ok) { if tx.send(l).is_err() { break; } });
    let mut heard = Instant::now();
    let end = loop {
        if wait.stopped() { break Err(Fail::Stopped); }
        if !sent || heard.elapsed() > SILENT { break Err(Fail::Broken); }
        let l = match rx.recv_timeout(Duration::from_millis(100)) { Ok(l) => l, Err(RecvTimeoutError::Timeout) => continue, Err(_) => break Err(Fail::Broken) };
        heard = Instant::now();
        let v: Value = serde_json::from_str(&l).unwrap_or_default();
        match v["done"].as_str() {
            Some("ok") => break Ok(()),
            Some("memory") => break Err(Fail::Memory),
            Some(_) => break Err(Fail::Broken),
            // reading the description comes before the steps, the finished picture after them
            None => if v["do"] == "draw" { tell(0.1 + 0.8 * v["p"].as_f64().unwrap_or(0.0) as f32); },
        }
    };
    let _ = p.kill();
    let _ = p.wait();
    end
}

/// A file name out of what the model proposed.
pub fn name(said: &str, description: &str) -> String {
    let said = said.trim().trim_end_matches(".png").trim_end_matches(".jpg");
    let from = if said.is_empty() { description } else { said };
    let s: String = from.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { ' ' }).take(60).collect();
    let s = s.split_whitespace().take(8).collect::<Vec<_>>().join(" ");
    // names that Windows keeps for devices
    if s.is_empty() || ["con", "prn", "aux", "nul"].contains(&s.to_lowercase().as_str()) || s.len() == 4 && s.ends_with(|c: char| c.is_ascii_digit()) && (s.to_lowercase().starts_with("com") || s.to_lowercase().starts_with("lpt")) { "Picture".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sizes_and_what_is_refused() {
        assert_eq!(name("red-fox.png", ""), "red-fox");
        assert_eq!(name("..\\..\\Startup\\a:b", ""), "Startup a b");
        assert_eq!(name("", "A red fox sitting in the snow, golden morning light"), "A red fox sitting in the snow golden");
        assert_eq!((name("CON", ""), name("lpt1", "")), ("Picture".into(), "Picture".into()));
        assert_eq!(name("comb", ""), "comb");
        assert_eq!((size("wide", false), size("Hochformat", true), size("square", false)), ((912, 624), (832, 1216), (768, 768)));
        for (w, h) in [size("wide", true), size("tall", false)] { assert!(w % 16 == 0 && h % 16 == 0); }
        assert!(refused("A naked man") && refused("Eine nackte Frau") && !refused("A sextant on a naval chart, Essex, chicken breast"));
    }

    /// Draws a real picture with the engine and the models beside this program.
    #[test]
    #[ignore = "needs the engine and the models"]
    fn live() {
        let to = std::env::temp_dir().join("cosmos-draw.ppm");
        let r = draw(engine(true).is_some(), "A red apple on a wooden table, photo", (256, 256), &to, &Waiter::default(), |p| println!("{p:.2}"));
        assert!(r.is_ok() && to.is_file());
    }
}
