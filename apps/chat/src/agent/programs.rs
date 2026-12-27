//! Getting programs for the local AI and using small command line tools.
//!
//! - Programs come only through winget, Windows' own package manager, and only from its community source: every package
//!   there has a maker, a version and a checksum that winget compares after the download.
//! - The user is asked before every install and sees name, maker, version, source and address (`tools.rs`). Questions of
//!   Windows about administrator rights and warnings of its virus protection stay with the user; nothing here goes around them.
//! - A command line tool can be started only if winget put it here, with arguments the user has seen, and never through a
//!   shell. Programs that run other programs or scripts are left out.
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::run::Waiter;

const NO_WINDOW: u32 = 0x0800_0000;

fn local() -> PathBuf { PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()) }

/// Runs a program without a window. Gives its exit code and what it printed (the end, if that is a lot).
pub fn start(c: &mut Command, longest: Duration, wait: &Waiter) -> Result<(i32, String), String> {
    let mut p = c.creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("It could not be started: {e}"))?;
    fn all(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let (mut keep, mut b) = (Vec::new(), [0u8; 8192]);
            while let Ok(n) = r.read(&mut b) { if n == 0 { break; } keep.extend_from_slice(&b[..n]); if keep.len() > 400_000 { keep.drain(..200_000); } }
            keep
        })
    }
    let (o, e) = (all(p.stdout.take().ok_or("no output")?), all(p.stderr.take().ok_or("no output")?));
    let t = Instant::now();
    let code = loop {
        match p.try_wait() { Ok(Some(s)) => break s.code().unwrap_or(-1), Ok(None) => {} Err(e) => return Err(e.to_string()) }
        let late = t.elapsed() > longest;
        if late || !wait.sleep(50) { let _ = p.kill(); let _ = p.wait(); return Err(if late { "It took too long, so it was ended.".into() } else { "Stopped.".into() }); }
    };
    let (o, e) = (o.join().unwrap_or_default(), e.join().unwrap_or_default());
    let text = [String::from_utf8_lossy(&o), String::from_utf8_lossy(&e)].iter().map(|s| screen_text(s)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    Ok((code, text))
}

/// What would be left on a screen: progress bars write over their own line.
fn screen_text(s: &str) -> String {
    s.replace("\r\n", "\n").lines().map(|l| l.rsplit('\r').find(|p| !p.trim().is_empty()).unwrap_or("").replace('\u{8}', "").trim_end().to_string())
        .filter(|l| l.chars().any(char::is_alphanumeric) || l.contains("---")).collect::<Vec<_>>().join("\n")
}

fn winget(args: &[&str], longest: u64, wait: &Waiter) -> Result<(i32, String), String> {
    let exe = local().join("Microsoft\\WindowsApps\\winget.exe");
    if std::fs::symlink_metadata(&exe).is_err() { return Err("Windows' package manager (winget) is not on this PC. The user can get it with “App Installer” from the Microsoft Store.".into()); }
    start(Command::new(exe).args(args).args(["--source", "winget", "--disable-interactivity"]), Duration::from_secs(longest), wait)
}

/// winget's own codes, in words.
fn why(code: i32, text: &str) -> String {
    match code as u32 {
        0x8A15_0014 => "There is no such program. Use find_program and take the exact id from it.".into(),
        0x8A15_0010 => "There is no version of it for this PC.".into(),
        0x8A15_0011 => "The downloaded file is not the one its maker announced (wrong checksum), so it was not installed.".into(),
        0x8A15_0046 => "winget wants its terms to be accepted first. The user has to do that once: in a terminal, with “winget search”.".into(),
        0x8A15_0041 => "Its terms of use were not accepted.".into(),
        0x8A15_0101 | 0x8A15_0103 | 0x8A15_0111 => "It is open right now. The user has to close it first.".into(),
        0x8A15_0102 => "Another installation is running. Try again later.".into(),
        0x8A15_0105 => "There is not enough free space.".into(),
        0x8A15_010C => "The user cancelled it.".into(),
        0x8A15_003A | 0x8A15_010F => "Windows' rules on this PC don't allow it.".into(),
        c => { let last = text.lines().last().unwrap_or("").trim(); format!("It didn't work (code {c:08X}). {last}") }
    }
}

/// Only what can be an id reaches the command line.
pub fn is_id(s: &str) -> bool { s.contains('.') && s.len() <= 120 && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_alphanumeric() || ".-_+".contains(c)) }

/// (name, id, version) out of winget's table. Its headings are in Windows' language, their order is always the same.
fn table(s: &str) -> Vec<(String, String, String)> {
    let lines: Vec<&str> = s.lines().collect();
    let Some(at) = lines.iter().position(|l| l.trim().len() > 10 && l.trim().bytes().all(|b| b == b'-')).filter(|a| *a > 0) else { return vec![] };
    // where the columns begin, in places on the screen
    let (mut starts, mut before) = (vec![], ' ');
    for (i, c) in lines[at - 1].chars().enumerate() { if c != ' ' && before == ' ' { starts.push(i); } before = c; }
    if starts.len() < 3 { return vec![]; }
    let wide = |c: char| matches!(c as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0x1F300..=0x1FAFF);
    lines[at + 1..].iter().filter_map(|l| {
        let (mut cells, mut x) = (vec![String::new(); starts.len()], 0);
        for c in l.chars() { if let Some(k) = starts.iter().rposition(|s| *s <= x) { cells[k].push(c); } x += if wide(c) { 2 } else { 1 }; }
        let c: Vec<String> = cells.iter().map(|c| c.trim().to_string()).collect();
        (is_id(&c[1]) && !c[0].is_empty()).then(|| (c[0].clone(), c[1].clone(), c[2].clone()))
    }).collect()
}

pub fn find(query: &str, wait: &Waiter) -> Result<String, String> {
    let q = query.trim();
    if q.is_empty() || q.starts_with('-') { return Err("Give the name of a program or what it is for.".into()); }
    let (code, text) = winget(&["search", "--query", q, "--count", "12"], 60, wait)?;
    if code as u32 == 0x8A15_0014 { return Ok("Nothing was found. Try one other word, for example the program's name.".into()); }
    if code != 0 { return Err(why(code, &text)); }
    let t = table(&text);
    if t.is_empty() { return Err("winget's answer can't be read.".into()); }
    Ok(t.iter().map(|(n, id, v)| format!("{n}, id {id}, version {v}")).collect::<Vec<_>>().join("\n"))
}

#[derive(Default, Debug, PartialEq, Clone)]
pub struct Package { pub name: String, pub maker: String, pub version: String, pub licence: String, pub site: String, pub from: String, pub terms: bool }

/// The description of a package, in English or German.
fn package(id: &str, s: &str) -> Package {
    let get = |names: &[&str]| s.lines().find_map(|l| {
        let (k, v) = l.trim().split_once(':')?;
        names.iter().any(|n| k.eq_ignore_ascii_case(n)).then(|| v.trim().to_string())
    }).unwrap_or_default();
    // "Gefunden VLC media player [VideoLAN.VLC]"
    let name = s.lines().find_map(|l| l.trim().strip_suffix(&format!("[{id}]")).map(|n| n.trim().split_once(' ').map_or(n, |x| x.1).trim().to_string())).unwrap_or_default();
    Package {
        name: if name.is_empty() { id.into() } else { name },
        maker: get(&["Publisher", "Herausgeber"]), version: get(&["Version"]), licence: get(&["License", "Lizenz"]), site: get(&["Homepage", "Startseite"]),
        from: get(&["Installer Url", "Installer-URL", "Installer URL"]),
        terms: s.lines().any(|l| ["Agreements:", "Vereinbarungen:"].contains(&l.trim())),
    }
}

pub fn describe(id: &str, wait: &Waiter) -> Result<Package, String> {
    if !is_id(id) { return Err("This is not an id. Use find_program and take the exact id from it.".into()); }
    let (code, text) = winget(&["show", "--id", id, "--exact"], 60, wait)?;
    if code != 0 { return Err(why(code, &text)); }
    Ok(package(id, &text))
}

/// `terms`: the user has allowed the installation, knowing that the program has terms of its own.
pub fn install(id: &str, version: &str, terms: bool, wait: &Waiter) -> Result<String, String> {
    if !is_id(id) { return Err("This is not an id.".into()); }
    let before = tools();
    let mut a = vec!["install", "--id", id, "--exact"];
    // exactly what the user has seen
    if !version.is_empty() && !version.starts_with('-') { a.extend(["--version", version]); }
    if terms { a.push("--accept-package-agreements"); }
    let (code, text) = winget(&a, 1800, wait)?;
    match code as u32 {
        0 => {}
        0x8A15_0061 | 0x8A15_010D | 0x8A15_010E | 0x8A15_002B => return Ok(format!("It is on this PC already.{}", names(&tools().into_iter().filter(|t| t.1.to_string_lossy().to_lowercase().contains(&id.to_lowercase())).collect::<Vec<_>>()))),
        0x8A15_0109 => return Ok("It is installed. The user has to restart the PC to finish it.".into()),
        _ => return Err(why(code, &text)),
    }
    let new: Vec<_> = tools().into_iter().filter(|t| !before.contains(t)).collect();
    Ok(format!("It is installed.{}", if new.is_empty() { " Use open_app to start it.".into() } else { names(&new) }))
}
fn names(t: &[(String, PathBuf)]) -> String { if t.is_empty() { String::new() } else { format!(" It is a command line tool: use run_tool with {}.", t.iter().take(8).map(|t| t.0.as_str()).collect::<Vec<_>>().join(", ")) } }

/// These run whatever they are told, so "with arguments the user has seen" would say nothing.
fn runs_others(name: &str) -> bool {
    const NO: [&str; 34] = ["bash", "sh", "zsh", "fish", "nu", "cmd", "pwsh", "powershell", "busybox", "elvish", "xonsh", "python", "pythonw", "py", "node", "deno", "bun", "ruby", "perl", "php", "lua", "luajit", "java", "uv", "uvx", "npx", "npm", "pip", "sudo", "gsudo", "psexec", "nircmd", "ssh", "autohotkey"];
    let n: String = name.to_lowercase();
    let n = n.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    NO.contains(&n)
}

/// The command line tools winget has put on this PC for this user: (name, file).
pub fn tools() -> Vec<(String, PathBuf)> { tools_in(&local().join("Microsoft\\WinGet\\Packages")) }
fn tools_in(root: &Path) -> Vec<(String, PathBuf)> {
    let (mut out, mut queue) = (vec![], vec![(root.to_path_buf(), 0)]);
    while let Some((d, deep)) = queue.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let (p, Ok(t)) = (e.path(), e.file_type()) else { continue };
            if t.is_dir() { if deep < 5 { queue.push((p, deep + 1)); } continue; }
            let n = e.file_name().to_string_lossy().to_lowercase();
            if deep > 0 && let Some(n) = n.strip_suffix(".exe") && t.is_file() && !runs_others(n) { out.push((n.to_string(), p)); }
        }
    }
    out.sort();
    out
}

pub fn tool(name: &str) -> Result<(String, PathBuf), String> {
    let n = name.trim().to_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    let all = tools();
    if runs_others(n) { return Err("Shells and programs that run scripts are not started by the assistant.".into()); }
    all.iter().find(|t| t.0 == n).cloned().ok_or_else(|| if all.is_empty() { "No command line tool is installed. Use find_program and install_program first; for normal apps use open_app.".into() } else { let mut a: Vec<_> = all.iter().map(|t| t.0.as_str()).collect(); a.dedup(); a.truncate(30); format!("There is no tool {n}. Installed are: {}.", a.join(", ")) })
}

/// Splits arguments at spaces; quotes keep them together. A backslash is part of a path here, nothing else.
pub fn split(s: &str) -> Result<Vec<String>, String> {
    let (mut out, mut now, mut quote, mut any) = (vec![], String::new(), None, false);
    for c in s.chars() {
        match (c, quote) {
            (c, Some(q)) if c == q => quote = None,
            ('"' | '\'', None) if now.is_empty() || c == '"' => { quote = Some(c); any = true; }
            (c, None) if c.is_whitespace() => if any || !now.is_empty() { out.push(std::mem::take(&mut now)); any = false; },
            (c, _) => now.push(c),
        }
    }
    if quote.is_some() { return Err("A quotation mark is missing in the arguments.".into()); }
    if any || !now.is_empty() { out.push(now); }
    Ok(out)
}

/// `home`: file names are meant from the user's own folder on.
pub fn run(exe: &Path, args: &str, home: &Path, wait: &Waiter) -> Result<String, String> {
    let (code, text) = start(Command::new(exe).args(split(args)?).current_dir(home), Duration::from_secs(1800), wait)?;
    // the beginning says what it did, the end how it went
    let c: Vec<char> = text.chars().collect();
    let text: String = if c.len() > 4000 { format!("{}\n…\n{}", c[..1200].iter().collect::<String>(), c[c.len() - 2800..].iter().collect::<String>()) } else { text };
    if code == 0 { Ok(if text.is_empty() { "It finished without a message.".into() } else { format!("It finished.\n{text}") }) } else { Err(format!("It ended with error {code}.\n{text}")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_read() {
        let s = "\r   - \r   \\ \r                    \r\nName                 ID                 Version    Übereinstimmung  Quelle\r\n-----------------------------------------------------------------\r\nFFmpeg               Gyan.FFmpeg        8.1        Moniker: ffmpeg  winget\r\n微信 FFmpeg          Some.One_X+        1.0-rc                      winget\r\nLong name that is c… Too.Long…          2                           winget\r\n<Weitere Einträge>\r\n";
        let t = table(&screen_text(s));
        assert_eq!(t, [("FFmpeg".into(), "Gyan.FFmpeg".into(), "8.1".into()), ("微信 FFmpeg".into(), "Some.One_X+".into(), "1.0-rc".into())]);
        assert!(table("Es wurde kein Paket gefunden").is_empty());
    }

    #[test]
    fn a_description_is_read() {
        let s = "Gefunden VLC media player [VideoLAN.VLC]\nVersion: 3.0.23\nHerausgeber: VideoLAN\nHerausgeber-URL: https://www.videolan.org/\nLizenz: GPL-2.0\nLizenz-URL: https://x\nStartseite: https://www.videolan.org/vlc/\nInstallationsprogramm:\n  Installertyp: wix\n  Installer-URL: https://get.videolan.org/vlc.msi\n";
        let p = package("VideoLAN.VLC", s);
        assert_eq!((p.name.as_str(), p.maker.as_str(), p.version.as_str(), p.licence.as_str(), p.site.as_str(), p.from.as_str(), p.terms), ("VLC media player", "VideoLAN", "3.0.23", "GPL-2.0", "https://www.videolan.org/vlc/", "https://get.videolan.org/vlc.msi", false));
        assert!(package("A.B", "Found X [A.B]\nAgreements:\n  Terms: no").terms);
    }

    #[test]
    fn ids_and_arguments() {
        for ok in ["Gyan.FFmpeg", "7zip.7zip", "Notepad++.Notepad++"] { assert!(is_id(ok)); }
        for no in ["ffmpeg", "--override.x", "A.B --override x", "A.B\"", "", ".A", "A.B…"] { assert!(!is_id(no), "{no}"); }
        assert_eq!(split(r#"-i "Videos\my film.mp4" -y  Don't.mp3 '' 'a b'"#).unwrap(), ["-i", r"Videos\my film.mp4", "-y", "Don't.mp3", "", "a b"]);
        assert!(split("\"a").is_err());
        for no in ["python", "Python3.13", "pwsh", "node"] { assert!(runs_others(no), "{no}"); }
        for ok in ["ffmpeg", "yt-dlp", "7z", "magick"] { assert!(!runs_others(ok), "{ok}"); }
    }

    #[test]
    fn only_tools_of_packages() {
        let d = std::env::temp_dir().join(format!("cosmos-winget-{}", std::process::id()));
        let bin = d.join("Gyan.FFmpeg_x\\ffmpeg-8\\bin");
        std::fs::create_dir_all(&bin).unwrap();
        for f in ["ffmpeg.exe", "python.exe", "readme.txt"] { std::fs::write(bin.join(f), "").unwrap(); }
        std::fs::write(d.join("loose.exe"), "").unwrap();
        assert_eq!(tools_in(&d), [("ffmpeg".to_string(), bin.join("ffmpeg.exe"))]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
