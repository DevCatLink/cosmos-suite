//! Run on the build box: `cd /tmp && cargo test --manifest-path apps/galaxy-update/Cargo.toml`
//! (from outside the project so the Windows cross-compile config isn't used).

use std::path::{Path, PathBuf};
use std::time::Duration;

use galaxy_update::lifecycle::{self, Start};
use galaxy_update::manifest::{self, FileEntry, Manifest, PLATFORM_ANDROID, PLATFORM_WINDOWS, Release};
use galaxy_update::rules::{Decision, Inputs, decide};
use galaxy_update::transport::{self, Transport};
use galaxy_update::version::{Version, newer};
use galaxy_update::{Config, Error, Paths, android, publish, stage};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gu-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A test signing key (the real one only exists on the owner's laptop).
const SEED: [u8; 32] = [42u8; 32];
fn test_public() -> [u8; 32] { manifest::public_from_seed(&SEED) }

fn release(app: &str, v: &str, files: &[(&str, &[u8])]) -> Release {
    Release {
        app: app.into(), platform: PLATFORM_WINDOWS.into(), version: v.into(), dir: manifest::release_dir(app, v, PLATFORM_WINDOWS),
        notes: String::new(), published: 1, package: None, version_code: None,
        files: files.iter().map(|(p, b)| FileEntry { path: p.to_string(), size: b.len() as u64, sha256: manifest::sha256_hex(b) }).collect(),
    }
}

/// This platform's update list and release folders on a server (ARM64 and x64 have their own).
fn list_file() -> String { format!("stable/{}", manifest::list_name(PLATFORM_WINDOWS)) }
fn on_server(app: &str, v: &str) -> String { format!("stable/{}", manifest::release_dir(app, v, PLATFORM_WINDOWS)) }

// ---------------------------------------------------------------- versions

#[test]
fn version_compare() {
    assert!(newer("1.0.1", "1.0.0"));
    assert!(newer("1.10.0", "1.9.9"));
    assert!(newer("2", "1.9"));
    assert!(!newer("1.0", "1.0.0"));
    assert!(newer("1.0.0", "1.0.0-beta.2"));
    assert!(newer("1.0.0-beta.10", "1.0.0-beta.2"));
    assert!(newer("1.0.0-beta", "1.0.0-alpha"));
    assert!(newer("v1.2.0", "1.1.9"));
    assert!(!newer("1.0.0+build5", "1.0.0"));
    assert!(!newer("garbage", "1.0.0"));
    assert!(Version::parse("1..0").is_none());
    assert!(galaxy_update::version::valid("1.0.0-rc.1"));
    assert!(!galaxy_update::version::valid("../1.0"));
}

// ---------------------------------------------------------------- manifest + signature + hash

fn sample() -> Manifest {
    let mut m = Manifest::empty("stable");
    m.upsert(release("Video", "1.0.1", &[("GalaxyVideo.exe", b"exe"), ("libunwind.dll", b"dll")]));
    m
}

#[test]
fn manifest_parse_and_find() {
    let m = sample();
    let back = manifest::parse(&m.to_bytes()).unwrap();
    assert_eq!(back, m);
    assert!(back.update_for("Video", PLATFORM_WINDOWS, "1.0.0", &[]).is_some());
    assert!(back.update_for("Video", PLATFORM_WINDOWS, "1.0.1", &[]).is_none());
    assert!(back.update_for("Video", PLATFORM_WINDOWS, "1.0.0", &["1.0.1".into()]).is_none(), "rolled-back versions are skipped");
    assert!(back.update_for("Video", PLATFORM_ANDROID, "0.1", &[]).is_none());
    assert!(back.update_for("Gallery", PLATFORM_WINDOWS, "0.1", &[]).is_none());
}

#[test]
fn x64_releases_live_in_their_own_list() {
    use manifest::{PLATFORM_WINDOWS_ARM64, PLATFORM_WINDOWS_X64};
    assert_eq!(PLATFORM_WINDOWS, if cfg!(all(windows, target_arch = "x86_64")) { PLATFORM_WINDOWS_X64 } else { PLATFORM_WINDOWS_ARM64 });
    assert_eq!(manifest::list_name(PLATFORM_WINDOWS_ARM64), "manifest.json");
    assert_eq!(manifest::list_name(PLATFORM_ANDROID), "manifest.json");
    assert_eq!(manifest::list_name(PLATFORM_WINDOWS_X64), "manifest-x64.json");
    assert_eq!(manifest::release_dir("Video", "1.4.1", PLATFORM_WINDOWS_X64), "Video/1.4.1-x64");
    assert_eq!(manifest::release_dir("Video", "1.4.1", PLATFORM_WINDOWS_ARM64), "Video/1.4.1");
    let mut m = Manifest::empty("stable");
    let mut r = release("Video", "1.4.1", &[("GalaxyVideo.exe", b"x64")]);
    r.platform = PLATFORM_WINDOWS_X64.into();
    r.dir = manifest::release_dir("Video", "1.4.1", PLATFORM_WINDOWS_X64);
    m.upsert(r);
    let back = manifest::parse(&m.to_bytes()).unwrap();
    assert!(back.update_for("Video", PLATFORM_WINDOWS_X64, "1.4.0", &[]).is_some());
    assert!(back.update_for("Video", PLATFORM_WINDOWS_ARM64, "1.4.0", &[]).is_none(), "the laptop never takes x64 builds");
    let mut bad = m.clone();
    bad.releases[0].dir = "Video/1.4.1".into();
    assert!(manifest::parse(&bad.to_bytes()).is_err(), "x64 files must be in the -x64 folder");
}

#[test]
fn manifest_rejects_unsafe_entries() {
    for bad in ["../evil.exe", "a/../../b", "/abs", "C:\\x", "dir//x", ".hidden", "a\\b"] {
        let mut m = sample();
        m.releases[0].files[0].path = bad.into();
        assert!(matches!(manifest::parse(&m.to_bytes()), Err(Error::BadManifest(_))), "{bad}");
    }
    let mut m = sample();
    m.releases[0].dir = "Gallery/1.0.1".into();
    assert!(manifest::parse(&m.to_bytes()).is_err(), "folder must match app/version");
    let mut m = sample();
    m.releases[0].files[0].sha256 = "xyz".into();
    assert!(manifest::parse(&m.to_bytes()).is_err());
    let mut m = sample();
    m.format = 99;
    assert!(manifest::parse(&m.to_bytes()).is_err());
    assert!(manifest::parse(b"{not json").is_err());
}

#[test]
fn signature_good_and_bad() {
    let key = test_public();
    assert!(ed25519_dalek::VerifyingKey::from_bytes(manifest::PUBLIC_KEY).is_ok(), "the compiled-in key is a valid Ed25519 key");
    let bytes = sample().to_bytes();
    let sig = manifest::sign(&bytes, &SEED);
    assert_eq!(sig.len(), 128);
    assert!(manifest::parse_verified(&bytes, &sig, &key).is_ok());
    assert!(manifest::parse_verified(&bytes, &format!("{sig}\n"), &key).is_ok(), "trailing newline is fine");
    assert_eq!(manifest::verify(&bytes, &sig, manifest::PUBLIC_KEY), Err(Error::BadSignature), "apps only trust their compiled-in key");
    // tampered manifest
    let mut evil = bytes.clone();
    let i = evil.iter().position(|&b| b == b'1').unwrap();
    evil[i] = b'9';
    assert_eq!(manifest::verify(&evil, &sig, &key), Err(Error::BadSignature));
    // other key
    let other = manifest::sign(&bytes, &[7u8; 32]);
    assert_eq!(manifest::verify(&bytes, &other, &key), Err(Error::BadSignature));
    // garbage signatures
    for s in ["", "zz", &sig[..126], &"0".repeat(128)] {
        assert_eq!(manifest::verify(&bytes, s, &key), Err(Error::BadSignature), "{s:?}");
    }
}

#[test]
fn hash_check() {
    let d = tmp("hash");
    let f = d.join("a.bin");
    std::fs::write(&f, b"hello").unwrap();
    assert_eq!(manifest::sha256_file(&f).unwrap(), "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
    let e = FileEntry { path: "a.bin".into(), size: 5, sha256: manifest::sha256_hex(b"hello") };
    assert!(manifest::file_matches(&f, &e));
    std::fs::write(&f, b"hellO").unwrap();
    assert!(!manifest::file_matches(&f, &e));
    assert!(!manifest::file_matches(&d.join("missing"), &e));
}

// ---------------------------------------------------------------- check rules

#[test]
fn check_interval_rules() {
    let base = Inputs { forced: false, auto: true, configured: true, gaming: false, on_ac: true, metered: false, since_last: None };
    assert_eq!(decide(&base), Decision::Check);
    assert_eq!(decide(&Inputs { since_last: Some(Duration::from_secs(3600)), ..base }), Decision::Skip("already checked today"));
    assert_eq!(decide(&Inputs { since_last: Some(Duration::from_secs(25 * 3600)), ..base }), Decision::Check);
    assert!(matches!(decide(&Inputs { on_ac: false, ..base }), Decision::Skip(_)));
    assert!(matches!(decide(&Inputs { metered: true, ..base }), Decision::Skip(_)));
    assert!(matches!(decide(&Inputs { gaming: true, ..base }), Decision::Skip(_)));
    assert!(matches!(decide(&Inputs { auto: false, ..base }), Decision::Skip(_)));
    // "Check now" ignores time, power, data and games…
    let forced = Inputs { forced: true, auto: false, gaming: true, on_ac: false, metered: true, since_last: Some(Duration::ZERO), ..base };
    assert_eq!(decide(&forced), Decision::Check);
    // …but needs a server
    assert!(matches!(decide(&Inputs { configured: false, ..forced }), Decision::Skip(_)));
}

// ---------------------------------------------------------------- server path guard + ssh helpers

#[test]
fn galaxy_studio_guard() {
    for ok in ["/srv/site/galaxy-studio", "/var/www/html/galaxy-studio", "~/galaxy-studio", "galaxy-studio", "/srv/releases/galaxy-studio"] {
        assert!(transport::check_folder(ok).is_ok(), "{ok}");
    }
    for bad in ["", "/srv/site", "/srv/site/", "/var/www/html", "/var/www/html/", "/var/www/galaxy-studio/..", "/var/www/x/../galaxy-studio", "/var/www/html/galaxy-studio-x",
                "/var/www/html; rm -rf ~/galaxy-studio", "/var/www/'html'/galaxy-studio", "~root/galaxy-studio", "/a//galaxy-studio", "$HOME/galaxy-studio"] {
        assert!(transport::check_folder(bad).is_err(), "{bad}");
    }
    assert_eq!(transport::remote_path("/srv/galaxy-studio", "stable/manifest.json").unwrap(), "/srv/galaxy-studio/stable/manifest.json");
    assert!(transport::remote_path("/srv/galaxy-studio", "../ping.json").is_err());
    assert!(transport::remote_path("/srv/galaxy-studio", "stable/../../update.json").is_err());
    assert!(transport::remote_path("/srv", "stable/manifest.json").is_err());
    assert_eq!(transport::folder_in("/var/www/html/"), "/var/www/html/galaxy-studio");
    assert!(!transport::valid_host("-oProxyCommand=x"));
    assert!(!transport::valid_user("-x"));
    assert!(!transport::valid_key_name("../id_rsa"));
}

#[test]
fn web_folder_candidates() {
    let v = transport::parse_web_dirs("C /home/user/old\nW /var/www/html\nW /var/www/html/\nC relative/path\nX\nW /bad path/x\n");
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].path, "/var/www/html");
    assert!(v[0].has_releases);
    assert_eq!(v[1].path, "/home/user/old");
}

#[test]
fn ssh_errors_in_plain_words() {
    let h = "srv";
    assert_eq!(transport::classify("Host key verification failed.\r\n", h), Error::HostNotTrusted(h.into()));
    assert_eq!(transport::classify("@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@\nHost key verification failed.", h), Error::HostKeyChanged(h.into()));
    assert_eq!(transport::classify("ssh: Could not resolve hostname srv: No such host is known.", h), Error::HostNotFound(h.into()));
    assert_eq!(transport::classify("me@srv: Permission denied (publickey).", h), Error::KeyRejected);
    assert_eq!(transport::classify("ssh: connect to host srv port 22: Connection timed out", h), Error::Unreachable(h.into()));
    assert!(matches!(transport::classify("cat: x: No such file or directory", h), Error::RemoteMissing(_)));
    assert!(Error::HostNotTrusted(h.into()).to_string().contains("run ssh once in a terminal to trust the server"));
}

#[test]
fn restart_command_split() {
    assert_eq!(lifecycle::split_command(r#""C:\Galaxy Studio\GalaxyVideo\GalaxyVideo.exe" "D:\My project.galaxyvideo" --x"#),
        vec![r"C:\Galaxy Studio\GalaxyVideo\GalaxyVideo.exe".to_string(), r"D:\My project.galaxyvideo".into(), "--x".into()]);
    assert_eq!(lifecycle::split_command("a.exe"), vec!["a.exe".to_string()]);
}

// ---------------------------------------------------------------- publish (dry run) → download → apply → rollback

fn write(p: &Path, b: &[u8]) { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, b).unwrap(); }

fn opts(src: &Path, app: &str, v: &str) -> publish::Options {
    publish::Options { source: src.into(), app: app.into(), version: v.into(), channel: "stable".into(), platform: PLATFORM_WINDOWS.into(),
        notes: "test".into(), package: None, version_code: None, force: false, complete: false }
}

#[test]
fn publish_download_apply_rollback() {
    let d = tmp("flow");
    let p = Paths::at(d.join("data"));
    let server = d.join("www").join("galaxy-studio");
    let t = Transport::Local(server.clone());
    let mut log = |_: &str| {};

    // publish two apps; the second keeps the first one's entry
    let rel_dir = d.join("build-video");
    write(&rel_dir.join("GalaxyVideo.exe"), b"video v2");
    write(&rel_dir.join("libunwind.dll"), b"unwind");
    write(&rel_dir.join("new.dll"), b"new file");
    write(&rel_dir.join("GalaxyVideo.exe.old"), b"never shipped");
    publish::publish(&p, &t, &opts(&rel_dir, "Video", "1.0.1"), &mut log).unwrap();
    let gal = d.join("build-gallery");
    write(&gal.join("GalaxyGallery.exe"), b"gallery");
    publish::publish(&p, &t, &opts(&gal, "Gallery", "2.0.0"), &mut log).unwrap();
    assert!(publish::publish(&p, &t, &opts(&gal, "Gallery", "2.0.0"), &mut log).is_err(), "same version needs --force");

    // a dry run without the real key uses one of its own and never leaves a signing key behind
    assert!(!p.publish().join("signing.key").exists());
    let seed: [u8; 32] = manifest::unhex(std::fs::read_to_string(p.publish().join("dry-run.key")).unwrap().trim()).unwrap().try_into().unwrap();
    let public = manifest::public_from_seed(&seed);

    // the server tree
    let mbytes = std::fs::read(server.join(list_file())).unwrap();
    let sig = std::fs::read_to_string(server.join(format!("{}.sig", list_file()))).unwrap();
    let m = manifest::parse_verified(&mbytes, &sig, &public).unwrap();
    assert_eq!(m.releases.len(), 2);
    let v = m.find("Video", PLATFORM_WINDOWS).unwrap().clone();
    assert_eq!(v.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["GalaxyVideo.exe", "libunwind.dll", "new.dll"]);
    assert!(server.join(on_server("Video", "1.0.1")).join("new.dll").exists());
    assert!(!server.join(on_server("Video", "1.0.1")).join("GalaxyVideo.exe.old").exists());

    // an installed 1.0.0
    let inst = d.join("Galaxy Studio").join("GalaxyVideo");
    write(&inst.join("GalaxyVideo.exe"), b"video v1");
    write(&inst.join("libunwind.dll"), b"unwind");
    galaxy_update::paths::write_json(&p.app("Video").join("installed.json"), &lifecycle::Installed {
        app: "Video".into(), version: "1.0.0".into(), exe: inst.join("GalaxyVideo.exe"), install_dir: inst.clone(), updated: 0 }).unwrap();

    // download (resumes: a damaged file is fetched again, a good one isn't)
    let mut calls = 0;
    stage::download_with(&p, &t, "stable", &v, &mut |_, _| calls += 1).unwrap();
    assert!(calls > 0);
    let staged_exe = p.stage("Video", "1.0.1").join("GalaxyVideo.exe");
    std::fs::write(&staged_exe, b"damaged").unwrap();
    stage::download_with(&p, &t, "stable", &v, &mut |_, _| {}).unwrap();
    assert_eq!(std::fs::read(&staged_exe).unwrap(), b"video v2");
    assert_eq!(stage::ready_in(&p, "Video", "1.0.0").unwrap().version, "1.0.1");
    assert!(stage::ready_in(&p, "Video", "1.0.1").is_none());
    let ready = stage::write_ready(&p);
    assert_eq!(ready.apps.len(), 1);
    assert!(p.ready().exists());

    // a server file that doesn't match the manifest is refused
    let mut wrong = v.clone();
    wrong.version = "1.0.2".into();
    wrong.files[0].sha256 = manifest::sha256_hex(b"something else");
    std::fs::create_dir_all(server.join(on_server("Video", "1.0.2"))).unwrap();
    std::fs::copy(server.join(on_server("Video", "1.0.1")).join("GalaxyVideo.exe"), server.join(on_server("Video", "1.0.2")).join("GalaxyVideo.exe")).unwrap();
    wrong.dir = manifest::release_dir("Video", "1.0.2", PLATFORM_WINDOWS);
    assert!(matches!(stage::download_with(&p, &t, "stable", &wrong, &mut |_, _| {}), Err(Error::HashMismatch(_))));
    assert!(stage::staged_in(&p, "Video").unwrap().version == "1.0.1", "incomplete download isn't offered");

    // apply
    lifecycle::apply(&p, "Video", &inst, None, None, &mut log).unwrap();
    assert_eq!(std::fs::read(inst.join("GalaxyVideo.exe")).unwrap(), b"video v2");
    assert_eq!(std::fs::read(inst.join("GalaxyVideo.exe.old")).unwrap(), b"video v1");
    assert!(inst.join("new.dll").exists());
    assert!(lifecycle::pending(&p, "Video").is_some());
    assert!(lifecycle::can_roll_back(&p, "Video", "1.0.1"));
    assert!(!p.ready().exists(), "nothing left to install");

    // the new version fails to start twice → the third start asks for a rollback
    assert_eq!(lifecycle::start_check(&p, "Video", "1.0.1"), Start::Normal);
    assert_eq!(lifecycle::start_check(&p, "Video", "1.0.1"), Start::Normal);
    assert_eq!(lifecycle::start_check(&p, "Video", "1.0.1"), Start::RollBack);

    lifecycle::rollback(&p, "Video", None, None, &mut log).unwrap();
    assert_eq!(std::fs::read(inst.join("GalaxyVideo.exe")).unwrap(), b"video v1");
    assert!(!inst.join("new.dll").exists(), "files the update added are removed");
    assert!(lifecycle::pending(&p, "Video").is_none());
    assert_eq!(lifecycle::installed(&p, "Video").unwrap().version, "1.0.0");
    assert!(m.update_for("Video", PLATFORM_WINDOWS, "1.0.0", &stage::skipped(&p, "Video")).is_none(), "bad version not offered again");
    assert!(lifecycle::rollback(&p, "Video", None, None, &mut log).is_err(), "only one step back");
}

#[test]
fn publish_takes_only_the_apps_own_files() {
    for f in ["GalaxyFiles.exe", "galaxyfiles.EXE", "libunwind.dll", "WebView2Loader.dll", "HOW TO USE.md", "LICENSE.txt", "Virtual Display Driver LICENSE.txt",
        "THIRD-PARTY-NOTICES.txt", "THIRD-PARTY.txt", "SOURCE.txt", "GalaxyFiles-source.tar.gz", "GalaxyFiles.com"] { assert!(publish::is_release_file(f, "Files"), "{f}"); }
    for f in ["GalaxyFiles 0.2.6 backup.exe", "GalaxyFiles.exe.old", "GalaxyFiles.new.exe", "GalaxyVideo.exe", "GalaxyFiles update.bat", "setup.log", "old backup.dll",
        "libunwind.dll.old", "GalaxyPlay-source.tar.gz", ".hidden.dll", "notes.md", "update.json"] { assert!(!publish::is_release_file(f, "Files"), "{f}"); }

    let d = tmp("ownfiles");
    let p = Paths::at(d.join("data"));
    write(&p.config(), br#"{"user":"maxmuster","lan_host":"192.168.7.20","key_file":"home_key"}"#);
    let server = d.join("galaxy-studio");
    let t = Transport::Local(server.clone());
    let src = d.join("GalaxyFiles");
    write(&src.join("GalaxyFiles.exe"), b"program");
    write(&src.join("HOW TO USE.md"), b"help");
    // the leftovers hold a private detail: they're neither uploaded nor in the way
    for f in ["backup-0.2.4/GalaxyFiles.exe", "backup 0.2.5/HOW TO USE.md", "backup-before-0.2.6/a.txt", "GalaxyFiles 0.2.6 backup.exe", "GalaxyFiles.exe.old", "GalaxyFiles.new.exe", "x.log"] {
        write(&src.join(f), b"ssh maxmuster@192.168.7.20");
    }
    let mut said = vec![];
    let rel = publish::publish(&p, &t, &opts(&src, "Files", "0.3.0"), &mut |m| said.push(m.to_string())).unwrap();
    assert_eq!(rel.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["GalaxyFiles.exe", "HOW TO USE.md"]);
    assert_eq!(std::fs::read_dir(server.join(on_server("Files", "0.3.0"))).unwrap().count(), 2);
    assert!(said.iter().any(|m| m.contains("left out") && m.contains("backup-0.2.4") && m.contains("GalaxyFiles.new.exe")), "{said:?}");

    // a detail in a release file, or in the note, stops it before anything is uploaded
    let list = std::fs::read(server.join(list_file())).unwrap();
    write(&src.join("HOW TO USE.md"), b"ssh -i home_key");
    let mut o = opts(&src, "Files", "0.3.1");
    o.force = true;
    let e = publish::publish(&p, &t, &o, &mut |_| {}).unwrap_err().to_string();
    assert!(e.contains("HOW TO USE.md contains the SSH key file name") && !e.contains("home_key"), "{e}");
    write(&src.join("HOW TO USE.md"), b"help");
    o.notes = "for maxmuster".into();
    assert!(publish::publish(&p, &t, &o, &mut |_| {}).is_err());
    assert!(!server.join(on_server("Files", "0.3.1")).exists() && std::fs::read(server.join(list_file())).unwrap() == list);
    // --complete: leftovers stop it
    let mut o = opts(&src, "Files", "0.3.2");
    o.complete = true;
    let e = publish::publish(&p, &t, &o, &mut |_| {}).unwrap_err().to_string();
    assert!(e.contains("backup-0.2.4/") && e.contains("x.log"), "{e}");
    // the wrong folder
    assert!(publish::publish(&p, &t, &opts(&src, "Video", "9.0.0"), &mut |_| {}).is_err());
}

/// Cosmos Write and Cosmos Taskbar ship subfolders: they go up, come down and are installed in place.
#[test]
fn subfolders_that_ship_arrive_in_place() {
    let d = tmp("subfolders");
    let p = Paths::at(d.join("data"));
    let t = Transport::Local(d.join("galaxy-studio"));
    let write_files = ["GalaxyWrite.exe", "german/de.aff", "german/de.dic", "german/de_rules.bin", "german/de_tokenizer.bin", "licences/GPL-3.0.txt", "licences/README.txt"];
    let bar_files = ["GalaxyShellGuard.exe", "GalaxyTaskbar.exe", "identity/AppxManifest.xml", "identity/Assets/Square150x150Logo.png", "identity/Assets/Square44x44Logo.png", "identity/Assets/StoreLogo.png", "identity/install-identity.ps1"];
    for (app, files) in [("Write", &write_files[..]), ("Taskbar", &bar_files[..])] {
        let src = d.join(format!("new-{app}"));
        for f in files { write(&src.join(f), format!("new {f}").as_bytes()); }
        let mut o = opts(&src, app, "2.0.0");
        o.complete = true;
        let rel = publish::publish(&p, &t, &o, &mut |_| {}).unwrap();
        assert_eq!(rel.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), files);

        // installed: one old file in the subfolder, the others missing
        let inst = d.join(format!("Galaxy{app}"));
        write(&inst.join(files[0]), b"old");
        write(&inst.join(files[1]), b"old");
        stage::download_with(&p, &t, "stable", &rel, &mut |_, _| {}).unwrap();
        lifecycle::apply(&p, app, &inst, None, None, &mut |_| {}).unwrap();
        for f in files { assert_eq!(std::fs::read_to_string(inst.join(f)).unwrap(), format!("new {f}"), "{app}"); }

        // anything else in there is no part of it
        write(&src.join(files[1]).with_file_name("notes.md"), b"x");
        assert!(publish::publish(&p, &t, &publish::Options { version: "2.0.1".into(), ..o }, &mut |_| {}).is_err());
    }
    assert!(!publish::is_release_file("german/de.dic", "Files") && !publish::is_release_file("backup-1/GalaxyWrite.exe", "Write") && !publish::is_release_file("licences/x/a.txt", "Write"));
}

#[test]
fn publish_prunes_old_versions() {
    let d = tmp("prune");
    let p = Paths::at(d.join("data"));
    let server = d.join("galaxy-studio");
    let t = Transport::Local(server.clone());
    let src = d.join("build");
    write(&src.join("GalaxyFiles.exe"), b"x");
    for v in ["1.0.0", "1.0.1", "1.0.2"] { publish::publish(&p, &t, &opts(&src, "Files", v), &mut |_| {}).unwrap(); }
    // an Android release of the same app is a separate line and stays
    let apk = d.join("GalaxyFiles.apk");
    write(&apk, b"apk");
    let mut a = opts(&apk, "Files", "0.9.0");
    a.platform = PLATFORM_ANDROID.into();
    publish::publish(&p, &t, &a, &mut |_| {}).unwrap();
    let mut left: Vec<String> = std::fs::read_dir(server.join("stable/Files")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, ["0.9.0-android".to_string(), format!("1.0.1{0}", manifest::dir_suffix(PLATFORM_WINDOWS)), format!("1.0.2{0}", manifest::dir_suffix(PLATFORM_WINDOWS))]);
    let find = |platform: &str| manifest::parse(&std::fs::read(server.join("stable").join(manifest::list_name(platform))).unwrap()).unwrap().find("Files", platform).map(|r| r.version.clone());
    assert_eq!((find(PLATFORM_WINDOWS).as_deref(), find(PLATFORM_ANDROID).as_deref()), (Some("1.0.2"), Some("0.9.0")));
    assert!(t.remove_release_dir("stable/Files").is_err(), "never deletes more than one release folder");
}

#[test]
fn started_ok_clears_pending() {
    let d = tmp("ok");
    let p = Paths::at(&d);
    galaxy_update::paths::write_json(&p.app("Video").join("pending.json"), &lifecycle::Pending { version: "1.0.1".into(), from_version: "1.0.0".into(), attempts: 1, since: 0 }).unwrap();
    std::fs::create_dir_all(p.stage("Video", "1.0.1")).unwrap();
    lifecycle::mark_ok(&p, "Video", "1.0.1");
    assert!(lifecycle::pending(&p, "Video").is_none());
    assert_eq!(lifecycle::last_good(&p, "Video").unwrap().version, "1.0.1");
    assert!(!p.stage("Video", "1.0.1").exists(), "old downloads are tidied");
    // a pending marker for another version doesn't count this start
    galaxy_update::paths::write_json(&p.app("Video").join("pending.json"), &lifecycle::Pending { version: "9.9".into(), from_version: "1.0.0".into(), attempts: 5, since: 0 }).unwrap();
    assert_eq!(lifecycle::start_check(&p, "Video", "1.0.1"), Start::Normal);
    assert!(lifecycle::pending(&p, "Video").is_none());
}

// ---------------------------------------------------------------- Android

#[test]
fn android_check() {
    let d = tmp("android");
    let mut m = Manifest::empty("stable");
    let apk = b"PK fake apk";
    m.upsert(Release {
        app: "Link".into(), platform: PLATFORM_ANDROID.into(), version: "1.2.0".into(), dir: manifest::release_dir("Link", "1.2.0", PLATFORM_ANDROID),
        notes: "Calendar sync".into(), published: 1, package: Some("com.galaxystudio.link".into()), version_code: Some(12),
        files: vec![FileEntry { path: "GalaxyLink.apk".into(), size: apk.len() as u64, sha256: manifest::sha256_hex(apk) }],
    });
    let bytes = m.to_bytes();
    std::fs::write(d.join("m.json"), &bytes).unwrap();
    std::fs::write(d.join("m.sig"), manifest::sign(&bytes, &SEED)).unwrap();
    std::fs::write(d.join("x.apk"), apk).unwrap();
    let s = |p: &str| d.join(p).display().to_string();
    let base = "https://updates.example.com/galaxy-studio";
    assert_eq!(android::manifest_url(base, "stable"), "https://updates.example.com/galaxy-studio/stable/manifest.json");
    let r = android::check_files_with(&s("m.json"), &s("m.sig"), "Link", "1.1.0", base, "stable", &test_public());
    let parts: Vec<&str> = r.split('\t').collect();
    assert_eq!(parts[0], "OK", "{r}");
    assert_eq!(parts[1], "1.2.0");
    assert_eq!(parts[2], "https://updates.example.com/galaxy-studio/stable/Link/1.2.0-android/GalaxyLink.apk");
    assert!(android::verify_file(&s("x.apk"), parts[3]));
    assert_eq!(android::check_files_with(&s("m.json"), &s("m.sig"), "Link", "1.2.0", base, "stable", &test_public()), "");
    assert!(android::check_files(&s("m.json"), &s("m.sig"), "Link", "1.1.0", base, "stable").starts_with("ERR\t"), "wrong key");
    std::fs::write(d.join("m.sig"), manifest::sign(&bytes, &[3u8; 32])).unwrap();
    assert!(android::check_files_with(&s("m.json"), &s("m.sig"), "Link", "1.1.0", base, "stable", &test_public()).starts_with("ERR\t"));
}

// ---------------------------------------------------------------- the real CLI, dry run

#[test]
fn cli_publish_dry_run() {
    let d = tmp("cli");
    let rel = d.join("build");
    write(&rel.join("GalaxyVideo.exe"), b"exe");
    let root = d.join("galaxy-studio");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_GalaxyUpdate"))
        .env("LOCALAPPDATA", d.join("appdata"))
        .args(["--publish", rel.to_str().unwrap(), "--app", "Video", "--version", "1.0.1", "--notes", "Faster export", "--local-root", root.to_str().unwrap()])
        .output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("Dry run"));
    assert!(text.contains("no signing key"), "{text}");
    assert!(root.join(format!("{}.sig", list_file())).exists());
    assert!(root.join(on_server("Video", "1.0.1")).join("GalaxyVideo.exe").exists());
    assert!(!d.join("appdata/GalaxyStudio/Publish/signing.key").exists());
}

#[test]
fn defaults_hold_nothing_private() {
    let c = galaxy_update::Config::default();
    // the server's name comes from the build (COSMOS_UPDATE_HOST) or from the settings, never from the source
    let host = option_env!("COSMOS_UPDATE_HOST").unwrap_or("");
    assert_eq!(c.host, host);
    assert!([&c.user, &c.lan_host, &c.folder, &c.key_file].iter().all(|s| s.is_empty()));
    assert_eq!(c.https_base, if host.is_empty() { String::new() } else { format!("https://{host}/galaxy-studio/") });
    // publishing without settings says so, instead of trying something
    assert!(matches!(Transport::from_config(&c), Err(Error::NotSetUp(_))));
    // an update.json with every value (the laptop's) is used exactly as written
    let d = tmp("config");
    let p = Paths::at(&d);
    write(&p.config(), br#"{"host":"h.example","lan_host":"192.0.2.10","user":"u","port":2222,"folder":"/srv/site/galaxy-studio","key_file":"k","https_base":"https://h.example/galaxy-studio/","channel":"beta","auto":false}"#);
    let c = galaxy_update::Config::load_from(&p);
    assert_eq!((c.host.as_str(), c.lan_host.as_str(), c.user.as_str(), c.port, c.folder.as_str(), c.key_file.as_str(), c.channel.as_str(), c.auto),
        ("h.example", "192.0.2.10", "u", 2222, "/srv/site/galaxy-studio", "k", "beta", false));
}

#[test]
fn key_file_lookup_by_name_only() {
    let d = tmp("ssh");
    let ssh = d.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    // SAFETY of the env change: only this test reads USERPROFILE/HOME via ssh_key
    unsafe { std::env::set_var("USERPROFILE", &d); }
    write(&ssh.join("server_laptop"), b"not a real key");
    write(&ssh.join("server_laptop.pub"), b"pub");
    assert_eq!(galaxy_update::paths::find_ssh_key("server"), Some(ssh.join("server_laptop")));
    write(&ssh.join("server"), b"exact");
    assert_eq!(galaxy_update::paths::find_ssh_key("server"), Some(ssh.join("server")));
    std::fs::remove_file(ssh.join("server")).unwrap();
    write(&ssh.join("old_server"), b"two candidates");
    assert_eq!(galaxy_update::paths::find_ssh_key("server"), None, "ambiguous: don't guess");
}

#[test]
fn the_access_code_only_goes_over_checked_connections() {
    let c = Config { github: String::new(), host: "h.example".into(), https_base: "https://h.example/galaxy-studio/".into(), lan_host: "192.0.2.10".into(), ..Config::default() };
    let ways: Vec<(String, bool)> = transport::web_candidates(&c).iter().map(|w| (w.describe(), w.verified())).collect();
    assert!(transport::web_candidates(&c).iter().all(|w| w.takes_code() == w.verified()));
    assert_eq!(ways.iter().map(|w| w.1).collect::<Vec<_>>(), [true, false, false, true], "{ways:?}");
    assert!(ways[1].0.starts_with("https://192.0.2.10/") && ways[2].0.starts_with("http://"));
}

// ---------------------------------------------------------------- bug hunt, 1.3.4

/// Two apps with the settings open: each changes one thing, neither undoes the other.
#[test]
fn settings_changes_dont_overwrite_each_other() {
    let p = Paths::at(tmp("cfg-change"));
    Config::change(&p, |c| c.auto = false).unwrap();
    let old_copy = Config::load_from(&p);
    Config::change(&p, |c| c.lan_host = "10.0.0.9".into()).unwrap();
    assert!(old_copy.lan_host.is_empty());
    let c = Config::change(&p, |c| c.channel = "beta".into()).unwrap();
    assert_eq!((c.auto, c.lan_host.as_str(), c.channel.as_str()), (false, "10.0.0.9", "beta"));
    assert_eq!(Config::load_from(&p), c);
    // a damaged file is kept aside, not silently replaced
    std::fs::write(p.config(), b"{\"host\": ").unwrap();
    Config::change(&p, |c| c.auto = false).unwrap();
    assert_eq!(std::fs::read(p.root.join("update.json.damaged")).unwrap(), b"{\"host\": ");
}

/// A backup or test copy of an app that is started doesn't become "the installed app".
#[test]
fn copies_dont_take_over() {
    let d = tmp("copies");
    let p = Paths::at(d.join("data"));
    let real = d.join("GalaxyPhoto").join("GalaxyPhoto.exe");
    let copy = d.join("GalaxyPhoto").join("backup-1.0").join("GalaxyPhoto.exe");
    write(&real, b"x");
    write(&copy, b"x");
    assert!(!lifecycle::is_copy(&p, "Photo", &copy), "the only one known");
    lifecycle::record_installed(&p, "Photo", "1.1.0", &real);
    assert!(lifecycle::is_copy(&p, "Photo", &copy));
    assert!(!lifecycle::is_copy(&p, "Photo", &real));
    // moved: the recorded one is gone
    std::fs::remove_file(&real).unwrap();
    assert!(!lifecycle::is_copy(&p, "Photo", &copy));
}

fn stage_release(p: &Paths, rel: &Release, files: &[(&str, &[u8])]) {
    for (f, b) in files { write(&p.stage(&rel.app, &rel.version).join(f), b); }
    galaxy_update::paths::write_json(&p.stage(&rel.app, &rel.version).join("release.json"), rel).unwrap();
}

/// The PC goes off between taking the old program away and putting the new one there.
#[test]
fn an_interrupted_install_is_undone() {
    let d = tmp("power-cut");
    let p = Paths::at(d.join("data"));
    let inst = d.join("GalaxyPhoto");
    let exe = inst.join("GalaxyPhoto.exe");
    write(&inst.join("GalaxyPhoto.exe.old"), b"1.0 exe");
    write(&inst.join("libunwind.dll"), b"1.0 dll");
    write(&inst.join("new.dll"), b"1.1 half");
    let rec = lifecycle::LastApply { app: "Photo".into(), version: "1.1.0".into(), from_version: "1.0.0".into(), install_dir: inst.clone(), exe: exe.clone(),
        files: vec!["GalaxyPhoto.exe".into(), "libunwind.dll".into()], created: vec!["new.dll".into()], at: 5, rolled_back: false };
    galaxy_update::paths::write_json(&p.app("Photo").join("applying.json"), &rec).unwrap();
    // the lock of the process that is gone doesn't block it
    std::fs::write(p.app("Photo").join("busy.lock"), "4194305").unwrap();
    lifecycle::recover_all(&p);
    assert_eq!(std::fs::read(&exe).unwrap(), b"1.0 exe");
    assert_eq!(std::fs::read(inst.join("libunwind.dll")).unwrap(), b"1.0 dll");
    assert!(!inst.join("new.dll").exists() && !p.app("Photo").join("applying.json").exists() && !p.app("Photo").join("busy.lock").exists());
}

/// A file that can't be replaced: everything is as before, also the files already swapped.
#[test]
fn a_failed_install_changes_nothing() {
    let d = tmp("failed-install");
    let p = Paths::at(d.join("data"));
    let inst = d.join("GalaxyPhoto");
    write(&inst.join("GalaxyPhoto.exe"), b"old exe");
    write(&inst.join("sub"), b"a file where the release has a folder");
    lifecycle::record_installed(&p, "Photo", "1.0.0", &inst.join("GalaxyPhoto.exe"));
    let files: [(&str, &[u8]); 2] = [("GalaxyPhoto.exe", b"new exe"), ("sub/a.dll", b"dll")];
    stage_release(&p, &release("Photo", "1.1.0", &files), &files);
    let e = lifecycle::apply(&p, "Photo", &inst, None, None, &mut |_| {}).unwrap_err().to_string();
    assert!(e.contains("Nothing was changed"), "{e}");
    assert_eq!(std::fs::read(inst.join("GalaxyPhoto.exe")).unwrap(), b"old exe");
    assert!(!p.app("Photo").join("applying.json").exists());
    assert!(!lifecycle::can_roll_back(&p, "Photo", "1.0.0"));
}

/// The app was closed for "Restart to update" and the download turns out damaged: it opens again.
#[cfg(unix)]
#[test]
fn a_failed_restart_to_update_opens_the_app_again() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("reopen");
    let p = Paths::at(d.join("data"));
    let inst = d.join("GalaxyPhoto");
    let exe = inst.join("GalaxyPhoto.exe");
    write(&exe, b"#!/bin/sh\ntouch opened\n");
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    lifecycle::record_installed(&p, "Photo", "1.0.0", &exe);
    stage_release(&p, &release("Photo", "1.1.0", &[("GalaxyPhoto.exe", b"signed")]), &[("GalaxyPhoto.exe", b"changed")]);
    let r = lifecycle::Restart { exe: exe.clone(), args: vec![] };
    assert!(matches!(lifecycle::apply(&p, "Photo", &inst, None, Some(r), &mut |_| {}), Err(Error::HashMismatch(_))));
    for _ in 0..50 { if inst.join("opened").exists() { return; } std::thread::sleep(Duration::from_millis(100)); }
    panic!("not opened again");
}

#[test]
fn galaxy_update_swaps_all_its_files_or_none() {
    let d = tmp("self");
    let p = Paths::at(d.join("data"));
    let inst = d.join("GalaxyUpdate");
    write(&inst.join("GalaxyUpdate.exe"), b"1");
    write(&inst.join("GalaxyUpdate.exe.old"), b"0");
    let bad: [(&str, &[u8]); 2] = [("GalaxyUpdate.exe", b"2"), ("GalaxyUpdate.exe/x.dll", b"d")];
    let rel = release("Update", "2.0.0", &bad);
    // the second file can't go there; the first one comes back
    std::fs::create_dir_all(p.stage("Update", "2.0.0")).unwrap();
    assert!(lifecycle::install_self(&p, &rel, &inst).is_err());
    assert_eq!(std::fs::read(inst.join("GalaxyUpdate.exe")).unwrap(), b"1");
    let good: [(&str, &[u8]); 2] = [("GalaxyUpdate.exe", b"2"), ("a.dll", b"d")];
    let rel = release("Update", "2.0.1", &good);
    stage_release(&p, &rel, &good);
    lifecycle::install_self(&p, &rel, &inst).unwrap();
    assert_eq!(std::fs::read(inst.join("GalaxyUpdate.exe")).unwrap(), b"2");
    assert_eq!(std::fs::read(inst.join("GalaxyUpdate.exe.old")).unwrap(), b"1");
}

/// Several apps published at the same moment: every one of them is in the list afterwards.
#[test]
fn publishing_at_the_same_time_keeps_every_app() {
    let d = tmp("parallel");
    let p = Paths::at(d.join("data"));
    let root = d.join("galaxy-studio");
    let apps = ["Files", "Photo", "Mail", "Chat", "Play", "Music"];
    std::thread::scope(|s| for app in apps {
        let (p, root, d) = (&p, &root, &d);
        s.spawn(move || {
            let src = d.join(format!("src-{app}"));
            write(&src.join(format!("Galaxy{app}.exe")), app.as_bytes());
            publish::publish(p, &Transport::Local(root.clone()), &opts(&src, app, "1.0.0"), &mut |_| {}).unwrap();
        });
    });
    let m = manifest::parse(&std::fs::read(root.join(list_file())).unwrap()).unwrap();
    assert_eq!(m.releases.len(), apps.len());
}

/// An x64 build published without `--platform windows-x64` would land on the laptop and never start.
#[test]
fn builds_for_the_other_processor_are_refused() {
    let d = tmp("processor");
    let p = Paths::at(d.join("data"));
    let pe = |machine: u16| { let mut b = vec![0u8; 80]; b[..2].copy_from_slice(b"MZ"); b[60] = 64; b[64..68].copy_from_slice(b"PE\0\0"); b[68..70].copy_from_slice(&machine.to_le_bytes()); b };
    let src = d.join("src");
    write(&src.join("GalaxyPhoto.exe"), &pe(0x8664));
    let t = Transport::Local(d.join("galaxy-studio"));
    let mut o = opts(&src, "Photo", "1.0.0");
    o.platform = manifest::PLATFORM_WINDOWS_ARM64.into();
    let e = publish::publish(&p, &t, &o, &mut |_| {}).unwrap_err().to_string();
    assert!(e.contains("built for windows-x64"), "{e}");
    assert!(!d.join("galaxy-studio/stable").exists());
    o.platform = manifest::PLATFORM_WINDOWS_X64.into();
    publish::publish(&p, &t, &o, &mut |_| {}).unwrap();
}

/// installed.json names a backup copy (written by an older updater): the app in its own folder counts.
#[test]
fn a_recorded_backup_copy_is_corrected() {
    let root = tmp("healed");
    let p = Paths::at(root.join("data"));
    let real = root.join("GalaxyVideo").join("GalaxyVideo.exe");
    let backup = root.join("GalaxyVideo").join("backup 1.5.1").join("GalaxyVideo.exe");
    write(&backup, b"old");
    lifecycle::record_installed(&p, "Video", "1.5.2", &backup);
    assert_eq!(galaxy_update::suite::exe_path(&p, &root, "Video"), backup, "the only one there is");
    write(&real, b"GalaxyVideo new");
    assert_eq!(galaxy_update::suite::exe_path(&p, &root, "Video"), real);
    let rel = release("Video", "1.5.2", &[("GalaxyVideo.exe", b"GalaxyVideo new")]);
    assert_eq!(galaxy_update::exe_version::reconcile(&p, "Video", &real, &[&rel]).as_deref(), Some("1.5.2"));
    assert_eq!(lifecycle::installed(&p, "Video").unwrap().exe, real);
}

/// Cosmos AI (id Chat) comes with a writing helper and its engine; no other app may.
#[test]
fn galaxy_ai_brings_its_helper_programs() {
    assert_eq!(galaxy_update::suite::display_name("Chat"), "Cosmos AI");
    for f in ["GalaxyChat.exe", "GalaxyAI.exe", "GalaxyAIEngine.exe", "GalaxyAIEngineNPU.exe", "LICENSES.txt", "WebView2Loader.dll", "HOW TO USE.md"] {
        assert!(publish::is_release_file(f, "Chat"), "{f}");
    }
    for f in ["GalaxyAI.exe.old", "GalaxyAI.new.exe", "chattest.exe"] { assert!(!publish::is_release_file(f, "Chat"), "{f}"); }
    assert!(!publish::is_release_file("GalaxyAI.exe", "Photo"));
}

/// Windows signs in with GalaxyShellGuard.exe while Cosmos Shell is on: it comes with the taskbar and
/// must never be missing afterwards, also after going back to a version that didn't have it.
#[test]
fn the_shell_guard_comes_with_the_taskbar_and_stays() {
    let d = tmp("guard");
    let p = Paths::at(d.join("data"));
    let t = Transport::Local(d.join("www"));
    let (src, inst) = (d.join("build"), d.join("suite/GalaxyTaskbar"));
    let (exe, guard) = (inst.join("GalaxyTaskbar.exe"), inst.join("GalaxyShellGuard.exe"));
    let read = |f: &Path| std::fs::read_to_string(f).unwrap();
    assert!(!publish::is_release_file("GalaxyShellGuard.exe", "Files") && !publish::is_release_file("GalaxyShellGuard.new.exe", "Taskbar"));
    write(&exe, b"taskbar 27");
    lifecycle::record_installed(&p, "Taskbar", "0.3.27", &exe);
    let update = |v: &str, bar: &[u8], g: &[u8]| {
        write(&src.join("GalaxyTaskbar.exe"), bar);
        write(&src.join("GalaxyShellGuard.exe"), g);
        let rel = publish::publish(&p, &t, &publish::Options { complete: true, ..opts(&src, "Taskbar", v) }, &mut |_| {}).unwrap();
        assert!(rel.files.iter().any(|f| f.path == "GalaxyShellGuard.exe"));
        stage::download_with(&p, &t, "stable", &rel, &mut |_, _| {}).unwrap();
        lifecycle::apply(&p, "Taskbar", &inst, None, None, &mut |_| {}).unwrap();
    };

    // without the guard it isn't published any more
    write(&src.join("GalaxyTaskbar.exe"), b"taskbar 28");
    assert!(publish::publish(&p, &t, &opts(&src, "Taskbar", "0.3.28"), &mut |_| {}).unwrap_err().to_string().contains("GalaxyShellGuard.exe isn't in"));

    // it arrives with 0.3.28 and stays when that is taken back
    update("0.3.28", b"taskbar 28", b"guard 1");
    assert_eq!((read(&exe), read(&guard)), ("taskbar 28".into(), "guard 1".into()));
    lifecycle::rollback(&p, "Taskbar", None, None, &mut |_| {}).unwrap();
    assert_eq!((read(&exe), read(&guard)), ("taskbar 27".into(), "guard 1".into()));

    // a new guard replaces it in one step, and nothing is left lying around
    update("0.3.29", b"taskbar 29", b"guard 2");
    assert_eq!((read(&exe), read(&guard)), ("taskbar 29".into(), "guard 2".into()));
    assert!(!inst.join("GalaxyShellGuard.exe.part").exists() && !inst.join("GalaxyShellGuard.exe.old").exists());
    lifecycle::rollback(&p, "Taskbar", None, None, &mut |_| {}).unwrap();
    assert_eq!((read(&exe), read(&guard)), ("taskbar 27".into(), "guard 2".into()));

    // an update that fails (the exe can't be replaced) leaves a working pair too
    std::fs::remove_file(&exe).unwrap();
    write(&exe.join("x"), b"");
    write(&src.join("GalaxyTaskbar.exe"), b"taskbar 30");
    let rel = publish::publish(&p, &t, &opts(&src, "Taskbar", "0.3.30"), &mut |_| {}).unwrap();
    stage::download_with(&p, &t, "stable", &rel, &mut |_, _| {}).unwrap();
    write(&inst.join("GalaxyTaskbar.exe.old/x"), b"");
    assert!(lifecycle::apply(&p, "Taskbar", &inst, None, None, &mut |_| {}).is_err());
    assert_eq!(read(&guard), "guard 2");
}

/// Going back with a record written by Cosmos Update 1.3.8 or older, which listed the guard as an added file.
#[test]
fn an_older_record_doesnt_take_the_shell_guard_away() {
    let d = tmp("guard-old-record");
    let p = Paths::at(d.join("data"));
    let inst = d.join("suite/GalaxyTaskbar");
    write(&inst.join("GalaxyTaskbar.exe"), b"new");
    write(&inst.join("GalaxyTaskbar.exe.old"), b"old");
    write(&inst.join("GalaxyShellGuard.exe"), b"guard");
    let rec = lifecycle::LastApply { app: "Taskbar".into(), version: "0.3.28".into(), from_version: "0.3.27".into(), install_dir: inst.clone(), exe: inst.join("GalaxyTaskbar.exe"),
        files: vec!["GalaxyTaskbar.exe".into()], created: vec!["GalaxyShellGuard.exe".into()], at: 1, rolled_back: false };
    galaxy_update::paths::write_json(&p.app("Taskbar").join("last_apply.json"), &rec).unwrap();
    lifecycle::rollback(&p, "Taskbar", None, None, &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(inst.join("GalaxyTaskbar.exe")).unwrap(), b"old");
    assert_eq!(std::fs::read(inst.join("GalaxyShellGuard.exe")).unwrap(), b"guard");
}

/// The hand-copied way: GalaxyTaskbar.new.exe with GalaxyShellGuard.new.exe next to it.
#[test]
fn a_copied_guard_is_installed_with_the_taskbar() {
    let d = tmp("guard-copied");
    let p = Paths::at(d.join("data"));
    let exe = d.join("suite/GalaxyTaskbar/GalaxyTaskbar.exe");
    write(&exe, b"old");
    write(&exe.with_file_name("GalaxyTaskbar.new.exe"), b"new");
    write(&exe.with_file_name("GalaxyShellGuard.new.exe"), b"guard");
    let s = galaxy_update::sideload::detect("Taskbar", &exe, std::time::SystemTime::now() + Duration::from_secs(60)).unwrap();
    galaxy_update::sideload::install(&p, &s, None).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"new");
    assert_eq!(std::fs::read(exe.with_file_name("GalaxyShellGuard.exe")).unwrap(), b"guard");
    assert!(!exe.with_file_name("GalaxyShellGuard.new.exe").exists());
}
