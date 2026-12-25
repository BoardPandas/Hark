---
description: Rust + native-desktop conventions and verified gotchas for Hark
paths:
  - "crates/**"
  - "**/*.rs"
---

# Rust / Desktop Rules (Hark)

Loads whenever Rust source is touched. Full context: root `CLAUDE.md`, [`tasks/plan-repo.md`](../../tasks/plan-repo.md), and `.claude/agent-memory/explorer/hark_cloud_stt_providers.md` + `hark_cloud_stt_rust_stack.md`.

## Threading (non-negotiable)

- **All UI on the main thread** (macOS requirement): main thread owns the tray + egui event loop; the dictation pipeline runs on worker threads only. Communicate via channels; never block the UI thread on pipeline work or vice versa.
- **Latency is the product.** One long-lived `reqwest::blocking::Client` per process (keep-alive + TLS resumption); never build a client per press. One POST per utterance; at most one retry, on timeout only. History/stats DB writes happen after injection, off the hot path.

## Verified stack gotchas (as of 2026-07-15, re-verify before relying on them)

- **Cloud STT is the primary path.** `SttProvider` trait over batch adapters: OpenAI-compatible multipart `/audio/transcriptions` (Whisper-family models and any gateway cloning the contract), OpenAI `gpt-transcribe` on the same endpoint with a `keywords[]` contract, and Deepgram `/v1/listen` (nova-3, `Token` auth, raw `audio/wav` body, `keyterm` biasing). `LiveStt` adds two streaming WebSocket adapters: Gemini Live (16 kHz) and OpenAI live (`gpt-live-transcribe`, reached by `[provider] kind = "openai"` + `live = true`, 24 kHz only). Groq was removed in schema 7; saved Groq configs migrate to `openai-compatible`.
- **On-device STT also exists, and ships on by default.** `hark-local-stt` wraps sherpa-onnx (Parakeet) behind its `engine` feature, which `hark-app`'s default `local-engine` feature turns on — so a stock `cargo build`/`clippy`/`test` **does** compile the ONNX runtime path. It is opt-in at runtime (`[local_stt] mode` = Off/Backup/Primary), never on the cloud hot path unless selected, and decoding is always `greedy_search` (see `crates/hark-local-stt/src/engine.rs`). Do not write code, comments or docs that assert Hark has no local model.
- **Transport:** `reqwest` 0.13 `blocking` + `rustls` on the pipeline worker thread, every client built with `tls_certs_only(static_trust_roots())` (Mozilla roots from `webpki-root-certs`, no OS store; reqwest 0.13.2+ removed the `webpki-roots` feature and requesting it silently pins 0.13.1); no global tokio runtime. The live adapters' `tokio-tungstenite` TLS stays on `rustls-tls-webpki-roots`, never the OS store. `ureq` multipart is unstable (as of 3.3.0); the `deepgram` crate is pre-1.0 and drags in full tokio.
- **Provider quirks:** Deepgram `keyterm` needs nova-3+ (weighted `keywords` is nova-2 legacy; mutually exclusive). Whisper-family biasing goes through `prompt` (224-token cap). OpenAI live (CP0, 2026-10-29): `session.update` rejects any rate but 24 kHz and rejects the whole update over one keyword containing `<`, `>` or a line break (hence `sanitize_keywords`); a commit needs ≥ 100 ms buffered; a bad key passes the handshake and arrives as an `error` event, and its message quotes a masked `sk-…` key (never read `message`; scrub every error).
- **Never log API keys or raw audio**; error messages must not echo the Authorization header or request bodies.
- **Push-to-talk:** use native low-level hooks (**CGEventTap** on macOS, **`WH_KEYBOARD_LL`** on Windows) for reliable key-down/up edges on a held key. The `global-hotkey` crate is not reliable for held-key press/release semantics.

## LL-G Rust gotchas (HIGH severity)

- **Console-window flashing** (`kb/rust/gui-subsystem-console-child-window.md`): a `windows_subsystem="windows"` tray binary has no console, so every console child process (signing tools, `taskkill`, launch-at-login setup) pops a visible console window that steals focus. Set `CREATE_NO_WINDOW` (0x0800_0000) via `CommandExt::creation_flags` on Windows.
- **Blocking IO on an async executor** (`kb/rust/blocking-io-on-tokio.md`): live in two adapters. Gemini Live and OpenAI live each own a private `current_thread` runtime, entered only through `block_on` from the pipeline worker; all other HTTP is `reqwest::blocking` on worker threads. Keep each runtime scoped to its adapter, and keep blocking IO and CPU work (OpenAI's 16→24 kHz replay upsample runs before `block_on`) off it.

## General

- `Result` + `?` everywhere; never swallow errors. Validate at boundaries: mic samples, STT provider responses, cleanup responses, TOML/DB I/O.
- Secrets (provider API keys) live only in the OS keychain via `keyring`; never in `config.toml`, never logged.
- `cargo fmt` + `cargo clippy --all-targets -- -D warnings` clean before done.
- **`rustup update stable` first, or a clean local clippy proves nothing.** CI pins the *action* by SHA but installs whatever stable is current, so a local toolchain even a few weeks behind silently lacks that release's new lints. This has already shipped a red build once (0.35.5: `clippy::manual_as_chunks` fired on 1.98.0 and not on 1.97.0). The `rust-version = "1.100"` floor is the MSRV, not the version to develop on.
- Past ~500 lines, look for a seam worth splitting on — it is a smell, not a cap. Lookup tables (`hark-hotkey/src/keycode.rs`, `known.rs`) are exempt, and no file should ever be compressed just to get under the number.

## Waiting on slow commands

Agents here spent 43% to 67% of their time waiting on tools (measured 2026-11-09 to 2026-12-24). Most of the avoidable part was one habit: running something slow in the foreground.

- **Run anything over about 20 seconds in the background** (`run_in_background: true` in Claude Code): cargo builds and tests, big downloads, long scripts. Keep working; you are told when it ends, so do not `sleep` for it.
- **Never send a quick read after a slow command in the same message.** It waits for the slow one: 61 of 65 did, for 7,010 seconds in total. Start the slow one in the background first.
- **Never watch CI in the foreground.** Two `gh run watch` calls blocked one session for 872 seconds. Use `watch_pull_request` for a PR if you have it; otherwise watch in the background.

## Build output

- **In a fresh worktree or scratch copy, run `bash scripts/seed-target.sh` before the first `cargo` command.** It reflinks the ~500 compiled dependencies from another checkout for about one CPU second, so only Hark's crates compile. A session that starts in a worktree gets it from a `SessionStart` hook; a subagent's worktree does not.
- After a `Cargo.lock` change passes its checks, `bash scripts/seed-target.sh --save` refreshes the copy that outlives the worktree.
- **Never point two checkouts at one `CARGO_TARGET_DIR`.** Workspace crates hash the same in both, so Cargo treats the other checkout's build as fresh and tests its code, not yours (reproduced on Cargo 1.100).

## Build cost

A dozen agent sessions can be building on the same machine, so spend as little of it as the change needs.

- **Never put a cargo target directory under `/tmp`, including the session scratchpad.** `/tmp` is tmpfs here: it is RAM, with a quota shared by every session, and one debug target is gigabytes. Several scratch builds filled it on 2026-12-24 and commands failed with "No space left on device" in nine agent sessions, some of which were not building anything. Leave `target/` in the checkout, or put a scratch copy under `~/.cache/`.
- **While iterating, build the crate you changed** (`cargo test -p hark-store`). Run the workspace gates once, when the change is finished.
- **The workspace test gate is `cargo test --workspace --lib --bins --tests`.** Without those flags Cargo also links the ten example programs and starts rustdoc once per library crate, and the workspace has no doctests. Clippy's `--all-targets` still compiles the examples. If you add a doctest, run `cargo test --doc -p <crate>` too.
