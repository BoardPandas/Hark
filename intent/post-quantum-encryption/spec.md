# Spec: Full-Stack Post-Quantum Encryption Upgrade

- **Status:** Approved
- **Intent:** [`intent.md`](intent.md)
- **Date:** 2026-12-10

## 1. Threat Model & Cryptographic Standards

Hark adopts NIST post-quantum standards (FIPS 203 ML-KEM, FIPS 204 ML-DSA) and CNSA 2.0 symmetric/hash strength targets (≥ 256-bit symmetric keys, ≥ 384/512-bit digests for ≥ 128-bit post-quantum security against Grover's algorithm), reusing `aws-lc-rs 1.19` and `rustls 0.23` already locked in the workspace.

| Surface | Previous state | Target state |
|---|---|---|
| HTTP & WebSocket TLS | Implicit `aws-lc-rs` default; allowed TLS 1.2 & AES-128; WS bypassed `webpki-root-certs` | Explicit TLS 1.3-only `ClientConfig`, 256-bit AEADs (`AES_256_GCM_SHA384`, `CHACHA20_POLY1305_SHA256`), PQ-first KX (`X25519MLKEM768`, `SECP256R1MLKEM768`, fallback `SECP384R1`/`X25519`/`SECP256R1`), ML-DSA-44/65/87 cert verify, shared Mozilla static roots |
| Update verification | OS classical PKI only (WinVerifyTrust / macOS codesign) | OS classical PKI + detached FIPS 204 **ML-DSA-87** signature over domain-separated SHA-512 digest |
| Local model integrity | SHA-256 on 3 LFS files; `tokens.txt` unhashed | Mandatory **SHA-512** verification on all 4 model files |
| `hark.db` at rest | Plaintext SQLite + plaintext FTS5 shadow tables + frozen `meeting_speakers` | 256-bit **AES-256-GCM** with per-field HKDF-SHA512 derived keys & column/row AAD; FTS5 & frozen `meeting_speakers` dropped; `PRAGMA secure_delete = ON` + `VACUUM` on migration |
| Meeting audio at rest | Plaintext `me.wav`, `them.wav`, `audio.mp3` | Fixed-stride chunked **AES-256-GCM** (`HARKENC1`) with HKDF-SHA512 per-file keys, O(1) seek, crash-safe spooling, transparent legacy read & startup migration |
| Storage key custody | None | 256-bit `MasterKey` in OS keychain (`hark` / `storage-master-key`) + `HARK_STORAGE_KEY` env override; zeroized on drop, never logged |

## 2. Architecture

### 2.1 New Crate: `crates/hark-crypto`

Focused library crate with zero new external vendors (`aws-lc-rs`, `rustls`, `webpki-root-certs`, `zeroize`, `base64`, `thiserror`):

- `MasterKey` (`ZeroizeOnDrop`, no `Debug`/`Display`): 32-byte root secret with HKDF-SHA512 domain-separated subkey derivation.
- `KeyRing` & `FieldCipher`: AES-256-GCM with per-value 16-byte random salt -> HKDF-SHA512 single-use 256-bit key (eliminates nonce-reuse birthday bound) and caller-supplied AAD. Supports multi-key dual-read rotation (`key_id: u8`).
- `stream`: Fixed-stride chunked AES-256-GCM (`HARKENC1` header: 8B magic, 1B version, 1B key_id, 4B chunk_size LE, 2B reserved, 8B plaintext_len LE with `u64::MAX` sentinel for open append-only spools, 24B random per-file salt = 48 bytes). Each chunk authenticated with deterministic nonce `(is_final, chunk_index)` and AAD binding `(magic, version, key_id, chunk_index, is_final, chunk_len)`. Provides `ChunkedEncryptWriter`, `ChunkedDecryptReader` (`Read + Seek + Send + Sync`), crash recovery, and atomic legacy file migration.
- `tls`: `pq_crypto_provider()`, `install_default_provider()`, `http_client_config()`, `ws_client_config()`.
- `mldsa`: FIPS 204 ML-DSA-87 keygen, signing, and streaming verification of domain-separated `Hark-Release-ML-DSA-87-v1\n<asset_name>\n<hex-sha512>` payloads, plus `hark-pq-sign` CLI binary for release workflows and operators.

### 2.2 Transport Hardening (`hark-stt`, `hark-app`)

- `hark-app/src/main.rs` calls `hark_crypto::tls::install_default_provider()` before any network activity.
- `hark-stt/src/lib.rs` (`build_client`) and `hark-stt/src/meeting_gemini.rs` (`GeminiFiles::new`) pass `hark_crypto::tls::http_client_config()` via `ClientBuilder::tls_backend_preconfigured`.
- `hark-stt/src/gemini_live/session.rs` and `hark-stt/src/openai_live/session.rs` connect with `tokio_tungstenite::connect_async_tls_with_config(..., Some(Connector::Rustls(ws_client_config())))` (and probe examples use the same connector).

### 2.3 Key Custody (`hark-keychain`)

- `STORAGE_KEY_ENV_OVERRIDE = "HARK_STORAGE_KEY"`, keychain account `"storage-master-key"` under service `"hark"`.
- `resolve_or_create_storage_key()`: checks `HARK_STORAGE_KEY` first, then OS keychain; if missing, generates a fresh `MasterKey`, stores it in the OS keychain, and returns it. Fails closed on keychain backend error (never silently downgrades to plaintext).
- Optional legacy rotation override `HARK_STORAGE_LEGACY_KEYS` (comma-separated base64 keys) feeds `KeyRing` dual-read fallback.

### 2.4 Database Encryption (`hark-store`, `hark-app`)

- Migration `009_encrypted_storage.sql` adds `store_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)`.
- `Store::open_encrypted(path, &key_ring)`:
  - Sets `PRAGMA secure_delete = ON`.
  - On first encrypted open (`encryption_version` absent): atomically drops FTS5 triggers & `meeting_segments_fts`, clears frozen `meeting_speakers`, encrypts all existing rows in `entries`, `meetings`, `meeting_segments`, and `meeting_speaker_names`, writes `encryption_version = 1` + `key_verify` sentinel, commits, then runs `VACUUM` + `PRAGMA wal_checkpoint(TRUNCATE)`.
  - On subsequent opens: verifies `key_verify` immediately (fail-closed on wrong key).
- `Store::open(path)` refuses to open a DB with `encryption_version >= 1` (`StoreError::EncryptedWithoutKey`).
- Search over encrypted `entries` and `meetings` decrypts rows in Rust and matches case-insensitively (entries: literal substring over raw/final; meetings: title substring or all whitespace-separated query words matching segment tokens, hostile-input safe).
- `hark-app/src/storage/mod.rs` opens both writer and reader connections with `Store::open_encrypted`.

### 2.5 Meeting Audio Encryption (`hark-audio`, `hark-pipeline`, `hark-app`)

- `SpoolWriter::create_encrypted(path, &audio_key)` writes `HARKENC1` chunked encrypted PCM (16 KiB = 0.5 s chunks); `recover_with_key` recovers unclosed encrypted spools after crashes and preserves legacy WAV spool recovery.
- `compress_meeting_dir_with_key` writes `HARKENC1` chunked encrypted MP3 (64 KiB chunks) and verifies it via decrypting `ArchiveDecoder`.
- `ArchiveDecoder`, `SpoolPairChunks`, `stereo_wav_reader`, `open_archive_reader`, and `export_mono_*`/`export_excerpt_*` transparently detect `HARKENC1` magic and decrypt on the fly (O(1) seek for Symphonia, exact `Content-Length` streaming for Deepgram final pass).
- Startup recovery runs `hark_audio::migrate_meeting_dir` to atomically encrypt legacy plaintext meeting recordings when an `AudioKey` is active.

### 2.6 Release Signing & Model Hashes (`hark-update`, `hark-local-stt`, `release.yml`)

- `hark-update`: `ReleaseInfo` captures `<asset>.mldsa87.sig` URL; `download_signature` fetches it; `verify_pq` verifies ML-DSA-87 against compiled-in `keys/release-mldsa87.pub` (supports multiple pinned keys for rotation). When pinned pubkeys are present, missing or invalid ML-DSA-87 signatures fail closed.
- `.github/workflows/release.yml` signs Windows, macOS, and Linux release assets with `hark-pq-sign` when `HARK_MLDSA87_SIGNING_KEY` is configured and uploads `.mldsa87.sig` artifacts alongside each asset.
- `hark-local-stt`: pins verified SHA-512 digests on all 4 `PARAKEET_V3_INT8` files (including `tokens.txt`) and verifies downloads with `Sha512`.

## 3. Verification Criteria

- Unit & integration tests for every crypto primitive, TLS config (cipher suites, protocol versions, KX group order, ML-DSA sig algs, root store), ML-DSA-87 sign/verify/tamper/wrong-key/wrong-name, SHA-512 model checks, encrypted DB migration + zero-plaintext-residue byte scan + wrong-key + tamper + column-swap + search + insights + rotation, and encrypted meeting spool/archive/crash-recovery/seek/export/legacy-migration.
- All repo gates green: `npm run check:claude`, `npm run check:docs`, `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`.
