//! The access code for private downloads from an own server (GitHub needs none). The web server asks for it (HTTP Basic: user `galaxy`,
//! password = the code) before it hands out anything below `galaxy-studio/`; publishing goes over
//! SSH and doesn't need it. The code looks like a product key, `XXXXX-XXXXX-XXXXX-XXXXX-XXXXX`:
//! 24 random letters and digits (120 bits) and one check character, so a typing mistake is noticed
//! right away. Each PC keeps it in `GalaxyStudio\access.dat`, encrypted by Windows (DPAPI) for the
//! signed-in user. The server only gets a salted hash (`server_line`).
//!
//! Never print, log or put the code into an error message: `Code` has no Debug or Display on purpose.

use crate::error::{Error, Result};
use crate::paths::{self, Paths};
use crate::sys;

pub const USER: &str = "galaxy";
/// No I, L, O or U: they are read as 1, 1, 0, and U isn't used.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LEN: usize = 25;

#[derive(Clone, PartialEq)]
pub struct Code(String);

/// Odd weights, so any single wrong character changes the sum.
fn check_letter(v: impl Iterator<Item = usize>) -> u8 {
    LETTERS[v.enumerate().map(|(i, v)| (2 * i + 1) * v).sum::<usize>() % 32]
}

impl Code {
    /// What the user typed or pasted: any case, with or without spaces and dashes.
    pub fn parse(typed: &str) -> Result<Code> {
        let wrong = || Error::NotSetUp("That isn't a valid access code. It has 25 letters and digits; check for a typing mistake.".into());
        let mut v = vec![];
        for c in typed.trim().trim_start_matches('\u{feff}').chars().filter(|c| !c.is_whitespace() && !"-–—".contains(*c)) {
            let c = match c.to_ascii_uppercase() { 'I' | 'L' => '1', 'O' => '0', c => c };
            v.push(LETTERS.iter().position(|l| *l as char == c).ok_or_else(wrong)?);
            if v.len() > LEN { return Err(wrong()); }
        }
        if v.len() != LEN || check_letter(v[..LEN - 1].iter().copied()) != LETTERS[v[LEN - 1]] { return Err(wrong()); }
        Ok(Code(v.iter().map(|i| LETTERS[*i] as char).collect()))
    }

    pub fn generate() -> Result<Code> {
        let mut r = [0u8; LEN - 1];
        sys::random(&mut r)?;
        let v = r.map(|b| (b % 32) as usize); // 256 is a multiple of 32: no bias
        let mut s: String = v.iter().map(|i| LETTERS[*i] as char).collect();
        s.push(check_letter(v.into_iter()) as char);
        Ok(Code(s))
    }

    /// For the one place that shows it to the user: `XXXXX-XXXXX-…`.
    pub fn grouped(&self) -> String {
        self.0.as_bytes().chunks(5).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
    }

    /// The value of the `Authorization` header.
    pub fn authorization(&self) -> String { format!("Basic {}", base64(format!("{USER}:{}", self.0).as_bytes())) }

    /// The line for the web server's password file: user name and salted hash, not the code.
    pub fn server_line(&self) -> Result<String> {
        let mut salt = [0u8; 16];
        sys::random(&mut salt)?;
        let mut h = sys::sha1(&[self.0.as_bytes(), &salt].concat())?.to_vec();
        h.extend_from_slice(&salt);
        Ok(format!("{USER}:{{SSHA}}{}", base64(&h)))
    }

    pub fn save(&self, p: &Paths) -> Result<()> { Ok(paths::write_durable(&p.access(), &sys::protect(self.0.as_bytes())?)?) }
}

/// The stored code; None = none stored, or it was stored by another Windows user.
pub fn load(p: &Paths) -> Option<Code> {
    let plain = sys::unprotect(&std::fs::read(p.access()).ok()?).ok()?;
    Code::parse(std::str::from_utf8(&plain).ok()?).ok()
}

pub fn clear(p: &Paths) -> std::io::Result<()> {
    match std::fs::remove_file(p.access()) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e), _ => Ok(()) }
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { s.push(if i <= c.len() { T[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' }); }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Code {
        let v: Vec<usize> = (0..LEN - 1).map(|i| (i * 7 + 3) % 32).collect();
        let mut s: String = v.iter().map(|i| LETTERS[*i] as char).collect();
        s.push(check_letter(v.into_iter()) as char);
        Code(s)
    }

    #[test]
    fn typing_is_forgiving_but_mistakes_are_noticed() {
        let c = sample();
        let shown = c.grouped();
        assert_eq!(shown.len(), 29);
        assert!(Code::parse(&shown).is_ok_and(|x| x == c));
        assert!(Code::parse(&format!("  {}\r\n", shown.to_lowercase().replace('-', " "))).is_ok_and(|x| x == c));
        assert!(Code::parse(&shown.replace('0', "O").replace('1', "l")).is_ok_and(|x| x == c));
        for i in 0..LEN {
            for l in LETTERS {
                let mut b = c.0.clone().into_bytes();
                if b[i] == *l { continue; }
                b[i] = *l;
                assert!(Code::parse(std::str::from_utf8(&b).unwrap()).is_err());
            }
        }
        for bad in ["", "ABC", &format!("{shown}0"), "UUUUU-UUUUU-UUUUU-UUUUU-UUUUU"] { assert!(Code::parse(bad).is_err()); }
        // the message never repeats what was typed
        assert!(!Code::parse("SECRET-SECRET").err().unwrap().to_string().contains("SECRET"));
    }

    #[test]
    fn base64_matches_the_standard() {
        for (a, b) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] { assert_eq!(base64(a.as_bytes()), b); }
    }
}
