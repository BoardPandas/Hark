//! Per-field 256-bit AES-256-GCM encryption for SQLite text columns.
//!
//! Each encrypted value derives a single-use 256-bit AES-256-GCM key via
//! HKDF-SHA512 using a fresh 16-byte random salt, eliminating the 96-bit random
//! nonce birthday bound entirely. The caller supplies the associated data
//! that identifies the context for each value.
//!
//! Wire format: `hark:enc:v1:<standard-base64([key_id: 1B | salt: 16B | ciphertext + 16B GCM tag])>`

use crate::{derive_hkdf_sha512, random_bytes, CryptoError, MasterKey, KEY_LEN};
use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::sync::Arc;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Prefix marking a version-1 encrypted SQLite field.
pub const ENVELOPE_PREFIX: &str = "hark:enc:v1:";

const SALT_LEN: usize = 16;
const TAG_LEN: usize = 16;
const HEADER_LEN: usize = 1 + SALT_LEN; // key_id + salt
const SINGLE_USE_NONCE: [u8; 12] = [0u8; 12];
const FIELD_DERIVE_INFO: &[u8] = b"hark-field-aead-v1";

/// One versioned 256-bit field encryption key. Zeroized on drop; no `Debug`.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct FieldKey {
    key_id: u8,
    bytes: [u8; KEY_LEN],
}

impl FieldKey {
    pub fn new(key_id: u8, bytes: [u8; KEY_LEN]) -> Self {
        Self { key_id, bytes }
    }

    pub fn key_id(&self) -> u8 {
        self.key_id
    }

    fn seal_bytes(&self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let salt = random_bytes::<SALT_LEN>()?;
        let single_use = derive_hkdf_sha512(&self.bytes, &salt, FIELD_DERIVE_INFO)?;
        let unbound =
            UnboundKey::new(&AES_256_GCM, &*single_use).map_err(|_| CryptoError::Encrypt)?;
        let key = LessSafeKey::new(unbound);

        let mut in_out = Vec::with_capacity(plaintext.len() + TAG_LEN);
        in_out.extend_from_slice(plaintext);
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(SINGLE_USE_NONCE),
            Aad::from(aad),
            &mut in_out,
        )
        .map_err(|_| CryptoError::Encrypt)?;

        let mut wire = Vec::with_capacity(HEADER_LEN + in_out.len());
        wire.push(self.key_id);
        wire.extend_from_slice(&salt);
        wire.extend_from_slice(&in_out);
        Ok(wire)
    }

    fn open_bytes(
        &self,
        salt: &[u8],
        ciphertext: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        let single_use = derive_hkdf_sha512(&self.bytes, salt, FIELD_DERIVE_INFO)?;
        let unbound =
            UnboundKey::new(&AES_256_GCM, &*single_use).map_err(|_| CryptoError::Decrypt)?;
        let key = LessSafeKey::new(unbound);

        let mut buf = ciphertext.to_vec();
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(SINGLE_USE_NONCE),
                Aad::from(aad),
                &mut buf,
            )
            .map_err(|_| CryptoError::Decrypt)?;
        let len = plain.len();
        buf.truncate(len);
        Ok(buf)
    }
}

/// Primary field key plus optional legacy keys for dual-read key rotation.
/// Cheaply cloneable (`Arc` internally); never derives `Debug` or `Display`.
#[derive(Clone)]
pub struct KeyRing {
    inner: Arc<KeyRingInner>,
}

struct KeyRingInner {
    primary: FieldKey,
    legacy: Vec<FieldKey>,
}

impl KeyRing {
    pub fn new(primary: FieldKey, legacy: Vec<FieldKey>) -> Self {
        Self {
            inner: Arc::new(KeyRingInner { primary, legacy }),
        }
    }

    pub fn from_master_keys(
        primary: &MasterKey,
        legacy: &[MasterKey],
    ) -> Result<Self, CryptoError> {
        let primary_key = primary.store_key(1)?;
        let mut legacy_keys = Vec::with_capacity(legacy.len());
        for (idx, master) in legacy.iter().enumerate() {
            let id = u8::try_from(idx + 2).unwrap_or(u8::MAX);
            legacy_keys.push(master.store_key(id)?);
        }
        Ok(Self::new(primary_key, legacy_keys))
    }

    pub fn primary_key_id(&self) -> u8 {
        self.inner.primary.key_id()
    }

    /// Encrypt UTF-8 text into a versioned `hark:enc:v1:` envelope bound to `aad`.
    pub fn encrypt_str(&self, plaintext: &str, aad: &[u8]) -> Result<String, CryptoError> {
        let wire = self.inner.primary.seal_bytes(plaintext.as_bytes(), aad)?;
        let mut out = String::with_capacity(ENVELOPE_PREFIX.len() + wire.len() * 4 / 3 + 4);
        out.push_str(ENVELOPE_PREFIX);
        STANDARD.encode_string(&wire, &mut out);
        Ok(out)
    }

    /// Decrypt a `hark:enc:v1:` envelope bound to `aad`, trying the matching
    /// key id first and falling back across legacy keys for dual-read rotation.
    /// Returns `(plaintext, used_legacy_key)`.
    pub fn decrypt_str(&self, envelope: &str, aad: &[u8]) -> Result<(String, bool), CryptoError> {
        let encoded = envelope
            .strip_prefix(ENVELOPE_PREFIX)
            .ok_or(CryptoError::InvalidFormat(
                "missing encryption envelope prefix",
            ))?;
        let wire = STANDARD
            .decode(encoded)
            .map_err(|_| CryptoError::InvalidFormat("invalid ciphertext base64"))?;
        if wire.len() < HEADER_LEN + TAG_LEN {
            return Err(CryptoError::InvalidFormat("truncated ciphertext"));
        }
        let (header, ciphertext) = wire.split_at(HEADER_LEN);
        let hint_id = header[0];
        let salt = &header[1..];

        if self.inner.primary.key_id() == hint_id {
            if let Ok(plain) = self.inner.primary.open_bytes(salt, ciphertext, aad) {
                return decode_utf8(plain).map(|s| (s, false));
            }
        }
        for legacy in &self.inner.legacy {
            if legacy.key_id() == hint_id {
                if let Ok(plain) = legacy.open_bytes(salt, ciphertext, aad) {
                    return decode_utf8(plain).map(|s| (s, true));
                }
            }
        }
        if self.inner.primary.key_id() != hint_id {
            if let Ok(plain) = self.inner.primary.open_bytes(salt, ciphertext, aad) {
                return decode_utf8(plain).map(|s| (s, false));
            }
        }
        for legacy in &self.inner.legacy {
            if legacy.key_id() != hint_id {
                if let Ok(plain) = legacy.open_bytes(salt, ciphertext, aad) {
                    return decode_utf8(plain).map(|s| (s, true));
                }
            }
        }
        Err(CryptoError::Decrypt)
    }

    /// Whether `value` carries the version-1 encryption prefix.
    pub fn is_encrypted(value: &str) -> bool {
        value.starts_with(ENVELOPE_PREFIX)
    }
}

fn decode_utf8(bytes: Vec<u8>) -> Result<String, CryptoError> {
    String::from_utf8(bytes).map_err(|_| CryptoError::InvalidFormat("decrypted bytes not UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring() -> KeyRing {
        let m = MasterKey::generate().unwrap();
        KeyRing::from_master_keys(&m, &[]).unwrap()
    }

    #[test]
    fn round_trip_encrypts_empty_and_unicode_and_randomizes_ciphertext() {
        let r = ring();
        let a = r.encrypt_str("hello quantum world 🌍", b"aad:1").unwrap();
        let b = r.encrypt_str("hello quantum world 🌍", b"aad:1").unwrap();
        assert!(a.starts_with(ENVELOPE_PREFIX));
        assert_ne!(a, b, "each encryption uses a fresh random salt");
        assert_eq!(
            r.decrypt_str(&a, b"aad:1").unwrap(),
            ("hello quantum world 🌍".to_string(), false)
        );
        let empty = r.encrypt_str("", b"aad:empty").unwrap();
        assert_eq!(
            r.decrypt_str(&empty, b"aad:empty").unwrap(),
            (String::new(), false)
        );
    }

    #[test]
    fn truncated_envelopes_fail_before_key_selection() {
        let r = ring();
        for len in [0, HEADER_LEN - 1, HEADER_LEN + TAG_LEN - 1] {
            let ct = format!("{ENVELOPE_PREFIX}{}", STANDARD.encode(vec![0; len]));
            assert!(matches!(
                r.decrypt_str(&ct, b"aad"),
                Err(CryptoError::InvalidFormat("truncated ciphertext"))
            ));
        }
    }

    #[test]
    fn wrong_aad_wrong_key_and_bit_flip_fail_closed() {
        let r1 = ring();
        let r2 = ring();
        let ct = r1
            .encrypt_str("secret dictation", b"entries.raw_text")
            .unwrap();
        assert!(r1.decrypt_str(&ct, b"entries.final_text").is_err());
        assert!(r2.decrypt_str(&ct, b"entries.raw_text").is_err());

        let mut raw = STANDARD
            .decode(ct.strip_prefix(ENVELOPE_PREFIX).unwrap())
            .unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0x01;
        let tampered = format!("{ENVELOPE_PREFIX}{}", STANDARD.encode(raw));
        assert!(r1.decrypt_str(&tampered, b"entries.raw_text").is_err());
    }

    #[test]
    fn dual_read_key_rotation_decrypts_legacy_and_flags_it() {
        let old = MasterKey::generate().unwrap();
        let new = MasterKey::generate().unwrap();
        let old_ring = KeyRing::from_master_keys(&old, &[]).unwrap();
        let ct = old_ring
            .encrypt_str("written under old key", b"col")
            .unwrap();

        let rotated = KeyRing::from_master_keys(&new, &[old]).unwrap();
        let (pt, used_legacy) = rotated.decrypt_str(&ct, b"col").unwrap();
        assert_eq!(pt, "written under old key");
        assert!(used_legacy);
    }
}
