//! COPY of Cosmos Settings' src/pure/buds.rs (0.4.11). Do not change it here; take the new file when Settings changes its own.
#![allow(dead_code)]
//! What the Galaxy Buds3 Pro say on their Bluetooth settings channel (RFCOMM), without any Windows
//! calls: the message frame, the status messages and the settings in them.
//!
//! Samsung doesn't document this. Message numbers and positions were compared with the notes of the
//! GalaxyBudsClient project (GPL-3); only those facts are used here, none of its code.
//!
//! Frame: FD, length (u16, low byte first; 10 bits plus flags), id, payload, CRC-16 (low byte
//! first), DD. The length counts id, payload and CRC; the CRC (polynomial 1021, start 0) covers id
//! and payload.

/// Title of the card on the Sound page (its rows in search.rs are hidden without Buds).
pub const CARD: &str = "Galaxy Buds";

pub const SERVICE: u128 = 0x2e73a4ad_332d_41fc_90e2_16bef06523f2;

pub const STATUS: u8 = 0x60;
pub const FULL_STATUS: u8 = 0x61;
/// The Buds repeat what they accepted: [id, value].
pub const ACK: u8 = 0x42;
/// The noise mode changed (also from the Buds' own controls).
pub const NOISE_CHANGED: u8 = 0x77;
pub const HELLO: u8 = 0x88;
pub const RING: u8 = 0xA0;
pub const RING_STOP: u8 = 0xA1;

const SOM: u8 = 0xFD;
const EOM: u8 = 0xDD;

/// A setting that is one byte: the message that sets it and where the full status reports it.
pub struct Setting { pub id: &'static str, pub title: &'static str, msg: u8, at: usize, pub names: &'static [&'static str] }

const OFF_ON: &[&str] = &["Off", "On"];

pub const SETTINGS: &[Setting] = &[
    Setting { id: "noise", title: "Noise control", msg: 0x78, at: 12, names: &["Off", "ANC", "Ambient", "Adaptive"] },
    Setting { id: "anc", title: "Noise cancelling level", msg: 0x83, at: 24, names: &["1", "2", "3", "4", "5"] },
    Setting { id: "ambient", title: "Ambient sound volume", msg: 0x84, at: 23, names: &["1", "2", "3", "4", "5"] },
    // 7 = the curve set up on the phone
    Setting { id: "eq", title: "Equalizer", msg: 0x86, at: 9, names: &["Balanced", "Bass boost", "Smooth", "Dynamic", "Clear", "Treble boost", "Other", "Custom"] },
    Setting { id: "voice", title: "Voice detect", msg: 0x7A, at: 26, names: OFF_ON },
    Setting { id: "voice_end", title: "End voice detect after", msg: 0x7B, at: 27, names: &["5 s", "10 s", "15 s"] },
    Setting { id: "siren", title: "Siren detect", msg: 0xDE, at: 52, names: OFF_ON },
    Setting { id: "one_bud", title: "Noise control with one earbud", msg: 0x6F, at: 28, names: OFF_ON },
    Setting { id: "pause", title: "Pause when an earbud is taken out", msg: 0x6C, at: 45, names: OFF_ON },
];

/// Position in the full status: the fourth ambient volume ("Extra high") is switched on.
const EXTRA_HIGH: usize = 44;

pub fn setting(id: &str) -> Option<&'static Setting> { SETTINGS.iter().find(|s| s.id == id) }

impl Setting {
    pub fn name(&self, v: u8) -> &'static str { self.names.get(v as usize).copied().unwrap_or("?") }
    pub fn message(&self, v: u8) -> Vec<u8> { frame(self.msg, &[v]) }
}

/// By Samsung's device number in the advertised services (also right for renamed Buds), else by name.
pub fn is_buds3_pro(name: &str, services: &[u128]) -> bool {
    const DEVICE: u128 = 0xd908aab5_7a90_4cbe_8641_86a553db_0000;
    match services.iter().find(|s| *s >> 16 == DEVICE >> 16) {
        Some(s) => matches!(*s as u16, 340 | 341),
        None => name.to_lowercase().replace(' ', "").contains("buds3pro"),
    }
}

fn crc(id: u8, payload: &[u8]) -> u16 {
    std::iter::once(&id).chain(payload).fold(0u16, |mut c, b| {
        c ^= (*b as u16) << 8;
        for _ in 0..8 { c = if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 }; }
        c
    })
}

pub fn frame(id: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![SOM];
    v.extend((payload.len() as u16 + 3).to_le_bytes());
    v.push(id);
    v.extend(payload);
    v.extend(crc(id, payload).to_le_bytes());
    v.push(EOM);
    v
}

/// Takes every complete message out of `buf`; what isn't one is skipped, the start of one is kept.
pub fn take_messages(buf: &mut Vec<u8>) -> Vec<(u8, Vec<u8>)> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(p) = buf[at..].iter().position(|b| *b == SOM) {
        at += p;
        let b = &buf[at..];
        if b.len() < 3 { break; }
        let head = u16::from_le_bytes([b[1], b[2]]);
        let len = (head & 0x3FF) as usize;
        if len < 3 { at += 1; continue; }
        if b.len() < len + 4 { break; }
        let (id, payload) = (b[3], &b[4..len + 1]);
        if b[len + 3] != EOM || crc(id, payload).to_le_bytes() != b[len + 1..len + 3] { at += 1; continue; }
        // parts of a long message (firmware, logs): nothing here needs them
        if head & 0x2000 == 0 { out.push((id, payload.to_vec())); }
        at += len + 4;
    }
    if !buf[at..].starts_with(&[SOM]) { at = buf.len(); }
    buf.drain(..at);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Place { #[default] Away, Worn, Out, Case }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Part { pub battery: Option<u8>, pub charging: bool, pub place: Place }

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Status {
    pub left: Part,
    pub right: Part,
    pub case: Part,
    /// One value per `SETTINGS`; None = these Buds don't report it.
    values: [Option<u8>; SETTINGS.len()],
    extra_high: bool,
    /// Version of the full status, its first byte.
    revision: u8,
}

impl Status {
    pub fn get(&self, id: &str) -> Option<u8> { SETTINGS.iter().position(|s| s.id == id).and_then(|i| self.values[i]) }

    pub fn set(&mut self, id: &str, v: u8) {
        if let Some(i) = SETTINGS.iter().position(|s| s.id == id) { if (v as usize) < SETTINGS[i].names.len() { self.values[i] = Some(v); } }
    }

    /// Steps of the ambient volume. Real Buds with revision 4 (firmware of July 2026) reported the
    /// fifth; before that there were three, and a fourth only when it was switched on (on the phone).
    pub fn ambient_steps(&self) -> usize {
        match self.get("ambient") {
            _ if self.revision >= 4 => 5,
            Some(4) => 5,
            Some(3) => 4,
            _ => if self.extra_high { 4 } else { 3 },
        }
    }

    pub fn worn(&self) -> bool { self.left.place == Place::Worn || self.right.place == Place::Worn }
    pub fn both_worn(&self) -> bool { self.left.place == Place::Worn && self.right.place == Place::Worn }

    fn parts(&mut self, batteries: [u8; 2], place: u8, case: u8, charge: u8) {
        let of = |n: u8| match n { 1 => Place::Worn, 2 => Place::Out, 3 | 4 => Place::Case, _ => Place::Away };
        // 0 = that part isn't there (the case is only heard while a bud is in it)
        let level = |b: u8| (1..=100).contains(&b).then_some(b);
        self.left = Part { battery: level(batteries[0]), charging: charge & 0x10 != 0, place: of(place >> 4) };
        self.right = Part { battery: level(batteries[1]), charging: charge & 0x04 != 0, place: of(place & 15) };
        self.case = Part { battery: level(case), charging: charge & 0x01 != 0, place: Place::Away };
    }

    /// The full status, sent by the Buds right after connecting.
    pub fn full(p: &[u8]) -> Option<Status> {
        if p.len() < 25 { return None; }
        let mut s = Status { extra_high: p.get(EXTRA_HIGH) == Some(&1), revision: p[0], ..Default::default() };
        s.parts([p[2], p[3]], p[6], p[7], p.get(42).copied().unwrap_or(0));
        for x in SETTINGS { if let Some(v) = p.get(x.at) { s.set(x.id, *v); } }
        Some(s)
    }

    /// Any message that changes what is known. True when it did.
    pub fn update(&mut self, id: u8, p: &[u8]) -> bool {
        let old = self.clone();
        match (id, p) {
            (FULL_STATUS, _) => if let Some(s) = Status::full(p) { *self = s; },
            (STATUS, [_, l, r, _, _, place, case, rest @ ..]) => self.parts([*l, *r], *place, *case, rest.first().copied().unwrap_or(0)),
            (NOISE_CHANGED, [v, ..]) => self.set("noise", *v),
            (ACK, [msg, v, ..]) => if let Some(s) = SETTINGS.iter().find(|s| s.msg == *msg) { self.set(s.id, *v); },
            _ => {}
        }
        *self != old
    }
}

/// Does this message settle a change of `s`? Some(value the Buds have now).
pub fn answer(s: &Setting, id: u8, p: &[u8]) -> Option<u8> {
    match (id, p) {
        (ACK, [msg, v, ..]) if *msg == s.msg => Some(*v),
        (NOISE_CHANGED, [v, ..]) if s.id == "noise" => Some(*v),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Vec<u8> {
        let mut p = vec![0u8; 57];
        for (i, v) in [(0, 2), (2, 80), (3, 75), (6, 0x12), (7, 50), (9, 3), (12, 2), (23, 1), (24, 4), (26, 1), (27, 2), (28, 1), (42, 0x14), (45, 1), (52, 1)] { p[i] = v; }
        p
    }

    #[test]
    fn a_frame_looks_right() {
        // CRC-16/XMODEM of "123456789" is 31C3
        assert_eq!(crc(b'1', b"23456789"), 0x31C3);
        let f = frame(0x78, &[1]);
        assert_eq!(&f[..5], &[0xFD, 4, 0, 0x78, 1]);
        assert_eq!((f.len(), f[7]), (8, 0xDD));
    }

    #[test]
    fn messages_survive_noise_and_cuts() {
        let mut all = vec![1, 0xFD, 1, 0];
        all.extend(frame(STATUS, &[0xFD, 0xDD, 3]));
        let mut bad = frame(ACK, &[0x78, 1]);
        bad[4] ^= 1;
        all.extend(bad);
        all.extend(frame(ACK, &[0x78, 2]));
        let want = vec![(STATUS, vec![0xFD, 0xDD, 3]), (ACK, vec![0x78, 2])];
        for cut in 0..all.len() {
            let mut buf = all[..cut].to_vec();
            let mut got = take_messages(&mut buf);
            buf.extend(&all[cut..]);
            got.extend(take_messages(&mut buf));
            assert_eq!(got, want, "cut at {cut}");
        }
    }

    #[test]
    fn a_response_flag_is_no_length() {
        let mut f = frame(ACK, &[0x86, 1]);
        f[2] |= 0x10;
        assert_eq!(take_messages(&mut f).len(), 1);
        assert!(f.is_empty());
    }

    #[test]
    fn the_full_status_is_read() {
        let s = Status::full(&full()).unwrap();
        assert_eq!((s.left.battery, s.right.battery, s.case.battery), (Some(80), Some(75), Some(50)));
        assert_eq!((s.left.place, s.right.place), (Place::Worn, Place::Out));
        assert_eq!((s.left.charging, s.right.charging, s.case.charging), (true, true, false));
        let v = |id| s.get(id);
        assert_eq!((v("noise"), v("anc"), v("ambient"), v("eq")), (Some(2), Some(4), Some(1), Some(3)));
        assert_eq!((v("voice"), v("voice_end"), v("siren"), v("one_bud"), v("pause")), (Some(1), Some(2), Some(1), Some(1), Some(1)));
        // an older firmware's shorter status: what it lacks isn't offered
        let s = Status::full(&full()[..40]).unwrap();
        assert_eq!((s.get("pause"), s.get("siren"), s.get("noise")), (None, None, Some(2)));
        assert!(Status::full(&[1, 2, 3]).is_none());
    }

    #[test]
    fn real_buds_3_pro() {
        // read from real Buds on 22 Dec 2026 (firmware AZG2)
        let mut raw = vec![0xFD, 0x40, 0x00, 0x61, 4, 8, 0x63, 0x62, 1, 0, 0x22, 0, 0, 3, 0xFF, 0x22, 0, 0, 0x54, 1, 0x54, 1, 1, 0, 4, 0x99,
            0, 4, 4, 0x10, 0, 1, 0, 0, 0x11, 2, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 7, 1, 0, 1, 0, 0, 1, 1, 4, 0, 0, 1, 0, 0x12, 0x45, 0xDD];
        let m = take_messages(&mut raw);
        assert_eq!((m.len(), m[0].0), (1, FULL_STATUS));
        let s = Status::full(&m[0].1).unwrap();
        assert_eq!((s.left.battery, s.right.battery, s.case.battery), (Some(99), Some(98), None));
        assert_eq!((s.left.place, s.right.place), (Place::Out, Place::Out));
        assert_eq!((s.get("noise"), s.get("anc"), s.get("ambient"), s.get("eq")), (Some(0), Some(4), Some(4), Some(3)));
        assert_eq!(s.ambient_steps(), 5);
        // older ones: three steps, four with "Extra high"
        let mut p = full();
        assert_eq!(Status::full(&p).unwrap().ambient_steps(), 3);
        p[EXTRA_HIGH] = 1;
        assert_eq!(Status::full(&p).unwrap().ambient_steps(), 4);
    }

    #[test]
    fn updates_and_answers() {
        let mut s = Status::full(&full()).unwrap();
        assert!(s.update(NOISE_CHANGED, &[1, 3]));
        assert_eq!(s.get("noise"), Some(1));
        assert!(s.update(ACK, &[0x86, 5]));
        assert_eq!(s.get("eq"), Some(5));
        assert!(!s.update(ACK, &[0x86, 99]));
        assert!(s.update(STATUS, &[2, 70, 60, 1, 0, 0x33, 0, 0]));
        assert_eq!((s.left.place, s.left.battery, s.case.battery), (Place::Case, Some(70), None));
        assert_eq!(s.get("eq"), Some(5));
        let noise = setting("noise").unwrap();
        assert_eq!(answer(noise, ACK, &[0x78, 3]), Some(3));
        assert_eq!(answer(noise, ACK, &[0x86, 3]), None);
        assert_eq!(answer(setting("eq").unwrap(), NOISE_CHANGED, &[1]), None);
    }

    #[test]
    fn only_the_buds3_pro() {
        assert!(is_buds3_pro("Luna's Galaxy Buds3 Pro (1A2B)", &[]));
        assert!(!is_buds3_pro("Galaxy Buds3 (1A2B)", &[]));
        let id = |n: u128| 0xd908aab5_7a90_4cbe_8641_86a553db_0000 | n;
        assert!(is_buds3_pro("Renamed", &[SERVICE, id(340)]));
        assert!(!is_buds3_pro("Buds3 Pro", &[id(333)]));
    }
}
