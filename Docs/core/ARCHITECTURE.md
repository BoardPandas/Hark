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

Hark runs as one native process. The main thread owns eframe, egui and window state. It creates the tray on the first root `logic` pass. On Linux a dedicated GTK thread owns the tray widgets and services their event loop. Background workers wake the root viewport so that it drains events even while hidden ([app.rs:484-494](../../crates/hark-app/src/app.rs#L484-L494), [app.rs:562-589](../../crates/hark-app/src/app.rs#L562-L589), [surface_gtk.rs:1-24](../../crates/hark-app/src/tray/surface_gtk.rs#L1-L24)). `App::logic` also starts the opt-in [Spellbook suggestion check](../features/SPELLBOOK.md#suggested-terms) when one is due and no dictation is running. It reads history through the storage worker and makes its request on a `hark-suggestions` thread ([check.rs](../../crates/hark-app/src/ui/spellbook/check.rs)).

Hark checks the single-instance guard before opening its release log. Only the owner rotates the log or cleans up staged Windows installers. If the check fails, Hark starts with stderr logging. On Windows a denied mutex creation first triggers a check for an existing mutex with only `SYNCHRONIZE` access. Hark installs its TLS provider before creating network clients ([startup](../../crates/hark-app/src/main.rs#L50-L116), [Windows guard](../../crates/hark-single-instance/src/lib.rs#L305-L334)).

A normal second launch asks the running instance to restore and focus **History**. Hidden autostart and updater launches exit quietly. On macOS a Dock or Finder reopen uses the same activation path ([launch flags](../../crates/hark-app/src/main.rs#L64-L87), [macOS reopen](../../crates/hark-app/src/macos.rs#L26-L52), [activation](../../crates/hark-app/src/app.rs#L498-L521)).

On Unix the [activation listener](../../crates/hark-single-instance/src/lib.rs#L590-L641) waits for either an activation or a shutdown signal. Closing a private pipe wakes it even if the public socket has disappeared. A persistent accept error pauses the listener for 100 ms with shutdown still available.

`HarkApp::new` loads settings and tries to open encrypted storage. The two results affect startup differently ([app.rs:78-121](../../crates/hark-app/src/app.rs#L78-L121), [app.rs:537-557](../../crates/hark-app/src/app.rs#L537-L557), [access.rs:30-56](../../crates/hark-app/src/storage/access.rs#L30-L56)).

| Startup condition | Dictation | Meetings |
|---|---|---|
| An existing configuration fails to load | Opens Settings with the cause in the footer and the pipeline stopped | Skips startup, including recovery |
| Settings load but encrypted storage cannot open | Can still start, transcribe and inject. History and stats writes are unavailable. | No recording or recovery. Check History for the cause. If the key is missing or wrong, paste the recovery key under Settings → Privacy. Hark reopens storage without a restart ([unlock](../../crates/hark-app/src/app.rs), [access](../../crates/hark-app/src/storage/access.rs)). |
| Settings and storage are ready | Starts with an optional last transcript from History | Queues database recovery and launches the coordinator if enabled and supported |

`MeetingController` requires both a storage sender and an audio key. It queues `Recover` once on the first valid settings, even with Meetings off, and polls the reply before starting the coordinator. Re-enabling Meetings sends `CheckWorker`. Turning it off prevents new recordings but keeps the coordinator and pump alive so Stop and late completion events still work ([startup](../../crates/hark-app/src/meeting.rs#L113-L189), [controls](../../crates/hark-app/src/meeting.rs#L214-L235), [recovery reply](../../crates/hark-app/src/meeting.rs#L342-L359), [controller tests](../../crates/hark-app/src/meeting.rs#L666-L776)).

`PipelineController` starts the shared keyboard listener even if the dictation worker could not start. Meeting toggles wake the root viewport independently. Paste last, the edit shortcut and Windows lock-key suppression require a running worker. The dispatcher sends dictation edges, edit edges and paste requests through one FIFO channel so a longer chord can cancel a hold before it triggers a paste ([listener](../../crates/hark-app/src/pipeline.rs#L288-L323), [dispatcher](../../crates/hark-app/src/pipeline.rs#L597-L632), [chord handling](../../crates/hark-hotkey/src/shortcuts.rs#L189-L225)).

On macOS, the Quartz event tap owns a worker-thread run loop. AppKit permission controls, native share picker, and overlay placement stay on the main thread. The export worker presents an asynchronous save sheet through the main queue and waits off the UI thread. Microphone authorization is checked before the dictation stream starts; Settings offers permission requests and an explicit retry ([Mac bridge](../../crates/hark-app/src/macos.rs), [native UI](../../crates/hark-app/src/macos/native.m)).

The listener closes before the dictation worker. The app drops pipeline and meeting handles before storage so the writer can drain outstanding commands. Before restarting for an update, Hark checks for unsaved edits, meeting work, busy dictation and unresolved History recovery. After the event loop returns, the installer waits up to 15 seconds for confirmation that the storage worker drained when a writer was present ([field order](../../crates/hark-app/src/app.rs#L26-L76), [restart checks](../../crates/hark-app/src/app.rs#L189-L220), [dictation checks](../../crates/hark-app/src/pipeline.rs#L193-L212), [handoff](../../crates/hark-app/src/main.rs#L110-L133), [timeout](../../crates/hark-app/src/update.rs#L97-L105)).

Meetings use a separate coordinator that owns detection and drains capture every 100 ms. Each call has a live transcriber for both channels and a finisher for the optional final pass, summary and MP3 archive. A new call can start while an older one finishes. The meeting pump routes writes to storage and wakes the UI for prompts and status changes, including pending or cancelled auto-stop ([coordinator](../../crates/hark-pipeline/src/meeting/coordinator.rs#L22-L31), [auto-stop](../../crates/hark-pipeline/src/meeting/coordinator.rs#L510-L535), [live worker](../../crates/hark-pipeline/src/meeting/coordinator.rs#L564-L585), [finisher](../../crates/hark-pipeline/src/meeting/coordinator.rs#L754-L790), [pump](../../crates/hark-app/src/meeting.rs#L466-L536)).

For Gemini, the finisher checks the proposed transcript against live lines and the storage worker repeats the check against saved lines. This protects quiet speech even when a restart left no live lines in memory. A five-minute window with a live or saved line must have nonblank output on that same channel or Hark rejects the entire replacement. A line crossing a boundary needs coverage on both sides ([coverage tests](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L340-L389), [finisher](../../crates/hark-pipeline/src/meeting/finish.rs#L195-L222), [writer](../../crates/hark-app/src/storage/meetings.rs#L308-L348), [Data Storage](DATA_STORAGE.md#meeting-edits-and-deletion)).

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
    J -->|"DictationInput"| K["Dictation input observer"]
    K -->|"accepted edge + sample index or PasteLast"| F
    J -->|"MeetingToggle + wake_ui"| C
    F -->|"PipelineEvent"| G
    G -->|"wake_ui"| A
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

The desktop app calls `hark_pipeline::run_with_input` with its own shortcut receiver. Standalone `run` creates its own listener. Both use `run_inner` to build the HTTP client, recognition and cleanup plans, continuous capture and worker. Primary on-device recognition skips both cloud speech adapters ([lib.rs:238-328](../../crates/hark-pipeline/src/lib.rs#L238-L328), [lib.rs:329-394](../../crates/hark-pipeline/src/lib.rs#L329-L394), [plan.rs:308-341](../../crates/hark-pipeline/src/plan.rs#L308-L341)).

Two shared helpers keep the diagnostic paths aligned with the app. Dictation and the Settings connection test call `cleanup_config` with the resolved chat provider and requested voice. The meeting coordinator and chunk probe call `meeting_chunk_config` to select the finished-clip route even when OpenAI Live is enabled for dictation ([plan.rs:77-96](../../crates/hark-pipeline/src/plan.rs#L77-L96), [test.rs:199-222](../../crates/hark-app/src/ui/settings/test.rs#L199-L222), [route.rs:133-143](../../crates/hark-pipeline/src/route.rs#L133-L143), [coordinator.rs:659-674](../../crates/hark-pipeline/src/meeting/coordinator.rs#L659-L674), [meeting_chunk_probe.rs:23-30](../../crates/hark-pipeline/examples/meeting_chunk_probe.rs#L23-L30)).

The worker starts any warm-up on helper threads, so a key pressed right after launch, a settings save or a voice switch starts recording at once. In Backup or Primary mode, a helper loads the on-device model when it is on disk. A detached `hark-prewarm` thread sends a keyless GET for HTTP batch transcription, including OpenAI Live's REST fallback. Gemini's stream and finished-clip replay both use WebSockets, so Gemini's speech URL gets a GET only when a resolved HTTP cleanup plan shares that base URL. Cleanup with a different base URL gets its own GET. Primary mode skips both network warm-ups. A separately configured cleanup request can still run on demand ([plan.rs:242-246](../../crates/hark-pipeline/src/plan.rs#L242-L246), [plan.rs:365-375](../../crates/hark-pipeline/src/plan.rs#L365-L375), [worker.rs:168-186](../../crates/hark-pipeline/src/worker.rs#L168-L186), [On-Device STT](../features/ON_DEVICE_STT.md#residency)).

Each HTTP helper holds the shared client, the URL and the run's cancel flag. It skips the GET if the run is already cancelled and drains the response so the client can reuse the connection. A dictation released while warm-up is in flight may open its own connection ([worker.rs:395-433](../../crates/hark-pipeline/src/worker.rs#L395-L433)).

The input observer stamps accepted edges with the ring's current sample position. It rejects a hold begun while busy through its final release, even if processing finishes first. It also drops busy paste-last requests so they cannot paste a just-completed result twice. With hands-free dictation on, a [state machine](../features/AUDIO_CAPTURE.md#hands-free-dictation) turns a double tap into one long recording before admission sees it. Edit holds have an admission slot of their own, so the release of one shortcut can never end the other's recording. If a longer paste chord cancels a dictation hold, the observer remembers whether that hold was accepted and forwards the paste only for an accepted hold ([admission](../../crates/hark-pipeline/src/input.rs#L61-L159), [routing](../../crates/hark-pipeline/src/input.rs#L169-L210), [regressions](../../crates/hark-pipeline/src/input.rs#L246-L348)).

The worker handles admitted edges, `PasteLast`, `RetryHeld` and `DismissHeld` on one channel. Clearing History clears the shared last-text slot directly. A settings restart takes the worker's latest value, including an explicit clear. Vocabulary changes wait for an idle worker and resolution of any held clip before restarting ([handle](../../crates/hark-pipeline/src/lib.rs#L103-L149), [refresh](../../crates/hark-app/src/pipeline.rs#L214-L255), [restart](../../crates/hark-app/src/pipeline.rs#L401-L426)).

With a live adapter (Gemini Live on `gemini-transcribe-live-1`, or OpenAI with Live transcribe on), key-down opens a live session and pumps PCM from the ring while the user is speaking. The pump resamples straight from the device rate to the rate the provider declares through `LiveStt::input_rate()`: 16 kHz for Gemini, 24 kHz for OpenAI's realtime API, which accepts nothing else. The assembled clip stays 16 kHz. The live path is only an accelerator: failure to open, send, keep up, or finish drops back to the ordinary batch path because streaming reads rather than consumes the ring. For OpenAI that batch path is gpt-transcribe over REST, which an empty live transcript also falls back to ([stream.rs:1-31](../../crates/hark-pipeline/src/stream.rs#L1-L31), [stream.rs:41-176](../../crates/hark-pipeline/src/stream.rs#L41-L176), [Transcription](../features/TRANSCRIPTION.md#openai-live-transcribe)). Other providers begin at key-up.

After release the worker assembles and gates the same audio window, finalizes live STT or encodes WAV and runs batch/local STT, corrects the transcript, expands invocations, conditionally applies voice cleanup (discarding a response that grew the text or answered it instead of editing it), injects the final text, and emits a history record. A replay after live failure consumes the same single retry budget as any batch retry ([worker.rs:497-629](../../crates/hark-pipeline/src/worker.rs#L497-L629)). `dictate` in `worker.rs` is the sequence; its steps live in submodules. A retry of a held clip reuses the last three and an [edit of the selected text](../features/VOICE_CLEANUP.md#editing-selected-text) reuses the first two, so all of them go through exactly the same path:

| Step | Module |
|---|---|
| Window assembly and the loudness gate, then the words from the live stream or the batch engines | [worker/hear.rs](../../crates/hark-pipeline/src/worker/hear.rs) |
| Cloud request with its single retry, and the on-device engine, bound to the cloud/local policy | [worker/engines.rs](../../crates/hark-pipeline/src/worker/engines.rs) |
| Spellbook correction, invocation expansion, optional cleanup and a second correction. The single-word option removes one trailing period only when a letter or digit remains. It preserves ellipses, punctuation alone and verbatim invocation expansions. | [shaping](../../crates/hark-pipeline/src/worker/shape.rs#L21-L40), [period rule](../../crates/hark-pipeline/src/worker/shape.rs#L200-L216) |
| The `DictationRecord`, naming the engine, model and voice that actually produced the text | [worker/record.rs](../../crates/hark-pipeline/src/worker/record.rs) |

Once injection is admitted the worker publishes the nonempty final text for paste last before touching the clipboard. A successful paste emits `Injected`, and a failure emits `NotPasted` with the same record. A successful held-clip retry also updates paste last without injecting. Reusing the text adds no history row or statistics ([worker](../../crates/hark-pipeline/src/worker.rs#L561-L625), [retry](../../crates/hark-pipeline/src/worker/held.rs#L138-L146), [storage routing](../../crates/hark-app/src/pipeline.rs#L722-L744)).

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

Sources: [lib.rs:207-381](../../crates/hark-pipeline/src/lib.rs#L207-L381), [worker.rs:170-336](../../crates/hark-pipeline/src/worker.rs#L170-L336), [worker.rs:497-629](../../crates/hark-pipeline/src/worker.rs#L497-L629), [stream.rs:1-176](../../crates/hark-pipeline/src/stream.rs#L1-L176)
<!-- END:AUTOGEN hark_02_architecture_pipeline -->

---

<!-- BEGIN:AUTOGEN hark_02_architecture_state -->
## Pipeline State Machine

The dictation cycle is a pure, total state machine: every `(state, event)` pair is defined, so duplicate, stray, or reordered hook events are inert rather than fatal ([state.rs:46-87](../../crates/hark-pipeline/src/state.rs#L46-L87)).

| State | Meaning | Source |
|---|---|---|
| `Idle` | Listening; no chord held | [state.rs:9](../../crates/hark-pipeline/src/state.rs#L9) |
| `Recording { down_abs }` | Chord held, or hands-free; capture continues and live STT may be pumping | [state.rs:10](../../crates/hark-pipeline/src/state.rs#L10) |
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

`PipelineEvent` is an advisory UI protocol, not the state machine itself. It also reports local-model loading, shortcut interception, and what happened to a dictation that did not reach the cursor, none of which changes the dictation states ([events.rs:100-155](../../crates/hark-pipeline/src/events.rs#L100-L155)). A retry of a held clip does not go through the state machine either: it runs only while the machine is `Idle` and reserves the cycle directly, so a chord pressed during it is refused like any other busy hold ([worker/held.rs:34-55](../../crates/hark-pipeline/src/worker/held.rs#L34-L55)).

Sources: [state.rs:1-88](../../crates/hark-pipeline/src/state.rs#L1-L88), [events.rs:100-155](../../crates/hark-pipeline/src/events.rs#L100-L155)
<!-- END:AUTOGEN hark_02_architecture_state -->

---

<!-- BEGIN:AUTOGEN hark_02_architecture_events -->
## Events and UI Bridge

The pipeline sends best-effort events through a non-blocking channel. `DictationRecord` intentionally has no `Debug` implementation, preventing transcript content from entering logs through accidental debug formatting ([events.rs:1-47](../../crates/hark-pipeline/src/events.rs#L1-L47)).

The pipeline's events, and what each does to the status footer ([events.rs:100-155](../../crates/hark-pipeline/src/events.rs#L100-L155), [`next_status`, pipeline.rs:650-715](../../crates/hark-app/src/pipeline.rs#L650-L715)):

| `PipelineEvent` | Meaning | Footer status |
|---|---|---|
| `Recording` | The chord went down; audio is being captured | `Recording` |
| `Processing` | The chord released and the request is in flight. Also the first event of a retry of a held clip, so the footer does not say "ready" while the chord is refused | `Processing` |
| `LoadingLocalModel` | A dictation is about to wait for the on-device model to finish loading | `LoadingModel` |
| `Injected(record)` | The text reached the cursor. The app queues the record if storage is available. | `Idle` |
| `PastedLast` | The worker reinserted the last transcript without recording another dictation. | `Idle` |
| `Edited { text }` | The selected text was replaced by an edit of it. Kept for paste last, never stored in History or counted in Insights | `Idle` |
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
| `Hint` | A non-error outcome worth saying: nothing loud enough to be speech was captured, or an edit was asked for with no text selected |
| `Errored` | The last dictation failed; sticky until the next dictation |
| `Stopped` | Pipeline is not running because startup or configuration failed |

The event pump updates the overlay and queues eligible writes even after the UI receiver closes. While the UI is connected it forwards the event and wakes the root viewport. The controller also drains channels from stopped workers. It counts late successful pastes and can recover undelivered text, but ignores stale status changes and preserves a newer recovery banner or dismissal ([pump](../../crates/hark-app/src/pipeline.rs#L748-L776), [event drains](../../crates/hark-app/src/pipeline.rs#L447-L511)).

`DictationRecord` carries Spellbook replacement counts and an optional foreground app label. A helper samples app identity at engagement, without reading window titles, if `[insights] track_apps` is on or any app has [its own voice](../features/VOICE_CLEANUP.md#voice-per-app). The worker polls the answer and never waits for it, so late results are discarded. The record keeps the label only with `track_apps` on. For a Windows `ApplicationFrameHost` window, Hark accepts the owner of a single visible direct `CoreWindow` child only while that frame still has focus. Ambiguous frames, Wayland and remote X11 sessions yield no app label ([request](../../crates/hark-pipeline/src/foreground.rs#L22-L148), [X11](../../crates/hark-pipeline/src/foreground.rs#L164-L190), [Windows](../../crates/hark-pipeline/src/foreground.rs#L228-L238), [child lookup](../../crates/hark-pipeline/src/foreground.rs#L281-L307)).

With storage available, every delivered dictation produces `Record`. Failed pastes and recovered text produce `RecordUndelivered` only when history capture is enabled ([pipeline.rs:722-744](../../crates/hark-app/src/pipeline.rs#L722-L744)). Home and Insights query that worker through reply channels. Aggregation and opted-in word analysis stay off the egui thread, and results wake the root viewport. Both pages cache their results against the dictation generation. Insights also refreshes when the selected range, local date, or text-analysis choice changes. History and Meetings searches run on their own `hark-search` thread, never on the UI thread or the storage worker ([search](../../crates/hark-app/src/storage/search.rs), [Storage worker](../../crates/hark-app/src/storage/mod.rs#L270-L326), [Insights cache](../../crates/hark-app/src/ui/insights_cache.rs#L34-L86)).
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

A failed live session may fall back to batch, but that replay consumes the one retry. The batch helper has no loop and can make at most one additional call ([hear.rs:78-120](../../crates/hark-pipeline/src/worker/hear.rs#L78-L120), [worker/engines.rs:116-136](../../crates/hark-pipeline/src/worker/engines.rs#L116-L136)). The shared client preserves connections across dictations, and streaming uploads most audio before release when available ([lib.rs:241-269](../../crates/hark-pipeline/src/lib.rs#L241-L269), [stream.rs:133-168](../../crates/hark-pipeline/src/stream.rs#L133-L168)).

The waits themselves are bounded per request, sized to what is being waited for rather than one flat number:

| Wait | Bound | Where |
|---|---|---|
| A dictation's batch STT request | 6 s plus half the clip's length, capped at 15 s | `dictation_timeout_ms`, [hark-stt lib.rs:34-49](../../crates/hark-stt/src/lib.rs#L34-L49) |
| The same request when on-device Backup is armed and ready | `local_stt.fallback_after_ms` (default 6 s), whatever the clip length | [plan.rs:308-327](../../crates/hark-pipeline/src/plan.rs#L308-L327) |
| Finalising a Gemini Live turn streamed during the hold | 1.5 s of silence between frames, 15 s in total | [gemini_live/budget.rs:16-34](../../crates/hark-stt/src/gemini_live/budget.rs#L16-L34) |
| Finalising an OpenAI live turn streamed during the hold | 3 s of silence between frames, 15 s in total | [openai_live/budget.rs:19-29](../../crates/hark-stt/src/openai_live/budget.rs#L19-L29) |
| The cleanup request | 4 s plus 5 ms per input character, capped at 10 s | `cleanup_timeout_ms`, [hark-voice lib.rs:45-64](../../crates/hark-voice/src/lib.rs#L45-L64) |

Before these, a hung batch request cost the full 15 s on every attempt and a retry doubled it, and a hung cleanup call cost 10 s even for a one-word dictation. The details are in [Transcription](../features/TRANSCRIPTION.md#batch-and-live-provider-traits) and [Voice Cleanup](../features/VOICE_CLEANUP.md#cleanup-adapter).

Sources: [retry.rs:1-30](../../crates/hark-pipeline/src/retry.rs#L1-L30), [hear.rs:78-120](../../crates/hark-pipeline/src/worker/hear.rs#L78-L120), [worker/engines.rs:116-136](../../crates/hark-pipeline/src/worker/engines.rs#L116-L136), [stream.rs:133-168](../../crates/hark-pipeline/src/stream.rs#L133-L168)
[LiveTurn](../../crates/hark-pipeline/src/stream.rs) records whether a session started even after the stream stops. If a hold crosses the configured limit, the worker discards the partial stream. On release it processes the most recent capped window. That replay consumes the same retry allowance as recovery from a failed stream. The [worker](../../crates/hark-pipeline/src/worker.rs) checks for cancellation before retries, local fallback, cleanup and injection.
<!-- END:AUTOGEN hark_02_architecture_retry -->

---

<!-- BEGIN:AUTOGEN hark_02_architecture_failure -->
## Failure Modes

A dictation that ends without text reports a `FailStage`. Details are display-safe summaries; key material, raw audio, and transcript content remain absent from logs ([events.rs:49-87](../../crates/hark-pipeline/src/events.rs#L49-L87)).

| `FailStage` | Trigger | User-visible surface |
|---|---|---|
| `GatedTooShort` | Tap or misfire | Return quietly to `Idle` |
| `GatedTooQuiet` | No speech-level signal | Show a non-error microphone hint |
| `Audio` | Window assembly or resampling failed | Show `Errored` |
| `TranscribeKey` | The provider rejected a credential with HTTP 401 | Hold the clip for a History retry and offer the key settings shortcut. |
| `Transcribe` | Other STT failures, including an unavailable Primary on-device engine | Hold the clip and offer a History retry. |
| `EmptyTranscript` | Provider returned no text | Return to `Idle` |
| `Inject` | Re-inserting the last dictation failed. A failed paste of new text emits `NotPasted` instead ([worker.rs:656-667](../../crates/hark-pipeline/src/worker.rs#L656-L667)). | Show `Errored` |
| `NothingSelected` | An edit was asked for with no text selected. No text was sent | Show a non-error hint to select text first |
| `Edit` | The selected text was not edited: no text provider, a selection that could not be read or is too long, a failed transcription, or no usable answer | Show `Errored` with the reason. The selection is as it was, and no clip is held |
| `Abandoned` | Release was lost and the hold exceeded its maximum | Return to `Idle` |
| `Internal` | A dictation, or a retry of a held clip, panicked | Show `Errored`; keep the worker alive |

The worker classifies both initial transcription errors and retry errors by the same rule. Only `SttError::Auth` with status 401 selects `TranscribeKey`. A missing Primary engine reports a local model problem. Per-dictation panics return the worker to `Idle` after reporting `Internal` ([classification](../../crates/hark-pipeline/src/events.rs#L89-L96), [local engine](../../crates/hark-pipeline/src/worker/engines.rs#L16-L38), [retry](../../crates/hark-pipeline/src/worker/held.rs#L96-L107), [status](../../crates/hark-app/src/pipeline.rs#L687-L715), [panic guard](../../crates/hark-pipeline/src/worker.rs#L472-L493)).

At startup, a missing transcription key and an unreadable OS keychain both stop cloud dictation. Only a missing key opens guided setup ([key errors](../../crates/hark-app/src/pipeline.rs#L52-L79), [onboarding](../../crates/hark-app/src/app.rs#L110-L120)).

### Recovering a dictation that did not arrive

History shows the recovery banner before checking for an open database. Copy and retry therefore remain available from memory even if local storage failed to open ([history/mod.rs:102-121](../../crates/hark-app/src/ui/history/mod.rs#L102-L121)).

**The paste failed.** The words were transcribed, spellbook-corrected and cleaned; only the injection into the focused app failed. The worker emits `NotPasted { record, detail }` instead of `Failed { stage: Inject }`. `record` is the complete `DictationRecord`, and `detail` is an error summary, never transcript text ([worker.rs:606-629](../../crates/hark-pipeline/src/worker.rs#L606-L629), [events.rs:130-137](../../crates/hark-pipeline/src/events.rs#L130-L137)).

**The transcription failed.** When the STT step fails for good, the worker keeps that one clip in memory as a `HeldClip`: the 16 kHz mono samples as they went to the engines, the clip length, and the foreground app label if Hark looked it up, so a retry uses that app's voice. It then emits `ClipHeld { held: true }` after reporting `Transcribe` or `TranscribeKey`. The clip is never written to disk and never logged. There is at most one. Gated, empty, abandoned and audio-assembly failures never produce one, because there is nothing worth transcribing again ([worker.rs:534-548](../../crates/hark-pipeline/src/worker.rs#L534-L548), [worker/held.rs:12-23](../../crates/hark-pipeline/src/worker/held.rs#L12-L23)).

The UI asks about the held clip through two fire-and-forget methods on `PipelineHandle`, which put a `WorkerInput` on the worker's own channel ([lib.rs:103-113](../../crates/hark-pipeline/src/lib.rs#L103-L113)):

| Call | What the worker does |
|---|---|
| `retry_held_clip()` | Transcribes the clip again, then runs the same spellbook, invocation and cleanup steps as a live dictation. Text comes back as `Recovered(record)`. Nothing is pasted |
| `dismiss_held_clip()` | Drops the clip. No reply |

A retry obeys four rules ([worker/held.rs:34-147](../../crates/hark-pipeline/src/worker/held.rs#L34-L147)):

- **It runs only while the worker is idle.** A retry blocks the worker for as long as a transcription takes, so it must never race a dictation for the cycle. If a dictation is in progress the request is declined and answered with `ClipHeld { held: true }`.
- **It announces itself.** `Processing` is sent first, because the chord is refused until the retry finishes and the footer would otherwise say "ready" while a press does nothing.
- **It makes one cloud attempt.** There is no retry of the retry: the clip already failed a full attempt plus retry once. The on-device fallback still applies when the mode allows it.
- **It never pastes.** The user asked from Hark's own window, so the cursor is no longer where the dictation was aimed. The text is the UI's to keep.

The worker always answers a retry request, so the UI's busy state cannot stick: `Recovered` on success; `Failed` then `ClipHeld { held: true }` when it fails (the clip is kept for another try); `ClipHeld { held: false }` when there was nothing to retry. The clip is also dropped, with `ClipHeld { held: false }`, when a later dictation produces words, since the user has moved on, and it goes with the worker when the pipeline stops ([worker.rs:561-566](../../crates/hark-pipeline/src/worker.rs#L561-L566), [events.rs:138-149](../../crates/hark-pipeline/src/events.rs#L138-L149), [worker/held_tests.rs](../../crates/hark-pipeline/src/worker/held_tests.rs)).

The History banner offers **Try again** for held audio and **Copy text** for both types of undelivered text. A successful retry shows “Your dictation is ready to copy.” A failed paste shows a warning. Stopping the worker clears the audio banner but leaves text available. When storage and history capture are enabled, both text outcomes also produce History rows with `delivered = false` ([recovery state](../../crates/hark-app/src/ui/history/recovery.rs#L60-L128), [banner](../../crates/hark-app/src/ui/history/recovery.rs#L151-L201), [Data Storage](DATA_STORAGE.md#history-api)).

Drop marks the run cancelled before its bounded join. Injection admission and cancellation share an atomic state: cancellation that wins prevents clipboard mutation; an already-admitted paste finishes restoration. A worker-only mutex serializes paste transactions across old and new pipeline runs without making stop acquire that lock. Externally supplied input must close its sender before dropping the handle. The handle's own sender for held-clip requests is dropped first for the same reason: while it lives the worker's `recv` cannot disconnect, and the join would wait out its whole grace ([lifecycle](../../crates/hark-pipeline/src/lifecycle.rs), [pipeline handle, lib.rs:70-92](../../crates/hark-pipeline/src/lib.rs#L70-L92), [drop order, lib.rs:195-217](../../crates/hark-pipeline/src/lib.rs#L195-L217), [regressions](../../crates/hark-pipeline/src/worker/recovery_tests.rs)).
<!-- END:AUTOGEN hark_02_architecture_failure -->

---

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `worker_reopens_admission_after_a_gated_hold` ([hark-pipeline/src/worker/recovery_tests.rs](../../crates/hark-pipeline/src/worker/recovery_tests.rs)): a cancelled hold reopens the worker before the UI hears about it.
- `retired_runs_cannot_begin_injection_or_another_cycle` ([hark-pipeline/src/lifecycle.rs](../../crates/hark-pipeline/src/lifecycle.rs)): a stopped pipeline never pastes late.
- `a_worker_stuck_in_a_dictation_is_not_waited_on_past_the_grace` ([hark-pipeline/src/tests.rs](../../crates/hark-pipeline/src/tests.rs)): a stalled provider cannot hold Hark open on quit.
