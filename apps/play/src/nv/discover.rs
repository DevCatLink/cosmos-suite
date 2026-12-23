//! Host discovery: mDNS browse for `_nvstream._tcp` (Sunshine and GeForce Experience announce it).
//! Runs only while the host list is on screen; dropping `Discovery` stops the mDNS daemon.

use std::sync::mpsc::{Receiver, channel};

use mdns_sd::{ServiceDaemon, ServiceEvent};

pub struct Found { pub name: String, pub address: String }

pub struct Discovery { daemon: ServiceDaemon, rx: Receiver<Found> }

const SERVICE: &str = "_nvstream._tcp.local.";

impl Discovery {
    /// `wake` is called from the browse thread when something was found (repaint the UI).
    pub fn start(wake: impl Fn() + Send + 'static) -> Result<Discovery, String> {
        let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
        let events = daemon.browse(SERVICE).map_err(|e| e.to_string())?;
        let (tx, rx) = channel();
        std::thread::Builder::new().name("mdns".into()).spawn(move || {
            // ends when the daemon shuts down (the channel closes)
            while let Ok(ev) = events.recv() {
                if let ServiceEvent::ServiceResolved(info) = ev {
                    let name = info.get_fullname().split("._nvstream").next().unwrap_or("").to_string();
                    let addr = info.get_addresses_v4().into_iter().next().map(|a| a.to_string())
                        .unwrap_or_else(|| info.get_hostname().trim_end_matches('.').to_string());
                    if addr.is_empty() { continue; }
                    if tx.send(Found { name, address: addr }).is_err() { break; }
                    wake();
                }
            }
        }).map_err(|e| e.to_string())?;
        Ok(Discovery { daemon, rx })
    }

    pub fn poll(&self) -> Vec<Found> { self.rx.try_iter().collect() }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.daemon.stop_browse(SERVICE);
        let _ = self.daemon.shutdown();
    }
}
