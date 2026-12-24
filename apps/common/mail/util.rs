//! Small encoders and helpers shared by the protocol code (no extra crates for these).

const STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn encode(data: &[u8], table: &[u8; 64], pad: bool) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        let chars = c.len() + 1;
        for i in 0..4 {
            if i < chars { out.push(table[(n >> (18 - 6 * i) & 63) as usize] as char); } else if pad { out.push('='); }
        }
    }
    out
}

/// Standard base64 with padding (SASL, MIME).
pub fn b64(data: &[u8]) -> String { encode(data, STD, true) }
/// URL-safe base64 without padding (PKCE).
pub fn b64url(data: &[u8]) -> String { encode(data, URL, false) }

/// Decode standard or URL-safe base64; whitespace and padding are ignored.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26, b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62, b'/' | b'_' => 63, b'=' | b' ' | b'\r' | b'\n' | b'\t' => continue, _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); }
    }
    Some(out)
}

/// Percent-encode for URL query values and form bodies (RFC 3986 unreserved kept).
pub fn pct(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 3 / 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { o.push(b as char); } else { o.push_str(&format!("%{b:02X}")); }
    }
    o
}

/// Decode %XX (and '+' as space when `plus`).
pub fn pct_decode(s: &str, plus: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => { out.push(v); i += 3; continue; }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' if plus => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `a=1&b=2` → pairs (decoded).
pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&').filter(|p| !p.is_empty()).map(|p| {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        (pct_decode(k, true), pct_decode(v, true))
    }).collect()
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Random bytes from the OS (ring's SystemRandom → BCryptGenRandom on Windows).
pub fn random(n: usize) -> Vec<u8> {
    use ring::rand::SecureRandom;
    let mut v = vec![0u8; n];
    let _ = ring::rand::SystemRandom::new().fill(&mut v);
    v
}

pub fn sha256(data: &[u8]) -> Vec<u8> { ring::digest::digest(&ring::digest::SHA256, data).as_ref().to_vec() }

/// Random hex id (accounts, Message-IDs, OAuth state).
pub fn rand_id(bytes: usize) -> String { random(bytes).iter().map(|b| format!("{b:02x}")).collect() }

/// Human file size: 1.4 MB, 820 KB.
pub fn size_label(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.0} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

/// Seconds east of UTC in the local time zone at the moment `t` (a July mail read in December keeps its summer time).
#[cfg(windows)]
pub fn offset_at(t: i64) -> i64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    let (days, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let (y, m, d, _) = civil(days);
    if !(1601..=30_000).contains(&y) { return 0; }
    let utc = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, wHour: (s / 3600) as u16, wMinute: (s / 60 % 60) as u16, ..Default::default() };
    let mut l = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut l) }.is_err() { return 0; }
    (days_from_civil(l.wYear as i64, l.wMonth as i64, l.wDay as i64) - days) * 86_400 + l.wHour as i64 * 3600 + l.wMinute as i64 * 60 - s / 60 * 60
}
#[cfg(not(windows))]
pub fn offset_at(t: i64) -> i64 {
    /// `struct tm` of 64-bit Android and Linux.
    #[repr(C)]
    struct Tm { fields: [i32; 9], gmtoff: i64, zone: *const u8 }
    unsafe extern "C" { fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm; }
    let mut tm = Tm { fields: [0; 9], gmtoff: 0, zone: std::ptr::null() };
    if unsafe { localtime_r(&t, &mut tm) }.is_null() { 0 } else { tm.gmtoff }
}

/// `t` as local wall-clock seconds.
fn local(t: i64) -> i64 { t + offset_at(t) }

/// Today's local day number.
pub fn today() -> i64 { local(now()).div_euclid(86_400) }

/// Days since 1970-01-01 → (year, month, day, weekday 0 = Monday).
pub fn civil(days: i64) -> (i64, u32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let wd = (days + 3).rem_euclid(7) as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d, wd)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// List date: "14:05" today, "Mon" this week, "12 Dec" this year, "12 Dec 2023" older.
pub fn short_date(t: i64) -> String {
    let lt = local(t);
    let (dn, dt) = (today(), lt.div_euclid(86_400));
    let (y, m, d, wd) = civil(dt);
    if dn == dt { let s = lt.rem_euclid(86_400); return format!("{:02}:{:02}", s / 3600, s / 60 % 60); }
    if dn - dt < 7 && dn >= dt { return DAYS[wd as usize].to_string(); }
    let (ny, ..) = civil(dn);
    if y == ny { format!("{d} {}", MONTHS[m as usize - 1]) } else { format!("{d} {} {y}", MONTHS[m as usize - 1]) }
}

/// Full date for the reading pane: "Mon, 21 Dec 2026, 14:05".
pub fn long_date(t: i64) -> String {
    let lt = local(t);
    let (y, m, d, wd) = civil(lt.div_euclid(86_400));
    let s = lt.rem_euclid(86_400);
    format!("{}, {d} {} {y}, {:02}:{:02}", DAYS[wd as usize], MONTHS[m as usize - 1], s / 3600, s / 60 % 60)
}

/// Section header for the message list: Today / Yesterday / This week / This month / Month Year.
pub fn day_section(t: i64) -> String {
    let (dn, dt) = (today(), local(t).div_euclid(86_400));
    if dt >= dn { return "Today".into(); }
    if dt == dn - 1 { return "Yesterday".into(); }
    let (_, _, _, wd) = civil(dn);
    if dt > dn - 1 - wd as i64 { return "This week".into(); }
    let (y, m, ..) = civil(dt);
    let (ny, nm, ..) = civil(dn);
    if (y, m) == (ny, nm) { return "This month".into(); }
    let full = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    if y == ny { full[m as usize - 1].to_string() } else { format!("{} {y}", full[m as usize - 1]) }
}

/// RFC 2822 date for quoting ("On Mon, 21 Dec 2026 at 14:05, Anna wrote:").
pub fn quote_date(t: i64) -> String {
    let lt = local(t);
    let (y, m, d, wd) = civil(lt.div_euclid(86_400));
    let s = lt.rem_euclid(86_400);
    format!("{}, {d} {} {y} at {:02}:{:02}", DAYS[wd as usize], MONTHS[m as usize - 1], s / 3600, s / 60 % 60)
}

/// Parse an IMAP INTERNALDATE ("17-Jul-1996 02:44:25 -0700") to unix seconds.
pub fn parse_internaldate(s: &str) -> Option<i64> {
    let s = s.trim();
    let (date, rest) = s.split_once(' ')?;
    let mut dp = date.split('-');
    let d: i64 = dp.next()?.trim().parse().ok()?;
    let mon = dp.next()?;
    let y: i64 = dp.next()?.parse().ok()?;
    let m = MONTHS.iter().position(|x| x.eq_ignore_ascii_case(mon))? as i64 + 1;
    let (time, zone) = rest.trim().split_once(' ')?;
    let mut tp = time.split(':').map(|v| v.parse::<i64>().unwrap_or(0));
    let (hh, mm, ss) = (tp.next()?, tp.next()?, tp.next().unwrap_or(0));
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let z: i64 = zone.trim_start_matches(['+', '-']).parse().ok()?;
    let off = sign * ((z / 100) * 3600 + (z % 100) * 60);
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss - off)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base64_roundtrip() {
        assert_eq!(b64(b"\0user\0pass"), "AHVzZXIAcGFzcw==");
        assert_eq!(b64_decode("AHVzZXIAcGFzcw==").unwrap(), b"\0user\0pass");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }
    #[test]
    fn dates() {
        assert_eq!(parse_internaldate("17-Jul-1996 02:44:25 -0700"), Some(837_596_665));
        assert_eq!(civil(0), (1970, 1, 1, 3));
        assert_eq!(pct_decode("a%20b+c", true), "a b c");
    }
}
