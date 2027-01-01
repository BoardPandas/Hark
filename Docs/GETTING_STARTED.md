<!-- PAGE_ID: hark_03_getting_started -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [README.md:3](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L3)
- [README.md:59-63](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L59-L63)
- [README.md:67-79](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L67-L79)
- [README.md:81-94](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L81-L94)
- [Cargo.toml:19-27](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/Cargo.toml#L19-L27)
- [config/default-config.toml:9-22](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/config/default-config.toml#L9-L22)

</details>

# Getting Started

> **Related Pages**: [Overview](OVERVIEW.md), [Configuration and Secrets](core/CONFIGURATION.md), [Release and Packaging](operations/RELEASE_AND_PACKAGING.md)

---

<!-- BEGIN:AUTOGEN hark_03_getting_started_prerequisites -->
## Prerequisites

For dictation, choose a cloud provider and enter your key under **Settings → Dictation → Speech to text**, or download Parakeet and select **Primary**. Primary also handles live meeting transcription locally. To keep meeting content on-device, choose **Keep the Me / Them transcript only** and turn off **Write notes and guess speaker names after the call** in **Settings → Meetings**. A manual re-run still uploads audio to Deepgram ([README.md:220-230](../README.md#L220-L230), [meetings.rs:114-122](../crates/hark-app/src/ui/settings/meetings.rs#L114-L122), [meetings.rs:256-270](../crates/hark-app/src/ui/settings/meetings.rs#L256-L270), [detail.rs:417-433](../crates/hark-app/src/ui/meetings/detail.rs#L417-L433)).

Building from source requires the tools below.

| Requirement | Details |
|---|---|
| Rust toolchain | Stable Rust via [rustup](https://rustup.rs), providing `cargo`, `rustfmt`, and `clippy` ([README: Prerequisites](../README.md#prerequisites)) |
| Minimum Rust version | The workspace requires Rust `1.100` or newer. Use the current stable toolchain to match CI ([Cargo.toml:23-31](../Cargo.toml#L23-L31)). |
| Platform build tools | Use Xcode command-line tools on macOS or MSVC on Windows. Linux needs ALSA, GTK, AppIndicator, X11/XKB and PipeWire headers even if you never record a meeting. Install the PipeWire modules for tests without a desktop audio session ([Linux package lists](../README.md#L85-L98)). |

The default Cargo dev and test profiles optimize selected audio dependencies (`aec3`, `rubato`, `rustfft`, Symphonia, and LAME). A clean build spends more time compiling those dependencies, and later test runs reuse the compiled libraries. Hark's own crates retain the default debuggable build. ([Cargo.toml:36-46](../Cargo.toml#L36-L46))

Sources: [README: Features](../README.md#features), [README: Prerequisites](../README.md#prerequisites), [Cargo.toml:23-33](../Cargo.toml#L23-L33)
<!-- END:AUTOGEN hark_03_getting_started_prerequisites -->

---

<!-- BEGIN:AUTOGEN hark_03_getting_started_install -->
## Install on Windows

The simplest way to run Hark on Windows is the signed setup executable published with each release.

- Download `Hark-<version>-windows-x64-setup.exe` from the [Releases page](https://github.com/BoardPandas/Hark/releases/latest) and run it ([README: Install (Windows)](../README.md#install-windows)).
- The installer runs per-user with no admin prompt, and installs to `%LOCALAPPDATA%\Programs\Hark` ([README: Install (Windows)](../README.md#install-windows)).
- Setup adds a Start Menu shortcut. Fresh installs start hidden at sign-in by default. **Settings → General → Launch Hark at startup** survives upgrades. If you reinstall with saved settings, open Hark once to apply them ([README.md:104-111](../README.md#L104-L111), [hark.iss:98-108](../installer/hark.iss#L98-L108), [hark.iss:139-150](../installer/hark.iss#L139-L150)).
- The installer is the **only** Windows download. A portable `Hark-<version>-windows-x64.exe` used to be attached to each release and no longer is: it produced an install Windows had no record of — no entry in Add or remove programs, no upgrade path — and it was also the file the in-app updater installed over itself ([README: Install (Windows)](../README.md#install-windows)).
- To remove Hark, use **Add or remove programs**; settings and history in `%APPDATA%\hark` are left in place ([README: Install (Windows)](../README.md#install-windows)).

## Install or upgrade on Linux

Download the new package from [Releases](https://github.com/BoardPandas/Hark/releases/latest) for each upgrade. The download adds no package repository. In the download directory, replace `VERSION` with the version in the filename and run the command for your distribution ([LINUX.md:7-27](../packaging/LINUX.md#L7-L27), [upgrade steps](../packaging/LINUX.md#L98-L109)).

```bash
sudo apt install ./Hark-VERSION-linux-x64.deb          # Debian, Ubuntu, Mint, Pop!_OS
sudo dnf install ./Hark-VERSION-linux-x64.rpm          # Fedora, RHEL
sudo zypper install ./Hark-VERSION-linux-x64.rpm       # openSUSE
sudo pacman -U ./Hark-VERSION-linux-x64.pkg.tar.zst    # Arch, Manjaro, EndeavourOS
```

On first install, run `sudo usermod -aG input $USER` to grant input-device access for shortcuts and pasting. Log out and back in, then check that `id -nG` lists `input` ([LINUX.md:29-53](../packaging/LINUX.md#L29-L53)).

## Set up Meetings

On Windows, macOS 14.2+ and Linux, start a meeting manually, accept a detected-call prompt or configure **Settings → Meetings → Start / stop shortcut**. Check **Other people's audio** before recording. Manual starts and unresolved apps can capture unrelated playback. On Windows either setting can capture the entire output device. Linux can fall back to the default output when the app has no playback stream at startup ([meetings.rs:74-105](../crates/hark-app/src/ui/settings/meetings.rs#L74-L105), [meetings.rs:180-202](../crates/hark-app/src/ui/settings/meetings.rs#L180-L202)).

The default **Ask me** setting offers to record. **Start taking notes on its own** starts detected calls automatically. The default audio limit is 5 GiB. Protected recordings can temporarily push usage above it. With retained audio, **Re-run final pass** requests another Deepgram transcription after confirmation. After saving the new transcript, Hark can guess speakers again and refresh notes if enabled ([meeting defaults](../crates/hark-config/src/meeting.rs#L125-L138), [retention](core/DATA_STORAGE.md#retention-and-pruning), [rerun.rs:60-114](../crates/hark-pipeline/src/meeting/rerun.rs#L60-L114)).

For automatic post-call refinement, Settings > Meetings also offers **Use Gemini after the call**. Add your Gemini key and choose its model. Remote speaker numbers restart every five minutes. If Gemini skips a window with a live or saved line on that channel, Hark keeps the previous transcript. The manual re-run still uses Deepgram ([Gemini processing and deletion](features/MEETINGS.md#gemini-files-final-pass), [saved line checks](../crates/hark-app/src/storage/meetings.rs#L308-L348)).

For speaker playback, optionally enable **Reduce speaker echo** in Settings →
Meetings and save before starting the next meeting. It defaults off and filters
only the microphone recording and its live transcript. Leave it off with
headphones, or turn it off if the local voice sounds distorted. It uses only the
captured playback reference; actual speakerphone quality remains unverified
([behavior and limits](features/MEETINGS.md#reduce-speaker-echo)).

The meeting detail view's **Share** menu can save Markdown/text, SRT/VTT subtitles, a Word document, or audio. **Save an excerpt with audio** lets you choose transcript lines or a time range and writes audio plus matching text; **Share with Windows** opens the native chooser for meeting text ([sharing details](features/MEETINGS.md#sharing-and-export)).

Sources: [Windows and Linux installation](../README.md#L102-L158), [Linux updates](../packaging/LINUX.md#L98-L109), [meeting controls](../crates/hark-app/src/ui/settings/meetings.rs#L180-L202)
<!-- END:AUTOGEN hark_03_getting_started_install -->

---

<!-- BEGIN:AUTOGEN hark_03_getting_started_build -->
## Build from Source

Building from source needs `git`, stable Rust, and the platform packages from Prerequisites (`cmake` and `clang` are also used by `aws-lc-sys` inside `hark-crypto` and by `libspa-sys`/`pipewire-sys` on Linux). Model weights are not downloaded by the build; the optional local model is an explicit in-app download verified with SHA-512 digests.

```bash
git clone <this-repo> Hark
cd Hark

cargo build
cargo run

# Add a provider key in Settings -> Dictation -> Speech to text, or turn on
# "Use on-device transcription" there, choose Primary, and download the model.
```

Sources: [README: Build from source](../README.md#build-from-source), [README: On-device transcription](../README.md#on-device-transcription)
<!-- END:AUTOGEN hark_03_getting_started_build -->

---

<!-- BEGIN:AUTOGEN hark_03_getting_started_firstrun -->
## First-Run Setup

On first run, Hark prompts for a speech-to-text provider key in Settings; the key is written to the OS keychain and is never persisted to `config.toml` ([README.md:62](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L62); [config/default-config.toml:9-11](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/config/default-config.toml#L9-L11)).

The `[provider]` block in the default config selects which adapter handles transcription:

```toml
[provider]
kind = "deepgram"    # deepgram | openai | gemini | openai-compatible
# base_url and model default per kind:
#   deepgram -> https://api.deepgram.com, nova-3
#   openai   -> https://api.openai.com/v1, gpt-transcribe
#   gemini   -> Live API WebSocket, gemini-transcribe-live-1
# "openai-compatible" is the escape hatch for any other server speaking the
# multipart /audio/transcriptions contract; it requires an explicit base_url.
# ...
# OpenAI only. true streams to gpt-live-transcribe while you hold the key, so
# only the tail is left after release; billed per audio minute, about 4x
# gpt-transcribe. Same key as OpenAI. A pinned model is kept for when it is off.
# live = false
```

Each `kind` carries its own default endpoint and model, and `openai-compatible` is the escape hatch for any other server speaking the same multipart contract, at the cost of requiring an explicit `base_url` ([config/default-config.toml:13-20](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/config/default-config.toml#L13-L20)):

| `kind` | Default `base_url` | Default `model` |
|---|---|---|
| `deepgram` | `https://api.deepgram.com` | `nova-3` |
| `openai` | `https://api.openai.com/v1` | `gpt-transcribe` |
| `gemini` | Live API WebSocket (fixed host) | `gemini-transcribe-live-1` |
| `openai-compatible` | none, must be set explicitly | none, must be set explicitly |

The sample file also shows `[voice]` and the `[[voice.apps]]` rules that give one app its own voice. [Voice per app](features/VOICE_CLEANUP.md#voice-per-app) explains them ([default-config.toml](../config/default-config.toml)).

Gemini and OpenAI with **Live transcribe** enabled stream audio while you hold the shortcut. If the stream fails or the hold exceeds the configured limit, Hark can [replay a finished clip](../crates/hark-pipeline/src/stream.rs) on release. For long holds only the most recent configured window is replayed. See [Transcription](features/TRANSCRIPTION.md#openai-live-transcribe) for provider details. On a quiet microphone, batch transcription may work better because it normalizes the whole clip before sending it.

Older Groq configurations load as `openai-compatible` with Groq's URL and model. Hark copies the old key only into an empty destination and skips a destination marked as explicitly cleared ([keychain/lib.rs:205-218](../crates/hark-keychain/src/lib.rs#L205-L218), [keychain/lib.rs:234-251](../crates/hark-keychain/src/lib.rs#L234-L251)).

Sources: [config/default-config.toml:9-22](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/config/default-config.toml#L9-L22), [config/default-config.toml:23-52](../config/default-config.toml#L23-L52)
After setup, Home shows your real shortcut and recent dictations. To talk without holding the keys, turn on **Settings → Audio & shortcut → Double-tap to talk hands-free**. To change text you already wrote, set an **Edit selected text** shortcut in the same place, then [select text and say what to change](features/VOICE_CLEANUP.md#editing-selected-text). To have Hark suggest names it keeps getting wrong, turn on [Spellbook suggestions](features/SPELLBOOK.md#suggested-terms) under **Settings → Privacy**. To insert the last dictation again, release all keys of the paste-last shortcut while Hark is idle. Hark adds **V** to the push-to-talk chord automatically when that combination is safe and available. You can edit or clear the shortcut in Settings ([hotkey.rs:35-43](../crates/hark-config/src/hotkey.rs#L35-L43), [chord.rs:98-109](../crates/hark-hotkey/src/edges/chord.rs#L98-L109), [input.rs:71-158](../crates/hark-pipeline/src/input.rs#L71-L158)). Use the top appearance picker for System, Light, Dark, Solarized Light, Solarized Dark, or Parchment; the choice applies immediately. Open Insights for 7/30/90-day local usage views. App-name tracking and word/phrase analysis are separate opt-ins under Settings → Privacy and take effect after Save. Disabling history capture does not disable numeric Insights; use Reset stats to remove numeric details and lifetime totals ([UI guide](features/DESKTOP_UI.md), [settings](core/CONFIGURATION.md)).
<!-- END:AUTOGEN hark_03_getting_started_firstrun -->

---

<!-- BEGIN:AUTOGEN hark_03_getting_started_dev -->
## Development Workflow

Local development uses the same rustup toolchain called out in Prerequisites: `cargo` for building, `rustfmt` for formatting, and `clippy` for linting ([README.md:61](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L61)).

- Build and run day-to-day with `cargo build` / `cargo run`, the same commands used for a from-source install ([README.md:87-88](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L87-L88)).
- Debug builds carry line tables for Hark's own crates and no debug info for dependencies, so backtraces keep file and line numbers while the build directory stays small. To step through code in a debugger, build once with `CARGO_PROFILE_DEV_DEBUG=full cargo build` ([Cargo.toml:33-52](../Cargo.toml#L33-L52)).
- Validate microphone permissions, shortcuts, injection and distribution on the corresponding Windows, macOS or Linux system ([README.md:173](../README.md#L173)).
- Run `npm test` for the repository scripts and installer tests. Run `npm run check:claude` and `npm run check:docs` alongside the [Rust checks](../AGENTS.md#verification) before submitting a change ([package.json:6-14](../package.json#L6-L14)).
- Coding-agent tooling is indexed in two files: `instructions.md` for skill triggers and `AGENT-REGISTRY.md` for the subagents ([CLAUDE.md:154](../CLAUDE.md#L154)); `CLAUDE.md` says when delegating to one is worth it ([CLAUDE.md:69](../CLAUDE.md#L69)).

Sources: [CLAUDE.md:54](../CLAUDE.md#L54), [CLAUDE.md:69](../CLAUDE.md#L69), [CLAUDE.md:88-94](../CLAUDE.md#L88-L94), [CLAUDE.md:154](../CLAUDE.md#L154), [README.md:61](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L61), [README.md:87-88](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L87-L88), [README.md:94](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/README.md#L94)
<!-- END:AUTOGEN hark_03_getting_started_dev -->

---

<!-- BEGIN:AUTOGEN hark_03_getting_started_next -->
## Where to Go Next

| Page | What it covers |
|---|---|
| [Configuration and Secrets](core/CONFIGURATION.md) | The full TOML settings schema, defaults, override order, and how the BYOK key lives in the OS keychain |
| [Architecture](core/ARCHITECTURE.md) | The main-thread/worker-thread process model and the release-to-inject pipeline |
| [Transcription (STT Providers)](features/TRANSCRIPTION.md) | Batch and live provider traits, Deepgram, OpenAI-compatible, gpt-transcribe, and Gemini Live |
| [On-Device STT](features/ON_DEVICE_STT.md) | Optional Parakeet model, downloads, and local-primary/cloud-backup modes |
| [Meetings](features/MEETINGS.md) | Recording on Windows, macOS 14.2+ and Linux, live transcripts, notes, audio retention and sharing ([README.md:14](../README.md#L14)) |
<!-- END:AUTOGEN hark_03_getting_started_next -->

---

## Mac setup

The Mac build targets macOS 14.2+ on Apple Silicon (ARM64) only. Use the [Mac build and distribution instructions](../packaging/macos/README.md), install `Hark.app` in Applications, then grant Microphone, Input Monitoring and Accessibility from Hark’s Settings → General → Permissions. Retry dictation after changing access, or restart when macOS requires it. The default held shortcut is Control + Command. System-audio recording for meetings has a separate permission; browser call-title detection may also require Screen Recording. Development bundles are ad-hoc signed; distributed releases need Developer ID signing and notarization.
