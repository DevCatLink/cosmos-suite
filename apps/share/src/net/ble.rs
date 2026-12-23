//! Bluetooth LE side of Quick Share (WinRT, no extra drivers).
//! - Listener: phones that open the Quick Share sheet broadcast service data for UUID 0xFE2C.
//!   When we hear one we re-announce on mDNS, because Android may otherwise miss a service that
//!   was announced before it started looking. Filtered in the Bluetooth stack (byte pattern), so
//!   unrelated beacons never wake us.
//! - Beacon: while the user picks a phone to send to, we broadcast the same kind of service data,
//!   which makes nearby phones show "Device nearby is sharing" and become visible.
//! Service-data bytes as used by rquickshare (GPL-3.0).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Devices::Bluetooth::Advertisement::*;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataWriter, IBuffer};

const SERVICE_UUID16: [u8; 2] = [0x2C, 0xFE]; // 0xFE2C little-endian
const BEACON: [u8; 24] = [252, 18, 142, 1, 66, 0, 0, 0, 0, 0, 0, 0, 0, 0, 191, 45, 91, 160, 225, 216, 117, 36, 202, 0];

static WATCHER: Mutex<Option<BluetoothLEAdvertisementWatcher>> = Mutex::new(None);
static PUBLISHER: Mutex<Option<(BluetoothLEAdvertisementPublisher, Instant)>> = Mutex::new(None);
static LAST: Mutex<Option<Instant>> = Mutex::new(None);

fn buffer(b: &[u8]) -> windows::core::Result<IBuffer> {
    let w = DataWriter::new()?;
    w.WriteBytes(b)?;
    w.DetachBuffer()
}

/// Start/stop listening for phones' Quick Share beacons.
pub fn listen(on: bool) {
    let mut g = WATCHER.lock().unwrap();
    if !on {
        if let Some(w) = g.take() { let _ = w.Stop(); }
        return;
    }
    if g.is_some() { return; }
    let r = (|| -> windows::core::Result<BluetoothLEAdvertisementWatcher> {
        let w = BluetoothLEAdvertisementWatcher::new()?;
        w.SetScanningMode(BluetoothLEScanningMode::Passive)?;
        let pat = BluetoothLEAdvertisementBytePattern::new()?;
        pat.SetDataType(0x16)?; // Service Data - 16-bit UUID
        pat.SetOffset(0)?;
        pat.SetData(&buffer(&SERVICE_UUID16)?)?;
        w.AdvertisementFilter()?.BytePatterns()?.Append(&pat)?;
        w.Received(&TypedEventHandler::new(|_, _| {
            let mut last = LAST.lock().unwrap();
            if last.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
                *last = Some(Instant::now());
                crate::net::mdns::reannounce();
            }
            Ok(())
        }))?;
        w.Start()?;
        Ok(w)
    })();
    match r {
        Ok(w) => *g = Some(w),
        Err(e) => crate::log(&format!("bluetooth listener unavailable: {e}")),
    }
}

/// Broadcast the "nearby is sharing" beacon for up to two minutes (or until `false`).
pub fn beacon(on: bool) -> Result<(), String> {
    let mut g = PUBLISHER.lock().unwrap();
    if let Some((p, _)) = g.take() { let _ = p.Stop(); }
    if !on { return Ok(()); }
    let p = (|| -> windows::core::Result<BluetoothLEAdvertisementPublisher> {
        let p = BluetoothLEAdvertisementPublisher::new()?;
        let sec = BluetoothLEAdvertisementDataSection::new()?;
        sec.SetDataType(0x16)?;
        let mut data = SERVICE_UUID16.to_vec();
        data.extend_from_slice(&BEACON);
        sec.SetData(&buffer(&data)?)?;
        p.Advertisement()?.DataSections()?.Append(&sec)?;
        p.Start()?;
        Ok(p)
    })().map_err(|e| format!("Bluetooth beacon unavailable ({e}). Is Bluetooth on?"))?;
    *g = Some((p, Instant::now()));
    drop(g);
    // stop automatically: an endless beacon would keep phones' "nearby sharing" prompt up
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(120));
        let mut g = PUBLISHER.lock().unwrap();
        if g.as_ref().is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(119)) {
            if let Some((p, _)) = g.take() { let _ = p.Stop(); }
        }
    });
    Ok(())
}
