<!-- PAGE_ID: hark_04_configuration -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-config/src/lib.rs](../../crates/hark-config/src/lib.rs)
- [crates/hark-config/src/load_save.rs](../../crates/hark-config/src/load_save.rs)
- [crates/hark-config/src/provider.rs](../../crates/hark-config/src/provider.rs)
- [crates/hark-config/src/hotkey.rs](../../crates/hark-config/src/hotkey.rs), [audio.rs](../../crates/hark-config/src/audio.rs), [inject.rs](../../crates/hark-config/src/inject.rs), [spellbook.rs](../../crates/hark-config/src/spellbook.rs), [history.rs](../../crates/hark-config/src/history.rs), [insights.rs](../../crates/hark-config/src/insights.rs), [updates.rs](../../crates/hark-config/src/updates.rs), [startup.rs](../../crates/hark-config/src/startup.rs), [general.rs](../../crates/hark-config/src/general.rs), [output.rs](../../crates/hark-config/src/output.rs)
- [crates/hark-config/src/groq_migration.rs](../../crates/hark-config/src/groq_migration.rs)
- [crates/hark-config/src/voice.rs:11-398](../../crates/hark-config/src/voice.rs#L11-L398)
- [crates/hark-keychain/src/lib.rs:18-311](../../crates/hark-keychain/src/lib.rs#L18-L311)
- [config/default-config.toml:1-48](../../config/default-config.toml#L1-L48)
- [crates/hark-config/src/meeting.rs](../../crates/hark-config/src/meeting.rs)
- [config/default-config.toml:107-144](../../config/default-config.toml#L107-L144)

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

Hark trims surrounding whitespace from `HARK_STT_KEY` and `HARK_CLEANUP_KEY`. A nonblank value bypasses the OS keychain for that lookup. An empty or whitespace-only value falls back to the stored key ([lib.rs:258-295](../../crates/hark-keychain/src/lib.rs#L258-L295), [lib.rs:451-499](../../crates/hark-keychain/src/lib.rs#L451-L499)).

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
| `[provider]` | `base_url` | `Option<String>` | Per provider | Required for `openai-compatible`. Gemini Live uses a fixed WebSocket. For Gemini, edit the inherited chat URL under **Cleanup provider** ([provider.rs:106-121](../../crates/hark-config/src/provider.rs#L106-L121), [cleanup.rs:149-165](../../crates/hark-app/src/ui/settings/cleanup.rs#L149-L165)) |
| `[provider]` | `model` | `Option<String>` | per-kind (e.g. `nova-3`) | Resolved model name sent in the request ([provider.rs:42-44](../../crates/hark-config/src/provider.rs#L42-L44), [provider.rs:123-141](../../crates/hark-config/src/provider.rs#L123-L141)) |
| `[provider]` | `live_mode` | enum | `"verbatim"` | Gemini only. `verbatim` leaves the transcript eligible for cleanup. `smart` formats it in the live turn and skips the separate voice on success ([provider.rs:77-94](../../crates/hark-config/src/provider.rs#L77-L94), [route.rs:113-131](../../crates/hark-pipeline/src/route.rs#L113-L131)) |
| `[provider]` | `live` | `bool` | `false` | OpenAI only. **Live transcribe** streams dictation to `gpt-live-transcribe` with the same key. A `gpt-live-*` model also enables streaming. Settings estimates about 4× the cost of `gpt-transcribe`. Meeting chunks and cloud replay use the saved batch model or `gpt-transcribe` ([live_rows.rs:13-22](../../crates/hark-app/src/ui/settings/live_rows.rs#L13-L22), [provider.rs:160-183](../../crates/hark-config/src/provider.rs#L160-L183), [route.rs:26-43](../../crates/hark-pipeline/src/route.rs#L26-L43), [Transcription](../features/TRANSCRIPTION.md#openai-live-transcribe)) |
| `[hotkey]` | `ptt_key` | `String` | `"LCtrl+LWin"` | `"+"`-joined chord; hold all keys to record, release any to stop ([hotkey.rs](../../crates/hark-config/src/hotkey.rs)) |
| `[hotkey]` | `paste_last_key` | `Option<String>` | `None` (automatic) | Omit to try `ptt_key + V`, set `""` to disable, or specify a chord. Hark leaves the automatic shortcut unassigned if it conflicts with Meetings or could type a character or paste the clipboard on Linux or macOS ([hotkey.rs:18-52](../../crates/hark-config/src/hotkey.rs#L18-L52), [chord.rs:98-126](../../crates/hark-hotkey/src/edges/chord.rs#L98-L126), [lib.rs:196-229](../../crates/hark-config/src/lib.rs#L196-L229)) |
| `[hotkey]` | `edit_key` | `Option<String>` | `None` (off) | Hold to [edit the selected text by voice](../features/VOICE_CLEANUP.md#editing-selected-text). Modifiers and F-keys only, at least two keys or one F-key. Loading fails if it overlaps push-to-talk, paste-last or the meeting shortcut ([hotkey.rs](../../crates/hark-config/src/hotkey.rs), [lib.rs](../../crates/hark-config/src/lib.rs)) |
| `[hotkey]` | `hands_free` | `bool` | `false` | Double-tap the chord to record with the keys up. Tap again to stop, or press Esc to discard. See [Hands-free dictation](../features/AUDIO_CAPTURE.md#hands-free-dictation) ([hotkey.rs](../../crates/hark-config/src/hotkey.rs)) |
| `[audio]` | `input_device` | `Option<String>` | `None` | The OS default applies if the named mic is absent. **Windows communications default** identifies the Windows capture role. Calling apps can choose another mic ([form.rs:203-230](../../crates/hark-app/src/ui/settings/form.rs#L203-L230), [capture_win.rs:161-166](../../crates/hark-audio/src/capture_win.rs#L161-L166)) |
| `[audio]` | `preroll_ms` | `u32` | `300` | Audio kept from before the chord registers ([audio.rs:11-12](../../crates/hark-config/src/audio.rs#L11-L12)) |
| `[audio]` | `tail_ms` | `u32` | `150` | Audio kept after release; adds directly to release-to-inject latency ([audio.rs:13-15](../../crates/hark-config/src/audio.rs#L13-L15)) |
| `[audio]` | `max_hold_s` | `u32` | `120` | Hands-free recordings stop by themselves here. On a normal release past this limit, Hark discards the live turn and transcribes the [most recent audio](../features/TRANSCRIPTION.md#wav-and-streaming-audio) ([window.rs:32-56](../../crates/hark-audio/src/window.rs#L32-L56), [stream.rs:64-84](../../crates/hark-pipeline/src/stream.rs#L64-L84)) |
| `[audio]` | `min_speech_ms` | `u32` | `250` | Shorter holds are dropped at release. A live session may already have sent audio ([window.rs:154-164](../../crates/hark-audio/src/window.rs#L154-L164), [worker.rs:202-211](../../crates/hark-pipeline/src/worker.rs#L202-L211), [hear.rs:31-48](../../crates/hark-pipeline/src/worker/hear.rs#L31-L48)) |
| `[audio]` | `silence_rms` | `f32` | `0.01` | The loudest 100 ms can pass either this absolute threshold or a second check against the room noise level ([window.rs:88-91](../../crates/hark-audio/src/window.rs#L88-L91), [window.rs:168-199](../../crates/hark-audio/src/window.rs#L168-L199)) |
| `[inject]` | `strategy` | enum | `"clipboard"` | `clipboard` (stash/set/paste/restore) or `type` (character-by-character) ([inject.rs:3-16](../../crates/hark-config/src/inject.rs#L3-L16)) |
| `[inject]` | `set_paste_delay_ms` | `u64` | `50` | Delay between clipboard set and the synthesized paste ([inject.rs:17-20](../../crates/hark-config/src/inject.rs#L17-L20)) |
| `[inject]` | `paste_restore_delay_ms` | `u64` | `50` | Delay between paste and restoring the old clipboard ([inject.rs:21-22](../../crates/hark-config/src/inject.rs#L21-L22)) |
| `[inject]` | `clipboard_retries` | `u32` | `8` | Bounded retries while another process holds the clipboard ([inject.rs:23-24](../../crates/hark-config/src/inject.rs#L23-L24)) |
| `[spellbook]` | `entries` | `Vec<SpellbookEntry>` | `[]` | Each entry has a canonical `term` and optional `aliases`. Loading folds legacy `terms` or `bias_terms` into the list ([spellbook.rs:12-21](../../crates/hark-config/src/spellbook.rs#L12-L21), [migration](../../crates/hark-config/src/spellbook.rs#L72-L81)) |
| `[voice]` | see [Voice Presets Config](#voice-presets-config) | | | |
| `[history]` | `capture` | `bool` | `true` | `false` stores no dictation content; lifetime counters and up to 366 days of numeric Insights still update ([history.rs:10-11](../../crates/hark-config/src/history.rs#L10-L11)) |
| `[history]` | `max_entries` | `u32` | `1000` | Keep at most this many newest entries (>= 1) ([history.rs:12-13](../../crates/hark-config/src/history.rs#L12-L13)) |
| `[history]` | `max_age_days` | `u32` | `90` | Delete entries older than this many days (>= 1) ([history.rs:14-15](../../crates/hark-config/src/history.rs#L14-L15)) |
| `[history]` | `suggest_terms` | `bool` | `false` | Opt into [suggested Spellbook terms](../features/SPELLBOOK.md#suggested-terms): sends up to 200 recent dictations as text to the cleanup provider, at most once a day or on **Check now**. Has no effect while `capture` is off ([history.rs](../../crates/hark-config/src/history.rs)) |
| `[insights]` | `track_apps` | `bool` | `false` | Opt into keeping one app-identity snapshot per dictation; no titles or continuous tracking. Best effort on Windows/macOS/local X11; unavailable on Wayland |
| `[insights]` | `analyze_text` | `bool` | `false` | Opt into local word/phrase analysis of retained transcripts; no provider requests or extra persisted text |
| `[updates]` | `check_on_startup` | `bool` | `true` | Check GitHub Releases once at startup and surface a banner ([updates.rs:3-18](../../crates/hark-config/src/updates.rs#L3-L18)) |
| `[startup]` | `launch_at_login` | `bool` | `true` | Source of truth for the OS startup entry; `hark-autostart` reconciles to it ([startup.rs:3-19](../../crates/hark-config/src/startup.rs#L3-L19)) |
| `[general]` | `always_on_top` | `bool` | `false` | Keep the main Hark window above other windows; applied at startup and after Save |
| `[general]` | `exit_on_close` | `bool` | `false` | Exit on the window's X instead of hiding in the tray. Close Program and tray Quit always exit |
| `[meeting]` | `enabled` | `bool` | `true` | Requires encrypted storage. Turning Meetings off unbinds the global shortcut, prevents new starts and leaves **Stop** available for an active recording ([pipeline.rs:582-593](../../crates/hark-app/src/pipeline.rs#L582-L593), [meeting.rs:113-145](../../crates/hark-app/src/meeting.rs#L113-L145), [meeting.rs:169-190](../../crates/hark-app/src/meeting.rs#L169-L190), [meeting.rs:214-234](../../crates/hark-app/src/meeting.rs#L214-L234)) |
| `[meeting]` | `toggle_key` | `Option<String>` | `None` | Optional global start/stop chord; blank in the UI clears it. Conflicts with push-to-talk are rejected ([meeting settings](../../crates/hark-config/src/meeting.rs), [validation](../../crates/hark-config/src/lib.rs#L178-L194)) |
| `[meeting]` | `mic_device` | `Option<String>` | `None` | cpal device name for "Me"; unset is automatic: the mic the call app is recording from (Windows), else the communications-default microphone ([meeting.rs](../../crates/hark-config/src/meeting.rs)) |
| `[meeting]` | `system_source` | enum | `"app"` | `app` prefers the detected app, `all` prefers all playback except Hark. Manual starts and unresolved apps can include other audio. Windows can capture a whole output device under either setting. Linux can use the default output if no app stream exists at startup ([devices.rs:12-53](../../crates/hark-pipeline/src/meeting/coordinator/devices.rs#L12-L53), [meetings.rs:180-202](../../crates/hark-app/src/ui/settings/meetings.rs#L180-L202)) |
| `[meeting]` | `echo_cancellation` | `bool` | `false` | **Reduce speaker echo**: process only the microphone against captured playback, before recording and live transcription. Applies from the next meeting after Save ([meeting.rs](../../crates/hark-config/src/meeting.rs), [settings](../../crates/hark-app/src/ui/settings/meetings.rs)) |
| `[meeting]` | `final_pass` | enum | `"deepgram"` | `deepgram` (full stereo pass; about $0.52 per meeting hour, or $0.67 if the Spellbook has any terms), `gemini` (each track in five-minute windows), or `none` (keep live transcript). Missing keys do not change this choice ([meeting.rs](../../crates/hark-config/src/meeting.rs)) |
| `[meeting]` | `gemini_model` | `String` | `"gemini-3.8-flash"` | Independent Files final-pass model; blank values are rejected. Uses `HARK_GEMINI_KEY` or keychain account `gemini` ([settings](../../crates/hark-app/src/ui/settings/meetings.rs)) |
| `[meeting]` | `audio_cap_mb` | `u32` | `5120` | Audio cap in MiB, clamped to `0..=1_048_576` (1 TiB) on load. Settings displays GB and preserves the exact value when tabbing through. Zero removes eligible audio after processing. [Protected recordings](../features/MEETINGS.md#retention-and-deletion) stay ([recordings.rs:204-221](../../crates/hark-app/src/ui/settings/meetings/recordings.rs#L204-L221), [meeting.rs:134-148](../../crates/hark-config/src/meeting.rs#L134-L148), [clamp](../../crates/hark-config/src/meeting.rs#L185-L196)) |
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
// crates/hark-config/src/provider.rs:128-141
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

`Settings::validate` checks every load and save. Among other rules, `openai-compatible` requires an explicit `base_url`, `ptt_key` must contain a nonblank value, and `max_hold_s` and both history caps must be at least one ([lib.rs:268-308](../../crates/hark-config/src/lib.rs#L268-L308)).

Opening Settings or tabbing through the controls preserves valid TOML values above the usual editor ranges for cleanup limits, History retention and meeting auto-stop. With `max_expansion_ratio = 0`, choose **Enable limit** to restore the default in the draft ([preferences.rs:77-118](../../crates/hark-app/src/ui/settings/preferences.rs#L77-L118), [preferences.rs:159-165](../../crates/hark-app/src/ui/settings/preferences.rs#L159-L165), [meetings.rs:220-227](../../crates/hark-app/src/ui/settings/meetings.rs#L220-L227)).

Sources: [lib.rs:126-308](../../crates/hark-config/src/lib.rs#L126-L308), [provider.rs:1-184](../../crates/hark-config/src/provider.rs#L1-L184), [default-config.toml:1-48](../../config/default-config.toml#L1-L48), [crates/hark-config/src/meeting.rs](../../crates/hark-config/src/meeting.rs), [config/default-config.toml:107-144](../../config/default-config.toml#L107-L144)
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

At startup, Hark copies the stored `groq` speech key only into an empty `openai-compatible` account. It keeps the original for cleanup. Later launches can retry a failed copy when speech uses Groq’s endpoint ([groq_migration.rs:31-42](../../crates/hark-config/src/groq_migration.rs#L31-L42), [pipeline.rs:542-580](../../crates/hark-app/src/pipeline.rs#L542-L580)).

Choosing **Remove** for `openai-compatible` records a separate, nonsecret keychain marker before deleting the key. That marker blocks reimport on restart, even without a Settings save. If Hark cannot write the marker, it leaves the key intact. A failed marker lookup blocks the copy ([lib.rs:54-64](../../crates/hark-keychain/src/lib.rs#L54-L64), [lib.rs:126-150](../../crates/hark-keychain/src/lib.rs#L126-L150), [lib.rs:233-254](../../crates/hark-keychain/src/lib.rs#L233-L254), [lib.rs:635-675](../../crates/hark-keychain/src/lib.rs#L635-L675)).
<!-- END:AUTOGEN hark_04_configuration_schema -->

---

<!-- BEGIN:AUTOGEN hark_04_configuration_voices -->
## Voice Presets Config

The default voice is Clean. If Hark cannot resolve the cleanup provider, read its key or build the adapter, dictation continues without the separate cleanup pass ([voice.rs:116-127](../../crates/hark-config/src/voice.rs#L116-L127), [plan.rs:98-246](../../crates/hark-pipeline/src/plan.rs#L98-L246)).

| Field | Default | Meaning |
|---|---|---|
| `default` | `"clean"` | The voice for every app without a rule below. One of `verbatim`, `grammar`, `clean`, `professional`, `casual`, `notes`, `concise`, `direct`, `plain`, `pirate` or `custom` ([voice.rs:19-50](../../crates/hark-config/src/voice.rs#L19-L50)) |
| `custom_prompt` | `""` | Required and nonblank for Custom ([voice.rs:256-283](../../crates/hark-config/src/voice.rs#L256-L283)) |
| `skip_below_words` | `5` | Shorter corrected transcripts skip cleanup. Zero disables the threshold ([voice.rs:61-63](../../crates/hark-config/src/voice.rs#L61-L63)) |
| `max_expansion_ratio` | `1.4` | Limits output word count relative to input for built-in voices. Set to zero to disable the limit ([voice.rs:64-70](../../crates/hark-config/src/voice.rs#L64-L70), [voice.rs:284-292](../../crates/hark-config/src/voice.rs#L284-L292)) |
| `provider` | Omitted | Explicit chat provider. Requires `kind`, accepts `base_url`, `model`, `temperature`, `reasoning_effort` and `key_account`. Deepgram is rejected and `openai-compatible` requires a URL ([voice.rs:129-154](../../crates/hark-config/src/voice.rs#L129-L154), [voice.rs:293-310](../../crates/hark-config/src/voice.rs#L293-L310)) |
| `apps` | `[]` | `[[voice.apps]]` rules, each with an `app` and a `voice`. Names compare without regard to case. A blank or repeated name, or Custom without a prompt, fails validation. Omitted from the file when empty ([voice.rs](../../crates/hark-config/src/voice.rs)) |

Verbatim skips dictation cleanup. If the default is Verbatim but an app's voice is not, the provider still resolves, for that app. Otherwise, an explicit `[voice.provider]` takes precedence. Without an override, OpenAI and Gemini reuse the speech key and any custom gateway. Deepgram and OpenAI-compatible speech require an explicit chat provider for cleanup ([voice.rs:347-367](../../crates/hark-config/src/voice.rs#L347-L367), [voice.rs:399-433](../../crates/hark-config/src/voice.rs#L399-L433)).

OpenAI defaults to `gpt-6-luna`. Only that model under `kind = "openai"` defaults to `reasoning_effort = "none"`. Other models, including `gpt-5-mini`, omit the field unless you supply a nonblank override. Gemini defaults to `gemini-3.5-flash-lite` at temperature `0.2` ([voice.rs:156-186](../../crates/hark-config/src/voice.rs#L156-L186), [voice.rs:240-253](../../crates/hark-config/src/voice.rs#L240-L253), [voice.rs:682-698](../../crates/hark-config/src/voice.rs#L682-L698)).

For `kind = "openai-compatible"`, enter a **Chat model** when using the standard OpenAI, Gemini chat or Groq base URL. A missing or blank model still lets the configuration load, but Hark warns and skips cleanup. Leave the field blank on a custom server only if it selects its own model ([voice.rs:227-238](../../crates/hark-config/src/voice.rs#L227-L238), [voice.rs:378-385](../../crates/hark-config/src/voice.rs#L378-L385), [cleanup.rs:83-109](../../crates/hark-app/src/ui/settings/cleanup.rs#L83-L109)).
<!-- END:AUTOGEN hark_04_configuration_voices -->

---

<!-- BEGIN:AUTOGEN hark_04_configuration_loadsave -->
## Load and Save

A missing `config.toml` starts Hark with defaults. If an existing file cannot be read, parsed or validated, Hark opens Settings with a default draft, shows the error in the footer and leaves dictation and Meetings stopped. The TOML error includes a line number when available and omits the offending text ([app.rs:78-108](../../crates/hark-app/src/app.rs#L78-L108), [app.rs:130-142](../../crates/hark-app/src/app.rs#L130-L142), [app.rs:535-554](../../crates/hark-app/src/app.rs#L535-L554), [load_save.rs:81-119](../../crates/hark-config/src/load_save.rs#L81-L119)).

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

Hark stores provider keys under the service `hark`. Speech recognition and cleanup share an account by default. Set `voice.provider.key_account` to give a separate endpoint its own key. Hark [reserves the storage account](../../crates/hark-keychain/src/lib.rs#L32-L51) for the local encryption key. Provider settings cannot use that account to read, store, copy or delete credentials.

The [keychain constants](../../crates/hark-keychain/src/lib.rs) define the account and environment variable names.


```rust
// crates/hark-keychain/src/lib.rs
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
| `delete_key(account)` | An absent credential counts as deleted. Removing `openai-compatible` first requires the [Groq removal marker](#groq-retirement-schema-7) ([lib.rs:126-150](../../crates/hark-keychain/src/lib.rs#L126-L150), [lib.rs:173-183](../../crates/hark-keychain/src/lib.rs#L173-L183)) |
| `key_status(account)` | Non-destructive presence check (`Stored` \| `Missing` \| `Backend(detail)`); the stored value is read and immediately dropped ([keychain/lib.rs:152-162](../../crates/hark-keychain/src/lib.rs#L152-L162)) |
| `resolve_key(provider)` | Thin wrapper over `resolve_key_for(ENV_OVERRIDE, provider)` for the STT role ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs)) |
| `resolve_key_for(env_var, account)` | Uses the trimmed provider override if nonblank, then falls back to the keychain. Inherited cleanup reuses the speech key. Explicit cleanup checks `HARK_CLEANUP_KEY` even when both roles share an account ([lib.rs:258-295](../../crates/hark-keychain/src/lib.rs#L258-L295), [plan.rs:152-164](../../crates/hark-pipeline/src/plan.rs#L152-L164)) |
| `copy_key_if_empty(from, to)` | Returns `Copied`, `DestinationOccupied` or `SourceMissing`. The last result includes an explicitly removed Groq migration key. The source stays intact ([lib.rs:194-254](../../crates/hark-keychain/src/lib.rs#L194-L254)) |
| `resolve_or_create_storage_keys()` | Resolves the 256-bit `MasterKey` for `hark.db` and encrypted meeting audio: checks `HARK_STORAGE_KEY` (base64, 32 bytes) first, otherwise reads `"storage-master-key"` from the OS keychain, or generates and stores a fresh CSPRNG key on first run. Only called when no encrypted database exists yet. Also parses optional comma-separated legacy base64 keys from `HARK_STORAGE_LEGACY_KEYS` for dual-read rotation and derives domain-separated `StorageKeys` via HKDF-SHA512 ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs), [hark-crypto/src/lib.rs](../../crates/hark-crypto/src/lib.rs)) |
| `resolve_existing_storage_keys()` | The same lookup for a database that is already encrypted. It never creates a key: a missing one is `KeyError::StorageKeyMissing` ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs)) |
| `storage_master_key()`, `restore_storage_master_key(key)` | Read the master key for **Save recovery key…**, and store a pasted one for **Unlock**. Restoring is refused while `HARK_STORAGE_KEY` is set, because the override would still win ([keychain/lib.rs](../../crates/hark-keychain/src/lib.rs), [access.rs](../../crates/hark-app/src/storage/access.rs)) |

A malformed storage key, invalid legacy key or required keychain read failure produces `KeyError::Backend`. Hark leaves a malformed stored key untouched. Without the storage key it cannot open the encrypted database or start meeting recording and recovery. Check **History** for the cause. A missing or wrong key can be replaced with a saved recovery key under **Settings → Privacy**. For an unreadable keychain, restore access and restart Hark. Dictation can still run with its own speech credentials or a ready local Primary model ([keychain/lib.rs:317-432](../../crates/hark-keychain/src/lib.rs#L317-L432), [app.rs:85-108](../../crates/hark-app/src/app.rs#L85-L108), [meeting.rs:113-129](../../crates/hark-app/src/meeting.rs#L113-L129), [pipeline.rs:337-347](../../crates/hark-app/src/pipeline.rs#L337-L347)).

When cloud speech is enabled, a missing key triggers guided setup at startup. If Hark cannot read the keychain, hover over the footer warning for details. Neither diagnostic includes the key ([lib.rs:66-101](../../crates/hark-keychain/src/lib.rs#L66-L101), [pipeline.rs:52-79](../../crates/hark-app/src/pipeline.rs#L52-L79), [app.rs:111-119](../../crates/hark-app/src/app.rs#L111-L119), [footer.rs:130-143](../../crates/hark-app/src/ui/footer.rs#L130-L143)).

Sources: [Keychain accounts and status](../../crates/hark-keychain/src/lib.rs#L18-L101), [provider key resolution](../../crates/hark-keychain/src/lib.rs#L258-L295), [storage keys](../../crates/hark-keychain/src/lib.rs#L312-L432), [key derivation](../../crates/hark-crypto/src/lib.rs#L217-L240)
<!-- END:AUTOGEN hark_04_configuration_keychain -->

---

<!-- BEGIN:AUTOGEN hark_04_configuration_locations -->
## File Locations

Look for `config.toml` and its recovery copies in the configuration directory. The data directory contains `hark.db` and the `meetings/` folder ([lib.rs:310-374](../../crates/hark-config/src/lib.rs#L310-L374), [storage/mod.rs:202-220](../../crates/hark-app/src/storage/mod.rs#L202-L220)).

| Platform | Configuration directory | Data directory |
|---|---|---|
| Windows | `%APPDATA%\hark` | Same as configuration |
| macOS | `~/Library/Application Support/hark` | Same as configuration |
| Linux | `$XDG_CONFIG_HOME/hark` or `~/.config/hark` | `$XDG_DATA_HOME/hark` or `~/.local/share/hark` |

On-device weights live in `models/<model-id>/` under the data directory ([lib.rs:376-382](../../crates/hark-config/src/lib.rs#L376-L382)). **Verify and repair** checks each file's SHA-512 digest and downloads only missing or damaged files. A complete, valid partial file can be installed offline ([download.rs:73-94](../../crates/hark-local-stt/src/download.rs#L73-L94), [download.rs:118-151](../../crates/hark-local-stt/src/download.rs#L118-L151)).

**Cancel** keeps partial files and can stop the writer while the server is silent. If **Delete** fails partway, Settings reports the error and checks which files remain ([transport.rs:1-13](../../crates/hark-local-stt/src/download/transport.rs#L1-L13), [transport.rs:75-91](../../crates/hark-local-stt/src/download/transport.rs#L75-L91), [model_download.rs:142-183](../../crates/hark-app/src/model_download.rs#L142-L183)).

Linux uses each XDG override only when it is an absolute path. If Hark cannot resolve a configuration directory, it loads defaults with a warning. If it cannot resolve a data directory, encrypted storage is unavailable for that session ([lib.rs:333-344](../../crates/hark-config/src/lib.rs#L333-L344), [lib.rs:363-373](../../crates/hark-config/src/lib.rs#L363-L373), [app.rs:535-562](../../crates/hark-app/src/app.rs#L535-L562)).
<!-- END:AUTOGEN hark_04_configuration_locations -->

---

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `a_v2_file_with_the_old_auto_stop_default_moves_to_the_new_one` ([hark-config/src/meeting.rs](../../crates/hark-config/src/meeting.rs)): an untouched old default migrates.
- `a_chosen_auto_stop_survives_the_migration` ([hark-config/src/meeting.rs](../../crates/hark-config/src/meeting.rs)): a value the user chose does not.
