// SPDX-License-Identifier: GPL-3.0-only
//! Keys kept in the keyring (gnome-keyring through org.freedesktop.secrets), the Linux
//! stand-in for the Android Keystore: the credentials key that encrypts saved API keys and
//! passwords (KeystoreCrypto.kt), the data key for what the notification checks remember
//! (DataKeyStore.kt), and the app lock's pepper and fingerprint keys (LockVault.kt).
//! Each is 32 random bytes, made the first time and never replaced.

use super::guard::Secret;
use std::collections::HashMap;
use std::sync::Mutex;

use aes_gcm::aead::{Aead, KeyInit};
use base64::Engine;
use rand::RngCore;

static CACHE: Mutex<Option<HashMap<&'static str, [u8; 32]>>> = Mutex::new(None);

/// The kinds whose key was made in this run: nothing from before is sealed with it.
static MADE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

pub fn made_now(kind: &str) -> bool {
    MADE.lock().is_ok_and(|m| m.contains(&kind))
}

pub const CREDENTIALS: &str = "credentials-key";
pub const DATA: &str = "data-key";
pub const LOCK_PEPPER: &str = "lock-pepper";
pub const LOCK_BIOMETRIC: &str = "lock-biometric";

fn label(kind: &str) -> String {
    format!("PaperCtrl {kind}")
}

/// The keyring, unlocked; None when it can't be opened within 15 s (no Secret Service, an unlock
/// prompt nobody answers), so nothing waits on it for ever.
/// The keyring item of this app with that kind, through the series' one keyring function. None: the
/// keyring didn't answer within 15 seconds (a prompt nobody sees, a stuck service) or refused.
async fn keyring(kind: &str, what: Secret) -> Option<Option<Vec<u8>>> {
    tokio::time::timeout(std::time::Duration::from_secs(15), super::guard::keyring(crate::app_id(), kind, what)).await.ok()?.ok()
}

/// Runs `fut` to completion from any thread (the GTK main thread or a Tokio worker).
fn block<T: Send + 'static>(fut: impl std::future::Future<Output = T> + Send + 'static) -> T {
    if tokio::runtime::Handle::try_current().is_ok() {
        // A runtime of its own: the shared one may have every worker waiting on the keyring.
        std::thread::spawn(move || tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime").block_on(fut)).join().expect("keyring thread")
    } else {
        crate::rt::rt().block_on(fut)
    }
}

/// Why [find] can't say whether there is such a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    /// The keyring didn't answer or refused, or there is none: asking again can help.
    Silent,
    /// It answered, but what it keeps there isn't a key of ours: asking again doesn't change that.
    NotAKey,
}

static GETTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The key `kind`, made (and stored) the first time when `create`. None when the keyring can't be used.
pub fn get(kind: &'static str, create: bool) -> Option<[u8; 32]> {
    find(kind, create).ok().flatten()
}

/// Like [get], but a keyring that didn't answer (Err) isn't the same as one that has no such key (None).
pub fn find(kind: &'static str, create: bool) -> Result<Option<[u8; 32]>, NoAnswer> {
    // One lookup at a time: two stores loading at once must not each make (and store) a key.
    let _one_at_a_time = GETTING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(kind).copied())) {
        return Ok(Some(k));
    }
    let key = block(async move {
        // A keyring that didn't answer is never taken for "no key yet": making a new key then would
        // replace the one everything on disk is sealed with. Nor is an item that isn't a key of ours.
        if let Some(s) = keyring(kind, Secret::GetKey).await.ok_or(NoAnswer::Silent)? {
            return key_from(&s).map(Some).ok_or(NoAnswer::NotAKey);
        }
        if !create {
            return Ok(None);
        }
        let mut k = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut k);
        let v = base64::engine::general_purpose::STANDARD.encode(k);
        // Never in the place of one that is there, and only used once it reads back.
        keyring(kind, Secret::PutNew { label: label(kind), value: v.clone().into_bytes() }).await.ok_or(NoAnswer::Silent)?;
        if keyring(kind, Secret::GetKey).await.ok_or(NoAnswer::Silent)?.as_deref() != Some(v.as_bytes()) {
            return Err(NoAnswer::Silent);
        }
        if let Ok(mut m) = MADE.lock() {
            m.push(kind);
        }
        Ok(Some(k))
    })?;
    if let (Some(key), Ok(mut c)) = (key, CACHE.lock()) {
        c.get_or_insert_with(HashMap::new).insert(kind, key);
    }
    Ok(key)
}

/// What the keyring keeps, as a key.
fn key_from(kept: &[u8]) -> Option<[u8; 32]> {
    base64::engine::general_purpose::STANDARD.decode(kept).ok()?.try_into().ok()
}

/// Deletes the key `kind` (turning the app lock off, fingerprint unlock off).
pub fn delete(kind: &'static str) {
    if let Ok(mut c) = CACHE.lock() {
        if let Some(m) = c.as_mut() {
            m.remove(kind);
        }
    }
    block(async move {
        keyring(kind, Secret::Delete).await;
    });
}

/// AES-256-GCM with a random 12-byte nonce in front.
pub fn seal(key: &[u8; 32], plain: &[u8]) -> Vec<u8> {
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).expect("key length");
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    let mut out = iv.to_vec();
    out.extend(cipher.encrypt(aes_gcm::Nonce::from_slice(&iv), plain).expect("encrypt"));
    out
}

pub fn open(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 12 + 16 {
        return None;
    }
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).ok()?;
    cipher.decrypt(aes_gcm::Nonce::from_slice(&data[..12]), &data[12..]).ok()
}

pub fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

pub fn unb64(s: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(s).ok()
}

/// A saved secret, encrypted with the credentials key ("" stays "").
pub fn encrypt_secret(plain: &str) -> anyhow::Result<String> {
    super::guard::ask_again();
    if plain.is_empty() {
        return Ok(String::new());
    }
    let key = get(CREDENTIALS, true).ok_or_else(|| anyhow::anyhow!("{}", crate::i18n::t("Couldn't open the keyring to keep your login safe.")))?;
    Ok(b64(&seal(&key, plain.as_bytes())))
}

/// The saved secret; "" when it can't be decrypted.
pub fn decrypt_secret(enc: &str) -> String {
    if enc.is_empty() {
        return String::new();
    }
    let Some(key) = get(CREDENTIALS, false) else { return String::new() };
    unb64(enc).and_then(|d| open(&key, &d)).and_then(|p| String::from_utf8(p).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_a_key() {
        let k = [7u8; 32];
        assert_eq!(key_from(b64(&k).as_bytes()), Some(k));
        for bad in ["", "damaged", &b64(&k[..31]), &b64(&k)[1..]] {
            assert_eq!(key_from(bad.as_bytes()), None, "{bad}");
        }
    }
}
