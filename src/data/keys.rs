// SPDX-License-Identifier: GPL-3.0-only
//! Keys kept in the keyring (gnome-keyring through org.freedesktop.secrets), the Linux
//! stand-in for the Android Keystore: the credentials key that encrypts saved API keys and
//! passwords (KeystoreCrypto.kt), the data key for what the notification checks remember
//! (DataKeyStore.kt), and the app lock's pepper and fingerprint keys (LockVault.kt).
//! Each is 32 random bytes, made the first time and never replaced.

use super::guard::Secret;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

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

/// One request to the keyring, through the one keyring function the app has (guard.rs). None: the keyring didn't
/// answer or refused.
async fn keyring(kind: &str, what: Secret) -> Option<Option<Vec<u8>>> {
    super::guard::keyring(crate::app_id(), kind, what).await.ok()
}

/// When a request has to give up. Every step of one has its own limit in guard.rs (15 s for an answer, two minutes
/// for the question about the keyring's password, so there is time to type it), and other threads need no more than
/// that (None). The window's own thread stands still meanwhile: never longer than 15 s.
fn limit() -> Option<Instant> {
    (std::thread::current().name() == Some("main")).then(|| Instant::now() + Duration::from_secs(15))
}

/// Runs `fut` to completion from any thread. None: not in time.
fn block<T: Send + 'static>(until: Option<Instant>, fut: impl std::future::Future<Output = T> + Send + 'static) -> Option<T> {
    let fut = async move {
        match until {
            Some(t) => tokio::time::timeout(t.saturating_duration_since(Instant::now()), fut).await.ok(),
            None => Some(fut.await),
        }
    };
    // Always a runtime of its own: every worker of the shared one may be waiting for this very answer, and with none left
    // to look after its connections and timers it would never come.
    let run = move || tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime").block_on(fut);
    if tokio::runtime::Handle::try_current().is_ok() { std::thread::spawn(run).join().expect("keyring thread") } else { run() }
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

/// The turn for a lookup. Another one may have it as long as the keyring's question is up. None: not in time.
fn turn(until: Option<Instant>) -> Option<MutexGuard<'static, ()>> {
    let Some(t) = until else { return Some(GETTING.lock().unwrap_or_else(|e| e.into_inner())) };
    loop {
        match GETTING.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(TryLockError::WouldBlock) if Instant::now() >= t => return None,
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// For tests: the key `kind` without a keyring.
#[cfg(test)]
pub fn remember(kind: &'static str, key: [u8; 32]) {
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(kind, key);
}

fn cached(kind: &str) -> Option<[u8; 32]> {
    CACHE.lock().ok()?.as_ref()?.get(kind).copied()
}

/// The key `kind`, made (and stored) the first time when `create`. None when the keyring can't be used.
pub fn get(kind: &'static str, create: bool) -> Option<[u8; 32]> {
    find(kind, create).ok().flatten()
}

/// Like [get], but a keyring that didn't answer (Err) isn't the same as one that has no such key (None).
pub fn find(kind: &'static str, create: bool) -> Result<Option<[u8; 32]>, NoAnswer> {
    if let Some(k) = cached(kind) {
        return Ok(Some(k));
    }
    // One lookup at a time: two stores loading at once must not each make (and store) a key.
    let until = limit();
    let _one_at_a_time = turn(until).ok_or(NoAnswer::Silent)?;
    // (Found by the one before, perhaps.)
    if let Some(k) = cached(kind) {
        return Ok(Some(k));
    }
    let key = block(until, async move {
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
    })
    .ok_or(NoAnswer::Silent)??;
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
    block(limit(), async move {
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

    #[test]
    fn the_window_waits_for_its_turn_only_so_long() {
        let held = GETTING.lock().unwrap_or_else(|e| e.into_inner());
        let t = Instant::now();
        assert!(turn(Some(t + Duration::from_millis(200))).is_none());
        assert!(t.elapsed() < Duration::from_secs(2));
        drop(held);
        assert!(turn(Some(Instant::now() + Duration::from_secs(5))).is_some());
        assert!(turn(None).is_some());
    }

    #[test]
    fn an_answer_comes_while_every_worker_waits() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let rx = std::sync::Arc::new(Mutex::new(rx));
        for _ in 0..8 {
            let rx = rx.clone();
            crate::rt::rt().spawn(async move { let _ = rx.lock().unwrap_or_else(|e| e.into_inner()).recv(); });
        }
        std::thread::sleep(Duration::from_millis(200));
        let (done, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(block(None, async { tokio::time::sleep(Duration::from_millis(100)).await; 1u8 })));
        let got = answer.recv_timeout(Duration::from_secs(5));
        drop(tx);
        assert_eq!(got, Ok(Some(1)));
    }

    #[test]
    fn no_answer_in_time_is_none() {
        let t = Instant::now();
        let r: Option<u8> = block(Some(t + Duration::from_millis(200)), async {
            std::future::pending::<()>().await;
            1
        });
        assert_eq!(r, None);
        assert!(t.elapsed() < Duration::from_secs(2));
        // Without a limit it's waited for.
        assert_eq!(block(None, async { tokio::time::sleep(Duration::from_millis(300)).await; 1u8 }), Some(1));
    }
}
