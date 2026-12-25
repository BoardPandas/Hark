<!-- PAGE_ID: hark_07_transcription -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-stt/src/lib.rs](../../crates/hark-stt/src/lib.rs)
- [crates/hark-stt/src/config.rs](../../crates/hark-stt/src/config.rs)
- [crates/hark-stt/src/openai_compatible.rs](../../crates/hark-stt/src/openai_compatible.rs)
- [crates/hark-stt/src/openai_transcribe.rs](../../crates/hark-stt/src/openai_transcribe.rs)
- [crates/hark-stt/src/deepgram.rs](../../crates/hark-stt/src/deepgram.rs)
- [crates/hark-stt/src/gemini.rs](../../crates/hark-stt/src/gemini.rs#L228-L269)
- [crates/hark-stt/tests/gemini_pure.rs](../../crates/hark-stt/tests/gemini_pure.rs#L159-L228)
- [crates/hark-stt/src/gemini_live.rs](../../crates/hark-stt/src/gemini_live.rs)
- [crates/hark-stt/src/gemini_live/budget.rs](../../crates/hark-stt/src/gemini_live/budget.rs)
- [crates/hark-stt/src/gemini_live/mode.rs](../../crates/hark-stt/src/gemini_live/mode.rs)
- [crates/hark-stt/src/gemini_live/wire.rs](../../crates/hark-stt/src/gemini_live/wire.rs)
- [crates/hark-stt/src/gemini_live/session.rs](../../crates/hark-stt/src/gemini_live/session.rs)
- [crates/hark-stt/src/openai_live.rs](../../crates/hark-stt/src/openai_live.rs)
- [crates/hark-stt/src/openai_live/budget.rs](../../crates/hark-stt/src/openai_live/budget.rs)
- [crates/hark-stt/src/openai_live/wire.rs](../../crates/hark-stt/src/openai_live/wire.rs)
- [crates/hark-stt/src/openai_live/session.rs](../../crates/hark-stt/src/openai_live/session.rs)
- [crates/hark-stt/src/openai_live/turn.rs](../../crates/hark-stt/src/openai_live/turn.rs)
- [crates/hark-stt/src/openai_live/server_error.rs](../../crates/hark-stt/src/openai_live/server_error.rs)
- [crates/hark-stt/src/openai_live/resample.rs](../../crates/hark-stt/src/openai_live/resample.rs)
- [crates/hark-stt/src/live_transport.rs](../../crates/hark-stt/src/live_transport.rs)
- [crates/hark-stt/src/wav.rs](../../crates/hark-stt/src/wav.rs)
- [crates/hark-stt/src/error.rs](../../crates/hark-stt/src/error.rs)
- [crates/hark-stt/src/metrics.rs](../../crates/hark-stt/src/metrics.rs)
- [crates/hark-stt/src/meeting.rs](../../crates/hark-stt/src/meeting.rs)
- [crates/hark-stt/src/meeting_gemini.rs](../../crates/hark-stt/src/meeting_gemini.rs#L52-L148)
- [crates/hark-pipeline/src/route.rs](../../crates/hark-pipeline/src/route.rs#L12-L61)
- [crates/hark-pipeline/src/worker.rs](../../crates/hark-pipeline/src/worker.rs#L501-L561)

</details>

# Transcription (STT Providers)

> **Related Pages**: [Architecture](../core/ARCHITECTURE.md), [On-Device STT](ON_DEVICE_STT.md), [Spellbook](SPELLBOOK.md), [Voice Cleanup](VOICE_CLEANUP.md), [Meetings](MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_07_transcription_trait -->
## Batch and Live Provider Traits

The worker calls `SttProvider::transcribe` with a complete 16 kHz mono WAV. For streaming, the pump opens one `LiveSession` per hold, pushes mono samples at the adapter's `input_rate()` and calls `finish` at release. Both paths return a `Transcript`. The worker uses `text` for spellbook correction and invocation matching. A provider-supplied `cleaned` value skips the separate cleanup call ([lib.rs:70-129](../../crates/hark-stt/src/lib.rs#L70-L129), [shape.rs:19-38](../../crates/hark-pipeline/src/worker/shape.rs#L19-L38)).

```mermaid
classDiagram
    class SttProvider {
        +transcribe(wav_bytes) Transcript
        +label() str
    }
    class LiveStt {
        +start_session() LiveSession
        +input_rate() u32
    }
    class LiveSession {
        +push(samples)
        +finish() Transcript
    }
    class GeminiLive
    class OpenAiLive
    SttProvider <|.. GeminiLive
    LiveStt <|.. GeminiLive
    SttProvider <|.. OpenAiLive
    LiveStt <|.. OpenAiLive
    LiveStt --> LiveSession
```

`build` supports six adapter kinds. Settings route to Deepgram, OpenAI-compatible, OpenAI gpt-transcribe, OpenAI live or Gemini Live. Only the two live adapters implement `LiveStt`. Primary [on-device STT](ON_DEVICE_STT.md) skips both cloud dictation builders, including speculative startup on key-down ([lib.rs:170-234](../../crates/hark-stt/src/lib.rs#L170-L234), [route.rs:12-61](../../crates/hark-pipeline/src/route.rs#L12-L61), [plan.rs:214-251](../../crates/hark-pipeline/src/plan.rs#L214-L251)).

The retired `gemini_spike` example was a probe. The sixth adapter, `hark_stt::ProviderKind::Gemini`, still supports HTTP Interactions. It requires nonblank `raw` text and returns a rewrite only when requested, nonblank and different from `raw`. The parser tests cover both fields and malformed replies. Selecting Gemini in Settings routes finished clips through Gemini Live ([gemini.rs:228-269](../../crates/hark-stt/src/gemini.rs#L228-L269), [gemini.rs:349-357](../../crates/hark-stt/src/gemini.rs#L349-L357), [gemini_pure.rs:159-228](../../crates/hark-stt/tests/gemini_pure.rs#L159-L228), [route.rs:45-61](../../crates/hark-pipeline/src/route.rs#L45-L61)).

**Request timeouts.** HTTP dictation allows 6 s plus half the clip duration, up to 15 s for clips of 18 s or longer. The adapter estimates duration from WAV size. A ready on-device Backup substitutes `fallback_after_ms` for this bound. Meeting chunks use a fixed 15 s HTTP timeout. The request's timeout overrides the shared client's total, so the adapter passes the same bound to error reporting ([lib.rs:28-68](../../crates/hark-stt/src/lib.rs#L28-L68), [lib.rs:131-168](../../crates/hark-stt/src/lib.rs#L131-L168), [plan.rs:228-237](../../crates/hark-pipeline/src/plan.rs#L228-L237), [lib.rs:305-331](../../crates/hark-stt/src/lib.rs#L305-L331)).

The shared blocking client has a 3 s connect timeout and a 15 s default total. Each live adapter runs WebSocket I/O on a private current-thread Tokio runtime. Both transports use `hark-crypto` for TLS 1.3, 256-bit AEAD suites, preferred hybrid key exchange and compiled-in Mozilla roots ([lib.rs:236-265](../../crates/hark-stt/src/lib.rs#L236-L265), [live_transport.rs:18-37](../../crates/hark-stt/src/live_transport.rs#L18-L37), [live_transport.rs:71-76](../../crates/hark-stt/src/live_transport.rs#L71-L76), [tls.rs:26-79](../../crates/hark-crypto/src/tls.rs#L26-L79)).

Sources: [lib.rs:70-129](../../crates/hark-stt/src/lib.rs#L70-L129), [shape.rs:19-38](../../crates/hark-pipeline/src/worker/shape.rs#L19-L38), [route.rs:12-61](../../crates/hark-pipeline/src/route.rs#L12-L61), [plan.rs:214-251](../../crates/hark-pipeline/src/plan.rs#L214-L251), [gemini.rs:228-269](../../crates/hark-stt/src/gemini.rs#L228-L269), [gemini_pure.rs:159-228](../../crates/hark-stt/tests/gemini_pure.rs#L159-L228), [live_transport.rs:18-37](../../crates/hark-stt/src/live_transport.rs#L18-L37), [tls.rs:26-79](../../crates/hark-crypto/src/tls.rs#L26-L79)
<!-- END:AUTOGEN hark_07_transcription_trait -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_openai -->
## OpenAI-Compatible and gpt-transcribe Adapters

Both adapters POST a hand-built multipart body to `{base_url}/audio/transcriptions`, authenticate with a Bearer token, and parse the same JSON `text` envelope. Buffering multipart data keeps transport failures classifiable and makes boundary construction testable ([openai_compatible.rs:1-10](../../crates/hark-stt/src/openai_compatible.rs#L1-L10), [openai_compatible.rs:105-203](../../crates/hark-stt/src/openai_compatible.rs#L105-L203)). Each request carries its own total timeout, scaled to the clip as described under [Request timeouts](#batch-and-live-provider-traits) ([openai_compatible.rs:168-173](../../crates/hark-stt/src/openai_compatible.rs#L168-L173)).

The model determines which vocabulary field carries the Spellbook.

| Contract | Models | Spellbook bias |
|---|---|---|
| OpenAI-compatible | Whisper-family endpoints, including compatible third parties | One ordered, budgeted comma-separated `prompt` glossary ([openai_compatible.rs:62-103](../../crates/hark-stt/src/openai_compatible.rs#L62-L103)) |
| OpenAI gpt-transcribe | OpenAI's gpt-transcribe contract | Repeated `keywords[]` fields with `languages[]=en` and no synthetic `prompt` ([openai_transcribe.rs:63-85](../../crates/hark-stt/src/openai_transcribe.rs#L63-L85)) |

Selecting a gpt-transcribe model uses `OpenAiTranscribe`, while Whisper-compatible models keep the prompt-based adapter. Both return verbatim `Transcript` values with `cleaned: None` ([openai_transcribe.rs:87-138](../../crates/hark-stt/src/openai_transcribe.rs#L87-L138)). The multipart endpoint rejects `gpt-live-transcribe`, so `uses_keywords_biasing` excludes it and OpenAI routes it to the realtime adapter when available ([config provider.rs:143-183](../../crates/hark-config/src/provider.rs#L143-L183), [OpenAI Live Transcribe](#openai-live-transcribe)).
<!-- END:AUTOGEN hark_07_transcription_openai -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_deepgram -->
## Deepgram and Gemini Live

Deepgram posts a WAV to `/v1/listen` with `Token` authentication, `smart_format=true` and one URL-encoded `keyterm` per spellbook term. It reads the first alternative in the first channel ([deepgram.rs:39-117](../../crates/hark-stt/src/deepgram.rs#L39-L117), [adapter_pure.rs:113-149](../../crates/hark-stt/tests/adapter_pure.rs#L113-L149)).

Gemini Live connects directly to Google's fixed WebSocket. For inherited cleanup and meeting notes, edit **Cleanup provider → Gemini chat base URL**. This changes only the chat address ([gemini_live.rs:57-59](../../crates/hark-stt/src/gemini_live.rs#L57-L59), [form.rs:161-167](../../crates/hark-app/src/ui/settings/form.rs#L161-L167), [cleanup.rs:124-142](../../crates/hark-app/src/ui/settings/cleanup.rs#L124-L142)).

Gemini Live accepts 16 kHz PCM16, disables automatic activity detection and sends up to 1,000 vocabulary terms. On each push it drains up to 64 immediately available frames. A shared timer-free driver turn avoids a timer tick per chunk. The session tests check chunk sizes, the final partial chunk and draining with timers disabled ([wire.rs:12-51](../../crates/hark-stt/src/gemini_live/wire.rs#L12-L51), [gemini_live.rs:195-216](../../crates/hark-stt/src/gemini_live.rs#L195-L216), [session.rs:147-166](../../crates/hark-stt/src/gemini_live/session.rs#L147-L166), [session_tests.rs:77-128](../../crates/hark-stt/src/gemini_live/session_tests.rs#L77-L128)).

| Gemini Live turn | Maximum wait between frames | Total finalization ceiling |
|---|---|---|
| Stream during a hold | 1.5 s | 15 s |
| Replay a finished dictation | 8 s | 15 s |
| Transcribe a meeting chunk | 15 s | 45 s |

Both Gemini dictation ceilings use `TOTAL_TIMEOUT_MS`. When a turn still needs finalization, the client sends `activityEnd` then `audioStreamEnd`. A close or EOF before `generationComplete` or `turnComplete` fails the turn even after some final segments arrived. Only a quiet meeting chunk can return empty on timeout without interim or final text. The tests distinguish silence from disconnects and check that text sharing the completion frame survives ([budget.rs:14-48](../../crates/hark-stt/src/gemini_live/budget.rs#L14-L48), [budget.rs:68-92](../../crates/hark-stt/src/gemini_live/budget.rs#L68-L92), [session.rs:175-265](../../crates/hark-stt/src/gemini_live/session.rs#L175-L265), [privacy_tests.rs:80-152](../../crates/hark-stt/src/gemini_live/session/privacy_tests.rs#L80-L152)).

**Verbatim** preserves fillers and corrections. **Smart** requests formatting in the same turn and mirrors the result in both `text` and `cleaned`. Smart can interpret dictated prompts as instructions. A recognized model refusal fails the turn so the preserved clip can be transcribed literally. Gemini's cloud replay always uses Verbatim over WebSockets, leaving the configured [cleanup voice](VOICE_CLEANUP.md) available. Gemini needs HTTP prewarming only when cleanup uses that connection ([mode.rs:9-37](../../crates/hark-stt/src/gemini_live/mode.rs#L9-L37), [mode.rs:49-122](../../crates/hark-stt/src/gemini_live/mode.rs#L49-L122), [route.rs:113-131](../../crates/hark-pipeline/src/route.rs#L113-L131), [plan.rs:275-285](../../crates/hark-pipeline/src/plan.rs#L275-L285)).

### Deepgram meeting final pass

The separate [meeting](MEETINGS.md) adapter sends a stereo recording with `multichannel`, `diarize` and `utterances` enabled. It uses the retained MP3 unchanged when available or streams the WAV pair. Channel 0 stays “Me” without a speaker label. The parser drops blank utterances, clamps times to the recording and sorts them by start time and channel ([rerun.rs:197-250](../../crates/hark-pipeline/src/meeting/rerun.rs#L197-L250), [meeting.rs:131-150](../../crates/hark-stt/src/meeting.rs#L131-L150), [meeting.rs:175-231](../../crates/hark-stt/src/meeting.rs#L175-L231)).

The final pass allows 15 s to connect and 15 minutes overall. Only `FailureKind::Network` is eligible for automatic retry. The classifier checks nested I/O errors for interrupted uploads and keeps authentication, rate limits, provider failures and bad audio separate ([meeting.rs:23-84](../../crates/hark-stt/src/meeting.rs#L23-L84), [meeting.rs:239-302](../../crates/hark-stt/src/meeting.rs#L239-L302)).

Sources: [deepgram.rs:39-117](../../crates/hark-stt/src/deepgram.rs#L39-L117), [adapter_pure.rs:113-149](../../crates/hark-stt/tests/adapter_pure.rs#L113-L149), [wire.rs:12-51](../../crates/hark-stt/src/gemini_live/wire.rs#L12-L51), [gemini_live.rs:195-216](../../crates/hark-stt/src/gemini_live.rs#L195-L216), [form.rs:161-167](../../crates/hark-app/src/ui/settings/form.rs#L161-L167), [cleanup.rs:124-142](../../crates/hark-app/src/ui/settings/cleanup.rs#L124-L142), [session.rs:147-166](../../crates/hark-stt/src/gemini_live/session.rs#L147-L166), [session_tests.rs:77-128](../../crates/hark-stt/src/gemini_live/session_tests.rs#L77-L128), [budget.rs:14-48](../../crates/hark-stt/src/gemini_live/budget.rs#L14-L48), [privacy_tests.rs:80-152](../../crates/hark-stt/src/gemini_live/session/privacy_tests.rs#L80-L152), [mode.rs:9-37](../../crates/hark-stt/src/gemini_live/mode.rs#L9-L37), [route.rs:113-131](../../crates/hark-pipeline/src/route.rs#L113-L131), [plan.rs:275-285](../../crates/hark-pipeline/src/plan.rs#L275-L285), [rerun.rs:197-250](../../crates/hark-pipeline/src/meeting/rerun.rs#L197-L250), [meeting.rs:131-150](../../crates/hark-stt/src/meeting.rs#L131-L150)
<!-- END:AUTOGEN hark_07_transcription_deepgram -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_openai_live -->
## OpenAI Live Transcribe

For the OpenAI provider, `live = true` or a `gpt-live-` model selects realtime dictation with the same API key. A build without live support, meeting chunks and cloud fallback use the pinned batch model or default to gpt-transcribe. Live returns verbatim text, so [Voice Cleanup](VOICE_CLEANUP.md) can still run ([provider.rs:143-183](../../crates/hark-config/src/provider.rs#L143-L183), [route.rs:12-43](../../crates/hark-pipeline/src/route.rs#L12-L43), [route.rs:63-98](../../crates/hark-pipeline/src/route.rs#L63-L98), [route.rs:100-143](../../crates/hark-pipeline/src/route.rs#L100-L143), [openai_live.rs:290-329](../../crates/hark-stt/src/openai_live.rs#L290-L329)).

1. **Connect.** The client opens `/realtime?intent=transcription` with a sensitive Bearer header. It sends `session.update` without waiting for `session.updated`. A bad key can surface on a subsequent read even after a successful upgrade ([wire.rs:29-52](../../crates/hark-stt/src/openai_live/wire.rs#L29-L52), [session.rs:50-61](../../crates/hark-stt/src/openai_live/session.rs#L50-L61), [session.rs:77-98](../../crates/hark-stt/src/openai_live/session.rs#L77-L98)).
2. **Configure.** The update requests 24 kHz PCM, English, `delay: "xhigh"` and no server turn detection. Keyword sanitization strips angle brackets, normalizes whitespace and removes empty or duplicate terms. An empty list is omitted ([wire.rs:10-24](../../crates/hark-stt/src/openai_live/wire.rs#L10-L24), [wire.rs:53-104](../../crates/hark-stt/src/openai_live/wire.rs#L53-L104)).
3. **Stream.** The session appends base64 PCM16 in 2,400-sample chunks (100 ms). Each push drains up to 64 immediately available frames. Tests check that the drain sees queued events and that an empty drain needs no timer ([openai_live.rs:269-288](../../crates/hark-stt/src/openai_live.rs#L269-L288), [session.rs:121-146](../../crates/hark-stt/src/openai_live/session.rs#L121-L146), [tests.rs:630-659](../../crates/hark-stt/src/openai_live/session/tests.rs#L630-L659)).
4. **Commit.** On release, the adapter appends the tail, pads short turns to 100 ms and sends `input_audio_buffer.commit`. Both read paths feed the same `Turn`. It counts deltas, retains up to eight early outcomes and accepts only the item identified by the first commit acknowledgement after the client's commit ([openai_live.rs:290-329](../../crates/hark-stt/src/openai_live.rs#L290-L329), [session.rs:217-283](../../crates/hark-stt/src/openai_live/session.rs#L217-L283), [turn.rs:8-121](../../crates/hark-stt/src/openai_live/turn.rs#L8-L121)).

The socket allows 4 s to connect and 5 s per write. Finalization permits 3 s between frames for a streamed turn and 8 s for a replay. Both share the 15 s `TOTAL_TIMEOUT_MS` ceiling, so deltas cannot extend the wait indefinitely ([budget.rs:4-53](../../crates/hark-stt/src/openai_live/budget.rs#L4-L53)).

**Test connection** exercises the realtime endpoint. `OpenAiLive::transcribe` upsamples the whole 16 kHz WAV to 24 kHz before entering the runtime, then runs a replay session. An empty live result counts as failure, allowing REST fallback with the preserved clip ([openai_live.rs:313-328](../../crates/hark-stt/src/openai_live.rs#L313-L328), [route.rs:100-112](../../crates/hark-pipeline/src/route.rs#L100-L112)). The separate `openai_live_probe` example can print raw server frames, so use a non-sensitive fixture ([openai_live.rs:211-238](../../crates/hark-stt/src/openai_live.rs#L211-L238), [resample.rs:7-38](../../crates/hark-stt/src/openai_live/resample.rs#L7-L38), [session.rs:285-304](../../crates/hark-stt/src/openai_live/session.rs#L285-L304), [openai_live_probe.rs:1-35](../../crates/hark-stt/examples/openai_live_probe.rs#L1-L35)).

OpenAI errors retain machine-readable fields and discard free-form server messages. Invalid credentials and close code 3000 map to 401. Quota, access problems and close code 3003 map to 403. Rate limits have their own error. The adapter also scrubs the key, `sk-` fragments and Bearer tokens from diagnostics ([server_error.rs:65-138](../../crates/hark-stt/src/openai_live/server_error.rs#L65-L138), [openai_live.rs:85-160](../../crates/hark-stt/src/openai_live.rs#L85-L160)).

Sources: [provider.rs:143-183](../../crates/hark-config/src/provider.rs#L143-L183), [route.rs:12-43](../../crates/hark-pipeline/src/route.rs#L12-L43), [openai_live.rs:290-329](../../crates/hark-stt/src/openai_live.rs#L290-L329), [wire.rs:29-52](../../crates/hark-stt/src/openai_live/wire.rs#L29-L52), [session.rs:50-61](../../crates/hark-stt/src/openai_live/session.rs#L50-L61), [tests.rs:630-659](../../crates/hark-stt/src/openai_live/session/tests.rs#L630-L659), [turn.rs:8-121](../../crates/hark-stt/src/openai_live/turn.rs#L8-L121), [budget.rs:4-53](../../crates/hark-stt/src/openai_live/budget.rs#L4-L53), [resample.rs:7-38](../../crates/hark-stt/src/openai_live/resample.rs#L7-L38), [openai_live_probe.rs:1-35](../../crates/hark-stt/examples/openai_live_probe.rs#L1-L35), [server_error.rs:65-138](../../crates/hark-stt/src/openai_live/server_error.rs#L65-L138)
<!-- END:AUTOGEN hark_07_transcription_openai_live -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_wav -->
## WAV and Streaming Audio

The batch encoder clamps `f32` samples and writes a 16 kHz mono PCM16 WAV. Replay walks RIFF chunks and validates the format before decoding samples. Both live adapters use `samples_to_pcm16_le` for wire audio. The WAV tests cover round-trip samples, an incorrect rate and invalid input ([wav.rs:7-47](../../crates/hark-stt/src/wav.rs#L7-L47), [wav.rs:64-126](../../crates/hark-stt/src/wav.rs#L64-L126), [adapter_pure.rs:272-323](../../crates/hark-stt/tests/adapter_pure.rs#L272-L323)).

The [audio pump](AUDIO_CAPTURE.md) resamples directly from the device to the adapter's rate, 24 kHz for OpenAI live. It streams at capture level and logs any gain the finished clip would have needed ([stream.rs:114-129](../../crates/hark-pipeline/src/stream.rs#L114-L129), [stream.rs:156-187](../../crates/hark-pipeline/src/stream.rs#L156-L187), [wire.rs:10-14](../../crates/hark-stt/src/openai_live/wire.rs#L10-L14)).

**Long holds.** Gemini Live and OpenAI live check `[audio] max_hold_s` during upload and again at key-up. Releasing exactly at the limit still allows the tail. Once the hold exceeds it, Hark discards the live turn. On a normal key-up it transcribes the most recent `max_hold_s` seconds plus available pre-roll and tail from the ring buffer ([stream.rs:64-84](../../crates/hark-pipeline/src/stream.rs#L64-L84), [window.rs:32-56](../../crates/hark-audio/src/window.rs#L32-L56), [worker.rs:506-525](../../crates/hark-pipeline/src/worker.rs#L506-L525)).

A discarded live turn still counts as the first attempt under the [retry policy](#errors-and-metrics). History records the duration of the retained clip and the model that produced its text ([worker.rs:546-561](../../crates/hark-pipeline/src/worker.rs#L546-L561), [record.rs:37-48](../../crates/hark-pipeline/src/worker/record.rs#L37-L48), [recovery_tests.rs:279-327](../../crates/hark-pipeline/src/worker/recovery_tests.rs#L279-L327)). If the shortcut listener missed the release and the hold is already over the limit, Hark discards the recording to avoid pasting unrelated audio ([worker.rs:208-228](../../crates/hark-pipeline/src/worker.rs#L208-L228)).

Sources: [wav.rs:7-47](../../crates/hark-stt/src/wav.rs#L7-L47), [adapter_pure.rs:272-323](../../crates/hark-stt/tests/adapter_pure.rs#L272-L323), [stream.rs:64-84](../../crates/hark-pipeline/src/stream.rs#L64-L84), [wire.rs:10-14](../../crates/hark-stt/src/openai_live/wire.rs#L10-L14), [window.rs:32-56](../../crates/hark-audio/src/window.rs#L32-L56), [worker.rs:498-561](../../crates/hark-pipeline/src/worker.rs#L498-L561), [record.rs:37-71](../../crates/hark-pipeline/src/worker/record.rs#L37-L71), [recovery_tests.rs:238-328](../../crates/hark-pipeline/src/worker/recovery_tests.rs#L238-L328)
<!-- END:AUTOGEN hark_07_transcription_wav -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_errors -->
## Errors and Metrics

HTTP 401 and 403 retain the status and a filtered reason. HTTP 429 carries the retry delay when available. Other unsuccessful responses retain only their status. JSON errors identify a category and position. Transport failures use fixed labels to keep credentials, vocabulary and response text out of diagnostics ([error.rs:81-146](../../crates/hark-stt/src/error.rs#L81-L146), [error.rs:150-182](../../crates/hark-stt/src/error.rs#L150-L182), [adapter_pure.rs:151-245](../../crates/hark-stt/tests/adapter_pure.rs#L151-L245)).

Gemini Live reports WebSocket error categories and numeric close codes. Unknown JSON field names become `<unknown>`. A live turn exceeding its finalization budget reports `Stalled`. An HTTP `Timeout` reports the connect bound for a connect timeout and the request bound otherwise ([session.rs:16-34](../../crates/hark-stt/src/gemini_live/session.rs#L16-L34), [wire.rs:161-197](../../crates/hark-stt/src/gemini_live/wire.rs#L161-L197), [session.rs:197-235](../../crates/hark-stt/src/gemini_live/session.rs#L197-L235), [error.rs:150-162](../../crates/hark-stt/src/error.rs#L150-L162)).

**Retry budget.** An initial batch request can retry once on timeout or a connection failure. Authentication, rate limits and stalled turns do not qualify. If a live attempt already failed, replaying the preserved clip consumes the one cloud retry. A ready [on-device Backup](ON_DEVICE_STT.md) goes first after a stream failure, with cloud replay available if local decoding fails ([retry.rs:9-28](../../crates/hark-pipeline/src/retry.rs#L9-L28), [worker.rs:501-561](../../crates/hark-pipeline/src/worker.rs#L501-L561), [local.rs:218-263](../../crates/hark-pipeline/src/local.rs#L218-L263)).

**Meeting chunks.** Recording continues when connection problems pause live transcription. If the call ends during the pause, queued chunks can be missing unless a final pass succeeds. In Primary mode, a missing model or failed load appears as a local provider error ([live.rs:27-33](../../crates/hark-pipeline/src/meeting/live.rs#L27-L33), [live.rs:185-197](../../crates/hark-pipeline/src/meeting/live.rs#L185-L197), [live.rs:300-313](../../crates/hark-pipeline/src/meeting/live.rs#L300-L313)).

**Latency.** The worker records `Transcript::request_ms` as History's `stt_ms` separately from release-to-injection time. HTTP measures the finished clip's round trip. Each live adapter measures only `finish`. Both regression tests insert a 100 ms hold and check the reported interval against time since release ([lib.rs:70-81](../../crates/hark-stt/src/lib.rs#L70-L81), [record.rs:62-76](../../crates/hark-pipeline/src/worker/record.rs#L62-L76), [session_tests.rs:99-120](../../crates/hark-stt/src/gemini_live/session_tests.rs#L99-L120), [tests.rs:603-628](../../crates/hark-stt/src/openai_live/session/tests.rs#L603-L628)).

Sources: [error.rs:81-146](../../crates/hark-stt/src/error.rs#L81-L146), [adapter_pure.rs:151-245](../../crates/hark-stt/tests/adapter_pure.rs#L151-L245), [session.rs:16-34](../../crates/hark-stt/src/gemini_live/session.rs#L16-L34), [wire.rs:161-197](../../crates/hark-stt/src/gemini_live/wire.rs#L161-L197), [retry.rs:9-28](../../crates/hark-pipeline/src/retry.rs#L9-L28), [worker.rs:501-561](../../crates/hark-pipeline/src/worker.rs#L501-L561), [local.rs:218-263](../../crates/hark-pipeline/src/local.rs#L218-L263), [lib.rs:70-81](../../crates/hark-stt/src/lib.rs#L70-L81), [record.rs:62-76](../../crates/hark-pipeline/src/worker/record.rs#L62-L76), [session_tests.rs:99-120](../../crates/hark-stt/src/gemini_live/session_tests.rs#L99-L120), [tests.rs:603-628](../../crates/hark-stt/src/openai_live/session/tests.rs#L603-L628), [live.rs:228-256](../../crates/hark-pipeline/src/meeting/live.rs#L228-L256)
<!-- END:AUTOGEN hark_07_transcription_errors -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_gotchas -->
### Gemini Files meeting adapter

The separate Gemini [meeting final pass](MEETINGS.md) uploads one mono WAV window of at most five minutes at a time. It validates the upload location and returned file name, requests structured text and attempts remote deletion even when processing fails. A failed deletion is reported. Local mock tests exercise the upload and deletion sequence ([meeting_gemini.rs:52-148](../../crates/hark-stt/src/meeting_gemini.rs#L52-L148), [meeting_gemini.rs:198-228](../../crates/hark-stt/src/meeting_gemini.rs#L198-L228), [meeting_gemini.rs:531-590](../../crates/hark-stt/src/meeting_gemini.rs#L531-L590), [gemini_final.rs:22-70](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L22-L70)).

## Provider Gotchas

- Avoid logging `ProviderConfig`. Its `Debug` implementation redacts the key but includes the base URL and spellbook terms ([config.rs:58-74](../../crates/hark-stt/src/config.rs#L58-L74)).
- **Test connection** keeps a successful speech result when only Gemini's chat URL or a separate cleanup key changes. It hides the outdated cleanup result. Editing the shared speech key, even under **Cleanup provider** in Primary, clears the report and discards any pending result ([sections.rs:180-205](../../crates/hark-app/src/ui/settings/sections.rs#L180-L205), [test.rs:63-100](../../crates/hark-app/src/ui/settings/test.rs#L63-L100), [test.rs:286-343](../../crates/hark-app/src/ui/settings/test.rs#L286-L343)).
- For prompts and other literal dictation, select **Speech to text → Transcript → Verbatim**. Smart can act on spoken instructions, and the cleanup voice cannot restore omitted words ([form.rs:395-412](../../crates/hark-app/src/ui/settings/form.rs#L395-L412)).
- Set a fixed HTTP bound through `build_with_total_timeout`. A client-level timeout alone is overridden by the adapter's per-request value ([lib.rs:150-168](../../crates/hark-stt/src/lib.rs#L150-L168)).
- The app enables `live-stt` by default. Without `hark-stt/live`, `build_live` returns `None`. Both remaining live probes require that feature ([Cargo.toml:196-205](../../crates/hark-app/Cargo.toml#L196-L205), [lib.rs:203-234](../../crates/hark-stt/src/lib.rs#L203-L234), [Cargo.toml:71-79](../../crates/hark-stt/Cargo.toml#L71-L79)).

Sources: [meeting_gemini.rs:52-148](../../crates/hark-stt/src/meeting_gemini.rs#L52-L148), [gemini_final.rs:22-70](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L22-L70), [config.rs:58-74](../../crates/hark-stt/src/config.rs#L58-L74), [form.rs:395-412](../../crates/hark-app/src/ui/settings/form.rs#L395-L412), [sections.rs:191-205](../../crates/hark-app/src/ui/settings/sections.rs#L191-L205), [test.rs:111-160](../../crates/hark-app/src/ui/settings/test.rs#L111-L160), [lib.rs:150-168](../../crates/hark-stt/src/lib.rs#L150-L168), [Cargo.toml:196-205](../../crates/hark-app/Cargo.toml#L196-L205), [Cargo.toml:71-79](../../crates/hark-stt/Cargo.toml#L71-L79)
<!-- END:AUTOGEN hark_07_transcription_gotchas -->

---

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `a_close_before_turn_completion_rejects_partial_transcripts` ([hark-stt/src/gemini_live/session/privacy_tests.rs](../../crates/hark-stt/src/gemini_live/session/privacy_tests.rs)): half a sentence is never passed off as the whole one.
- `a_smart_refusal_becomes_an_error_so_the_clip_replays_verbatim` ([hark-stt/src/gemini_live/tests.rs](../../crates/hark-stt/src/gemini_live/tests.rs)): a model refusal is never typed at the cursor.
- `an_auth_error_carries_the_status_so_403_is_not_reported_as_a_bad_key` ([hark-stt/tests/adapter_pure.rs](../../crates/hark-stt/tests/adapter_pure.rs)): the error names the real problem.
