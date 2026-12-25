<!-- PAGE_ID: hark_14_glossary -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [README.md](../README.md)
- [CLAUDE.md](../CLAUDE.md)
- [crates/hark-stt/src/lib.rs](../crates/hark-stt/src/lib.rs)
- [crates/hark-audio/src/ring.rs](../crates/hark-audio/src/ring.rs)
- [crates/hark-hotkey/src/edges.rs](../crates/hark-hotkey/src/edges.rs)
- [crates/hark-hotkey/src/edges/chord.rs](../crates/hark-hotkey/src/edges/chord.rs)
- [crates/hark-pipeline/src/events.rs](../crates/hark-pipeline/src/events.rs)
- [crates/hark-stt/src/meeting.rs](../crates/hark-stt/src/meeting.rs)
- [crates/hark-app/src/theme/appearance.rs](../crates/hark-app/src/theme/appearance.rs)
- [crates/hark-app/src/theme/lettering.rs](../crates/hark-app/src/theme/lettering.rs)
- [crates/hark-app/src/theme.rs](../crates/hark-app/src/theme.rs)
- [crates/hark-app/src/ui/book.rs](../crates/hark-app/src/ui/book.rs)
- [crates/hark-meeting/src/speakers.rs](../crates/hark-meeting/src/speakers.rs)
- [crates/hark-store/src/meetings.rs](../crates/hark-store/src/meetings.rs)

</details>

# Glossary

**Window-scoped speaker:** a Gemini final-pass speaker identifier valid only within
one five-minute audio window. Matching numbers across windows do not identify the
same person ([meeting labels](features/MEETINGS.md#gemini-files-final-pass)).

> **Related Pages**: [Overview](OVERVIEW.md), [Architecture](core/ARCHITECTURE.md), [Meetings](features/MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_14_glossary_terms -->
## Terms

- **AEC (acoustic echo cancellation):** Uses captured playback as a reference to reduce speaker sound picked up by a microphone. Hark's optional **Reduce speaker echo** applies Rust AEC3 only to the meeting microphone, before recording and live transcription; it defaults off ([Meetings](features/MEETINGS.md#reduce-speaker-echo)).
- **Agent registry:** `AGENT-REGISTRY.md`, the list of the repository's coding subagents (`architect`, `builder`, `explorer`, and others). It was `agents.md` until 0.67.1. On Windows and macOS that name was the same file as the agent guide `AGENTS.md`, so every checkout showed one of the two as modified ([CLAUDE.md](../CLAUDE.md#skills--agents)). `CLAUDE.md` also says when delegating to a subagent is worth it: when the reading would flood the main context, or when independent work can run in parallel ([CLAUDE.md](../CLAUDE.md#subagent-usage)).
- **BYOK (bring your own key):** The user supplies credentials for cloud transcription, optional cleanup, and meeting processing. Keys live in the OS keychain, not `config.toml`; local-primary STT needs no cloud key, but meeting final-pass and notes calls have independent settings ([README: Privacy](../README.md#privacy)).
- **Cleanup pass:** An optional OpenAI-compatible chat request that applies the selected voice after transcription. Verbatim mode, a fired invocation, or a Gemini Smart transcript skips this call ([Architecture](core/ARCHITECTURE.md#the-release-to-inject-pipeline)).
- **Connection warm-up (pre-warm):** A keyless GET at pipeline startup that opens an HTTP connection for batch speech or optional voice cleanup. It runs on a helper thread, so a key press can start recording immediately ([Architecture](core/ARCHITECTURE.md#the-release-to-inject-pipeline)).
- **Final pass:** The after-call Deepgram `multichannel=true&diarize=true` request over a whole meeting recording that replaces the live Me/Them transcript with diarized "Speaker N" labels within Them. It uploads the meeting's MP3 archive when audio compression is on (about 8x smaller than the WAVs), skips the upload for a recording that is silent on both channels, and uses its own client with a 15-second connect bound. A pass that cannot reach Deepgram is kept as a pending **transcript status** and retried. Runs only with a Deepgram key configured for meetings; otherwise the live transcript stands ([Meetings](features/MEETINGS.md#deepgram-final-pass), [meeting.rs](../crates/hark-stt/src/meeting.rs)).
- **Fused cleanup:** Transcription and tidying performed by one provider turn. Gemini Smart returns one tidied string in both transcript fields and marks it so Hark does not clean it a second time ([Transcription](features/TRANSCRIPTION.md#deepgram-and-gemini-live)).
- **Invocation:** A guarded spoken trigger that replaces matching transcript text with user-authored canned text. A fired invocation is injected without a cleanup model rewriting it ([Invocations](features/INVOCATIONS.md)).
- **Live STT:** A session opened on key-down and fed while the user speaks. Two adapters stream: Gemini Live (`gemini-transcribe-live-1`) and OpenAI live (`gpt-live-transcribe`). Each declares its own input rate (`LiveStt::input_rate`: 16 kHz for Gemini, 24 kHz for OpenAI), and the stream is resampled straight from the device rate to it. The finished ring-buffer window remains available for gates and fallback ([lib.rs:89-124](../crates/hark-stt/src/lib.rs#L89-L124)).
- **Live transcribe:** The OpenAI provider's opt-in toggle (`[provider] kind = "openai"`, `live = true`). It streams dictation to `gpt-live-transcribe` over OpenAI's realtime WebSocket with the same OpenAI key, at about 4× gpt-transcribe's per-minute price. A failed or empty stream falls back to gpt-transcribe; meeting chunks ignore the toggle ([Transcription](features/TRANSCRIPTION.md#openai-live-transcribe)).
- **Local primary / local backup:** For dictation, on-device STT can be the primary engine or a fallback after a bounded cloud attempt, chosen with **Use on-device transcription** in Settings → Dictation → Speech to text. Meetings uses local Primary for live chunks but has separate final-pass and summary settings; disable both to keep meeting content entirely on-device. Model weights are downloaded explicitly and stored locally. In either mode, with the model on disk, the pipeline reads it into memory when it starts (the **preload**) rather than at the first dictation that needs it ([On-Device STT](features/ON_DEVICE_STT.md#residency), [README: Privacy](../README.md#privacy)).
- **Held clip:** The audio of one dictation whose transcription failed, kept in the pipeline worker's memory so the user can retry it from History instead of speaking it again. It is never written to disk, there is at most one, and it is dropped by a later dictation that produces words, by a retry that succeeds, by Dismiss, or when the pipeline stops ([worker/held.rs:12-23](../crates/hark-pipeline/src/worker/held.rs#L12-L23), [Architecture](core/ARCHITECTURE.md#recovering-a-dictation-that-did-not-arrive)).
- **Not pasted (undelivered dictation):** A dictation whose words were transcribed but never reached the cursor: the paste failed (`PipelineEvent::NotPasted`), or the text came from a retry of a held clip (`PipelineEvent::Recovered`), which is never pasted. With history capture on it is stored as a History row with `delivered = 0` and a **Not pasted** chip. It is left out of the lifetime counters and Insights ([events.rs:107-126](../crates/hark-pipeline/src/events.rs#L107-L126), [Data Storage](core/DATA_STORAGE.md#history-api)).
- **Clip-scaled timeout:** The total time one dictation's batch STT request may take: 6 s plus half the clip's length, capped at 15 s. With local backup armed, the fixed `fallback_after_ms` (6 s by default) applies instead. Both are set on the request, so every request can share one HTTP client ([On-Device STT](features/ON_DEVICE_STT.md#the-fallback-deadline)). Cleanup has the same shape over text: 4 s plus 5 ms per character, capped at 10 s ([Transcription](features/TRANSCRIPTION.md#batch-and-live-provider-traits), [Voice Cleanup](features/VOICE_CLEANUP.md#cleanup-adapter)).
- **OpenAI-compatible:** The Whisper-family multipart `/audio/transcriptions` contract, including compatible third-party endpoints and the Groq configs schema 7 migrated to it. OpenAI's newer gpt-transcribe models use a separate adapter because their bias fields differ ([Transcription](features/TRANSCRIPTION.md#openai-compatible-and-gpt-transcribe-adapters)).
- **Per-process loopback:** Windows WASAPI capture (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`) of one process tree's audio. Meeting mode's default "Them" source. It was measured deaf to new Teams on whichever output it played to, so a call app seen playing is captured with **endpoint loopback** of the output it plays to instead: everything that output plays, with the silent gaps WASAPI skips filled from packet timestamps ([Audio Capture](features/AUDIO_CAPTURE.md#meeting-capture)).
- **Provider-cleaned transcript:** A `Transcript` with `cleaned: Some(...)`, signaling that the STT provider already formatted the text and Hark should suppress the separate cleanup call ([lib.rs:73-87](../crates/hark-stt/src/lib.rs#L73-L87)).
- **Safe provider diagnostic:** An error description restricted to status codes, fixed or allowlisted categories, and structural JSON line/column information. Response snippets, arbitrary reason fields, request URLs, and parser messages that quote user text are excluded ([Transcription](features/TRANSCRIPTION.md#errors-and-metrics), [Voice Cleanup](features/VOICE_CLEANUP.md#error-handling)).
- **Push-to-talk chord:** One or more configured keys that must all be held to record. The first release ends the hold; injected keys are ignored, and missed releases are reconciled against physical state ([edges.rs:1-11](../crates/hark-hotkey/src/edges.rs#L1-L11), [edges/chord.rs:20-24](../crates/hark-hotkey/src/edges/chord.rs#L20-L24)).
- **Paste-last shortcut:** Configurable global chord (`[hotkey] paste_last_key`, defaulting to `ptt_key + V`, e.g. `LCtrl+LWin+V`) that re-injects the most recent dictation at the cursor on full key release without overwriting the clipboard or duplicating history/stats. When it extends the push-to-talk chord, pressing the extra key cancels the active hold via `PttEvent::Cancel` ([Configuration](core/CONFIGURATION.md#settings-schema), [Text Injection](features/TEXT_INJECTION.md#clipboard-preservation)).
- **Clipboard snapshot** preserves supported clipboard data across a temporary paste. Linux checks the offered formats first. An image offer leaves the clipboard untouched and sends the text through the typing fallback ([format checks](../crates/hark-inject/src/clipboard_arboard/offer.rs#L28-L49), [snapshot](../crates/hark-inject/src/clipboard_arboard.rs#L58-L96)).
- **Request time (`request_ms`):** The STT adapter's wait for a result once the audio is complete, stored in history as `stt_ms`. Batch adapters time the HTTP round trip of the finished clip; live sessions time only `finish`, never the hold ([lib.rs:73-76](../crates/hark-stt/src/lib.rs#L73-L76)).
- **Release-to-inject:** The product latency between releasing the chord and text appearing at the cursor. Live streaming (Gemini Live, OpenAI Live transcribe) can upload most audio before this interval begins ([README: Design principles](../README.md#design-principles), [Architecture](core/ARCHITECTURE.md#retry-and-latency-discipline)).
- **Ring buffer** holds a fixed number of samples at the input device's native rate. The writer [reserves the slots it will reuse](../crates/hark-audio/src/ring.rs#L57-L79) before updating samples, so a [reader](../crates/hark-audio/src/ring.rs#L138-L184) can detect an overwrite even during an unfinished write.
- **Static trust roots:** Mozilla's root certificate set compiled into Hark (`webpki-root-certs`) and wired into `hark-crypto`'s preconfigured `rustls::ClientConfig` (`tls_backend_preconfigured` for HTTP and `Connector::Rustls` for WebSockets), so TLS never consults the OS certificate store ([hark-crypto/src/tls.rs](../crates/hark-crypto/src/tls.rs), [hark-stt/src/lib.rs](../crates/hark-stt/src/lib.rs)).
- **Hybrid post-quantum TLS 1.3:** Hark's transport TLS policy (`hark-crypto::tls`) enforcing TLS 1.3 only, 256-bit AEAD suites (`TLS13_AES_256_GCM_SHA384`, `TLS13_CHACHA20_POLY1305_SHA256`), preferred hybrid key exchange (`X25519MLKEM768`, `SECP256R1MLKEM768`) with TLS 1.3 classical fallback for servers without ML-KEM yet, and ML-DSA certificate verification ([hark-crypto/src/tls.rs](../crates/hark-crypto/src/tls.rs)).
- **HARKENC1:** Hark's seekable, crash-recoverable chunked AES-256-GCM file format (48-byte header, HKDF-SHA512 per-file subkey, fixed-stride 64 KiB authenticated chunks) used to encrypt meeting `me.wav`, `them.wav`, and `audio.mp3` recordings on disk ([hark-crypto/src/stream.rs](../crates/hark-crypto/src/stream.rs)).
- **ML-DSA-87:** FIPS 204 Module-Lattice Digital Signature Algorithm (NIST Level 5 / CNSA 2.0), used by `hark-pq-sign` and `hark-update` for detached post-quantum release signatures (`<asset>.mldsa87.sig`) verified alongside OS code signatures ([hark-crypto/src/mldsa.rs](../crates/hark-crypto/src/mldsa.rs), [Updates and Autostart](features/UPDATES_AND_AUTOSTART.md#signature-verification)).
- **Storage master key (`storage-master-key`):** The 256-bit random root secret stored in the OS keychain under service `"hark"` (or overridden via `HARK_STORAGE_KEY`) from which `hark-crypto` derives domain-separated AES-256-GCM keys via HKDF-SHA512 for `hark.db` and meeting audio ([Configuration](core/CONFIGURATION.md#keychain-secret-storage)).
- **Spellbook:** Local terms used for provider-specific vocabulary bias and guarded phonetic correction after transcription. Bias wire formats include `prompt`, `keywords[]`, OpenAI live's `keywords` in `session.update`, `keyterm`, and Gemini custom vocabulary ([README: Tech stack](../README.md#tech-stack)).
- **Quiet chunk:** A meeting live-transcript chunk that passed the loudness gate but holds no speech (a cough, typing). Gemini Live answers it with nothing; for meetings that is read as an empty line, not a failed request ([Transcription](features/TRANSCRIPTION.md#deepgram-and-gemini-live)).
- **Meeting excerpt:** A selected audio time range exported with matching transcript text. Audio is cut after decoding; crossing transcript segments are included in full with clipped/rebased timestamps, and meeting-wide notes are omitted ([Meetings](features/MEETINGS.md#excerpts)).
- **Meeting deletion:** A confirmed request whose completion is acknowledged by the storage worker after audio and database removal. Audio-removal errors retain the database record and allow retry; this differs from audio-cap eviction, which always retains transcript and notes ([Meetings](features/MEETINGS.md#storage-and-the-audio-cap)).
- **Meeting toggle chord:** Optional Windows shortcut that starts or stops a meeting once per physical press. It shares the push-to-talk hook but cannot equal or contain the whole dictation chord, or be contained by it; no chord is assigned by default ([Meetings](features/MEETINGS.md#start--stop-shortcut)).
- **Re-run final pass:** An explicit, confirmed Deepgram upload of retained meeting audio, labelled **Transcribe recording** when the meeting has no transcript yet. A successful transaction replaces the transcript and resets speaker names while preserving notes and title; missing audio, a silent recording, provider failure, or an empty result leaves the old transcript intact, and the reason is kept as the meeting's transcript status ([Meetings](features/MEETINGS.md#re-run-a-saved-meeting)).
- **Silence watchdog:** The live check that a meeting track is hearing something. Each track's loudest 100 ms window is compared with a -85 dBFS floor (never exact zero); the microphone under it for 45 s, or the call under it for 2 minutes while the call app is playing, raises one notice during the call ([Meetings](features/MEETINGS.md#capture)).
- **Spool** is a temporary recording of one meeting channel (`me.wav` or `them.wav`). Hark encrypts each stream and finalizes its length when recording stops. Recovery can also repair the size fields of legacy plain WAV files ([spool.rs:179-194](../crates/hark-audio/src/spool.rs#L179-L194), [recovery](../crates/hark-audio/src/spool.rs#L279-L318)).
- **Storage cap:** The circular limit on meeting audio kept on disk (`[meeting] audio_cap_mb = 5120`, 5 GiB displayed as 5 GB). It removes oldest completed recordings' audio while preserving transcripts and notes. Recording/processing meetings are protected; zero still allows temporary files until processing finishes ([README: Meetings privacy](../README.md#meetings), [Meetings](features/MEETINGS.md#storage-and-the-audio-cap)).
- **Transcript status:** A meeting's final-pass state in `meetings.transcript_status`: `pending` (with the next retry time) while a pass that could not reach Deepgram waits to retry, `failed:<reason>` once Hark stops trying, NULL when nothing is outstanding. A label, never transcript content; the retry schedule itself lives in a `.transcript-pending` marker in the meeting folder ([Meetings](features/MEETINGS.md#deepgram-final-pass), [Data Storage](core/DATA_STORAGE.md#schema)).
- **Tray daemon:** Hark's normal hidden state: the pipeline remains active while the settings, history, and stats window opens only on demand ([README: Architecture](../README.md#architecture)).
- **Verbatim / Smart:** Gemini rendering modes. Verbatim preserves the literal transcript and is the default; Smart removes disfluencies and formats within the same provider turn ([Transcription](features/TRANSCRIPTION.md#deepgram-and-gemini-live)).
- **Insights:** Local, period-based numeric dictation details retained for up to 366 days independently of transcript history, plus lifetime totals. Reset stats clears numeric details and counters; retained transcripts remain available for separately opted-in word analysis ([Data Storage](core/DATA_STORAGE.md#lifetime-stats-and-detailed-insights)).
- **Measured pace:** Words from dictations with known clip duration divided by that duration, including capture padding; older missing durations are excluded and coverage is shown ([Desktop UI](features/DESKTOP_UI.md#interpreting-insights)).
- **Words in invocation output:** The full inserted word count on rows where an invocation fired, including surrounding speech for anywhere-scope invocations; separate from dictated words ([Invocations](features/INVOCATIONS.md#edge-cases)).
- **Parchment:** One of six appearances (System, Light, Dark, Solarized Light, Solarized Dark, Parchment). It is light-only and fills both the light and dark palette slots, so it stays light when the OS resolves to dark ([appearance.rs:8-21](../crates/hark-app/src/theme/appearance.rs#L8-L21), [appearance.rs:57-69](../crates/hark-app/src/theme/appearance.rs#L57-L69)).
- **Wizard lettering:** A Settings → Appearance checkbox that sets text in Alegreya and titles and drop caps in Cinzel Decorative, instead of the default Inter. Until the user chooses, it follows the theme (on for Parchment, off elsewhere); once chosen, the choice holds on every theme ([lettering.rs:1-4](../crates/hark-app/src/theme/lettering.rs#L1-L4), [lettering.rs:9-14](../crates/hark-app/src/theme/lettering.rs#L9-L14), [fonts.rs:12-13](../crates/hark-app/src/theme/fonts.rs#L12-L13)).
- **Book view:** An optional List | Book renderer for the Spellbook and Invocations pages. Entries are packed onto facing pages and turned with controls or PageUp/PageDown/Home/End; List stays the default until the user chooses Book ([book.rs:1-4](../crates/hark-app/src/ui/book.rs#L1-L4), [book.rs:29-31](../crates/hark-app/src/ui/book.rs#L29-L31), [book.rs:43-50](../crates/hark-app/src/ui/book.rs#L43-L50)).
- **Drop cap:** The large colored first letter that opens each entry in the book view. It is shown as a capital even when the phrase is lowercase; only the display changes ([book.rs:398-415](../crates/hark-app/src/ui/book.rs#L398-L415), [spellbook/book.rs:1-4](../crates/hark-app/src/ui/spellbook/book.rs#L1-L4), [invocations/book.rs:1-4](../crates/hark-app/src/ui/invocations/book.rs#L1-L4)).
- **Speaker roster:** The per-meeting table of speaker labels and color slots, built once per view refresh, export or notes render. Slot order is Me first, then first transcribed appearance, then added speakers; two speakers sharing a label (ignoring case and surrounding spaces) are one person ([speakers.rs:135-142](../crates/hark-meeting/src/speakers.rs#L135-L142), [speakers.rs:247-248](../crates/hark-meeting/src/speakers.rs#L247-L248)).
- **Speaker key:** One speaker identity within a meeting: `Me` (any microphone line), `Them` (a call line with no diarized speaker), `Diarized(n)` (a Deepgram or window-encoded Gemini id), or `Added(n)` (a speaker the user created while reassigning a line). Unnamed, they read "Me", "Them", "Speaker 2", "Window 3 · Speaker 1" and "Other speaker 1" ([speakers.rs:26-37](../crates/hark-meeting/src/speakers.rs#L26-L37), [speakers.rs:98-112](../crates/hark-meeting/src/speakers.rs#L98-L112)).
- **Speaker color:** A speaker's hue from its roster slot. Slot 0 is Me and always Blue, and no one else is; the next five slots take Gold, Violet, Teal, Rose and Green, and past six speakers the hues repeat, while the name beside every mark never does ([theme.rs:221-230](../crates/hark-app/src/theme.rs#L221-L230)).
- **Guessed name:** A speaker name Hark filled in from a name said in the call, kept distinct from a user-typed one. A later guess may replace a guess; a user name is never replaced, and saving a guessed name unchanged confirms it as the user's ([meetings.rs:80-86](../crates/hark-store/src/meetings.rs#L80-L86), [guess.rs:1-10](../crates/hark-meeting/src/speakers/guess.rs#L1-L10), [speakers.rs:113-117](../crates/hark-app/src/ui/meetings/speakers.rs#L113-L117)).
<!-- END:AUTOGEN hark_14_glossary_terms -->

---

<!-- BEGIN:AUTOGEN hark_14_glossary_acronyms -->
## Acronyms

| Acronym | Expansion | Use in Hark |
|---|---|---|
| BYOK | Bring your own key | User-owned cloud provider credentials |
| ML-DSA | Module-Lattice Digital Signature Algorithm (FIPS 204) | Post-quantum release signatures (`ML-DSA-87`) verified by `hark-update` |
| ML-KEM | Module-Lattice Key-Encapsulation Mechanism (FIPS 203) | Hybrid post-quantum TLS 1.3 key exchange (`X25519MLKEM768`, `SECP256R1MLKEM768`) |
| PTT | Push to talk | Hold-to-record interaction |
| RMS | Root mean square | Audio loudness measurement used by the gate |
| STT | Speech to text | Cloud or on-device transcription |
| SPSC | Single producer, single consumer | Core ring-buffer ownership model; extra readers are immutable handles |
| UI | User interface | egui window, tray, overlay, and status surfaces |
| WAV | Waveform Audio File Format | Complete PCM16 container sent to batch adapters |
| WebSocket | WebSocket protocol | Bidirectional transport used by Gemini Live and OpenAI live |
<!-- END:AUTOGEN hark_14_glossary_acronyms -->

---

**AEC (acoustic echo cancellation):** processing that uses playback audio as a
reference to reduce its echo in microphone input. Hark's
[standalone comparison](../tools/meeting-aec-bakeoff/RESULTS.md) measures candidate
engines. The shipped engine runs only when the optional **Reduce speaker echo**
setting is on, and it defaults off
([echo_cancellation](../crates/hark-config/src/meeting.rs#L127)).

## Testing

**Good test:** a test that caught a real mistake, or was written with a bug fix so
the bug cannot come back. The pages for each area list theirs under *Regression
tests to keep*. When one fails at random, look for a race before calling it flaky:
`worker_reopens_admission_after_a_gated_hold`
([recovery_tests.rs](../crates/hark-pipeline/src/worker/recovery_tests.rs)) looked
flaky in CI and had found one.

## Mac native integration

- **CGEventTap:** Quartz’s keyboard event stream, used by Hark for held shortcuts, shortcut recording and meeting toggles. It runs on a dedicated Core Foundation run loop.
- **Apple Silicon / ARM64:** the supported Mac processor architecture. Hark publishes `-macos-arm64.dmg` installers for Apple Silicon Macs running macOS 14.2 or later.
- **Core Audio process tap:** macOS 14.2+ capture of selected processes or the system mix, used for the meeting’s Them track.
- **TCC permissions:** macOS user approvals for microphone access, global input observation, text insertion and system audio/screen capture. These are separate from an app’s code signature.
- **Developer ID and notarization:** the publisher signature and Apple assessment required by Hark’s production Mac package and self-update verification; ad-hoc development signatures are not an update trust anchor.
