# Intent: Upgrade Hark to Post-Quantum Encryption

- **Status:** Approved
- **Approved by:** User (2026-12-10)
- **Originator:** User

## Problem

Hark protects cloud speech-to-text, cleanup, model download, and update traffic with TLS, verifies downloaded updates with OS code signing, checks downloaded on-device model weights with SHA-256, and keeps local transcripts and meeting audio in plaintext on disk. A "harvest now, decrypt later" adversary recording network traffic or reading local disk backups can break classical key exchange once cryptographically relevant quantum computers arrive, and local dictation history, meeting transcripts, and meeting recordings currently have no application-layer encryption at rest.

## Desired outcome

Upgrade every cryptographic boundary in Hark to post-quantum-resistant algorithms and standards:

1. **Data in transit:** Enforce TLS 1.3 with hybrid post-quantum key exchange preferred (keeping TLS 1.3 classical fallback for peers that do not yet support ML-KEM, such as GitHub Releases and older self-hosted endpoints) and 256-bit AEAD cipher suites across all HTTP and WebSocket connections.
2. **Release verification:** Add post-quantum detached signature verification (ML-DSA-87) alongside Windows Authenticode and macOS Developer ID / notarization, plus release signing tooling and workflow support.
3. **Model integrity:** Verify all downloaded on-device model files with 512-bit cryptographic hashes (SHA-512), including previously unhashed files.
4. **Data at rest:** Encrypt local dictation history, meeting transcripts, notes, speaker names, and meeting audio files on disk with 256-bit quantum-resistant authenticated encryption keyed from the OS keychain, migrating existing plaintext data transparently with zero plaintext residue.

## Scope boundaries

- Preserve the single-process native desktop architecture, worker-thread pipeline, and latency budget.
- Keep user-exported meeting audio and text files in standard plaintext formats outside Hark's storage directory.
- Keep OS Authenticode and Apple Developer ID / notarization intact alongside post-quantum update verification.
- Never log keys, raw audio, or transcript text.

## Lessons Learned / Gotchas

- `api.github.com` and `github.com` negotiate TLS 1.3 + `TLS_CHACHA20_POLY1305_SHA256` as of 2026-12-10, but do not yet negotiate ML-KEM key exchange; enforcing PQ-only globally would break update checks.
- `api.deepgram.com`, `api.openai.com`, `generativelanguage.googleapis.com`, `huggingface.co`, and `objects.githubusercontent.com` all negotiate TLS 1.3 + `X25519MLKEM768` + `TLS_AES_256_GCM_SHA384` as of 2026-12-10.
- `aws-lc-rs 1.19.0` (already in `Cargo.lock`) ships FIPS 203 ML-KEM, FIPS 204 ML-DSA-44/65/87, AES-256-GCM, HKDF-SHA512, and SHA-512 without adding any new C crypto toolchain.
