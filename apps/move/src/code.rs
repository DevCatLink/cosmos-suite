//! The move code the user types once. The new laptop makes it; both sides derive everything from it:
//! the name and password of the direct wireless link, a public tag to find each other, and the
//! password of the encrypted connection (SPAKE2, see proto.rs).

use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};

/// No 0/O, 1/I/L, U/V mix-ups when read off a screen.
const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKMNPQRSTWXYZ@#$";
const LETTERS: usize = 29;
pub const LEN: usize = 10;

#[derive(Clone, PartialEq, Eq)]
pub struct Code(String);

pub struct Link { pub ssid: String, pub passphrase: String, pub tag: String }

impl Code {
    pub fn new() -> Code {
        let rng = SystemRandom::new();
        let mut s = String::new();
        while s.len() < LEN {
            let mut b = [0u8; 1];
            rng.fill(&mut b).expect("Windows' random generator");
            // values outside the letters are drawn again, so every letter is equally likely
            if ((b[0] & 31) as usize) < LETTERS { s.push(ALPHABET[(b[0] & 31) as usize] as char); }
        }
        Code(s)
    }

    /// What was typed: case, spaces and dashes don't matter.
    pub fn parse(t: &str) -> Option<Code> {
        let s: String = t.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_ascii_uppercase()).collect();
        (s.len() == LEN && s.bytes().all(|b| ALPHABET[..LETTERS].contains(&b))).then_some(Code(s))
    }

    pub fn shown(&self) -> String { format!("{}-{}", &self.0[..5], &self.0[5..]) }
    pub fn secret(&self) -> &[u8] { self.0.as_bytes() }

    /// Slow on purpose: the link's name is visible to everyone nearby, so guessing codes against it
    /// must be hopeless (29^10 codes, 200,000 rounds each).
    pub fn link(&self) -> Link {
        let mut k = [0u8; 32];
        pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, std::num::NonZeroU32::new(200_000).unwrap(), b"galaxy-move link v1", self.secret(), &mut k);
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let tag = hex(&k[..3]);
        Link { ssid: format!("DIRECT-GM-{tag}"), passphrase: hex(&k[8..24]), tag }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_survives_typing() {
        let c = Code::new();
        assert!(Code::parse(&c.shown().to_lowercase().replace('-', " ")).unwrap() == c);
        for bad in ["", "ABCDE", "ABCDE-FGH1K", "ABCDE-FGHJ@"] { assert!(Code::parse(bad).is_none(), "{bad}"); }
        let (a, b) = (c.link(), c.link());
        assert_eq!(a.ssid, b.ssid);
        assert!(a.ssid.len() <= 32 && (8..=63).contains(&a.passphrase.len()));
    }
}
