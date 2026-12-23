//! Registering devices on the relay server, from the laptop, over SSH.
//!
//! The laptop already has SSH access (Windows OpenSSH and a key file). We never read or copy the
//! key: only its path is passed to `ssh.exe`, with `BatchMode=yes` (never prompt) and
//! `StrictHostKeyChecking=yes` (an unknown or changed host key fails instead of being accepted).
//! The remote side is `galaxy-relay devices-put`, which validates the list and replaces
//! `/etc/galaxy-relay/devices/devices.json` atomically; it prints [`ServerInfo`] (LAN address,
//! LAN certificate fingerprint, public URL), so the laptop learns the endpoints from a trusted channel.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::api::{DevicesFile, ServerInfo};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshTarget {
    pub ssh_exe: PathBuf,
    /// Private key file (path only; never opened by us).
    pub key: PathBuf,
    pub user: String,
    /// Tried in order: the LAN address first (a public name often can't be reached from inside its own network).
    pub hosts: Vec<String>,
    pub port: u16,
    /// Remote command.
    pub remote_bin: String,
}

/// No server is built in: `user`, `key` and `hosts` are empty until [`SshTarget::from_settings`].
impl Default for SshTarget {
    fn default() -> Self {
        SshTarget {
            ssh_exe: if cfg!(windows) { PathBuf::from(r"C:\Windows\System32\OpenSSH\ssh.exe") } else { PathBuf::from("ssh") },
            key: PathBuf::new(),
            user: String::new(),
            hosts: vec![],
            port: 22,
            remote_bin: "/usr/local/bin/galaxy-relay".into(),
        }
    }
}

/// The fields we read from Cosmos Update's `%LOCALAPPDATA%\GalaxyStudio\update.json` (never written here).
#[derive(Deserialize)]
#[serde(default)]
struct ServerSettings { user: String, lan_host: String, host: String, port: u16, key_file: String }

impl Default for ServerSettings {
    fn default() -> Self { ServerSettings { user: String::new(), lan_host: String::new(), host: String::new(), port: 22, key_file: String::new() } }
}

impl SshTarget {
    /// The relay server as set up on this PC; `None` when the file or a needed value is missing.
    pub fn from_settings(file: &Path) -> Option<SshTarget> {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)?;
        Self::parse(&std::fs::read(file).ok()?, &home)
    }

    fn parse(json: &[u8], home: &Path) -> Option<SshTarget> {
        let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json); // Notepad / PowerShell add a BOM
        let s: ServerSettings = serde_json::from_slice(json).ok()?;
        // these become ssh arguments: no spaces, nothing that could read as an option
        let plain = |v: &str| !v.is_empty() && !v.starts_with('-') && !v.contains(|c: char| c.is_whitespace() || c.is_control() || c == '@');
        let hosts: Vec<String> = [s.lan_host, s.host].into_iter().filter(|h| plain(h)).collect();
        let key_ok = !s.key_file.is_empty() && s.key_file != ".." && !s.key_file.contains(['/', '\\', ':']);
        if !plain(&s.user) || hosts.is_empty() || !key_ok || s.port == 0 { return None; }
        Some(SshTarget { key: home.join(".ssh").join(s.key_file), user: s.user, hosts, port: s.port, ..Default::default() })
    }
}

/// Error text when this PC has no server details (see [`SshTarget::from_settings`]).
pub const NOT_CONFIGURED: &str = "Not set up on this PC";

/// Error text when the relay server answers but has no `galaxy-relay` installed (yet).
pub const NOT_INSTALLED: &str = "Not set up on your relay server yet";

/// Run `remote_bin <args>` on the first host that answers, with `stdin` piped in. Returns stdout.
pub fn run(t: &SshTarget, args: &str, stdin: &[u8]) -> Result<String, String> {
    if !t.key.exists() { return Err(format!("SSH key {} not found", t.key.display())); }
    let mut errors = Vec::new();
    for host in &t.hosts {
        let mut cmd = Command::new(&t.ssh_exe);
        cmd.arg("-i").arg(&t.key)
            .args(["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o", "IdentitiesOnly=yes", "-o", "ConnectTimeout=6",
                   "-o", "ServerAliveInterval=10", "-o", "ServerAliveCountMax=2", "-p", &t.port.to_string()])
            .arg(format!("{}@{}", t.user, host))
            .arg(format!("{} {}", t.remote_bin, args))
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashes from the taskbar
        }
        let mut child = match cmd.spawn() { Ok(c) => c, Err(e) => return Err(format!("can't start {}: {e}", t.ssh_exe.display())) };
        if let Some(mut si) = child.stdin.take() { let _ = si.write_all(stdin); }
        let mut out_pipe = child.stdout.take().unwrap();
        let mut err_pipe = child.stderr.take().unwrap();
        let out_t = std::thread::spawn(move || { let mut s = String::new(); let _ = out_pipe.read_to_string(&mut s); s });
        let err_t = std::thread::spawn(move || { let mut s = String::new(); let _ = err_pipe.read_to_string(&mut s); s });
        let deadline = Instant::now() + Duration::from_secs(40);
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
                _ => { let _ = child.kill(); let _ = child.wait(); break None; }
            }
        };
        let (out, err) = (out_t.join().unwrap_or_default(), err_t.join().unwrap_or_default());
        match status {
            Some(s) if s.success() => return Ok(out),
            // 255 = ssh itself failed (host unreachable, key refused): try the next address
            Some(s) if s.code() == Some(255) => errors.push(format!("{host}: {}", err.lines().last().unwrap_or("connection failed").trim())),
            // 127 = the remote shell has no galaxy-relay: the server side isn't installed yet
            Some(s) if s.code() == Some(127) => return Err(NOT_INSTALLED.into()),
            Some(_) => {
                // the remote command ran and failed: its JSON on stdout says why
                if let Some(i) = out.lines().rev().find_map(|l| serde_json::from_str::<ServerInfo>(l).ok()) {
                    return Err(i.error.unwrap_or_else(|| "server refused".into()));
                }
                return Err(format!("{host}: {}", err.lines().last().unwrap_or("remote command failed").trim()));
            }
            None => errors.push(format!("{host}: timed out")),
        }
    }
    Err(errors.join("; "))
}

fn parse_info(out: &str) -> Result<ServerInfo, String> {
    let info = out.lines().rev().find_map(|l| serde_json::from_str::<ServerInfo>(l.trim()).ok()).ok_or("unexpected answer from the server")?;
    if !info.ok { return Err(info.error.unwrap_or_else(|| "server refused".into())); }
    Ok(info)
}

/// Replace the device list on the server.
pub fn put_devices(t: &SshTarget, f: &DevicesFile) -> Result<ServerInfo, String> {
    f.validate()?;
    let body = serde_json::to_vec(f).map_err(|e| e.to_string())?;
    parse_info(&run(t, "devices-put", &body)?)
}

/// LAN address, certificate fingerprint and public URL, without changing anything.
pub fn info(t: &SshTarget) -> Result<ServerInfo, String> { parse_info(&run(t, "info", &[])?) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_details_come_from_the_settings_file_only() {
        let home = Path::new("/h");
        let p = |s: &str| SshTarget::parse(s.as_bytes(), home);
        let t = p(r#"{"user":"me","lan_host":"10.0.0.2","host":"example.org","key_file":"id_home","folder":"/x","auto":true}"#).unwrap();
        assert_eq!((t.user.as_str(), t.hosts.clone(), t.port), ("me", vec!["10.0.0.2".to_string(), "example.org".into()], 22));
        assert_eq!(t.key, home.join(".ssh").join("id_home"));
        assert_eq!(p("\u{feff}{\"user\":\"me\",\"host\":\"example.org\",\"port\":2222,\"key_file\":\"k\"}").unwrap().port, 2222);
        for bad in ["", "{}", "not json", r#"{"user":"me","host":"example.org"}"#, r#"{"user":"me","key_file":"k"}"#, r#"{"host":"example.org","key_file":"k"}"#,
                    r#"{"user":"me","host":"example.org","key_file":"../k"}"#, r#"{"user":"-oProxyCommand=x","host":"example.org","key_file":"k"}"#] {
            assert!(p(bad).is_none(), "{bad}");
        }
        let d = SshTarget::default();
        assert!(d.user.is_empty() && d.hosts.is_empty() && d.key.as_os_str().is_empty());
    }
}
