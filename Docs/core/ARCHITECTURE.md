<!-- PAGE_ID: hark_02_architecture -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-app/src/main.rs](../../crates/hark-app/src/main.rs)
- [crates/hark-app/src/app.rs](../../crates/hark-app/src/app.rs)
- [crates/hark-app/src/pipeline.rs](../../crates/hark-app/src/pipeline.rs)
- [crates/hark-app/src/pipeline/tests.rs](../../crates/hark-app/src/pipeline/tests.rs)
- [crates/hark-app/src/ui/history/recovery.rs](../../crates/hark-app/src/ui/history/recovery.rs)
- [crates/hark-pipeline/src/lib.rs](../../crates/hark-pipeline/src/lib.rs)
- [crates/hark-pipeline/src/route.rs](../../crates/hark-pipeline/src/route.rs)
- [crates/hark-pipeline/src/plan.rs](../../crates/hark-pipeline/src/plan.rs)
- [crates/hark-pipeline/src/worker.rs](../../crates/hark-pipeline/src/worker.rs)
- [crates/hark-pipeline/src/worker/engines.rs](../../crates/hark-pipeline/src/worker/engines.rs)
- [crates/hark-pipeline/src/worker/shape.rs](../../crates/hark-pipeline/src/worker/shape.rs)
- [crates/hark-pipeline/src/worker/record.rs](../../crates/hark-pipeline/src/worker/record.rs)
- [crates/hark-pipeline/src/worker/held.rs](../../crates/hark-pipeline/src/worker/held.rs)
- [crates/hark-pipeline/src/input.rs](../../crates/hark-pipeline/src/input.rs)
- [crates/hark-pipeline/src/lifecycle.rs](../../crates/hark-pipeline/src/lifecycle.rs)
- [crates/hark-pipeline/src/stream.rs](../../crates/hark-pipeline/src/stream.rs)
- [crates/hark-pipeline/src/state.rs](../../crates/hark-pipeline/src/state.rs)
- [crates/hark-pipeline/src/events.rs](../../crates/hark-pipeline/src/events.rs)
- [crates/hark-pipeline/src/retry.rs](../../crates/hark-pipeline/src/retry.rs)
- [crates/hark-pipeline/src/meeting/mod.rs](../../crates/hark-pipeline/src/meeting/mod.rs)
- [crates/hark-pipeline/src/meeting/coordinator.rs](../../crates/hark-pipeline/src/meeting/coordinator.rs)
- [crates/hark-app/src/meeting.rs](../../crates/hark-app/src/meeting.rs)
- [crates/hark-pipeline/Cargo.toml](../../crates/hark-pipeline/Cargo.toml)

</details>

# Architecture

Meeting capture and provider processing use independent workers. A saved-recording
worker can refine retained audio while a new call records; the storage worker
atomically replaces the saved transcript and its search index. The detector is
polled every two seconds on Windows and macOS and woken by PipeWire graph events
on Linux, with independent debounce/auto-stop deadlines. The optional Gemini worker processes bounded mono windows and requests
remote cleanup; a failed pass preserves the prior live transcript.

> **Related Pages**: [Overview](../OVERVIEW.md), [Audio Capture](../features/AUDIO_CAPTURE.md), [Transcription](../features/TRANSCRIPTION.md), [Text Injection](../features/TEXT_INJECTION.md), [Meetings](../features/MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_02_architecture_process_model -->
## Process and Threading Model

Hark runs as one native process. The main thread owns eframe, egui and window state. It creates the tray on the first root `logic` pass. On Linux a dedicated GTK thread owns the tray widgets and services their event loop. Background workers wake the root viewport so that it drains events even while hidden ([app.rs:421-432](../../crates/hark-app/src/app.rs#L421-L432), [app.rs:502-535](../../crates/hark-app/src/app.rs#L502-L535), [surface_gtk.rs:1-24](../../crates/hark-app/src/tray/surface_gtk.rs#L1-L24)).

At startup Hark installs its TLS provider, checks the single-instance guard and opens a hidden root viewport. If another instance holds the guard, a normal launch asks it to show its window. Updater and autostart launches exit quietly in that case ([main.rs:42-117](../../crates/hark-app/src/main.rs#L42-L117)).

On Unix the [activation listener](../../crates/hark-single-instance/src/lib.rs#L528-L622) waits for either an activation or a shutdown signal. Closing a private pipe wakes it even if the public socket has disappeared. A persistent accept error pauses the listener for 100 ms with shutdown still available.

`HarkApp::new` loads settings and tries to open encrypted storage. The two results affect startup differently ([app.rs:78-108](../../crates/hark-app/src/app.rs#L78-L108), [app.rs:448-500](../../crates/hark-app/src/app.rs#L448-L500)).

| Startup condition | Dictation | Meetings |
|---|---|---|
| An existing configuration fails to load | Opens Settings with the cause in the footer and the pipeline stopped | Skips startup, including recovery |
| Settings load but encrypted storage cannot open | Can still start, transcribe and inject. History and stats writes are unavailable. | No recording or recovery. Check History for the cause, restore access and restart Hark. |
| Settings and storage are ready | Starts with an optional last transcript from History | Queues database recovery and launches the coordinator if enabled and supported |

`MeetingController` stores the worker sender and audio key as a pair. The first valid settings queue `Recover` with the worker, even if Meetings is off. A later launch sends `CheckWorker` to detect a disconnected channel. Neither send waits for a database reply. If the pair is missing or either send fails, the controller leaves the coordinator stopped, so it cannot change recording files during startup recovery ([meeting.rs:78-158](../../crates/hark-app/src/meeting.rs#L78-L158), [worker commands](../../crates/hark-app/src/storage/meetings.rs#L274-L275), [coordinator.rs:223-232](../../crates/hark-pipeline/src/meeting/coordinator.rs#L223-L232), [recovery.rs:11-89](../../crates/hark-pipeline/src/meeting/coordinator/recovery.rs#L11-L89), [controller tests](../../crates/hark-app/src/meeting.rs#L521-L576)).

`PipelineController` owns the shared listener independently of dictation startup. `spawn_shared_listener` emits `ShortcutEvent`s; an app dispatcher forwards dictation edges and `PasteLast` triggers in strict FIFO order as `DictationInput` into `run_with_input` (guaranteeing a `PttEvent::Cancel` emitted on key-down is always processed before `PasteLast` on key-up), and forwards meeting toggles to the UI, waking the root viewport even when hidden. The controller also tracks the most recent dictated text (seeded from history at startup when capture is enabled and cleared if History is cleared) so the paste-last shortcut survives settings saves and re-injects through the worker's serialized injection lock without duplicating history rows or stats ([app dispatcher](../../crates/hark-app/src/pipeline.rs), [its tests](../../crates/hark-app/src/pipeline/tests.rs), [UI event drain](../../crates/hark-app/src/app.rs), [externally owned pipeline input](../../crates/hark-pipeline/src/lib.rs)).

On macOS, the Quartz event tap owns a worker-thread run loop. AppKit permission controls, native share picker, and overlay placement stay on the main thread. The export worker presents an asynchronous save sheet through the main queue and waits off the UI thread. Microphone authorization is checked before the dictation stream starts; Settings offers permission requests and an explicit retry ([Mac bridge](../../crates/hark-app/src/macos.rs), [native UI](../../crates/hark-app/src/macos/native.m)).

Field order is part of shutdown correctness: the shared listener closes before the dictation worker; pipeline, meeting, and listener handles are declared before the channels and storage handles they feed, so their bounded drops run first — dropping `MeetingController` closes a meeting in progress and lets its final writes reach the storage worker before that worker is joined ([app.rs](../../crates/hark-app/src/app.rs)).

Meeting mode (plan `tasks/2026-09-26-plan-meeting-transcription.md`) is deliberately a separate set of worker threads (the coordinator also announces a pending auto-stop, `AutoStopPending`/`AutoStopCancelled`, once per change rather than per observation; those events are UI-only and never reach the database), not a mode of the dictation pipeline above: `hark-pipeline::meeting::run` starts a **coordinator** thread that owns the detector and the active recording and drains capture every 100 ms, one **live transcriber** thread per meeting that runs chunks through the STT provider FIFO across both channels, and one **finisher** thread per meeting for the after-call work (the selected Deepgram/Gemini final pass, the summary, the MP3 archive), so an older meeting can still be finishing while a new one starts recording ([meeting/mod.rs](../../crates/hark-pipeline/src/meeting/mod.rs)). On the UI side, `hark-app`'s `MeetingController` is the same shape as `PipelineController`: a pump thread receives `MeetingEvent`s, tees database writes to the storage worker, forwards the rest to the UI, and wakes it with `wake_ui` so a hidden window still records every line and shows the detection prompt ([meeting.rs](../../crates/hark-app/src/meeting.rs)). Push-to-talk dictation keeps its own one-shot state machine untouched; their capture and processing state stays separate. They share the app-owned keyboard listener, and meeting toggles do not wait for dictation input to drain.

```mermaid
graph TD
    subgraph MainThread
        A["eframe Event Loop"] --> B["egui and tray controls"]
        B --> C["logic drains events"]
    end
    subgraph WorkerThreads
        D["Audio Capture"]
        E["Hotkey Hook"]
        F["Pipeline Worker"]
        G["UI Event Pump"]
        H["Storage Worker"]
        I["Update and activation workers"]
    end
    C -->|"start/stop"| F
    D -->|"ring buffer"| F
    E -->|"ShortcutEvent"| J["Shortcut dispatcher"]
    J -->|"PttEvent"| K["Dictation input observer"]
    K -->|"accepted edge + sample index"| F
    J -->|"MeetingToggle + wake_ui"| C
    F -->|"PipelineEvent"| G
    G -->|"request_repaint"| A
    G -->|"if storage available"| H
    I -->|"channels and repaint"| A
```

Sources: [main.rs:42-117](../../crates/hark-app/src/main.rs#L42-L117), [app.rs](../../crates/hark-app/src/app.rs), [pipeline.rs](../../crates/hark-app/src/pipeline.rs), [meeting/mod.rs](../../crates/hark-pipeline/src/meeting/mod.rs), [hark-app/src/meeting.rs](../../crates/hark-app/src/meeting.rs)

Optional meeting echo cancellation is constructed, processed, reset, and dropped
on the meeting worker. The recorder feeds captured playback as a reference and
filters only microphone audio before its spool and live chunker. It uses paired
160-sample frames at 16 kHz with bounded queues; neither the audio callback nor
the dictation worker runs the engine. The existing first-delivery timeline and
automatic engine delay estimate do not provide hardware timestamp pairing or
device-clock drift correction ([recorder](../../crates/hark-pipeline/src/meeting/recorder.rs),
[pairing and bypass](../../crates/hark-pipeline/src/meeting/echo.rs),
[AEC wrapper](../../crates/hark-audio/src/meeting_aec.rs)).

A 128-sample (8 ms) original-microphone guard compensates the engine's fixed
output latency, separately from the 250 ms reference-pairing wait. Startup and
reset discard leading delayed output; stop or fallback writes the retained
original guard before pending microphone audio and any incomplete final frame.
Each drain snapshots which tracks will close before flushing their resampler
and AEC tails. A device error that arrives later is handled by the next drain,
so closure cannot skip that flush ([echo handling](../../crates/hark-pipeline/src/meeting/echo.rs),
[recorder](../../crates/hark-pipeline/src/meeting/recorder.rs)).
<!-- END:AUTOGEN hark_02_architecture_process_model -->

---

<!-- BEGIN:AUTOGEN hark_02_architecture_pipeline -->
## The Release-to-Inject Pipeline

The desktop app calls `hark_pipeline::run_with_input` with its own shortcut receiver. Standalone `run` creates its own listener. Both use `run_inner` to build the HTTP client, recognition and cleanup plans, continuous capture and worker. Primary on-device recognition skips both cloud speech adapters ([lib.rs:204-315](../../crates/hark-pipeline/src/lib.rs#L204-L315), [lib.rs:317-366](../../crates/hark-pipeline/src/lib.rs#L317-L366), [plan.rs:212-245](../../crates/hark-pipeline/src/plan.rs#L212-L245)).

Two shared helpers keep the diagnostic paths aligned with the app. Dictation and the Settings connection test call `cleanup_config` with the resolved chat provider and requested voice. The meeting coordinator and chunk probe call `meeting_chunk_config` to select the finished-clip route even when OpenAI Live is enabled for dictation ([plan.rs:77-96](../../crates/hark-pipeline/src/plan.rs#L77-L96), [test.rs:199-222](../../crates/hark-app/src/ui/settings/test.rs#L199-L222), [route.rs:133-143](../../crates/hark-pipeline/src/route.rs#L133-L143), [coordinator.rs:612-623](../../crates/hark-pipeline/src/meeting/coordinator.rs#L612-L623), [meeting_chunk_probe.rs:23-30](../../crates/hark-pipeline/examples/meeting_chunk_probe.rs#L23-L30)).

The worker starts any warm-up on helper threads, so a key pressed right after launch, a settings save or a voice switch starts recording at once. In Backup or Primary mode, a helper loads the on-device model when it is on disk. A detached `hark-prewarm` thread sends a keyless GET for HTTP batch transcription, including OpenAI Live's REST fallback. Gemini's stream and finished-clip replay both use WebSockets, so Gemini's speech URL gets a GET only when a resolved HTTP cleanup plan shares that base URL. Cleanup with a different base URL gets its own GET. Primary mode skips both network warm-ups. A separately configured cleanup request can still run on demand ([plan.rs:146-150](../../crates/hark-pipeline/src/plan.rs#L146-L150), [plan.rs:269-279](../../crates/hark-pipeline/src/plan.rs#L269-L279), [worker.rs:126-148](../../crates/hark-pipeline/src/worker.rs#L126-L148), [On-Device STT](../features/ON_DEVICE_STT.md#residency)).

Each HTTP helper holds the shared client, the URL and the run's cancel flag. It skips the GET if the run is already cancelled and drains the response so the client can reuse the connection. A dictation released while warm-up is in flight may open its own connection ([worker.rs:335-373](../../crates/hark-pipeline/src/worker.rs#L335-L373)).

A small input worker observes edges independently of blocking transcription. It stamps accepted edges with the ring's current absolute position and reserves the entire hold/completion cycle before forwarding key-down. A hold begun while occupied stays rejected through release, even if the previous dictation finishes during that hold. Aborted, cancelled, and completed cycles clear the recording flag and reopen admission (`finish_cycle`) before announcing `Cancelled` or `Abandoned` to the UI ([input](../../crates/hark-pipeline/src/input.rs), [lifecycle](../../crates/hark-pipeline/src/lifecycle.rs), [worker](../../crates/hark-pipeline/src/worker.rs)). The worker waits on one `WorkerInput` channel for admitted edges, `PasteLast`, `ClearLastText`, `RetryHeld` and `DismissHeld`. The input observer checks for cancellation before routing each item ([input.rs:24-61](../../crates/hark-pipeline/src/input.rs#L24-L61), [input.rs:68-96](../../crates/hark-pipeline/src/input.rs#L68-L96)).

With a live adapter (Gemini Live on `gemini-transcribe-live-1`, or OpenAI with Live transcribe on), key-down opens a live session and pumps PCM from the ring while the user is speaking. The pump resamples straight from the device rate to the rate the provider declares through `LiveStt::input_rate()`: 16 kHz for Gemini, 24 kHz for OpenAI's realtime API, which accepts nothing else. The assembled clip stays 16 kHz. The live path is only an accelerator: failure to open, send, keep up, or finish drops back to the ordinary batch path because streaming reads rather than consumes the ring. For OpenAI that batch path is gpt-transcribe over REST, which an empty live transcript also falls back to ([stream.rs:1-31](../../crates/hark-pipeline/src/stream.rs#L1-L31), [stream.rs:41-176](../../crates/hark-pipeline/src/stream.rs#L41-L176), [Transcription](../features/TRANSCRIPTION.md#openai-live-transcribe)). Other providers begin at key-up.

After release the worker assembles and gates the same audio window, finalizes live STT or encodes WAV and runs batch/local STT, corrects the transcript, expands invocations, conditionally applies voice cleanup (discarding a response that grew the text or answered it instead of editing it), injects the final text, and emits a history record. A replay after live failure consumes the same single retry budget as any batch retry ([worker.rs:450-658](../../crates/hark-pipeline/src/worker.rs#L450-L658)). `dictate` in `worker.rs` is the sequence; its steps live in three submodules, which a retry of a held clip reuses so both go through exactly the same path:

| Step | Module |
|---|---|
| Cloud request with its single retry, and the on-device engine, bound to the cloud/local policy | [worker/engines.rs](../../crates/hark-pipeline/src/worker/engines.rs) |
| Spellbook pass 1, invocations, optional cleanup with spellbook pass 2, and the single-word period. Pass 2 repeats pass 1's rules, and a word that is already a Spellbook term or ordinary English is never rewritten by sound, so running both cannot compound a correction | [worker/shape.rs](../../crates/hark-pipeline/src/worker/shape.rs) |
| The `DictationRecord`, naming the engine, model and voice that actually produced the text | [worker/record.rs](../../crates/hark-pipeline/src/worker/record.rs) |

The record is built before the worker looks at the injection result, so the text survives a failed paste: success emits `Injected`, and a paste error emits `NotPasted` with the same record ([worker.rs:610-657](../../crates/hark-pipeline/src/worker.rs#L610-L657)).

```mermaid
sequenceDiagram
    participant User
    participant Hook as Hotkey Hook
    participant Worker as Pipeline Worker
    participant STT as Live or batch STT
    participant Text as Correct expand clean
    participant Inject as Text Injector

    User->>Hook: press chord
    Hook->>Worker: PttDown
    Worker->>STT: open live session when supported
    loop while held
        Worker->>STT: stream PCM
    end
    User->>Hook: release chord
    Hook->>Worker: PttUp
    Worker->>Worker: assemble_window
    Worker->>STT: finish live or transcribe batch
    STT-->>Worker: transcript
    Worker->>Text: spellbook then invocation then optional cleanup
    Text-->>Worker: final text
    Worker->>Inject: inject text
    Inject-->>Worker: success
    Worker-->>User: text appears at cursor
```

Sources: [lib.rs:204-366](../../crates/hark-pipeline/src/lib.rs#L204-L366), [worker.rs:128-287](../../crates/hark-pipeline/src/worker.rs#L128-L287), [worker.rs:450-658](../../crates/hark-pipeline/src/worker.rs#L450-L658), [stream.rs:1-176](../../crates/hark-pipeline/src/stream.rs#L1-L176)
<!-- END:AUTOGEN hark_02_architecture_pipeline -->

---

<!-- BEGIN:AUTOGEN hark_02_architecture_state -->
## Pipeline State Machine

The dictation cycle is a pure, total state machine: every `(state, event)` pair is defined, so duplicate, stray, or reordered hook events are inert rather than fatal ([state.rs:46-87](../../crates/hark-pipeline/src/state.rs#L46-L87)).

| State | Meaning | Source |
|---|---|---|
| `Idle` | Listening; no chord held | [state.rs:9](../../crates/hark-pipeline/src/state.rs#L9) |
| `Recording { down_abs }` | Chord held; capture continues and live STT may be pumping | [state.rs:10](../../crates/hark-pipeline/src/state.rs#L10) |
| `Transcribing` | Release observed; live finalization, local STT, or batch STT is running | [state.rs:11](../../crates/hark-pipeline/src/state.rs#L11) |
| `Injecting` | Text is ready and injection is running | [state.rs:12](../../crates/hark-pipeline/src/state.rs#L12) |

Every state aborts directly to `Idle`. A duplicate down edge preserves the original sample index. The input observer rejects busy holds before queueing, because the synchronous worker cannot drain hotkeys during transcription or injection ([state](../../crates/hark-pipeline/src/state.rs), [input admission](../../crates/hark-pipeline/src/input.rs)).

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Recording : PttDown
    Recording --> Transcribing : PttUp Dictate
    Transcribing --> Injecting : TranscriptReady
    Injecting --> Idle : Injected
    Recording --> Idle : Aborted
    Transcribing --> Idle : Aborted
    Injecting --> Idle : Aborted
```

`PipelineEvent` is an advisory UI protocol, not the state machine itself. It also reports local-model loading, shortcut interception, and what happened to a dictation that did not reach the cursor, none of which changes the dictation states ([events.rs:82-124](../../crates/hark-pipeline/src/events.rs#L82-L124)). A retry of a held clip does not go through the state machine either: it runs only while the machine is `Idle` and reserves the cycle directly, so a chord pressed during it is refused like any other busy hold ([worker/held.rs:25-39](../../crates/hark-pipeline/src/worker/held.rs#L25-L39)).

Sources: [state.rs:1-88](../../crates/hark-pipeline/src/state.rs#L1-L88), [events.rs:82-124](../../crates/hark-pipeline/src/events.rs#L82-L124)
<!-- END:AUTOGEN hark_02_architecture_state -->

---

<!-- BEGIN:AUTOGEN hark_02_architecture_events -->
## Events and UI Bridge

The pipeline sends best-effort events through a non-blocking channel. `DictationRecord` intentionally has no `Debug` implementation, preventing transcript content from entering logs through accidental debug formatting ([events.rs:1-47](../../crates/hark-pipeline/src/events.rs#L1-L47)).

The pipeline's events, and what each does to the status footer ([events.rs:82-129](../../crates/hark-pipeline/src/events.rs#L82-L129), [`next_status`, pipeline.rs:465-520](../../crates/hark-app/src/pipeline.rs#L465-L520)):

| `PipelineEvent` | Meaning | Footer status |
|---|---|---|
| `Recording` | The chord went down; audio is being captured | `Recording` |
| `Processing` | The chord released and the request is in flight. Also the first event of a retry of a held clip, so the footer does not say "ready" while the chord is refused | `Processing` |
| `LoadingLocalModel` | A dictation is about to wait for the on-device model to finish loading | `LoadingModel` |
| `Injected(record)` | The text reached the cursor. The app queues the record if storage is available. | `Idle` |
| `PastedLast` | The worker reinserted the last transcript without recording another dictation. | `Idle` |
| `Cancelled` | A longer shortcut took over the held chord. | `Idle` |
| `Failed { stage, detail }` | The dictation ended without text | By stage; see [Failure Modes](#failure-modes) |
| `NotPasted { record, detail }` | The words were transcribed, corrected and cleaned, but the paste failed. Carries the record so the text is not thrown away | `Errored`: "Couldn't paste. Open History to copy the text." |
| `ClipHeld { held }` | Whether the worker is holding the audio of a dictation whose transcription failed | Unchanged |
| `Recovered(record)` | A retry of the held clip produced text. It was not pasted | `Idle` |
| `ShortcutIntercepted { key }` | Another program is intercepting a push-to-talk key | Unchanged |

| `PipelineStatus` | Meaning |
|---|---|
| `Idle` | Running and waiting for the chord |
| `Recording` | Chord held and capturing |
| `Processing` | Release observed; STT and downstream work are running |
| `LoadingModel` | A dictation is waiting for the on-device model to load |
| `Hint` | A non-error outcome worth saying: nothing loud enough to be speech was captured |
| `Errored` | The last dictation failed; sticky until the next dictation |
| `Stopped` | Pipeline is not running because startup or configuration failed |

The event-pump thread publishes each event to the recording overlay, queues eligible records when storage is available, forwards the event to the UI, and wakes it. `PipelineController::drain_events` maps events to the statuses above and keeps the History banner's slot in step. `ShortcutIntercepted` and `ClipHeld` are advisory: they do not replace the current status ([pump, pipeline.rs:546-581](../../crates/hark-app/src/pipeline.rs#L546-L581), [drain_events, pipeline.rs:299-336](../../crates/hark-app/src/pipeline.rs#L299-L336), [PipelineStatus, pipeline.rs:13-40](../../crates/hark-app/src/pipeline.rs#L13-L40)).

Sources: [events.rs:1-129](../../crates/hark-pipeline/src/events.rs#L1-L129), [pipeline.rs:13-40](../../crates/hark-app/src/pipeline.rs#L13-L40), [pipeline.rs:299-349](../../crates/hark-app/src/pipeline.rs#L299-L349), [pipeline.rs:465-581](../../crates/hark-app/src/pipeline.rs#L465-L581)
`DictationRecord` now also carries measured Spellbook replacement counts and an optional foreground app label. With `[insights] track_apps` enabled, the pipeline requests one app-identity snapshot at engagement from a bounded helper worker, polls its result only after insertion, and drops unfinished/late metadata. This probe never reads window titles, runs continuously, or blocks audio/hooks/injection. On Windows it makes query-only Win32 calls (`GetForegroundWindow`, `OpenProcess` with limited query rights, `QueryFullProcessImageNameW`) through `windows` 0.101, the same windows-rs line as the rest of the workspace. On X11 it uses pure-Rust `x11rb` 0.14, so no libX11/XCB is linked. Disabled tracking makes no OS request. Wayland and remote X11 identities remain unknown ([probe](../../crates/hark-pipeline/src/foreground.rs), [worker](../../crates/hark-pipeline/src/worker.rs)).

With storage available, every delivered dictation produces `Record`. Failed pastes and recovered text produce `RecordUndelivered` only when history capture is enabled ([pipeline.rs:522-544](../../crates/hark-app/src/pipeline.rs#L522-L544)). Home and Insights query that worker through reply channels. Aggregation and opted-in word analysis stay off the egui thread, and results wake the root viewport. Both pages cache their results against the dictation generation. Insights also refreshes when the selected range, local date, or text-analysis choice changes. History and Meetings searches run on their own `hark-search` thread, never on the UI thread or the storage worker ([search](../../crates/hark-app/src/storage/search.rs), [Storage worker](../../crates/hark-app/src/storage/mod.rs#L230-L279), [Insights cache](../../crates/hark-app/src/ui/insights_cache.rs#L34-L86)).
<!-- END:AUTOGEN hark_02_architecture_events -->

---

<!-- BEGIN:AUTOGEN hark_02_architecture_retry -->
## Retry and Latency Discipline

Latency is the product, so a dictation has one retry budget. Only timeouts and connect-class transport errors are eligible; authentication, rate limiting, bad audio, provider errors, and mid-request transport failures are not ([retry.rs:1-30](../../crates/hark-pipeline/src/retry.rs#L1-L30)).

| `SttError` variant | Retried? | Why |
|---|---|---|
| `Timeout` | Yes | The request may not have reached the provider |
| `Http` with `connect failed` prefix | Yes | DNS, refused, unreachable, or TLS setup may be transient |
| Other `Http` | No | The request may already have reached the provider |
| `Auth`, `RateLimited`, `BadAudio`, `Stalled`, `Provider` | No | An immediate replay cannot safely repair them |

A failed live session may fall back to batch, but that replay consumes the one retry. The batch helper has no loop and can make at most one additional call ([worker.rs:507-562](../../crates/hark-pipeline/src/worker.rs#L507-L562), [worker/engines.rs:98-118](../../crates/hark-pipeline/src/worker/engines.rs#L98-L118)). The shared client preserves connections across dictations, and streaming uploads most audio before release when available ([lib.rs:238-266](../../crates/hark-pipeline/src/lib.rs#L238-L266), [stream.rs:133-168](../../crates/hark-pipeline/src/stream.rs#L133-L168)).

The waits themselves are bounded per request, sized to what is being waited for rather than one flat number:

| Wait | Bound | Where |
|---|---|---|
| A dictation's batch STT request | 6 s plus half the clip's length, capped at 15 s | `dictation_timeout_ms`, [hark-stt lib.rs:34-49](../../crates/hark-stt/src/lib.rs#L34-L49) |
| The same request when on-device Backup is armed and ready | `local_stt.fallback_after_ms` (default 6 s), whatever the clip length | [plan.rs:212-231](../../crates/hark-pipeline/src/plan.rs#L212-L231) |
| Finalising a Gemini Live turn streamed during the hold | 1.5 s of silence between frames, 15 s in total | [gemini_live/budget.rs:16-34](../../crates/hark-stt/src/gemini_live/budget.rs#L16-L34) |
| Finalising an OpenAI live turn streamed during the hold | 3 s of silence between frames, 15 s in total | [openai_live/budget.rs:19-29](../../crates/hark-stt/src/openai_live/budget.rs#L19-L29) |
| The cleanup request | 4 s plus 5 ms per input character, capped at 10 s | `cleanup_timeout_ms`, [hark-voice lib.rs:38-57](../../crates/hark-voice/src/lib.rs#L38-L57) |

Before these, a hung batch request cost the full 15 s on every attempt and a retry doubled it, and a hung cleanup call cost 10 s even for a one-word dictation. The details are in [Transcription](../features/TRANSCRIPTION.md#batch-and-live-provider-traits) and [Voice Cleanup](../features/VOICE_CLEANUP.md#cleanup-adapter).

Sources: [retry.rs:1-30](../../crates/hark-pipeline/src/retry.rs#L1-L30), [worker.rs:507-562](../../crates/hark-pipeline/src/worker.rs#L507-L562), [worker/engines.rs:98-118](../../crates/hark-pipeline/src/worker/engines.rs#L98-L118), [stream.rs:133-168](../../crates/hark-pipeline/src/stream.rs#L133-L168)
[LiveTurn](../../crates/hark-pipeline/src/stream.rs) records whether a session started even after the stream stops. If a hold crosses the configured limit, the worker discards the partial stream. On release it processes the most recent capped window. That replay consumes the same retry allowance as recovery from a failed stream. The [worker](../../crates/hark-pipeline/src/worker.rs) checks for cancellation before retries, local fallback, cleanup and injection.
<!-- END:AUTOGEN hark_02_architecture_retry -->

---

<!-- BEGIN:AUTOGEN hark_02_architecture_failure -->
## Failure Modes

A dictation that ends without text reports a `FailStage`. Details are display-safe summaries; key material, raw audio, and transcript content remain absent from logs ([events.rs:49-80](../../crates/hark-pipeline/src/events.rs#L49-L80)).

| `FailStage` | Trigger | User-visible surface |
|---|---|---|
| `GatedTooShort` | Tap or misfire | Return quietly to `Idle` |
| `GatedTooQuiet` | No speech-level signal | Show a non-error microphone hint |
| `Audio` | Window assembly or resampling failed | Show `Errored` |
| `Transcribe` | STT failed after its retry budget | Show `Errored` with "Try again from History."; the clip is held (below) |
| `EmptyTranscript` | Provider returned no text | Return to `Idle` |
| `Inject` | Re-inserting the last dictation failed. A failed paste of new text emits `NotPasted` instead ([worker.rs:685-696](../../crates/hark-pipeline/src/worker.rs#L685-L696)). | Show `Errored` |
| `Abandoned` | Release was lost and the hold exceeded its maximum | Return to `Idle` |
| `Internal` | A dictation, or a retry of a held clip, panicked | Show `Errored`; keep the worker alive |

`dictate_guarded` catches per-dictation panics, emits `Internal`, and returns the state machine to `Idle` rather than killing the long-lived worker ([worker.rs:404-447](../../crates/hark-pipeline/src/worker.rs#L404-L447)). Startup errors are separate: `PipelineController::start` maps a bad key, bad provider configuration, or capture failure to `Stopped`, leaving the application usable ([pipeline.rs:144-244](../../crates/hark-app/src/pipeline.rs#L144-L244)). Pipeline drop uses bounded joins so a stuck request cannot hold application shutdown forever ([lib.rs:166-202](../../crates/hark-pipeline/src/lib.rs#L166-L202)).

### Recovering a dictation that did not arrive

History shows the recovery banner before checking for an open database. Copy and retry therefore remain available from memory even if local storage failed to open ([history/mod.rs:89-106](../../crates/hark-app/src/ui/history/mod.rs#L89-L106)).

**The paste failed.** The words were transcribed, spellbook-corrected and cleaned; only the injection into the focused app failed. The worker emits `NotPasted { record, detail }` instead of `Failed { stage: Inject }`. `record` is the complete `DictationRecord`, and `detail` is an error summary, never transcript text ([worker.rs:635-658](../../crates/hark-pipeline/src/worker.rs#L635-L658), [events.rs:104-111](../../crates/hark-pipeline/src/events.rs#L104-L111)).

**The transcription failed.** When the STT step fails for good, the worker keeps that one clip in memory as a `HeldClip`: the 16 kHz mono samples as they went to the engines, the clip length, and the foreground app label if the user opted in. It then emits `ClipHeld { held: true }` after the `Failed { stage: Transcribe }`. The clip is never written to disk and never logged. There is at most one. Gated, empty, abandoned and audio-assembly failures never produce one, because there is nothing worth transcribing again ([worker.rs:556-580](../../crates/hark-pipeline/src/worker.rs#L556-L580), [worker/held.rs:12-23](../../crates/hark-pipeline/src/worker/held.rs#L12-L23)).

The UI asks about the held clip through two fire-and-forget methods on `PipelineHandle`, which put a `WorkerInput` on the worker's own channel ([lib.rs:91-111](../../crates/hark-pipeline/src/lib.rs#L91-L111)):

| Call | What the worker does |
|---|---|
| `retry_held_clip()` | Transcribes the clip again, then runs the same spellbook, invocation and cleanup steps as a live dictation. Text comes back as `Recovered(record)`. Nothing is pasted |
| `dismiss_held_clip()` | Drops the clip. No reply |

A retry obeys four rules ([worker/held.rs:25-132](../../crates/hark-pipeline/src/worker/held.rs#L25-L132)):

- **It runs only while the worker is idle.** A retry blocks the worker for as long as a transcription takes, so it must never race a dictation for the cycle. If a dictation is in progress the request is declined and answered with `ClipHeld { held: true }`.
- **It announces itself.** `Processing` is sent first, because the chord is refused until the retry finishes and the footer would otherwise say "ready" while a press does nothing.
- **It makes one cloud attempt.** There is no retry of the retry: the clip already failed a full attempt plus retry once. The on-device fallback still applies when the mode allows it.
- **It never pastes.** The user asked from Hark's own window, so the cursor is no longer where the dictation was aimed. The text is the UI's to keep.

The worker always answers a retry request, so the UI's busy state cannot stick: `Recovered` on success; `Failed` then `ClipHeld { held: true }` when it fails (the clip is kept for another try); `ClipHeld { held: false }` when there was nothing to retry. The clip is also dropped, with `ClipHeld { held: false }`, when a later dictation produces words, since the user has moved on, and it goes with the worker when the pipeline stops ([worker.rs:599-601](../../crates/hark-pipeline/src/worker.rs#L599-L601), [events.rs:112-123](../../crates/hark-pipeline/src/events.rs#L112-L123), [worker/held_tests.rs](../../crates/hark-pipeline/src/worker/held_tests.rs)).

On the app side the controller owns the only path to the pipeline handle. It keeps a one-slot `Recovery` state in step with the event stream, shares it with the History page through the egui context, and forwards the page's Retry or Dismiss click on the next `drain_events` pass. History shows a banner for the last undelivered dictation: **Copy text** for a failed paste, **Try again** for a held clip. Stopping the pipeline clears a held-audio banner, because the clip went with the worker; a text banner outlives the pipeline ([pipeline.rs:338-349](../../crates/hark-app/src/pipeline.rs#L338-L349), [recovery.rs:49-119](../../crates/hark-app/src/ui/history/recovery.rs#L49-L119), [Desktop UI](../features/DESKTOP_UI.md#home-insights-and-editors)). Both kinds of text are stored as History rows flagged `delivered = false` when storage is available and history capture is on ([Data Storage](DATA_STORAGE.md#history-api)).

Sources: [events.rs:49-124](../../crates/hark-pipeline/src/events.rs#L49-L124), [state.rs:46-87](../../crates/hark-pipeline/src/state.rs#L46-L87), [pipeline.rs:144-244](../../crates/hark-app/src/pipeline.rs#L144-L244), [worker.rs:404-447](../../crates/hark-pipeline/src/worker.rs#L404-L447), [worker/held.rs:1-132](../../crates/hark-pipeline/src/worker/held.rs#L1-L132), [lib.rs:166-202](../../crates/hark-pipeline/src/lib.rs#L166-L202)
Drop marks the run cancelled before its bounded join. Injection admission and cancellation share an atomic state: cancellation that wins prevents clipboard mutation; an already-admitted paste finishes restoration. A worker-only mutex serializes paste transactions across old and new pipeline runs without making stop acquire that lock. Externally supplied input must close its sender before dropping the handle. The handle's own sender for held-clip requests is dropped first for the same reason: while it lives the worker's `recv` cannot disconnect, and the join would wait out its whole grace ([lifecycle](../../crates/hark-pipeline/src/lifecycle.rs), [pipeline handle, lib.rs:67-89](../../crates/hark-pipeline/src/lib.rs#L67-L89), [drop order, lib.rs:166-184](../../crates/hark-pipeline/src/lib.rs#L166-L184), [regressions](../../crates/hark-pipeline/src/worker/recovery_tests.rs)).
<!-- END:AUTOGEN hark_02_architecture_failure -->

---

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `worker_reopens_admission_after_a_gated_hold` ([hark-pipeline/src/worker/recovery_tests.rs](../../crates/hark-pipeline/src/worker/recovery_tests.rs)): a cancelled hold reopens the worker before the UI hears about it.
- `retired_runs_cannot_begin_injection_or_another_cycle` ([hark-pipeline/src/lifecycle.rs](../../crates/hark-pipeline/src/lifecycle.rs)): a stopped pipeline never pastes late.
- `a_worker_stuck_in_a_dictation_is_not_waited_on_past_the_grace` ([hark-pipeline/src/tests.rs](../../crates/hark-pipeline/src/tests.rs)): a stalled provider cannot hold Hark open on quit.
