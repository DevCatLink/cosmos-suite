//! Talking to the owner's server: Windows' own OpenSSH (`ssh.exe` / `scp.exe`) with his key file, or a
//! local folder (`--local-root`, for tests and dry runs).
//!
//! Safety rules, enforced here:
//! - the key is only ever passed as a path (`-i`); its contents are never read, copied or logged;
//! - `BatchMode=yes` + `StrictHostKeyChecking=yes`: never prompts, fails on an unknown or changed host key;
//! - every remote path is built by `remote_path`, which refuses anything outside a folder named
//!   `galaxy-studio` (the server also hosts the owner's other project's files);
//! - names that reach the remote shell are restricted to plain characters, so quoting can't break.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::manifest::valid_rel_path;
use crate::paths;
use crate::sys;

pub const FOLDER_NAME: &str = "galaxy-studio";

#[derive(Clone, Debug)]
pub struct Ssh { pub hosts: Vec<String>, pub host: String, pub user: String, pub port: u16, pub key: PathBuf, pub folder: String }

/// Read-only HTTP(S) access to the same galaxy-studio folder through the web server (the Galaxy
/// Update window uses it, so it needs no SSH key). `base` ends in `/galaxy-studio/`.
#[derive(Clone, Debug, PartialEq)]
pub struct Web {
    pub base: String,
    /// Sent as `Host:` when `base` uses the server's home-network address (so the web server picks
    /// the right site); None = the name in `base`.
    pub host_header: Option<String>,
    /// The home-network address: short timeouts, no proxy, no redirects, and the certificate's name
    /// can't match an IP address, so only that check is relaxed. Safe because nothing is trusted on
    /// the connection's word: the update list's Ed25519 signature and every file's SHA-256 are checked.
    pub lan: bool,
    /// Connect to this address instead of looking the name in `base` up (WinHTTP's
    /// RESOLUTION_HOSTNAME): the real name with full certificate checks, at the home address.
    pub resolve: Option<String>,
}

/// The branch with the published updates, and where GitHub hands out the files of a public repository.
pub const GITHUB_BRANCH: &str = "updates";
const GITHUB_RAW: &str = "https://raw.githubusercontent.com/";

/// `owner/name`, plain characters only.
pub fn valid_repository(r: &str) -> bool {
    let part = |s: &str| !s.is_empty() && s.len() <= 100 && !s.starts_with(['.', '-']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    r.split_once('/').is_some_and(|(owner, name)| part(owner) && part(name))
}

/// The list and its signature in one file, for GitHub: its servers keep files for some minutes, so two
/// files fetched one after the other may not belong together. First line = signature, rest = the list.
pub fn signed_name(list: &str) -> String { format!("{list}.signed") }
pub fn join_signed(list: &[u8], sig: &str) -> Vec<u8> { [sig.trim().as_bytes(), b"\n", list].concat() }
pub fn split_signed(b: &[u8]) -> Result<(Vec<u8>, String)> {
    let at = b.iter().position(|c| *c == b'\n').ok_or(Error::BadSignature)?;
    Ok((b[at + 1..].to_vec(), String::from_utf8_lossy(&b[..at]).trim().to_string()))
}

#[derive(Clone, Debug)]
pub enum Transport { Ssh(Ssh), Local(PathBuf), Web(Web) }

/// The web addresses to try. GitHub is the only one if it's the source; otherwise the own server's,
/// best first (a public name often doesn't loop back inside its own network):
/// 1. the public name over HTTPS, connected to the home address (right certificate, right site,
///    full certificate checks); 2. the home address over HTTPS with the name as `Host:`;
/// 3. the same over plain HTTP; 4. the public HTTPS address over the internet.
pub fn web_candidates(c: &Config) -> Vec<Web> {
    let repo = c.github.trim();
    if !repo.is_empty() {
        if !valid_repository(repo) { return vec![]; }
        return vec![Web { base: format!("{GITHUB_RAW}{repo}/{GITHUB_BRANCH}/"), host_header: None, lan: false, resolve: None }];
    }
    let base = c.https_base.trim();
    let Some(rest) = base.strip_prefix("https://") else { return vec![] };
    let (host, path) = match rest.split_once('/') { Some((h, p)) => (h, format!("/{}", p.trim_end_matches('/'))), None => (rest, String::new()) };
    // the same guard as for SSH: only ever a folder called galaxy-studio
    if !valid_host(host) || !path.ends_with(&format!("/{FOLDER_NAME}")) || !plain_remote_dir(&path) { return vec![]; }
    let path = format!("{path}/");
    let mut v = vec![];
    let lan = c.lan_host.trim();
    if !lan.is_empty() && valid_host(lan) && lan != host {
        v.push(Web { base: format!("https://{host}{path}"), host_header: None, lan: true, resolve: Some(lan.to_string()) });
        for scheme in ["https", "http"] {
            v.push(Web { base: format!("{scheme}://{lan}{path}"), host_header: Some(host.to_string()), lan: true, resolve: None });
        }
    }
    v.push(Web { base: format!("https://{host}{path}"), host_header: None, lan: false, resolve: None });
    v
}

impl Web {
    /// `<base><rel>` with spaces escaped (`rel` is a checked plain relative path).
    pub fn url(&self, rel: &str) -> Result<String> {
        if !valid_rel_path(rel) { return Err(Error::Unsafe(format!("\"{rel}\" isn't a plain relative path"))); }
        Ok(format!("{}{}", self.base, rel.replace(' ', "%20")))
    }
    pub fn github(&self) -> bool { self.base.starts_with(GITHUB_RAW) }
    /// The certificate is fully checked against the server's real name on this way (so the access
    /// code may be sent): HTTPS, and not at a bare home address.
    pub fn verified(&self) -> bool { self.base.starts_with("https://") && (!self.lan || self.resolve.is_some()) }
    /// The access code belongs to the own server and goes nowhere else.
    pub fn takes_code(&self) -> bool { self.verified() && !self.github() }
    /// For messages: "GitHub" / "home network" / "internet".
    pub fn via(&self) -> &'static str { if self.github() { "GitHub" } else if self.lan { "home network" } else { "internet" } }
    /// For "Connection details": `https://updates.example.com/galaxy-studio/ at <home address>`.
    pub fn describe(&self) -> String {
        match (&self.resolve, &self.host_header) {
            (Some(a), _) => format!("{} at {a}", self.base),
            (None, Some(h)) => format!("{} (as {h})", self.base),
            _ => self.base.clone(),
        }
    }
}

fn read_only() -> Error { Error::Unsafe("this connection only reads from the server; publishing uses GalaxyUpdate --publish".into()) }

fn system32() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("OpenSSH")
}
pub fn ssh_exe() -> PathBuf { if cfg!(windows) { system32().join("ssh.exe") } else { "ssh".into() } }
pub fn scp_exe() -> PathBuf { if cfg!(windows) { system32().join("scp.exe") } else { "scp".into() } }

// ---------------------------------------------------------------- validation + the galaxy-studio guard

pub fn valid_host(h: &str) -> bool {
    !h.is_empty() && h.len() <= 253 && !h.starts_with('-') && h.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c))
}
pub fn valid_user(u: &str) -> bool {
    u.len() <= 64 && !u.starts_with('-') && u.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}
pub fn valid_key_name(k: &str) -> bool {
    !k.is_empty() && k.len() <= 64 && !k.starts_with('.') && k.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Plain characters only; `~` only as a leading `~/`; no `.`/`..`/empty segments.
fn plain_remote_dir(f: &str) -> bool {
    let body = f.strip_prefix("~/").unwrap_or(f);
    let body = body.strip_prefix('/').unwrap_or(body);
    !f.is_empty() && f.len() <= 200 && !body.is_empty()
        && body.split('/').all(|s| !s.is_empty() && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)))
}

/// The hard guard: the configured folder must be a folder called `galaxy-studio`.
pub fn check_folder(f: &str) -> Result<()> {
    if f.trim().is_empty() {
        return Err(Error::NotSetUp("The server folder isn't set yet. Open Server settings and press \"Find web folder\".".into()));
    }
    if !plain_remote_dir(f) { return Err(Error::Unsafe(format!("\"{f}\" isn't a plain folder path"))); }
    if f.rsplit('/').next() != Some(FOLDER_NAME) {
        return Err(Error::Unsafe(format!("Cosmos Suite only writes inside a folder named {FOLDER_NAME}, not \"{f}\"")));
    }
    Ok(())
}

/// `<folder>/<rel>`, refusing anything that could leave `<folder>`.
pub fn remote_path(folder: &str, rel: &str) -> Result<String> {
    check_folder(folder)?;
    if !valid_rel_path(rel) { return Err(Error::Unsafe(format!("\"{rel}\" isn't a plain relative path"))); }
    Ok(format!("{folder}/{rel}"))
}

/// For the remote shell: quote everything but a leading `~/` (so the shell still expands it).
fn sh_arg(p: &str) -> String {
    match p.strip_prefix("~/") { Some(rest) => format!("~/'{rest}'"), None => format!("'{p}'") }
}
/// For scp (SFTP mode): a relative path is relative to the home folder.
fn scp_arg(p: &str) -> &str { p.strip_prefix("~/").unwrap_or(p) }

// ---------------------------------------------------------------- running ssh / scp

struct Out { stdout: Vec<u8>, stderr: String, code: Option<i32> }

/// Map ssh's English stderr to a plain-language error.
pub fn classify(stderr: &str, host: &str) -> Error {
    let s = stderr;
    let h = host.to_string();
    if s.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") || (s.contains("Host key for") && s.contains("has changed")) { return Error::HostKeyChanged(h); }
    if s.contains("Host key verification failed") || s.contains("host key is known") { return Error::HostNotTrusted(h); }
    if s.contains("Could not resolve hostname") { return Error::HostNotFound(h); }
    if s.contains("Permission denied (") || s.contains("Too many authentication failures") { return Error::KeyRejected; }
    if s.contains("UNPROTECTED PRIVATE KEY FILE") || s.contains("bad permissions") {
        return Error::Failed("Windows' ssh refuses the key file because other users can read it. Fix its permissions in File Explorer (Properties → Security) so only you have access.".into());
    }
    if s.contains("No such file or directory") && (s.contains("Load key") || s.contains("Identity file") || s.contains("no such identity")) {
        return Error::KeyMissing("the key file".into());
    }
    if s.contains("timed out") { return Error::Unreachable(h); }
    if ["Connection refused", "Network is unreachable", "No route to host", "Connection closed", "Connection reset", "kex_exchange_identification"].iter().any(|k| s.contains(k)) {
        return Error::Unreachable(h);
    }
    if s.contains("No such file or directory") { return Error::RemoteMissing("That file".into()); }
    let last = s.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ssh failed without a message");
    Error::Failed(format!("The server said: {}", last.chars().take(200).collect::<String>()))
}

fn run(exe: &Path, args: &[String], cwd: Option<&Path>, timeout: Duration, mut tick: impl FnMut()) -> Result<Out> {
    let mut cmd = Command::new(exe);
    if let Some(d) = cwd { cmd.current_dir(d); }
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    sys::no_window(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Error::SshMissing),
        Err(e) => return Err(e.into()),
    };
    // drain both pipes on threads: a full pipe buffer would otherwise stall ssh forever
    let mut so = child.stdout.take().expect("piped");
    let mut se = child.stderr.take().expect("piped");
    let t_out = std::thread::spawn(move || { let mut v = vec![]; let _ = so.read_to_end(&mut v); v });
    let t_err = std::thread::spawn(move || { let mut v = vec![]; let _ = se.read_to_end(&mut v); v });
    let end = Instant::now() + timeout;
    let status = loop {
        if let Some(s) = child.try_wait()? { break Some(s); }
        if Instant::now() >= end { let _ = child.kill(); let _ = child.wait(); break None; }
        tick();
        std::thread::sleep(Duration::from_millis(100));
    };
    let stdout = t_out.join().unwrap_or_default();
    let stderr = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned();
    match status {
        None => Err(Error::TimedOut),
        Some(s) => Ok(Out { stdout, stderr, code: s.code() }),
    }
}

/// The address that answered last (home network or internet), tried first for 10 minutes.
static PREFERRED: std::sync::Mutex<Option<(String, Instant)>> = std::sync::Mutex::new(None);

pub enum Dir { Down, Up }

impl Ssh {
    /// From Server settings. `need_folder` = false for Test connection / Find web folder.
    pub fn from_config(c: &Config, need_folder: bool) -> Result<Ssh> {
        let host = c.host.trim();
        if host.is_empty() { return Err(Error::NotSetUp("Type the server name in Server settings first.".into())); }
        if !valid_host(host) { return Err(Error::NotSetUp(format!("\"{host}\" isn't a valid server name."))); }
        if c.key_file.trim().is_empty() || (need_folder && c.folder.trim().is_empty()) {
            return Err(Error::NotSetUp("Publishing isn't set up on this PC: the user name, key file name and server folder are missing in Server settings (update.json).".into()));
        }
        let lan = c.lan_host.trim();
        if !lan.is_empty() && !valid_host(lan) { return Err(Error::NotSetUp(format!("\"{lan}\" isn't a valid home network address."))); }
        if !valid_user(c.user.trim()) { return Err(Error::NotSetUp("The user name can only contain letters, digits, dots, dashes and underscores.".into())); }
        if !valid_key_name(c.key_file.trim()) { return Err(Error::NotSetUp("The key file name should be just a file name from your .ssh folder, without its path.".into())); }
        if need_folder { check_folder(c.folder.trim())?; }
        let key = paths::find_ssh_key(c.key_file.trim()).ok_or_else(|| Error::KeyMissing(paths::ssh_key(c.key_file.trim()).display().to_string()))?;
        let mut hosts = vec![];
        if !lan.is_empty() && lan != host { hosts.push(lan.to_string()); }
        hosts.push(host.to_string());
        Ok(Ssh { hosts, host: host.into(), user: c.user.trim().into(), port: if c.port == 0 { 22 } else { c.port }, key, folder: c.folder.trim().trim_end_matches('/').into() })
    }

    /// Addresses to try, the one that worked recently first.
    fn order(&self) -> Vec<String> {
        let mut v = self.hosts.clone();
        if let Some((h, t)) = PREFERRED.lock().unwrap().clone() {
            if t.elapsed() < Duration::from_secs(600) && let Some(i) = v.iter().position(|x| *x == h) { let x = v.remove(i); v.insert(0, x); }
        }
        v
    }
    fn worked(&self, h: &str) { *PREFERRED.lock().unwrap() = Some((h.to_string(), Instant::now())); }

    fn dest(&self, host: &str) -> String { if self.user.is_empty() { host.to_string() } else { format!("{}@{host}", self.user) } }

    fn opts(&self, port_flag: &str, host: &str) -> Vec<String> {
        let mut v: Vec<String> = vec!["-i".into(), self.key.display().to_string(), port_flag.into(), self.port.to_string()];
        // the home-network address is checked against the server name's known_hosts entry, so
        // trusting updates.example.com once covers both; a different device at that LAN address fails
        let alias = format!("HostKeyAlias={}", self.host);
        let timeout = if host == self.host { "ConnectTimeout=10" } else { "ConnectTimeout=3" };
        for o in ["BatchMode=yes", "StrictHostKeyChecking=yes", timeout, "IdentitiesOnly=yes", "ServerAliveInterval=15", "ServerAliveCountMax=3", alias.as_str()] {
            v.push("-o".into());
            v.push(o.into());
        }
        v
    }

    /// Run a remote command (built only from validated, quoted parts). Tries the home-network
    /// address first; any connection failure there falls back to the internet name.
    fn ssh(&self, remote_cmd: &str, timeout: Duration) -> Result<Out> {
        let hosts = self.order();
        for (i, h) in hosts.iter().enumerate() {
            let mut a = self.opts("-p", h);
            a.push("--".into());
            a.push(self.dest(h));
            a.push(remote_cmd.into());
            let last = i + 1 == hosts.len();
            match run(&ssh_exe(), &a, None, timeout, || {}) {
                Ok(o) if o.code == Some(255) && !last => continue, // ssh itself failed: next address
                Ok(o) => { if o.code != Some(255) { self.worked(h); } return Ok(o); }
                Err(Error::TimedOut) if !last => continue,
                Err(e) => return Err(e),
            }
        }
        Err(Error::Unreachable(self.host.clone()))
    }

    /// scp runs inside the local file's folder and gets only its name: a Windows path like
    /// `C:\…` would otherwise look like a `host:path` to scp.
    fn scp(&self, cwd: &Path, local: &str, remote: &str, dir: Dir, timeout: Duration, mut tick: impl FnMut()) -> Result<()> {
        let hosts = self.order();
        let mut err = Error::Unreachable(self.host.clone());
        for (i, h) in hosts.iter().enumerate() {
            let mut a = self.opts("-P", h);
            a.push("-q".into());
            a.push("--".into());
            let r = format!("{}:{remote}", self.dest(h));
            match dir { Dir::Down => { a.push(r); a.push(local.into()); } Dir::Up => { a.push(local.into()); a.push(r); } }
            match run(&scp_exe(), &a, Some(cwd), timeout, &mut tick) {
                Ok(o) if o.code == Some(0) => { self.worked(h); return Ok(()); }
                Ok(o) => err = classify(&o.stderr, &self.host),
                Err(Error::SshMissing) => return Err(Error::SshMissing),
                Err(e) => err = e,
            }
            if i + 1 == hosts.len() { break; }
        }
        Err(err)
    }

    fn remote(&self, rel: &str) -> Result<String> { remote_path(&self.folder, rel) }
}

fn split(p: &Path) -> Result<(PathBuf, String)> {
    let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| ".".into());
    let name = p.file_name().ok_or_else(|| Error::Io(format!("{} isn't a file", p.display())))?.to_string_lossy().into_owned();
    // "-x" would be read as an option, "x:y" as a host
    let name = if name.starts_with('-') || name.contains(':') { format!(".{}{name}", std::path::MAIN_SEPARATOR) } else { name };
    Ok((dir, name))
}

// ---------------------------------------------------------------- the operations the updater needs

impl Transport {
    /// For "Connection details" and the log.
    pub fn describe(&self) -> String {
        match self {
            Transport::Web(w) => w.describe(),
            Transport::Ssh(x) => format!("ssh {}@{}", x.user, x.hosts.join(" / ")),
            Transport::Local(d) => d.display().to_string(),
        }
    }

    pub fn from_config(c: &Config) -> Result<Transport> { Ok(Transport::Ssh(Ssh::from_config(c, true)?)) }

    /// This build's update list (`<channel>/manifest.json`, or `manifest-x64.json` on x64) and its
    /// signature in one connection. None = nothing published yet.
    pub fn fetch_manifest(&self, channel: &str) -> Result<Option<(Vec<u8>, String)>> {
        self.fetch_list(channel, crate::manifest::list_name(crate::manifest::PLATFORM_WINDOWS))
    }

    /// `<channel>/<list>` (see `manifest::list_name`) and its signature in one connection.
    pub fn fetch_list(&self, channel: &str, list: &str) -> Result<Option<(Vec<u8>, String)>> {
        let (m, s) = (format!("{channel}/{list}"), format!("{channel}/{list}.sig"));
        match self {
            Transport::Local(root) => {
                let (mp, sp) = (root.join(&m), root.join(&s));
                if !mp.exists() { return Ok(None); }
                Ok(Some((std::fs::read(mp)?, std::fs::read_to_string(sp).unwrap_or_default())))
            }
            Transport::Web(w) if w.github() => crate::web::get(w, &signed_name(&m), 16 << 20)?.map(|b| split_signed(&b)).transpose(),
            Transport::Web(w) => {
                // a 404 at the home address may just be another site there: let the caller try the next way
                let Some(bytes) = crate::web::get(w, &m, 16 << 20)? else {
                    return if w.lan { Err(Error::RemoteMissing(format!("{m} at {}", w.base))) } else { Ok(None) };
                };
                let sig = crate::web::get(w, &s, 4096)?.ok_or(Error::BadSignature)?;
                Ok(Some((bytes, String::from_utf8_lossy(&sig).trim().to_string())))
            }
            Transport::Ssh(x) => {
                const SEP: &[u8] = b"\n--galaxy-update--\n";
                let cmd = format!("cat {} && printf '\\n--galaxy-update--\\n' && cat {}", sh_arg(&x.remote(&s)?), sh_arg(&x.remote(&m)?));
                let o = x.ssh(&cmd, Duration::from_secs(60))?;
                if o.code != Some(0) {
                    if o.code != Some(255) && o.stderr.contains("No such file") { return Ok(None); }
                    return Err(classify(&o.stderr, &x.host));
                }
                let at = o.stdout.windows(SEP.len()).position(|w| w == SEP).ok_or_else(|| Error::BadManifest("unexpected answer from the server".into()))?;
                let sig = String::from_utf8_lossy(&o.stdout[..at]).trim().to_string();
                Ok(Some((o.stdout[at + SEP.len()..].to_vec(), sig)))
            }
        }
    }

    /// Copy one remote file of `size` bytes to `dest`; `progress` gets the bytes written so far, a few times a second.
    pub fn download(&self, rel: &str, dest: &Path, size: u64, progress: &mut dyn FnMut(u64)) -> Result<()> {
        if let Some(d) = dest.parent() { std::fs::create_dir_all(d)?; }
        match self {
            Transport::Local(root) => {
                if !valid_rel_path(rel) { return Err(Error::Unsafe(rel.into())); }
                let src = root.join(rel);
                if !src.exists() { return Err(Error::RemoteMissing(rel.into())); }
                let n = std::fs::copy(src, dest)?;
                progress(n);
                Ok(())
            }
            Transport::Web(w) => crate::web::download(w, rel, dest, size, progress),
            Transport::Ssh(x) => {
                let remote = x.remote(rel)?;
                let d = dest.to_path_buf();
                let (dir, name) = split(dest)?;
                // no overall limit: ServerAlive notices a dead connection; 6 h covers a slow phone hotspot
                x.scp(&dir, &name, scp_arg(&remote), Dir::Down, Duration::from_secs(6 * 3600), || {
                    if let Ok(m) = std::fs::metadata(&d) { progress(m.len()); }
                })
            }
        }
    }

    pub fn upload(&self, src: &Path, rel: &str) -> Result<()> {
        match self {
            Transport::Local(root) => {
                if !valid_rel_path(rel) { return Err(Error::Unsafe(rel.into())); }
                let d = root.join(rel);
                if let Some(p) = d.parent() { std::fs::create_dir_all(p)?; }
                std::fs::copy(src, d)?;
                Ok(())
            }
            Transport::Web(_) => Err(read_only()),
            Transport::Ssh(x) => {
                let remote = x.remote(rel)?;
                let (dir, name) = split(src)?;
                x.scp(&dir, &name, scp_arg(&remote), Dir::Up, Duration::from_secs(6 * 3600), || {})
            }
        }
    }

    /// `mkdir -p` for folders below the galaxy-studio folder (the folder itself is created too).
    pub fn mkdirs(&self, rels: &[String]) -> Result<()> {
        match self {
            Transport::Local(root) => {
                for r in rels {
                    if !valid_rel_path(r) { return Err(Error::Unsafe(r.clone())); }
                    std::fs::create_dir_all(root.join(r))?;
                }
                Ok(())
            }
            Transport::Web(_) => Err(read_only()),
            Transport::Ssh(x) => {
                let mut cmd = String::from("mkdir -p");
                for r in rels { cmd.push(' '); cmd.push_str(&sh_arg(&x.remote(r)?)); }
                let o = x.ssh(&cmd, Duration::from_secs(60))?;
                if o.code == Some(0) { Ok(()) } else { Err(classify(&o.stderr, &x.host)) }
            }
        }
    }

    /// Web server reads as "nobody": folders 755, files 644 (whatever the server's umask is).
    pub fn set_modes(&self, dirs: &[String], files: &[String]) -> Result<()> {
        let x = match self { Transport::Ssh(x) => x, Transport::Web(_) => return Err(read_only()), Transport::Local(_) => return Ok(()) };
        let mut cmd = String::from("true");
        for (mode, list) in [("755", dirs), ("644", files)] {
            if list.is_empty() { continue; }
            cmd.push_str(&format!(" && chmod {mode}"));
            for r in list { cmd.push(' '); cmd.push_str(&sh_arg(&x.remote(r)?)); }
        }
        let o = x.ssh(&cmd, Duration::from_secs(60))?;
        if o.code == Some(0) { Ok(()) } else { Err(classify(&o.stderr, &x.host)) }
    }

    /// Names inside a folder (empty if it doesn't exist).
    pub fn list_dir(&self, rel: &str) -> Result<Vec<String>> {
        match self {
            Transport::Local(root) => {
                if !valid_rel_path(rel) { return Err(Error::Unsafe(rel.into())); }
                Ok(std::fs::read_dir(root.join(rel)).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default())
            }
            Transport::Web(_) => Err(read_only()),
            Transport::Ssh(x) => {
                let o = x.ssh(&format!("ls -1 {} 2>/dev/null; true", sh_arg(&x.remote(rel)?)), Duration::from_secs(60))?;
                if o.code != Some(0) { return Err(classify(&o.stderr, &x.host)); }
                Ok(String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
            }
        }
    }

    /// Delete one release folder `<channel>/<App>/<version>` (never anything shallower).
    pub fn remove_release_dir(&self, rel: &str) -> Result<()> {
        if !valid_rel_path(rel) || rel.split('/').count() != 3 { return Err(Error::Unsafe(format!("won't delete \"{rel}\""))); }
        match self {
            Transport::Local(root) => Ok(std::fs::remove_dir_all(root.join(rel))?),
            Transport::Web(_) => Err(read_only()),
            Transport::Ssh(x) => {
                let o = x.ssh(&format!("rm -rf -- {}", sh_arg(&x.remote(rel)?)), Duration::from_secs(120))?;
                if o.code == Some(0) { Ok(()) } else { Err(classify(&o.stderr, &x.host)) }
            }
        }
    }

    /// Upload the new manifest + signature next to the old ones, then swap them in with `mv`
    /// so clients never download a half-written list.
    pub fn put_manifest(&self, channel: &str, list: &str, manifest: &[u8], sig: &str) -> Result<()> {
        let (m, s) = (format!("{channel}/{list}"), format!("{channel}/{list}.sig"));
        match self {
            Transport::Local(root) => {
                paths::write_atomic(&root.join(&s), sig.as_bytes())?;
                paths::write_atomic(&root.join(&m), manifest)?;
                paths::write_atomic(&root.join(signed_name(&m)), &join_signed(manifest, sig))?;
                Ok(())
            }
            Transport::Web(_) => Err(read_only()),
            Transport::Ssh(x) => {
                let tmp = std::env::temp_dir().join(format!("galaxy-update-{}", std::process::id()));
                std::fs::create_dir_all(&tmp)?;
                let (tm, ts) = (tmp.join("manifest.json"), tmp.join("manifest.json.sig"));
                std::fs::write(&tm, manifest)?;
                std::fs::write(&ts, sig)?;
                let r = (|| {
                    self.upload(&ts, &format!("{s}.new"))?;
                    self.upload(&tm, &format!("{m}.new"))?;
                    let cmd = format!("chmod 644 {0} {2} && mv -f {0} {1} && mv -f {2} {3}",
                        sh_arg(&x.remote(&format!("{s}.new"))?), sh_arg(&x.remote(&s)?),
                        sh_arg(&x.remote(&format!("{m}.new"))?), sh_arg(&x.remote(&m)?));
                    let o = x.ssh(&cmd, Duration::from_secs(60))?;
                    if o.code == Some(0) { Ok(()) } else { Err(classify(&o.stderr, &x.host)) }
                })();
                let _ = std::fs::remove_dir_all(&tmp);
                r
            }
        }
    }
}

// ---------------------------------------------------------------- Server settings helpers (user-initiated only)

/// "Test connection": `ssh … echo ok`, plus whether the updates folder exists yet.
pub fn test_connection(c: &Config) -> Result<String> {
    let x = Ssh::from_config(c, false)?;
    let folder_ok = check_folder(&x.folder).is_ok();
    let cmd = if folder_ok { format!("echo ok; test -d {} && echo has-folder", sh_arg(&x.folder)) } else { "echo ok".into() };
    let o = x.ssh(&cmd, Duration::from_secs(30))?;
    let out = String::from_utf8_lossy(&o.stdout);
    if !out.lines().any(|l| l.trim() == "ok") { return Err(classify(&o.stderr, &x.host)); }
    Ok(if !folder_ok {
        format!("Connected to {}. Next, press \"Find web folder\".", x.host)
    } else if out.contains("has-folder") {
        format!("Connected to {}. The updates folder is there.", x.host)
    } else {
        format!("Connected to {}. The updates folder will be created the first time you publish.", x.host)
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct WebDir { pub path: String, pub has_releases: bool }

/// "Find web folder": read-only search for the folder the web server shares (it holds ping.json and
/// its .zip releases). Never changes anything on the server.
pub fn find_web_folder(c: &Config) -> Result<Vec<WebDir>> {
    let x = Ssh::from_config(c, false)?;
    let cmd = r#"for d in ~ /srv /var/www /opt /home; do find "$d" -maxdepth 4 -name ping.json 2>/dev/null; done | sort -u | head -5 | while read -r f; do p=$(dirname "$f"); if ls "$p"/*.zip >/dev/null 2>&1; then echo "W $p"; else echo "C $p"; fi; done"#;
    let o = x.ssh(cmd, Duration::from_secs(90))?;
    if o.code == Some(255) { return Err(classify(&o.stderr, &x.host)); }
    Ok(parse_web_dirs(&String::from_utf8_lossy(&o.stdout)))
}

/// Lines of `W <dir>` (also has .zip releases) or `C <dir>` (only ping.json), best first.
pub fn parse_web_dirs(out: &str) -> Vec<WebDir> {
    let mut v: Vec<WebDir> = out.lines().filter_map(|l| {
        let (tag, p) = l.trim().split_once(' ')?;
        let p = p.trim().trim_end_matches('/');
        (p.starts_with('/') && plain_remote_dir(p)).then(|| WebDir { path: p.into(), has_releases: tag == "W" })
    }).collect();
    v.sort_by_key(|d| !d.has_releases);
    v.dedup_by(|a, b| a.path == b.path);
    v
}

/// The updates folder for a web folder found above.
pub fn folder_in(web_dir: &str) -> String { format!("{}/{FOLDER_NAME}", web_dir.trim_end_matches('/')) }
