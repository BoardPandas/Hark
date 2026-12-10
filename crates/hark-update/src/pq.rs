//! Post-quantum FIPS 204 ML-DSA-87 detached signature verification for
//! downloaded Hark releases.
//!
//! Runs alongside Windows Authenticode and macOS Developer ID / notarization
//! as an independent second verification gate. Trusted public keys are compiled
//! in from `keys/release-mldsa87.pub` (multiple keys support zero-downtime key
//! rotation).

use crate::{ReleaseInfo, UpdateError, USER_AGENT};
use hark_crypto::mldsa::{parse_trusted_pubkeys, verify_file, DetachedSignature, SIG_FILE_SUFFIX};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const TRUSTED_PUBKEYS_FILE: &str = include_str!("../../../keys/release-mldsa87.pub");
const SIG_TIMEOUT: Duration = Duration::from_secs(30);
/// An ML-DSA-87 `.mldsa87.sig` text file is ~6.4 KiB; cap reads at 64 KiB.
const MAX_SIG_BYTES: u64 = 64 * 1024;

/// Expected detached signature asset filename for a release asset.
pub fn signature_asset_name(asset_name: &str) -> String {
    format!("{asset_name}{SIG_FILE_SUFFIX}")
}

/// Trusted ML-DSA-87 public keys compiled into this binary.
pub fn trusted_pubkeys() -> Result<Vec<Vec<u8>>, UpdateError> {
    parse_trusted_pubkeys(TRUSTED_PUBKEYS_FILE)
        .map_err(|e| UpdateError::Verification(format!("invalid pinned ML-DSA-87 key: {e}")))
}

/// Download the detached `.mldsa87.sig` text for `release`, if the release
/// published one. Bounded to [`MAX_SIG_BYTES`].
pub fn download_signature(
    client: &reqwest::blocking::Client,
    release: &ReleaseInfo,
) -> Result<Option<String>, UpdateError> {
    if release.signature_url.is_empty() {
        return Ok(None);
    }
    let response = client
        .get(&release.signature_url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .timeout(SIG_TIMEOUT)
        .send()?
        .error_for_status()?;
    let mut buf = Vec::new();
    response.take(MAX_SIG_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_SIG_BYTES {
        return Err(UpdateError::Verification(
            "post-quantum signature file exceeds maximum allowed size".into(),
        ));
    }
    let text = String::from_utf8(buf).map_err(|_| {
        UpdateError::Verification("post-quantum signature file is not valid UTF-8".into())
    })?;
    Ok(Some(text))
}

/// Verify `staged` against its detached ML-DSA-87 signature using the build's
/// compiled-in trusted public keys (`keys/release-mldsa87.pub`).
pub fn verify_pq(
    staged: &Path,
    asset_name: &str,
    signature_text: Option<&str>,
) -> Result<(), UpdateError> {
    let pubkeys = trusted_pubkeys()?;
    verify_pq_with_keys(staged, asset_name, signature_text, &pubkeys)
}

/// Pure testable ML-DSA-87 verification gate over explicit `trusted_pubkeys`.
///
/// - When `trusted_pubkeys` is non-empty (production builds with a provisioned
///   release key), a missing or invalid signature fails closed.
/// - When `trusted_pubkeys` is empty (pre-provisioning or local dev builds),
///   logs a warning and relies on the OS native signature gate.
pub fn verify_pq_with_keys(
    staged: &Path,
    asset_name: &str,
    signature_text: Option<&str>,
    trusted_pubkeys: &[Vec<u8>],
) -> Result<(), UpdateError> {
    if trusted_pubkeys.is_empty() {
        log::warn!(
            "no ML-DSA-87 release public key pinned in this build; relying on OS code signature alone"
        );
        return Ok(());
    }
    let Some(sig_text) = signature_text else {
        return Err(UpdateError::Verification(format!(
            "release is missing its post-quantum signature ({})",
            signature_asset_name(asset_name)
        )));
    };
    let parsed =
        DetachedSignature::parse(sig_text).map_err(|e| UpdateError::Verification(e.to_string()))?;
    let fp = verify_file(staged, asset_name, &parsed, trusted_pubkeys)
        .map_err(|e| UpdateError::Verification(e.to_string()))?;
    log::info!("post-quantum ML-DSA-87 update signature verified (key {fp})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_crypto::mldsa::{generate_keypair, sign_file};

    #[test]
    fn compiled_in_trusted_pubkeys_file_always_parses() {
        let keys = trusted_pubkeys().expect("keys/release-mldsa87.pub must parse");
        assert!(
            !keys.is_empty(),
            "keys/release-mldsa87.pub must pin at least one ML-DSA-87 release public key"
        );
    }

    #[test]
    fn pinned_key_requires_valid_mldsa87_signature_and_rejects_missing_or_tampered() {
        let dir = tempfile::tempdir().unwrap();
        let asset_name = "Hark-9.9.9-windows-x64-setup.exe";
        let staged = dir.path().join(asset_name);
        std::fs::write(&staged, b"signed installer bytes").unwrap();

        let kp = generate_keypair().unwrap();
        let pubkeys = parse_trusted_pubkeys(&kp.public_key_b64).unwrap();
        let sig_text = sign_file(&staged, asset_name, &kp.private_pkcs8_b64)
            .unwrap()
            .to_text();

        // Valid signature passes.
        assert!(verify_pq_with_keys(&staged, asset_name, Some(&sig_text), &pubkeys).is_ok());

        // Missing signature fails closed when a key is pinned.
        let err = verify_pq_with_keys(&staged, asset_name, None, &pubkeys).unwrap_err();
        assert!(err
            .to_string()
            .contains("missing its post-quantum signature"));

        // Asset swap fails.
        assert!(verify_pq_with_keys(
            &staged,
            "Hark-9.9.9-macos-arm64.dmg",
            Some(&sig_text),
            &pubkeys
        )
        .is_err());

        // Tampered installer fails.
        std::fs::write(&staged, b"tampered installer bytes").unwrap();
        assert!(verify_pq_with_keys(&staged, asset_name, Some(&sig_text), &pubkeys).is_err());
    }

    #[test]
    fn rotation_accepts_either_pinned_public_key() {
        let dir = tempfile::tempdir().unwrap();
        let asset_name = "Hark-9.9.9-macos-arm64.dmg";
        let staged = dir.path().join(asset_name);
        std::fs::write(&staged, b"dmg bytes").unwrap();

        let old_kp = generate_keypair().unwrap();
        let new_kp = generate_keypair().unwrap();
        let pubkeys = parse_trusted_pubkeys(&format!(
            "{}\n{}\n",
            old_kp.public_key_b64, new_kp.public_key_b64
        ))
        .unwrap();

        let sig_old = sign_file(&staged, asset_name, &old_kp.private_pkcs8_b64)
            .unwrap()
            .to_text();
        let sig_new = sign_file(&staged, asset_name, &new_kp.private_pkcs8_b64)
            .unwrap()
            .to_text();

        assert!(verify_pq_with_keys(&staged, asset_name, Some(&sig_old), &pubkeys).is_ok());
        assert!(verify_pq_with_keys(&staged, asset_name, Some(&sig_new), &pubkeys).is_ok());
    }
}
