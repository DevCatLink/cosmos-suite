//! Boot-to-desktop time from the Diagnostics-Performance log (event 100, "BootTime" in ms).
//! The log is often readable only by administrators; then None is returned and the UI says so.

use windows::Win32::System::EventLog::*;
use windows::core::w;

/// (boot time in ms, when as text) of the most recent boot measurement.
pub fn last_boot() -> Option<(u64, String)> {
    unsafe {
        let q = EvtQuery(None, w!("Microsoft-Windows-Diagnostics-Performance/Operational"), w!("*[System[EventID=100]]"),
            EvtQueryChannelPath.0 | EvtQueryReverseDirection.0).ok()?;
        let mut ev = [0isize; 1];
        let mut n = 0u32;
        let ok = EvtNext(q, &mut ev, 1000, 0, &mut n).is_ok() && n == 1;
        let mut xml = None;
        if ok {
            let h = EVT_HANDLE(ev[0]);
            let mut used = 0u32;
            let mut props = 0u32;
            let _ = EvtRender(None, h, EvtRenderEventXml.0, 0, None, &mut used, &mut props);
            let mut buf = vec![0u16; used as usize / 2 + 1];
            if EvtRender(None, h, EvtRenderEventXml.0, (buf.len() * 2) as u32, Some(buf.as_mut_ptr() as _), &mut used, &mut props).is_ok() {
                xml = Some(String::from_utf16_lossy(&buf[..(used as usize / 2).saturating_sub(1)]));
            }
            let _ = EvtClose(h);
        }
        let _ = EvtClose(q);
        let xml = xml?;
        let ms = between(&xml, "<Data Name='BootTime'>", "<").or_else(|| between(&xml, "<Data Name=\"BootTime\">", "<"))?.parse().ok()?;
        let when = between(&xml, "SystemTime='", "'").or_else(|| between(&xml, "SystemTime=\"", "\"")).unwrap_or_default();
        Some((ms, when.chars().take(16).collect::<String>().replace('T', " ")))
    }
}

fn between(s: &str, a: &str, b: &str) -> Option<String> {
    let i = s.find(a)? + a.len();
    let j = s[i..].find(b)? + i;
    Some(s[i..j].to_string())
}
