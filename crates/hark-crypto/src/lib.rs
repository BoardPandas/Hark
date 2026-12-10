//! Hark post-quantum and at-rest cryptographic primitives.
//!
//! All algorithms are chosen for post-quantum resistance (NIST FIPS 203 ML-KEM,
//! FIPS 204 ML-DSA-87, and CNSA 2.0 256-bit symmetric / 512-bit hash targets)
//! using `aws-lc-rs` and `rustls` already locked in the workspace:
//!
//! - [`tls`]: TLS 1.3-only `ClientConfig` with 256-bit AEAD suites, hybrid
//!   `X25519MLKEM768` / `SECP256R1MLKEM768` preferred key exchange (with
//!   TLS 1.3 classical fallback for peers without ML-KEM yet), ML-DSA
//!   certificate verification, and static Mozilla roots.
//! - [`aead`]: 256-bit AES-256-GCM field encryption with per-value HKDF-SHA512
//!   derived single-use keys, caller-bound AAD, and multi-key rotation.
//! - [`stream`]: Fixed-stride, O(1)-seekable, crash-recoverable chunked
//!   AES-256-GCM (`HARKENC1`) for meeting audio files on disk.
//! - [`mldsa`]: FIPS 204 ML-DSA-87 detached release signing and verification
//!   over domain-separated SHA-512 digests.
//!
//! Key-bearing types deliberately do not implement `Debug` or `Display` and
//! zeroize their raw bytes on drop.

pub mod aead;
pub mod mldsa;
pub mod stream;
pub mod tls;

use aws_lc_rs::hkdf::{self, HKDF_SHA512};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::sync::Arc;
use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Length of a 256-bit symmetric master or derived key (128-bit post-quantum
/// security against Grover's algorithm).
pub const KEY_LEN: usize = 32;

/// Domain separation labels for HKDF-SHA512 subkey derivation.
const STORE_SUBKEY_INFO: &[u8] = b"hark-storage-v1/sqlite";
const AUDIO_SUBKEY_INFO: &[u8] = b"hark-storage-v1/meeting-audio";

/// Cryptographic failures. Variants carry operation categories only — never
/// key bytes, nonces, or plaintext — so every variant is safe to log.
#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("system randomness failed")]
    Random,
    #[error("key derivation failed")]
    KeyDerivation,
    #[error("invalid key encoding: {0}")]
    InvalidKey(&'static str),
    #[error("encryption failed")]
    Encrypt,
    #[error("decryption failed (wrong key or tampered data)")]
    Decrypt,
    #[error("invalid ciphertext format: {0}")]
    InvalidFormat(&'static str),
    #[error("TLS configuration failed: {0}")]
    Tls(String),
    #[error("post-quantum signature failed: {0}")]
    Signature(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// 256-bit root secret stored in the OS keychain (or `HARK_STORAGE_KEY`).
/// Never derives `Debug` or `Display`; bytes are zeroized on drop.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct MasterKey {
    bytes: [u8; KEY_LEN],
}

impl MasterKey {
    /// Generate a fresh 256-bit master key from the OS CSPRNG.
    pub fn generate() -> Result<Self, CryptoError> {
        let mut bytes = [0u8; KEY_LEN];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| CryptoError::Random)?;
        Ok(Self { bytes })
    }

    /// Construct from raw 32-byte key material.
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self { bytes }
    }

    /// Decode a base64-encoded 32-byte master key (whitespace trimmed).
    pub fn from_base64(encoded: &str) -> Result<Self, CryptoError> {
        let decoded = Zeroizing::new(
            STANDARD
                .decode(encoded.trim())
                .map_err(|_| CryptoError::InvalidKey("not valid base64"))?,
        );
        if decoded.len() != KEY_LEN {
            return Err(CryptoError::InvalidKey("expected 32-byte key"));
        }
        let mut bytes = [0u8; KEY_LEN];
        bytes.copy_from_slice(&decoded);
        Ok(Self { bytes })
    }

    /// Encode as standard base64 in a zeroizing buffer for OS keychain storage.
    pub fn to_base64(&self) -> Zeroizing<String> {
        Zeroizing::new(STANDARD.encode(self.bytes))
    }

    /// Derive a 256-bit domain-separated subkey via HKDF-SHA512.
    pub fn derive_subkey(
        &self,
        salt: &[u8],
        info: &[u8],
    ) -> Result<Zeroizing<[u8; KEY_LEN]>, CryptoError> {
        derive_hkdf_sha512(&self.bytes, salt, info)
    }

    /// Derive the SQLite storage subkey with key version `key_id`.
    pub fn store_key(&self, key_id: u8) -> Result<aead::FieldKey, CryptoError> {
        let sub = self.derive_subkey(b"hark-store-subkey-v1", STORE_SUBKEY_INFO)?;
        Ok(aead::FieldKey::new(key_id, *sub))
    }

    /// Derive the meeting-audio storage subkey with key version `key_id`.
    pub fn audio_key(&self, key_id: u8) -> Result<AudioKey, CryptoError> {
        let sub = self.derive_subkey(b"hark-audio-subkey-v1", AUDIO_SUBKEY_INFO)?;
        Ok(AudioKey::new(key_id, *sub))
    }
}

/// Shared, zeroizing 256-bit key (plus legacy rotation keys) for meeting audio
/// streams on disk. Cheap to clone (`Arc` internally) for passing to worker
/// threads without global mutable state. Never derives `Debug` or `Display`.
#[derive(Clone)]
pub struct AudioKey {
    inner: Arc<AudioKeyInner>,
}

#[derive(Zeroize, ZeroizeOnDrop)]
struct AudioKeyInner {
    key_id: u8,
    bytes: [u8; KEY_LEN],
    legacy: Vec<LegacyKey>,
}

#[derive(Zeroize, ZeroizeOnDrop)]
struct LegacyKey {
    key_id: u8,
    bytes: [u8; KEY_LEN],
}

impl AudioKey {
    pub fn new(key_id: u8, bytes: [u8; KEY_LEN]) -> Self {
        Self {
            inner: Arc::new(AudioKeyInner {
                key_id,
                bytes,
                legacy: Vec::new(),
            }),
        }
    }

    /// Build an `AudioKey` from a primary master key plus optional older master
    /// keys for dual-read key rotation.
    pub fn from_master_keys(
        primary: &MasterKey,
        legacy: &[MasterKey],
    ) -> Result<Self, CryptoError> {
        let primary_sub = primary.derive_subkey(b"hark-audio-subkey-v1", AUDIO_SUBKEY_INFO)?;
        let mut legacy_keys = Vec::with_capacity(legacy.len());
        for (idx, key) in legacy.iter().enumerate() {
            let sub = key.derive_subkey(b"hark-audio-subkey-v1", AUDIO_SUBKEY_INFO)?;
            legacy_keys.push(LegacyKey {
                key_id: u8::try_from(idx + 2).unwrap_or(u8::MAX),
                bytes: *sub,
            });
        }
        Ok(Self {
            inner: Arc::new(AudioKeyInner {
                key_id: 1,
                bytes: *primary_sub,
                legacy: legacy_keys,
            }),
        })
    }

    pub fn key_id(&self) -> u8 {
        self.inner.key_id
    }

    pub(crate) fn primary_bytes(&self) -> &[u8; KEY_LEN] {
        &self.inner.bytes
    }

    pub(crate) fn candidate_keys(&self, hint_id: u8) -> Vec<&[u8; KEY_LEN]> {
        let mut out = Vec::with_capacity(1 + self.inner.legacy.len());
        if self.inner.key_id == hint_id {
            out.push(&self.inner.bytes);
            for k in &self.inner.legacy {
                out.push(&k.bytes);
            }
        } else {
            for k in &self.inner.legacy {
                if k.key_id == hint_id {
                    out.push(&k.bytes);
                }
            }
            out.push(&self.inner.bytes);
            for k in &self.inner.legacy {
                if k.key_id != hint_id {
                    out.push(&k.bytes);
                }
            }
        }
        out
    }
}

/// Complete key bundle derived from the OS keychain master key (plus optional
/// legacy keys for dual-read rotation). Cheaply cloneable via `Arc`.
#[derive(Clone)]
pub struct StorageKeys {
    store: aead::KeyRing,
    audio: AudioKey,
}

impl StorageKeys {
    pub fn from_master(primary: &MasterKey, legacy: &[MasterKey]) -> Result<Self, CryptoError> {
        let store = aead::KeyRing::from_master_keys(primary, legacy)?;
        let audio = AudioKey::from_master_keys(primary, legacy)?;
        Ok(Self { store, audio })
    }

    pub fn generate_ephemeral() -> Result<Self, CryptoError> {
        let master = MasterKey::generate()?;
        Self::from_master(&master, &[])
    }

    pub fn store(&self) -> &aead::KeyRing {
        &self.store
    }

    pub fn audio(&self) -> &AudioKey {
        &self.audio
    }
}

pub(crate) fn derive_hkdf_sha512(
    ikm: &[u8],
    salt: &[u8],
    info: &[u8],
) -> Result<Zeroizing<[u8; KEY_LEN]>, CryptoError> {
    struct Len32;
    impl hkdf::KeyType for Len32 {
        fn len(&self) -> usize {
            KEY_LEN
        }
    }
    let salt = hkdf::Salt::new(HKDF_SHA512, salt);
    let prk = salt.extract(ikm);
    let info_slices = [info];
    let okm = prk
        .expand(&info_slices, Len32)
        .map_err(|_| CryptoError::KeyDerivation)?;
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    okm.fill(&mut *out)
        .map_err(|_| CryptoError::KeyDerivation)?;
    Ok(out)
}

pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], CryptoError> {
    let mut buf = [0u8; N];
    SystemRandom::new()
        .fill(&mut buf)
        .map_err(|_| CryptoError::Random)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_key_base64_round_trips_and_rejects_wrong_lengths() {
        let key = MasterKey::generate().unwrap();
        let b64 = key.to_base64();
        let restored = MasterKey::from_base64(&b64).unwrap();
        let a = key.derive_subkey(b"salt", b"info").unwrap();
        let b = restored.derive_subkey(b"salt", b"info").unwrap();
        assert_eq!(*a, *b);

        assert!(MasterKey::from_base64("not base64!!!").is_err());
        assert!(MasterKey::from_base64(&STANDARD.encode([0u8; 16])).is_err());
        assert!(MasterKey::from_base64(&STANDARD.encode([0u8; 64])).is_err());
    }

    #[test]
    fn subkeys_are_domain_separated() {
        let key = MasterKey::generate().unwrap();
        let s1 = key.derive_subkey(b"salt", STORE_SUBKEY_INFO).unwrap();
        let s2 = key.derive_subkey(b"salt", AUDIO_SUBKEY_INFO).unwrap();
        assert_ne!(*s1, *s2);
    }
}
