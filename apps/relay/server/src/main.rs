//! `galaxy-relay`: the Cosmos Relay daemon for the user's relay server.
//!
//! ```text
//! galaxy-relay serve      [--config /etc/galaxy-relay/config.json]   run (systemd, user galaxy-relay)
//! galaxy-relay gen-cert   [--config …] [--force]                     LAN TLS certificate (install.sh, as root)
//! galaxy-relay info       [--config …]                               JSON: LAN address, cert fingerprint, public URL
//! galaxy-relay devices-put [--config …]  < devices.json              replace the device list (the laptop, over SSH)
//! galaxy-relay check      [--config …]                               validate config + devices file
//! galaxy-relay version
//! ```
//! The daemon only stores sealed (end-to-end encrypted) bytes; see the galaxy_relay crate docs.

mod config;
mod serve;
mod store;

use std::io::Read;
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use galaxy_relay::api::{DevicesFile, ServerInfo};

use crate::config::Config;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    let cfg_path = args.windows(2).find(|w| w[0] == "--config").map(|w| w[1].clone()).unwrap_or_else(|| config::DEFAULT_PATH.to_string());
    let force = args.iter().any(|a| a == "--force");
    let res = match cmd {
        "serve" => serve(&cfg_path),
        "gen-cert" => gen_cert(&cfg_path, force),
        "info" => Config::load(&cfg_path).map(|c| print_info(&c, None)),
        "devices-put" => devices_put(&cfg_path),
        "check" => check(&cfg_path),
        "version" | "--version" => { println!("galaxy-relay {}", env!("CARGO_PKG_VERSION")); Ok(()) }
        _ => { eprintln!("usage: galaxy-relay serve|gen-cert|info|devices-put|check|version [--config PATH]"); std::process::exit(2) }
    };
    if let Err(e) = res {
        if cmd == "devices-put" || cmd == "info" {
            // the laptop parses stdout
            println!("{}", serde_json::to_string(&ServerInfo { ok: false, error: Some(e.clone()), version: env!("CARGO_PKG_VERSION").into(), ..Default::default() }).unwrap());
        }
        eprintln!("galaxy-relay: {e}");
        std::process::exit(1);
    }
}

fn serve(cfg_path: &str) -> Result<(), String> {
    let cfg = Config::load(cfg_path)?;
    let data = cfg.data_dir.clone();
    let store = store::Store::open(cfg.clone(), Box::new(move || store::disk_free(&data))).map_err(|e| format!("data dir: {e}"))?;
    let srv = serve::Server::new(cfg.clone(), store);
    eprintln!("galaxy-relay {} starting: quota {} MB, max item {} MB, expiry {} days, min free {} MB, {} devices",
        env!("CARGO_PKG_VERSION"), cfg.quota_mb, cfg.max_item_mb, cfg.expiry_days, cfg.min_free_mb, srv.devices.count());

    let local = TcpListener::bind(&cfg.local_listen).map_err(|e| format!("listen {}: {e}", cfg.local_listen))?;
    eprintln!("listening on {} (for nginx)", cfg.local_listen);
    { let s = srv.clone(); std::thread::spawn(move || s.serve_local(local)); }

    if !cfg.lan_listen.is_empty() {
        let tls = serve::lan_tls(&cfg)?;
        let addr: SocketAddr = cfg.lan_listen.parse().map_err(|_| "lan_listen".to_string())?;
        let s = srv.clone();
        std::thread::spawn(move || {
            // The LAN address may come up after us (DHCP): keep trying instead of failing the unit.
            let mut warned = false;
            loop {
                match TcpListener::bind(addr) {
                    Ok(l) => { eprintln!("listening on {addr} (home network, TLS)"); s.serve_lan(l, tls); return; }
                    Err(e) => { if !warned { eprintln!("listen {addr}: {e}; retrying every 10 s"); warned = true; } std::thread::sleep(Duration::from_secs(10)); }
                }
            }
        });
    }

    // Housekeeping: expiry, stale uploads, removed devices.
    let mut known_before = srv.devices.count();
    loop {
        let n = srv.store.sweep();
        if n > 0 { eprintln!("expired {n} item(s)"); }
        let now = srv.devices.count();
        if now != known_before { srv.store.forget_devices(&|id| srv.devices.known(id)); known_before = now; }
        std::thread::sleep(Duration::from_secs(300));
    }
}

fn gen_cert(cfg_path: &str, force: bool) -> Result<(), String> {
    let cfg = Config::load(cfg_path)?;
    if cfg.lan_cert.exists() && cfg.lan_key.exists() && !force {
        eprintln!("LAN certificate already exists ({}), keeping it", cfg.lan_cert.display());
        print_info(&cfg, None);
        return Ok(());
    }
    let mut names = vec!["galaxy-relay".to_string()];
    if let Ok(a) = cfg.lan_listen.parse::<SocketAddr>() { names.push(a.ip().to_string()); }
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(|e| e.to_string())?;
    let mut params = rcgen::CertificateParams::new(names).map_err(|e| e.to_string())?;
    params.distinguished_name.push(rcgen::DnType::CommonName, "Cosmos Relay (relay server)");
    params.not_after = rcgen::date_time_ymd(2046, 1, 1);
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    write_mode(&cfg.lan_key, &key.serialize_der(), 0o640)?;
    write_mode(&cfg.lan_cert, cert.der(), 0o644)?;
    eprintln!("wrote {} and {}", cfg.lan_cert.display(), cfg.lan_key.display());
    print_info(&cfg, None);
    Ok(())
}

fn write_mode(p: &std::path::Path, b: &[u8], mode: u32) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let tmp = p.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::io::Write::write_all(&mut f, b).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, p).map_err(|e| format!("{}: {e}", p.display()))
}

fn print_info(cfg: &Config, devices: Option<usize>) {
    let lan_fp = std::fs::read(&cfg.lan_cert).map(|d| galaxy_relay::cert_fingerprint(&d)).unwrap_or_default();
    let devices = devices.unwrap_or_else(|| {
        std::fs::read(&cfg.devices_file).ok().and_then(|b| serde_json::from_slice::<DevicesFile>(&b).ok()).map(|f| f.devices.len()).unwrap_or(0)
    });
    let info = ServerInfo {
        ok: true, error: None, version: env!("CARGO_PKG_VERSION").into(),
        lan: if lan_fp.is_empty() { String::new() } else { cfg.lan_listen.clone() },
        lan_fp, public_url: cfg.public_url.clone(), devices,
    };
    println!("{}", serde_json::to_string(&info).unwrap());
}

/// Replace the device list (stdin, JSON). Run by the user's user over SSH from the laptop; the
/// daemon picks the change up within seconds. Validated before it replaces the old file.
fn devices_put(cfg_path: &str) -> Result<(), String> {
    let cfg = Config::load(cfg_path)?;
    let mut b = Vec::new();
    std::io::stdin().take(64 * 1024).read_to_end(&mut b).map_err(|e| e.to_string())?;
    let f: DevicesFile = serde_json::from_slice(&b).map_err(|e| format!("devices JSON: {e}"))?;
    f.validate()?;
    let pretty = serde_json::to_vec_pretty(&f).map_err(|e| e.to_string())?;
    write_mode(&cfg.devices_file, &pretty, 0o640)?;
    print_info(&cfg, Some(f.devices.len()));
    Ok(())
}

fn check(cfg_path: &str) -> Result<(), String> {
    let cfg = Config::load(cfg_path)?;
    match std::fs::read(&cfg.devices_file) {
        Ok(b) => {
            let f: DevicesFile = serde_json::from_slice(&b).map_err(|e| format!("devices file: {e}"))?;
            f.validate()?;
            eprintln!("config OK, {} device(s) registered", f.devices.len());
        }
        Err(_) => eprintln!("config OK, no devices registered yet (the laptop adds them)"),
    }
    if !cfg.lan_listen.is_empty() { serve::lan_tls(&cfg)?; eprintln!("LAN certificate OK"); }
    Ok(())
}

#[cfg(test)]
mod tests;
