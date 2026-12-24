//! The Cosmos mouse pointers as packed by assets/pointers/make_pointers.py (no Windows calls).

use std::io::Read;

const PACK: &[u8] = include_bytes!("../../assets/pointers/pointers.bin");

/// Windows' name of each pointer (a value under `Control Panel\Cursors`), our file, and the file name
/// of Windows' own pointer in `%SystemRoot%\cursors` ("" = the one built into Windows).
pub const ROLES: [(&str, &str, &str); 17] = [
    ("Arrow", "cosmos-arrow.cur", "aero_arrow.cur"),
    ("Help", "cosmos-help.cur", "aero_helpsel.cur"),
    ("AppStarting", "cosmos-working.ani", "aero_working.ani"),
    ("Wait", "cosmos-busy.ani", "aero_busy.ani"),
    ("Crosshair", "cosmos-cross.cur", ""),
    ("IBeam", "cosmos-text.cur", ""),
    ("NWPen", "cosmos-pen.cur", "aero_pen.cur"),
    ("No", "cosmos-unavailable.cur", "aero_unavail.cur"),
    ("SizeNS", "cosmos-size-ns.cur", "aero_ns.cur"),
    ("SizeWE", "cosmos-size-we.cur", "aero_ew.cur"),
    ("SizeNWSE", "cosmos-size-nwse.cur", "aero_nwse.cur"),
    ("SizeNESW", "cosmos-size-nesw.cur", "aero_nesw.cur"),
    ("SizeAll", "cosmos-move.cur", "aero_move.cur"),
    ("UpArrow", "cosmos-up.cur", "aero_up.cur"),
    ("Hand", "cosmos-link.cur", "aero_link.cur"),
    ("Pin", "cosmos-pin.cur", "aero_pin.cur"),
    ("Person", "cosmos-person.cur", "aero_person.cur"),
];

/// Whether this arrow file is ours. The set was first handed out as a ZIP called "Galaxy Cursors".
pub fn is_ours(arrow: &str) -> bool {
    let name = arrow.rsplit(['\\', '/']).next().unwrap_or("");
    name.eq_ignore_ascii_case(ROLES[0].1) || name.eq_ignore_ascii_case("galaxy-arrow.cur")
}

/// Every file of the set: name and contents.
pub fn files() -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut raw = vec![];
    flate2::read::ZlibDecoder::new(PACK).read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let (mut out, mut rest) = (vec![], raw.as_slice());
    while !rest.is_empty() { out.push(next(&mut rest).ok_or("the pointer pack is damaged")?); }
    Ok(out)
}

fn next(rest: &mut &[u8]) -> Option<(String, Vec<u8>)> {
    let mut take = |n: usize| { let (a, b) = rest.split_at_checked(n)?; *rest = b; Some(a) };
    let n = take(1)?[0] as usize;
    let name = String::from_utf8(take(n)?.to_vec()).ok()?;
    let len = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
    Some((name, take(len)?.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_has_its_file() {
        let files = files().unwrap();
        assert_eq!(files.len(), ROLES.len());
        for (role, name, _) in ROLES { assert!(files.iter().any(|f| f.0 == name), "{role}: {name} is missing"); }
    }

    #[test]
    fn files_are_what_windows_takes() {
        for (name, d) in files().unwrap() {
            if name.ends_with(".cur") { assert_eq!(d[..4], [0, 0, 2, 0], "{name}"); continue; }
            assert_eq!((&d[..4], &d[8..12]), (&b"RIFF"[..], &b"ACON"[..]), "{name}");
            // Windows refuses an animated pointer when one of its frames is bigger than about 132 KB
            let at = d.windows(4).position(|w| w == b"icon").unwrap();
            assert!(u32::from_le_bytes(d[at + 4..at + 8].try_into().unwrap()) < 130_000, "{name}");
        }
    }

    #[test]
    fn knows_its_own_arrow() {
        assert!(is_ours(r"C:\Users\x\AppData\Local\GalaxyStudio\Settings\Pointers\cosmos-arrow.cur"));
        assert!(is_ours(r"C:\Users\x\AppData\Local\Galaxy Cursors\galaxy-arrow.cur"));
        assert!(!is_ours(r"%SystemRoot%\cursors\aero_arrow.cur"));
        assert!(!is_ours(""));
    }
}
