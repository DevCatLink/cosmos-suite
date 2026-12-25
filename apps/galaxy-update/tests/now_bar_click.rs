//! "Install" in the Now Bar (`--apply … --from-nowbar`), tried on the finished program. Windows only;
//! everything is in temp folders.
//!
//! `GALAXY_UPDATE_EXE=<path>` tries another GalaxyUpdate.exe, e.g. the release build.
#![cfg(windows)]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use galaxy_update::manifest::{self, FileEntry, PLATFORM_WINDOWS, Release};
use galaxy_update::{Paths, lifecycle, stage, sys};

const CLICK: &str = "--from-nowbar";
const NO_WINDOW: u32 = 0x0800_0000;

struct Pc { root: PathBuf, p: Paths }

impl Pc {
    fn new(name: &str) -> Pc {
        let root = std::env::temp_dir().join(format!("gu-click-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Pc { p: Paths::at(root.join("local").join("GalaxyStudio")), root }
    }
    fn dir(&self, app: &str) -> PathBuf { self.root.join("cosmos").join(format!("Galaxy{app}")) }
    fn exe(&self, app: &str) -> PathBuf { self.dir(app).join(format!("Galaxy{app}.exe")) }
    /// `app` 1.0.0 is installed with this exe, and 1.1.0 is downloaded.
    fn with_update(&self, app: &str, old: &[u8], new: &[u8]) {
        std::fs::create_dir_all(self.dir(app)).unwrap();
        std::fs::write(self.exe(app), old).unwrap();
        lifecycle::record_installed(&self.p, app, "1.0.0", &self.exe(app));
        let name = format!("Galaxy{app}.exe");
        let rel = Release {
            app: app.into(), platform: PLATFORM_WINDOWS.into(), version: "1.1.0".into(), dir: manifest::release_dir(app, "1.1.0", PLATFORM_WINDOWS),
            notes: String::new(), published: 1, package: None, version_code: None,
            files: vec![FileEntry { path: name.clone(), size: new.len() as u64, sha256: manifest::sha256_hex(new) }],
        };
        let dir = self.p.stage(app, "1.1.0");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), new).unwrap();
        galaxy_update::paths::write_json(&dir.join("release.json"), &rel).unwrap();
    }
    fn run(&self, args: &[&str]) -> Output {
        let exe = std::env::var_os("GALAXY_UPDATE_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_GalaxyUpdate").into());
        Command::new(exe).env("LOCALAPPDATA", self.root.join("local")).args(args).stdin(Stdio::null()).creation_flags(NO_WINDOW).output().unwrap()
    }
    fn apply(&self, app: &str, more: &[&str]) -> Output {
        let dir = self.dir(app);
        self.run(&[&["--apply", app, dir.to_str().unwrap()], more].concat())
    }
    fn content(&self, app: &str) -> Vec<u8> { std::fs::read(self.exe(app)).unwrap() }
    fn log(&self) -> String { std::fs::read_to_string(self.p.log()).unwrap_or_default() }
}
impl Drop for Pc { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); } }

fn text(o: &Output) -> String { format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) }
/// A program that runs until its input ends and understands no `--quit`: a copy of cmd.exe.
/// `mark` makes two of them different files.
fn program(mark: &[u8]) -> Vec<u8> {
    let cmd = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("cmd.exe");
    [std::fs::read(cmd).unwrap(), mark.to_vec()].concat()
}
fn in_background(exe: &Path) -> Child {
    Command::new(exe).arg("/k").stdin(Stdio::piped()).stdout(Stdio::null()).creation_flags(NO_WINDOW).spawn().unwrap()
}
fn wait_for(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() { assert!(Instant::now() < end, "{what}"); std::thread::sleep(Duration::from_millis(50)); }
}

/// Without the click it stays as it was: a closing app installs its waiting download.
#[test]
fn a_closing_app_still_installs_its_download() {
    let pc = Pc::new("closing");
    pc.with_update("Write", b"1", b"2");
    let o = pc.apply("Write", &["--pid", "4194301"]);
    assert!(o.status.success() && pc.content("Write") == b"2", "{}", text(&o));
}

#[test]
fn a_click_installs_and_keeps_the_old_file() {
    let pc = Pc::new("click");
    pc.with_update("Write", b"1", b"2");
    let o = pc.apply("Write", &[CLICK]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!((pc.content("Write"), std::fs::read(pc.dir("Write").join("GalaxyWrite.exe.old")).unwrap()), (b"2".to_vec(), b"1".to_vec()));
    assert_eq!(lifecycle::installed(&pc.p, "Write").unwrap().version, "1.1.0");
    assert!(pc.log().contains("Installed Cosmos Write 1.1.0"));
    // and back
    assert!(pc.run(&["--rollback", "Write"]).status.success());
    assert_eq!(pc.content("Write"), b"1");
    let o = pc.apply("Write", &[CLICK]);
    assert!(!o.status.success() && pc.content("Write") == b"1", "nothing left to install: {}", text(&o));
}

#[test]
fn a_changed_download_is_refused() {
    let pc = Pc::new("changed");
    pc.with_update("Write", b"1", b"2");
    std::fs::write(pc.p.stage("Write", "1.1.0").join("GalaxyWrite.exe"), b"evil").unwrap();
    let o = pc.apply("Write", &[CLICK]);
    assert!(!o.status.success() && !o.stderr.is_empty(), "{}", text(&o));
    assert_eq!(pc.content("Write"), b"1");
    assert!(pc.log().contains("error"));
}

/// The installed apps are reached through a folder link; Windows names their processes by the real folder.
#[test]
fn a_program_behind_a_folder_link_is_seen() {
    let pc = Pc::new("link");
    let (real, link) = (pc.root.join("real"), pc.root.join("link"));
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("GalaxyWrite.exe"), program(b"")).unwrap();
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).args([&link, &real]).creation_flags(NO_WINDOW).output().unwrap().status.success());
    let mut child = in_background(&real.join("GalaxyWrite.exe"));
    let seen = sys::pids_of(&link.join("GalaxyWrite.exe"));
    drop(child.stdin.take());
    child.wait().unwrap();
    std::fs::remove_dir(&link).unwrap();
    assert_eq!(seen, [child.id()]);
}

#[test]
fn a_busy_background_program_is_not_ended_by_force() {
    let pc = Pc::new("busy");
    let old = program(b"1");
    pc.with_update("Write", &old, b"2");
    let mut child = in_background(&pc.exe("Write"));
    let o = pc.apply("Write", &[CLICK]);
    let alive = child.try_wait().unwrap().is_none();
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(alive && !o.status.success() && pc.content("Write") == old, "{}", text(&o));
    assert!(text(&o).contains("Cosmos Write"), "{}", text(&o));
}

/// Another app has no way to be asked to quit: the click says so at once.
#[test]
fn an_app_without_quit_is_left_alone() {
    let pc = Pc::new("other");
    let old = program(b"1");
    pc.with_update("Index", &old, b"2");
    let mut child = in_background(&pc.exe("Index"));
    let start = Instant::now();
    let o = pc.apply("Index", &[CLICK]);
    let took = start.elapsed();
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(!o.status.success() && pc.content("Index") == old && took < Duration::from_secs(8), "{took:?} {}", text(&o));
}

#[test]
fn an_open_window_gets_a_hint_at_once() {
    let pc = Pc::new("window");
    let old = program(b"1");
    pc.with_update("Write", &old, b"2");
    let exe = pc.exe("Write");
    // a minimised window that doesn't take the focus and closes by itself
    Command::new("cmd").args(["/c", "start", "", "/min"]).arg(&exe).args(["/c", "ping -n 9 127.0.0.1 >nul"]).creation_flags(NO_WINDOW).status().unwrap();
    wait_for("no window", || sys::has_window(&exe));
    let start = Instant::now();
    let o = pc.apply("Write", &[CLICK]);
    let took = start.elapsed();
    let open = sys::has_window(&exe);
    wait_for("still open", || sys::pids_of(&exe).is_empty());
    assert!(open && took < Duration::from_secs(4) && !o.status.success(), "{open} {took:?} {}", text(&o));
    assert!(text(&o).contains("Close Cosmos Write"), "{}", text(&o));
    assert!(pc.content("Write") == old);
}

/// The background program closes when asked, is replaced and started again.
#[test]
fn a_background_program_is_updated_and_started_again() {
    let pc = Pc::new("background");
    let (old, new) = (program(b"1"), program(b"2"));
    pc.with_update("Write", &old, &new);
    let mut child = in_background(&pc.exe("Write"));
    let o = std::thread::scope(|s| {
        s.spawn(|| { std::thread::sleep(Duration::from_secs(2)); drop(child.stdin.take()); child.wait().unwrap(); });
        // the new version says "started fine"
        s.spawn(|| wait_for("never started", || match lifecycle::pending(&pc.p, "Write") {
            Some(x) if x.version == "1.1.0" => { lifecycle::mark_ok(&pc.p, "Write", "1.1.0"); true }
            _ => false,
        }));
        pc.apply("Write", &[CLICK])
    });
    assert!(o.status.success(), "{}", text(&o));
    assert!(pc.content("Write") == new);
}

#[test]
fn a_new_version_that_doesnt_start_is_taken_back() {
    let pc = Pc::new("bad");
    let (old, new) = (program(b"1"), program(b"2"));
    pc.with_update("Write", &old, &new);
    let mut child = in_background(&pc.exe("Write"));
    let o = std::thread::scope(|s| {
        s.spawn(|| { std::thread::sleep(Duration::from_secs(2)); drop(child.stdin.take()); child.wait().unwrap(); });
        pc.apply("Write", &[CLICK])
    });
    assert!(!o.status.success(), "the click reports it: {}", text(&o));
    assert!(pc.content("Write") == old, "{}\n{}", text(&o), pc.log());
    assert!(stage::ready_in(&pc.p, "Write", "1.0.0").is_none(), "not offered again");
}
