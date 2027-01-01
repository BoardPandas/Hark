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
- [crates/hark-pipeline/src/hear.rs](../../crates/hark-pipeline/src/worker/hear.rs#L65-L120)

</details>

# Transcription (STT Providers)

> **Related Pages**: [Architecture](../core/ARCHITECTURE.md), [On-Device STT](ON_DEVICE_STT.md), [Spellbook](SPELLBOOK.md), [Voice Cleanup](VOICE_CLEANUP.md), [Meetings](MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_07_transcription_trait -->
## Batch and Live Provider Traits

The worker calls `SttProvider::transcribe` with a complete 16 kHz mono WAV. For streaming, the pump opens one `LiveSession` per hold, pushes mono samples at the adapter's `input_rate()` and calls `finish` at release. Both paths return a `Transcript`. The worker uses `text` for spellbook correction and invocation matching. A provider-supplied `cleaned` value skips the separate cleanup call ([lib.rs:70-129](../../crates/hark-stt/src/lib.rs#L70-L129), [shape.rs:20-40](../../crates/hark-pipeline/src/worker/shape.rs#L20-L40)).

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

`build` supports six adapter kinds. Settings route to Deepgram, OpenAI-compatible, OpenAI gpt-transcribe, OpenAI live or Gemini Live. Only the two live adapters implement `LiveStt`. Primary [on-device STT](ON_DEVICE_STT.md) skips both cloud dictation builders, including speculative startup on key-down ([lib.rs:170-234](../../crates/hark-stt/src/lib.rs#L170-L234), [route.rs:12-61](../../crates/hark-pipeline/src/route.rs#L12-L61), [plan.rs:310-347](../../crates/hark-pipeline/src/plan.rs#L310-L347)).

The sixth adapter, `hark_stt::ProviderKind::Gemini`, supports HTTP Interactions. Both Interactions and Gemini Files reuse dedicated TLS clients that refuse redirects, keeping the key and audio at the intended destination ([gemini.rs:24-37](../../crates/hark-stt/src/gemini.rs#L24-L37), [gemini.rs:310-323](../../crates/hark-stt/src/gemini.rs#L310-L323), [meeting_gemini.rs:25-40](../../crates/hark-stt/src/meeting_gemini.rs#L25-L40), [meeting_upload.rs:115-149](../../crates/hark-stt/tests/meeting_upload.rs#L115-L149)). The Interactions parser requires nonblank `raw` text and returns a rewrite only when requested, nonblank and different from `raw`. The parser tests cover both fields and malformed replies. Selecting Gemini in Settings routes finished clips through Gemini Live ([gemini.rs:242-285](../../crates/hark-stt/src/gemini.rs#L242-L285), [gemini.rs:374-381](../../crates/hark-stt/src/gemini.rs#L374-L381), [gemini_pure.rs:159-228](../../crates/hark-stt/tests/gemini_pure.rs#L159-L228), [route.rs:45-61](../../crates/hark-pipeline/src/route.rs#L45-L61)).

**Request timeouts.** HTTP dictation allows 6 s plus half the clip duration, up to 15 s for clips of 18 s or longer. The adapter estimates duration from WAV size. A ready on-device Backup substitutes `fallback_after_ms` for this bound. Meeting chunks use a fixed 15 s HTTP timeout. The request's timeout overrides the shared client's total, so the adapter passes the same bound to error reporting ([lib.rs:28-68](../../crates/hark-stt/src/lib.rs#L28-L68), [lib.rs:131-168](../../crates/hark-stt/src/lib.rs#L131-L168), [plan.rs:324-333](../../crates/hark-pipeline/src/plan.rs#L324-L333), [lib.rs:305-331](../../crates/hark-stt/src/lib.rs#L305-L331)).

The shared blocking client has a 3 s connect timeout and a 15 s default total. Each live adapter runs WebSocket I/O on a private current-thread Tokio runtime. Both transports use `hark-crypto` for TLS 1.3, 256-bit AEAD suites, preferred hybrid key exchange and compiled-in Mozilla roots ([lib.rs:236-265](../../crates/hark-stt/src/lib.rs#L236-L265), [live_transport.rs:18-37](../../crates/hark-stt/src/live_transport.rs#L18-L37), [live_transport.rs:71-76](../../crates/hark-stt/src/live_transport.rs#L71-L76), [tls.rs:26-79](../../crates/hark-crypto/src/tls.rs#L26-L79)).

Sources: [lib.rs:70-129](../../crates/hark-stt/src/lib.rs#L70-L129), [shape.rs:20-40](../../crates/hark-pipeline/src/worker/shape.rs#L20-L40), [route.rs:12-61](../../crates/hark-pipeline/src/route.rs#L12-L61), [plan.rs:310-347](../../crates/hark-pipeline/src/plan.rs#L310-L347), [gemini.rs:242-285](../../crates/hark-stt/src/gemini.rs#L242-L285), [gemini_pure.rs:159-228](../../crates/hark-stt/tests/gemini_pure.rs#L159-L228), [live_transport.rs:18-37](../../crates/hark-stt/src/live_transport.rs#L18-L37), [tls.rs:26-79](../../crates/hark-crypto/src/tls.rs#L26-L79)
<!-- END:AUTOGEN hark_07_transcription_trait -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_openai -->
## OpenAI-Compatible and gpt-transcribe Adapters

Both adapters POST a hand-built multipart body to `{base_url}/audio/transcriptions`, authenticate with a Bearer token, and parse the same JSON `text` envelope. Buffering multipart data keeps transport failures classifiable and makes boundary construction testable ([openai_compatible.rs:1-10](../../crates/hark-stt/src/openai_compatible.rs#L1-L10), [openai_compatible.rs:105-192](../../crates/hark-stt/src/openai_compatible.rs#L105-L192)). Each request carries its own total timeout, scaled to the clip as described under [Request timeouts](#batch-and-live-provider-traits) ([openai_compatible.rs:168-173](../../crates/hark-stt/src/openai_compatible.rs#L168-L173)).

The model determines which vocabulary field carries the Spellbook. The `long_clip_probe` and `transcribe_spike` examples use the same batch model rules and reject realtime-only models ([openai_batch.rs:4-34](../../crates/hark-stt/examples/support/openai_batch.rs#L4-L34), [openai_batch.rs:41-53](../../crates/hark-stt/examples/support/openai_batch.rs#L41-L53)).

| Contract | Models | Spellbook bias |
|---|---|---|
| OpenAI-compatible | Whisper-family endpoints, including compatible third parties | One ordered, budgeted comma-separated `prompt` glossary ([openai_compatible.rs:62-103](../../crates/hark-stt/src/openai_compatible.rs#L62-L103)) |
| OpenAI gpt-transcribe | OpenAI's gpt-transcribe contract | Repeated `keywords[]` fields with `languages[]=en` and no synthetic `prompt` ([openai_transcribe.rs:63-85](../../crates/hark-stt/src/openai_transcribe.rs#L63-L85)) |

Selecting a gpt-transcribe model uses `OpenAiTranscribe`, while Whisper-compatible models keep the prompt-based adapter. Both return verbatim `Transcript` values with `cleaned: None` ([openai_transcribe.rs:87-123](../../crates/hark-stt/src/openai_transcribe.rs#L87-L123)). The multipart endpoint rejects `gpt-live-transcribe`, so `uses_keywords_biasing` excludes it and OpenAI routes it to the realtime adapter when available ([config provider.rs:143-183](../../crates/hark-config/src/provider.rs#L143-L183), [OpenAI Live Transcribe](#openai-live-transcribe)).
<!-- END:AUTOGEN hark_07_transcription_openai -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_deepgram -->
## Deepgram and Gemini Live

Deepgram posts a WAV to `/v1/listen` with `Token` authentication, `smart_format=true` and one URL-encoded `keyterm` per spellbook term. It reads the first alternative in the first channel ([deepgram.rs:39-106](../../crates/hark-stt/src/deepgram.rs#L39-L106), [adapter_pure.rs:113-149](../../crates/hark-stt/tests/adapter_pure.rs#L113-L149)).

Gemini Live connects directly to Google's fixed WebSocket. For inherited cleanup and meeting notes, edit **Cleanup provider → Gemini chat base URL**. This changes only the chat address ([gemini_live.rs:57-59](../../crates/hark-stt/src/gemini_live.rs#L57-L59), [form.rs:161-167](../../crates/hark-app/src/ui/settings/form.rs#L161-L167), [cleanup.rs:148-165](../../crates/hark-app/src/ui/settings/cleanup.rs#L148-L165)).

Gemini Live accepts 16 kHz PCM16, disables automatic activity detection and sends up to 1,000 vocabulary terms. After sending setup, Hark waits up to 4 seconds for `setupComplete`. Pings and metadata cannot extend that deadline ([wire.rs:9-51](../../crates/hark-stt/src/gemini_live/wire.rs#L9-L51), [budget.rs:103-105](../../crates/hark-stt/src/gemini_live/budget.rs#L103-L105), [session.rs:74-120](../../crates/hark-stt/src/gemini_live/session.rs#L74-L120)).

The adapter drains up to 64 ready frames at a time. Before sending more audio, it checks for an early completion or a backlog that could hide one. Either fails the attempt so the worker can recover the full clip. After the last chunk, the finalizer can read any remaining frames ([gemini_live.rs:192-215](../../crates/hark-stt/src/gemini_live.rs#L192-L215), [session.rs:198-264](../../crates/hark-stt/src/gemini_live/session.rs#L198-L264), [session_tests.rs:135-208](../../crates/hark-stt/src/gemini_live/session_tests.rs#L135-L208)).

| Gemini Live turn | Maximum wait between frames | Total finalization ceiling |
|---|---|---|
| Stream during a hold | 1.5 s | 15 s |
| Replay a finished dictation | 8 s | 15 s |
| Transcribe a meeting chunk | 15 s | 45 s |

Both dictation ceilings use `TOTAL_TIMEOUT_MS`. For an open turn, Hark sends `activityEnd` then `audioStreamEnd`. A close or EOF before `generationComplete` or `turnComplete` fails the turn. Text on the completion frame counts ([budget.rs:14-48](../../crates/hark-stt/src/gemini_live/budget.rs#L14-L48), [session.rs:266-326](../../crates/hark-stt/src/gemini_live/session.rs#L266-L326), [wire.rs:151-191](../../crates/hark-stt/src/gemini_live/wire.rs#L151-L191)).

Only a quiet meeting chunk can return empty. Blank final segments count as silence, but an interim received during upload still counts as speech. If the turn then times out, `Stalled.waited_ms` reports whichever limit ended the wait ([session.rs:145-195](../../crates/hark-stt/src/gemini_live/session.rs#L145-L195), [session.rs:286-315](../../crates/hark-stt/src/gemini_live/session.rs#L286-L315), [session_tests.rs:210-235](../../crates/hark-stt/src/gemini_live/session_tests.rs#L210-L235), [privacy_tests.rs:215-242](../../crates/hark-stt/src/gemini_live/session/privacy_tests.rs#L215-L242)).

**Verbatim** preserves fillers and corrections. **Smart** requests formatting in the same turn and mirrors the result in both `text` and `cleaned`. Smart can interpret dictated prompts as instructions. A recognized model refusal fails the turn so the preserved clip can be transcribed literally. Gemini's cloud replay always uses Verbatim over WebSockets, leaving the configured [cleanup voice](VOICE_CLEANUP.md) available. Gemini needs HTTP prewarming only when cleanup uses that connection ([mode.rs:9-37](../../crates/hark-stt/src/gemini_live/mode.rs#L9-L37), [mode.rs:49-122](../../crates/hark-stt/src/gemini_live/mode.rs#L49-L122), [route.rs:113-131](../../crates/hark-pipeline/src/route.rs#L113-L131), [plan.rs:371-381](../../crates/hark-pipeline/src/plan.rs#L371-L381)).

### Deepgram meeting final pass

The separate [meeting](MEETINGS.md) adapter sends a stereo recording with `multichannel`, `diarize` and `utterances` enabled. Hark skips silent recordings. Otherwise, it sends the retained MP3 unchanged when available or streams the WAV pair ([rerun.rs:189-225](../../crates/hark-pipeline/src/meeting/rerun.rs#L189-L225)). Channel 0 stays “Me” without a speaker label. The parser drops blank utterances, clamps times to the recording and sorts them by start time and channel ([rerun.rs:295-349](../../crates/hark-pipeline/src/meeting/rerun.rs#L295-L349), [meeting.rs:131-150](../../crates/hark-stt/src/meeting.rs#L131-L150), [meeting.rs:175-231](../../crates/hark-stt/src/meeting.rs#L175-L231)).

The final pass allows 15 s to connect and 15 minutes overall. Only `FailureKind::Network` is eligible for automatic retry. The classifier checks nested I/O errors for interrupted uploads and keeps authentication, rate limits, provider failures and bad audio separate ([meeting.rs:23-84](../../crates/hark-stt/src/meeting.rs#L23-L84), [meeting.rs:239-302](../../crates/hark-stt/src/meeting.rs#L239-L302)).

Sources: [deepgram.rs:39-106](../../crates/hark-stt/src/deepgram.rs#L39-L106), [adapter_pure.rs:113-149](../../crates/hark-stt/tests/adapter_pure.rs#L113-L149), [wire.rs:12-51](../../crates/hark-stt/src/gemini_live/wire.rs#L12-L51), [gemini_live.rs:192-215](../../crates/hark-stt/src/gemini_live.rs#L192-L215), [form.rs:161-167](../../crates/hark-app/src/ui/settings/form.rs#L161-L167), [cleanup.rs:148-165](../../crates/hark-app/src/ui/settings/cleanup.rs#L148-L165), [session.rs:198-264](../../crates/hark-stt/src/gemini_live/session.rs#L198-L264), [session_tests.rs:81-208](../../crates/hark-stt/src/gemini_live/session_tests.rs#L81-L208), [budget.rs:14-48](../../crates/hark-stt/src/gemini_live/budget.rs#L14-L48), [privacy_tests.rs:153-242](../../crates/hark-stt/src/gemini_live/session/privacy_tests.rs#L153-L242), [mode.rs:9-37](../../crates/hark-stt/src/gemini_live/mode.rs#L9-L37), [route.rs:113-131](../../crates/hark-pipeline/src/route.rs#L113-L131), [plan.rs:371-381](../../crates/hark-pipeline/src/plan.rs#L371-L381), [rerun.rs:295-349](../../crates/hark-pipeline/src/meeting/rerun.rs#L295-L349), [meeting.rs:131-150](../../crates/hark-stt/src/meeting.rs#L131-L150)
<!-- END:AUTOGEN hark_07_transcription_deepgram -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_openai_live -->
## OpenAI Live Transcribe

For the OpenAI provider, `live = true` or a `gpt-live-` model selects realtime dictation with the same API key. A build without live support, meeting chunks and cloud fallback use the pinned batch model or default to gpt-transcribe. Live returns verbatim text, so [Voice Cleanup](VOICE_CLEANUP.md) can still run ([provider.rs:143-183](../../crates/hark-config/src/provider.rs#L143-L183), [route.rs:12-43](../../crates/hark-pipeline/src/route.rs#L12-L43), [route.rs:63-98](../../crates/hark-pipeline/src/route.rs#L63-L98), [route.rs:100-143](../../crates/hark-pipeline/src/route.rs#L100-L143), [openai_live.rs:290-329](../../crates/hark-stt/src/openai_live.rs#L290-L329)).

1. **Connect.** The client appends `/realtime?intent=transcription` to the gateway path and uses a sensitive Bearer header. A missing host gets a specific error, including for a path or port alone ([tests.rs:74-117](../../crates/hark-stt/src/openai_live/tests.rs#L74-L117)). It sends `session.update` without waiting for `session.updated`. A bad key can surface on a subsequent read even after a successful upgrade ([wire.rs:26-50](../../crates/hark-stt/src/openai_live/wire.rs#L26-L50), [session.rs:50-61](../../crates/hark-stt/src/openai_live/session.rs#L50-L61), [session.rs:77-98](../../crates/hark-stt/src/openai_live/session.rs#L77-L98)).
2. **Configure.** The update requests 24 kHz PCM, English, `delay: "xhigh"` and no server turn detection. Keyword sanitization strips angle brackets, normalizes whitespace and removes empty or duplicate terms. An empty list is omitted ([wire.rs:10-24](../../crates/hark-stt/src/openai_live/wire.rs#L10-L24), [wire.rs:52-105](../../crates/hark-stt/src/openai_live/wire.rs#L52-L105)).
3. **Stream.** The session appends base64 PCM16 in 2,400-sample chunks (100 ms). Each push drains up to 64 immediately available frames. Tests check that the drain sees queued events and that an empty drain needs no timer ([openai_live.rs:269-288](../../crates/hark-stt/src/openai_live.rs#L269-L288), [session.rs:121-146](../../crates/hark-stt/src/openai_live/session.rs#L121-L146), [tests.rs:634-663](../../crates/hark-stt/src/openai_live/session/tests.rs#L634-L663)).
4. **Commit.** On release, the adapter appends the tail, pads short turns to 100 ms and sends `input_audio_buffer.commit`. Both read paths feed the same `Turn`. It counts deltas, retains up to eight early outcomes and accepts only the item identified by the first commit acknowledgement after the client's commit ([openai_live.rs:290-329](../../crates/hark-stt/src/openai_live.rs#L290-L329), [session.rs:217-283](../../crates/hark-stt/src/openai_live/session.rs#L217-L283), [turn.rs:8-121](../../crates/hark-stt/src/openai_live/turn.rs#L8-L121)).

The socket allows 4 s to connect and 5 s per write. Finalization permits 3 s between frames for a streamed turn and 8 s for a replay. Both share the 15 s `TOTAL_TIMEOUT_MS` ceiling, so deltas cannot extend the wait indefinitely ([budget.rs:4-53](../../crates/hark-stt/src/openai_live/budget.rs#L4-L53)).

**Test connection** exercises the realtime endpoint. `OpenAiLive::transcribe` upsamples the whole 16 kHz WAV to 24 kHz before entering the runtime, then runs a replay session. An empty live result counts as failure, allowing REST fallback with the preserved clip ([openai_live.rs:313-328](../../crates/hark-stt/src/openai_live.rs#L313-L328), [route.rs:100-112](../../crates/hark-pipeline/src/route.rs#L100-L112)). The `openai_live_probe` example reports event labels, timing and counts without printing raw frames ([openai_live.rs:211-238](../../crates/hark-stt/src/openai_live.rs#L211-L238), [resample.rs:7-38](../../crates/hark-stt/src/openai_live/resample.rs#L7-L38), [session.rs:285-304](../../crates/hark-stt/src/openai_live/session.rs#L285-L304), [openai_live_probe.rs:448-504](../../crates/hark-stt/examples/openai_live_probe.rs#L448-L504)).

OpenAI errors retain machine-readable fields and discard free-form server messages. Invalid credentials and close code 3000 map to 401. Quota, access problems and close code 3003 map to 403. Rate limits have their own error. The adapter also scrubs the key, `sk-` fragments and Bearer tokens from diagnostics ([server_error.rs:65-138](../../crates/hark-stt/src/openai_live/server_error.rs#L65-L138), [openai_live.rs:85-160](../../crates/hark-stt/src/openai_live.rs#L85-L160)).

Sources: [provider.rs:143-183](../../crates/hark-config/src/provider.rs#L143-L183), [route.rs:12-43](../../crates/hark-pipeline/src/route.rs#L12-L43), [openai_live.rs:290-329](../../crates/hark-stt/src/openai_live.rs#L290-L329), [wire.rs:26-50](../../crates/hark-stt/src/openai_live/wire.rs#L26-L50), [session.rs:50-61](../../crates/hark-stt/src/openai_live/session.rs#L50-L61), [tests.rs:634-663](../../crates/hark-stt/src/openai_live/session/tests.rs#L634-L663), [turn.rs:8-121](../../crates/hark-stt/src/openai_live/turn.rs#L8-L121), [budget.rs:4-53](../../crates/hark-stt/src/openai_live/budget.rs#L4-L53), [resample.rs:7-38](../../crates/hark-stt/src/openai_live/resample.rs#L7-L38), [openai_live_probe.rs:448-504](../../crates/hark-stt/examples/openai_live_probe.rs#L448-L504), [server_error.rs:65-138](../../crates/hark-stt/src/openai_live/server_error.rs#L65-L138)
<!-- END:AUTOGEN hark_07_transcription_openai_live -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_wav -->
## WAV and Streaming Audio

The batch encoder clamps `f32` samples and writes a 16 kHz mono PCM16 WAV. Replay walks RIFF chunks and validates the format before decoding samples. Both live adapters use `samples_to_pcm16_le` for wire audio. The WAV tests cover round-trip samples, an incorrect rate and invalid input ([wav.rs:7-47](../../crates/hark-stt/src/wav.rs#L7-L47), [wav.rs:64-126](../../crates/hark-stt/src/wav.rs#L64-L126), [adapter_pure.rs:300-349](../../crates/hark-stt/tests/adapter_pure.rs#L300-L349)).

The [audio pump](AUDIO_CAPTURE.md) resamples directly from the device to the adapter's rate, 24 kHz for OpenAI live. It streams at capture level and logs any gain the finished clip would have needed ([stream.rs:114-129](../../crates/hark-pipeline/src/stream.rs#L114-L129), [stream.rs:156-187](../../crates/hark-pipeline/src/stream.rs#L156-L187), [wire.rs:10-14](../../crates/hark-stt/src/openai_live/wire.rs#L10-L14)).

**Long holds.** Gemini Live and OpenAI live check `[audio] max_hold_s` during upload and again at key-up. Releasing exactly at the limit still allows the tail. Once the hold exceeds it, Hark discards the live turn. On a normal key-up it transcribes the most recent `max_hold_s` seconds plus available pre-roll and tail from the ring buffer ([stream.rs:79-103](../../crates/hark-pipeline/src/stream.rs#L79-L103), [window.rs:32-56](../../crates/hark-audio/src/window.rs#L32-L56), [hear.rs:78-91](../../crates/hark-pipeline/src/worker/hear.rs#L78-L91)).

Exceeding the hold limit consumes the first attempt under the [retry policy](#errors-and-metrics). The replay still goes to the cloud before a ready Backup model ([recovery_tests.rs:348-390](../../crates/hark-pipeline/src/worker/recovery_tests.rs#L348-L390)). History records the duration of the retained clip and the model that produced its text ([hear.rs:112-120](../../crates/hark-pipeline/src/worker/hear.rs#L112-L120), [record.rs:38-49](../../crates/hark-pipeline/src/worker/record.rs#L38-L49), [recovery_tests.rs:293-346](../../crates/hark-pipeline/src/worker/recovery_tests.rs#L293-L346)). If the shortcut listener missed the release and the hold is already over the limit, Hark discards the recording to avoid pasting unrelated audio ([worker.rs:253-273](../../crates/hark-pipeline/src/worker.rs#L253-L273)).

Sources: [wav.rs:7-47](../../crates/hark-stt/src/wav.rs#L7-L47), [adapter_pure.rs:300-349](../../crates/hark-stt/tests/adapter_pure.rs#L300-L349), [stream.rs:79-103](../../crates/hark-pipeline/src/stream.rs#L79-L103), [wire.rs:10-14](../../crates/hark-stt/src/openai_live/wire.rs#L10-L14), [window.rs:32-56](../../crates/hark-audio/src/window.rs#L32-L56), [hear.rs:65-120](../../crates/hark-pipeline/src/worker/hear.rs#L65-L120), [record.rs:38-76](../../crates/hark-pipeline/src/worker/record.rs#L38-L76), [recovery_tests.rs:293-441](../../crates/hark-pipeline/src/worker/recovery_tests.rs#L293-L441)
<!-- END:AUTOGEN hark_07_transcription_wav -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_errors -->
## Errors and Metrics

Batch adapters check HTTP status before decoding the transcript. A truncated error response still counts as a refusal. For example, an interrupted Deepgram meeting upload response with status 503 stays a provider failure, while an interrupted 200 response qualifies for network retry ([error.rs:118-143](../../crates/hark-stt/src/error.rs#L118-L143), [meeting.rs:347-359](../../crates/hark-stt/src/meeting.rs#L347-L359), [meeting_upload.rs:90-113](../../crates/hark-stt/tests/meeting_upload.rs#L90-L113)).

HTTP 401 and 403 can include an allowlisted reason. Only a 401 suggests checking the key and offers a shortcut to key settings. HTTP 429 displays a delay only for a numeric `Retry-After`. Other error statuses omit the body. JSON errors identify the category and position ([error.rs:61-115](../../crates/hark-stt/src/error.rs#L61-L115), [error.rs:145-179](../../crates/hark-stt/src/error.rs#L145-L179), [events.rs:89-96](../../crates/hark-pipeline/src/events.rs#L89-L96), [pipeline.rs:629-634](../../crates/hark-app/src/pipeline.rs#L629-L634)).

Gemini Live reports socket I/O failures as network errors with the operation and error kind. Only connection I/O qualifies for the immediate transport retry. Diagnostics use numeric close codes and replace unknown JSON field names with `<unknown>`. HTTP timeouts report the applicable connection or request limit ([session.rs:16-45](../../crates/hark-stt/src/gemini_live/session.rs#L16-L45), [session.rs:163-175](../../crates/hark-stt/src/gemini_live/session.rs#L163-L175), [privacy_tests.rs:32-53](../../crates/hark-stt/src/gemini_live/session/privacy_tests.rs#L32-L53), [wire.rs:193-217](../../crates/hark-stt/src/gemini_live/wire.rs#L193-L217), [error.rs:181-196](../../crates/hark-stt/src/error.rs#L181-L196)).

**Retry budget.** An initial batch request can retry once on timeout or a connection failure. Authentication, rate limits and stalled turns do not qualify. If a live attempt already failed, replaying the preserved clip consumes the one cloud retry. A ready [on-device Backup](ON_DEVICE_STT.md) goes first after a stream failure, with cloud replay available if local decoding fails ([retry.rs:9-28](../../crates/hark-pipeline/src/retry.rs#L9-L28), [hear.rs:65-120](../../crates/hark-pipeline/src/worker/hear.rs#L65-L120), [local.rs:263-314](../../crates/hark-pipeline/src/local.rs#L263-L314)).

**Meeting chunks.** Recording continues when connection problems pause live transcription. If the call ends during the pause, queued chunks can be missing unless a final pass succeeds. In Primary mode, a missing model or failed load appears as a local provider error ([live.rs:27-33](../../crates/hark-pipeline/src/meeting/live.rs#L27-L33), [live.rs:185-197](../../crates/hark-pipeline/src/meeting/live.rs#L185-L197), [live.rs:300-313](../../crates/hark-pipeline/src/meeting/live.rs#L300-L313)).

**Latency.** The worker records `Transcript::request_ms` as History's `stt_ms` separately from release-to-injection time. HTTP measures the finished clip's round trip. Each live adapter measures only `finish`. Both regression tests insert a 100 ms hold and check the reported interval against time since release ([lib.rs:70-81](../../crates/hark-stt/src/lib.rs#L70-L81), [record.rs:67-81](../../crates/hark-pipeline/src/worker/record.rs#L67-L81), [session_tests.rs:103-124](../../crates/hark-stt/src/gemini_live/session_tests.rs#L103-L124), [tests.rs:607-632](../../crates/hark-stt/src/openai_live/session/tests.rs#L607-L632)).

Sources: [error.rs:61-143](../../crates/hark-stt/src/error.rs#L61-L143), [adapter_pure.rs:151-273](../../crates/hark-stt/tests/adapter_pure.rs#L151-L273), [session.rs:16-45](../../crates/hark-stt/src/gemini_live/session.rs#L16-L45), [wire.rs:179-217](../../crates/hark-stt/src/gemini_live/wire.rs#L179-L217), [retry.rs:9-28](../../crates/hark-pipeline/src/retry.rs#L9-L28), [hear.rs:65-120](../../crates/hark-pipeline/src/worker/hear.rs#L65-L120), [local.rs:263-314](../../crates/hark-pipeline/src/local.rs#L263-L314), [lib.rs:70-81](../../crates/hark-stt/src/lib.rs#L70-L81), [record.rs:67-81](../../crates/hark-pipeline/src/worker/record.rs#L67-L81), [session_tests.rs:103-124](../../crates/hark-stt/src/gemini_live/session_tests.rs#L103-L124), [tests.rs:607-632](../../crates/hark-stt/src/openai_live/session/tests.rs#L607-L632), [live.rs:228-256](../../crates/hark-pipeline/src/meeting/live.rs#L228-L256)
<!-- END:AUTOGEN hark_07_transcription_errors -->

---

<!-- BEGIN:AUTOGEN hark_07_transcription_gotchas -->
### Gemini Files meeting adapter

The Gemini [meeting final pass](MEETINGS.md) skips silent windows and uploads up to five minutes of mono WAV per request. It checks the upload location, returned file name and transcript coverage before accepting results ([meeting_gemini.rs:59-125](../../crates/hark-stt/src/meeting_gemini.rs#L59-L125), [gemini_final.rs:10-30](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L10-L30), [gemini_final.rs:105-126](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L105-L126)).

After an upload attempt, Hark tries to delete the remote file even if transcription failed. It retries deletion once and accepts HTTP 404 as already gone. If both attempts fail, Hark warns that the upload may remain until expiry. It keeps a valid transcript or adds the warning to the original error ([meeting_gemini.rs:149-164](../../crates/hark-stt/src/meeting_gemini.rs#L149-L164), [meeting_gemini.rs:208-238](../../crates/hark-stt/src/meeting_gemini.rs#L208-L238), [meeting_gemini.rs:573-620](../../crates/hark-stt/src/meeting_gemini.rs#L573-L620)).

## Provider Gotchas

- Avoid logging `ProviderConfig`. Its `Debug` implementation redacts the key but includes the base URL and spellbook terms ([config.rs:58-74](../../crates/hark-stt/src/config.rs#L58-L74)).
- **Test connection** keeps a successful speech result when only Gemini's chat URL or a separate cleanup key changes. It hides the outdated cleanup result. Editing the shared speech key, even under **Cleanup provider** in Primary, clears the report and discards any pending result ([sections.rs:184-209](../../crates/hark-app/src/ui/settings/sections.rs#L184-L209), [test.rs:63-100](../../crates/hark-app/src/ui/settings/test.rs#L63-L100), [test.rs:286-343](../../crates/hark-app/src/ui/settings/test.rs#L286-L343)).
- For prompts and other literal dictation, select **Speech to text → Transcript → Verbatim**. Smart can act on spoken instructions, and the cleanup voice cannot restore omitted words ([form.rs:395-412](../../crates/hark-app/src/ui/settings/form.rs#L395-L412)).
- Set a fixed HTTP bound through `build_with_total_timeout`. A client-level timeout alone is overridden by the adapter's per-request value ([lib.rs:150-168](../../crates/hark-stt/src/lib.rs#L150-L168)).
- The app enables `live-stt` by default. Without `hark-stt/live`, `build_live` returns `None`. Both live probes require that feature ([Cargo.toml:197-206](../../crates/hark-app/Cargo.toml#L197-L206), [lib.rs:203-234](../../crates/hark-stt/src/lib.rs#L203-L234), [Cargo.toml:72-80](../../crates/hark-stt/Cargo.toml#L72-L80)).
- The live probes poll up to 64 ready frames without a timer. They report socket errors without the peer’s free-form text. The Gemini probe still tests replay and streaming after a wire failure ([live.rs:6-50](../../crates/hark-stt/examples/support/live.rs#L6-L50), [gemini_live_probe.rs:120-134](../../crates/hark-stt/examples/gemini_live_probe.rs#L120-L134)).

Sources: [meeting_gemini.rs:59-164](../../crates/hark-stt/src/meeting_gemini.rs#L59-L164), [gemini_final.rs:63-126](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L63-L126), [config.rs:58-74](../../crates/hark-stt/src/config.rs#L58-L74), [form.rs:395-412](../../crates/hark-app/src/ui/settings/form.rs#L395-L412), [sections.rs:195-209](../../crates/hark-app/src/ui/settings/sections.rs#L195-L209), [test.rs:111-160](../../crates/hark-app/src/ui/settings/test.rs#L111-L160), [lib.rs:150-168](../../crates/hark-stt/src/lib.rs#L150-L168), [Cargo.toml:197-206](../../crates/hark-app/Cargo.toml#L197-L206), [Cargo.toml:72-80](../../crates/hark-stt/Cargo.toml#L72-L80)
<!-- END:AUTOGEN hark_07_transcription_gotchas -->

---

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `a_close_before_turn_completion_rejects_partial_transcripts` ([hark-stt/src/gemini_live/session/privacy_tests.rs](../../crates/hark-stt/src/gemini_live/session/privacy_tests.rs)): half a sentence is never passed off as the whole one.
- `a_smart_refusal_becomes_an_error_so_the_clip_replays_verbatim` ([hark-stt/src/gemini_live/tests.rs](../../crates/hark-stt/src/gemini_live/tests.rs)): a model refusal is never typed at the cursor.
- `an_auth_error_carries_the_status_so_403_is_not_reported_as_a_bad_key` ([hark-stt/tests/adapter_pure.rs](../../crates/hark-stt/tests/adapter_pure.rs)): the error names the real problem.
