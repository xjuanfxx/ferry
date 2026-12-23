//! Checksums, and secrets kept with the desktop's keyring (GNOME Keyring,
//! KWallet…). The keyring holds one random key of Ferry's; the secrets in
//! settings.json are encrypted with it. With no keyring nothing is stored.

use crate::checksum::Alg;
use md5::Digest;
use ring::rand::{SecureRandom, SystemRandom};
use ring::{aead, digest};
use std::sync::atomic::{AtomicBool, Ordering};

/// A checksum worked out in pieces.
pub enum Hasher {
    Md5(md5::Md5),
    Sha(digest::Context),
}

impl Hasher {
    pub fn new(alg: Alg) -> Option<Hasher> {
        Some(match alg {
            Alg::Md5 => Hasher::Md5(md5::Md5::new()),
            Alg::Sha1 => Hasher::Sha(digest::Context::new(&digest::SHA1_FOR_LEGACY_USE_ONLY)),
            Alg::Sha256 => Hasher::Sha(digest::Context::new(&digest::SHA256)),
        })
    }

    pub fn update(&mut self, data: &[u8]) -> bool {
        match self {
            Hasher::Md5(h) => h.update(data),
            Hasher::Sha(h) => h.update(data),
        }
        true
    }

    pub fn finish(self) -> Option<Vec<u8>> {
        Some(match self {
            Hasher::Md5(h) => h.finalize().to_vec(),
            Hasher::Sha(h) => h.finish().as_ref().to_vec(),
        })
    }
}

type Key = [u8; 32];

/// The keyring couldn't be used the last time.
static LOCKED: AtomicBool = AtomicBool::new(false);

/// Can't the secrets be read or stored right now? (No keyring, or the user
/// didn't unlock it.)
pub fn secrets_locked() -> bool {
    LOCKED.load(Ordering::Relaxed)
}

/// Ferry's key in the keyring. With `create`, a new one if there is none.
/// `Ok(None)`: the keyring works and has no key of Ferry's.
fn from_keyring(create: bool) -> Result<Option<Key>, String> {
    use secret_service::{blocking::SecretService, EncryptionType};
    let text = |e: secret_service::Error| e.to_string();
    let attrs = || std::collections::HashMap::from([("application", super::FOLDER), ("use", "settings")]);
    let ss = SecretService::connect(EncryptionType::Dh).map_err(text)?;
    let found = ss.search_items(attrs()).map_err(text)?;
    if let Some(item) = found.unlocked.first().or(found.locked.first()) {
        item.ensure_unlocked().or_else(|_| item.unlock()).map_err(text)?;
        let key = item.get_secret().map_err(text)?;
        return key.try_into().map(Some).map_err(|_| "unexpected key".to_string());
    }
    if !create {
        return Ok(None);
    }
    let mut key: Key = [0; 32];
    SystemRandom::new().fill(&mut key).map_err(|e| e.to_string())?;
    // Not the "session" collection: it's forgotten when the user signs out.
    let place = ss.get_default_collection().map_err(text)?;
    place.ensure_unlocked().or_else(|_| place.unlock()).map_err(text)?;
    place.create_item("Ferry", attrs(), &key, true, "application/octet-stream").map_err(text)?;
    Ok(Some(key))
}

/// The key, asked for once. After a failure it waits a little before it
/// asks again: several secrets are read in a row, and each try may show the
/// user a window.
#[cfg(not(test))]
fn key(create: bool) -> Option<Key> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static KEY: Mutex<(Option<Key>, Option<Instant>)> = Mutex::new((None, None));
    let mut kept = KEY.lock().unwrap_or_else(|e| e.into_inner());
    if kept.0.is_some() {
        return kept.0;
    }
    if kept.1.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
        return None;
    }
    // On its own thread: a keyring that never answers mustn't stop Ferry.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(from_keyring(create)));
    let got = rx.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|_| Err("no answer".into()));
    LOCKED.store(got.is_err(), Ordering::Relaxed);
    match got {
        Ok(k) => kept.0 = k,
        Err(e) => {
            eprintln!("Ferry: keyring: {e}");
            kept.1 = Some(Instant::now());
        }
    }
    kept.0
}

/// The tests don't touch the user's keyring.
#[cfg(test)]
fn key(_create: bool) -> Option<Key> {
    Some([7; 32])
}

fn cipher(key: &Key) -> Option<aead::LessSafeKey> {
    aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key).ok().map(aead::LessSafeKey::new)
}

/// Encrypts a secret for the current user: a random nonce, then the text.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    let k = cipher(&key(true)?)?;
    let mut nonce = [0u8; aead::NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).ok()?;
    let mut text = data.to_vec();
    k.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::empty(), &mut text).ok()?;
    Some([&nonce[..], &text].concat())
}

/// The other way round; None if it can't be read.
pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let (nonce, text) = data.split_at_checked(aead::NONCE_LEN)?;
    let k = cipher(&key(false)?)?;
    let mut text = text.to_vec();
    let n = k.open_in_place(aead::Nonce::try_assume_unique_for_key(nonce).ok()?, aead::Aad::empty(), &mut text).ok()?.len();
    text.truncate(n);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets() {
        let (a, b) = (protect(b"key").unwrap(), protect(b"key").unwrap());
        assert_ne!(a, b);
        assert_eq!(unprotect(&a).as_deref(), Some(&b"key"[..]));
        let mut bad = a.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(unprotect(&bad), None);
        assert_eq!(unprotect(b"short"), None);
    }

    /// With the real keyring (run by hand: cargo test real_keyring -- --ignored).
    #[test]
    #[ignore]
    fn real_keyring() {
        let k = from_keyring(true).unwrap();
        assert!(k.is_some());
        assert_eq!(from_keyring(false).unwrap(), k);
    }
}
