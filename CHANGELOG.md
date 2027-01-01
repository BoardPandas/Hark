# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/2.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.79.1] - 2027-01-01

### Changed

- Release notes for versions before December 2026 moved to [CHANGELOG-archive.md](CHANGELOG-archive.md), and the 0.79.0 release now has its comparison link.

## [0.79.0] - 2026-12-31

**Known gaps:** edits are plain text, so bold, links and other formatting in the selection are lost. Some editors copy the whole line when nothing is selected, and Hark then edits that line. Apps that ignore Ctrl+Insert cannot be edited.

### Added

- **Edit selected text by voice.** Select text in any app, hold a second shortcut, and say what to change, like "make this shorter" or "translate to French". Let go, and the new text replaces the selection. Off until you set a shortcut in Settings → Audio & shortcut → **Edit selected text**. Each edit sends the selected text and what you said to your cleanup provider; neither is saved in History, and your clipboard is put back afterwards.

## [0.78.0] - 2026-12-31

**Known gaps:** once 0.78.0 has opened your history, an older version of Hark cannot open it.

### Added

- **Suggested Spellbook terms.** Hark can look through your dictation history for names and terms it keeps getting wrong, and offer the right spelling at the top of the Spellbook page. Press **Add** or **Dismiss**; nothing is added on its own. Off until you turn on **Suggest Spellbook terms from my dictation history** in Settings → Privacy, because it sends up to 200 recent dictations as text to your cleanup provider, at most once a day or when you press **Check now**.

### Changed

- Home, History and first-run setup now say your dictations are "saved on this device" instead of "stay here", because you can now choose to send them for suggestions.

## [0.77.0] - 2026-12-31

### Added

- **Dictate without holding the keys.** Turn on **Double-tap to talk hands-free** under
  Settings → Audio & shortcut, then double-tap your push-to-talk shortcut to start. Tap it once
  more to stop and insert the text, or press Esc to throw the recording away. Holding the
  shortcut works as before.
- While you record hands-free, the pill, footer, Home and tray tooltip say how to stop. The
  recording stops by itself at the limit set by `max_hold_s` (2 minutes unless you changed it).

## [0.76.0] - 2026-12-31

### Added

- Give an app its own voice, such as Casual in Slack and Professional in Outlook. In Settings → Dictation → **Voice per app**, choose **Add an app…**, switch to the app, and pick its voice. Every other app keeps your usual voice. Hark checks which app is in front as you start speaking, adds no delay, and does not store the name unless you already allow app names in Insights. Not available on Wayland.

### Changed

- **Test cleanup** and the cleanup key fields now also work when your default voice is Verbatim but an app uses a voice that cleans up.

## [0.75.0] - 2026-12-31

### Added

- **Save recovery key…** in Settings → Privacy writes a copy of the key that encrypts your history, meetings and recordings. Until now that key existed only on one computer, so a reset or a new computer made the data unreadable. Keep the file private: anyone with it and your Hark data can read both.
- When Hark's history is locked, Settings → Privacy shows **Unlock your history**. Paste the recovery key and your history and meetings come back without a restart. A key that does not fit is refused and changes nothing.

### Fixed

- Hark no longer creates a new encryption key when the key for your existing history is missing. That key could never open the history and hid why it was locked. **History** now says the key is missing or does not match, and where to enter your recovery key.

## [0.74.73] - 2026-12-31

### Fixed

- A test of live transcription no longer fails at random on macOS. Its stand-in server sent many tiny messages one at a time, and macOS could hold back the last ones for longer than the test waited. The app is unchanged.

## [0.74.72] - 2026-12-31

### Changed

- On Linux, Hark's clipboard checks use the same X11 library version (`x11rb` 0.14) as meeting detection. This version connects only through the display's socket file, so an X11 display that offers nothing but an abstract socket is no longer reachable.

## [0.74.71] - 2026-12-31

### Changed

- Updated the library that writes Word exports (`zip` 9.10.1) and the one that defines error messages (`thiserror` 2.0.24). Hark works the same as before.

## [0.74.70] - 2026-12-31

### Security

- On Linux, updated the D-Bus libraries Hark uses to reach the desktop keyring. Four flaws fixed upstream let another program on the same bus cut Hark off, use up its memory or stop it from answering.

## [0.74.69] - 2026-12-31

### Fixed

- The Windows check for Hark's commit hooks passes again. Git 2.56 stopped accepting the way the test turned off the user's Git settings, so every run failed before testing anything. The app is unchanged.

## [0.74.68] - 2026-12-25

### Changed

- On Linux and macOS, Paste Last stays unassigned if adding V to a custom dictation shortcut could type a character or paste twice. Settings warns when you choose such a shortcut explicitly.
- Hark checks older encrypted databases once for unfinished cleanup. Opening a large database can take longer and require temporary disk space. If another reader blocks cleanup, Hark retries at the next open.

### Fixed

- Meeting recovery preserves recordings after read failures and interrupted writes. Storage limits respect work in progress and scheduled retries. Hark waits for a replacement transcript to be saved before reporting success. Gemini keeps the original when a previously transcribed window is missing.
- Linux meeting capture handles output switches, playback pauses and PipeWire disconnects. Browser prompts and automatic stopping follow the call across tab switches.
- Dictation handles shortcut changes, overlapping keys, unavailable local models and incomplete live responses. Clipboard restoration respects newer copies and unsupported formats.
- History and Meetings keep clicks attached to the original search result. Spellbook preserves pending edits and undo across navigation. Invocations and aliases recognize straight and curly apostrophes alike.
- Settings preserves custom limits during keyboard navigation, including small recording caps. Updates wait for unfinished work. Windows upgrades and Linux launcher repairs preserve login preferences.

### Security

- Changing cleanup providers clears the previous provider’s connection settings and pending key. Gemini batch requests refuse redirects. Meeting refinement warns if Hark cannot remove a temporary upload.
- Database cleanup retries interrupted migrations. The meeting chunk diagnostic skips cloud transcription in on-device Primary mode.

## [0.74.67] - 2026-12-25

### Fixed

- The Meetings page stays smooth during long recordings. The live transcript no longer does work every frame for lines scrolled out of view, so scrolling and clicking around three hours into a meeting is as quick as at the start. As on the finished transcript, a screen reader now sees the lines in view, not the whole meeting; scroll to reach earlier ones.

## [0.74.66] - 2026-12-25

### Fixed

- Typing in the History and Meetings search boxes no longer freezes the window. Searches now run in the background, and typing another letter stops the search for the previous one. The list stays on screen with "Searching…" beside the box until the new results are ready.
- Searching while a meeting is being recorded no longer freezes the window each time a new line is saved.
- History searches with fewer matches than one page finish in about half the time.

## [0.74.65] - 2026-12-25

### Fixed

- The Invocations page stays responsive with hundreds of invocations. Checking for triggers that cannot fire took longer and longer as the list grew, enough to make scrolling stutter from about 200 entries. With fewer than about 50 you will not notice a difference.

## [0.74.64] - 2026-12-25

### Changed

- **Verify and repair** checks installed speech model files and downloads only missing or damaged ones. Resume can install a complete verified partial without downloading it again. Cancel stops the writer even during a network stall.
- Gemini Live settings explain the fixed speech connection. The inherited chat address now appears under Cleanup provider. Connection tests, key status and shared meeting credentials refresh together.

### Fixed

- Live dictation respects the configured hold limit. On a longer hold, Hark replays the most recent window once. Audio readers detect overwrites during recording, and a meeting keeps its timeline through repeated overruns.
- Linux launch at login uses the desktop's autostart directory and handles package upgrades and special characters in paths. Keyboard monitoring recovers from device replacement and missed lock-key or keypad releases. Wayland typing checks the entire transcript before entering any text.
- A second launch restores a minimized window and exits shortcut capture. The recording pill stops requesting unnecessary redraws and closes on Wayland. Update failures stay visible. Hark distinguishes keychain errors from missing keys and clears stale copy feedback.
- Spellbook corrections preserve possessives and distinguish punctuation in names. Invocation matching respects word boundaries. Encrypted meeting search finds accented Latin words, and unusable speaker replies fall back to local naming.
- Pinned cleanup models use compatible defaults. Known endpoints that require a model now explain what is missing. Provider key overrides ignore surrounding whitespace. Meeting status distinguishes missing local models from bad audio and warns about possible live transcript gaps.

### Security

- Provider credentials cannot use the storage master key account. Hark guards key edits and connection tests during gateway changes and skips inherited cleanup when its key is missing.
- Fork pull requests select hosted CI runners. Release checks, builds and signing use one verified commit. Arch packages now receive the same verified signature file as other Linux packages. Local release and commit hooks check approvals and repository targets more precisely.

## [0.74.63] - 2026-12-25

### Fixed

- Linux: push-to-talk no longer reacts late at random. Hark reopened every input device every two seconds, and a key pressed or released during that time was noticed only afterwards, which could cut off the start of a dictation or drop a short one. It now opens a device only when it is new or has changed.
- Linux: a keyboard that is unplugged and plugged back in within two seconds works again. Hark could keep listening to the old connection.

## [0.74.62] - 2026-12-25

### Changed

- Hark opens large histories faster at launch. The check that finds and encrypts any unencrypted text left by an older version no longer reads the whole database each time. With a small history you will not notice a difference. The first launch after updating does one last full read. The same text is still found and encrypted, and you can still go back to an earlier version.

## [0.74.61] - 2026-12-25

### Fixed

- Saving meeting audio as WAV, whole or as an excerpt, uses more than 10 times less processor time and finishes much sooner on long meetings. The saved file is the same, and a full disk is still reported without touching a file you saved earlier.

## [0.74.60] - 2026-12-25

### Changed

- Updated `softprops/action-gh-release` from 3.0.5 to 3.1.0 in the release workflow and refreshed the release packaging documentation.

## [0.74.59] - 2026-12-25

### Changed

- Consolidated shortcut mappings, settings previews, and meeting audio handling. Removed redundant helpers and duplicate test setup while retaining checks for native key aliases and older settings.

### Removed

- Retired the Gemini comparison example. The batch adapter and Gemini Live remain available.

### Fixed

- Interrupted meeting cleanup now preserves a complete stereo archive when only one source track remains. Hark keeps uncertain recordings for recovery and skips automatic reprocessing that could replace a complete transcript.
- Saving settings after a load failure preserves the original in `config.toml.invalid.bak` or a numbered copy. If Hark cannot read or back up the original, it leaves the file in place. A failed load also leaves login registration alone.
- Linux dictation uses typing when an image is on the clipboard. It also avoids restoring over a new copy when it detects a change of clipboard owner or format.
- Linux tray meeting controls now follow the recording state. Settings shows **Unassigned** when the automatic Paste Last shortcut conflicts with the meeting toggle.

### Security

- Meeting recording and recovery require encrypted storage at startup and when re-enabling meetings. If storage is unavailable, Hark explains how to restore access and dictation can still run.

## [0.74.58] - 2026-12-24

### Added

- Four repository settings can move CI and release builds onto faster machines. They are off by default. The app is the same as 0.74.57.

## [0.74.57] - 2026-12-24

### Changed

- CI skips the Rust builds when a change touches only documentation, agent settings or the release workflow. The app is the same as 0.74.56.

## [0.74.56] - 2026-12-24

### Changed

- CI and release checks run the Windows linter and the Windows tests side by side. The app is the same as 0.74.55.

## [0.74.55] - 2026-12-24

### Changed

- CI downloads its dependency-audit, license and coverage tools instead of compiling them. The app is the same as 0.74.54.

## [0.74.54] - 2026-12-24

### Changed

- CI and release checks reuse the on-device speech libraries instead of downloading and unpacking them in every job. The app is the same as 0.74.53.

## [0.74.53] - 2026-12-24

### Fixed

- Linux checks no longer wait up to ten minutes for a slow Ubuntu package mirror. The app is the same as 0.74.52.

## [0.74.52] - 2026-12-24

### Changed

- Development builds are smaller: debug builds keep file and line numbers for Hark's own crates and drop debug info for dependencies. Debug info was 3.3 GB of 4.1 GB in the test and example binaries. To step through code in a debugger, build with `CARGO_PROFILE_DEV_DEBUG=full`. Release builds are unchanged.

## [0.74.51] - 2026-12-24

### Changed

- CI builds its tests without debug info, which makes them link faster and the caches smaller. Released builds never had it. The app is the same as 0.74.50.

## [0.74.50] - 2026-12-24

### Changed

- Development tooling: the agent rules now keep cargo build directories out of `/tmp`, which is RAM on many Linux machines, test one crate while iterating, and skip the empty doctest pass in the workspace test command.

## [0.74.49] - 2026-12-24

### Changed

- Development tooling: on Linux machines without `clang`, a `SessionStart` hook now sets `BINDGEN_EXTRA_CLANG_ARGS` once per session, so agents' builds no longer fail on `stdbool.h` and no longer rebuild the audio crates each time the workaround is spelled differently.

## [0.74.48] - 2026-12-24

### Changed

- Development tooling: a new git worktree reuses the compiled dependencies of another checkout, so an agent's first build there compiles only Hark's own crates. `scripts/seed-target.sh` does the copy, a `SessionStart` hook runs it for sessions that start in a worktree, and the builder agent runs it in its own. It needs a filesystem with reflinks (XFS, btrfs) and does nothing elsewhere.

## [0.74.47] - 2026-12-24

### Changed

- Updated contributor documentation for the workspace version and faster test builds.

## [0.74.46] - 2026-12-24

**Known gap:** The updater's decision that an available release is newer still lacks a direct regression test.

### Changed

- Removed 59 redundant or low-value tests and trimmed or merged 44. The suite runs faster by optimizing its audio dependencies, avoiding large writes in model fixtures, and reusing fonts in layout tests.
- CI starts Rust builds and coverage alongside formatting and wiring. Pull requests restore shared build caches, and `main` saves them.
- Feature documentation identifies regression tests that caught or reproduce real bugs.

### Fixed

- Live-drain regression tests detect timers without relying on wall-clock thresholds. Speaker-name tests use a longer deadline for responding fixtures.

## [0.74.45] - 2026-12-24

### Changed

- Agent instructions only: coding agents now run slow commands and CI watches in the background instead of waiting on them. The app is the same as 0.74.44.

## [0.74.44] - 2026-12-24

### Changed

- Development tooling only: the checks that run around every agent shell command are about 25 times cheaper. The app is the same as 0.74.43.

## [0.74.43] - 2026-12-24

### Changed

- Development tooling only: the documentation check (`npm run check:docs`) reads the project history once instead of starting git about 4,800 times, so it finishes in a few seconds even on a busy machine. The app is the same as 0.74.42.

## [0.74.42] - 2026-12-24

### Fixed

- The microphone level meter in Settings pauses when Hark closes to the tray and resumes when you reopen the window.

## [0.74.41] - 2026-12-24

### Fixed

- Hark stops repainting the hidden recording indicator and meeting prompt while idle in the tray.

## [0.74.40] - 2026-12-24

### Changed

- Gemini Live dictation skips the unused HTTP warm-up when it starts. Optional HTTP voice cleanup still warms its connection.

## [0.74.39] - 2026-12-24

### Changed

- The Meetings list loads less data when you have saved notes, which makes it faster to refresh large meeting histories.

## [0.74.38] - 2026-12-24

### Fixed

- Quitting Hark on Linux now releases the tray thread and lets the app open again.

## [0.74.37] - 2026-12-24

### Fixed

- Dictation starts even while Hark is warming its provider connection after startup, a settings save, or a voice switch.

## [0.74.36] - 2026-12-24

### Changed

- Home and Insights keep showing your dictation history and stats as live meeting transcripts arrive, without reloading them for each meeting segment.

## [0.74.32] - 2026-12-24

### Changed

- Hark spends less time saving long meeting transcripts after a final pass or reprocessing.

## [0.74.26] - 2026-12-24

### Fixed

- On-device model downloads stop after 30 seconds without data. Resume download keeps the data already downloaded.

## [0.74.23] - 2026-12-24

### Changed

- The optional Gemini transcript after a call no longer uploads five-minute stretches of a track that contain no sound, such as a microphone muted on the headset itself. You no longer pay Gemini for them. Quiet speech is still sent.

## [0.74.14] - 2026-12-24

### Fixed

- Settings → Meetings now gives the right Deepgram price when your Spellbook has terms: about $0.67 per meeting hour, not $0.52. Deepgram charges extra for the Spellbook terms Hark sends with a recording. With an empty Spellbook the price is still about $0.52. Only the text changed; what Hark sends, and what Deepgram charges, is the same as before.

## [0.74.13] - 2026-12-24

### Changed

- Code check fix only, for Rust 1.101. The app is the same as 0.74.12.

## [0.74.12] - 2026-12-23

### Fixed

- The Mac download is back. 0.74.10 and 0.74.11 were published for Windows and Linux only, because signing failed on the new Mac build machine. The Mac app is signed on GitHub's machines again. This version has the same dictation fixes as 0.74.10.

## [0.74.11] - 2026-12-23

**Known gaps:** this version has no Mac download. It was meant to bring it back, but Mac signing failed again. Use 0.74.12.

### Changed

- Release build changes only. The app is the same as 0.74.10.

## [0.74.10] - 2026-12-23

### Fixed

- The Spellbook no longer rewrites real words that sound like one of your terms. With "Supportforge" in the Spellbook, saying "support" stays "support"; "could" no longer turns into "cloud" or "claude". To correct a real word anyway, add it under "Also heard as".
- The Spellbook no longer changes email addresses, web addresses, file paths, or short acronyms that resemble a term.
- One Spellbook term is never rewritten into another.
- Voice cleanup no longer gets told to keep a term you did not say because it sits inside a longer word, such as "cloud" in "Cloudflare".
- Voice cleanup, meeting notes and speaker names work again with OpenAI. OpenAI shut down the default model, `gpt-5-nano`, on 2026-12-11, so every cleanup failed and your words were pasted uncleaned. The default is now `gpt-6-luna`.

## [0.74.9] - 2026-12-23

### Changed

- The Windows installer is now built with Inno Setup 7.1.1 (was 6.7.1). Updating over an existing install works as before.
- Release builds download Inno Setup from its GitHub releases, pinned by version and checksum, instead of using the copy on the build machine.
- Updated the tray icon library (`tray-icon` 0.29.0) and the XML parser used in tests (`quick-xml` 0.43.0).

## [0.74.8] - 2026-12-21

### Changed

- Windows checks, builds and release signing start on GitHub. UTHER handles only approved retries after a hosted runner issue. Fork pull requests stay on GitHub.

## [0.74.7] - 2026-12-19

### Changed

- Linux CI still starts on GitHub. Trusted runs can retry on a BoardPandas backup runner when GitHub cannot start a job or the run stays queued for ten minutes.
- Windows checks and release builds now run on UTHER. Fork pull requests keep GitHub-hosted Windows checks, and release signing uses a separate Windows account.

## [0.74.6] - 2026-12-19

### Changed

- macOS checks, release builds and signing now run in separate, disposable virtual machines on the BoardPandas Mac mini.

## [0.74.5] - 2026-12-12

### Changed

- **Subagents are no longer pushed on every task.** Agent descriptions drop "Use PROACTIVELY" and say when spawning is worth it, and the subagent guidance in `CLAUDE.md` and `instructions.md` now delegates only when the reading would flood the main context or independent work can run in parallel. The reviewer agent is used once on finished work against `REVIEW.md`, not after each step.
- **Capitalized emphasis is gone from the Claude Code config.** `CLAUDE.md`, rules, skills, and hook messages no longer use MANDATORY, MUST, NEVER, ALWAYS, `Do NOT`, or `Read ALL`; every rule keeps its content, and the LL-G rule now says why it exists.
- **The comment rule follows the surrounding code.** New comments match the file's existing density, naming, and idiom and explain a non-obvious "why".
- **The fixed 50% context budget is removed.** Guidance now says to start a fresh session per topic and `/compact` when earlier context no longer matters; spec checkpoints are sized to fit comfortably in one session.
- **`claude.dev` is a listed source** in `.claude/references/source-urls.md`, as the living feed of Anthropic harness guidance.

## [0.74.4] - 2026-12-10

### Changed
- **Upgraded the default Gemini Live transcription model to `gemini-transcribe-live-1`** (replacing `gemini-3.5-transcribe-live` when `[provider] model` is unset). Users who pinned a custom Gemini model keep their pin; users on the default get Google's drop-in successor with lower latency, improved noisy-audio accuracy, and ~29% lower paid-tier pricing.

## [0.74.3] - 2026-12-10

### Fixed
- Fixed `storage encryption error: invalid ciphertext format: missing encryption envelope prefix` on databases that already had `encryption_version = 1` when stray plaintext rows were later inserted by a pre-0.73 Hark build (for example, running an older installed binary after a newer build migrated `hark.db`). Startup now verifies the storage key, automatically encrypts any unprefixed plaintext cells across `entries`, `meetings`, `meeting_segments`, and `meeting_speaker_names`, scrubs freed pages with `VACUUM` + WAL truncate, and continues to fail closed on tampered or swapped `hark:enc:v1:` ciphertexts.
- Guarded `hark-store` schema migration against silent downgrades: opening a database whose SQLite `user_version` is newer than the running binary supports now fails closed with `StoreError::UnsupportedSchemaVersion` instead of writing incompatible or unencrypted rows.

## [0.74.2] - 2026-12-10

### Fixed
- Fixed a race condition in the dictation pipeline worker where `PttEvent::Cancel` (and abandoned holds) emitted their UI event before clearing the recording flag and calling `finish_cycle()`, which could reject an immediately following key-down (caught by CI `llvm-cov` under instrumented timing).

## [0.74.1] - 2026-12-10

### Fixed
- Fixed cross-platform strict Clippy failures on macOS and Linux release checks (`BackendError::Occupied` / `SnapshotOutcome::Uncapturable` platform-gated dead-code annotations in `hark-inject`, and boxed `ShortcutTracker` in Linux `Mode::Shortcuts` in `hark-hotkey`).

## [0.74.0] - 2026-12-10

### Added
- **Paste last dictation shortcut:** press push-to-talk + `V` (default `LCtrl+LWin+V`, automatically tracking custom push-to-talk chords) to re-insert your most recent dictation at the cursor without overwriting your clipboard or duplicating History/Insights stats. Customizable (record, type, clear, or reset) under **Settings → Audio & shortcut**.

### Changed
- **Full-fidelity clipboard preservation during dictation paste:** Hark now snapshots and restores all safe clipboard formats (plain text, HTML, RTF, screenshots/images, copied files, and custom app formats) on Windows and macOS, preserves rich formats/files on Linux, and re-clears an originally empty clipboard. Dictated pastes remain visible in Windows `Win+V` clipboard history while restoring your previous clipboard back onto `Ctrl+V` without duplicating it in `Win+V`. Concurrent user copies during the paste window are detected and never overwritten.

## [0.73.1] - 2026-12-10

### Changed
- Updated Rust dependencies across the workspace and `tools/meeting-aec-bakeoff` to their latest releases: `tray-icon` 0.28.0 with `gtk` 0.19.0 (`libappindicator` 0.10, `muda` 0.22, `glib` 0.22.11), `rusqlite` 0.44.0 (bundled SQLite 3.55.0), `aec3` 0.5.0, `cc` 1.13.0, `serde` 1.0.230 (replacing yanked 1.0.229), `jiff` 1.1.1, `env_logger` 0.11.13, `sherpa-onnx` 2.0.4, `rphonetic` 4.0.3, and all compatible transitive crates.
- Grouped `tray-icon` and `gtk` in `.github/dependabot.yml` so future updates keep the Linux GTK 3 binding lines aligned.
- Updated CI workflow pins: `cargo-deny` 0.20.2 → 0.22.3 in `.github/workflows/ci.yml`, `dtolnay/rust-toolchain` SHA to the 2026-12-10 `stable` commit across `ci.yml` and `release.yml`, and the `archlinux:base-devel` container digest to the 2026-12-07 build in `release.yml`.

### Fixed
- Fixed a macOS-only compilation error in `hark-update` where `use std::path::Path` was gated out on macOS even though `verify_release` uses `&Path` on every target.

### Security
- Retired the `RUSTSEC-2024-0429` ignore in `.cargo/audit.toml` (`glib` 0.18.5 unsound `VariantStrIter`): upgrading `tray-icon` 0.28 + `gtk` 0.19 moves Linux builds onto `glib` 0.22.11 and also removes unmaintained `proc-macro-error` (`RUSTSEC-2024-0370`), `syn` 1.x, and `winapi` 0.3 from `Cargo.lock`.
- Updated `serde_json` in the standalone `tools/meeting-aec-bakeoff/Cargo.lock` from 1.0.151 to 1.0.157, resolving `RUSTSEC-2026-0649`, `RUSTSEC-2026-0650`, and `RUSTSEC-2026-0659` there as well.

## [0.73.0] - 2026-12-10

**Known gaps:** Windows, macOS, real-microphone/hardware capture, and live signed release runs were not executed from this Linux coding environment. The production ML-DSA-87 release keypair (`025984fe5adee634`) is provisioned in `keys/release-mldsa87.pub`, Doppler (`hark/prd`), and GitHub Actions (`HARK_MLDSA87_SIGNING_KEY`).

### Added
- **Post-quantum cryptographic primitives (`hark-crypto`)** built on `aws-lc-rs` and `rustls` with no additional crypto vendor dependencies: hybrid PQ TLS 1.3 configuration, 256-bit AES-256-GCM authenticated encryption with HKDF-SHA512 subkey derivation, seekable/crash-recoverable chunked stream encryption (`HARKENC1`), and FIPS 204 ML-DSA-87 release signing (`hark-pq-sign` CLI) and verification.
- **Encrypted local database (`hark.db`, schema migration 009):** dictation transcripts, invocation triggers, meeting titles, transcript segments, speaker names, and notes are encrypted at rest with 256-bit AES-256-GCM keyed from a 256-bit `storage-master-key` stored in the OS keychain (with `HARK_STORAGE_KEY` and `HARK_STORAGE_LEGACY_KEYS` overrides for dev/rotation). Legacy plaintext databases migrate automatically on open, dropping the plaintext FTS5 shadow tables and frozen `meeting_speakers` table, enabling `PRAGMA secure_delete = ON`, and running `VACUUM` to scrub old plaintext pages.
- **Encrypted meeting audio on disk:** `me.wav`, `them.wav`, and `audio.mp3` recordings under `meetings/<id>/` are encrypted on disk with chunked AES-256-GCM (`HARKENC1`) with crash recovery and transparent startup migration for legacy plaintext recordings. User-initiated **Share** exports still write standard plaintext WAV/MP3 files to the chosen destination.
- **Post-quantum release signature support (FIPS 204 ML-DSA-87):** `hark-update` downloads and verifies detached `.mldsa87.sig` signatures alongside Windows Authenticode and macOS Developer ID / notarization against the pinned release key (`025984fe5adee634`) in `keys/release-mldsa87.pub`; `.github/workflows/release.yml` builds `hark-pq-sign` and attaches verified `.mldsa87.sig` files for Windows, macOS, Linux, and Arch release assets.

### Changed
- **Hardened post-quantum TLS 1.3 across all HTTP and WebSocket connections:** `hark-stt`, `hark-voice`, `hark-local-stt`, `hark-update`, and both live WebSocket adapters (Gemini Live and OpenAI live) now enforce TLS 1.3 only, 256-bit AEAD cipher suites (`TLS13_AES_256_GCM_SHA384`, `TLS13_CHACHA20_POLY1305_SHA256`), hybrid post-quantum key exchange preferred (`X25519MLKEM768`, `SECP256R1MLKEM768`) with TLS 1.3 classical fallback for peers without ML-KEM yet (such as `api.github.com`), ML-DSA certificate verification support, and compiled-in Mozilla roots.
- **On-device Parakeet model downloads now pin an immutable Hugging Face commit (`2bda32ec70b097a55adaa07d9a7173915b43cc78`) and verify mandatory SHA-512 digests** across all four catalog files, including `tokens.txt` (which previously had no hash check). This also prevents upstream `resolve/main` weight updates from breaking fresh model downloads.

## [0.72.0] - 2026-12-10

### Added
- Another program built on the single-instance crate can now ask whether Hark is running without taking Hark's lock (`is_held`, plus `is_held_named` on Windows and `is_held_at` on macOS and Linux for a lock of its own). Caravail's voice binary uses it to stand aside while Hark runs. Unlike claiming the lock and letting it go, asking never makes a Hark that is starting at that moment think another copy is already open, except in one moment a few system calls wide that each function documents.

### Changed
- `hark-audio`'s meeting MP3 archive and share export are now behind an `mp3` feature that is on by default, so Hark builds and behaves exactly as before. A program that only captures dictation audio can turn it off and then links neither LAME (LGPL) nor symphonia (MPL-2.0).

## [0.71.1] - 2026-12-10

### Security
- Updated serde_json from 1.0.154 to 1.0.157, which fixes three newly published advisories: RUSTSEC-2026-0649 (deserializing a `RawValue` from a map skipped JSON validation), RUSTSEC-2026-0650 (parsing a `Value` from untrusted input could overflow the stack) and RUSTSEC-2026-0659 (a `bool` map key could produce a non-UTF-8 error message). The `cargo audit` CI job fails until this lands, on `main` as well.

## [0.71.0] - 2026-12-10

### Added
- The single-instance guard can now be claimed under a name the caller chooses (`acquire_named` on Windows, `acquire_at` on macOS and Linux). Another program built on `hark-single-instance`, such as Caravail's background service, gets a lock of its own instead of sharing Hark's, so neither stops the other from starting. Hark itself still takes its own fixed lock, unchanged.

## [0.70.7] - 2026-12-05

### Changed
- Updated the window toolkit to egui/eframe 0.38. egui 0.38 restyles some widgets, including collapsible sections, so parts of the window may look slightly different.
- Updated the Windows API bindings to windows-rs 0.101 (`windows` and `windows-core` together). This affects the Windows build only.
- Dependabot now proposes `windows` with `windows-core`, and `egui` with `eframe`, as one pull request each. Bumping either crate of a pair alone breaks the build, which is why Hark#4, #5 and #6 failed. The windows-core 0.100 ignore from 0.70.4 is gone, because a `windows` release on the new line now exists.

### Fixed
- The documentation drift check passes again. 0.70.6 changed the action pins without updating the Release and Packaging page.

## [0.70.6] - 2026-12-03

### Changed
- Updated Rust dependencies to their latest compatible releases, including `rustls` 0.23.48, `hyper` 1.13, `http` 1.6 and `zip` 9.9. This also replaces two yanked crate releases (`sha2` 0.11.2 and `pin-project-lite` 0.2.18) that `cargo audit` had been warning about.
- CI and release workflows now use `actions/setup-node` v7.2.0 and `softprops/action-gh-release` v3.0.5, still pinned by commit SHA.

[Unreleased]: https://github.com/BoardPandas/Hark/compare/v0.79.0...HEAD
[0.79.0]: https://github.com/BoardPandas/Hark/compare/v0.74.12...v0.79.0
[0.74.12]: https://github.com/BoardPandas/Hark/compare/v0.74.11...v0.74.12
[0.74.11]: https://github.com/BoardPandas/Hark/compare/v0.74.10...v0.74.11
[0.74.10]: https://github.com/BoardPandas/Hark/compare/v0.74.4...v0.74.10
[0.74.4]: https://github.com/BoardPandas/Hark/compare/v0.74.3...v0.74.4
[0.74.3]: https://github.com/BoardPandas/Hark/compare/v0.74.1...v0.74.3
[0.74.1]: https://github.com/BoardPandas/Hark/compare/v0.74.0...v0.74.1
[0.74.0]: https://github.com/BoardPandas/Hark/compare/v0.70.2...v0.74.0
