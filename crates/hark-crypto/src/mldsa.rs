//! FIPS 204 ML-DSA-87 (NIST Security Level 5 / CNSA 2.0) detached release
//! signing and verification.
//!
//! Each `.mldsa87.sig` file signs a domain-separated SHA-512 payload:
//!
//! ```text
//! Hark-Release-ML-DSA-87-v1\n<asset_name>\n<lowercase-hex-sha512>\n
//! ```
//!
//! Streaming SHA-512 verification keeps memory constant (~64 KiB) even for
//! multi-hundred-megabyte installers and disk images, while binding the exact
//! asset filename so one signed artifact cannot be substituted for another.

use crate::CryptoError;
use aws_lc_rs::digest::{Context, SHA512};
use aws_lc_rs::signature::{
    KeyPair, PqdsaKeyPair, UnparsedPublicKey, ML_DSA_87, ML_DSA_87_SIGNING,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zeroize::Zeroizing;

pub const SIG_FILE_SUFFIX: &str = ".mldsa87.sig";
const FORMAT_HEADER: &str = "hark-mldsa87-sig-v1";
const SIGNING_DOMAIN: &str = "Hark-Release-ML-DSA-87-v1";
const HASH_CHUNK: usize = 64 * 1024;

/// A generated ML-DSA-87 release keypair. The private key is PKCS#8 base64
/// wrapped in `Zeroizing`; never log it.
pub struct GeneratedKeypair {
    pub private_pkcs8_b64: Zeroizing<String>,
    pub public_key_b64: String,
    pub fingerprint: String,
}

/// A parsed detached `.mldsa87.sig` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetachedSignature {
    pub asset_name: String,
    pub sha512_hex: String,
    pub key_fingerprint: String,
    pub signature: Vec<u8>,
}

impl DetachedSignature {
    pub fn to_text(&self) -> String {
        format!(
            "{FORMAT_HEADER}\nasset={}\nsha512={}\nkey={}\nsig={}\n",
            self.asset_name,
            self.sha512_hex,
            self.key_fingerprint,
            STANDARD.encode(&self.signature),
        )
    }

    pub fn parse(text: &str) -> Result<Self, CryptoError> {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        let header = lines
            .next()
            .ok_or_else(|| CryptoError::Signature("empty signature file".into()))?;
        if header != FORMAT_HEADER {
            return Err(CryptoError::Signature(format!(
                "unsupported signature format header: {header}"
            )));
        }
        let mut asset_name = None;
        let mut sha512_hex = None;
        let mut key_fingerprint = None;
        let mut sig_b64 = None;
        for line in lines {
            let Some((k, v)) = line.split_once('=') else {
                return Err(CryptoError::Signature("malformed signature line".into()));
            };
            match k {
                "asset" => asset_name = Some(v.to_string()),
                "sha512" => sha512_hex = Some(v.to_ascii_lowercase()),
                "key" => key_fingerprint = Some(v.to_ascii_lowercase()),
                "sig" => sig_b64 = Some(v.to_string()),
                _ => {}
            }
        }
        let asset_name =
            asset_name.ok_or_else(|| CryptoError::Signature("missing asset field".into()))?;
        let sha512_hex =
            sha512_hex.ok_or_else(|| CryptoError::Signature("missing sha512 field".into()))?;
        if sha512_hex.len() != 128 || !sha512_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CryptoError::Signature("invalid sha512 digest".into()));
        }
        let key_fingerprint =
            key_fingerprint.ok_or_else(|| CryptoError::Signature("missing key field".into()))?;
        let sig_b64 = sig_b64.ok_or_else(|| CryptoError::Signature("missing sig field".into()))?;
        let signature = STANDARD
            .decode(&sig_b64)
            .map_err(|_| CryptoError::Signature("invalid base64 signature".into()))?;
        if signature.len() != ML_DSA_87_SIGNING.signature_len() {
            return Err(CryptoError::Signature(format!(
                "unexpected ML-DSA-87 signature length ({} bytes)",
                signature.len()
            )));
        }
        Ok(Self {
            asset_name,
            sha512_hex,
            key_fingerprint,
            signature,
        })
    }
}

/// Generate a fresh FIPS 204 ML-DSA-87 signing keypair.
pub fn generate_keypair() -> Result<GeneratedKeypair, CryptoError> {
    let pair = PqdsaKeyPair::generate(&ML_DSA_87_SIGNING)
        .map_err(|_| CryptoError::Signature("ML-DSA-87 key generation failed".into()))?;
    let pkcs8 = pair
        .to_pkcs8v1()
        .map_err(|_| CryptoError::Signature("PKCS#8 export failed".into()))?;
    let pub_bytes = pair.public_key().as_ref();
    Ok(GeneratedKeypair {
        private_pkcs8_b64: Zeroizing::new(STANDARD.encode(pkcs8.as_ref())),
        public_key_b64: STANDARD.encode(pub_bytes),
        fingerprint: pubkey_fingerprint(pub_bytes),
    })
}

/// First 16 hex chars (64 bits) of SHA-512(raw ML-DSA-87 public key).
pub fn pubkey_fingerprint(raw_public_key: &[u8]) -> String {
    let mut ctx = Context::new(&SHA512);
    ctx.update(raw_public_key);
    let digest = ctx.finish();
    hex_encode(&digest.as_ref()[..8])
}

/// Parse a `keys/release-mldsa87.pub` file containing zero or more base64
/// ML-DSA-87 raw public keys (one per non-empty, non-`#` line).
pub fn parse_trusted_pubkeys(text: &str) -> Result<Vec<Vec<u8>>, CryptoError> {
    let mut keys = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let decoded = STANDARD
            .decode(line)
            .map_err(|_| CryptoError::InvalidKey("invalid base64 ML-DSA-87 public key"))?;
        if decoded.len() != ML_DSA_87_SIGNING.public_key_len() {
            return Err(CryptoError::InvalidKey(
                "unexpected ML-DSA-87 public key length",
            ));
        }
        keys.push(decoded);
    }
    Ok(keys)
}

/// Stream-hash `path` with SHA-512 and sign `(asset_name, sha512)` with an
/// ML-DSA-87 PKCS#8 private key (base64).
pub fn sign_file(
    path: &Path,
    asset_name: &str,
    private_pkcs8_b64: &str,
) -> Result<DetachedSignature, CryptoError> {
    let sha512_hex = sha512_file_hex(path)?;
    sign_digest(asset_name, &sha512_hex, private_pkcs8_b64)
}

/// Sign an already-computed lowercase hex SHA-512 digest.
pub fn sign_digest(
    asset_name: &str,
    sha512_hex: &str,
    private_pkcs8_b64: &str,
) -> Result<DetachedSignature, CryptoError> {
    let pkcs8 = Zeroizing::new(
        STANDARD
            .decode(private_pkcs8_b64.trim())
            .map_err(|_| CryptoError::InvalidKey("invalid base64 PKCS#8 key"))?,
    );
    let pair = PqdsaKeyPair::from_pkcs8(&ML_DSA_87_SIGNING, &pkcs8)
        .map_err(|_| CryptoError::InvalidKey("not a valid ML-DSA-87 PKCS#8 private key"))?;
    let payload = signing_payload(asset_name, sha512_hex);
    let mut sig = vec![0u8; ML_DSA_87_SIGNING.signature_len()];
    let written = pair
        .sign(&payload, &mut sig)
        .map_err(|_| CryptoError::Signature("ML-DSA-87 signing failed".into()))?;
    sig.truncate(written);
    let fingerprint = pubkey_fingerprint(pair.public_key().as_ref());
    Ok(DetachedSignature {
        asset_name: asset_name.to_string(),
        sha512_hex: sha512_hex.to_ascii_lowercase(),
        key_fingerprint: fingerprint,
        signature: sig,
    })
}

/// Verify `path` against `sig` using any public key in `trusted_pubkeys`.
/// Checks asset name, streaming SHA-512 digest, and ML-DSA-87 signature.
pub fn verify_file(
    path: &Path,
    expected_asset_name: &str,
    sig: &DetachedSignature,
    trusted_pubkeys: &[Vec<u8>],
) -> Result<String, CryptoError> {
    if trusted_pubkeys.is_empty() {
        return Err(CryptoError::Signature(
            "no trusted ML-DSA-87 public keys configured".into(),
        ));
    }
    if sig.asset_name != expected_asset_name {
        return Err(CryptoError::Signature(format!(
            "signature is for {:?}, not {:?}",
            sig.asset_name, expected_asset_name
        )));
    }
    let actual_sha512 = sha512_file_hex(path)?;
    if actual_sha512 != sig.sha512_hex {
        return Err(CryptoError::Signature(
            "downloaded file SHA-512 does not match signed digest".into(),
        ));
    }
    let payload = signing_payload(expected_asset_name, &actual_sha512);
    for pubkey in trusted_pubkeys {
        let verifier = UnparsedPublicKey::new(&ML_DSA_87, pubkey.as_slice());
        if verifier.verify(&payload, &sig.signature).is_ok() {
            return Ok(pubkey_fingerprint(pubkey));
        }
    }
    Err(CryptoError::Signature(
        "ML-DSA-87 signature did not verify against any trusted release key".into(),
    ))
}

/// Stream-compute lowercase hex SHA-512 of a file.
pub fn sha512_file_hex(path: &Path) -> Result<String, CryptoError> {
    let mut file = File::open(path)?;
    let mut ctx = Context::new(&SHA512);
    let mut buf = vec![0u8; HASH_CHUNK];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(hex_encode(ctx.finish().as_ref()))
}

fn signing_payload(asset_name: &str, sha512_hex: &str) -> Vec<u8> {
    format!("{SIGNING_DOMAIN}\n{asset_name}\n{sha512_hex}\n").into_bytes()
}

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keygen_sign_serialize_and_verify_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let asset = dir.path().join("Hark-1.0.0-windows-x64-setup.exe");
        std::fs::write(&asset, b"synthetic signed installer payload").unwrap();

        let kp = generate_keypair().unwrap();
        let pubkeys =
            parse_trusted_pubkeys(&format!("# Hark release key\n\n{}\n", kp.public_key_b64))
                .unwrap();
        assert_eq!(pubkeys.len(), 1);

        let sig = sign_file(
            &asset,
            "Hark-1.0.0-windows-x64-setup.exe",
            &kp.private_pkcs8_b64,
        )
        .unwrap();
        let text = sig.to_text();
        let parsed = DetachedSignature::parse(&text).unwrap();
        assert_eq!(parsed, sig);

        let verified_fp = verify_file(
            &asset,
            "Hark-1.0.0-windows-x64-setup.exe",
            &parsed,
            &pubkeys,
        )
        .unwrap();
        assert_eq!(verified_fp, kp.fingerprint);
    }

    #[test]
    fn tamper_wrong_asset_name_and_wrong_key_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let asset = dir.path().join("Hark-1.0.0-macos-arm64.dmg");
        std::fs::write(&asset, b"authentic dmg bytes").unwrap();

        let kp1 = generate_keypair().unwrap();
        let kp2 = generate_keypair().unwrap();
        let pk1 = parse_trusted_pubkeys(&kp1.public_key_b64).unwrap();
        let pk2 = parse_trusted_pubkeys(&kp2.public_key_b64).unwrap();

        let sig = sign_file(&asset, "Hark-1.0.0-macos-arm64.dmg", &kp1.private_pkcs8_b64).unwrap();

        // Wrong key.
        assert!(verify_file(&asset, "Hark-1.0.0-macos-arm64.dmg", &sig, &pk2).is_err());

        // Renamed asset substitution.
        assert!(verify_file(&asset, "Hark-1.0.0-windows-x64-setup.exe", &sig, &pk1).is_err());

        // Corrupted signature byte.
        let mut bad_sig = sig.clone();
        bad_sig.signature[0] ^= 0xff;
        assert!(verify_file(&asset, "Hark-1.0.0-macos-arm64.dmg", &bad_sig, &pk1).is_err());

        // Tampered file bytes.
        std::fs::write(&asset, b"tampered dmg bytes!").unwrap();
        assert!(verify_file(&asset, "Hark-1.0.0-macos-arm64.dmg", &sig, &pk1).is_err());
    }

    #[test]
    fn empty_pubkey_file_with_comments_parses_as_empty() {
        let keys = parse_trusted_pubkeys("# Placeholder\n\n# No keys yet\n").unwrap();
        assert!(keys.is_empty());
    }
}
