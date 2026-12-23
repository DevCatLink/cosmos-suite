//! Cosmos Update: signed auto-updates for every Cosmos Suite app, from GitHub or an own server.
//!
//! App integration (see INTEGRATION.md):
//! ```ignore
//! galaxy_update::app_start("Video", env!("CARGO_PKG_VERSION")); // first line of main()
//! galaxy_update::mark_started_ok("Video");                       // after the first frame
//! // UI: galaxy_update::ui::Updater (feature "egui") — chip + settings card + install on exit;
//! // other toolkits: galaxy_update::Controller (state_json / handle / on_exit)
//! ```
//! Updates come from the branch `updates` of a public GitHub repository, or from an own server over HTTPS or
//! SSH (Windows' OpenSSH + the owner's key file, never read by us):
//! `<folder>/<channel>/manifest.json` (+ Ed25519 `.sig`) and `<folder>/<channel>/<App>/<version>/…`.

pub mod access;
pub mod android;
pub mod config;
pub mod controller;
pub mod error;
pub mod exe_version;
pub mod home;
pub mod lifecycle;
pub mod live;
pub mod manifest;
pub mod paths;
pub mod privacy;
pub mod publish;
pub mod rules;
pub mod sideload;
pub mod signing;
pub mod stage;
pub mod status;
pub mod suite;
pub mod sys;
pub mod transport;
pub mod version;
pub mod web;
pub mod winget;
#[cfg(feature = "egui")]
pub mod ui;

use std::time::Duration;

pub use config::{Config, State};
pub use controller::Controller;
pub use error::{Error, Result};
pub use lifecycle::{app_start, mark_started_ok, spawn_apply, spawn_rollback};
pub use manifest::{FileEntry, Manifest, Release};
pub use paths::Paths;
pub use transport::Transport;

/// Fetch and verify the channel's update list. None = nothing published yet.
pub fn fetch_manifest(cfg: &Config) -> Result<Option<Manifest>> { connect(cfg).map(|(m, _)| m) }

/// This PC has no key, or no publishing settings at all: it reads the server over HTTPS.
fn https_only(e: &Error) -> bool { matches!(e, Error::KeyMissing(_) | Error::NotSetUp(_)) }

/// The update list and the connection that delivered it. From GitHub, or from an own server: SSH when the publishing settings and the
/// key are on this PC (the laptop); any other PC (the desktop, which never publishes) reads the
/// same folder over HTTPS instead: home address first if one is set, then the internet.
pub fn connect(cfg: &Config) -> Result<(Option<Manifest>, Transport)> {
    let web = || {
        let web = transport::web_candidates(cfg).into_iter().map(|w| { let via = w.via(); (Transport::Web(w), via) }).collect();
        fetch_first(web, &cfg.channel, manifest::PUBLIC_KEY).map(|(m, t, _)| (m, t))
    };
    if !cfg.github.trim().is_empty() { return web(); }
    match Transport::from_config(cfg) {
        Err(e) if https_only(&e) => web(),
        Err(e) => Err(e),
        Ok(t) => fetch_manifest_with(&t, &cfg.channel).map(|m| (m, t)),
    }
}

/// The list and its signature are two files. When they don't belong together, a new list may just
/// have been put in place between the two downloads: ask once more before calling it forged.
fn fetch_matching(t: &Transport, channel: &str, public: &[u8; 32]) -> Result<Option<(Vec<u8>, String)>> {
    let first = t.fetch_manifest(channel)?;
    let Some((bytes, sig)) = &first else { return Ok(first) };
    if !bytes.trim_ascii_start().starts_with(b"{") || manifest::verify(bytes, sig, public).is_ok() { return Ok(first); }
    std::thread::sleep(Duration::from_secs(1));
    t.fetch_manifest(channel)
}

pub fn fetch_manifest_with(t: &Transport, channel: &str) -> Result<Option<Manifest>> {
    match fetch_matching(t, channel, manifest::PUBLIC_KEY)? {
        None => Ok(None),
        Some((bytes, sig)) => {
            let m = manifest::parse_verified(&bytes, &sig, manifest::PUBLIC_KEY)?;
            if m.channel != channel { return Err(Error::BadManifest("it belongs to another channel".into())); }
            Ok(Some(m))
        }
    }
}

/// Try each way to the server in turn (`candidates`: transport + a word for the window, e.g.
/// "home network") and take the first update list that verifies. An answer that isn't a signed
/// list (another web site at that address, a captive portal) moves on to the next way. When none
/// worked: "Signature check failed" (`Error::BadSignature`) if anything that looked like a real list
/// failed its signature, otherwise the last error. `Ok((None, …))` = nothing published yet.
pub fn fetch_first(candidates: Vec<(Transport, &'static str)>, channel: &str, public: &[u8; 32]) -> Result<(Option<Manifest>, Transport, &'static str)> {
    fetch_first_logged(candidates, channel, public, &mut |_, _| {})
}

/// `fetch_first`, telling `attempt(way, outcome)` how each way went ("ok", or the error), in order.
pub fn fetch_first_logged(candidates: Vec<(Transport, &'static str)>, channel: &str, public: &[u8; 32], attempt: &mut dyn FnMut(&Transport, &str)) -> Result<(Option<Manifest>, Transport, &'static str)> {
    let mut last = Error::Failed("No update source is set up. Check Server settings: the GitHub repository looks like owner/name.".into());
    let mut bad_signature = false;
    let mut needs_code = None;
    // the home address didn't answer at all (away from home): don't try its other ways
    let mut lan_dead = false;
    for (t, via) in candidates {
        let lan = matches!(&t, Transport::Web(w) if w.lan);
        if lan && lan_dead { attempt(&t, "skipped: the home address didn't answer"); continue; }
        let authoritative = !lan;
        let r = fetch_matching(&t, channel, public);
        if lan && let Err(Error::Failed(m)) = &r && (m.contains("error 12002") || m.contains("error 12029")) { lan_dead = true; }
        match r {
            Ok(None) if authoritative => { attempt(&t, "ok: nothing published yet"); return Ok((None, t, via)); }
            Ok(None) => attempt(&t, "no update list there (404)"),
            Ok(Some((bytes, sig))) => {
                if !bytes.trim_ascii_start().starts_with(b"{") {
                    let start: String = String::from_utf8_lossy(&bytes[..bytes.len().min(60)]).chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                    attempt(&t, &format!("the answer wasn't an update list: \"{}\"", start.trim()));
                    last = Error::Failed(format!("The {via} answer wasn't an update list."));
                    continue;
                }
                match manifest::parse_verified(&bytes, &sig, public) {
                    Ok(m) if m.channel == channel => { attempt(&t, "ok: signed update list"); return Ok((Some(m), t, via)); }
                    Ok(_) => { attempt(&t, "update list of another channel"); last = Error::BadManifest("it belongs to another channel".into()) }
                    Err(Error::BadSignature) => { attempt(&t, "signature check failed"); bad_signature = true }
                    Err(e) => { attempt(&t, &e.to_string()); last = e }
                }
            }
            Err(e) => {
                attempt(&t, &e.to_string());
                if let Error::NeedsCode(_) = e { needs_code = Some(e) } else { last = e }
            }
        }
    }
    Err(if bad_signature { Error::BadSignature } else { needs_code.unwrap_or(last) })
}

/// Is there a newer version of `app` than `current_version`? Records the check time.
pub fn check(app: &str, current_version: &str) -> Result<Option<Release>> {
    let p = Paths::system();
    let cfg = Config::load_from(&p);
    let r = fetch_manifest(&cfg).map(|m| m.and_then(|m| m.update_for(app, manifest::PLATFORM_WINDOWS, current_version, &stage::skipped(&p, app))));
    match &r {
        Ok(Some(rel)) => State::record(&p, true, &format!("{} {} is available", suite::display_name(app), rel.version)),
        Ok(None) => State::record(&p, true, "Up to date"),
        Err(e) => State::record(&p, false, &e.to_string()),
    }
    r
}

/// Download a release into `Updates\<App>\<version>\`, verifying every file's SHA-256.
/// `progress(done_bytes, total_bytes)`.
pub fn download(release: &Release, mut progress: impl FnMut(u64, u64)) -> Result<std::path::PathBuf> {
    let p = Paths::system();
    let cfg = Config::load_from(&p);
    let t = if cfg.github.trim().is_empty() {
        match Transport::from_config(&cfg) {
            Err(e) if https_only(&e) => connect(&cfg)?.1,
            r => r?,
        }
    } else { connect(&cfg)?.1 };
    let r = stage::download_with(&p, &t, &cfg.channel, release, &mut progress);
    if r.is_ok() { stage::write_ready(&p); }
    r
}

/// The newest fully downloaded (verified) release of `app`, if any.
pub fn staged(app: &str) -> Option<Release> { stage::staged_in(&Paths::system(), app) }

/// The staged release if it's newer than the running version: show "Update ready".
pub fn update_ready(app: &str, current_version: &str) -> Option<Release> { stage::ready_in(&Paths::system(), app, current_version) }

/// The automatic-check rules: at most once per 24 h, on AC power, not metered, no game running,
/// automatic updates on. `forced` ("Check now") skips all of that.
pub fn should_check_now(forced: bool) -> bool {
    matches!(check_decision(forced), rules::Decision::Check)
}

pub fn check_decision(forced: bool) -> rules::Decision {
    let p = Paths::system();
    let cfg = Config::load_from(&p);
    let st = State::load_from(&p);
    let now = paths::now_secs();
    let i = rules::Inputs {
        forced,
        auto: cfg.auto,
        configured: transport::check_folder(&cfg.folder).is_ok() || !transport::web_candidates(&cfg).is_empty(),
        gaming: p.gaming_flag().exists(),
        // cheap checks first; the COM call for the connection cost only when it matters
        on_ac: forced || sys::on_ac(),
        metered: !forced && sys::metered(),
        since_last: (st.last_check > 0).then(|| Duration::from_secs(now.saturating_sub(st.last_check))),
    };
    rules::decide(&i)
}
