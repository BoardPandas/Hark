# Plan: Full-Stack Post-Quantum Encryption Upgrade

- **Date:** 2026-12-10
- **Spec:** [`intent/post-quantum-encryption/spec.md`](../intent/post-quantum-encryption/spec.md)

## Phase 1 — Foundation (`hark-crypto` & Key Custody)

1. Add `crates/hark-crypto` to root `Cargo.toml` workspace members using existing locked crates (`aws-lc-rs`, `rustls`, `webpki-root-certs`, `zeroize`, `base64`, `thiserror`).
2. Implement `MasterKey`, `KeyRing` / `FieldCipher` (AES-256-GCM + per-value HKDF-SHA512), `stream` (`HARKENC1` fixed-stride seekable + crash-recoverable chunked AES-256-GCM), `tls` (TLS 1.3-only, 256-bit AEADs, `X25519MLKEM768` + `SECP256R1MLKEM768` + TLS 1.3 fallback, ML-DSA sig algs, static Mozilla roots), `mldsa` (FIPS 204 ML-DSA-87 sign/verify), and `bin/hark-pq-sign.rs`.
3. Extend `hark-keychain` with `STORAGE_KEY_ENV_OVERRIDE`, `STORAGE_LEGACY_KEYS_ENV`, and `resolve_or_create_storage_key()` / `resolve_storage_key_ring()`.

## Phase 2 — Core (Transport, Database, Audio, Updates, Model Hashes)

1. **Transport (`hark-stt`, `hark-app`):** Install default PQ `CryptoProvider` in `hark-app/src/main.rs`; wire `hark_crypto::tls::http_client_config()` into `hark-stt/src/lib.rs` and `meeting_gemini.rs`; wire `ws_client_config()` into `gemini_live/session.rs`, `openai_live/session.rs`, and live probe examples.
2. **Database (`hark-store`, `hark-app`):** Add `migrations/009_encrypted_storage.sql`, `Store::open_encrypted` / `open_in_memory_encrypted`, atomic plaintext-to-encrypted migration + `VACUUM`, encrypted Rust search & insights pattern analysis, fail-closed unkeyed/wrong-key guards; wire `hark-app/src/storage/mod.rs` and `app.rs`.
3. **Meeting audio (`hark-audio`, `hark-pipeline`, `hark-app`):** Add `AudioKey` encryption/decryption to `spool.rs`, `stereo.rs`, `mp3.rs` / `mp3/decode.rs` / `mp3/excerpt.rs`, `migrate_meeting_dir`; thread `AudioKey` through `hark-pipeline` meeting coordinator/recorder/finisher/rerun/silence and `hark-app` meeting Share exports.
4. **Updates (`hark-update`, `hark-app`, `release.yml`):** Add `keys/release-mldsa87.pub`, `pq_verify.rs`, `.mldsa87.sig` discovery/download/verification in `hark-update` and `hark-app/src/update.rs`, and signing steps in `.github/workflows/release.yml` + `.github/RELEASING.md`.
5. **Model integrity (`hark-local-stt`):** Pin verified SHA-512 digests on all 4 `PARAKEET_V3_INT8` files and verify with `Sha512`.

## Phase 3 — Polish & Verification

1. Update `Docs/` pages mapped in `Docs/_toc.yaml`, `Docs/_meta/GENERATION.md`, `Docs/_meta/SUMMARY.md`, `README.md`, `AGENTS.md`, `CLAUDE.md`, and `CHANGELOG.md` (`Unreleased`).
2. Run full verification gates: `npm run check:claude`, `npm run check:docs`, `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`.

## Lessons Learned / Gotchas

- `reqwest 0.13.5` exposes `tls_backend_preconfigured(rustls::ClientConfig)` (replacement for deprecated `use_preconfigured_tls`), letting HTTP and `tokio-tungstenite` share one exact `rustls::ClientConfig` without diverging roots, protocol versions, or cipher suites.
- `api.github.com` does not yet support ML-KEM key exchange (2026-12-10), so TLS 1.3 classical fallback groups must remain ordered after `X25519MLKEM768` and `SECP256R1MLKEM768`.
- Dropping SQLite FTS5 tables and overwriting rows leaves plaintext in SQLite freelist pages and WAL frames unless `PRAGMA secure_delete = ON`, `VACUUM`, and `PRAGMA wal_checkpoint(TRUNCATE)` run after migration.
- `aws-lc-rs 1.19.0` stabilizes `aws_lc_rs::signature::{PqdsaKeyPair, ML_DSA_87, ML_DSA_87_SIGNING}` (deprecated under `unstable::signature` since 1.18.0), so no unstable feature flag or extra crypto crate is needed.
- `hark-store`'s `migration_007` test asserts `PRAGMA user_version` and reads `meeting_speakers` directly via `Store::open` (unencrypted), so legacy `meeting_speakers` cleanup runs in migration `009_encrypted_storage.sql` and `migration_007` was updated to assert `user_version == 9` and check `meeting_speaker_names`.
- Hugging Face `resolve/main` URLs for model weights can silently drift upstream (`csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8` pushed commit `ed5d7456` on 2026-11-07 replacing quantized ONNX weights), breaking fresh downloads against pinned hashes. Always pin an immutable 40-char commit SHA (`2bda32ec70b097a55adaa07d9a7173915b43cc78` matches Hark's 2026-07-21 baseline byte-for-byte) and mandate SHA-512 on every catalog file including `tokens.txt`.
- Linux `bindgen` for `libspa-sys`/`pipewire-sys` on Fedora requires `BINDGEN_EXTRA_CLANG_ARGS="-isystem /usr/lib/gcc/x86_64-redhat-linux/16/include"` when clang cannot find `stdbool.h`.
- `aws-lc-rs = { version = "1.19", default-features = false, features = ["aws-lc-sys", "prebuilt-nasm"] }` avoids pulling in legacy `untrusted 0.7.1`.
