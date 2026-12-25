//! The command-line modes of GalaxyUpdate.exe : install, roll back, publish, the
//! daily check and the access code. Apps and the taskbar start these with CREATE_NO_WINDOW; in a terminal they print
//! progress (through GalaxyUpdate.com, or by attaching to the terminal's console, see console.rs).

use std::path::{Path, PathBuf};

use galaxy_update::lifecycle::{self, Restart};
use galaxy_update::manifest::{PLATFORM_ANDROID, PLATFORM_WINDOWS, PLATFORM_WINDOWS_ARM64, PLATFORM_WINDOWS_X64};
use galaxy_update::paths::{self, Paths};
use galaxy_update::{Config, access, Error, Result, State, Transport, live, publish, rules, signing, stage, sys, transport};

const HELP: &str = "Cosmos Update — keeps the Cosmos Suite apps up to date from GitHub.

  GalaxyUpdate.exe                  (no arguments) Opens the Cosmos Update window.
  GalaxyUpdate --tray               The background checker (started at sign-in if it's switched on).
  GalaxyUpdate --check-all [--force]
      Check GitHub once for every installed Cosmos app and download what's new.
      Without --force it follows the rules: once a day, plugged in, not on phone data, no game running.
  GalaxyUpdate --publish <release folder or .apk> --app <App> --version <v>
               [--channel stable|beta] [--notes \"text\"] [--platform android|arm64|x64]
               [--package com.galaxystudio.x --version-code N] [--force] [--complete] [--local-root <folder>]
      Upload a new build and sign the update list with this PC's key. Only the app's own files are
      taken; with --complete it stops if the folder holds anything else.
      Only for an own server; with GitHub, --local-root <folder> still makes a dry run.
  GalaxyUpdate --prepare <release folder> --app <App> --version <v> --platform arm64|x64 [--notes \"text\"] --into <folder>
      Put a release into a copy of the GitHub branch \"updates\". It is offered once its list is signed.
  GalaxyUpdate --sign-updates [check number]
      On the PC with the signing key: show what waits on GitHub, or sign it.
  GalaxyUpdate --finish [\"signed line\"] --into <folder>
      Put the signed lists in place, or show the check number of what waits.
  GalaxyUpdate --test               Test the connection to an own server.
  GalaxyUpdate --access-code set|new|status|clear|server-line
      The access code for private downloads from an own server, stored encrypted for this Windows user. set reads it
      from the input. new makes one (only if none is stored). server-line prints the salted hash
      for the web server. The code itself is never printed; the window shows it.
      Exit codes: 0 done, 1 failed, 2 not a valid code, 3 none stored.
  GalaxyUpdate --find-home          Look for an own server in your home network and remember its address.
  GalaxyUpdate --find-web-folder    Look (read-only) for the folder the web server shares.
  GalaxyUpdate --apply <App> <install folder> --from-nowbar
      Install what's downloaded for an app: what Install in the Now Bar does.
  GalaxyUpdate --apply <App> <install folder> [--pid N] [--restart \"<exe> args\"]
  GalaxyUpdate --rollback <App> [--pid N] [--restart \"<exe> args\"]
      Used by the apps themselves.";

pub struct Args(pub Vec<String>);
impl Args {
    fn flag(&self, name: &str) -> bool { self.0.iter().any(|a| a == name) }
    fn value(&self, name: &str) -> Option<String> { self.0.iter().position(|a| a == name).and_then(|i| self.0.get(i + 1)).cloned() }
    fn positional(&self, after: &str, n: usize) -> Option<String> {
        self.0.iter().position(|a| a == after).and_then(|i| self.0.get(i + 1 + n)).filter(|s| !s.starts_with("--")).cloned()
    }
}

/// Runs one command-line mode and returns the process exit code.
pub fn run(args: Args) -> i32 {
    let p = Paths::system();
    if args.flag("--access-code") { return access_code(&p, &args); }
    let mut say = |m: &str| println!("{m}");
    let r: Result<String> = if args.flag("--apply") {
        match (args.positional("--apply", 0), args.positional("--apply", 1)) {
            (Some(app), Some(dir)) if args.flag("--from-nowbar") => lifecycle::apply_clicked(&p, &app, Path::new(&dir), &mut say),
            (Some(app), Some(dir)) => lifecycle::apply(&p, &app, Path::new(&dir), pid(&args), restart(&args), &mut say),
            _ => Err(Error::Failed("--apply needs <App> <install folder>".into())),
        }
    } else if args.flag("--rollback") {
        match args.positional("--rollback", 0) {
            Some(app) => lifecycle::rollback(&p, &app, pid(&args), restart(&args), &mut say),
            None => Err(Error::Failed("--rollback needs <App>".into())),
        }
    } else if args.flag("--publish") {
        do_publish(&p, &args, &mut say)
    } else if args.flag("--prepare") {
        prepare(&p, &args, &mut say)
    } else if args.flag("--finish") {
        finish(&args, &mut say)
    } else if args.flag("--sign-updates") {
        sign_updates(&p, &args)
    } else if args.flag("--check-all") {
        sys::eco_thread();
        check_all(&p, args.flag("--force"), &mut say)
    } else if args.flag("--test") {
        transport::test_connection(&Config::load_from(&p))
    } else if args.flag("--find-home") {
        if galaxy_update::home::search(&p) { Ok("Found the server in this network and saved its address.".into()) }
        else { Err(Error::Failed("Didn't find the server. This only looks in networks Windows lists as private.".into())) }
    } else if args.flag("--find-web-folder") {
        transport::find_web_folder(&Config::load_from(&p)).map(|v| {
            if v.is_empty() { "No web folder found (no ping.json within 4 levels of ~, /srv, /var/www, /opt, /home).".into() }
            else { v.iter().map(|d| format!("{}{}", d.path, if d.has_releases { "   ← has .zip releases" } else { "" })).collect::<Vec<_>>().join("\n") }
        })
    } else {
        Ok(HELP.into())
    };
    match r {
        Ok(m) => { println!("{m}"); 0 }
        Err(e) => {
            paths::log(&p, &format!("error: {e}"));
            eprintln!("{e}");
            1
        }
    }
}

fn access_code(p: &Paths, a: &Args) -> i32 {
    use std::io::Read;
    let none = || { println!("No access code is stored for this Windows user."); 3 };
    let done = |r: Result<()>, text: &str| match r { Ok(()) => { println!("{text}"); 0 } Err(e) => { eprintln!("{e}"); 1 } };
    match a.positional("--access-code", 0).as_deref() {
        Some("set") => {
            let mut typed = String::new();
            if std::io::stdin().take(1024).read_to_string(&mut typed).is_err() { eprintln!("Couldn't read the access code from the input."); return 2; }
            match access::Code::parse(&typed) {
                Ok(c) => done(c.save(p), "The access code is stored."),
                Err(e) => { eprintln!("{e}"); 2 }
            }
        }
        Some("new") => {
            if access::load(p).is_some() { eprintln!("An access code is already stored. Use --access-code clear first if you really want a new one."); return 1; }
            done(access::Code::generate().and_then(|c| c.save(p)), "A new access code is stored. Cosmos Update shows it under Settings → Private downloads.")
        }
        Some("status") => if access::load(p).is_some() { println!("An access code is stored."); 0 } else { none() },
        Some("clear") => done(access::clear(p).map_err(Error::from), "The access code was removed from this PC."),
        Some("server-line") => match access::load(p) {
            None => none(),
            Some(c) => match c.server_line() { Ok(l) => { println!("{l}"); 0 } Err(e) => { eprintln!("{e}"); 1 } },
        },
        _ => { eprintln!("--access-code needs set, new, status, clear or server-line."); 1 }
    }
}

fn pid(a: &Args) -> Option<u32> { a.value("--pid").and_then(|v| v.parse().ok()) }
fn restart(a: &Args) -> Option<Restart> { a.value("--restart").and_then(|s| Restart::parse(&s)) }

/// Updates through GitHub (signing.rs). These two run where the apps are built and need no key.
fn prepare(p: &Paths, a: &Args, say: &mut dyn FnMut(&str)) -> Result<String> {
    let into = PathBuf::from(a.value("--into").ok_or_else(|| Error::Failed("--prepare needs --into <copy of the branch updates>".into()))?);
    let o = options(p, a, "--prepare")?;
    let name = galaxy_update::suite::display_name(&o.app);
    Ok(if signing::prepare(p, &into, &o, say)? { format!("{name} {} ({}) waits for its signature.", o.version, o.platform) }
        else { format!("{name} {} ({}) is in the list already.", o.version, o.platform) })
}

fn finish(a: &Args, say: &mut dyn FnMut(&str)) -> Result<String> {
    let into = PathBuf::from(a.value("--into").ok_or_else(|| Error::Failed("--finish needs --into <copy of the branch updates>".into()))?);
    let channel = a.value("--channel").unwrap_or_else(|| "stable".into());
    match a.positional("--finish", 0) {
        Some(line) => signing::finish(&into, &channel, &line, say).map(|()| "The signed lists are in place. Push the branch to publish them.".into()),
        None => Ok(match signing::pending(&into, &channel)? { Some(n) => format!("Check number: {n}"), None => "Nothing is waiting.".into() }),
    }
}

/// On the PC with the key: what waits on GitHub; with its check number, the signed line for it.
fn sign_updates(p: &Paths, a: &Args) -> Result<String> {
    let cfg = Config::load_from(p);
    let web = transport::web_candidates(&cfg).into_iter().find(|w| w.github()).ok_or_else(|| Error::NotSetUp("Updates don't come from GitHub on this PC.".into()))?;
    if !signing::can_sign(p) { return Err(Error::Failed("This PC doesn't have the key that signs your updates.".into())); }
    let w = signing::waiting(p, &web, &cfg.channel)?;
    if w.is_empty() { return Ok("No updates are waiting for a signature.".into()); }
    let number = signing::check_number(&w);
    match a.positional("--sign-updates", 0) {
        Some(n) if n.eq_ignore_ascii_case(&number) => signing::sign(p, &w),
        Some(_) => Err(Error::Failed(format!("Nothing was signed: the updates on GitHub have the check number {number}."))),
        None => Ok(w.iter().flat_map(|w| w.changes.iter().map(|c| format!("{:<14} {} {} -> {}", w.platform, c.name, c.from.as_deref().unwrap_or("(new)"), c.to.as_deref().unwrap_or("(removed)"))))
            .chain([format!("Check number: {number}")]).collect::<Vec<_>>().join("\n")),
    }
}

fn options(p: &Paths, a: &Args, command: &str) -> Result<publish::Options> {
    let source = PathBuf::from(a.positional(command, 0).ok_or_else(|| Error::Failed(format!("{command} needs a release folder or an .apk")))?);
    if !source.exists() { return Err(Error::Failed(format!("{} doesn't exist.", source.display()))); }
    let is_apk = source.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk"));
    let platform = match a.value("--platform").as_deref() {
        None if is_apk => PLATFORM_ANDROID,
        None => PLATFORM_WINDOWS,
        Some("android") => PLATFORM_ANDROID,
        Some("windows") => PLATFORM_WINDOWS,
        // the desktop's builds are published from the laptop: --platform x64 → manifest-x64.json
        Some("arm64") | Some(PLATFORM_WINDOWS_ARM64) => PLATFORM_WINDOWS_ARM64,
        Some("x64") | Some(PLATFORM_WINDOWS_X64) => PLATFORM_WINDOWS_X64,
        Some(x) => return Err(Error::Failed(format!("Unknown platform {x} (windows, arm64, x64 or android)."))),
    };
    Ok(publish::Options {
        source,
        app: a.value("--app").ok_or_else(|| Error::Failed(format!("{command} needs --app <App> (e.g. Video)")))?,
        version: a.value("--version").ok_or_else(|| Error::Failed(format!("{command} needs --version <v> (e.g. 1.0.1)")))?,
        channel: a.value("--channel").unwrap_or_else(|| Config::load_from(p).channel),
        platform: platform.into(),
        notes: a.value("--notes").unwrap_or_default(),
        package: a.value("--package"),
        version_code: a.value("--version-code").and_then(|v| v.parse().ok()),
        force: a.flag("--force"),
        complete: a.flag("--complete"),
    })
}

fn do_publish(p: &Paths, a: &Args, say: &mut dyn FnMut(&str)) -> Result<String> {
    let o = options(p, a, "--publish")?;
    let t = match a.value("--local-root") {
        Some(root) => {
            say(&format!("Dry run into the local folder {root} (no server)."));
            Transport::Local(root.into())
        }
        None => {
            let cfg = Config::load_from(p);
            if !cfg.github.trim().is_empty() { return Err(Error::Failed("Nothing was published: updates come from GitHub now, so nobody would find them on the server. See docs/UPDATES.md in the repository.".into())); }
            Transport::from_config(&cfg)?
        }
    };
    publish::publish(p, &t, &o, say).map(|r| format!("Done: {} {} is on the {} channel.", galaxy_update::suite::display_name(&r.app), r.version, o.channel))
}

/// The daily background check for every installed app (started by Cosmos Taskbar).
fn check_all(p: &Paths, forced: bool, say: &mut dyn FnMut(&str)) -> Result<String> {
    lifecycle::app_start("Update", env!("CARGO_PKG_VERSION"));
    if let rules::Decision::Skip(why) = galaxy_update::check_decision(forced) { return Ok(format!("Not checking now: {why}.")); }
    lifecycle::recover_all(p);
    let cfg = Config::load_from(p);
    let r = (|| -> Result<String> {
        let (m, t) = match galaxy_update::connect(&cfg) {
            Err(e) if galaxy_update::home::learn(p, &e, forced) => galaxy_update::connect(&Config::load_from(p))?,
            r => r?,
        };
        let Some(m) = m else { return Ok("Nothing published yet.".into()) };
        crate::rows::cache_manifest(p, &m);
        let apps: Vec<_> = lifecycle::installed_apps(p).into_iter().filter(|i| i.exe.is_file()).collect();
        let todo: Vec<_> = apps.iter().filter_map(|i| {
            let rel = m.update_for(&i.app, PLATFORM_WINDOWS, &i.version, &stage::skipped(p, &i.app))?;
            // already downloaded and verified: nothing to fetch
            (stage::staged_in(p, &i.app).map(|s| s.version) != Some(rel.version.clone())).then_some((i.clone(), rel))
        }).collect();
        if todo.is_empty() {
            stage::write_ready(p);
            return Ok(format!("Up to date ({} apps checked).", apps.len()));
        }
        let grand: u64 = todo.iter().map(|(_, r)| r.size()).sum::<u64>().max(1);
        let mut live = live::Live::new(p);
        let mut base = 0u64;
        let mut done_names = vec![];
        let mut failed = None;
        for (i, rel) in &todo {
            say(&format!("Downloading {} {}…", galaxy_update::suite::display_name(&i.app), rel.version));
            let label = format!("{} {}", galaxy_update::suite::display_name(&i.app), rel.version);
            let got = stage::download_with(p, &t, &cfg.channel, rel, &mut |d, tot| {
                live.progress(&format!("{label} · {:.0} of {:.0} MB", d as f64 / 1_048_576.0, tot as f64 / 1_048_576.0), (base + d) as f32 / grand as f32);
            }).and_then(|_| if i.app == "Update" { install_self(p, rel) } else { Ok(()) });
            base += rel.size();
            // one app that can't be fetched doesn't keep the others from their updates
            match got {
                Ok(()) => done_names.push(label),
                Err(e) => { say(&format!("{label}: {e}")); paths::log(p, &format!("check-all: {label}: {e}")); failed = Some(e); }
            }
        }
        drop(live);
        stage::write_ready(p);
        if let Some(e) = failed { return Err(e); }
        Ok(format!("Downloaded {}. They install when each app restarts.", done_names.join(", ")))
    })();
    let (ok, line) = match &r { Ok(m) => (true, m.clone()), Err(e) => (false, e.to_string()) };
    State::record(p, ok, &line);
    crate::rows::refresh_status_file(p, r.as_ref().err().map(|e| e.to_string()));
    paths::log(p, &format!("check-all: {line}"));
    r
}

/// Cosmos Update updates itself right away: Windows lets a running exe be renamed.
pub fn install_self(p: &Paths, rel: &galaxy_update::Release) -> Result<()> {
    let dir = std::env::current_exe()?.parent().map(Path::to_path_buf).unwrap_or_default();
    lifecycle::install_self(p, rel, &dir)
}
