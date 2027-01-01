<!-- PAGE_ID: hark_01_overview -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [README: Features and tech stack](../README.md#features)
- [README: Architecture](../README.md#architecture)
- [README: Project structure](../README.md#project-structure)
- [README: Configuration and on-device transcription](../README.md#configuration)
- [README: Privacy](../README.md#privacy)
- [package.json:1-17](../package.json#L1-L17)
- [Cargo.toml:1-34](../Cargo.toml#L1-L34)
- [crates/hark-crypto/src/lib.rs](../crates/hark-crypto/src/lib.rs)
- [CLAUDE.md:1-25](../CLAUDE.md#L1-L25)
- [CLAUDE.md:27-47](../CLAUDE.md#L27-L47)
- [AGENTS.md](../AGENTS.md)
- [AGENT-REGISTRY.md](../AGENT-REGISTRY.md)

</details>

# Hark, Overview

Meetings can explicitly use a Gemini Files final pass after Stop, with one track
per five-minute window and speaker labels scoped to each window. Deepgram remains
the default and the saved-recording re-run provider
([provider details](features/MEETINGS.md#gemini-files-final-pass)).

> **Related Pages**: [Architecture](core/ARCHITECTURE.md), [Getting Started](GETTING_STARTED.md), [Glossary](GLOSSARY.md), [Meetings](features/MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_01_overview_introduction -->
## Introduction

Hark is a single-user, system-wide push-to-talk dictation app for Windows, macOS, and Linux. The user holds a configured chord, speaks, releases it, and Hark injects polished English text at the cursor in the focused application ([README](../README.md#hark)).

Windows, macOS and Linux implement the push-to-talk path. macOS uses CGEventTap with Input Monitoring access and requires Accessibility for text insertion; its bundled distribution targets macOS 14.2+ on Apple Silicon (ARM64) only ([README](../README.md#hark), [hark-hotkey/lib.rs](../crates/hark-hotkey/src/lib.rs)). Meeting mode runs on all three as well; its platform seam per OS is WASAPI and Core Audio capture sessions on Windows, PipeWire on Linux, and Core Audio process taps on macOS ([Meetings](features/MEETINGS.md)).

Cloud transcription is bring-your-own-key, with Deepgram, OpenAI (batch gpt-transcribe, or opt-in Live transcribe over the realtime API), OpenAI-compatible endpoints, and Gemini Live supported. An optional Parakeet engine can instead run locally as a cloud backup or the primary recognizer, chosen in the same Settings card as the cloud provider ([README: Tech stack](../README.md#tech-stack), [README: On-device transcription](../README.md#on-device-transcription)). History, stats, settings, the spellbook, and invocations are stored on the machine; provider requests can include transcript text and vocabulary. Hark operates no server, account system, hosted database, or browser frontend ([README: Privacy](../README.md#privacy)).

**Meetings** run on Windows, Linux and macOS 14.2+: microphone and playback capture, live Me/Them transcripts, optional Deepgram or Gemini refinement and LLM notes, transcript search, colored speakers (Me included) that can be renamed, merged by name and moved line by line, speaker names guessed from names said in the call, notes that follow renames, explicit final-pass reruns from retained recordings, text/Word/subtitle/audio exports, and selected excerpts; Windows and macOS additionally have native OS share sheets. On Linux, system audio and detection come from PipeWire, and save dialogs use the desktop's zenity/kdialog ([Meetings](features/MEETINGS.md), [Meetings: Speakers](features/MEETINGS.md#speakers), [Audio Capture](features/AUDIO_CAPTURE.md)). On-device Primary keeps live meeting chunks local; the final pass and notes generation have independent settings. Audio is kept under a configurable cap, while eviction preserves transcripts and notes ([README: Features](../README.md#features), [Meetings: Privacy](features/MEETINGS.md#privacy)).

The meeting shortcut works without dictation credentials. Recording and recovery require encrypted storage. On upgrade, Hark performs a one-time cleanup of older encrypted databases. If **History** reports that another reader is blocking cleanup, close other copies of Hark and restart it. Dictation can still insert text without saving history or statistics ([pipeline.rs:288-323](../crates/hark-app/src/pipeline.rs#L288-L323), [meeting.rs:113-129](../crates/hark-app/src/meeting.rs#L113-L129), [crypto.rs:761-779](../crates/hark-store/src/crypto.rs#L761-L779), [cleanup error](../crates/hark-store/src/lib.rs#L89-L92), [access.rs:30-56](../crates/hark-app/src/storage/access.rs#L30-L56)).

An unreadable or invalid `config.toml` stops both features at startup. Hark leaves the file in place if it cannot read or back it up. See [Load and Save](core/CONFIGURATION.md#load-and-save) for the recovery filenames ([load_save.rs:164-212](../crates/hark-config/src/load_save.rs#L164-L212)).

Meeting detection polls Core Audio every two seconds on Windows and macOS and follows PipeWire graph events on Linux, with timed checks for debounce, auto-stop, and browser title changes ([Meetings: Auto-Detection](features/MEETINGS.md#auto-detection)).

The optional **Reduce speaker echo** setting uses Rust AEC3 to filter meeting
microphone audio against captured playback before recording and transcription.
It defaults off and applies from the next meeting. Synthetic evidence supports
the choice; real-speaker quality and long-call clock alignment remain unverified
([Meetings: Reduce Speaker Echo](features/MEETINGS.md#reduce-speaker-echo)).

The application is one native Rust process: an always-on tray daemon plus an egui window opened on demand. Optional cleanup uses the user's own provider key, and Gemini Live Smart mode may perform that formatting in the transcription turn itself. With the same key, an optional second shortcut [edits the selected text by voice](features/VOICE_CLEANUP.md#editing-selected-text) ([CLAUDE.md:3-22](../CLAUDE.md#L3-L22)).

Sources: [README: Features](../README.md#features), [README: On-device transcription](../README.md#on-device-transcription), [CLAUDE.md:1-22](../CLAUDE.md#L1-L22)
The native workspace opens on Home with the configured shortcut and recent history; Insights adds local usage charts, streaks, measured pace estimates, and completion latency. System, Light, Dark, Solarized Light, Solarized Dark, and Parchment share one design system. Optional app-name tracking, retained-history word analysis and [suggested Spellbook terms](features/SPELLBOOK.md#suggested-terms) each default off; numeric details retain up to 366 days independently of transcripts ([Desktop UI](features/DESKTOP_UI.md), [Data Storage](core/DATA_STORAGE.md#lifetime-stats-and-detailed-insights)).
The dictation reliability contract includes replaying a saved clip when a live
connection ends before turn completion and retaining the original transcript
when cleanup reports an incomplete answer.

If a recording stops during a write, recovery keeps authenticated chunks, including a complete final chunk whose length was never fully written to the header. A read error leaves the file intact for another attempt. If only one WAV remains beside the stereo archive, Hark verifies the archive before removing that track ([stream.rs:494-561](../crates/hark-crypto/src/stream.rs#L494-L561), [recovery tests](../crates/hark-crypto/src/stream/io_failures.rs#L97-L147), [mp3.rs:299-355](../crates/hark-audio/src/mp3.rs#L299-L355)). Meeting audio exports preserve
unrelated files while writing their replacement output
([Transcription](features/TRANSCRIPTION.md), [Voice Cleanup](features/VOICE_CLEANUP.md),
[Audio Capture](features/AUDIO_CAPTURE.md)).
<!-- END:AUTOGEN hark_01_overview_introduction -->

---

<!-- BEGIN:AUTOGEN hark_01_overview_principles -->
## Design Principles

Five stated principles shape implementation decisions in Hark ([README: Design principles](../README.md#design-principles)):

- **Speed is the product.** Perceived latency is measured from key release to text injection.
- **Local-first where it counts.** User state is stored locally; cloud audio, cleanup, and meeting processing use configured providers and keys.
- **Lean.** Hark is a native process without a webview, browser tab, or operated backend.
- **English done well.** Accuracy is prioritized over broad language support.
- **Data, not code, for tunable behavior.** Vocabulary, invocations, and voice choices are configuration rather than pipeline forks.

The latency rule now has two transport shapes: batch adapters reuse a long-lived HTTP client, while the live adapters (Gemini Live and OpenAI Live transcribe) stream during the hold and finalize after release. Both keep network work off the UI thread, allow at most one retry or replay, and defer history/stat writes until after injection ([CLAUDE.md:26-30](../CLAUDE.md#L26-L30)).

Sources: [README: Design principles](../README.md#design-principles), [CLAUDE.md:26-30](../CLAUDE.md#L26-L30)
<!-- END:AUTOGEN hark_01_overview_principles -->

---

<!-- BEGIN:AUTOGEN hark_01_overview_stack -->
## Technology Stack

Hark is a desktop app with no web infrastructure: no server, database service, auth service, or hosting platform ([README: Tech stack](../README.md#tech-stack)). The implementation is one Cargo workspace ([Cargo.toml:1-20](../Cargo.toml#L1-L20)):

| Layer | Choice | Source |
|---|---|---|
| Language / process model | Rust; single process, UI on main thread, pipeline on worker threads | ([README: Tech stack](../README.md#tech-stack), [CLAUDE.md:11](../CLAUDE.md#L11)) |
| Audio | `cpal`; device-rate capture, ring buffer, and per-clip 16 kHz mono resampling; a live stream is resampled straight to the provider's rate (24 kHz for OpenAI) | ([README.md](../README.md#tech-stack), [CLAUDE.md](../CLAUDE.md#stack)) |
| Push-to-talk | `WH_KEYBOARD_LL` on Windows, CGEventTap on macOS and evdev on Linux | ([README.md](../README.md#tech-stack), [hark-hotkey/lib.rs](../crates/hark-hotkey/src/lib.rs)) |
| STT (cloud, primary) | Deepgram, Whisper-family OpenAI-compatible endpoints, OpenAI `gpt-transcribe` or `gpt-live-transcribe` (`[provider] live = true`), and Gemini Live (`gemini-transcribe-live-1`) | ([README: Tech stack](../README.md#tech-stack), [CLAUDE.md:14](../CLAUDE.md#L14)) |
| STT (on-device, optional) | `hark-local-stt`: sherpa-onnx Parakeet behind the `engine` feature, enabled by `hark-app`'s default `local-engine` feature. Opt-in at runtime via `[local_stt] mode` (Off / Backup / Primary) | ([hark-app/Cargo.toml:197-198](../crates/hark-app/Cargo.toml#L197-L198), [hark-local-stt/Cargo.toml:24-34](../crates/hark-local-stt/Cargo.toml#L24-L34), [hark-config/src/local.rs:11-23](../crates/hark-config/src/local.rs#L11-L23)) |
| STT transport | Blocking `reqwest` batch adapters plus a private current-thread Tokio/WebSocket runtime inside each live adapter (Gemini Live, OpenAI live); all share `hark-crypto`'s TLS 1.3-only `aws-lc-rs` provider preferring hybrid post-quantum key exchange (`X25519MLKEM768`, `SECP256R1MLKEM768`), 256-bit AEAD suites, and compiled-in Mozilla roots | ([README: Tech stack](../README.md#tech-stack), [CLAUDE.md:16](../CLAUDE.md#L16), [hark-crypto/src/tls.rs](../crates/hark-crypto/src/tls.rs)) |
| Cryptography | `hark-crypto` (`aws-lc-rs`): hybrid PQ TLS 1.3, 256-bit AES-256-GCM + HKDF-SHA512 at-rest encryption for `hark.db` and `HARKENC1` meeting audio, and FIPS 204 ML-DSA-87 release signing (`hark-pq-sign`) / verification | ([hark-crypto/src/lib.rs](../crates/hark-crypto/src/lib.rs), [CLAUDE.md:17](../CLAUDE.md#L17)) |
| Text processing | Spellbook correction, exact/fuzzy invocation matching, and optional cleanup voices | ([README: Tech stack](../README.md#tech-stack), [CLAUDE.md:18-20](../CLAUDE.md#L18-L20)) |
| Injection | Clipboard paste with restoration and a typing fallback. Linux leaves image offers intact. Wayland needs one stable seat and uses a shared 500 ms deadline for the clipboard owner's data transfers in a snapshot. | [Offer checks](../crates/hark-inject/src/clipboard_arboard/offer.rs#L41-L65), [seat](../crates/hark-inject/src/clipboard_arboard/offer.rs#L97-L108), [snapshot](../crates/hark-inject/src/clipboard_arboard/wayland.rs#L14-L29), [fallback](../crates/hark-inject/src/lib.rs#L74-L91) |
| Tray + UI | `tray-icon` + `eframe`/`egui` (native, no webview) | ([README: Tech stack](../README.md#tech-stack), [CLAUDE.md:22](../CLAUDE.md#L22)) |
| Persistence | `rusqlite` (AES-256-GCM encrypted user text + numeric stats), encrypted meeting audio (`HARKENC1`), TOML, and the operating-system keychain (API keys + 256-bit `storage-master-key`) | ([README: Tech stack](../README.md#tech-stack), [CLAUDE.md:23](../CLAUDE.md#L23)) |

The workspace requires Rust 1.100 or later. CI and packaging use stable Rust ([Cargo.toml:28-31](../Cargo.toml#L28-L31)). The dev profile keeps line tables for the workspace crates only, drops debug info for dependencies, and optimizes the six audio-math crates used by tests ([Cargo.toml:33-52](../Cargo.toml#L33-L52)).

The desktop version comes from Cargo and must match `package.json`. Run `npm test` for the repository scripts and installer tests. Separate checks cover agent configuration and documentation ([Cargo.toml:23-30](../Cargo.toml#L23-L30), [package.json:6-17](../package.json#L6-L17)).

Sources: [README: Tech stack](../README.md#tech-stack), [CLAUDE.md:9-22](../CLAUDE.md#L9-L22), [Cargo.toml:1-31](../Cargo.toml#L1-L31)
<!-- END:AUTOGEN hark_01_overview_stack -->

---

<!-- BEGIN:AUTOGEN hark_01_overview_layout -->
## Crate Layout

Hark is one Cargo workspace with 17 member crates and one application binary ([Cargo.toml:1-21](../Cargo.toml#L1-L21)). The crates fall into ten responsibility groups:

| Area | Crates | Responsibility |
|---|---|---|
| Shell | `hark-app`, `hark-single-instance` | A manual second launch or macOS reopen shows History. On Windows, if mutex creation is denied, Hark checks for the existing mutex with minimal access before yielding to the other instance ([app.rs:498-521](../crates/hark-app/src/app.rs#L498-L521), [macos.rs:26-52](../crates/hark-app/src/macos.rs#L26-L52), [lib.rs:305-334](../crates/hark-single-instance/src/lib.rs#L305-L334)). |
| Input | `hark-hotkey`, `hark-audio` | Chord observation, continuous microphone capture, and (for meetings) per-process system-audio loopback, encrypted WAV spooling, and encrypted MP3 archiving (behind `hark-audio`'s default-on `mp3` feature) |
| Recognition | `hark-stt`, `hark-local-stt` | Cloud adapters over PQ TLS 1.3, live streaming, optional Parakeet decoding with pinned SHA-512 verification, and the meeting-only Deepgram/Gemini final passes |
| Text | `hark-spellbook`, `hark-voice` | Correction, invocations, cleanup, meeting-notes summarization with speaker tokens, and provider name guessing |
| Output | `hark-inject` | Clipboard and synthesized-key text injection |
| Orchestration | `hark-pipeline` | State machine, transport selection, retry/fallback, reporting, and (in `pipeline::meeting`) the meeting coordinator/live/finisher threads |
| Meetings | `hark-meeting` | Meeting logic: lifecycle state machine, live chunking, Me/Them transcript ordering, meeting auto-detection, speaker keys and the `Roster` that labels and colors them, on-device name guessing, the audio storage cap, and Share-menu export. Wired into `hark-app` on Windows, Linux and macOS 14.2+; see [Meetings](features/MEETINGS.md) |
| State | `hark-config`, `hark-keychain`, `hark-store` | Settings, OS keychain custody (API keys + 256-bit `storage-master-key`), AES-256-GCM encrypted history and meeting text, and numeric statistics ([store](../crates/hark-store/src/lib.rs#L286-L335), [encrypted fields](../crates/hark-store/src/crypto.rs#L17-L45)) |
| Cryptography | `hark-crypto` | Shared `aws-lc-rs` primitives: hybrid PQ TLS 1.3 policy, AES-256-GCM field AEAD & `HARKENC1` chunked streams, HKDF-SHA512 subkeys, and FIPS 204 ML-DSA-87 release signing (`hark-pq-sign`) and verification |
| Desktop integration | `hark-autostart`, `hark-update` | Login startup and platform update behavior with OS native + ML-DSA-87 verification |

```mermaid
graph TD
    Hotkey["hark-hotkey"] --> Pipeline["hark-pipeline"]
    Audio["hark-audio"] --> Pipeline
    Config["hark-config"] --> Pipeline
    Pipeline --> Stt["cloud or local STT"]
    Stt --> Spellbook["spellbook + invocations"]
    Spellbook --> Voice["hark-voice"]
    Voice --> Inject["hark-inject"]
    Inject -->|"result"| Pump["App event pump"]
    Keychain["hark-keychain"] --> Stt
    Keychain --> Voice
    App["hark-app"] --> Pipeline
    App --> Pump
    Pump -->|"when available"| Store["hark-store"]
    Autostart["hark-autostart"] --> App
    Update["hark-update"] --> App
```

`config/` holds the shipped TOML defaults, `keys/` holds trusted ML-DSA-87 release public keys, and `installer/` and `packaging/` contain platform distribution assets ([README: Project structure](../README.md#project-structure)).

Sources: [Cargo.toml:1-20](../Cargo.toml#L1-L20), [README: Project structure](../README.md#project-structure)
<!-- END:AUTOGEN hark_01_overview_layout -->

---

<!-- BEGIN:AUTOGEN hark_01_overview_hotpath -->
## The Hot Path

The release-to-inject flow is the app's latency-critical path. Capture begins before the user speaks, and a live adapter (Gemini Live, or OpenAI with Live transcribe on) may upload audio during the hold; all network, recognition, correction, cleanup, and injection work remains off the UI thread ([README: Architecture](../README.md#architecture), [CLAUDE.md:26-30](../CLAUDE.md#L26-L30)):

```mermaid
graph TD
    KeyDown["Key Down"] --> RingBuffer["cpal Ring Buffer + Pre-roll"]
    RingBuffer --> Live{"Live session?"}
    Live -->|"Yes"| Stream["Stream during hold"]
    Live -->|"No"| KeyUp["Key Up + Tail"]
    Stream --> KeyUp
    KeyUp --> Recognize["Finish live or batch STT"]
    Recognize --> Correct["Correct spellbook terms"]
    Correct --> Invoke{"Invocation fired?"}
    Invoke -->|"Yes"| Verbatim["Inject verbatim expansion"]
    Invoke -->|"No"| Cleanup["Optional cleanup"]
    Cleanup --> Inject["Inject at cursor"]
    Verbatim --> Delivered["Text delivered"]
    Inject --> Delivered
    Delivered -->|"storage available"| History["Update stats and history"]
```

- Key-down marks the capture window and, for Gemini Live or OpenAI Live transcribe, opens the single-use session that streams while the chord is held ([README: Architecture](../README.md#architecture)).
- Key-up appends the configured tail, then either finalizes the live turn or sends the preserved finished clip through a batch adapter. A failed live attempt may replay the clip, but no dictation receives more than one retry or replay ([README: Architecture](../README.md#architecture), [CLAUDE.md:30](../CLAUDE.md#L30)).
- The spellbook corrects the transcript before invocation matching. A fired invocation injects its expansion verbatim and bypasses cleanup ([README: Architecture](../README.md#architecture)).
- Non-invocation text may receive optional provider cleanup before clipboard injection; provider-cleaned Gemini output is not cleaned twice ([README: Architecture](../README.md#architecture), [README: Privacy](../README.md#privacy)).
- After insertion, the app sends a record to the storage worker if available. Disabling history capture still allows numeric statistics. A failed paste can leave a recoverable History row without increasing counters ([pipeline.rs:722-776](../crates/hark-app/src/pipeline.rs#L722-L776), [storage/mod.rs:342-363](../crates/hark-app/src/storage/mod.rs#L342-L363)).

Sources: [README: Architecture](../README.md#architecture), [CLAUDE.md:26-30](../CLAUDE.md#L26-L30)
<!-- END:AUTOGEN hark_01_overview_hotpath -->

---

<!-- BEGIN:AUTOGEN hark_01_overview_navigate -->
## Where to Start

| Goal | Start Here |
|---|---|
| Give an AI agent the fastest safe orientation, including the workspace gates (tests run as `cargo test --workspace --lib --bins --tests`) | [Agent Guide](../AGENTS.md) |
| Pick a Claude subagent and see when delegating to it is worth it | [Agent Registry](../AGENT-REGISTRY.md) |
| Inspect generated Google Antigravity workspace configuration | [Antigravity Config](../.agents/README.md) |
| Understand process/thread structure and the pipeline in depth | [Architecture](core/ARCHITECTURE.md) |
| Install or build the app locally | [Getting Started](GETTING_STARTED.md) |
| Look up a domain term or acronym | [Glossary](GLOSSARY.md) |
| Dictate without holding the keys | [Hands-free dictation](features/AUDIO_CAPTURE.md#hands-free-dictation) |
| Give an app its own voice | [Voice per app](features/VOICE_CLEANUP.md#voice-per-app) |
| Understand settings, defaults, and the BYOK keychain | [Configuration and Secrets](core/CONFIGURATION.md) |
| Understand the SQLite history/stats schema | [Data Storage](core/DATA_STORAGE.md) |
| Understand a specific pipeline stage (audio, STT, spellbook, cleanup, injection) | see the `features/` pages |

Sources: navigation curated by doc-sync from [`Docs/_toc.yaml`](_toc.yaml)
<!-- END:AUTOGEN hark_01_overview_navigate -->

Before deleting a test, check the *Regression tests to keep* list on the page for
its area. Those tests caught or came from real bugs ([Glossary](GLOSSARY.md#testing)).

---
</content>
