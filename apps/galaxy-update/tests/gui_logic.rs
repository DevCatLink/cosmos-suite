//! Tests for what the Cosmos Update window builds on: the winget table parser, version compare,
//! the status.json writer, side-loaded `.new.exe` detection/installation, row status, the web
//! addresses and "first verified source wins".
//! Run on the build box: `cd /tmp && cargo test --manifest-path apps/galaxy-update/Cargo.toml`

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use galaxy_update::manifest::{self, FileEntry, Manifest, PLATFORM_WINDOWS, Release};
use galaxy_update::status::{self, StatusApp, StatusFile};
use galaxy_update::suite::{self, RowInput, Status};
use galaxy_update::transport::{self, Transport};
use galaxy_update::version::newer;
use galaxy_update::winget::{self, Package};
use galaxy_update::exe_version::{self, Source};
use galaxy_update::{Config, Error, Paths, lifecycle, sideload};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gu-gui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const SEED: [u8; 32] = [7u8; 32];

fn release(app: &str, v: &str, notes: &str) -> Release {
    Release {
        app: app.into(), platform: PLATFORM_WINDOWS.into(), version: v.into(), dir: manifest::release_dir(app, v, PLATFORM_WINDOWS),
        notes: notes.into(), published: 1, package: None, version_code: None,
        files: vec![FileEntry { path: format!("Galaxy{app}.exe"), size: 3, sha256: manifest::sha256_hex(b"exe") }],
    }
}

// ---------------------------------------------------------------- winget

const EN: &str = "   - \r   \\ \r   | \r                                                                                                                        \r\
Name                               Id                              Version          Available        Source\n\
------------------------------------------------------------------------------------------------------------\n\
Microsoft Edge                     Microsoft.Edge                  120.0.2210.91    120.0.2210.121   winget\n\
Git                                Git.Git                         2.42.0.2         2.43.0           winget\n\
Samsung Settings                   9P2TBWSHK6HJ                    Unknown          1.5.12.0         msstore\n\
Samsung Notes                      9NBLGGH43VHV                    4.3.1.0          4.3.2.0          msstore\n\
Galaxy Buds                        SAMSUNG.GalaxyBuds              < 2.1            2.2.0            winget\n\
Microsoft Visual C++ 2015-2022 Re… Microsoft.VCRedist.2015+.x64    14.36.32532.0    14.38.33130.0    winget\n\
6 upgrades available.\n\
\n\
The following packages have an upgrade available, but require explicit targeting for upgrade:\n\
Name     Id              Version Available Source\n\
-------------------------------------------------\n\
Spotify  Spotify.Spotify 1.2.25  1.2.26    winget\n";

#[test]
fn winget_parses_english_table() {
    let v = winget::parse_upgrade(&winget::clean(EN.as_bytes()));
    let ids: Vec<&str> = v.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["Microsoft.Edge", "Git.Git", "9P2TBWSHK6HJ", "9NBLGGH43VHV", "SAMSUNG.GalaxyBuds", "Microsoft.VCRedist.2015+.x64", "Spotify.Spotify"]);
    let edge = &v[0];
    assert_eq!((edge.name.as_str(), edge.version.as_str(), edge.available.as_str(), edge.source.as_str()), ("Microsoft Edge", "120.0.2210.91", "120.0.2210.121", "winget"));
    assert!(edge.in_update_all());
    let settings = &v[2];
    assert!(settings.from_store() && settings.protected() && settings.unknown_version() && !settings.in_update_all());
    assert!(v[3].protected(), "Samsung Notes is protected");
    let buds = &v[4];
    assert_eq!(buds.version, "< 2.1");
    assert!(buds.protected() && buds.updatable() && !buds.in_update_all(), "shown, updatable one by one, never in Update all");
    assert_eq!(v[5].name, "Microsoft Visual C++ 2015-2022 Re…");
    assert!(v[6].explicit && !v[6].in_update_all(), "pinned table");
}

#[test]
fn winget_parses_german_headers_and_noise() {
    let out = "\u{1b}[2K\r  ██████████████▒▒▒▒▒▒  1.00 MB / 2.00 MB\r\u{1b}[0m\n\
Name                Id                    Version     Verfügbar   Quelle\n\
------------------------------------------------------------------------\n\
7-Zip 23.01 (x64)   7zip.7zip             23.01       24.07       winget\n\
Notepad++           Notepad++.Notepad++   8.6         8.6.9       winget\n\
2 Aktualisierungen verfügbar.\n";
    let v = winget::parse_upgrade(&winget::clean(out.as_bytes()));
    assert_eq!(v.len(), 2);
    assert_eq!(v[0], Package { name: "7-Zip 23.01 (x64)".into(), id: "7zip.7zip".into(), version: "23.01".into(), available: "24.07".into(), source: "winget".into(), explicit: false });
    assert_eq!(v[1].id, "Notepad++.Notepad++");
}

#[test]
fn winget_handles_empty_and_odd_output() {
    assert!(winget::parse_upgrade("No installed package found matching input criteria.\n").is_empty());
    assert!(!winget::has_table("No available upgrade found.\n"));
    // a long name that pushed the columns out of line still parses (whitespace fallback)
    let out = "Name   Id   Version   Available   Source\n----------------------------------------\nA very long application name Vendor.App 1.0 2.0 winget\n";
    let v = winget::parse_upgrade(out);
    assert_eq!(v.len(), 1);
    assert_eq!((v[0].name.as_str(), v[0].id.as_str(), v[0].available.as_str()), ("A very long application name", "Vendor.App", "2.0"));
    // truncated ids can't be targeted
    let t = Package { name: "X".into(), id: "Microsoft.VCRedist.2015+.x6…".into(), version: "1".into(), available: "2".into(), source: "winget".into(), explicit: false };
    assert!(t.truncated() && !t.updatable() && winget::upgrade_args(&t, true).is_none());
    // Cosmos Studio's own packages are left out
    let g = "Name           Id                    Version Available Source\n--------------------------------------------------------\nGalaxy Video   GalaxyStudio.Video    1.0     1.1       winget\n";
    assert!(winget::parse_upgrade(g).is_empty());
}

#[test]
fn winget_commands() {
    let p = Package { name: "Git".into(), id: "Git.Git".into(), version: "Unknown".into(), available: "2.43.0".into(), source: "winget".into(), explicit: false };
    let a = winget::upgrade_args(&p, true).unwrap();
    assert_eq!(a, ["upgrade", "--id", "Git.Git", "--exact", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--source", "winget", "--include-unknown", "--disable-interactivity"]);
    assert!(!a.iter().any(|x| x == "--force"));
    assert!(!winget::list_args(true).iter().any(|x| x.contains("accept")), "listing never accepts anything");
    for bad in ["--force", "-x", "a b", "a;b", "", "a&b"] { assert!(!winget::valid_id(bad), "{bad}"); }
    assert_eq!(winget::format_exit(0x8A15002Bu32 as i32), "0x8A15002B");
    assert!(winget::explain_exit(0x8A15002Bu32 as i32).is_some());
    assert!(winget::protected("Samsung Settings Runtime") && winget::protected("samsung cloud") && winget::protected("Knox Matrix") && !winget::protected("Git"));
}

// ---------------------------------------------------------------- versions

#[test]
fn version_compare_for_rows() {
    assert!(newer("1.1.0", "1.0.1"));
    assert!(newer("0.2.0", "0.1.12"));
    assert!(newer("1.0.0", ""), "anything beats an unknown installed version");
    assert!(!newer("", "1.0.0"));
    assert!(!newer("1.0.0", "1.0.0"));
    assert!(newer("2.0.0", "2.0.0-beta.3"));
}

// ---------------------------------------------------------------- row status

#[test]
fn row_status() {
    let rel = release("Video", "1.2.0", "Faster export");
    let old = release("Video", "1.1.0", "");
    let base = RowInput { installed: Some("1.1.0"), exe_exists: true, checked: true, ..Default::default() };
    assert_eq!(suite::status(&base), Status::UpToDate);
    assert_eq!(suite::status(&RowInput { checked: false, ..base }), Status::Unknown);
    assert_eq!(suite::status(&RowInput { release: Some(&rel), ..base }), Status::UpdateAvailable { version: "1.2.0".into() });
    assert_eq!(suite::status(&RowInput { release: Some(&old), installed: Some("1.1.0"), ..base }), Status::UpToDate);
    let older = release("Video", "1.0.0", "");
    assert_eq!(suite::status(&RowInput { release: Some(&older), ..base }), Status::NewerThanServer { server: "1.0.0".into() }, "never a downgrade");
    assert_eq!(Status::NewerThanServer { server: "1.0.0".into() }.label(true), "Up to date (newer than published)");
    assert!(!Status::NewerThanServer { server: "1".into() }.actionable());
    assert_eq!(suite::status(&RowInput { release: Some(&rel), staged: Some(&rel), ..base }), Status::Downloaded { version: "1.2.0".into() });
    let skipped = vec!["1.2.0".to_string()];
    assert_eq!(suite::status(&RowInput { release: Some(&rel), skipped: &skipped, ..base }), Status::UpToDate, "rolled back versions aren't offered");
    assert_eq!(suite::status(&RowInput { sideload: true, release: Some(&rel), ..base }), Status::ReadyToInstall);
    assert_eq!(suite::status(&RowInput { exe_exists: false, installed: None, release: Some(&rel), ..base }), Status::NotInstalled { available: Some("1.2.0".into()) });
    assert_eq!(suite::status(&RowInput { signature_failed: true, checked: false, ..base }), Status::SignatureFailed);
    // a download stays installable even when today's list failed its signature
    assert_eq!(suite::status(&RowInput { signature_failed: true, staged: Some(&rel), ..base }), Status::Downloaded { version: "1.2.0".into() });
    assert!(Status::ReadyToInstall.actionable() && !Status::UpToDate.actionable());
    assert_eq!(Status::Downloaded { version: "1".into() }.label(true), "Downloaded – installs on restart");
}

// ---------------------------------------------------------------- status.json

fn galaxy(id: &str, v: &str) -> StatusApp { StatusApp { kind: "galaxy".into(), id: id.into(), name: format!("Cosmos {id}"), installed: "1.0".into(), available: v.into(), state: "available".into() } }
fn other(id: &str) -> StatusApp { StatusApp { kind: "other".into(), id: id.into(), name: id.into(), installed: "1".into(), available: "2".into(), state: "available".into() } }

#[test]
fn status_file_write_and_merge() {
    let root = tmp("status");
    let p = Paths::at(&root);
    let s = StatusFile::new(vec![galaxy("Video", "1.2"), galaxy("Mail", "0.3")], Some(vec![other("Git.Git")]), 100, Some(90), None);
    assert_eq!((s.updates_available, s.galaxy, s.other, s.checked_at, s.other_checked_at), (3, 2, 1, 100, 90));
    assert_eq!(s.headline(), "3 updates available");
    status::write(&p, &s).unwrap();
    assert!(root.join("Update").join("status.json").is_file());
    let back = status::read(&p).unwrap();
    assert_eq!(back, s);
    let j: serde_json::Value = serde_json::from_slice(&std::fs::read(status::path(&p)).unwrap()).unwrap();
    assert_eq!(j["updates_available"], 3);
    assert_eq!(j["apps"][0]["id"], "Video");
    // winget not checked this time: its part is kept
    let s2 = StatusFile::new(vec![galaxy("Video", "1.2")], None, 200, None, Some(&back));
    assert_eq!((s2.updates_available, s2.other, s2.other_checked_at), (2, 1, 90));
    // the fingerprint ignores order and changes with versions
    let a = StatusFile::new(vec![galaxy("Video", "1.2"), galaxy("Mail", "0.3")], None, 1, None, None);
    let b = StatusFile::new(vec![galaxy("Mail", "0.3"), galaxy("Video", "1.2")], None, 2, None, None);
    let c = StatusFile::new(vec![galaxy("Mail", "0.4"), galaxy("Video", "1.2")], None, 2, None, None);
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_ne!(a.fingerprint(), c.fingerprint());
    status::write_error(&p, "offline").unwrap();
    let e = status::read(&p).unwrap();
    assert_eq!((e.error.as_str(), e.updates_available), ("offline", 3));
    assert_eq!(status::headline(0), "Everything is up to date");
    assert_eq!(status::headline(1), "1 update available");
}

// ---------------------------------------------------------------- side-loaded builds

#[test]
fn sideload_detect_install_and_go_back() {
    let root = tmp("sideload");
    let p = Paths::at(root.join("data"));
    let dir = root.join("GalaxyVideo");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("GalaxyVideo.exe");
    std::fs::write(&exe, b"old").unwrap();
    assert_eq!(sideload::new_exe_of(&exe), dir.join("GalaxyVideo.new.exe"));
    let later = SystemTime::now() + Duration::from_secs(60);
    assert!(sideload::detect("Video", &exe, later).is_none(), "nothing waiting");
    std::fs::write(dir.join("GalaxyVideo.new.exe"), b"").unwrap();
    assert!(sideload::detect("Video", &exe, later).is_none(), "empty file ignored");
    std::fs::write(dir.join("GalaxyVideo.new.exe"), b"exe").unwrap();
    assert!(sideload::detect("Video", &exe, SystemTime::now()).is_none(), "still being copied");
    let s = sideload::detect("Video", &exe, later).expect("ready to install");
    assert_eq!(s.size, 3);
    // it's byte-for-byte the signed 1.2.0 exe
    assert!(sideload::matches_release(&s, &release("Video", "1.2.0", "")));
    let mut other = release("Video", "1.2.0", "");
    other.files[0].sha256 = manifest::sha256_hex(b"different");
    assert!(!sideload::matches_release(&s, &other));

    let msg = sideload::install(&p, &s, Some("1.2.0")).unwrap();
    assert!(msg.contains("1.2.0"));
    assert_eq!(std::fs::read(&exe).unwrap(), b"exe");
    assert_eq!(std::fs::read(dir.join("GalaxyVideo.exe.old")).unwrap(), b"old");
    assert!(!dir.join("GalaxyVideo.new.exe").exists());
    assert_eq!(lifecycle::installed(&p, "Video").unwrap().version, "1.2.0");
    let prev = lifecycle::previous_kept(&p, "Video").expect("previous version kept");
    assert_eq!(prev.files, ["GalaxyVideo.exe"]);

    lifecycle::rollback(&p, "Video", None, None, &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"old");
    assert!(lifecycle::previous_kept(&p, "Video").is_none(), "already gone back");
    assert!(galaxy_update::stage::skipped(&p, "Video").contains(&"1.2.0".to_string()));
}

#[test]
fn sideload_unknown_version_and_first_install() {
    let root = tmp("sideload2");
    let p = Paths::at(root.join("data"));
    let dir = root.join("GalaxyMail");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("GalaxyMail.exe");
    std::fs::write(dir.join("GalaxyMail.new.exe"), b"new").unwrap();
    let s = sideload::detect("Mail", &exe, SystemTime::now() + Duration::from_secs(60)).unwrap();
    sideload::install(&p, &s, None).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"new");
    let rec = lifecycle::last_apply(&p, "Mail").unwrap();
    assert_eq!((rec.version.as_str(), rec.created.len(), rec.files.len()), ("", 1, 0));
    assert!(lifecycle::previous_kept(&p, "Mail").is_none(), "nothing to go back to");
    // bad names are refused before touching anything
    let mut bad = s.clone();
    bad.app = "../x".into();
    assert!(matches!(sideload::install(&p, &bad, None), Err(Error::Unsafe(_))));
}

// ---------------------------------------------------------------- reaching the server

#[test]
fn web_addresses() {
    // GitHub is the source unless another one is set, also for an update.json from before 1.4.0
    let p = Paths::at(tmp("old-config"));
    std::fs::create_dir_all(&p.root).unwrap();
    std::fs::write(p.config(), br#"{"host":"h.example","lan_host":"192.0.2.10","https_base":"https://h.example/galaxy-studio/","folder":"/srv/galaxy-studio","key_file":"k","channel":"stable","auto":true}"#).unwrap();
    let old = Config::load_from(&p);
    if option_env!("COSMOS_UPDATE_HOST").is_none() && option_env!("COSMOS_UPDATE_GITHUB").is_none() {
        let v = transport::web_candidates(&old);
        assert_eq!(v.iter().map(|w| w.base.as_str()).collect::<Vec<_>>(), ["https://raw.githubusercontent.com/DevCatLink/cosmos-suite/updates/"]);
        assert_eq!((v[0].via(), v[0].takes_code()), ("GitHub", false), "the access code never goes to GitHub");
        assert_eq!(v[0].url("stable/Files/1.0.0-x64/HOW TO USE.md").unwrap(), "https://raw.githubusercontent.com/DevCatLink/cosmos-suite/updates/stable/Files/1.0.0-x64/HOW%20TO%20USE.md");
    }
    for bad in ["x", "a/b/c", "../x", "a/..", "a b/c", "a/", "-a/b", "a/b?x"] { assert!(transport::web_candidates(&Config { github: bad.into(), ..Config::default() }).is_empty(), "{bad}"); }
    // without a home address only the public one is tried
    let mine = || Config { github: String::new(), host: "updates.example.com".into(), https_base: "https://updates.example.com/galaxy-studio/".into(), ..Config::default() };
    let public = transport::web_candidates(&mine());
    assert!(public.len() == 1 && !public[0].lan && public[0].base == "https://updates.example.com/galaxy-studio/");
    let c = Config { lan_host: "192.0.2.10".into(), ..mine() };
    let v = transport::web_candidates(&c);
    let bases: Vec<&str> = v.iter().map(|w| w.base.as_str()).collect();
    assert_eq!(bases, ["https://updates.example.com/galaxy-studio/", "https://192.0.2.10/galaxy-studio/", "http://192.0.2.10/galaxy-studio/", "https://updates.example.com/galaxy-studio/"]);
    // 1st: the real name (full certificate check) connected to the home address
    assert!(v[0].lan && v[0].resolve.as_deref() == Some("192.0.2.10") && v[0].host_header.is_none());
    assert_eq!(v[0].describe(), "https://updates.example.com/galaxy-studio/ at 192.0.2.10");
    assert!(v[1].lan && v[1].host_header.as_deref() == Some("updates.example.com") && v[1].resolve.is_none());
    assert!(!v[3].lan && v[3].host_header.is_none() && v[3].resolve.is_none());
    assert_eq!(v[3].via(), "internet");
    assert_eq!(v[3].url("stable/Video/1.2.0/Galaxy Video.exe").unwrap(), "https://updates.example.com/galaxy-studio/stable/Video/1.2.0/Galaxy%20Video.exe");
    assert!(v[3].url("../etc/passwd").is_err());
    // only ever a galaxy-studio folder
    let mut c2 = mine();
    c2.https_base = "https://updates.example.com/other/".into();
    assert!(transport::web_candidates(&c2).is_empty());
    c2.https_base = "http://updates.example.com/galaxy-studio/".into();
    assert!(transport::web_candidates(&c2).is_empty(), "the public address must be https");
    // the web way never writes
    let w = Transport::Web(v[3].clone());
    assert!(matches!(w.mkdirs(&["stable".into()]), Err(Error::Unsafe(_))));
}

fn put_channel(root: &std::path::Path, m: &Manifest, sig: &str) {
    let d = root.join("stable");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(manifest::list_name(PLATFORM_WINDOWS)), m.to_bytes()).unwrap();
    std::fs::write(d.join(format!("{}.sig", manifest::list_name(PLATFORM_WINDOWS))), sig).unwrap();
}

#[test]
fn first_verified_source_wins() {
    let public = manifest::public_from_seed(&SEED);
    let mut m = Manifest::empty("stable");
    m.upsert(release("Video", "1.2.0", "notes"));
    let good = tmp("src-good");
    put_channel(&good, &m, &manifest::sign(&m.to_bytes(), &SEED));
    let forged = tmp("src-forged");
    put_channel(&forged, &m, &manifest::sign(&m.to_bytes(), &[9u8; 32]));
    let html = tmp("src-html");
    std::fs::create_dir_all(html.join("stable")).unwrap();
    std::fs::write(html.join("stable").join(manifest::list_name(PLATFORM_WINDOWS)), b"<html>router login</html>").unwrap();
    std::fs::write(html.join("stable").join(format!("{}.sig", manifest::list_name(PLATFORM_WINDOWS))), b"<html>").unwrap();
    let empty = tmp("src-empty");
    let l = |d: &PathBuf| Transport::Local(d.clone());

    let (got, _, via) = galaxy_update::fetch_first(vec![(l(&html), "a"), (l(&forged), "b"), (l(&good), "c")], "stable", &public).unwrap();
    assert_eq!((got.unwrap().releases.len(), via), (1, "c"));
    assert!(matches!(galaxy_update::fetch_first(vec![(l(&html), "a"), (l(&forged), "b")], "stable", &public), Err(Error::BadSignature)),
        "a forged list is reported as a failed signature, never installed");
    assert!(!matches!(galaxy_update::fetch_first(vec![(l(&html), "a")], "stable", &public), Err(Error::BadSignature) | Ok(_)),
        "a web page instead of a list is just a wrong address");
    assert!(galaxy_update::fetch_first(vec![(l(&empty), "a")], "stable", &public).unwrap().0.is_none(), "nothing published yet");
}

// ---------------------------------------------------------------- the version inside an exe

fn utf16z(s: &str) -> Vec<u8> { s.encode_utf16().chain(Some(0)).flat_map(|u| u.to_le_bytes()).collect() }

/// A VERSIONINFO string entry as windres writes it: key, NUL, padding, value, NUL.
fn version_entry(key: &str, value: &str) -> Vec<u8> {
    let mut b = vec![0x30, 0, 0x0c, 0, 1, 0];
    b.extend(utf16z(key));
    while b.len() % 4 != 0 { b.push(0); }
    b.extend(utf16z(value));
    b
}

#[test]
fn version_from_resource_and_text() {
    let mut exe = b"MZ\0\0 some code Version 9.9.9 in a help text".to_vec();
    exe.extend(version_entry("FileVersion", "0.2.1"));
    exe.extend(version_entry("ProductVersion", "0.2.1.0"));
    assert_eq!(exe_version::from_resource(&exe).as_deref(), Some("0.2.1"));
    assert_eq!(exe_version::from_resource(b"no resource here"), None);

    // what real Cosmos builds contain (the literals of app_start, the About text)
    let gallery = b"ortcuts reset. \xc2\xb7 Press keys\xe2\x80\xa6Gallery0.2.2\0\0\0 crates.io/smol_str-0.2.2/src/lib.rs";
    assert_eq!(exe_version::from_text("Gallery", gallery).as_deref(), Some("0.2.2"));
    let photo = b"Photo0.2.2event loop\0 in the status bar (Ctrl+Shift+P)Version 0.2.2 \xc2\xb7 part of Cosmos Studio";
    assert_eq!(exe_version::from_text("Photo", photo).as_deref(), Some("0.2.2"));
    let files = b"\xc0\x00Version 0.2.3Part of Galaxy Studio\0 0.2.3GALAXY_PERF";
    assert_eq!(exe_version::from_text("Files", files).as_deref(), Some("0.2.3"), "About text when app_start's literal isn't next to the id");
    assert_eq!(exe_version::from_text("Files", b"Version 1.0.0 Version 2.0.0").as_deref(), None, "ambiguous: no guess");
    assert_eq!(exe_version::from_text("Mail", b"Mail0.3.0-beta.2\0").as_deref(), Some("0.3.0-beta.2"));
    assert_eq!(exe_version::from_text("Video", b"VideoPlayer 1.2 crates/foo-1.2.3/").as_deref(), None);
    assert_eq!(exe_version::from_text("Display", b"%LOCALAPPDATA%\\GalaxyStudio\\Display26.12.2\0").as_deref(), None, "a folder name, not the id");
}

#[test]
fn installed_json_reconciled_from_the_exe() {
    let root = tmp("exever");
    let p = Paths::at(root.join("data"));
    let dir = root.join("GalaxyGallery");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("GalaxyGallery.exe");
    // installed.json says 0.2.0 (written at the last start), then 0.2.2 was swapped in by hand
    lifecycle::record_installed(&p, "Gallery", "0.2.0", &exe);
    let mut i = lifecycle::installed(&p, "Gallery").unwrap();
    i.updated = 1; // long before the swap
    std::fs::write(p.app("Gallery").join("installed.json"), serde_json::to_vec(&i).unwrap()).unwrap();
    std::fs::write(&exe, b"MZ....Gallery0.2.2\0\0Version 0.2.2 ").unwrap();
    assert_eq!(exe_version::detect(&p, "Gallery", &exe, &[]), Some(("0.2.2".into(), Source::Embedded)));
    assert_eq!(exe_version::reconcile(&p, "Gallery", &exe, &[]).as_deref(), Some("0.2.2"));
    assert_eq!(lifecycle::installed(&p, "Gallery").unwrap().version, "0.2.2");
    assert!(p.root.join("Update").join("versions.json").is_file(), "cached");

    // a guess never overwrites a newer correct record
    let mut i = lifecycle::installed(&p, "Gallery").unwrap();
    i.version = "0.2.3".into();
    i.updated = u64::MAX / 2;
    std::fs::write(p.app("Gallery").join("installed.json"), serde_json::to_vec(&i).unwrap()).unwrap();
    assert_eq!(exe_version::reconcile(&p, "Gallery", &exe, &[]).as_deref(), Some("0.2.3"));
    assert_eq!(lifecycle::installed(&p, "Gallery").unwrap().version, "0.2.3");

    // byte-for-byte a signed release: that's its version, whatever the text says
    let bytes = std::fs::read(&exe).unwrap();
    let mut rel = release("Gallery", "0.2.4", "");
    rel.files[0] = FileEntry { path: "GalaxyGallery.exe".into(), size: bytes.len() as u64, sha256: manifest::sha256_hex(&bytes) };
    assert_eq!(exe_version::detect(&p, "Gallery", &exe, &[&rel]), Some(("0.2.4".into(), Source::Release)));
    assert_eq!(exe_version::reconcile(&p, "Gallery", &exe, &[&rel]).as_deref(), Some("0.2.4"));
    assert_eq!(lifecycle::installed(&p, "Gallery").unwrap().version, "0.2.4");
}

/// The real builds in outputs (run with --ignored on the build box).
#[test]
#[ignore]
fn versions_of_delivered_builds() {
    let root = std::path::Path::new("outputs");
    let p = Paths::at(tmp("delivered"));
    for a in suite::APPS {
        let exe = root.join(suite::folder_name(a.id)).join(format!("Galaxy{}.exe", a.id));
        if exe.is_file() { println!("{:10} {:?}", a.id, exe_version::detect(&p, a.id, &exe, &[])); }
    }
}

#[test]
fn new_names_keep_the_ids() {
    assert_eq!(suite::display_name("Video"), "Cosmos Studio");
    assert_eq!(suite::display_name("Mail"), "Cosmos Mail");
    assert_eq!((suite::folder_name("Video").as_str(), galaxy_update::paths::exe_name("Video").as_str()), ("GalaxyVideo", "GalaxyVideo.exe"));
}
