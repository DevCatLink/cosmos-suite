//! The stream crypto moonlight-common-c expects from its platform layer (PlatformCrypto.h),
//! implemented in Rust (aes / aes-gcm crates, ARMv8 AES instructions) instead of OpenSSL:
//!  - AES-128-GCM with 12- (Sunshine) or 16-byte (GeForce Experience) IVs for the RTSP, control
//!    and (optional) video encryption, with the same per-channel replay windows as upstream;
//!  - AES-128-CBC for the audio stream (PKCS#7 padding, IV chaining across calls);
//!  - random bytes for STUN.
//! Exported with C names; the C library links against these symbols.

use aes::Aes128;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use aes_gcm::aead::AeadInPlace;
use aes_gcm::aead::consts::{U12, U16};
use aes_gcm::AesGcm;
use std::ffi::{c_int, c_uint};

const ALGORITHM_AES_CBC: c_int = 1;
const ALGORITHM_AES_GCM: c_int = 2;
const CIPHER_FLAG_RESET_IV: c_int = 0x01;
const CIPHER_FLAG_FINISH: c_int = 0x02;
const CIPHER_FLAG_PAD_TO_BLOCK_SIZE: c_int = 0x04;
const CIPHER_FLAG_NO_REPLAY_CHECK: c_int = 0x08;
const REPLAY_WINDOW_SIZE: u32 = 512;
const REPLAY_WORDS: usize = (REPLAY_WINDOW_SIZE / 64) as usize;

#[derive(Default, Clone)]
struct ReplayWindow { authed: bool, last: u32, bits: [u64; REPLAY_WORDS] }

pub struct Ctx {
    gcm12: Option<AesGcm<Aes128, U12>>,
    gcm16: Option<AesGcm<Aes128, U16>>,
    block: Option<Aes128>,
    /// CBC chaining value (the previous ciphertext block)
    cbc_iv: [u8; 16],
    cbc_started: bool,
    windows: Vec<ReplayWindow>,
}

#[unsafe(no_mangle)]
pub extern "C" fn PltCreateCryptoContext(replay_windows: u8) -> *mut Ctx {
    Box::into_raw(Box::new(Ctx { gcm12: None, gcm16: None, block: None, cbc_iv: [0; 16], cbc_started: false,
        windows: vec![ReplayWindow::default(); replay_windows as usize] }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn PltDestroyCryptoContext(ctx: *mut Ctx) {
    if !ctx.is_null() { drop(unsafe { Box::from_raw(ctx) }); }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn PltGenerateRandomData(data: *mut u8, len: c_int) -> bool {
    if len == 0 { return true; }
    if data.is_null() || len < 0 { return false; }
    getrandom::getrandom(unsafe { std::slice::from_raw_parts_mut(data, len as usize) }).is_ok()
}

unsafe fn slice<'a>(p: *const u8, n: c_int) -> &'a [u8] { if n <= 0 || p.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(p, n as usize) } } }

impl Ctx {
    fn key_block(&mut self, key: &[u8]) -> Option<&Aes128> {
        if self.block.is_none() { self.block = Aes128::new_from_slice(key).ok(); }
        self.block.as_ref()
    }

    fn replayed(&self, flags: c_int, idx: u8, seq: u32) -> bool {
        if flags & CIPHER_FLAG_NO_REPLAY_CHECK != 0 { return false; }
        let Some(w) = self.windows.get(idx as usize) else { return true };
        if !w.authed { return false; }
        let diff = seq.wrapping_sub(w.last);
        if diff > 0 && diff < 0x8000_0000 { return false; }
        if diff == 0 { return true; }
        let off = w.last.wrapping_sub(seq);
        if off >= REPLAY_WINDOW_SIZE { return true; }
        w.bits[(off / 64) as usize] & (1u64 << (off % 64)) != 0
    }

    fn record(&mut self, flags: c_int, idx: u8, seq: u32) {
        if flags & CIPHER_FLAG_NO_REPLAY_CHECK != 0 { return; }
        let Some(w) = self.windows.get_mut(idx as usize) else { return };
        if !w.authed {
            *w = ReplayWindow { authed: true, last: seq, bits: [0; REPLAY_WORDS] };
            w.bits[0] = 1;
            return;
        }
        let diff = seq.wrapping_sub(w.last);
        if diff > 0 && diff < 0x8000_0000 {
            shift(&mut w.bits, diff);
            w.last = seq;
        } else if diff >= 0x8000_0000 {
            let off = w.last.wrapping_sub(seq);
            if off < REPLAY_WINDOW_SIZE { w.bits[(off / 64) as usize] |= 1u64 << (off % 64); }
        }
    }
}

fn shift(bits: &mut [u64; REPLAY_WORDS], s: u32) {
    if s >= REPLAY_WINDOW_SIZE { *bits = [0; REPLAY_WORDS]; bits[0] = 1; return; }
    let (ws, bs) = ((s / 64) as usize, s % 64);
    for i in (0..REPLAY_WORDS).rev() {
        let mut v = 0u64;
        if i >= ws {
            v = bits[i - ws] << bs;
            if bs > 0 && i > ws { v |= bits[i - ws - 1] >> (64 - bs); }
        }
        bits[i] = v;
    }
    bits[0] |= 1;
}

/// GCM in place on `buf`; returns the tag (encrypt) or checks it (decrypt).
fn gcm(ctx: &mut Ctx, key: &[u8], iv: &[u8], buf: &mut [u8], tag: &mut [u8], encrypt: bool) -> bool {
    if tag.len() != 16 { return false; }
    match iv.len() {
        12 => {
            if ctx.gcm12.is_none() { ctx.gcm12 = AesGcm::new_from_slice(key).ok(); }
            let Some(c) = &ctx.gcm12 else { return false };
            let n = GenericArray::from_slice(iv);
            if encrypt {
                match c.encrypt_in_place_detached(n, b"", buf) { Ok(t) => { tag.copy_from_slice(&t); true } Err(_) => false }
            } else { c.decrypt_in_place_detached(n, b"", buf, GenericArray::from_slice(tag)).is_ok() }
        }
        16 => {
            if ctx.gcm16.is_none() { ctx.gcm16 = AesGcm::new_from_slice(key).ok(); }
            let Some(c) = &ctx.gcm16 else { return false };
            let n = GenericArray::from_slice(iv);
            if encrypt {
                match c.encrypt_in_place_detached(n, b"", buf) { Ok(t) => { tag.copy_from_slice(&t); true } Err(_) => false }
            } else { c.decrypt_in_place_detached(n, b"", buf, GenericArray::from_slice(tag)).is_ok() }
        }
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn PltEncryptMessage(ctx: *mut Ctx, algorithm: c_int, flags: c_int,
    key: *mut u8, key_len: c_int, iv: *mut u8, iv_len: c_int, tag: *mut u8, tag_len: c_int,
    input: *mut u8, mut input_len: c_int, output: *mut u8, output_len: *mut c_int) -> bool
{
    let Some(ctx) = (unsafe { ctx.as_mut() }) else { return false };
    if key_len != 16 || input_len < 0 || output.is_null() || output_len.is_null() { return false; }
    let key = unsafe { slice(key, key_len) };
    let ivs = unsafe { slice(iv, iv_len) };
    unsafe {
        match algorithm {
            ALGORITHM_AES_GCM => {
                if tag.is_null() { return false; }
                std::ptr::copy(input, output, input_len as usize);
                let buf = std::slice::from_raw_parts_mut(output, input_len as usize);
                let tag = std::slice::from_raw_parts_mut(tag, tag_len.max(0) as usize);
                if !gcm(ctx, key, ivs, buf, tag, true) { return false; }
                *output_len = input_len;
                true
            }
            ALGORITHM_AES_CBC => {
                if !ctx.cbc_started || flags & CIPHER_FLAG_RESET_IV != 0 {
                    if ivs.len() != 16 { return false; }
                    ctx.cbc_iv.copy_from_slice(ivs);
                    ctx.cbc_started = true;
                }
                // padding: in the caller's input buffer (PAD_TO_BLOCK_SIZE) or at the end (FINISH)
                let mut data = std::slice::from_raw_parts(input, input_len as usize).to_vec();
                if flags & (CIPHER_FLAG_PAD_TO_BLOCK_SIZE | CIPHER_FLAG_FINISH) != 0 {
                    let pad = 16 - (data.len() % 16);
                    data.extend(std::iter::repeat_n(pad as u8, pad));
                    if flags & CIPHER_FLAG_PAD_TO_BLOCK_SIZE != 0 {
                        std::ptr::copy_nonoverlapping(data.as_ptr(), input, data.len());
                        input_len = data.len() as c_int;
                    }
                }
                let _ = input_len;
                if data.len() % 16 != 0 { return false; }
                let mut chain = ctx.cbc_iv;
                let Some(b) = ctx.key_block(key) else { return false };
                for blk in data.chunks_exact_mut(16) {
                    for i in 0..16 { blk[i] ^= chain[i]; }
                    let g = GenericArray::from_mut_slice(blk);
                    b.encrypt_block(g);
                    chain.copy_from_slice(blk);
                }
                ctx.cbc_iv = chain;
                if flags & CIPHER_FLAG_FINISH != 0 { ctx.cbc_started = false; }
                std::ptr::copy_nonoverlapping(data.as_ptr(), output, data.len());
                *output_len = data.len() as c_int;
                true
            }
            _ => false,
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn PltDecryptMessage(ctx: *mut Ctx, algorithm: c_int, flags: c_int, window: u8, seq: c_uint,
    key: *mut u8, key_len: c_int, iv: *mut u8, iv_len: c_int, tag: *mut u8, tag_len: c_int,
    input: *mut u8, input_len: c_int, output: *mut u8, output_len: *mut c_int) -> bool
{
    let Some(ctx) = (unsafe { ctx.as_mut() }) else { return false };
    if key_len != 16 || input_len < 0 || output.is_null() || output_len.is_null() { return false; }
    let key = unsafe { slice(key, key_len) };
    let ivs = unsafe { slice(iv, iv_len) };
    unsafe {
        match algorithm {
            ALGORITHM_AES_GCM => {
                if ctx.replayed(flags, window, seq) || tag.is_null() { return false; }
                std::ptr::copy(input, output, input_len as usize);
                let buf = std::slice::from_raw_parts_mut(output, input_len as usize);
                let tag = std::slice::from_raw_parts_mut(tag, tag_len.max(0) as usize);
                if !gcm(ctx, key, ivs, buf, tag, false) { return false; }
                ctx.record(flags, window, seq);
                *output_len = input_len;
                true
            }
            ALGORITHM_AES_CBC => {
                if !ctx.cbc_started || flags & CIPHER_FLAG_RESET_IV != 0 {
                    if ivs.len() != 16 { return false; }
                    ctx.cbc_iv.copy_from_slice(ivs);
                    ctx.cbc_started = true;
                }
                if input_len % 16 != 0 { return false; }
                let mut data = std::slice::from_raw_parts(input, input_len as usize).to_vec();
                let mut chain = ctx.cbc_iv;
                let Some(b) = ctx.key_block(key) else { return false };
                for blk in data.chunks_exact_mut(16) {
                    let mut ct = [0u8; 16];
                    ct.copy_from_slice(blk);
                    b.decrypt_block(GenericArray::from_mut_slice(blk));
                    for i in 0..16 { blk[i] ^= chain[i]; }
                    chain = ct;
                }
                ctx.cbc_iv = chain;
                let mut n = data.len();
                if flags & CIPHER_FLAG_FINISH != 0 {
                    ctx.cbc_started = false;
                    let pad = *data.last().unwrap_or(&0) as usize;
                    if pad == 0 || pad > 16 || pad > n || !data[n - pad..].iter().all(|&x| x as usize == pad) { return false; }
                    n -= pad;
                }
                std::ptr::copy_nonoverlapping(data.as_ptr(), output, n);
                *output_len = n as c_int;
                true
            }
            _ => false,
        }
    }
}
