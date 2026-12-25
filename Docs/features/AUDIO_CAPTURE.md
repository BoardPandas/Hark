<!-- PAGE_ID: hark_06_audio_capture -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-audio/src/lib.rs](../../crates/hark-audio/src/lib.rs)
- [crates/hark-audio/src/ring.rs](../../crates/hark-audio/src/ring.rs)
- [crates/hark-audio/src/window.rs](../../crates/hark-audio/src/window.rs)
- [crates/hark-audio/src/resample.rs](../../crates/hark-audio/src/resample.rs)
- [crates/hark-audio/src/capture_win.rs](../../crates/hark-audio/src/capture_win.rs)
- [crates/hark-audio/src/loopback/mod.rs](../../crates/hark-audio/src/loopback/mod.rs)
- [crates/hark-audio/src/spool.rs](../../crates/hark-audio/src/spool.rs)
- [crates/hark-audio/src/stereo.rs](../../crates/hark-audio/src/stereo.rs)
- [crates/hark-audio/src/mp3.rs](../../crates/hark-audio/src/mp3.rs)
- [crates/hark-audio/src/mp3/decode.rs](../../crates/hark-audio/src/mp3/decode.rs)
- [crates/hark-audio/tests/encrypted_audio.rs](../../crates/hark-audio/tests/encrypted_audio.rs)
- [crates/hark-hotkey/src/lib.rs](../../crates/hark-hotkey/src/lib.rs)
- [crates/hark-hotkey/src/edges.rs](../../crates/hark-hotkey/src/edges.rs)
- [crates/hark-hotkey/src/edges/chord.rs](../../crates/hark-hotkey/src/edges/chord.rs)
- [crates/hark-hotkey/src/capture.rs](../../crates/hark-hotkey/src/capture.rs)
- [crates/hark-hotkey/src/hook_win.rs](../../crates/hark-hotkey/src/hook_win.rs)
- [crates/hark-hotkey/src/hook_linux.rs](../../crates/hark-hotkey/src/hook_linux.rs)
- [crates/hark-hotkey/src/keycode.rs](../../crates/hark-hotkey/src/keycode.rs)

</details>

# Audio Capture and Push-to-Talk

> **Related Pages**: [Architecture](../core/ARCHITECTURE.md), [Configuration and Secrets](../core/CONFIGURATION.md), [Transcription](TRANSCRIPTION.md), [Meetings](MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_overview -->
## Overview

`hark-audio` continuously captures device-rate `f32` input into a lock-free ring. `hark-hotkey` converts a configurable chord into down/up edges. On release, the pipeline assembles pre-roll, the held interval, and a short tail; gates obvious misfires and silence; normalizes and resamples the clip to 16 kHz mono; then sends it to STT ([audio/lib.rs:1-17](../../crates/hark-audio/src/lib.rs#L1-L17), [audio/lib.rs:100-180](../../crates/hark-audio/src/lib.rs#L100-L180)).

The meeting MP3 archive and share export sit behind `hark-audio`'s `mp3` feature, which is on by default, so Hark always builds them. It is the only code in the crate that links LAME (LGPL) and symphonia (MPL-2.0); a program that only needs dictation capture builds `hark-audio` with `default-features = false` and links neither ([audio/lib.rs](../../crates/hark-audio/src/lib.rs), [audio/Cargo.toml](../../crates/hark-audio/Cargo.toml)).

Gemini Live adds a second reader during the hold. It reads the same ring without consuming it, so finished-clip assembly remains authoritative for gates and batch fallback ([ring.rs:96-121](../../crates/hark-audio/src/ring.rs#L96-L121)).

```mermaid
graph TD
    Device["Input device"] --> Callback["cpal callback"]
    Callback --> Ring["Lock-free mono ring"]
    Hook["Native key hook"] --> Edges["Chord down and up"]
    Ring --> Stream["Optional live reader"]
    Ring --> Assemble["Assemble pre-roll hold tail"]
    Edges --> Stream
    Edges --> Assemble
    Assemble --> Gate["Duration and loudness gates"]
    Gate --> Clip["Normalized 16 kHz mono clip"]
```
<!-- END:AUTOGEN hark_06_audio_capture_overview -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_ring -->
## Ring Buffer and Pre-roll

The ring allocates all storage up front as atomic `f32` bit patterns plus an absolute sample counter. The callback performs no allocation, locking, or syscall: it writes samples and publishes the new counter once ([ring.rs:1-12](../../crates/hark-audio/src/ring.rs#L1-L12), [ring.rs:34-64](../../crates/hark-audio/src/ring.rs#L34-L64)).

Multi-channel devices contribute channel 0 rather than an average. Laptop microphone arrays often expose a quiet reference channel; averaging it with speech costs about 6 dB and can turn valid audio into a false silence gate ([ring.rs:66-93](../../crates/hark-audio/src/ring.rs#L66-L93), [capture_win.rs:369-388](../../crates/hark-audio/src/capture_win.rs#L369-L388)).

`Consumer::read_range` uses absolute indexes and rejects ranges that are not yet produced, already overwritten, or overwritten during the copy. Independent readers are safe because neither owns cursor state and each verifies the producer counter ([ring.rs:96-169](../../crates/hark-audio/src/ring.rs#L96-L169)).

Window size is `max_hold + pre-roll + tail + one second of slack`. A press near startup clamps pre-roll to the oldest available sample; an overlong hold keeps the most recent allowed audio ([window.rs:33-75](../../crates/hark-audio/src/window.rs#L33-L75)).
<!-- END:AUTOGEN hark_06_audio_capture_ring -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_device -->
## Device Capture and Resampling

Capture selects the requested input or the system input, requires an `f32` configuration at the device's default rate, and logs only diagnostic labels: device name, rate, and channel count. The callback pushes channel-0 mono samples and updates an advisory level meter ([capture_win.rs:332-405](../../crates/hark-audio/src/capture_win.rs#L332-L405)).

An `Xrun` is counted as a recovered discontinuity because cpal is already delivering packets again. Other stream errors set the fatal capture flag; treating unknown future error kinds as fatal avoids silently running against a stopped ring ([capture_win.rs:316-330](../../crates/hark-audio/src/capture_win.rs#L316-L330), [capture_win.rs:407-430](../../crates/hark-audio/src/capture_win.rs#L407-L430)).

`assemble_window` waits only for the configured tail plus one second. It then reads the device-rate window, gates it, resamples it to 16 kHz, and normalizes the actual provider buffer. A stalled producer becomes an explicit `StreamStalled` error rather than an unbounded wait ([audio/lib.rs:69-84](../../crates/hark-audio/src/lib.rs#L69-L84), [audio/lib.rs:94-166](../../crates/hark-audio/src/lib.rs#L94-L166)). The streaming path tracks real input and emitted output in `StreamResampler`. `StreamResampler::new` targets the pipeline's 16 kHz; `StreamResampler::with_target(src, dst)` targets whatever rate a live STT provider declares, which is how the live pump reaches OpenAI's 24 kHz straight from the device rate instead of detouring through 16 kHz. Input already at the target rate passes through untouched. `resample_to(samples, src, dst)` and `resampled_len_to` are the whole-clip and length-math counterparts; `resample_to_16k` and `resampled_len` stay as 16 kHz wrappers, so the window assembler and the meeting recorder are unchanged. Both paths build their FFT resampler through one function, so whole-clip and streaming output cannot drift apart. Finalization drains the FFT delay even when no partial input block remains, trims padding to the exact expected output count, and preserves the final audio samples. Regression tests compare chunked output against whole-clip conversion across rates and block boundaries, at both the 16 kHz and the 24 kHz target, including 16 kHz to 24 kHz upsampling ([resample.rs:46-153](../../crates/hark-audio/src/resample.rs#L46-L153), [resample.rs:229-240](../../crates/hark-audio/src/resample.rs#L229-L240), [stream.rs](../../crates/hark-pipeline/src/stream.rs)).
<!-- END:AUTOGEN hark_06_audio_capture_device -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_hotkey -->
## Push-to-Talk Key Hooks

The Windows and Linux hooks each own a boxed shared shortcut tracker (`Box<ShortcutTracker>`), allocated once before hook startup so the three-chord tracker state does not enlarge every listener mode variant or introduce callback allocations.

Windows uses a low-level keyboard hook; Linux reads evdev input. Both feed the same `PttChord` and `ChordTracker`, and both can temporarily switch into shortcut-recording mode so Settings uses real key edges rather than asking users to type names ([hotkey/lib.rs](../../crates/hark-hotkey/src/lib.rs), [`ChordTracker`, edges.rs:83](../../crates/hark-hotkey/src/edges.rs#L83), [`PttChord`, edges/chord.rs:23](../../crates/hark-hotkey/src/edges/chord.rs#L23)). The chord type, its parser and the rules for which chords may be bound live in `edges/chord.rs`; the tracker that turns key events into edges stays in `edges.rs`. macOS uses a CGEventTap worker with the same chord tracker, shortcut recorder, and meeting toggle route. Input Monitoring access is required.

Injected events are always ignored, so Hark's own synthesized paste cannot re-trigger push-to-talk. The tracker verifies other chord members against physical state before engagement, preventing a missed release from silently turning a multi-key chord into a one-key chord ([`on_event`, edges.rs:154](../../crates/hark-hotkey/src/edges.rs#L154), [`on_event_verified`, edges.rs:178](../../crates/hark-hotkey/src/edges.rs#L178)).

Optional Caps Lock or Scroll Lock suppression is narrowly constrained and Windows-only. It swallows key-down only, requires a multi-key chord with exactly one suppressible lock and no Alt/Win menu modifier, and never swallows injected input. Linux leaves the setting inert because grabbing one evdev key would require grabbing the whole device ([`swallowable_lock`, edges.rs:53](../../crates/hark-hotkey/src/edges.rs#L53), [`swallow`, edges.rs:134](../../crates/hark-hotkey/src/edges.rs#L134), [hotkey/lib.rs](../../crates/hark-hotkey/src/lib.rs)).
The desktop app uses `spawn_shared_listener` to share one native hook between dictation, the optional meeting toggle, and the optional paste-last-dictation shortcut — the Windows low-level hook, the Linux evdev loop, and the macOS CGEventTap alike. The pure `ShortcutTracker` coordinates all three trackers: dictation keeps its full edge stream (plus `PttEvent::Cancel` when a superset paste-last chord such as `LCtrl+LWin+V` engages mid-hold); meeting emits `MeetingToggle` once on physical `Down`; paste-last arms on `Down` and emits `ShortcutEvent::PasteLast` once every key of that chord is released so held modifiers never bleed into Hark's synthesized `Ctrl+V`. On Windows, when paste-last engages on a multi-key chord with a safe masking key (such as `LCtrl` in `LCtrl+LWin+V`), Hark suppresses the trigger key's down event only so Windows 11 Quick Settings (`Win+Ctrl+V`) does not steal focus before pasting. Injected events and repeats remain filtered; release recovery never creates a meeting toggle or surprise paste. The watchdog stays armed while any chord or pending paste-last release is active. Shortcut recording bypasses all trackers ([router and fixtures](../../crates/hark-hotkey/src/shortcuts.rs), [Windows hook](../../crates/hark-hotkey/src/hook_win.rs), [Linux hook](../../crates/hark-hotkey/src/hook_linux.rs), [macOS hook](../../crates/hark-hotkey/src/hook_mac.rs), [app ownership](../../crates/hark-app/src/pipeline.rs)).

Linux routes the same shared listener through its evdev loop, and macOS through CGEventTap ([platform dispatch](../../crates/hark-hotkey/src/lib.rs)).
Linux shared shortcuts replay buffered key edges against the remaining queued
transitions before consulting current physical state. This preserves a complete
press/release cycle that has already ended by dispatch time, while still checking
carried keys for missed releases. The release watchdog and device/VT recovery
remain active ([Linux dispatch](../../crates/hark-hotkey/src/hook_linux.rs),
[routing and regressions](../../crates/hark-hotkey/src/shortcuts.rs)).
<!-- END:AUTOGEN hark_06_audio_capture_hotkey -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_edges -->
## Chord Edge Detection

`ChordTracker` emits `Down` once when every configured member is held and `Up` when the first member is released. Duplicate downs, repeats, and stray releases do not create extra dictations ([edges.rs:1-12](../../crates/hark-hotkey/src/edges.rs#L1-L12), [`ChordTracker`, edges.rs:83](../../crates/hark-hotkey/src/edges.rs#L83)).

Two recovery signals cover hook interference:

- `UpMissed` is synthesized when periodic physical-state reconciliation finds the chord released even though no release callback arrived. The pipeline abandons an overlong unknown-release recording instead of injecting room audio.
- `Intercepted(key)` is emitted once when auto-repeat proves a key is held but the OS says it is up, evidence that another hook swallowed the press. The chord keeps working, while the UI surfaces an advisory warning ([`PttEvent`, edges.rs:22](../../crates/hark-hotkey/src/edges.rs#L22), [`check_intercepted`, edges.rs:309](../../crates/hark-hotkey/src/edges.rs#L309)).

Fresh hook evidence outranks a contradictory key-state read for 1.5 seconds, long enough to cover the slowest configured keyboard repeat delay without turning interception into false releases ([`HELD_EVIDENCE`, edges.rs:79](../../crates/hark-hotkey/src/edges.rs#L79)).
<!-- END:AUTOGEN hark_06_audio_capture_edges -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_meeting -->
## Meeting Capture

Meeting mode records two channels for the length of a call, beside push-to-talk's own microphone stream and ring, and is reachable from the tray and the Meetings page (see [Meetings](MEETINGS.md)). This section covers only the capture and encoding layer in `hark-audio`; the session logic that drives it lives in `hark-meeting` and `hark-pipeline::meeting`.

- **Them (system audio):** on Windows, per-process loopback captures one process tree's audio: the meeting app's tree for a detected meeting, or everything except Hark for a manual start. Windows converts that stream to 16 kHz mono i16 and delivers packets continuously, so it needs no resampling and no gap padding. It was measured deaf, though, to new Teams on whichever output it played to: -96.7 dBFS on a headset's communications endpoint and -96.3 dBFS when that endpoint was also the console default, while endpoint loopback of the same device heard the call at -5 and -15 dBFS (Microsoft documents process loopback as endpoint-independent, so this is empirical). For a call app seen playing, the coordinator therefore asks for `LoopbackTarget::Endpoint { id }` of the output it plays to: ordinary WASAPI endpoint loopback of that output device, still 16 kHz mono i16 with `AUTOCONVERTPCM`, which also carries any other app playing there ([loopback/mod.rs:35-47](../../crates/hark-audio/src/loopback/mod.rs#L35-L47), [loopback/win.rs:220-288](../../crates/hark-audio/src/loopback/win.rs#L220-L288)). Endpoint loopback sends no packets while nothing plays, so `loopback/gaps.rs` places each packet at its QPC timestamp and fills the silence before it, keeping a 300 ms idle margin behind the clock so a packet still in the buffer never lands on silence already placed; the packet that resumes after a gap is flagged discontinuous by WASAPI but is not counted as a loss, because nothing was lost ([gaps.rs:1-22](../../crates/hark-audio/src/loopback/gaps.rs#L1-L22), [loopback/win.rs:423-448](../../crates/hark-audio/src/loopback/win.rs#L423-L448)). The loopback runs on its own thread that owns its COM apartment, and macOS uses a Core Audio process-tap backend delivering the tap device's rate; Linux and macOS reject `Endpoint` as unsupported ([loopback/win.rs](../../crates/hark-audio/src/loopback/win.rs), [core_audio_mac.rs](../../crates/hark-audio/src/core_audio_mac.rs)).
- **Activation gotcha:** the activation parameters travel in a `VT_BLOB` `PROPVARIANT` that points at stack memory. windows-rs's `PROPVARIANT` `Drop` frees that blob and kills the process silently, so it is held in `ManuallyDrop` ([loopback/win.rs:305](../../crates/hark-audio/src/loopback/win.rs#L305)). The windows-rs 0.101 release notes say `PROPVARIANT` no longer clears itself on drop, but the published 0.101.0 crate still implements `Drop`; `ManuallyDrop` is correct either way.
- **`windows` and `windows-core` move together:** the completion handler is an `#[implement]` COM object, and that macro expands against the `windows-core` that `hark-audio` names directly, so it is pinned to the line its `windows` uses (0.101 since 0.70.7). A mismatched pair breaks only the Windows build (Hark#2, Hark#5); Dependabot's `windows-rs` group proposes the two in one PR ([hark-audio/Cargo.toml:70-75](../../crates/hark-audio/Cargo.toml#L70-L75), [dependabot.yml](../../.github/dependabot.yml)). windows-rs 0.101 also requires `#[implement]` types to be `Send + Sync`. The handler owns the `Event` its callback signals from an MTA worker thread; an event handle is valid on every thread and only `Drop` closes it, so `Event` is marked `Send + Sync` ([loopback/win.rs:127-133](../../crates/hark-audio/src/loopback/win.rs#L127-L133)).
- **Them on Linux:** one dedicated thread owns the whole `pipewire-rs` stack. A manual start captures the monitor of the default sink (Hark renders no audio, so that is everything but Hark; the sink's name comes from the `default.audio.sink` metadata, and a mid-meeting default change rebuilds the substream, counting one discontinuity). A detected app's meeting captures that process tree's PipeWire output stream nodes directly — a plain capture with `target.object` set to the stream node's serial taps exactly that stream — attaching nodes that appear mid-meeting and falling back to the whole default sink when the tree has no stream. PipeWire's audioconvert adapter delivers 16 kHz mono f32. The capture worker places each stream's packets on a shared monotonic timeline using buffer or graph timestamps and sums overlapping samples. Missing or stalled sources have a bounded 250 ms wait; adding a second stream does not double duration. The default-sink fallback is queued before startup failure is considered, and stopping capture flushes retained mixed audio before the recorder's last ring read ([Linux backend](../../crates/hark-audio/src/loopback/linux.rs), [mixer](../../crates/hark-audio/src/loopback/linux_mix.rs), [recorder](../../crates/hark-pipeline/src/meeting/recorder.rs)). The facade dispatches all three backends from one seam ([loopback/mod.rs](../../crates/hark-audio/src/loopback/mod.rs)).
- **Spool:** each channel appends to `<data_dir>/meetings/<id>/{me,them}.wav` (16 kHz mono i16). When an `AudioKey` is active (all production runs), the WAV stream is encrypted on disk with `hark-crypto`'s `HARKENC1` chunked AES-256-GCM format (`64 KiB` fixed-stride chunks, HKDF-SHA512 subkey per file, independent per-chunk AEAD authentication); header size fields are patched on close inside the encrypted stream (or plain WAV when keyless in tests). At startup, `recover_all` truncates any incomplete trailing encrypted chunk via `recover_encrypted_file` and patches the WAV header of any spool a crash left open, leaving anything not in the spool's exact format untouched ([spool.rs](../../crates/hark-audio/src/spool.rs), [hark-crypto/src/stream.rs](../../crates/hark-crypto/src/stream.rs), [encrypted_audio.rs](../../crates/hark-audio/tests/encrypted_audio.rs)).
- **Stereo reader:** `stereo::stereo_wav_reader` streams the two mono spools as one 16 kHz stereo WAV (L = me, R = them) without ever materializing the merged file, decrypting `HARKENC1` spools on the fly (and transparently reading legacy plaintext WAVs during migration) chunk by chunk, padding a missing or shorter channel with silence so the two channels stay time-aligned for the Deepgram multichannel final pass ([Transcription](TRANSCRIPTION.md#deepgram-and-gemini-live)). An hour of 16-bit stereo at 16 kHz is ~230 MB, too much to hold in memory for one upload ([stereo.rs](../../crates/hark-audio/src/stereo.rs)).
- **MP3 archive and export:** `mp3.rs` compresses a finished meeting's two WAV spools into one stereo 64 kbps `audio.mp3` (D9, encrypted with `HARKENC1` when an `AudioKey` is supplied), and separately renders a plaintext mono 40 kbps MP3 or 16 kHz WAV mixdown for the Share menu's user-facing audio export (D8). Both go through `mp3lame-encoder` (LAME, LGPL — see [Release and Packaging](../operations/RELEASE_AND_PACKAGING.md#signing-and-secrets)) and decode back with `symphonia` 0.6 (pure Rust) over `ChunkedDecryptReader` (which implements `Read + Seek`) to verify a compression before deleting the WAVs. Gapless trimming of the LAME encoder delay and padding is a decoder option in symphonia 0.6 (it was a demuxer option in 0.5), and the exact-frame-count tests pin it. The archive uses LAME `Mode::Stereo`, never `JointStereo`: joint stereo leaks about -96 dBFS between channels, which would corrupt a Me/Them re-run through Deepgram ([mp3.rs](../../crates/hark-audio/src/mp3.rs), [encrypted_audio.rs](../../crates/hark-audio/tests/encrypted_audio.rs)). The decode side, a saved MP3 read back as bounded left/right chunks (auto-detecting encrypted `HARKENC1` vs. legacy plaintext), is its own module ([mp3/decode.rs](../../crates/hark-audio/src/mp3/decode.rs)). `recover_meeting_dir` runs at startup before any of this is trusted: it removes an interrupted `audio.mp3.tmp`, discards a corrupt archive from an interrupted run while keeping the WAVs so compression can retry, and `migrate_meeting_dir` atomically encrypts any legacy plaintext `me.wav`, `them.wav`, or `audio.mp3` in place ([mp3.rs](../../crates/hark-audio/src/mp3.rs), [spool.rs](../../crates/hark-audio/src/spool.rs)). Standalone MP3 files use the final flush that encodes buffered ending audio, then require a LAME timing tag. Mono exports use 40 kbps because a 32 kbps frame cannot fit that tag at 16 kHz; this preserves exact decoded duration, including very short excerpts. Existing archives are not rewritten and previously omitted endings cannot be restored.
- Loopback, spool, stereo, and MP3 encode/decode are verified by hand on a real session with `cargo run -p hark-audio --example loopback_smoke` (`--include PID` for one process tree, `--endpoint NAME` on Windows for one output device), and `cargo run -p hark-meeting --example meeting_devices` prints, during a call, which app records from which microphone and plays to which output, the "Me" and "Them" paths Hark would choose for it, and the dBFS level each path hears (never samples); `cargo test` never opens an audio device but does exercise the pure spool/stereo/MP3 code against synthetic tones in a temp directory. On Linux the smoke runs unchanged (a private `PIPEWIRE_RUNTIME_DIR` stack with a null sink is enough; see `packaging/LINUX.md`).
Audio excerpts decode the saved archive or read the original spools, select exact 16 kHz PCM frames across chunk boundaries, and then write a mono WAV or re-encode mono MP3. Selection rejects empty/reversed/overflowing ranges and preserves an existing destination on failure. The returned frame count lets the matching text stop at the actual audio end, including MP3 trimming. The Gemini final-pass worker uses the same reader for independent track windows. `stereo_chunks` also exposes saved audio in chunks of at most 4096 frames per channel; archives with an incompatible sample rate or channel count are rejected ([selection and fixtures](../../crates/hark-audio/src/mp3/excerpt.rs), [decoder](../../crates/hark-audio/src/mp3/decode.rs), [`stereo_chunks`, mp3.rs:53](../../crates/hark-audio/src/mp3.rs#L53)).

When **Reduce speaker echo** is enabled for a meeting, `MeetingAec` runs Rust
`aec3 = 0.5.0` on its worker before microphone spool/chunking. It accepts paired
16 kHz mono render/microphone frames of exactly 160 samples, checks finite input
and output, and leaves the caller's output unchanged on an error. Render is
analyzed first. High-pass filtering is on; noise suppression, gain control, and
the extra post-filter are off. The graph is worker-owned and may allocate; it
must never run in the cpal callback ([wrapper and tests](../../crates/hark-audio/src/meeting_aec.rs)).

The pinned pipeline has 128 samples (8 ms) of processing latency, separate from
acoustic echo delay. The recorder removes the leading delayed output on startup
and reset, keeping a 128-sample original-microphone guard until corresponding
processed output arrives. This guard is separate from the 250 ms reference-pairing
wait. Stop or fallback writes the original guard before any pending microphone
audio, including the incomplete final frame. Track-close decisions are captured
once per drain so an error arriving during processing cannot bypass resampler
and AEC tail flushing ([wrapper and latency fixtures](../../crates/hark-audio/src/meeting_aec.rs),
[echo pairing](../../crates/hark-pipeline/src/meeting/echo.rs),
[recorder](../../crates/hark-pipeline/src/meeting/recorder.rs)).

See [Meetings](MEETINGS.md#reduce-speaker-echo) for the complete reset and bypass
policy. Them and dictation keep their existing audio paths. The setting defaults
off and applies next meeting.
Full and excerpt audio exports share an exclusively created temporary-file
guard. They sync and rename only the file owned by that export and remove it
on failure; unrelated `output.wav.tmp` or `output.mp3.tmp` files are preserved.
The internal archive recovery name `audio.mp3.tmp` remains separate
([export paths](../../crates/hark-audio/src/mp3.rs#L118),
[file ownership](../../crates/hark-audio/src/mp3/pending.rs)).

Both initial PipeWire discovery roundtrips have a one-second timeout and quit
on a core connection error. These guards are installed before each loop runs,
so a dead or silent server cannot strand startup before its later stream
watchdog is active ([Linux loopback](../../crates/hark-audio/src/loopback/linux.rs)).
<!-- END:AUTOGEN hark_06_audio_capture_meeting -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_notes -->
## Operational Notes

- Defaults are 300 ms pre-roll, 150 ms tail, 120-second maximum hold, 250 ms minimum speech, and a 0.01 absolute RMS threshold ([window.rs:16-25](../../crates/hark-audio/src/window.rs#L16-L25)).
- The loudness gate looks at the loudest 100 ms window, not whole-clip mean RMS. A second relative path accepts speech at least 4x above the clip's noise floor, with a dead-microphone floor, so quiet but distinct speech is not silently dropped ([window.rs:89-204](../../crates/hark-audio/src/window.rs#L89-L204)).
- Too-short and too-quiet clips make no provider request. The UI treats a tap as idle and a quiet clip as a microphone hint, not a red failure.
- Logs may include device labels, rates, channel counts, sample counts, loudness measurements, and discontinuity counts. `AudioClip` has a custom `Debug` implementation that never prints samples ([audio/lib.rs:49-81](../../crates/hark-audio/src/lib.rs#L49-L81)).
- Real-device behavior, Windows hook suppression, Linux evdev permissions, and stream recovery still require hardware/platform testing; pure ring, window, resampling, and edge semantics are unit-testable anywhere.
<!-- END:AUTOGEN hark_06_audio_capture_notes -->

---

## Echo-cancellation evidence and limits

The [standalone comparison](../../tools/meeting-aec-bakeoff/README.md) retains its
own workspace and lockfile for comparing Rust AEC3 and C++ WebRTC. Its historical
[results](../../tools/meeting-aec-bakeoff/RESULTS.md) cover synthetic attenuation,
near-source signal metrics, and processing time. Rust AEC3 was selected for the
optional production path; the C++ alternative remains confined to the experiment.

Production uses the existing first-delivery timeline estimate and the engine's
automatic delay estimation. It does not pair hardware timestamps or correct
device-clock drift. Bounded queues and discontinuity recovery protect the
recording path, but synthetic fixtures do not establish real-speaker
intelligibility or hour-long stability. Per-process loopback may also omit other
audible apps, leaving that audio without a cancellation reference.

## macOS native capture

CGEventTap provides keyboard and modifier transitions on a dedicated run loop, including shortcut recording and meeting toggles. Physical-state reconciliation recovers missing releases and disabled taps; synthetic injection is filtered. Mac labels use Command and Option while stored Win/Alt key tokens remain portable. Caps Lock is a toggle notification rather than a reliable held key and is rejected, along with keys absent from the native map.

Core Audio process taps capture meeting/system audio on macOS 14.2+. The native bridge imports the shared `hark_audio::loopback` handle, target and error types; the facade dispatches to the platform backend. Its `sample_rate()` carries the native stream rate into the meeting resampler; the shared 16 kHz processing, spooling and AEC paths remain unchanged. Real capture, device switching, silence alignment and permission denial require hardware smoke testing.

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `streaming_finalization_preserves_exact_lengths_and_ending_signal` ([hark-audio/src/resample.rs](../../crates/hark-audio/src/resample.rs)): the end of a dictation is not cut off.
- `losing_the_device_is_capture_stopping` ([hark-audio/src/capture_win.rs](../../crates/hark-audio/src/capture_win.rs)): an unplugged microphone is reported, not a silent freeze.
- `buffered_complete_dictation_survives_final_released_key_state` ([hark-hotkey/src/shortcuts.rs](../../crates/hark-hotkey/src/shortcuts.rs)): a quick press and release still counts on Linux.
