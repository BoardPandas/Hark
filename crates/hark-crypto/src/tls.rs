//! Post-quantum TLS 1.3 configuration shared across HTTP (`reqwest`) and
//! WebSocket (`tokio-tungstenite`) transports.
//!
//! Policy:
//! - **Protocol:** TLS 1.3 only (no TLS 1.2 downgrade, since ML-KEM key
//!   exchange exists only in TLS 1.3).
//! - **Cipher suites:** 256-bit AEAD suites only (`TLS13_AES_256_GCM_SHA384`
//!   and `TLS13_CHACHA20_POLY1305_SHA256`), giving 128-bit post-quantum
//!   symmetric security against Grover's algorithm (drops 128-bit AES-GCM).
//! - **Key exchange:** Hybrid post-quantum groups (`X25519MLKEM768`,
//!   `SECP256R1MLKEM768`) preferred first, followed by classical TLS 1.3
//!   fallback (`SECP384R1`, `X25519`, `SECP256R1`) for peers that have not yet
//!   enabled ML-KEM (e.g. `api.github.com` and older self-hosted endpoints).
//! - **Signatures:** Full `aws-lc-rs` verification set, including FIPS 204
//!   `ML_DSA_44`, `ML_DSA_65`, and `ML_DSA_87`.
//! - **Trust roots:** Static Mozilla root certificates from
//!   `webpki-root-certs`, never the drifting OS certificate store.

use crate::CryptoError;
use rustls::crypto::aws_lc_rs::{cipher_suite, kx_group};
use rustls::crypto::CryptoProvider;
use rustls::{ClientConfig, RootCertStore};
use std::sync::Arc;

/// Build Hark's post-quantum hardened `rustls::crypto::CryptoProvider`.
pub fn pq_crypto_provider() -> CryptoProvider {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites = vec![
        cipher_suite::TLS13_AES_256_GCM_SHA384,
        cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
    ];
    provider.kx_groups = vec![
        kx_group::X25519MLKEM768,
        kx_group::SECP256R1MLKEM768,
        kx_group::SECP384R1,
        kx_group::X25519,
        kx_group::SECP256R1,
    ];
    provider
}

/// Install Hark's post-quantum `CryptoProvider` as the process default.
/// Idempotent: subsequent calls in the same process are no-ops.
pub fn install_default_provider() {
    let _ = pq_crypto_provider().install_default();
}

/// Mozilla's compiled-in root store (identical across Windows, macOS, Linux).
pub fn static_root_store() -> RootCertStore {
    let mut store = RootCertStore::empty();
    let (added, _) = store.add_parsable_certificates(
        webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .map(|c| c.as_ref().to_vec().into()),
    );
    debug_assert!(added > 100, "Mozilla root set must not be empty");
    store
}

/// Base TLS 1.3-only `ClientConfig` with PQ-preferred hybrid key exchange,
/// 256-bit AEAD suites, ML-DSA signature verification, and static roots.
fn base_client_config() -> Result<ClientConfig, CryptoError> {
    let provider = Arc::new(pq_crypto_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| CryptoError::Tls(e.to_string()))?
        .with_root_certificates(static_root_store())
        .with_no_client_auth();
    Ok(config)
}

/// Hardened `rustls::ClientConfig` for `reqwest` HTTP/1.1 clients.
pub fn http_client_config() -> Result<ClientConfig, CryptoError> {
    let mut config = base_client_config()?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

/// Hardened `rustls::ClientConfig` for `tokio-tungstenite` WebSocket clients.
pub fn ws_client_config() -> Result<Arc<ClientConfig>, CryptoError> {
    let mut config = base_client_config()?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{CipherSuite, NamedGroup, SignatureScheme};

    #[test]
    fn provider_enforces_256_bit_tls13_ciphers_and_pq_preferred_kx() {
        let p = pq_crypto_provider();
        let suites: Vec<CipherSuite> = p.cipher_suites.iter().map(|c| c.suite()).collect();
        assert_eq!(
            suites,
            vec![
                CipherSuite::TLS13_AES_256_GCM_SHA384,
                CipherSuite::TLS13_CHACHA20_POLY1305_SHA256,
            ]
        );

        let groups: Vec<NamedGroup> = p.kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(
            groups,
            vec![
                NamedGroup::X25519MLKEM768,
                NamedGroup::secp256r1MLKEM768,
                NamedGroup::secp384r1,
                NamedGroup::X25519,
                NamedGroup::secp256r1,
            ]
        );

        let sigs: Vec<SignatureScheme> = p.signature_verification_algorithms.supported_schemes();
        assert!(sigs.contains(&SignatureScheme::ML_DSA_44));
        assert!(sigs.contains(&SignatureScheme::ML_DSA_65));
        assert!(sigs.contains(&SignatureScheme::ML_DSA_87));
    }

    #[test]
    fn client_configs_build_with_mozilla_roots_and_http11_alpn() {
        assert!(static_root_store().len() > 100);
        let http = http_client_config().unwrap();
        assert_eq!(http.alpn_protocols, vec![b"http/1.1".to_vec()]);
        let ws = ws_client_config().unwrap();
        assert_eq!(ws.alpn_protocols, vec![b"http/1.1".to_vec()]);
    }
}
