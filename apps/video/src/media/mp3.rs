//! Where the sound of an MP3 file begins. The encoder starts with silence (and often a first frame that
//! only holds notes about the file). Windows' decoder plays both, so everything comes about 37 ms late.

use std::io::Read;

/// Film time of the first sound Windows' reader gives: negative, that much is skipped.
/// None if it isn't an MP3 or doesn't say how long the silence is.
pub fn start(path: &std::path::Path) -> Option<f64> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3")) { return None; }
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 10];
    f.read_exact(&mut head).ok()?;
    let mut b = Vec::new();
    if &head[..3] == b"ID3" {
        // the size has 7 bits per byte; a footer takes 10 more bytes
        let tag = head[6..].iter().fold(0u64, |n, x| n << 7 | (x & 0x7f) as u64) + if head[5] & 0x10 != 0 { 10 } else { 0 };
        std::io::copy(&mut f.by_ref().take(tag), &mut std::io::sink()).ok()?;
    } else { b.extend(head); }
    f.take(4096).read_to_end(&mut b).ok()?;
    info(&b)
}

/// Reads the first frame: an "Xing" or "Info" note with the encoder's delay in it.
fn info(b: &[u8]) -> Option<f64> {
    let at = b.windows(2).position(|w| w[0] == 0xff && w[1] & 0xe6 == 0xe2)?; // sync, layer 3
    let b = &b[at..];
    let (version, rate, mono) = (b.get(1)? >> 3 & 3, b.get(2)? >> 2 & 3, b.get(3)? >> 6 == 3);
    let rate = [44100.0, 48000.0, 32000.0].get(rate as usize)? / match version { 3 => 1.0, 2 => 2.0, 0 => 4.0, _ => return None };
    let (samples, side) = match (version == 3, mono) { (true, false) => (1152.0, 32), (true, true) => (1152.0, 17), (false, false) => (576.0, 17), (false, true) => (576.0, 9) };
    let x = b.get(4 + side..)?;
    if !matches!(x.get(..4)?, b"Xing" | b"Info") { return None; }
    let flags = u32::from_be_bytes(x.get(4..8)?.try_into().ok()?);
    let notes = 8 + [4, 4, 100, 4].iter().enumerate().map(|(i, n)| if flags >> i & 1 == 1 { *n } else { 0 }).sum::<usize>();
    // LAME's block: 9 bytes of name, 12 of other values, then 12 bits of delay
    let delay = match x.get(notes..notes + 24) { Some(l) if matches!(&l[..4], b"LAME" | b"Lavc" | b"Lavf") => (l[21] as u32) << 4 | l[22] as u32 >> 4, _ => 0 };
    // the decoder's own delay (529) is already taken out by Windows
    Some(-(samples + delay as f64) / rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_of_lame_files() {
        let mut b = vec![0u8; 400];
        b[3..7].copy_from_slice(&[0xff, 0xfb, 0xb0, 0x00]); // MPEG 1, 44.1 kHz, stereo
        b[39..43].copy_from_slice(b"Info");
        b[46] = 0xf;
        b[159..163].copy_from_slice(b"Lavc");
        b[180..182].copy_from_slice(&[0x24, 0x04]); // 576
        assert!((info(&b).unwrap() + 1728.0 / 44100.0).abs() < 1e-9);
        b[159] = 0;
        assert!((info(&b).unwrap() + 1152.0 / 44100.0).abs() < 1e-9);
        b[39] = 0;
        assert_eq!(info(&b), None);
        assert_eq!(info(&b[..10]), None);
    }
}
