<!-- PAGE_ID: hark_04_configuration -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-config/src/lib.rs](../../crates/hark-config/src/lib.rs)
- [crates/hark-config/src/load_save.rs](../../crates/hark-config/src/load_save.rs)
- [crates/hark-config/src/provider.rs](../../crates/hark-config/src/provider.rs)
- [crates/hark-config/src/hotkey.rs](../../crates/hark-config/src/hotkey.rs), [audio.rs](../../crates/hark-config/src/audio.rs), [inject.rs](../../crates/hark-config/src/inject.rs), [spellbook.rs](../../crates/hark-config/src/spellbook.rs), [history.rs](../../crates/hark-config/src/history.rs), [insights.rs](../../crates/hark-config/src/insights.rs), [updates.rs](../../crates/hark-config/src/updates.rs), [startup.rs](../../crates/hark-config/src/startup.rs), [general.rs](../../crates/hark-config/src/general.rs), [output.rs](../../crates/hark-config/src/output.rs)
- [crates/hark-config/src/groq_migration.rs](../../crates/hark-config/src/groq_migration.rs)
- [crates/hark-config/src/voice.rs:11-336](../../crates/hark-config/src/voice.rs#L11-L336)
- [crates/hark-keychain/src/lib.rs:18-302](../../crates/hark-keychain/src/lib.rs#L18-L302)
- [config/default-config.toml:1-48](../../config/default-config.toml#L1-L48)
- [crates/hark-config/src/meeting.rs](../../crates/hark-config/src/meeting.rs)
- [config/default-config.toml:85-122](../../config/default-config.toml#L85-L122)

</details>

# Configuration and Secrets

> **Related Pages**: [Overview](../OVERVIEW.md), [Data Storage](DATA_STORAGE.md), [Voice Cleanup](../features/VOICE_CLEANUP.md)

---

<!-- BEGIN:AUTOGEN hark_04_configuration_layers -->
## Configuration Layers

Hark reads `config.toml` over compiled defaults. API and storage keys resolve separately through the environment and OS keychain ([lib.rs:1-9](../../crates/hark-config/src/lib.rs#L1-L9), [keychain/lib.rs:18-36](../../crates/hark-keychain/src/lib.rs#L18-L36)).

| Layer | Source | Override order |
|---|---|---|
| Defaults | `Default` impls on each settings struct | lowest |
| Config file | `config.toml` (per-OS path, see [File Locations](#file-locations)) | medium |
| Environment | `HARK_STT_KEY`, `HARK_CLEANUP_KEY`, `HARK_STORAGE_KEY`, `HARK_STORAGE_LEGACY_KEYS` (keys only, dev/CI/rotation path) | highest |

Missing fields inherit defaults and unknown fields are tolerated. Only an absent file is treated as a first run. See [Load and Save](#load-and-save) for unreadable files and recovery copies ([load_save.rs:15-19](../../crates/hark-config/src/load_save.rs#L15-L19), [load_save.rs:195-212](../../crates/hark-config/src/load_save.rs#L195-L212)).

Blank environment overrides count as unset, so an empty `HARK_STT_KEY` still allows Hark to read the stored provider key ([keychain/lib.rs:177-214](../../crates/hark-keychain/src/lib.rs#L177-L214)).

```toml
# config/default-config.toml:9-11
# API keys NEVER live in this file. Set the HARK_STT_KEY environment
# variable (dev), or store a key in the OS keychain under service "hark"
# with the provider label as the account name (e.g. "deepgram").
```

Sources: [lib.rs:1-9](../../crates/hark-config/src/lib.rs#L1-L9), [load_save.rs:7-94](../../crates/hark-config/src/load_save.rs#L7-L94), [default-config.toml:1-11](../../config/default-config.toml#L1-L11)
<!-- END:AUTOGEN hark_04_configuration_layers -->

---

<!-- BEGIN:AUTOGEN hark_04_configuration_schema -->
## Settings Schema

The `Settings` struct is the single source of truth for the config schema; every section below is a field on it, each with its own `Default` impl ([lib.rs:126-175](../../crates/hark-config/src/lib.rs#L126-L175)). Saving re-serializes the full struct, so unknown keys a user hand-added are dropped once the schema is additive ([lib.rs:7-9](../../crates/hark-config/src/lib.rs#L7-L9)).

The crate is one module per section. `lib.rs` keeps the `Settings` struct, the schema version, cross-field validation and the default paths. `load_save.rs` holds the loader, the migration backup and the saver. Each section's struct and defaults sit in a file named after it: `provider.rs`, `hotkey.rs`, `audio.rs`, `inject.rs`, `spellbook.rs`, `history.rs`, `insights.rs`, `updates.rs`, `startup.rs`, `general.rs` and `output.rs`, beside the older `voice.rs`, `local.rs`, `meeting.rs`, `invocations.rs` and `groq_migration.rs`. The public names are unchanged: `lib.rs` re-exports every type, so `hark_config::Provider` still resolves ([lib.rs:11-46](../../crates/hark-config/src/lib.rs#L11-L46)).

| Section | Key | Type | Default | Meaning |
|---|---|---|---|---|
| top-level | `version` | `u32` | `7` (`CONFIG_VERSION`) | Schema stamp written on save; older versions migrate with a backup on load ([lib.rs:52-74](../../crates/hark-config/src/lib.rs#L52-L74)) |
| `[provider]` | `kind` | enum | `"deepgram"` | STT provider: `deepgram` \| `openai` \| `gemini` \| `openai-compatible`. `groq` is no longer a kind; schema 7 migrates it (see [Groq Retirement](#groq-retirement-schema-7)) ([provider.rs:3-30](../../crates/hark-config/src/provider.rs#L3-L30)) |
| `[provider]` | `base_url` | `Option<String>` | per-kind (e.g. `https://api.deepgram.com`) | Required explicit for `openai-compatible` ([provider.rs:36-38](../../crates/hark-config/src/provider.rs#L36-L38), [provider.rs:105-121](../../crates/hark-config/src/provider.rs#L105-L121)) |
| `[provider]` | `model` | `Option<String>` | per-kind (e.g. `nova-3`) | Resolved model name sent in the request ([provider.rs:39-41](../../crates/hark-config/src/provider.rs#L39-L41), [provider.rs:122-140](../../crates/hark-config/src/provider.rs#L122-L140)) |
| `[provider]` | `live_mode` | enum | `"verbatim"` | Gemini only: `verbatim` (literal transcript, then the cleanup voice) \| `smart` (Gemini tidies in the same call; the voice does not run) ([provider.rs:42-45](../../crates/hark-config/src/provider.rs#L42-L45), [provider.rs:74-91](../../crates/hark-config/src/provider.rs#L74-L91)) |
| `[provider]` | `live` | `bool` | `false` | OpenAI only, ignored by every other kind: **Live transcribe**. `true` streams to `gpt-live-transcribe` over OpenAI's realtime WebSocket while the key is held, with the same `openai` key. Billed per audio minute, about 4× gpt-transcribe ($0.017/min vs $0.0045/min). Not written when `false`. A `gpt-live-*` `model` turns it on too; a pinned batch `model` is kept and comes back when it is off. Dictation only: a failed or empty stream falls back to gpt-transcribe over REST, and meeting live-transcript chunks always use the batch route ([provider.rs:46-61](../../crates/hark-config/src/provider.rs#L46-L61), [provider.rs:159-183](../../crates/hark-config/src/provider.rs#L159-L183), [Transcription](../features/TRANSCRIPTION.md#openai-live-transcribe)) |
| `[hotkey]` | `ptt_key` | `String` | `"LCtrl+LWin"` | `"+"`-joined chord; hold all keys to record, release any to stop ([hotkey.rs](../../crates/hark-config/src/hotkey.rs)) |
| `[hotkey]` | `paste_last_key` | `Option<String>` | `None` (follows `ptt_key + V`) | Optional chord to re-paste the last dictation without overwriting the clipboard; omit to follow `ptt_key + V` (e.g. `LCtrl+LWin+V`), set to `""` to disable, or set any custom chord ([hotkey.rs](../../crates/hark-config/src/hotkey.rs)) |
| `[audio]` | `input_device` | `Option<String>` | `None` | cpal device name; `None` or a stale name falls back to the OS default mic ([audio.rs:6-10](../../crates/hark-config/src/audio.rs#L6-L10)) |
| `[audio]` | `preroll_ms` | `u32` | `300` | Audio kept from before the chord registers ([audio.rs:11-12](../../crates/hark-config/src/audio.rs#L11-L12)) |
| `[audio]` | `tail_ms` | `u32` | `150` | Audio kept after release; adds directly to release-to-inject latency ([audio.rs:13-15](../../crates/hark-config/src/audio.rs#L13-L15)) |
| `[audio]` | `max_hold_s` | `u32` | `120` | Max hold; on exceed, transcribe what's captured so far ([audio.rs:16-17](../../crates/hark-config/src/audio.rs#L16-L17)) |
| `[audio]` | `min_speech_ms` | `u32` | `250` | Holds shorter than this are dropped, no network request ([audio.rs:18-19](../../crates/hark-config/src/audio.rs#L18-L19)) |
| `[audio]` | `silence_rms` | `f32` | `0.01` | Clips below this RMS are dropped, no network request ([audio.rs:20-24](../../crates/hark-config/src/audio.rs#L20-L24)) |
| `[inject]` | `strategy` | enum | `"clipboard"` | `clipboard` (stash/set/paste/restore) or `type` (character-by-character) ([inject.rs:3-16](../../crates/hark-config/src/inject.rs#L3-L16)) |
| `[inject]` | `set_paste_delay_ms` | `u64` | `50` | Delay between clipboard set and the synthesized paste ([inject.rs:17-20](../../crates/hark-config/src/inject.rs#L17-L20)) |
| `[inject]` | `paste_restore_delay_ms` | `u64` | `50` | Delay between paste and restoring the old clipboard ([inject.rs:21-22](../../crates/hark-config/src/inject.rs#L21-L22)) |
| `[inject]` | `clipboard_retries` | `u32` | `8` | Bounded retries while another process holds the clipboard ([inject.rs:23-24](../../crates/hark-config/src/inject.rs#L23-L24)) |
| `[spellbook]` | `entries` | `Vec<SpellbookEntry>` | `[]` | Each entry has a canonical `term` and optional `aliases`. Loading folds legacy `terms` or `bias_terms` into the list ([spellbook.rs:12-21](../../crates/hark-config/src/spellbook.rs#L12-L21), [migration](../../crates/hark-config/src/spellbook.rs#L72-L81)) |
| `[voice]` | see [Voice Presets Config](#voice-presets-config) | | | |
| `[history]` | `capture` | `bool` | `true` | `false` stores no dictation content; lifetime counters and up to 366 days of numeric Insights still update ([history.rs:10-11](../../crates/hark-config/src/history.rs#L10-L11)) |
| `[history]` | `max_entries` | `u32` | `1000` | Keep at most this many newest entries (>= 1) ([history.rs:12-13](../../crates/hark-config/src/history.rs#L12-L13)) |
| `[history]` | `max_age_days` | `u32` | `90` | Delete entries older than this many days (>= 1) ([history.rs:14-15](../../crates/hark-config/src/history.rs#L14-L15)) |
| `[insights]` | `track_apps` | `bool` | `false` | Opt into one app-identity snapshot per dictation; no titles or continuous tracking. Best effort on Windows/macOS/local X11; unavailable on Wayland |
| `[insights]` | `analyze_text` | `bool` | `false` | Opt into local word/phrase analysis of retained transcripts; no provider requests or extra persisted text |
| `[updates]` | `check_on_startup` | `bool` | `true` | Check GitHub Releases once at startup and surface a banner ([updates.rs:3-18](../../crates/hark-config/src/updates.rs#L3-L18)) |
| `[startup]` | `launch_at_login` | `bool` | `true` | Source of truth for the OS startup entry; `hark-autostart` reconciles to it ([startup.rs:3-19](../../crates/hark-config/src/startup.rs#L3-L19)) |
| `[general]` | `always_on_top` | `bool` | `false` | Keep the main Hark window above other windows; applied at startup and after Save |
| `[general]` | `exit_on_close` | `bool` | `false` | Exit on the window's X instead of hiding in the tray. Close Program and tray Quit always exit |
| `[meeting]` | `enabled` | `bool` | `true` | Allows meeting capture when encrypted storage is available. Turning it back on cannot bypass the storage check ([meeting.rs:117-121](../../crates/hark-config/src/meeting.rs#L117-L121), [controller](../../crates/hark-app/src/meeting.rs#L101-L158)) |
| `[meeting]` | `toggle_key` | `Option<String>` | `None` | Optional global start/stop chord; blank in the UI clears it. Conflicts with push-to-talk are rejected ([meeting settings](../../crates/hark-config/src/meeting.rs), [validation](../../crates/hark-config/src/lib.rs#L178-L194)) |
| `[meeting]` | `mic_device` | `Option<String>` | `None` | cpal device name for "Me"; unset is automatic: the mic the call app is recording from (Windows), else the communications-default microphone ([meeting.rs](../../crates/hark-config/src/meeting.rs)) |
| `[meeting]` | `system_source` | enum | `"app"` | `app` (a detected meeting's own process tree) \| `all` (everything except Hark; always used for a manual start) ([meeting.rs](../../crates/hark-config/src/meeting.rs)) |
| `[meeting]` | `echo_cancellation` | `bool` | `false` | **Reduce speaker echo**: process only the microphone against captured playback, before recording and live transcription. Applies from the next meeting after Save ([meeting.rs](../../crates/hark-config/src/meeting.rs), [settings](../../crates/hark-app/src/ui/settings/meetings.rs)) |
| `[meeting]` | `final_pass` | enum | `"deepgram"` | `deepgram` (full stereo pass; about $0.52 per meeting hour, or $0.67 if the Spellbook has any terms), `gemini` (each track in five-minute windows), or `none` (keep live transcript). Missing keys do not change this choice ([meeting.rs](../../crates/hark-config/src/meeting.rs)) |
| `[meeting]` | `gemini_model` | `String` | `"gemini-3.8-flash"` | Independent Files final-pass model; blank values are rejected. Uses `HARK_GEMINI_KEY` or keychain account `gemini` ([settings](../../crates/hark-app/src/ui/settings/meetings.rs)) |
| `[meeting]` | `audio_cap_mb` | `u32` | `5120` | Circular storage cap for kept recordings, in MB; `0` deletes audio as soon as it is processed. Clamped to `0..=1_048_576` (1 TB) at load ([meeting.rs:134-148](../../crates/hark-config/src/meeting.rs#L134-L148), [clamp](../../crates/hark-config/src/meeting.rs#L185-L196)) |
| `[meeting]` | `compress_audio` | `bool` | `true` | Verify a stereo MP3 before removing the WAV files. See [archive recovery](DATA_STORAGE.md#meeting-audio-recovery) ([mp3.rs:225-277](../../crates/hark-audio/src/mp3.rs#L225-L277)) |
| `[meeting]` | `auto_detect` | enum | `"ask"` | `off` \| `ask` (non-modal prompt) \| `auto` (start silently; the tray/live indicator stay visible either way) ([meeting.rs](../../crates/hark-config/src/meeting.rs)) |
| `[meeting]` | `auto_stop_after_s` | `u32` | `15` | Stop once the detected app has released the mic this long; `0` disables auto-stop. The default was `60` until 0.50.3; the schema v2 -> v3 migration moves a saved `60` (the old default, written into every file) to `15` once, and leaves any other value alone. A manual start adopting a detected call follows its auto-stop; a manual start with no adopted call does not auto-stop ([meeting.rs](../../crates/hark-config/src/meeting.rs)) |
| `[meeting]` | `detect_apps` | `Option<Vec<String>>` | `None` | Override for the built-in app-match list; `None` uses `hark-meeting`'s defaults ([meeting.rs](../../crates/hark-config/src/meeting.rs)) |
| `[[invocations.entries]]` | `phrase` | `String` | `""` | Trigger phrase to listen for; also the entry's identity ([invocations.rs:43-48](../../crates/hark-config/src/invocations.rs#L43-L48)) |
| `[[invocations.entries]]` | `aliases` | `Vec<String>` | `[]` | Exact alternate transcriptions that fire the same invocation ([invocations.rs:49-53](../../crates/hark-config/src/invocations.rs#L49-L53)) |
| `[[invocations.entries]]` | `expansion` | `String` | `""` | Text injected byte for byte when the trigger fires ([invocations.rs:54-55](../../crates/hark-config/src/invocations.rs#L54-L55)) |
| `[[invocations.entries]]` | `scope` | enum | `"utterance"` | `utterance` (whole dictation) \| `anywhere` (spliced inline) ([invocations.rs:17-26](../../crates/hark-config/src/invocations.rs#L17-L26)) |

`[insights]` is additive within schema 6: older configurations omit it and receive both opt-ins as `false`; explicit values round-trip independently of history capture. Changes follow Settings' Save/Discard behavior. Turning app tracking off leaves previous numeric app labels until expiry or Reset stats. Text analysis needs retained history; disabling capture does not erase existing transcripts.

Appearance is intentionally outside `config.toml`. These preferences persist in egui memory (which eframe saves with the window state), apply immediately, and are independent of the settings draft:

| egui-memory key | Values | Default |
|---|---|---|
| `hark-appearance-v1` | `system`, `light`, `dark`, `solarized-light`, `solarized-dark`, `parchment` | The saved egui Light/Dark/System preference |
| `hark-lettering-v1` | `modern`, `wizard` | Unset: Wizard on Parchment, Modern elsewhere. Never written until the user ticks or unticks **Wizard lettering** |
| `hark-spellbook-view-v1`, `hark-invocations-view-v1` | `list`, `book` | `list` |

Each key is an `egui::Id::unique` hash of the string shown. egui 0.37 renamed `Id::new` to `Id::unique` without changing the hash, so values saved by 0.69.2 and earlier still load. An unknown value (from a newer build) keeps the default or derived value and never resets another preference; an older build reading `parchment` keeps Light ([appearance](../../crates/hark-app/src/theme/appearance.rs), [lettering](../../crates/hark-app/src/theme/lettering.rs), [book view](../../crates/hark-app/src/ui/book.rs), [privacy controls](../../crates/hark-app/src/ui/settings/preferences.rs)).

`[meeting]` is additive: it was added after `[local_stt]` and before `[[invocations.entries]]`, and a config file written before it existed loads unchanged, filling every key from `Meeting::default()` via `#[serde(default)]` ([meeting.rs](../../crates/hark-config/src/meeting.rs), [lib.rs:126-152](../../crates/hark-config/src/lib.rs#L126-L152)). An out-of-range `audio_cap_mb` is clamped in place with a logged warning rather than rejected outright, on the same "typo, not a reason to refuse to start" reasoning `Settings::from_toml` already applies to the spellbook migration ([meeting.rs](../../crates/hark-config/src/meeting.rs), [load_save.rs:40-54](../../crates/hark-config/src/load_save.rs#L40-L54)).

`invocations` is the last field on `Settings` ([lib.rs:149-152](../../crates/hark-config/src/lib.rs#L149-L152)). To keep hand-edited entries repairable in the UI, the pipeline skips unusable entries at startup (see [Invocations](../features/INVOCATIONS.md)) ([invocations.rs:1-11](../../crates/hark-config/src/invocations.rs#L1-L11)).

`Provider::resolved_base_url` and `resolved_model` fill in the per-kind defaults when the file leaves them unset ([provider.rs:104-141](../../crates/hark-config/src/provider.rs#L104-L141)):

```rust
// crates/hark-config/src/provider.rs:127-140
pub fn resolved_model(&self) -> String {
    if let Some(model) = &self.model {
        return model.clone();
    }
    match self.kind {
        ProviderKind::Deepgram => "nova-3",
        ProviderKind::Openai => "gpt-transcribe",
        ProviderKind::Gemini => "gemini-transcribe-live-1",
        // Validation guarantees openai-compatible configs are explicit;
        // an empty model is still a valid request for some servers.
        ProviderKind::OpenaiCompatible => "",
    }
    .to_string()
}
```

`resolved_model` is the configured model, not always the one a dictation sends. With Live transcribe on, `live_transcribe_model` substitutes `gpt-live-transcribe` (or a pinned `gpt-live-*` model) and leaves `model` alone, and the pipeline's `stt_route` is what the footer and history name ([provider.rs:159-183](../../crates/hark-config/src/provider.rs#L159-L183), [`stt_route`, pipeline route.rs:12-24](../../crates/hark-pipeline/src/route.rs#L12-L24)).

`Settings::validate` checks every load and save. Among other rules, `openai-compatible` requires an explicit `base_url`, `ptt_key` must contain a nonblank value, and `max_hold_s` and both history caps must be at least one ([lib.rs:237-276](../../crates/hark-config/src/lib.rs#L237-L276)).

Sources: [lib.rs:126-276](../../crates/hark-config/src/lib.rs#L126-L276), [provider.rs:1-184](../../crates/hark-config/src/provider.rs#L1-L184), [default-config.toml:1-48](../../config/default-config.toml#L1-L48), [crates/hark-config/src/meeting.rs](../../crates/hark-config/src/meeting.rs), [config/default-config.toml:85-122](../../config/default-config.toml#L85-L122)
### Meeting Shortcut Migration

Schema 4 adds `meeting.toggle_key`, defaulting to `None`. Schema 5 adds `gemini_model` and the explicit Gemini choice. Migration from either schema 3 or 4 preserves `none`/`deepgram`, an explicit model/binding, and deliberate auto-stop values; it never opts into Gemini automatically. `Settings::load` writes a versioned backup before persisting a migrated file; for a v3 file this is `config.toml.v3.bak`. The v3 → v4 migration preserves final-pass selection and deliberate auto-stop settings, including 60 seconds. An explicit shortcut already present in an older file is retained ([migration and backup tests](../../crates/hark-config/src/meeting.rs), [load/save](../../crates/hark-config/src/load_save.rs#L115-L151)).

Schema 6 adds `meeting.echo_cancellation`, defaulting to `false` when absent.
Migration preserves an explicit value and existing meeting preferences; it does
not enable echo processing automatically. Saving a change affects the next
meeting, so the active recording keeps one processing configuration throughout.
See [speaker echo reduction](../features/MEETINGS.md#reduce-speaker-echo) for the
capture scope and fallback behavior ([settings and migration](../../crates/hark-config/src/meeting.rs)).

`validate_meeting_shortcut` parses both chords through `hark-hotkey` and rejects invalid names, empty configured strings, equal key sets, and either-direction subsets. For the default push-to-talk `LCtrl+LWin`, `LWin+LCtrl`, `LCtrl`, and `LCtrl+LWin+M` conflict; `LCtrl+F11` does not. The settings UI converts blank text to `None`, shows validation errors immediately, and restarts the shared listener after a valid save. This version adds no final-pass provider or model setting ([validation](../../crates/hark-config/src/lib.rs#L178-L194), [settings](../../crates/hark-app/src/ui/settings/meetings.rs)).

### Groq Retirement (schema 7)

Schema 7 retires Groq as a speech and cleanup preset. An unknown provider kind fails the whole parse, so Hark first converts Groq entries on the raw TOML tree for files stamped below 7. Other parse failures follow the [recovery copy rules](#load-and-save) ([provider.rs:3-18](../../crates/hark-config/src/provider.rs#L3-L18), [load_save.rs:21-39](../../crates/hark-config/src/load_save.rs#L21-L39)).

| Saved shape | After migration |
|---|---|
| `[provider] kind = "groq"` | `kind = "openai-compatible"`, with `base_url = "https://api.groq.com/openai/v1"` and `model = "whisper-large-v3-turbo"` written out unless the user had set them |
| `[voice.provider] kind = "groq"` | `openai-compatible` with Groq's URL, `model = "llama-3.1-8b-instant"` and `temperature = 0.2`. When the STT provider was not Groq, `key_account = "groq"` is added so cleanup keeps reading the key it always used |
| No `[voice.provider]`, cleanup inherited from a Groq STT provider | An explicit `[voice.provider]` table with the same endpoint, model and temperature. `openai-compatible` is not inherited, so converting only the STT table would silently turn the default Clean voice off |

Sources: [groq_migration.rs:47-122](../../crates/hark-config/src/groq_migration.rs#L47-L122).

At startup, Hark copies the `groq` key into an empty `openai-compatible` slot when the migration converted the speech provider. It leaves the old key and any occupied destination intact. Later starts can retry the copy for an OpenAI-compatible configuration using Groq’s endpoint, even after the schema upgrade was saved ([app.rs:457-462](../../crates/hark-app/src/app.rs#L457-L462), [pipeline.rs:352-390](../../crates/hark-app/src/pipeline.rs#L352-L390), [keychain/lib.rs:148-175](../../crates/hark-keychain/src/lib.rs#L148-L175)).
<!-- END:AUTOGEN hark_04_configuration_schema -->

---

<!-- BEGIN:AUTOGEN hark_04_configuration_voices -->
## Voice Presets Config

The `[voice]` section controls the optional cleanup pass. The default voice is Clean. If Hark cannot resolve a cleanup provider, read its key or build the adapter, dictation continues without that pass ([voice.rs:73-83](../../crates/hark-config/src/voice.rs#L73-L83), [plan.rs:98-144](../../crates/hark-pipeline/src/plan.rs#L98-L144)).

| Field | Default | Meaning |
|---|---|---|
| `default` | `"clean"` | One of `verbatim`, `grammar`, `clean`, `professional`, `casual`, `notes`, `concise`, `direct`, `plain`, `pirate` or `custom` ([voice.rs:11-46](../../crates/hark-config/src/voice.rs#L11-L46)) |
| `custom_prompt` | `""` | Required and nonblank for Custom ([voice.rs:189-194](../../crates/hark-config/src/voice.rs#L189-L194)) |
| `skip_below_words` | `5` | Shorter corrected transcripts skip cleanup. Zero disables the threshold ([voice.rs:57-59](../../crates/hark-config/src/voice.rs#L57-L59)) |
| `max_expansion_ratio` | `1.4` | Limits output word count relative to input for built-in voices. Set to zero to disable the limit ([voice.rs:60-66](../../crates/hark-config/src/voice.rs#L60-L66), [voice.rs:195-203](../../crates/hark-config/src/voice.rs#L195-L203)) |
| `provider` | Omitted | Explicit chat provider. Requires `kind`, accepts `base_url`, `model`, `temperature`, `reasoning_effort` and `key_account`. Deepgram is rejected and `openai-compatible` requires a URL ([voice.rs:85-110](../../crates/hark-config/src/voice.rs#L85-L110), [voice.rs:204-220](../../crates/hark-config/src/voice.rs#L204-L220)) |

Verbatim skips cleanup. Otherwise, an explicit `[voice.provider]` takes precedence. Without one, OpenAI and Gemini reuse the speech key and any explicit speech base URL. With no URL override they use the provider's chat URL. Deepgram and OpenAI-compatible speech configurations need a separate cleanup provider ([voice.rs:258-336](../../crates/hark-config/src/voice.rs#L258-L336)).

The OpenAI chat defaults are `gpt-6-luna` and `reasoning_effort = "none"`. Gemini defaults to `gemini-3.5-flash-lite` and temperature `0.2`. A saved model takes precedence. Settings' connection test and dictation both use `hark_pipeline::cleanup_config` to pass the resolved provider, voice, prompt and Spellbook terms to the adapter ([voice.rs:112-187](../../crates/hark-config/src/voice.rs#L112-L187), [plan.rs:77-96](../../crates/hark-pipeline/src/plan.rs#L77-L96), [test.rs:199-222](../../crates/hark-app/src/ui/settings/test.rs#L199-L222)).
<!-- END:AUTOGEN hark_04_configuration_voices -->

---

<!-- BEGIN:AUTOGEN hark_04_configuration_loadsave -->
## Load and Save

A missing `config.toml` starts Hark with defaults. If an existing file cannot be read, parsed or validated, Hark opens Settings with a default draft, shows the error in the footer and leaves dictation and Meetings stopped. The TOML error includes a line number when available and omits the offending text ([app.rs:78-108](../../crates/hark-app/src/app.rs#L78-L108), [app.rs:129-145](../../crates/hark-app/src/app.rs#L129-L145), [app.rs:448-468](../../crates/hark-app/src/app.rs#L448-L468), [load_save.rs:81-119](../../crates/hark-config/src/load_save.rs#L81-L119)).

On **Save**, Hark validates the draft and reads the file again before replacing it. The result depends on what is on disk ([load_save.rs:164-212](../../crates/hark-config/src/load_save.rs#L164-L212)).

| File state | What Hark does |
|---|---|
| Still unreadable, a directory, or a broken symlink | Stops the save and leaves the path alone. Check file access before retrying. |
| Readable while the last load of this file is still marked as failed | Saves the original bytes beside the file as `config.toml.invalid.bak`, even if those bytes now form a valid configuration. |
| Invalid UTF-8, malformed TOML or invalid settings, including edits made since a successful load | Makes the same byte-for-byte recovery copy before writing the new settings. |
| Valid older schema | Saves a versioned copy such as `config.toml.v6.bak`. If migration at startup succeeded only in memory, Save still requires this backup. |
| Missing or valid current file with no pending load failure | Writes the draft without a recovery copy. |

Hark creates each backup and temporary file exclusively, adds a number when a file already exists (for example, `config.toml.invalid.1.bak`), and syncs the bytes before renaming the temporary file into place. On Unix it requests mode `0600`. If a required backup fails, the original stays in place. Check free space and folder permissions, then retry. A successful load or save clears the remembered failure ([load_save.rs:174-191](../../crates/hark-config/src/load_save.rs#L174-L191), [load_save.rs:214-264](../../crates/hark-config/src/load_save.rs#L214-L264), [lib.rs:104-124](../../crates/hark-config/src/lib.rs#L104-L124)).

An automatic schema upgrade can still supply migrated settings to the running app when the backup or rewrite fails. The migration report for the keychain copy is independent of that write ([load_save.rs:58-89](../../crates/hark-config/src/load_save.rs#L58-L89), [load_save.rs:115-151](../../crates/hark-config/src/load_save.rs#L115-L151)).

Sources: [Recovery and concurrent save tests](../../crates/hark-config/src/load_save.rs#L482-L613), [migration backup tests](../../crates/hark-config/src/load_save.rs#L615-L652)
<!-- END:AUTOGEN hark_04_configuration_loadsave -->

---

<!-- BEGIN:AUTOGEN hark_04_configuration_keychain -->
## Keychain Secret Storage

The `hark-keychain` crate is the only place API keys and local at-rest encryption keys touch persistent secret storage, and it goes through the OS credential store via the `keyring` crate rather than any file Hark controls. No error type in the crate carries key material, so nothing in it can accidentally `Debug`/`Display` a secret ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs)).

Provider API keys are stored under service `"hark"` with an account named after the provider label, so the STT and cleanup roles share one slot per provider by design; `voice.provider.key_account` is the escape hatch for two distinct `openai-compatible` endpoints needing separate slots. Local data-at-rest encryption uses a dedicated 256-bit random master key under the same `"hark"` service and account `"storage-master-key"` (`STORAGE_KEY_ACCOUNT`):

```rust
// crates/hark-keychain/src/lib.rs:18-36
pub const ENV_OVERRIDE: &str = "HARK_STT_KEY";
pub const CLEANUP_ENV_OVERRIDE: &str = "HARK_CLEANUP_KEY";
pub const STORAGE_KEY_ENV_OVERRIDE: &str = "HARK_STORAGE_KEY";
pub const STORAGE_LEGACY_KEYS_ENV: &str = "HARK_STORAGE_LEGACY_KEYS";
pub const STORAGE_KEY_ACCOUNT: &str = "storage-master-key";
const KEYRING_SERVICE: &str = "hark";
```

| Function | Behavior |
|---|---|
| `store_key(account, key)` | Trims and rejects empty/whitespace keys before ever touching the backend, so a stray paste can't blank a working slot ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs)) |
| `delete_key(account)` | Idempotent: deleting an absent key is success, not an error ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs)) |
| `key_status(account)` | Non-destructive presence check (`Stored` \| `Missing` \| `Backend(detail)`); the stored value is read and immediately dropped ([keychain/lib.rs:89-96](../../crates/hark-keychain/src/lib.rs#L89-L96)) |
| `resolve_key(provider)` | Thin wrapper over `resolve_key_for(ENV_OVERRIDE, provider)` for the STT role ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs)) |
| `resolve_key_for(env_var, account)` | `env_var` (non-blank) beats the keychain; the keychain is never touched when the env override is present ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs)) |
| `copy_key_if_empty(from, to)` | Keychain to keychain, for a migration that moved a provider's account. Returns `Copied`, `DestinationOccupied` (a stored key is never overwritten; the source is not even read) or `SourceMissing`; the source entry stays ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs)) |
| `resolve_or_create_storage_keys()` | Resolves the 256-bit `MasterKey` for `hark.db` and encrypted meeting audio: checks `HARK_STORAGE_KEY` (base64, 32 bytes) first, otherwise reads `"storage-master-key"` from the OS keychain, or generates and stores a fresh CSPRNG key on first run. Also parses optional comma-separated legacy base64 keys from `HARK_STORAGE_LEGACY_KEYS` for dual-read rotation and derives domain-separated `StorageKeys` via HKDF-SHA512 ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs), [hark-crypto/src/lib.rs](../../crates/hark-crypto/src/lib.rs)) |

A malformed storage key, invalid legacy key or required keychain read failure produces `KeyError::Backend`. Hark leaves a malformed stored key untouched. Without the storage key it cannot open the encrypted database or start meeting recording and recovery. Check **History** for the cause, restore key access and restart Hark. Dictation can still run with its own speech credentials or a ready local Primary model ([keychain/lib.rs:254-302](../../crates/hark-keychain/src/lib.rs#L254-L302), [app.rs:78-108](../../crates/hark-app/src/app.rs#L78-L108), [meeting.rs:101-127](../../crates/hark-app/src/meeting.rs#L101-L127), [pipeline.rs:192-213](../../crates/hark-app/src/pipeline.rs#L192-L213)).

A missing provider key produces `KeyError::Missing`, which identifies the account and environment variable. Diagnostics omit secret values ([keychain/lib.rs:38-53](../../crates/hark-keychain/src/lib.rs#L38-L53), [keychain tests](../../crates/hark-keychain/src/lib.rs#L602-L631)).

Sources: [Keychain accounts and status](../../crates/hark-keychain/src/lib.rs#L18-L96), [provider key resolution](../../crates/hark-keychain/src/lib.rs#L177-L225), [storage keys](../../crates/hark-keychain/src/lib.rs#L228-L250), [key derivation](../../crates/hark-crypto/src/lib.rs#L217-L240)
<!-- END:AUTOGEN hark_04_configuration_keychain -->

---

<!-- BEGIN:AUTOGEN hark_04_configuration_locations -->
## File Locations

Look for `config.toml` and its recovery copies in the configuration directory. The data directory contains `hark.db` and the `meetings/` folder ([lib.rs:278-342](../../crates/hark-config/src/lib.rs#L278-L342), [storage/mod.rs:181-195](../../crates/hark-app/src/storage/mod.rs#L181-L195)).

| Platform | Configuration directory | Data directory |
|---|---|---|
| Windows | `%APPDATA%\hark` | Same as configuration |
| macOS | `~/Library/Application Support/hark` | Same as configuration |
| Linux | `$XDG_CONFIG_HOME/hark` or `~/.config/hark` | `$XDG_DATA_HOME/hark` or `~/.local/share/hark` |

Linux uses each XDG override only when it is an absolute path. If Hark cannot resolve a configuration directory, it loads defaults with a warning. If it cannot resolve a data directory, encrypted storage is unavailable for that session ([lib.rs:301-312](../../crates/hark-config/src/lib.rs#L301-L312), [lib.rs:331-341](../../crates/hark-config/src/lib.rs#L331-L341), [app.rs:448-479](../../crates/hark-app/src/app.rs#L448-L479)).
<!-- END:AUTOGEN hark_04_configuration_locations -->

---

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `a_v2_file_with_the_old_auto_stop_default_moves_to_the_new_one` ([hark-config/src/meeting.rs](../../crates/hark-config/src/meeting.rs)): an untouched old default migrates.
- `a_chosen_auto_stop_survives_the_migration` ([hark-config/src/meeting.rs](../../crates/hark-config/src/meeting.rs)): a value the user chose does not.
