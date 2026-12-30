// SPDX-License-Identifier: GPL-3.0-only
//! Files encrypted at rest (SealedFile.kt): the upload queue, scanned pages, the offline lists and the
//! documents kept on the phone, sealed with AES-256-GCM under the app's data key from the keyring:
//!
//!     "PAPERCTRL-REST1" | IV (12) | ciphertext + tag (16)      (the marker is the AAD)
//!
//! A file that doesn't start with the marker is an ordinary file and is read as it is. A file is only
//! ever replaced, in one step, by a copy that was first written out in full.

use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use rand::RngCore;

use crate::data::keys;

const MAGIC: &[u8] = b"PAPERCTRL-REST1";
const IV_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// A sealed file that can't be opened (no key, another key, or damaged).
#[derive(Debug)]
pub struct Unreadable;
impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("can't open the sealed file")
    }
}
impl std::error::Error for Unreadable {}

/// The data key (made the first time when `create`). None when the keyring can't be used.
pub fn key(create: bool) -> Option<[u8; 32]> {
    keys::get(keys::DATA, create)
}

/// What the keyring said says nothing about a sealed file: it didn't answer. (With a key that is gone, or doesn't
/// fit, the file stays shut.)
pub fn silent(key: &Result<Option<[u8; 32]>, keys::NoAnswer>) -> bool {
    matches!(key, Err(keys::NoAnswer::Silent))
}

pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

pub fn is_sealed_file(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 15];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == MAGIC
}

pub fn seal(key: &[u8; 32], plain: &[u8]) -> Vec<u8> {
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).expect("key length");
    let mut iv = [0u8; IV_LEN];
    rand::thread_rng().fill_bytes(&mut iv);
    let ct = cipher.encrypt(aes_gcm::Nonce::from_slice(&iv), Payload { msg: plain, aad: MAGIC }).expect("encrypt");
    let mut out = Vec::with_capacity(MAGIC.len() + IV_LEN + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&iv);
    out.extend(ct);
    out
}

pub fn open(key: &[u8; 32], sealed: &[u8]) -> Result<Vec<u8>, Unreadable> {
    let head = MAGIC.len() + IV_LEN;
    if !is_sealed(sealed) || sealed.len() < head + TAG_LEN {
        return Err(Unreadable);
    }
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).map_err(|_| Unreadable)?;
    cipher.decrypt(aes_gcm::Nonce::from_slice(&sealed[MAGIC.len()..head]), Payload { msg: &sealed[head..], aad: MAGIC }).map_err(|_| Unreadable)
}

/// `plain` sealed and checked by opening it again, or None when that fails.
pub fn seal_checked(key: &[u8; 32], plain: &[u8]) -> Option<Vec<u8>> {
    let s = seal(key, plain);
    (open(key, &s).ok()? == plain).then_some(s)
}

/// Writes `bytes` to a temporary file next to `path`, syncs it and renames it over `path` (not over one that
/// couldn't be read, intact.rs).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::intact::write(path, bytes)
}

/// Writes `plain`, sealed when there's a key (an ordinary file otherwise).
pub fn write(key: Option<&[u8; 32]>, path: &Path, plain: &[u8]) -> std::io::Result<()> {
    match key.and_then(|k| seal_checked(k, plain)) {
        Some(s) => write_atomic(path, &s),
        None => write_atomic(path, plain),
    }
}

/// Reads a file that may be sealed. Err(Unreadable) for a sealed file that can't be opened.
pub fn read(key: Option<&[u8; 32]>, path: &Path) -> anyhow::Result<Vec<u8>> {
    let bytes = std::fs::read(path)?;
    if !is_sealed(&bytes) {
        return Ok(bytes);
    }
    let k = key.ok_or(Unreadable)?;
    Ok(open(k, &bytes)?)
}

/// Seals an ordinary file where it is (temp file, sync, read back, compare, rename). Leaves it alone
/// when it's already sealed or anything goes wrong.
pub fn seal_in_place(key: &[u8; 32], path: &Path) -> bool {
    let Ok(plain) = std::fs::read(path) else { return false };
    if is_sealed(&plain) {
        return true;
    }
    let Some(s) = seal_checked(key, &plain) else { return false };
    write_atomic(path, &s).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_silent_keyring_says_nothing_about_a_file() {
        let k = [7u8; 32];
        let file = seal(&k, b"[]");
        let opens = |key: &Result<Option<[u8; 32]>, keys::NoAnswer>| key.as_ref().is_ok_and(|k| k.is_some_and(|k| open(&k, &file).is_ok()));
        // No answer; none there; one that is no key; one that doesn't fit; the right one.
        let cases = [(Err(keys::NoAnswer::Silent), true, false), (Ok(None), false, false), (Err(keys::NoAnswer::NotAKey), false, false), (Ok(Some([8; 32])), false, false), (Ok(Some(k)), false, true)];
        for (key, waits, good) in cases {
            assert_eq!((silent(&key), opens(&key)), (waits, good), "{key:?}");
        }
    }
}
