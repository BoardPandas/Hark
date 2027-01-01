# Generation Metadata

## Editing selected text by voice (0.79.0, 2026-12-31)

- Reviewed over the suggested terms change: `crates/hark-inject/src/{clipboard,clipboard_arboard,keys,lib,selection,uinput_linux}.rs`, `crates/hark-hotkey/src/{capture,hook_linux,hook_win,shortcuts}.rs`, `crates/hark-hotkey/src/edges/chord.rs`, `crates/hark-config/src/{hotkey,lib}.rs`, `crates/hark-voice/src/{edit,json_list,lib}.rs`, `crates/hark-pipeline/src/{events,foreground,input,lib,plan,worker}.rs`, `crates/hark-pipeline/src/worker/{edit,hear}.rs` and `crates/hark-app/src/pipeline.rs` with its overlay, tray, footer, Home and shortcut settings.
- Updated `OVERVIEW.md`, `GETTING_STARTED.md`, `GLOSSARY.md`, `core/ARCHITECTURE.md`, `core/CONFIGURATION.md`, `features/AUDIO_CAPTURE.md`, `features/DESKTOP_UI.md`, `features/TEXT_INJECTION.md` and `features/VOICE_CLEANUP.md`. Moved line citations with the source; those into code that left `worker.rs` now point at `worker/hear.rs`. The global baseline remains `784272c`.

## Suggested Spellbook terms (0.78.0, 2026-12-31)

- Reviewed over the hands-free change: `crates/hark-store/src/{crypto,lib,suggestions}.rs`, migration 010 and its tests, `crates/hark-spellbook/src/{known,lib,route}.rs`, `crates/hark-voice/src/{json_list,lib,misheard,speaker_names}.rs`, `crates/hark-config/src/history.rs`, `crates/hark-pipeline/src/{lib,plan}.rs`, `crates/hark-pipeline/src/meeting/{finish,notes_refresh,speakers}.rs` and `crates/hark-app/src/{app,storage/{mod,suggestions},ui/{home,pages,settings/{onboarding,preferences},spellbook/*}}.rs`.
- Updated `OVERVIEW.md`, `GETTING_STARTED.md`, `GLOSSARY.md`, `core/ARCHITECTURE.md`, `core/CONFIGURATION.md`, `core/DATA_STORAGE.md`, `features/DESKTOP_UI.md`, `features/MEETINGS.md`, `features/SPELLBOOK.md` and `features/VOICE_CLEANUP.md`. Moved line citations with the source. The global baseline remains `784272c`.

## Hands-free dictation (0.77.0, 2026-12-31)

- Reviewed over the voice per app change: `crates/hark-hotkey/src/{hook_linux,hook_mac,hook_win,lib,shortcuts}.rs`, `crates/hark-config/src/hotkey.rs`, `crates/hark-pipeline/src/{events,hands_free,input,lib,worker}.rs` and `crates/hark-app/src/{app,pipeline}.rs` with its overlay, tray, footer, Home and shortcut settings.
- Updated `OVERVIEW.md`, `GETTING_STARTED.md`, `GLOSSARY.md`, `core/ARCHITECTURE.md`, `core/CONFIGURATION.md`, `features/AUDIO_CAPTURE.md` and `features/DESKTOP_UI.md`. Moved line citations with the source. The global baseline remains `784272c`.

## Voice per app (0.76.0, 2026-12-31)

- Reviewed over the recovery key change: `crates/hark-config/src/{lib,voice}.rs`, `crates/hark-pipeline/src/{foreground,lib,plan,tests,worker}.rs`, `crates/hark-pipeline/src/worker/{held,held_tests,prewarm_tests,record,recovery_tests,shape}.rs` and `crates/hark-app/src/ui/{footer.rs,settings/{app_voices,cleanup,form,mod,sections}.rs}`.
- Updated `OVERVIEW.md`, `GETTING_STARTED.md`, `GLOSSARY.md`, `core/ARCHITECTURE.md`, `core/CONFIGURATION.md`, `core/DATA_STORAGE.md`, `features/DESKTOP_UI.md`, `features/INVOCATIONS.md`, `features/SPELLBOOK.md` and `features/VOICE_CLEANUP.md`. Moved line citations with the source. The global baseline remains `784272c`.

## Recovery key (0.75.0, 2026-12-31)

- Reviewed over `08c2560`: `crates/hark-store/src/{crypto,lib,unlock}.rs`, `crates/hark-keychain/src/lib.rs`, `crates/hark-app/src/{app,pipeline}.rs`, `crates/hark-app/src/storage/{access,mod}.rs`, `crates/hark-app/src/ui/settings/{mod,recovery_key,sections}.rs`, `crates/hark-app/src/ui/meetings/{mod,share}.rs`, `crates/hark-app/src/ui/meetings/share/files.rs` and `crates/hark-pipeline/src/meeting/rerun.rs`.
- Updated `core/ARCHITECTURE.md`, `core/CONFIGURATION.md`, `core/DATA_STORAGE.md`, `features/DESKTOP_UI.md`, `features/MEETINGS.md` and `operations/RELEASE_AND_PACKAGING.md`. Moved line citations with the source. The global baseline remains `784272c`.

## Live session test peers (0.74.73, 2026-12-31)

- Reviewed over `55ffa95`: `crates/hark-stt/src/gemini_live/session_tests.rs` and `crates/hark-stt/src/openai_live/session/tests.rs`.
- Updated line citations in `features/TRANSCRIPTION.md`. The global baseline remains `784272c`.

## x11rb 0.14 in text injection (0.74.72, 2026-12-31)

- Reviewed over `1ae91c5`: `crates/hark-inject/Cargo.toml`.
- Updated `features/TEXT_INJECTION.md`. The global baseline remains `784272c`.

## Remaining audit reports (0.74.68, 2026-12-25)

- Reviewed changes over `6a0c856` across all 17 mapped pages. Updated source mappings for the new tests, native helpers, recording protection and storage receipts. The global baseline remains `784272c`.

## Live transcript measured rows (0.74.67, 2026-12-25)

- Reviewed over `a4793bd`: `crates/hark-app/src/ui/meetings/{mod,transcript,rows,live}.rs` and `crates/hark-app/src/ui/meetings/live/tests.rs`.
- Updated `features/MEETINGS.md`. The global baseline remains `784272c`.

## Off-UI-thread search (0.74.66, 2026-12-25)

- Reviewed over `efde04f`: `crates/hark-store/src/{lib,meetings,search}.rs`, `crates/hark-store/tests/search.rs`, `crates/hark-app/src/storage/{mod,search,search_tests}.rs`, `crates/hark-app/src/ui/{mod,live_search}.rs`, `crates/hark-app/src/ui/history/{mod,search_tests}.rs`, and `crates/hark-app/src/ui/meetings/{mod,search_tests}.rs`.
- Updated `core/ARCHITECTURE.md`, `core/DATA_STORAGE.md`, `features/DESKTOP_UI.md`, and `features/MEETINGS.md`. The global baseline remains `784272c`.

## Invocations skip warnings per frame (0.74.65, 2026-12-25)

- Reviewed over `38bae31`: `crates/hark-app/src/ui/invocations/mod.rs`, `crates/hark-app/src/ui/invocations/book.rs`, and `crates/hark-app/src/ui/invocations/skip.rs`.
- Updated `features/INVOCATIONS.md`. The global baseline remains `784272c`.

## Audit remediation (0.74.64, 2026-12-25)

- Reviewed the working tree over `c4bc5be` and updated 17 mapped pages. The global baseline remains `784272c`.
- Added source mappings for Linux hotplug and autostart, model download helpers and workflow tests. Checked dictation, meeting recovery, provider settings, desktop behavior and release documentation against the corresponding code and tests.

## Linux hotkey rescan tracking (0.74.63, 2026-12-25)

- Reviewed over `e060ad5`: `crates/hark-hotkey/Cargo.toml`, `crates/hark-hotkey/CLAUDE.md`, `crates/hark-hotkey/src/evdev_nodes.rs`, `crates/hark-hotkey/src/evdev_nodes_tests.rs`, `crates/hark-hotkey/src/hook_linux.rs`, and `crates/hark-hotkey/src/lib.rs`.
- Updated `features/AUDIO_CAPTURE.md`. The global baseline remains `784272c`.

## Startup plaintext scan indexes (0.74.62, 2026-12-25)

- Reviewed over `06f61dd`: `crates/hark-store/Cargo.toml`, `crates/hark-store/src/crypto.rs`, and `crates/hark-store/tests/encryption.rs`.
- Updated `core/DATA_STORAGE.md`. The global baseline remains `784272c`.

## Buffered WAV exports (0.74.61, 2026-12-25)

- Reviewed over `b96459c`: `crates/hark-audio/src/mp3.rs`, `crates/hark-audio/src/mp3/excerpt.rs`, `crates/hark-audio/src/mp3/tests.rs`, and `crates/hark-audio/tests/wav_export_io.rs`.
- Updated `features/AUDIO_CAPTURE.md` and `features/MEETINGS.md`. The global baseline remains `784272c`.

## Release action update (0.74.60, 2026-12-25)

- Reviewed over `8a39ca5`: `.github/workflows/release.yml` pinning `softprops/action-gh-release` v3.1.0.
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Local data protection and cleanup (0.74.59, 2026-12-25)

- Reviewed the working tree over `c474b9b` and updated 17 mapped pages. The global baseline remains `784272c`.
- Updated the source map for keyboard input and clipboard handling. Revised the recording, recovery, settings and injection descriptions against the implementations and regression tests.

## Optional faster build machines (0.74.58, 2026-12-24)

- Reviewed over `eafed92`: the `runs-on` expressions in `ci.yml` and `release.yml`, the Ubuntu version check in `linux-build`, and `RELEASING.md`.
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## CI skips Rust jobs when no Rust changed (0.74.57, 2026-12-24)

- Reviewed over `5234cf6`: the `changes` job in `ci.yml` and `scripts/ci-rust-changed.mjs`. `_toc.yaml` maps the script.
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Windows clippy in its own job (0.74.56, 2026-12-24)

- Reviewed over `ee48f11`: the new `windows-clippy` jobs in `ci.yml` and `release.yml`, and the release gate that needs them.
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Prebuilt cargo tools in CI (0.74.55, 2026-12-24)

- Reviewed over `bc14bba`: `taiki-e/install-action` in `ci.yml`'s `audit`, `deny` and `coverage` jobs.
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Cached sherpa-onnx libraries (0.74.54, 2026-12-24)

- Reviewed over `d0172a3`: the `sherpa-onnx` cache steps in `ci.yml` (`coverage`, `rust`) and the restore steps in `release.yml` (`windows-check`, `linux-check`, `macos-check`).
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Cached Ubuntu packages in CI (0.74.53, 2026-12-24)

- Reviewed over `ef8a1b5`: the new `.github/actions/linux-packages` action and the two `ci.yml` jobs that use it. `_toc.yaml` maps the action.
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Dev profile debug info (0.74.52, 2026-12-24)

- Reviewed the working tree over `accdc74`: `[profile.dev]` and `"*" = { debug = false }` in `[profile.dev.package]` in the root `Cargo.toml`.
- Updated `OVERVIEW.md`, `GETTING_STARTED.md` and `operations/RELEASE_AND_PACKAGING.md`, the pages mapped to `Cargo.toml`. The global baseline remains `784272c`.

## No debug info in CI test builds (0.74.51, 2026-12-24)

- Reviewed over `fa6b570`: `CARGO_PROFILE_DEV_DEBUG` in `ci.yml` and `release.yml`.
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Workspace test command (0.74.50, 2026-12-24)

- Reviewed the working tree over `cd979e6`: the test gate in `AGENTS.md` and `.claude/rules/tests.md`, and the new "Build cost" section in `.claude/rules/rust.md`.
- Updated `OVERVIEW.md`, the page mapped to `AGENTS.md`. The global baseline remains `784272c`.

## Workspace build documentation (0.74.47, 2026-12-24)

- Refreshed Overview and Getting Started against the manifests in `b74870f`. Documented the shared app version and which dependencies the test profile optimizes. The global baseline remains `784272c`.

## Test purge and CI (0.74.46, 2026-12-24)

- Reviewed the test and CI changes against `277ecbc`. Removed 59 tests and trimmed or merged 44, and made the streaming drain tests independent of the timer driver.
- Updated Release and Packaging for parallel checks and cache writes on `main`. The feature pages flag regression tests to keep. The global baseline remains `784272c`.

## Settings microphone meter in the tray (0.74.42, 2026-12-24)

- Reviewed the working tree over `b6216d7` for the Settings meter and root close-to-tray visibility. Mapped both source files to the Desktop UI Settings section and documented the 50 ms refresh, pause on hide, and resume behavior. The global baseline remains `784272c`.

## Hidden window repaints (0.74.41, 2026-12-24)

- Reviewed the working tree over `4d2721d`. Updated the overlay and idle repaint behavior in the architecture, configuration, storage, desktop and meetings pages. The global baseline remains `784272c`.

## Gemini dictation HTTP warm-up (0.74.40, 2026-12-24)

- Reviewed the working tree over `67d1389`. Updated the architecture, glossary and feature pages for the startup rule that follows the finished-clip and cleanup routes. The global baseline remains `784272c`.

## Meeting notes presence in summaries (0.74.39, 2026-12-24)

- Reviewed the working tree over `ee38eca` and the four summary projections in `crates/hark-store/src/meetings.rs`.
- Updated the mapped pages `core/DATA_STORAGE.md` and `features/MEETINGS.md`. The global baseline remains `784272c`.

## Linux tray shutdown (0.74.38, 2026-12-24)

- Reviewed the working tree over `29a3084`. Documented the tray shutdown order in `features/DESKTOP_UI.md`. The global baseline remains `784272c`.

## Dictation connection warm-up (0.74.37, 2026-12-24)

- Reviewed the working tree over `1690b70`. Updated the architecture and feature pages for non-blocking warm-up and shared connection pooling in Backup mode. The global baseline remains `784272c`.

## Dictation cache refresh during meetings (0.74.36, 2026-12-24)

- Reviewed the working tree over `6194829` and updated the affected sections in `core/DATA_STORAGE.md`, `core/ARCHITECTURE.md`, `features/DESKTOP_UI.md`, and `operations/RELEASE_AND_PACKAGING.md`.
- The global baseline remains `784272c`.

## Prepared inserts for meeting transcript replacement (0.74.32, 2026-12-24)

- Reviewed `hark-store/src/meetings.rs` over `6e85e51` for statement scope, empty replacements and transaction order.
- Updated `core/DATA_STORAGE.md` and `features/MEETINGS.md`. The global baseline remains `784272c`.

## Model download stalls (0.74.26, 2026-12-24)

- Reviewed the working tree over `ff3f72f`. Updated `features/ON_DEVICE_STT.md` for stalled downloads, cancellation and resume. The global baseline remains `784272c`.

## Silent windows skipped in the Gemini final pass (0.74.23, 2026-12-24)

- Reviewed the working tree over `720cb6b`: `gemini_final.rs` and `silence.rs` in `hark-pipeline/src/meeting`.
- Updated the Gemini Files section of `features/MEETINGS.md`. The global baseline remains `784272c`.

## Deepgram meeting price with Spellbook terms (0.74.14, 2026-12-24)

- Reviewed the working tree over `720cb6b`: the price text in `settings/meetings.rs`, `hark-config/src/meeting.rs` and `config/default-config.toml`. No behavior changed and no line citation moved.
- Updated `features/MEETINGS.md`, `core/CONFIGURATION.md` and `GETTING_STARTED.md`. The global baseline remains `784272c`.

## Rust 1.101 Clippy fix (0.74.13, 2026-12-24)

- Reviewed the working tree over `720cb6b`: `estimated_wpm` in `hark-store/src/insights/types.rs` uses `then_some` instead of `then`. No behavior changed and no line citation moved.
- Updated `core/DATA_STORAGE.md`, which maps that file. The global baseline remains `784272c`.

## Spellbook over-correction and the retired OpenAI cleanup model (0.74.10, 2026-12-23)

- Reviewed the working tree over `4fcf2fd`: `hark-spellbook` (new `known.rs` and `data/english_words.txt`, guard in `lib.rs`), `present_terms` in `hark-voice`, and the OpenAI cleanup preset in `hark-config`.
- Updated `features/SPELLBOOK.md`, `features/VOICE_CLEANUP.md`, `features/INVOCATIONS.md`, `features/MEETINGS.md`, `core/ARCHITECTURE.md`, `core/CONFIGURATION.md` and `operations/RELEASE_AND_PACKAGING.md`, and re-pointed line citations into the changed files wherever they appear. `_toc.yaml` maps `known.rs`. The global baseline remains `784272c`.

## Inno Setup 7 and tray-icon 0.29 (0.74.9, 2026-12-23)

- Reviewed the working tree over `fec77c4`: `installer/hark.iss`, the Windows signing job in `release.yml`, two stale version comments in `ci.yml`, `RELEASING.md`, and `tray-icon` 0.28.0 → 0.29.0 and `quick-xml` 0.42.0 → 0.43.0 in `crates/hark-app/Cargo.toml`.
- Updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Windows backup routing (0.74.8, 2026-12-21)

- Reviewed Windows CI and release routing over `1e6563f` and updated `operations/RELEASE_AND_PACKAGING.md`. The global baseline remains `784272c`.

## Windows and Linux runner routing (0.74.7, 2026-12-19)

- Reviewed the CI matrix and Windows release jobs over `3129200`.
- Updated `operations/RELEASE_AND_PACKAGING.md` with the Windows runner accounts, fork handling and Linux CI retry policy. The global baseline remains `784272c`.

## macOS runner routing (0.74.6, 2026-12-19)

- Reviewed the CI matrix and all three macOS release jobs over `ac81b4a`.
- Updated `operations/RELEASE_AND_PACKAGING.md` to document the self-hosted runner labels, isolated builds and queue behavior. The global baseline remains `784272c`.

## Claude Code config un-hobbling — 2026-12-12 (0.74.5)

- **Source reviewed:** the working tree over `f844eef` (`0.74.4`): `CLAUDE.md` (subagent, comment, context-management, and RULE 0/1 wording; no line numbers shifted, so every `CLAUDE.md:N` citation still holds), `AGENTS.md` unchanged.
- **Scope:** `OVERVIEW.md`, `GETTING_STARTED.md`, and `GLOSSARY.md`, which map `CLAUDE.md`: each now says that subagent descriptions state when delegating is worth it, with a citation to `CLAUDE.md:69` where the guidance lives. `CHANGELOG.md` (`0.74.5`). AUTOGEN markers are preserved.
- **Validation:** `npm run check:claude` and `npm run check:docs` pass. Rust sources are untouched, so no cargo checks apply.
- **Baseline policy:** global baseline `784272c` remains unchanged.

## Default Gemini Live model upgrade to gemini-transcribe-live-1 — 2026-12-10 (0.74.4)

- **Source reviewed:** the working tree over `8b57169` (`0.74.3`): `crates/hark-config/src/provider.rs` (`ProviderKind::Gemini` default changed from `gemini-3.5-transcribe-live` to `gemini-transcribe-live-1`), `crates/hark-stt/src/gemini_live.rs` + `tests.rs`, `crates/hark-stt/examples/gemini_live_probe.rs`, `crates/hark-pipeline/src/tests.rs`, `config/default-config.toml`, and `CLAUDE.md`. Global baseline `784272c` is unchanged.
- **Scope:** Updated all 9 mapped pages touched by the changed sources (`OVERVIEW.md`, `GETTING_STARTED.md`, `GLOSSARY.md`, `core/ARCHITECTURE.md`, `core/CONFIGURATION.md`, `features/TRANSCRIPTION.md`, `features/SPELLBOOK.md`, `features/INVOCATIONS.md`, `features/VOICE_CLEANUP.md`) and `CHANGELOG.md` (`0.74.4`). AUTOGEN markers are preserved and zero source line-number shifts occurred.
- **Validation:** `npm run check:claude`, `npm run check:docs` (17 mapped pages checked against `784272c`, 0 drift), `cargo fmt --all -- --check`, `cargo clippy --ignore-rust-version --workspace --all-targets -- -D warnings`, and Windows workspace tests (`--workspace --exclude hark-app --exclude hark-local-stt`, plus `-p hark-app --no-default-features` and `-p hark-local-stt --no-default-features` on `rustc 1.99.1`) all pass. Live Gemini API `gemini_live_probe` validation (including `SMART` mode) and Linux/macOS CI runs remain pending.

## Stray plaintext self-healing and schema-downgrade guard — 2026-12-10 (0.74.3)

- **Source reviewed:** the working tree over `811035a` (`0.74.2`) prepared as `0.74.3`: `crates/hark-store/src/crypto.rs` (`has_unencrypted_rows` + `encrypt_unencrypted_rows` called from `ensure_encrypted` after `key_verify` sentinel verification and before `rotate_all_rows`, followed by `purge_freelist`), `crates/hark-store/src/lib.rs` (`StoreError::UnsupportedSchemaVersion` guard when `PRAGMA user_version > MIGRATIONS.len()`), and four new integration tests in `crates/hark-store/tests/encryption.rs`. Global baseline `784272c` is unchanged.
- **Scope:** Data Storage (`Schema` section: downgrade guard and `009_encrypted_storage.sql` self-healing behavior) and `CHANGELOG.md` (`0.74.3`). AUTOGEN markers are preserved.
- **Validation:** `npm run check:claude`, `npm run check:docs`, `cargo fmt --all -- --check`, strict all-targets Clippy on Linux and `x86_64-pc-windows-gnu`, and `cargo test --workspace` on Linux (Rust 1.100.1). Native Windows execution on Dolor remains pending release/build deployment.

## Cancel and abandoned-hold cycle-finish ordering fix — 2026-12-10 (0.74.2)

- **Source reviewed:** the working tree over `98ae8d7` (`0.74.1`) prepared as `0.74.2`: `crates/hark-pipeline/src/worker.rs` now clears `worker.recording`, drops any live session, and calls `worker.control.finish_cycle()` *before* emitting `PipelineEvent::Cancelled` or `FailStage::Abandoned`, closing the race caught by `worker_reopens_admission_after_a_gated_hold` under CI `llvm-cov`. Global baseline `784272c` is unchanged.
- **Scope:** Architecture (cycle-reopen ordering note + shifted `worker.rs` citation), Voice Cleanup and Invocations (shifted `worker.rs` citations), and `CHANGELOG.md` (`0.74.2`). AUTOGEN markers are preserved.
- **Validation:** `npm run check:claude`, `npm run check:docs`, `cargo fmt --all -- --check`, `cargo clippy --ignore-rust-version --workspace --all-targets -- -D warnings`, and `hark-pipeline` tests (including repeated runs of `worker_reopens_admission_after_a_gated_hold`) pass locally on Windows (`rustc 1.99.1`).

## Cross-platform strict Clippy fixes for 0.74.1 — 2026-12-10 (0.74.1)

- **Source reviewed:** the working tree over `3ccf9b5` (`0.74.0`) prepared as `0.74.1`: platform-gated `dead_code` annotations on `BackendError::Occupied` (macOS) and `SnapshotOutcome::Uncapturable` (Linux) in `crates/hark-inject/src/clipboard.rs`, and boxing `ShortcutTracker` inside Linux `Mode::Shortcuts` in `crates/hark-hotkey/src/hook_linux.rs` to satisfy `clippy::large_enum_variant`. Global baseline `784272c` is unchanged.
- **Scope:** Audio Capture (Windows and Linux hooks both box `ShortcutTracker`), Text Injection (`BackendError::Occupied` platform note), and `CHANGELOG.md` (`0.74.1`). AUTOGEN markers are preserved.
- **Validation:** `npm run check:claude`, `npm run check:docs`, `cargo fmt --all -- --check`, `cargo clippy --ignore-rust-version --workspace --all-targets -- -D warnings`, and `hark-inject` / `hark-hotkey` tests pass locally on Windows (`rustc 1.99.1`); Linux and macOS checks run on the `v0.74.1` CI workflow.

## Full-fidelity clipboard preservation and paste-last shortcut — 2026-12-10 (0.74.0)

- **Source reviewed:** the working tree over `33ea64f` (`0.73.1`) prepared as `0.74.0`: native multi-format clipboard snapshot/restore in `crates/hark-inject/src/{clipboard,clipboard_win,clipboard_mac,clipboard_arboard}.rs` (Win32 `EnumClipboardFormats` / `CanIncludeInClipboardHistory = 0` on restore while keeping dictated pastes in `Win+V`, macOS `NSPasteboard` + `org.nspasteboard.TransientType`, Linux `arboard` + `exclude_from_history`, 64 MiB cap, `Uncapturable` fallback, post-`CloseClipboard` sequence check with plain-text read-back confirmation); configurable paste-last-dictation chord (`[hotkey] paste_last_key`, default `ptt_key + V`, `PttEvent::Cancel`, `ShortcutEvent::PasteLast`, Windows trigger suppression for `LCtrl+LWin+V`, release-to-fire) in `hark-hotkey`, `hark-config`, `hark-pipeline`, and `hark-app` (Settings → Audio & shortcut editor, startup History seeding, History-clear reset). Global baseline `784272c` is unchanged.
- **Scope:** `_toc.yaml` maps `crates/hark-inject/src/{clipboard_win,clipboard_mac,clipboard_arboard}.rs` to `TEXT_INJECTION.md`. Updated all 11 mapped pages touched by changed sources (`TEXT_INJECTION.md`, `CONFIGURATION.md`, `AUDIO_CAPTURE.md`, `ARCHITECTURE.md`, `DESKTOP_UI.md`, `GETTING_STARTED.md`, `DATA_STORAGE.md`, `SPELLBOOK.md`, `INVOCATIONS.md`, `VOICE_CLEANUP.md`, `GLOSSARY.md`), `crates/hark-inject/CLAUDE.md`, `config/default-config.toml`, and `CHANGELOG.md` (`0.74.0`). AUTOGEN markers are preserved.
- **Validation:** `npm run check:claude`, `npm run check:docs`, `cargo fmt --all -- --check`, `cargo deny check licenses bans sources`, `cargo clippy --ignore-rust-version --workspace --all-targets -- -D warnings` (plus `-p hark-app --no-default-features`), and Windows-GNU workspace tests (`--ignore-rust-version`; `--no-default-features` on `hark-app` and `hark-local-stt`) pass locally on Windows (`rustc 1.99.1`), plus live Windows verification of dictation + clipboard restore (`Ctrl+V` / `Win+V`) and paste-last shortcut. macOS `NSPasteboard` and Linux X11/Wayland builds/tests run in CI on the `v0.74.0` tag.

## Dependency and CI pin refresh — 2026-12-10 (0.73.1)

- **Source reviewed:** the working tree over `e61aee7` (`0.73.0`): `tray-icon` 0.26.1 → 0.28.0 + `gtk` 0.18.2 → 0.19.0 (`glib` 0.22.11, `libappindicator` 0.10.0, `muda` 0.22.2; retires `RUSTSEC-2024-0429` in `.cargo/audit.toml` and removes `proc-macro-error` / `syn` 1.x / `winapi` 0.3), `rusqlite` 0.43.0 → 0.44.0 (`libsqlite3-sys` 0.41.0, bundled SQLite 3.55.0), `aec3` `=0.4.0` → `=0.5.0` (identical LICENSE/PATENT text), `cc` 1.13.0, `serde` 1.0.230 (replacing yanked 1.0.229), `jiff` 1.1.1, `env_logger` 0.11.13, `sherpa-onnx` 2.0.4, `rphonetic` 4.0.3, standalone `tools/meeting-aec-bakeoff` lockfile (`serde_json` 1.0.151 → 1.0.157, `serde` 1.0.230, `aec3` 0.5.0), `.github/dependabot.yml` (`tray-gtk` group), `cargo-deny` 0.20.2 → 0.22.3 in `ci.yml`, `dtolnay/rust-toolchain` SHA (`e3de266d`, 2026-12-10), and `archlinux:base-devel` digest (`sha256:4ae23828...`, 2026-12-07) in `release.yml`. Global baseline `784272c` is unchanged.
- **Scope:** Data Storage (`rusqlite` 0.44.0 / `libsqlite3-sys` 0.41.0 / SQLite 3.55.0), Release and Packaging (`cargo-deny` 0.22.3, `aec3 0.5.0`, `tray-gtk` group), Audio Capture & Meetings (`aec3 = 0.5.0`), Updates and Autostart (cross-platform `verify_release` macOS `Path` import fix), `THIRD_PARTY_NOTICES.md` (`aec3 0.5.0`), and `CHANGELOG.md` (`0.73.1`). AUTOGEN markers are preserved.
- **Validation:** `npm run check:claude`, `npm run check:docs`, `cargo fmt --all -- --check`, `cargo deny check licenses bans sources`, `cargo audit` (root + bakeoff: 0 vulnerabilities, 0 yanked warnings), `cargo outdated` (all up to date), strict all-targets Clippy on Linux and `x86_64-pc-windows-gnu`, bakeoff `--features rust-aec3` build/tests, and `cargo test --workspace` all pass on Linux (Rust 1.100.1). macOS was not built here; native Windows and desktop GTK 3 tray runtime were not run here.

## Full-stack post-quantum encryption upgrade — 2026-12-10 (0.73.0)

- **Source reviewed:** the working tree over `25d5668` (`0.72.0`) prepared as `0.73.0`: new workspace crate `crates/hark-crypto` (hybrid PQ TLS 1.3 via `aws-lc-rs` / `rustls` + static Mozilla roots, 256-bit AES-256-GCM field AEAD with HKDF-SHA512 per-value subkeys, seekable/crash-recoverable `HARKENC1` chunked stream encryption, FIPS 204 ML-DSA-87 sign/verify + `hark-pq-sign` CLI), `hark-stt` HTTP & shared WebSocket `connect_ws` PQ TLS wiring, `hark-app` startup `install_default_provider()` and fail-closed `open_storage()`, `hark-keychain` `storage-master-key` (`HARK_STORAGE_KEY` / `HARK_STORAGE_LEGACY_KEYS`), `hark-store` migration `009_encrypted_storage.sql` + AES-256-GCM at-rest encryption + FTS5/legacy `meeting_speakers` removal + `VACUUM` + `PRAGMA secure_delete = ON` + in-memory decrypted search, `hark-audio` / `hark-pipeline` / `hark-app` `HARKENC1` encrypted meeting WAV spools and stereo MP3 archives (respecting `hark-audio`'s `mp3` feature) + startup migration + plaintext Share exports, `hark-local-stt` immutable Hugging Face commit pin `2bda32ec70b097a55adaa07d9a7173915b43cc78` + mandatory SHA-512 verification across all four `PARAKEET_V3_INT8` files, and `hark-update` + `.github/workflows/release.yml` + `.github/RELEASING.md` + `keys/release-mldsa87.pub` detached ML-DSA-87 release verification with production release key `025984fe5adee634` provisioned in Doppler (`hark/prd`) and GitHub Actions (`HARK_MLDSA87_SIGNING_KEY`). Global baseline `784272c` is unchanged.
- **Scope:** `_toc.yaml` maps `crates/hark-crypto/**`, `keys/release-mldsa87.pub`, `crates/hark-store/{migrations/009_encrypted_storage.sql,src/crypto.rs,tests/encryption.rs}`, `crates/hark-audio/tests/encrypted_audio.rs`, and `crates/hark-update/src/pq.rs`. Updated all 13 flagged mapped pages (`OVERVIEW.md`, `GETTING_STARTED.md`, `GLOSSARY.md`, `core/ARCHITECTURE.md`, `core/CONFIGURATION.md`, `core/DATA_STORAGE.md`, `features/AUDIO_CAPTURE.md`, `features/TRANSCRIPTION.md`, `features/ON_DEVICE_STT.md`, `features/VOICE_CLEANUP.md`, `features/UPDATES_AND_AUTOSTART.md`, `features/MEETINGS.md`, `operations/RELEASE_AND_PACKAGING.md`) plus `README.md`, `AGENTS.md`, `CLAUDE.md`, and `CHANGELOG.md` (`0.73.0`). All 96 AUTOGEN marker pairs and 1,785 relative links verified with 0 errors.
- **Validation:** `npm run check:claude`, `npm run check:docs`, `cargo fmt --all -- --check`, `cargo deny check licenses bans sources`, `cargo audit` (0 vulnerabilities), `cargo clippy --workspace --all-targets -- -D warnings` (Linux and `x86_64-pc-windows-gnu`), `cargo test -p hark-audio --no-default-features`, and `cargo test --workspace` all pass on Linux (Rust 1.100, with `BINDGEN_EXTRA_CLANG_ARGS="-isystem /usr/lib/gcc/x86_64-redhat-linux/16/include"` for `libspa-sys`/`pipewire-sys`). `hark-pq-sign` round-trip sign/verify directly from Doppler `HARK_MLDSA87_SIGNING_KEY` against `keys/release-mldsa87.pub` verified (`025984fe5adee634`); `Cargo.lock` added only `hark-crypto` (zero new third-party dependencies).
- **Limits:** macOS was not built here (no Apple SDK), Windows was cross-checked with Clippy only (not executed natively), and native hardware capture, OS keychain prompts, and live signed release runs remain pending on target platforms.

## Caller-named single-instance lock — 2026-12-10 (0.71.0)

- **Source reviewed:** the working tree over `1b410e6` (0.70.7): the public `acquire_named` (Windows) and `acquire_at` (Unix) in `crates/hark-single-instance/src/lib.rs`, which wrap the existing private functions of the same names, and the new `crates/hark-single-instance/tests/caller_named.rs`. Global baseline `784272c` is unchanged.
- **Scope:** Overview (the Shell row of Crate Layout says the guard can also be claimed under another program's own name). AUTOGEN markers are preserved.
- **Validation:** `npm run check:docs` and `npm run check:claude` pass. `cargo clippy -p hark-single-instance --all-targets -- -D warnings` passes on Linux and on `x86_64-pc-windows-gnu`, and `cargo test -p hark-single-instance` passes on Linux. The rest of the workspace changed only its version and was not rebuilt. macOS was not built here, and nothing ran on real Windows.

## egui/eframe 0.38, windows-rs 0.101 and the action-pin catch-up — 2026-12-05 (0.70.7)

- **Source reviewed:** the working tree over `9ca8b47` (0.70.6): eframe and egui 0.37.0 → 0.38.0 in `crates/hark-app/Cargo.toml` (no API changes needed; the Insights chart test now accepts egui's `Rect::NOTHING` for the invisible rect a 0.38 `CollapsingHeader` paints, `charts.rs:271-301`), `windows` 0.62.2 → 0.101.0 in seven crates with `windows-core` 0.62 → 0.101 in `hark-audio` and an `unsafe impl Send/Sync for Event` in `loopback/win.rs:127-133` (windows-rs 0.101 requires `#[implement]` types to be `Send + Sync`), the `windows-rs` and `egui` Dependabot groups replacing the windows-core ignore, and the `setup-node` v7.2.0 / `action-gh-release` v3.0.5 pins from 0.70.6, which had left Release and Packaging stale on main. Global baseline `784272c` is unchanged.
- **Scope:** Audio Capture (two `loopback/win.rs` citations shifted by eight lines, the `PROPVARIANT` note re-checked against windows 0.101.0, a new bullet on the windows/windows-core pair and `Send + Sync`), Meetings (re-run `loopback_smoke` after a windows-rs bump), Desktop UI (the Insights read-as-text headers and the chart test), Architecture (the Windows foreground probe's Win32 calls), Release and Packaging (the 0.70.6 pins, Dependabot groups, two `windows` lines in a Windows build). AUTOGEN markers are preserved.
- **Validation:** `npm run check:docs` and `npm run check:claude` pass. The shifted `win.rs` ranges were compared line by line with the old ranges at `9ca8b47`. `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass on Linux, and `cargo clippy --workspace --all-targets -- -D warnings` on `x86_64-pc-windows-gnu`. macOS was not built here, and nothing ran on real Windows.

## Coverage cache reset and version realignment — 2026-11-21 (0.70.4)

- **Source reviewed:** the coverage job's "Reset sherpa-onnx native cache" step in `.github/workflows/ci.yml` over `51b5a4d`, and `target_dir_from_out_dir` in sherpa-onnx-sys 2.0.2's `build.rs`, which puts the download cache under the first ancestor of `OUT_DIR` named `target`. Global baseline `784272c` is unchanged.
- **Scope:** Release and Packaging (the coverage paragraph now says which cache paths the reset removes and why; its `ci.yml` range is `210-300`, and the page's Sources range is `1-417`). AUTOGEN markers are preserved.
- **Validation:** `npm run check:docs` and `npm run check:claude` pass. The coverage failure was reproduced locally with an emptied `target/sherpa-onnx-prebuilt/.../lib` (the old reset still fails to link `sherpa-onnx-c-api`; the new one downloads and builds).

## Dependency, toolchain and action bumps — 2026-11-21 (0.70.2)

- **Source reviewed:** the uncommitted working tree over `cbdec40` (0.70.1): jiff 1.0 (`Zoned` → `ZonedDateTime`, `to_zoned` → `to_zoned_datetime`, a mechanical rename in `hark-store/src/insights/query.rs`, `hark-app/src/ui/{format,insights_cache}.rs`, `hark-app/src/ui/meetings/{mod,detail}.rs` and `hark-pipeline/src/meeting/coordinator.rs`, plus `cargo fmt` reflow), rusqlite 0.43.0 / libsqlite3-sys 0.40.0 (bundled SQLite still 3.54.1), workspace `rust-version` 1.97 → 1.100, the refreshed gtk comment in `crates/hark-app/Cargo.toml`, and the `action-gh-release` v3.0.4 and `rust-toolchain` SHA pins. Global baseline `784272c` is unchanged.
- **Scope:** Data Storage (rusqlite version; how Insights range starts resolve local midnight, `query.rs:74-92`), Desktop UI (the midnight repaint, `insights_cache.rs:42-50` and `94-99`), Meetings (the meeting-folder id, `coordinator.rs:782-790`), Architecture (`crates/hark-pipeline/Cargo.toml` added to the evidence list, which the TOC already mapped; no prose change needed), Overview, Getting Started and Release and Packaging (the 1.100 floor). Existing line citations into the renamed files were checked: none moved, because the only line-count change (`meetings/mod.rs`, `coordinator.rs`) falls after every cited range. AUTOGEN markers are preserved.
- **Validation:** `npm run check:docs` and `npm run check:claude` pass. `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes on Linux (Rust 1.100.0) and `cargo clippy --workspace --all-targets -- -D warnings` on `x86_64-pc-windows-gnu`; `cargo test --workspace --all-features` passes on Linux (1548 tests). macOS was not built here (no Apple SDK).

## Dictation recovery, clip-scaled timeouts, engine preload and ten module splits — 2026-11-14 (0.70.0)

- **Source reviewed:** the uncommitted working tree over `9fe1c25` (0.69.6). The tree is dirty, so every citation written in this pass points at the working tree, not at a commit. `package.json`, `Cargo.toml` and `CHANGELOG.md` still read 0.69.6 at review; 0.70.0 is the version this change is being prepared as. Behavior: the new `PipelineEvent`s `NotPasted`, `ClipHeld` and `Recovered` (`NotPasted` replaces `Failed { stage: Inject }`), the held clip and its retry (`hark-pipeline` `worker/held.rs`, `WorkerInput`, `PipelineHandle::retry_held_clip`/`dismiss_held_clip`), the History recovery banner and the `delivered` column (migration 008, undelivered rows left out of stats and Insights); per-request timeouts (`dictation_timeout_ms`, `request_total_ms`, `build_with_total_timeout`, `cleanup_timeout_ms`) and Gemini Live's 1.5 s streamed finalise wait; the on-device engine preload (`local.rs` `EngineSlot`, `should_preload`, `needs_load_wait`); History text selection and the Spellbook handoff (selectable preview, invocation rows excluded, return to History, Ctrl+C, undo of a merged alias); the `deny` and `coverage` CI jobs and `deny.toml`. File moves with no behavior change: `openai_live`, `gemini_live` and the new `live_transport.rs` in `hark-stt`; `hark-config` split into one module per section plus `load_save.rs`; `hark-hotkey` `edges/`; `hark-audio` `mp3/`; `hark-meeting` `detect/`; `hark-pipeline` `worker/`, `route.rs`, `plan.rs` and `meeting/coordinator/`; `hark-app` `pipeline/tests.rs`. Global baseline `784272c` is unchanged. No `Commit` line is added here: nothing was committed, and `check-docs-sync.mjs` takes the first `Commit` line in this file as its baseline.
- **Scope:** Architecture (startup warm-up, `WorkerInput`, the worker's submodules, the event and status tables, a wait-bounds table, Failure Modes rewritten, new "Recovering a dictation that did not arrive"), Transcription (request timeouts, `Finalize` budget table, `live_transport`, the OpenAI live file map, every `gemini_live`/`openai_live`/`lib.rs` citation), Data Storage (migration 008, `delivered`, undelivered rows in `record`, `RecordUndelivered`, every `hark-store/src/lib.rs`, `tests/store.rs` and `storage/mod.rs` citation), Configuration (one module per section; every bare `lib.rs` link now names a file and lines), Voice Cleanup (scaled cleanup timeout, `shape.rs`/`record.rs`), On-Device STT (Residency and the fallback deadline rewritten for the preload and the two-part leash), Spellbook (new "Adding a term from History"), Invocations (`shape_transcript`, current snippet), Desktop UI (overlay states, footer messages, History banner, Not pasted chip, selection), Meetings and Audio Capture (paths into `detect/`, `coordinator/`, `edges/`, `mp3/`), Glossary (three terms), Release and Packaging (`deny` and `coverage` paragraphs, `ci.yml` ranges). `_toc.yaml` maps the new files to their pages, mostly as directory globs so later files are watched too, drops the long-dead `probe/watch_win.rs` pattern, and leaves the project block at the global baseline. AUTOGEN markers are preserved. One manual line outside the markers was corrected because it had become false: Data Storage's migration range (001-008). The Spellbook Book view paragraph, also manual, gained one sentence about returning to History. On pages touched here, 26 older citations into files this change did not edit were re-pointed after their lines had moved (found by comparing each cited range with the same lines at the commit that last touched the citing line), and 11 more were fixed by hand.
- **Validation:** `npm run check:docs`: "docs-sync OK: 17 mapped pages checked against 784272c; 439 committed and 118 working-tree changed path(s), no silent mapped-source drift." `node --test scripts/check-docs-sync.test.mjs`: 6 tests, 6 pass. `npm run check:claude`: "claude-wiring OK". Three throwaway scripts, not saved in the repo: every `crates/…rs` path named under `Docs/` exists (2,221 mentions; the one miss is a `hark-app` `storage.rs` path in this file's own 2026-09 history, left as written); 1,764 relative links resolve and all 844 line-range links fall inside their files, with labels matching anchors; the 96 `autogen: true` sections in `_toc.yaml` match the 96 marker pairs on the pages; every `_toc.yaml` pattern matches a file and every changed source file except `Cargo.lock` is mapped; `_toc.yaml` parses as YAML. No Rust was built or tested for this documentation pass.
- **Limits:** line citations written here were checked against the file by reading it; citations that already existed were checked only for drift since their line was last committed. Pinned-commit permalinks (`…/blob/<hash>/…`) into files this change did not edit were left as they are. Overview and Updates and Autostart were not touched and still carry 7 and 16 citations whose lines have moved (`CLAUDE.md`, `Cargo.toml`, `hark-update/src/lib.rs`, `installer/hark.iss`, `update.rs`). On-Device STT's table still says about 1.2 GB resident once loaded, while the new Settings line says about 670 MB; neither figure was measured in this pass.

## Dependency refresh and the SQLite citations — 2026-11-09 (0.69.3)

- **Source reviewed:** the working tree over `e032f61` (0.69.2): egui/eframe 0.37 (`Id::new` → `Id::unique`, `Ui::id` → `Ui::scope_id`, `WidgetType` → `Role`, `FontsView::characters`), `mp3lame-encoder` 0.3 / `mp3lame-sys` 0.2 (LAME 4.0, built with `cc`), the new gtk comment in `crates/hark-app/Cargo.toml`, `THIRD_PARTY_NOTICES.md`; plus the 0.69.2 `Cargo.toml` comment that moved `rust-version` to line 31 and the `rusqlite` 0.41.1 bump in `hark-store`, which had left Overview, Getting Started and Data Storage stale on main. Global baseline `784272c` is unchanged.
- **Scope:** Desktop UI (the deferred-viewport note now says what was observed on eframe 0.36 and that the root-driven design does not depend on it), Configuration (egui-memory keys are `Id::unique` hashes and survive the rename), Spellbook and Invocations (where the view key lives), Meetings and Release and Packaging (LAME 4.0, no autotools), Getting Started (`Cargo.toml:22-31`), Overview (why the MSRV is 1.97, `Cargo.toml:28-31`), Data Storage (bundled SQLite 3.54.1). Every renamed call kept its line, so no other citation moved. AUTOGEN markers are preserved.
- **Validation:** `node --test scripts/check-docs-sync.test.mjs`, `npm run check:docs` and `npm run check:claude` pass. `cargo clippy --workspace --all-targets -- -D warnings` passes on Linux and on `x86_64-pc-windows-gnu`; `cargo test --workspace` passes on Linux (1479 tests). macOS was not built here.

## Runner images and action pins — 2026-11-03 (0.68.13)

- **Source reviewed:** the working tree over `2b8b93b` (0.68.12): every `runs-on` in `ci.yml` and `release.yml` (`ubuntu-26.04`, `macos-26`, `windows-latest`; `linux-build` pinned to `ubuntu-24.04` with a new six-line comment under GLIBC FLOOR), the bumped `setup-node`, `action-gh-release`, `rust-cache` and `rust-toolchain` SHAs, and the refreshed Arch container digest. Global baseline `784272c` is unchanged.
- **Scope:** Release and Packaging (job table runners, a new paragraph on the runner pins and the `linux-build` exception, and every `release.yml` citation past line 682 shifted by six lines). AUTOGEN markers are preserved.
- **Validation:** `npm run check:docs` and `npm run check:claude` pass. Each shifted citation was checked against `release.yml` in the working tree. No Rust was built or tested; the workflows were parsed as YAML but not run.

## Live request time and shifted STT citations — 2026-11-02 (0.68.8)

- **Source reviewed:** `1e44d4f` (0.68.5): `GeminiLiveSession::finish` and `OpenAiLiveSession::finish` now start the `request_ms` clock themselves instead of at session open, the `Transcript` doc in `hark-stt/src/lib.rs` says so, and each adapter gained `request_ms_is_the_wait_after_release_not_the_hold`. HEAD at review was `ce0ea63` (0.68.6). Global baseline `784272c` is unchanged.
- **Scope:** Transcription (Errors and Metrics rewritten for live timing; `finish` timing in Gemini Live; `lib.rs` citations shifted by two lines; the drain and drain-test citations corrected), Voice Cleanup (a fused Smart turn's STT time; refusal citation corrected to `444-494`), Invocations (same refusal citation), Spellbook (Sources line for `setup_message` corrected to `233-272`, matching the table above it), and Glossary (new Request time term). AUTOGEN markers are preserved.
- **Validation:** `node --test scripts/check-docs-sync.test.mjs`, `npm run check:docs` and `npm run check:claude` pass. Every line-range citation edited here was checked against the file at HEAD. No Rust was built or tested for this documentation pass.

## Development workflow and agent registry — 2026-10-29 (0.68.1)

- **Source reviewed:** `CLAUDE.md` at `d4c3929` (0.68.0), whose last change was the `agents.md` → `AGENT-REGISTRY.md` rename in `0394127` (0.67.1).
- **Scope:** Getting Started (Development Workflow: the done-gates and where agent tooling is indexed) and Glossary (Agent registry). AUTOGEN markers are preserved.
- **Merged from `fe6a088`:** a parallel docs pass on origin covered the same 0.64.1–0.67.1 changes. Its eight Glossary terms and the `Docs/README.md` release line are kept. Its rewrites of the other ten pages are superseded by the 0.67.2 and 0.68.0 passes, which were written by the builds and already cover 0.68.0, so the merge keeps those versions.
- **Merged from `c29d95e` (0.67.3):** three manual-text fixes outside AUTOGEN markers. Data Storage now describes all of migration 007 and cites `default_label` for Gemini window labels. The Glossary's AEC entry says echo reduction is optional and off by default.
- **Validation:** `npm run check:docs` passes with all 17 mapped pages current; `npm run check:claude` passes.

## Wizard theme: Parchment, lettering, book views and the color pass — 2026-10-29 (0.68.0)

- **Source reviewed:** `d5dc70c` (0.67.0, the merge of the theme, transcription-setup and meeting-speakers builds) plus the working tree for 0.68.0: `Page::hue` and the hued page header (`ui/pages.rs`), hued nav icons (`navigation.rs`), `hued_icon_label_job` and `provider_chip` in `theme`, Home's status tint, Insights tile icons and per-series bars, History provider and Invocation chips (`history/row.rs`), the Spellbook alias-count chip, the Rose glyph and scope chip in the Invocations list, Settings section hues, the key provider chip and the on-device engine chip. Global baseline `784272c` is unchanged.
- **Scope:** Desktop UI (Theming rewritten: Parchment column, Lettering, Color, Book view; History, Spellbook, Invocations and Settings rows), Spellbook (new Book view section; shifted `mod.rs` citations), Invocations (new Book view section; Rose glyph), Configuration (egui-memory keys table for appearance, lettering and the two book views), and On-Device STT (engine chip; shifted `local.rs` citations). Meetings, Data Storage, Voice Cleanup, Transcription and Overview are left to the meeting-speakers documentation pass. AUTOGEN markers are preserved; the two new Book view sections sit outside them.
- **Validation:** `npm run check:docs` no longer lists Desktop UI, Spellbook, Invocations, Configuration or On-Device STT; it still lists Data Storage, Transcription, Voice Cleanup and Meetings, which belong to that other pass. Relative links in the edited pages point at files that exist; no line-range citation into a file this change edited was left stale.

## Meeting speakers, Gemini Live drain, Speech to text card citations — 2026-10-29 (0.67.2)

- **Source reviewed:** `d5dc70c` (0.67.0, main with the meeting-speakers build folded into 0.66.0): `hark_meeting::speakers` (`SpeakerKey`, `Roster`) and `speakers/guess.rs`, migration 007 and the `hark-store` speaker API, `hark-voice` `speaker_refs.rs`/`speaker_names.rs` and the `summary.rs` token changes, `hark-pipeline` `meeting/speakers.rs`, `notes_refresh.rs`, `finish.rs` (`NotesInput`), `rerun.rs`, the coordinator's `RefreshNotes`, `hark-app` `storage/meetings.rs`, `ui/meetings/{speakers,transcript,notes,assign,share,detail}.rs`, `share/word.rs`, `theme::speaker_hue`, settings `guess_speaker_names`/`your_name`; plus `e02886e` (0.64.1, Gemini Live drain) and the `form.rs` line shift from 0.65.0. Global baseline `784272c` is unchanged.
- **Scope:** Meetings (new Speakers section; Notes, re-run, Gemini window speakers, storage, sharing and privacy), Data Storage (migration 007 row, reprocess and speaker API, app integration, Gemini ids), Voice Cleanup (speaker tokens, rendering, tick carry-over, name guessing, `notes_provider`), Transcription (drain without a timer, shifted runtime citation), and Overview (meeting capabilities, crate roles). `_toc.yaml` gains the `hark_15_meetings_speakers` section and maps the new speaker, notes-refresh and meetings UI files. Two manual intro lines were corrected because they had become false: Voice Cleanup's note that a re-run preserves notes, and Data Storage's migration count. AUTOGEN markers are preserved. Desktop UI, Spellbook, Invocations and Configuration are left to the theme session.
- **Validation:** relative links, line-range citations and AUTOGEN pairs in the five edited pages were checked by script with no problems. `check:docs` lists only Configuration, Spellbook, Invocations and Desktop UI. In this Windows checkout Overview is also listed while `AGENTS.md` shows the known `AGENTS.md`/`agents.md` case-collision artifact as modified; a clean checkout does not. No Rust was built or tested for this documentation pass.

## Speech to text card and first-run tips — 2026-10-29 (0.65.0)

- **Source reviewed:** `13df6eb` (0.64.1): `Section::OnDevice` removed; `ui/settings/stt_card.rs` (new card, no-key suggestion, mode decisions), `local.rs` (`on_device_block`), `keys.rs` (Get a key link), `form.rs` (header rename, `id_salt`), `cleanup.rs` (STT key in Primary), `onboarding.rs`/`get_started.rs` (readiness follows the mode), and the `model.rs` comment. Global baseline `784272c` is unchanged.
- **Scope:** README (On-device transcription), Desktop UI (Settings table, First run), On-Device STT (where modes are set, citations, crate layout), Glossary, Getting Started and Overview (where the choice is made), and shifted `form.rs`/`model.rs` citations in Transcription, Voice Cleanup and On-Device STT. AUTOGEN markers are preserved.
- **Validation:** `check:docs` passes for every page this change touched. It still flags Architecture, Data Storage, Spellbook, Invocations, Release and Packaging, and Meetings for source changes made in 0.63.x and earlier, none of which this change touched.

## OpenAI Live transcribe, Groq retired, 24 kHz live input — 2026-10-29 (0.64.0)

- **Source reviewed:** the uncommitted working tree over `089b6a2` (0.63.2): `hark-stt::openai_live` (realtime adapter, `LiveStt::input_rate`), `hark-audio::resample` (`StreamResampler::with_target`, `resample_to`), `hark-pipeline` (`stt_route`, `stream.rs` target rate), `hark-config` (`Provider.live`, `uses_live_transcribe`, schema 7 and `groq_migration`), `hark-keychain::copy_key_if_empty`, `hark-app` (`live_rows.rs`, the `live-stt` feature with `gemini-live` as an alias), plus the CP0 results in `tasks/2026-10-29-plan-openai-live.md`. Global baseline `784272c` is unchanged.
- **Scope:** Transcription (new OpenAI Live Transcribe section; traits, WAV, errors and gotchas), Configuration (`live` and `live_mode` rows, kind list, schema 7 Groq retirement, `copy_key_if_empty`), Getting Started, Overview, Architecture (live pump rate), Audio Capture (rate-parameterized resampler), Spellbook, Voice Cleanup, Desktop UI (provider picker and toggle), Meetings (chunks ignore the toggle), Data Storage, On-Device STT, Invocations, Release and Packaging, Glossary, and `Docs/README.md`. `_toc.yaml` gains the `hark_07_transcription_openai_live` section and source ownership for `openai_live.rs`, the probe, `groq_migration.rs` and `live_rows.rs`. AUTOGEN markers are preserved.
- **Pending code:** written to match two behaviours the coordinator reported as in progress on 2026-10-29 and not yet in the tree at review: a failed or empty OpenAI live stream falls back to gpt-transcribe over REST (Test connection keeps the realtime replay), and meeting live-transcript chunks always use the batch route. Citations into `openai_live.rs`, `hark-pipeline/src/lib.rs`, `meeting/coordinator.rs`, `hark-app/src/pipeline.rs` and `live_rows.rs` name functions rather than lines because those files are still moving.
- **Validation:** `npm run check:claude` and `npm run check:docs` pass. Relative links, line-range citations, heading anchors and AUTOGEN pairs in the edited pages were checked by script with no problems. No Rust was built or tested for this documentation pass.

## macOS stapler validate retry — 2026-10-15 (0.62.6)

- **Source reviewed:** `7b3d214` (0.62.5) plus `stapler_retry` replacing `staple` in `scripts/package-macos.sh`, now wrapping both staple and validate for the app and the DMG. Global baseline `784272c` is unchanged.
- **Scope:** Release and Packaging (macOS package paragraph, including that a re-run or dispatch rebuilds the tag's commit). AUTOGEN markers are preserved.
- **Evidence:** the v0.62.4 macOS re-run (job 116755766887) stapled the DMG successfully, then `stapler validate` failed with the same `NSURLErrorDomain -1005` against `api.apple-cloudkit.com`, error 68.

## macOS staple retry — 2026-10-15 (0.62.5)

- **Source reviewed:** `7574551` (0.62.4) plus `staple()` in `scripts/package-macos.sh`. Global baseline `784272c` is unchanged.
- **Scope:** Release and Packaging (macOS package paragraph). AUTOGEN markers are preserved.
- **Evidence:** release run 38830617447 for v0.62.4 had the DMG notarization Accepted, then `stapler staple` failed with `NSURLErrorDomain -1005` against `api.apple-cloudkit.com` (error 68). Windows and Linux jobs in the same run passed.

## Gemini Smart refusals replay in Verbatim — 2026-10-15 (0.62.4)

- **Source reviewed:** `ad71b9a` (0.62.3) plus `gemini_live::checked_text`/`is_canned_refusal`, the Voice-picker Smart warning (`form.rs`), and the History "GEMINI SMART TEXT · NOT VERBATIM" heading (`row.rs`). Global baseline `784272c` is unchanged.
- **Scope:** Transcription (Gemini Live modes, replay paragraph corrected to say a failed Smart stream replays in Verbatim, new gotcha), Voice Cleanup (Smart paragraph), Invocations (refusal is never matched; stale `409-380` citation fixed), Spellbook (shifted `setup_message` citations). AUTOGEN markers are preserved.
- **Evidence:** a user's history on 2026-10-15 showed Smart dropping "So basically," and "Drop all the other bullet points." and returning "I'm just a language model and can't help with that." for "Add the following MCP server", with the cleanup voice set to Verbatim. `npm run check:docs` passes for every mapped page except `Docs/OVERVIEW.md`, which tracks an unrelated uncommitted `AGENTS.md` edit.

## Them follows the call's output on any endpoint — 2026-10-15 (0.62.3)

- **Source reviewed:** `75aff0c` (0.62.2) plus the `detect::them_source` rule change: endpoint loopback whenever the call app's tree has an active render session (communications default, then console default, then first), process loopback only when none is playing. Global baseline `784272c` is unchanged.
- **Scope:** Meetings (Capture), Audio Capture (Them bullet), Glossary (per-process loopback). AUTOGEN markers are preserved.
- **Evidence:** on 2026-10-15 the Audeze Chat speakers were both Windows defaults; Teams played there, process loopback of its tree read -96.3 dBFS and endpoint loopback of the device -13.7 to -19 dBFS during a live call (`meeting_devices`, `loopback_smoke --endpoint`).

## Meeting capture and slow-network resilience — 2026-10-14 (0.62.0)

- **Source reviewed:** the merge of `60ec43a` (meeting capture follows the call app: per-app capture endpoint, `LoopbackTarget::Endpoint` with QPC gap padding, live silence watchdog) and `a621917` (MP3 upload before the final pass, silent-recording precheck, `.transcript-pending` retries mirrored to `meetings.transcript_status`, 15 s final-pass connect bound, live chunk back-off, Transcribe recording) onto `5fd7015` (0.61.7). Dirty tree during the merge, so citations reflect the merged working tree. Global baseline `784272c` is unchanged.
- **Scope:** Data Storage (schema, migration 006), Audio Capture (Them source, endpoint loopback, hand checks), Transcription (final-pass client, MP3 upload, `FailureKind`), Voice Cleanup (client note), Glossary (final pass, loopback, re-run, silence watchdog, transcript status), and Meetings (live back-off, final pass, retries, re-run). Meetings capture bullets and the Configuration `mic_device` row were updated with `60ec43a`. AUTOGEN markers are preserved.
- **Evidence:** on the owner's machine (Windows 11 26300, new Teams) Hark recorded the muted communications-default mic at -120 dBFS while Teams used another, and process loopback of the Teams tree read -96.7 dBFS while endpoint loopback of the headset's Chat output read -5 dBFS. Hardware row 1 of the plan (both tracks have audio on a real Teams call) passed on 2026-10-14.
- **Validation:** stable Rust 1.99.0 on Windows GNU; formatting and strict all-targets Clippy pass; tests for the changed crates pass (hark-pipeline, hark-meeting, hark-audio, hark-store, hark-stt, hark-config: 664 passed, 0 failed; hark-app without the local engine: 138 passed). `check:claude` passes; `check:docs` flags only `Docs/OVERVIEW.md` for a pre-existing, uncommitted `AGENTS.md`/`agents.md` case-collision artifact in this checkout.
- **Limits:** hardware rows 2-6 (all-default devices, Slack/Chrome, watchdog notice, dropped Wi-Fi retry, relaunch while pending) not yet run; no macOS compilation (no Apple toolchain on this host).

## Windows meeting detection via Core Audio — 2026-10-05 (0.61.6)

- **Source reviewed:** `2ac7fd0` (0.61.5) plus the Windows probe rewrite: `probe/win.rs` enumerates Core Audio capture sessions instead of the ConsentStore, `probe/watch_win.rs` is deleted, Windows and macOS share an `Unsupported` watcher stub in `probe/mod.rs`, and the coordinator retries non-`Unsupported` probe errors. Global baseline `784272c` is unchanged.
- **Scope:** Overview, Architecture, and Meetings (Auto-Detection, platform notes, hand checks, purity note). AUTOGEN markers are preserved.
- **Evidence:** on the product owner's machine (Windows 11 build 26300.9550) every ConsentStore microphone value was last written on 2026-10-03, while Core Audio showed `Hark.exe` capturing; the 2026-10-05 Teams call logged no detection. All `ms-teams.exe` and Teams WebView2 processes resolve to package family `MSTeams_8wekyb3d8bbwe`. A release-build `detect_smoke` read costs ~3 ms.
- **Limits:** no live Teams call was run against the new probe; no macOS compilation (no Apple toolchain on this host).

## Dependency refresh and static trust roots — 2026-10-01 (0.61.5)

- **Source reviewed:** `678ace7` (0.61.4) plus the dependency refresh: reqwest 0.13.1 → 0.13.5 with static roots moved from the removed `webpki-roots` feature to `tls_certs_only` + `webpki-root-certs`, tray-icon 0.26 (muda 0.21, no libxdo), symphonia 0.6, x11rb 0.14, all semver-compatible lockfile updates, and Node 24 / v7 action pins in every workflow. Global baseline `784272c` is unchanged.
- **Scope:** Overview, Getting Started, Glossary, Architecture, Audio Capture, Meetings, Transcription, Voice Cleanup, and Release and Packaging. AUTOGEN markers are preserved.
- **Validation:** stable Rust 1.99.0; formatting, strict Linux and Windows GNU all-targets Clippy, and default-feature workspace tests pass (**1,154 passed, 0 failed, 1 ignored**). A temporary probe completed real TLS handshakes with the static roots against Deepgram, OpenAI, Gemini and GitHub. `objdump -p` on a linked `hark-app` shows no libxdo.
- **Limits:** no macOS compilation (no Apple toolchain on this host); the tray, MP3 export and X11 probe were not exercised on a desktop. Linux builds used `BINDGEN_EXTRA_CLANG_ARGS=-I/usr/lib/clang/22/include`; no repository build configuration changed.

## Windows dictation indicator stacking — 2026-10-01 (0.61.4)

- **Source reviewed:** `8dea8ef` (0.61.3) plus the scoped overlay repair. Desktop UI now describes native topmost restoration on reveal and once per second while visible, without activation or extra idle repainting. The source map includes the overlay submodules; global baseline `784272c` is unchanged.
- **Validation:** stable Rust 1.99.0; formatting, strict Linux all-targets Clippy, strict Windows GNU workspace/all-targets Clippy, and default-feature workspace tests pass (**1,153 passed, 0 failed, 1 ignored**). The two new cadence tests cover all visible feedback states, rate limiting, hidden inactivity, and immediate reappearance. The newly deprecated feedback atomic helper was replaced by an equivalent compare-exchange loop using APIs supported by the existing MSRV.
- **Limits:** Windows compilation and pure timing tests do not establish native stacking or focus preservation. Interactive Windows verification and release publication remain pending. Linux builds used `BINDGEN_EXTRA_CLANG_ARGS=-resource-dir=/usr/lib/clang/22` to locate installed Clang headers; no repository build configuration changed.

## Linux release runtime dependency repair — 2026-09-30 (0.61.3)

- **Source reviewed:** `b85740f` and failed release run `36771797308`, plus the release dependency correction.
- **Scope:** Release and Packaging documents the runtime PipeWire module used by the unchanged isolated socket test. Global baseline and source mappings remain unchanged.
- **Validation:** the exact failure was reproduced by hiding runtime modules from one test process; normal module lookup passed. Final repository checks are recorded in `SUMMARY.md`.

## Seven review repairs — 2026-09-30 (0.61.2)

- **Source reviewed:** `6222187` plus working-tree fixes for Live completion,
  cleanup truncation, spellbook punctuation, export file ownership, PipeWire
  discovery waits, X11 clients, and buffered Linux shortcuts.
- **Scope:** Overview, Audio Capture, Transcription, Voice Cleanup, Spellbook,
  Invocations, Meetings, and Release and Packaging. The source map includes the
  export-file guard and X11 helper; AUTOGEN markers are preserved.
- **Validation:** both npm guards and formatting pass; default-feature strict
  Clippy passes on Windows GNU and WSL Debian. Linux default-feature workspace
  tests: **1,151 passed, 0 failed, 1 ignored**. Windows tests without the optional
  engine: **1,104 passed, 0 failed, 1 ignored** across the workspace and separate
  local-manager runs. Exact commands and evidence are recorded in
  `tasks/review-can-truncate-text-and-stall-linux-plan.md`.
- **Limits:** Windows default-feature test linking cannot find the sherpa native
  static library for GNU. No live provider, native desktop capture/hook, X11
  session, or macOS execution is claimed. Global baseline `784272c` is unchanged.
  Prepared for release 0.61.2 at the owner's request; commit/tag publication and
  hosted build completion are verified separately.

## Nine review repairs — 2026-09-30 (0.61.1)

- **Source reviewed:** `9a7cfdb` (0.61.0) plus the working-tree repairs to pipeline cancellation/input admission/live retries, clipboard restoration, provider diagnostics, meeting deletion, Linux mixing/fallback, and resampler finalization. The source map now includes input admission, cancellation, recovery tests, and the Linux mixer.
- **Scope:** Architecture, Audio Capture, Text Injection, Transcription, Voice Cleanup, Spellbook, Invocations, Meetings, Data Storage, Desktop UI, and Glossary. Existing AUTOGEN markers and manually maintained sections are preserved.
- **Validation:** stable Rust 1.98.1; formatting, workspace Clippy with warnings denied, both npm guards, and Windows GNU workspace cross-check pass. Workspace tests: **1,126 passed, 0 failed, 1 ignored** (optional local-model fixture). Eleven changed pages preserve 66 AUTOGEN pairs and all relative file links resolve. Regression evidence and implementation decisions are recorded in `tasks/review-failures-can-lose-or-expose-dictation-plan.md`.
- **Limits:** native microphone, clipboard, PipeWire timestamp negotiation, Windows file locking, and macOS runtime behavior remain unverified. No live cloud-provider calls were used. Global baseline `784272c` remains unchanged.

## Arch release dependency repair — 2026-09-30 (0.60.5)

- **Scope:** the 0.60.4 Arch job failed at `pacman -Syu` with `target not found: libclang`. Arch has no such package (`clang` ships `libclang.so`); the install line now names `libpipewire` for PipeWire headers and drops the virtual `cargo` that triggered a provider prompt. The PKGBUILD's `libpipewire-0.3` makedepend (a soname, not a package) became `libpipewire`.
- **Source reviewed:** `ef4a80a` plus the Arch job in `release.yml`, `packaging/PKGBUILD`, and Arch's package index for `clang` and `libpipewire` file lists.
- **Baseline policy:** global baseline `784272c` remains unchanged.

## Apple Silicon-only Mac distribution — 2026-09-30 (0.60.4)

- **Scope:** per the owner's request, Mac support now targets ARM64 only. Removed the Intel CI runner and release matrix entry; packaging rejects other requested architectures and the updater no longer selects Intel Mac assets. Updated current installation, distribution and updater guidance; earlier Intel validation notes below describe historical scope.
- **Source reviewed:** `981eb05` plus the workflows, Mac packager and updater selection changes. Windows and Linux platform jobs and asset behavior are preserved.
- **Validation:** native Apple Silicon formatting and full workspace Clippy pass; 1,036 workspace tests pass, zero fail, one optional model-fixture test is ignored. Workflow YAML parses and asserts one ARM Mac runner; the packager rejects an Intel request and successfully builds an ARM app/DMG whose executable reports 0.60.4. Documentation and wiring guards pass. Signed publication is verified separately by the tagged release workflow.
- **Baseline policy:** global baseline `784272c` remains unchanged.

## Native macOS CI repair — 2026-09-30 (0.60.3)

- **Source reviewed:** `3d42023` plus the Windows-only probe imports/functions and Windows/Linux-only watcher cleanup. The Mac Core Audio probe and unsupported registry-watcher polling fallback remain in place.
- **Scope:** corrected all-platform meeting coverage in Overview and Meetings; documented the shared audio contract and native Mac verification; followed the renamed loopback/probe files in the documentation source map. Existing AUTOGEN marker sequences are preserved.
- **Baseline policy:** global baseline `784272c` remains unchanged; mapped page updates resolve the historical documentation drift without weakening the guard.
- **Validation:** native Apple Silicon with stable Rust 1.98.1 and `MACOSX_DEPLOYMENT_TARGET=14.2`: formatting, full workspace Clippy with warnings denied, and workspace tests (1,036 passed, zero failed, one optional local-model fixture ignored). Both npm guards and all six documentation-guard tests pass. Intel/Windows/Linux CI on this exact revision remains pending before push; no interactive capture or call validation is claimed.

## Scoped Windows/macOS build repairs — 2026-09-30 (0.60.1–0.60.2)

- **Source reviewed:** the 0.60.0 rebased tree: `crates/hark-audio/src/core_audio_mac.rs` (stale `loopback_win` import), `crates/hark-meeting/src/probe/win.rs` and `watch_win.rs` (inner module collision and macOS dead code after the facade split), and `package.json` (trailing newline defeating the version-only drift exemption).
- **Evidence:** `cargo check`/`clippy -D warnings` clean for the native Linux target and a cross-check for `x86_64-pc-windows-gnu`; the macOS-only dead-code path is the same class CI caught and is gated off. The asset-less broken v0.60.0 and v0.60.1 releases and tags were removed.
- **Scope:** this record plus the Meetings operational bullet and the Audio Capture hook sentence.
- **Baseline policy:** global baseline `784272c` remains unchanged.
- **Validation:** fmt, workspace clippy/tests, both npm guards, Windows cross-check.

## macOS implementation parity — 2026-09-29

- **Source reviewed:** `1c1384c` plus the current macOS native backend, app, export, permission, update, login-item and packaging changes. Existing Windows and Linux implementations are preserved behind their platform gates.
- **Scope:** Mac CGEventTap and Core Audio process taps, real microphone-use detection, native AppKit dialogs/share/overlays, SMAppService, signed-bundle updates and both Mac architecture CI jobs. New native source files are included in the documentation map.
- **Baseline policy:** global baseline `784272c` remains unchanged.
- **Validation:** native Apple Silicon default-feature release build; 1,035 workspace tests pass, one existing local-model fixture test ignored because it requires the ~670 MB downloaded model; workspace Clippy with warnings denied; formatting; wiring; documentation drift and guard tests. Ad-hoc signed Hark.app and arm64 DMG built, signature structure and system-library closure verified, packaged executable `--version` succeeds, DMG checksum verified.
- **Not yet validated:** interactive TCC approvals, actual microphone/system-audio capture, dictation insertion and focus/Spaces behavior, native login registration, Intel executable runtime, Developer ID notarization and a signed update/relaunch. Intel CI and signed release jobs are configured; those jobs were not run in this local session.

## Scoped Linux meetings parity — 2026-09-29 (0.60.0)

- **Source reviewed:** `1c1384c` (0.58.0) plus the new Linux seams: `crates/hark-audio/src/loopback/{mod,linux}.rs`, `crates/hark-meeting/src/probe/{mod,linux,watch_linux}.rs`, `crates/hark-hotkey/src/hook_linux.rs` (Shortcuts mode), the `meetings_supported()` centralization, the Share-menu un-gating, and the CI/packaging dependency additions. Rebased over the macOS parity work (`5413853`, `6414856`): the loopback and probe facades now dispatch all three platforms.
- **Evidence:** on a private `PIPEWIRE_RUNTIME_DIR` stack (PipeWire 1.6 + WirePlumber + a null sink) the production loopback smoke captured ~16,000 frames/s of 16 kHz mono f32 in both modes — default-sink monitor for `ExcludeTree`, and the targeted stream node for `IncludeTree` (a sine routed to a non-default sink arrived only via its stream node) — and the detection smoke observed a fake `zoom` mic holder, debounced, and issued `Prompt("zoom")` with graph-event watcher wakes. Real-mic-in-a-real-call behavior remains native-user validation, as it was for Windows.
- **Scope:** Meetings (platform paragraph, operational bullets, hand-check bullet), Audio Capture (hook sharing and the loopback platform sections), Overview (platform rows), Release and Packaging (libpipewire build/runtime dependency and gates), packaging/LINUX.md (known differences), notices (PipeWire, x11rb), AGENTS.md (platform sentence).
- **Baseline policy:** global baseline `784272c` remains unchanged.
- **Validation:** `cargo fmt --all -- --check`, workspace `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` (all green), `npm run check:docs`, and `npm run check:claude` pass on the Linux dev machine with `libpipewire` 1.6.9, on the tree rebased over the macOS work.

## Scoped Elevate call detection — 2026-09-29 (0.58.0)

- **Source reviewed:** `cc37f47` (0.57.5) plus `crates/hark-meeting/src/detect.rs` (the "Elevate UC" browser title marker and `elevate uc.exe` in `DEFAULT_APPS`) and `crates/hark-pipeline/src/meeting/mod.rs` (the "Elevate" display name).
- **Evidence:** on a live Elevate web-phone call in Chrome the window title was `Elevate UC - Google Chrome` and Chrome held the mic (ConsentStore `LastUsedTimeStop == 0`); after hang-up, with the tab still open and the title unchanged, Chrome released it. The desktop exe name is inferred from the product name "Elevate UC" and unverified.
- **Scope:** Meetings detection rules. No config or schema changes; `detect_apps` left at its default picks up the new entry.
- **Baseline policy:** global baseline `784272c` remains unchanged.
- **Validation:** `cargo fmt`, workspace `cargo clippy --all-targets -- -D warnings`, WSL Debian `cargo test --offline -p hark-meeting -p hark-pipeline` (98 + 114 passed; the native Windows test binary was blocked by App Control, os error 4551), `npm run check:docs`, and `npm run check:claude` pass.

## Scoped Gemini mock-server note — 2026-09-29 (0.57.5)

- **Source reviewed:** `9d8d183` (0.57.4), `crates/hark-stt/src/meeting_gemini.rs` tests only: the mock Files API server now sets each accepted socket to blocking.
- **Scope:** Transcription (Gemini Files adapter) and Meetings (cleanup paragraph) describe how the adapter is tested. No behavior, config, or schema changes.
- **Baseline policy:** global baseline `784272c` remains unchanged.
- **Validation:** `cargo fmt --check`, workspace `cargo clippy --all-targets -- -D warnings`, `cargo test -p hark-stt` (68 passed; the Gemini tests 20 times in a row with no failure), `npm run check:docs`, and `npm run check:claude` pass.

## Scoped meeting id note — 2026-09-29 (0.57.4)

- **Source reviewed:** `0f73a69` (0.57.3), `crates/hark-pipeline/src/meeting/coordinator.rs` only: `new_meeting_id` split into a clock read and `unique_in`, so its test no longer depends on the wall clock.
- **Scope:** Meetings storage paragraph now states how a meeting folder id is formed. No behavior, config, or schema changes.
- **Baseline policy:** global baseline `784272c` remains unchanged.
- **Validation:** `cargo fmt --check`, workspace `cargo clippy --all-targets -- -D warnings`, `cargo test -p hark-pipeline` (113 passed), `npm run check:docs`, and `npm run check:claude` pass.

## Scoped meeting prompt placement — 2026-09-29 (0.57.3)

- **Source reviewed:** `97d8686` (0.57.2), `crates/hark-app/src/meeting_prompt.rs` only: primary-monitor placement and the once-a-second always-on-top re-assert.
- **Scope:** Meetings (detection prompt paragraph) and Desktop UI (already updated in 0.57.2). No config, schema, or detection-rule changes.
- **Baseline policy:** global baseline `784272c` remains unchanged.
- **Validation:** `npm run check:docs` and `npm run check:claude` pass. Rust gates were run for 0.57.2 and are not rerun for this documentation-only change.

## Scoped optional meeting AEC release — 2026-09-28 (0.57.0)

- **Source reviewed:** `7b8bb126` plus the production Rust AEC3 wrapper, bounded recorder pairing, schema 6 settings/UI, tail and failure regressions, and notice packaging.
- **Scope:** setup, configuration, capture/meetings, architecture, desktop UI, notices, release packaging, and historical comparison context. New production modules are mapped in `_toc.yaml`; source-citation updates preserve generated-section boundaries.
- **Baseline policy:** global baseline `784272c` remains unchanged.
- **Validation:** both npm guards and WSL fmt/clippy/workspace tests passed; details below in `SUMMARY.md`. Real-speaker validation was explicitly deferred by the owner and is not claimed from synthetic or headphone evidence.

## Scoped MP3 finalization correction — 2026-09-28

- **Source reviewed:** `b0d45b5` plus the MP3 finalizer, mono bitrate, and exact-duration/ending-audio regressions.
- **Scope:** Audio Capture and Meetings describe complete end-of-file flushing, required gapless metadata, 40 kbps mono exports, and limitations of existing archives.
- **Baseline policy:** the existing global baseline and source mappings remain unchanged.
- **Validation:** the completed gate results are recorded in `SUMMARY.md`.

## Final Meetings Polish / AEC update — 2026-09-28 (0.56.0)

- **Source reviewed:** `7cbdc234` plus the standalone AEC experiment and final documentation reconciliation. Application source/tests are unchanged from the verified 0.55.0 snapshot.
- **Scope:** reproducible comparison, numeric evidence, real-speaker procedure, privacy/provider and capture-alignment clarification, authorization, delivery status, and lesson publication. Earlier per-feature release sections and verification records are preserved.
- **Baseline policy:** global baseline `784272c` remains; existing source mappings stay intact and the standalone tool is mapped to Meetings.
- **Validation:** standalone WSL/native-GNU checks and evidence audits are recorded in `SUMMARY.md`; synthetic quality, skipped AI review, native limitations, and pending production decisions remain explicit.

## Scoped Gemini meeting final-pass update — 2026-09-28 (0.55.0)

- **Source reviewed:** `3dfac02` plus only Polish item 5: explicit Gemini Files processing, schema 5, independent key/model settings, and window-scoped speaker labels.
- **Scope:** README/setup, Meetings, transcription, configuration, storage migration, desktop UI, overview, glossary, and shifted shared-source citations. Both new provider/worker modules are mapped. Deepgram saved-recording reruns remain explicit; no AEC benchmark/tool is added.
- **Baseline policy:** the global baseline and `_toc.yaml` ref remain unchanged.
- **Validation:** independent snapshot gates and HTTP cleanup fixtures are recorded in `SUMMARY.md`. Native policy restrictions and skipped AI review are distinguished from passing tests.

## Scoped meeting exports update — 2026-09-28 (0.54.0)

- **Source reviewed:** `6ee98fbe` (including the Windows hook ownership fix) plus only Polish item 4: subtitle timing, excerpts, Word export, and Windows text sharing.
- **Scope:** README/setup, overview, glossary, Meetings, audio capture, and desktop UI. The new export/encoding/share modules are mapped; changed-source citations use file links. Config schema remains 4; later Gemini speaker labels are excluded.
- **Baseline policy:** global baseline and `_toc.yaml` ref remain unchanged.
- **Validation:** independent snapshot and native harness results are recorded in `SUMMARY.md`.

## Scoped Windows shortcut build fix — 2026-09-28 (0.53.1)

- **Source reviewed:** `287df97` plus the tracker ownership fix discovered by Windows CI run `36464405873`.
- **Scope:** Audio Capture documents allocation during listener setup, outside key callbacks. The global baseline remains unchanged.
- **Validation:** native hotkey tests and local gates are recorded in `SUMMARY.md`; Windows CI must verify the lint fix.

## Scoped meeting shortcut update — 2026-09-28 (0.53.0)

- **Source reviewed:** `713434de` plus only Polish item 3, shared shortcut routing and config schema 4.
- **Scope:** Windows meeting shortcut setup, shared listener ownership, pure router invariants, migration/validation, and related source citations. Storage, Spellbook, and Voice Cleanup received citation-only updates where their shared source files shifted. No Gemini enum/model/schema-5 setting is included.
- **Baseline policy:** global baseline and `_toc.yaml` ref remain unchanged. The new pure router is mapped; source citations affected by shifted lines link to current files.
- **Validation:** independent snapshot gate results are recorded in `SUMMARY.md`.

## Scoped registry-driven detection update — 2026-09-28 (0.52.0)

- **Source reviewed:** `c0ae95b` plus only Polish item 2, registry notifications and deadline scheduling.
- **Scope:** Meetings detection and operational behavior, overview, watcher mapping, and the existing meeting crate policy. No hotkey, config-schema, export, Gemini, or AEC change.
- **Baseline policy:** the global baseline and `_toc.yaml` ref remain unchanged. Shifted detector/probe citations on the Meetings page use durable file links.
- **Validation:** independently checked snapshot results are recorded in `SUMMARY.md`.

## Scoped saved-meeting rerun update — 2026-09-28 (0.51.0)

- **Source reviewed:** `691d3fd` plus the feature-1-only saved-meeting rerun snapshot.
- **Scope:** README, overview, Getting Started, Meetings final-pass behavior, storage transactions, and glossary; the new worker and upload fixture are mapped in `_toc.yaml`. Shifted source references on these pages now link to files rather than stale line ranges.
- **Baseline policy:** the global baseline and `_toc.yaml` ref remain unchanged. Other Polish items are outside this snapshot.
- **Validation:** the independently checked snapshot results are recorded in `SUMMARY.md`.

## Scoped Meetings shipping update — 2026-09-28

- **Source reviewed:** `9a61d11d06056d6b54b9ad6f4cd8c4fb1f2fe654` plus the
  accompanying uncommitted README/privacy and plan edits for Part A.
- **Scope:** README, overview introduction, Getting Started, Glossary,
  documentation index, and Meetings privacy; no Rust behavior or config schema changes.
- **Baseline policy:** the global generation baseline below and
  `_toc.yaml`'s `ref_commit_hash` remain unchanged. This scoped review does not
  certify or skip the other pages changed since that baseline.
- **Validation:** recorded in `SUMMARY.md` after the shipping documentation checks.

## Global generation baseline

- **Commit:** `784272cbb488d15fa278f737963380e3121538c7`
- **Branch:** `main`
- **Generated:** 2026-09-24T20:15:37-04:00
- **Mode:** update (agent orientation plus legacy-page refresh)
- **Base commit:** `edda9d9df731374ab20faac8a9f2dc86c18ea8f3`
- **Pages generated:** 0 new
- **Sections regenerated:** 50 across 11 existing pages
- **Citation style:** repo-relative for regenerated material
- **Working tree:** dirty by design; this metadata records the source baseline at
  `HEAD`, while the documentation, agent guide, validation script, CI wiring,
  and one code-doc correction are the uncommitted output of this run.

## Run — 2026-09-24 (0.47.1, agent orientation and drift prevention)

This scoped run made the repository understandable without relying on a
Claude-only entrypoint and refreshed the pages most likely to mislead an agent
about the current product.

### Added

- Root `AGENTS.md`: tool-neutral product contract, trust hierarchy, runtime
  pipeline, workspace map, invariants, workflow, and verification commands.
- `scripts/check-docs-sync.mjs` plus the `npm run check:docs` command.
- A dependency-free CI documentation-drift job. It requires a mapped page to
  co-change when a mapped source changes after this baseline.

### Regenerated or corrected

- `OVERVIEW.md`: current provider stack, 15-crate layout, live/fallback path,
  and agent navigation.
- `core/ARCHITECTURE.md`: single-instance startup, current threading, Gemini
  live pump, bounded shutdown, current events, failure stages, and retry budget.
- `features/TRANSCRIPTION.md`: batch/live traits, gpt-transcribe, Deepgram,
  Gemini Live, fused cleanup, audio contracts, and error hygiene.
- `features/AUDIO_CAPTURE.md`: shortcut recording, Windows/Linux hooks,
  interception and lost-release handling, channel-0 capture, quiet-mic gate,
  and streaming reader.
- `features/INVOCATIONS.md`: removed the obsolete claim that provider-cleaned
  transcripts were not consumed; documented current Smart-mode behavior.
- `GETTING_STARTED.md`, `GLOSSARY.md`, and
  `operations/RELEASE_AND_PACKAGING.md`: repaired current prerequisites,
  provider vocabulary, v0.47 version snapshot, and documentation CI.
- `Docs/README.md`: current update summary and an explicit agent-guide route.
- `core/DATA_STORAGE.md`: current three-migration schema, invocation-aware word
  accounting, retention behavior, two-connection worker model, and 500 ms
  shutdown bound.
- `features/SPELLBOOK.md`: schema-v2 entries and exact aliases, Unicode-safe
  phonetic folding, tokenizer-aligned History selections, and the Whisper,
  gpt-transcribe, Deepgram, and Gemini Live vocabulary contracts.
- `features/VOICE_CLEANUP.md`: all 11 voices, Gemini cleanup inheritance,
  provider resolution, expansion/fail-open guards, fused Smart-mode behavior,
  and sanitized authentication errors.

### Scope boundary and follow-up

This was not a full-wiki rewrite. The first pass identified three mapped pages
whose sources had changed after the previous generated snapshot:

- `core/DATA_STORAGE.md` (`crates/hark-app/src/storage.rs`)
- `features/SPELLBOOK.md` (`hark-spellbook` public API and matcher)
- `features/VOICE_CLEANUP.md` (`hark-voice/src/error.rs`)

The follow-up pass regenerated all three and expanded their TOC ownership to
the current migrations, adapters, pipeline seams, configuration, and UI files.
That closes the explicitly recorded legacy refresh queue. Older pinned GitHub
citations remain on untouched wiki pages; reconciling citation style across the
entire wiki is still outside this scoped run.

### Validation contract

`check:docs` proves TOC/page ownership, baseline ancestry, and mapped
source/page co-change. It does not prove that prose is correct. Marker balance,
links, citations, Mermaid, and content review remain required parts of a
documentation sync.

### Validation

- `npm run check:docs`: pass; 16 pages mapped against `784272c`, 24 working-tree
  paths, and no silent mapped-source drift.
- `npm run check:claude`: pass; approximately 4,164 always-on tokens across two
  files, five scoped rules, and functional rule/hook wiring.
- `cargo test -p hark-store -p hark-spellbook -p hark-voice`: pass; 166 tests
  passed and no tests failed. Existing feature-gated `hark-stt` unused/dead-code
  warnings were emitted while compiling dependencies.
- `git diff --check`: pass.
- Documentation structure: pass; 83 balanced AUTOGEN pairs matched all 83
  generated TOC sections, 683 relative links resolved, 512 current-tree line
  citations were in bounds, and 14 Mermaid blocks had recognized static openers.
- `mmdc` is not installed, so Mermaid render validation was not performed.

## Native Home, Insights, and appearance — 2026-09-30 (unreleased)

- **Source reviewed:** working-tree changes over `2cb3e88`: native navigation/Home/Insights, theme palette and persistence modules, schema-6 Insights opt-ins, migration 005 and numeric/word-analysis workers, post-injection correction metadata, and optional one-shot foreground-app identity.
- **Scope:** updated Desktop UI, Data Storage, Configuration, and the source-linked overview/getting-started/architecture/Spellbook/invocation/cleanup/glossary/packaging pages. Added source-map ownership for theme modules/assets, Home/navigation/cache/charts, numeric migration/query/persistence/tests, and the foreground probe. Transcription adapter documentation is unchanged because no adapter behavior changed.
- **Verified at this scoped snapshot:** both npm guards, workspace formatting, strict all-targets Clippy, and `git diff --check` pass. The full workspace test run passed 1,075 tests, failed none, and skipped one existing local-engine test requiring the downloaded model. All 131 application tests passed, including four-palette contrast/persistence, responsive navigation, empty charts, asynchronous storage queries, and midnight refresh across DST. `cargo build -p hark-app --offline` produced the Linux debug binary. All existing AUTOGEN marker sequences are preserved across the 11 edited content pages; new source-map globs resolve.
- **Platform/build boundary:** the exact new foreground-app module also passes isolated strict Clippy checks for Windows GNU and Apple Silicon macOS; these are not full cross-platform app builds. Native window rendering, microphone/hook/injection behavior, and target-app detection runtime still require real target-platform checks. Linux Rust commands used `BINDGEN_EXTRA_CLANG_ARGS='-isystem /usr/lib/clang/22/include'` after installing this host's missing clang-libs prerequisite. No version bump, commit, or publication is part of this snapshot.
- **Baseline policy:** global baseline `784272c` remains unchanged; this is a scoped reconciliation, not a whole-repository documentation regeneration. Older coverage gaps and historical verification entries remain applicable outside this scope.
