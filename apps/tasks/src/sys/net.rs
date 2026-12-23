//! Network: throughput of the Wi-Fi and Bluetooth adapters (GetIfTable2 octet counters, one call),
//! and per process the number of open TCP connections (GetExtendedTcpTable, IPv4 + IPv6).
//!
//! Per-process *bytes* need a kernel ETW session (what Task Manager uses); Cosmos Tasks avoids that
//! always-on tracing cost, so the process list shows connections, not Mbps.

use std::collections::HashMap;
use std::time::Instant;

use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

#[derive(Clone, Debug, Default)]
pub struct Adapter {
    pub name: String,
    pub wifi: bool,
    pub bluetooth: bool,
    /// bytes/s
    pub rx: f32,
    pub tx: f32,
    /// Link speed, bits/s; 0 when the adapter doesn't know.
    pub speed: u64,
}

pub struct Rates { prev: HashMap<u64, (u64, u64)>, at: Option<Instant> }

impl Rates {
    pub fn new() -> Self { Rates { prev: HashMap::new(), at: None } }

    /// Up adapters that are Wi-Fi, Bluetooth or wired hardware (virtual/filter adapters skipped).
    pub fn sample(&mut self) -> Vec<Adapter> {
        let dt = self.at.map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
        self.at = Some(Instant::now());
        let mut out = vec![];
        let mut next = HashMap::new();
        unsafe {
            let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table).is_err() || table.is_null() { return out; }
            let t = &*table;
            let rows = std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize);
            for r in rows {
                // bit 0 = HardwareInterface: skips virtual, filter and tunnel adapters
                if r.OperStatus != IfOperStatusUp || r.InterfaceAndOperStatusFlags._bitfield & 1 == 0 { continue; }
                let desc = String::from_utf16_lossy(&r.Description[..r.Description.iter().position(|&c| c == 0).unwrap_or(r.Description.len())]);
                let alias = String::from_utf16_lossy(&r.Alias[..r.Alias.iter().position(|&c| c == 0).unwrap_or(r.Alias.len())]);
                let wifi = r.Type == 71; // IF_TYPE_IEEE80211
                let bluetooth = desc.to_lowercase().contains("bluetooth");
                if r.Type == 24 { continue; } // loopback
                let key = r.InterfaceLuid.Value;
                let (rx_b, tx_b) = (r.InOctets, r.OutOctets);
                next.insert(key, (rx_b, tx_b));
                let (rx, tx) = match (self.prev.get(&key), dt > 0.0) {
                    (Some(&(prx, ptx)), true) => (rx_b.saturating_sub(prx) as f32 / dt, tx_b.saturating_sub(ptx) as f32 / dt),
                    _ => (0.0, 0.0),
                };
                out.push(Adapter { name: if alias.is_empty() { desc } else { alias }, wifi, bluetooth, rx, tx, speed: [r.ReceiveLinkSpeed, r.TransmitLinkSpeed].into_iter().filter(|&s| s != u64::MAX).max().unwrap_or(0) });
            }
            FreeMibTable(table as _);
        }
        self.prev = next;
        out.sort_by_key(|a| (!a.wifi, !a.bluetooth, a.name.clone()));
        out
    }
}

/// pid → open TCP connections (listening sockets not counted).
pub fn connections() -> HashMap<u32, u16> {
    let mut out: HashMap<u32, u16> = HashMap::new();
    let mut count = |pid: u32| { let n = out.entry(pid).or_default(); *n = n.saturating_add(1); };
    for af in [AF_INET.0 as u32, AF_INET6.0 as u32] {
        let mut size = 0u32;
        unsafe {
            let _ = GetExtendedTcpTable(None, &mut size, false, af, TCP_TABLE_OWNER_PID_CONNECTIONS, 0);
            if size == 0 { continue; }
            let mut buf = vec![0u64; size as usize / 8 + 16];
            size = (buf.len() * 8) as u32;
            if GetExtendedTcpTable(Some(buf.as_mut_ptr() as _), &mut size, false, af, TCP_TABLE_OWNER_PID_CONNECTIONS, 0) != 0 { continue; }
            if af == AF_INET.0 as u32 {
                let t = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
                for r in std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize) { count(r.dwOwningPid); }
            } else {
                let t = &*(buf.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID);
                for r in std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize) { count(r.dwOwningPid); }
            }
        }
    }
    out
}
