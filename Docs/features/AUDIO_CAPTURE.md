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
- [crates/hark-crypto/src/stream.rs:1-19](../../crates/hark-crypto/src/stream.rs#L1-L19)
- [crates/hark-audio/src/stereo.rs](../../crates/hark-audio/src/stereo.rs)
- [crates/hark-audio/src/mp3.rs](../../crates/hark-audio/src/mp3.rs)
- [crates/hark-audio/src/mp3/decode.rs](../../crates/hark-audio/src/mp3/decode.rs)
- [crates/hark-audio/src/mp3/tests.rs:217-464](../../crates/hark-audio/src/mp3/tests.rs#L217-L464)
- [crates/hark-audio/tests/encrypted_audio.rs](../../crates/hark-audio/tests/encrypted_audio.rs)
- [crates/hark-hotkey/src/lib.rs](../../crates/hark-hotkey/src/lib.rs)
- [crates/hark-hotkey/src/edges.rs](../../crates/hark-hotkey/src/edges.rs)
- [crates/hark-hotkey/src/edges/chord.rs](../../crates/hark-hotkey/src/edges/chord.rs)
- [crates/hark-hotkey/src/capture.rs](../../crates/hark-hotkey/src/capture.rs)
- [crates/hark-hotkey/src/hook_win.rs](../../crates/hark-hotkey/src/hook_win.rs)
- [crates/hark-hotkey/src/hook_linux.rs](../../crates/hark-hotkey/src/hook_linux.rs)
- [crates/hark-hotkey/src/hook_mac.rs:106-148](../../crates/hark-hotkey/src/hook_mac.rs#L106-L148)
- [crates/hark-hotkey/src/shortcuts.rs:35-165](../../crates/hark-hotkey/src/shortcuts.rs#L35-L165)
- [crates/hark-hotkey/src/known.rs:77-161](../../crates/hark-hotkey/src/known.rs#L77-L161)
- [crates/hark-hotkey/src/evdev_nodes.rs](../../crates/hark-hotkey/src/evdev_nodes.rs)
- [crates/hark-hotkey/src/keycode.rs](../../crates/hark-hotkey/src/keycode.rs)

</details>

# Audio Capture and Push-to-Talk

> **Related Pages**: [Architecture](../core/ARCHITECTURE.md), [Configuration and Secrets](../core/CONFIGURATION.md), [Transcription](TRANSCRIPTION.md), [Meetings](MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_overview -->
## Overview

`hark-audio` captures device-rate mono samples into a lock-free ring. `hark-hotkey` reports press and release edges. After release, the worker checks the hold duration and loudness, resamples accepted audio to 16 kHz and normalizes the result ([ring.rs:28-64](../../crates/hark-audio/src/ring.rs#L28-L64), [edges.rs:241-295](../../crates/hark-hotkey/src/edges.rs#L241-L295), [lib.rs:109-187](../../crates/hark-audio/src/lib.rs#L109-L187)).

Gemini Live and OpenAI Live can read the same ring during the hold. The live reader leaves the samples available for release-time checks and batch fallback ([ring.rs:107-139](../../crates/hark-audio/src/ring.rs#L107-L139), [stream.rs:1-20](../../crates/hark-pipeline/src/stream.rs#L1-L20)).

Meeting archiving and audio export use the default `mp3` feature. Dictation-only consumers can disable default features to omit LAME and Symphonia ([Cargo.toml:9-15](../../crates/hark-audio/Cargo.toml#L9-L15)).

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
    Gate --> Clip["Normalized mono clip"]
```
<!-- END:AUTOGEN hark_06_audio_capture_overview -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_ring -->
## Ring Buffer and Pre-roll

The ring allocates all storage up front as atomic `f32` bit patterns plus an absolute sample counter. The callback performs no allocation, locking, or syscall: it writes samples and publishes the new counter once ([ring.rs:1-12](../../crates/hark-audio/src/ring.rs#L1-L12), [ring.rs:34-64](../../crates/hark-audio/src/ring.rs#L34-L64)).

Multi-channel devices contribute channel 0 rather than an average. Laptop microphone arrays often expose a quiet reference channel; averaging it with speech costs about 6 dB and can turn valid audio into a false silence gate ([ring.rs:77-104](../../crates/hark-audio/src/ring.rs#L77-L104), [capture_win.rs:369-388](../../crates/hark-audio/src/capture_win.rs#L369-L388)).

`Consumer::read_range` uses absolute indexes and rejects ranges that are not yet produced, already overwritten, or overwritten during the copy. Independent readers are safe because neither owns cursor state and each verifies the producer counter ([ring.rs:107-180](../../crates/hark-audio/src/ring.rs#L107-L180)).

The ring has room for the maximum hold, pre-roll, tail and at least one second of slack. A press near startup clamps pre-roll at zero. An overlong hold keeps the most recent allowed audio. If capture wraps during assembly, the worker retries the read once from the oldest available sample ([window.rs:32-74](../../crates/hark-audio/src/window.rs#L32-L74), [lib.rs:145-157](../../crates/hark-audio/src/lib.rs#L145-L157)).

Windows and macOS loopback use `Producer::push_silence` to fill gaps in batches of up to 512 zero samples without allocating in the callback ([ring.rs:66-75](../../crates/hark-audio/src/ring.rs#L66-L75), [win.rs:393-419](../../crates/hark-audio/src/loopback/win.rs#L393-L419), [core_audio_mac.rs:63-94](../../crates/hark-audio/src/core_audio_mac.rs#L63-L94)).
<!-- END:AUTOGEN hark_06_audio_capture_ring -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_device -->
## Device Capture and Resampling

Capture selects the requested or default input and requires an `f32` configuration at the device's default rate. The callback writes channel 0 to the ring and updates an advisory level meter. The error callback counts an `Xrun` as a recovered discontinuity. All other stream errors set the fatal capture flag ([capture_win.rs:314-362](../../crates/hark-audio/src/capture_win.rs#L314-L362), [capture_win.rs:385-413](../../crates/hark-audio/src/capture_win.rs#L385-L413)).

`assemble_window` rejects a short hold before waiting for the tail. If samples stop arriving, it returns `StreamStalled` after the configured tail plus one second. The loudness gate runs on device-rate samples. Normalization runs on the resampled batch clip ([lib.rs:124-143](../../crates/hark-audio/src/lib.rs#L124-L143), [lib.rs:159-187](../../crates/hark-audio/src/lib.rs#L159-L187)).

| Path | Rate and timing |
|---|---|
| Finished clip | `resample_to_16k` calls the whole-clip converter. It uses the same FFT constructor as streaming and passes matching rates through unchanged ([resample.rs:48-95](../../crates/hark-audio/src/resample.rs#L48-L95), [resample.rs:129-155](../../crates/hark-audio/src/resample.rs#L129-L155)). |
| Live dictation | `StreamResampler::with_target` converts directly from the device rate to the provider's rate, 16 kHz for Gemini Live or 24 kHz for OpenAI Live ([stream.rs:8-12](../../crates/hark-pipeline/src/stream.rs#L8-L12), [stream.rs:96-110](../../crates/hark-pipeline/src/stream.rs#L96-L110)). |
| Stream ending | `drain` flushes the filter delay even after a complete input block, trims padding to the remaining output count and returns no samples on subsequent calls. Fixtures compare chunked and whole-clip output at both target rates ([resample.rs:202-238](../../crates/hark-audio/src/resample.rs#L202-L238), [resample.rs:317-352](../../crates/hark-audio/src/resample.rs#L317-L352)). |
<!-- END:AUTOGEN hark_06_audio_capture_device -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_hotkey -->
## Push-to-Talk Key Hooks

The desktop app uses one native listener for dictation, the optional meeting toggle and paste-last. Windows and Linux allocate a boxed `ShortcutTracker` before listening. Recording a shortcut in Settings routes physical key edges to the recorder and bypasses normal actions ([lib.rs:293-330](../../crates/hark-hotkey/src/lib.rs#L293-L330), [hook_win.rs:427-456](../../crates/hark-hotkey/src/hook_win.rs#L427-L456), [hook_linux.rs:410-426](../../crates/hark-hotkey/src/hook_linux.rs#L410-L426), [hook_win.rs:313-347](../../crates/hark-hotkey/src/hook_win.rs#L313-L347)).

### Portable keys and native maps

The parser trims each token and looks up the canonical spelling in `ALL_KEYS` case-insensitively before trying aliases such as `LCommand` → `LWin`, `ROption` → `RAlt` and `Return` → `Enter`. Escape cancels recording. A parsed chord has one to four distinct keys. The recorder remembers up to four but waits for **every** pressed key to be released, including a fifth key ([keycode.rs:725-757](../../crates/hark-hotkey/src/keycode.rs#L725-L757), [chord.rs:27-50](../../crates/hark-hotkey/src/edges/chord.rs#L27-L50), [capture.rs:198-238](../../crates/hark-hotkey/src/capture.rs#L198-L238)).

Windows and Linux build 256-entry reverse lookup tables at compile time from the same mappings used to check physical key state. The native event path looks up the incoming code by index ([hook_win.rs:66-86](../../crates/hark-hotkey/src/hook_win.rs#L66-L86), [hook_linux.rs:65-92](../../crates/hark-hotkey/src/hook_linux.rs#L65-L92)).

| Platform | Mapping and filtering |
|---|---|
| Windows | The low-level hook maps Win32 virtual keys and checks `LLKHF_INJECTED`. Round-trip tests cover every listed key ([hook_win.rs:298-333](../../crates/hark-hotkey/src/hook_win.rs#L298-L333), [hook_win.rs:575-582](../../crates/hark-hotkey/src/hook_win.rs#L575-L582)). |
| Linux | Both evdev Enter codes map to `Enter`. Only `Oem8` has no counterpart. Hark warns about unmappable bindings and skips devices named `Hark*` to avoid observing its own virtual keyboard ([hook_linux.rs:807-839](../../crates/hark-hotkey/src/hook_linux.rs#L807-L839), [hook_linux.rs:392-409](../../crates/hark-hotkey/src/hook_linux.rs#L392-L409), [hook_linux.rs:252-260](../../crates/hark-hotkey/src/hook_linux.rs#L252-L260)). |
| macOS | The Quartz event tap handles key and modifier transitions, filters software events by source PID and rejects unsupported held keys such as Caps Lock ([hook_mac.rs:106-148](../../crates/hark-hotkey/src/hook_mac.rs#L106-L148)). |

Settings checks for known system and app shortcuts separately. The warning lookup merges left and right modifiers, tries exact matches before digit wildcards and then checks lock-key side effects ([known.rs:77-132](../../crates/hark-hotkey/src/known.rs#L77-L132)).

### Routing and suppression

- Dictation follows the press and release edges. Meeting toggles once on physical engagement. Paste-last arms on engagement and fires after all its keys are released. Completing a paste-last chord such as `LCtrl+LWin+V` cancels an existing `LCtrl+LWin` hold or suppresses a simultaneous dictation start ([shortcuts.rs:58-113](../../crates/hark-hotkey/src/shortcuts.rs#L58-L113)).
- Linux reconstructs held state from queued transitions before polling the keyboard. A complete tap can therefore survive a dispatch delay. Watchdog recovery cannot create a meeting toggle or a paste. Every two seconds, and never while a chord is held, the loop lists `/dev/input` and opens only nodes that are new or changed, because closing an evdev node stalls the thread that reads the keys ([shortcuts.rs:115-165](../../crates/hark-hotkey/src/shortcuts.rs#L115-L165), [node tracking](../../crates/hark-hotkey/src/evdev_nodes.rs)).
- Windows may suppress a physical key-down only while the relevant chord is engaged. Optional lock suppression requires a multi-key chord with exactly one suppressible lock and no Alt or Win modifier. Paste-last can suppress its trigger when another key masks any Alt or Win modifier. Linux leaves suppression disabled because it would require grabbing the device ([edges.rs:47-123](../../crates/hark-hotkey/src/edges.rs#L47-L123), [edges.rs:190-211](../../crates/hark-hotkey/src/edges.rs#L190-L211), [hook_linux.rs:392-397](../../crates/hark-hotkey/src/hook_linux.rs#L392-L397)).
<!-- END:AUTOGEN hark_06_audio_capture_hotkey -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_edges -->
## Chord Edge Detection

`ChordTracker::on_event_verified` checks the other members against physical state before engagement. It emits `Down` once when all members are held and `Up` on the first release. Injected events, repeats and stray releases cannot start another hold ([edges.rs:241-295](../../crates/hark-hotkey/src/edges.rs#L241-L295)).

- `UpMissed` marks a release found by polling when no release callback arrived. The pipeline abandons an overlong hold with unknown release time. Recent key-down evidence takes precedence over a contradictory poll for 1.5 seconds ([edges.rs:25-31](../../crates/hark-hotkey/src/edges.rs#L25-L31), [edges.rs:129-135](../../crates/hark-hotkey/src/edges.rs#L129-L135), [edges.rs:323-363](../../crates/hark-hotkey/src/edges.rs#L323-L363)).
- `Intercepted(key)` warns once per member per tracker when auto-repeat shows that an unconfirmed key is held while the OS reports it up. A key Hark suppressed is exempt ([edges.rs:37-44](../../crates/hark-hotkey/src/edges.rs#L37-L44), [edges.rs:412-430](../../crates/hark-hotkey/src/edges.rs#L412-L430)).
<!-- END:AUTOGEN hark_06_audio_capture_edges -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_meeting -->
## Meeting Capture

The meeting recorder opens its own microphone (**Me**) and playback (**Them**) streams. Each available channel feeds a separate 16 kHz mono spool. The recorder can continue with either channel alone. See [Meetings](MEETINGS.md#overview) for the desktop storage requirement and call controls ([recorder.rs:161-224](../../crates/hark-pipeline/src/meeting/recorder.rs#L161-L224)).

### Playback capture

- **Windows** requests 16 kHz mono i16 from WASAPI for a process tree, everything outside a tree, or one output endpoint. If the call app is already playing, the coordinator can select its output even for an adopted manual call. Other apps playing there are audible too. Endpoint loopback uses QPC timestamps to fill gaps, leaving a 300 ms idle margin for buffered packets. Process loopback delivers continuous packets ([devices.rs:12-53](../../crates/hark-pipeline/src/meeting/coordinator/devices.rs#L12-L53), [win.rs:194-242](../../crates/hark-audio/src/loopback/win.rs#L194-L242), [gaps.rs:1-22](../../crates/hark-audio/src/loopback/gaps.rs#L1-L22)).
- **Linux** monitors the default PipeWire sink or attaches to output nodes in the meeting app's process tree. If initial discovery finds no app stream, Hark can fall back to the sink monitor. When default-sink metadata is missing it uses the lowest available sink ID. Two discovery passes have one-second deadlines and exit on core errors ([linux.rs:14-31](../../crates/hark-audio/src/loopback/linux.rs#L14-L31), [linux.rs:538-566](../../crates/hark-audio/src/loopback/linux.rs#L538-L566), [linux.rs:399-406](../../crates/hark-audio/src/loopback/linux.rs#L399-L406), [linux.rs:445-500](../../crates/hark-audio/src/loopback/linux.rs#L445-L500)).
- **macOS 14.2+** supplies Core Audio process-tap samples at the native rate. The callback fills forward gaps up to two seconds with silence. A backward clock jump or larger gap sets the stream error flag ([core_audio_mac.rs:63-96](../../crates/hark-audio/src/core_audio_mac.rs#L63-L96), [core_audio_mac.rs:105-118](../../crates/hark-audio/src/core_audio_mac.rs#L105-L118), [recorder.rs:196-210](../../crates/hark-pipeline/src/meeting/recorder.rs#L196-L210)).

The Windows activation callback owns its event through `OwnedHandle`, keeping the handle valid even if activation completes after the wait times out. The `VT_BLOB` points to stack memory, so the enclosing `PROPVARIANT` uses `ManuallyDrop`. The COM implementation requires matching `windows` and `windows-core` versions ([win.rs:108-139](../../crates/hark-audio/src/loopback/win.rs#L108-L139), [win.rs:263-307](../../crates/hark-audio/src/loopback/win.rs#L263-L307), [Cargo.toml:60-78](../../crates/hark-audio/Cargo.toml#L60-L78)).

The PipeWire mixer sums overlapping streams on one timeline and bounds its wait for missing audio to 4,000 frames (250 ms). At stop the recorder flushes loopback before the last ring read. Each drain decides once which tracks are closing, then flushes their resampler tails before echo processing and spool closure ([linux_mix.rs:11-14](../../crates/hark-audio/src/loopback/linux_mix.rs#L11-L14), [linux_mix.rs:75-143](../../crates/hark-audio/src/loopback/linux_mix.rs#L75-L143), [recorder.rs:256-295](../../crates/hark-pipeline/src/meeting/recorder.rs#L256-L295)).

### Encrypted spools and legacy WAV headers

`me.wav` and `them.wav` each contain a 44-byte WAV header followed by 16-bit mono PCM inside the desktop app's encrypted stream. The outer `HARKENC1` header is **48 bytes**. Its AES-256-GCM chunks hold 16 KiB of plaintext for spools and 64 KiB for archives, with a per-file key derived using HKDF-SHA512 ([spool.rs:18-48](../../crates/hark-audio/src/spool.rs#L18-L48), [stream.rs:1-19](../../crates/hark-crypto/src/stream.rs#L1-L19)).

| File | Close and recovery |
|---|---|
| Newly encrypted spool | The inner WAV header keeps its initial zero **data length**. Closing seals the encrypted stream and records its plaintext length. Readers subtract the 44-byte WAV header and divide by two for the sample count. An encrypted file requires its key ([spool.rs:103-115](../../crates/hark-audio/src/spool.rs#L103-L115), [spool.rs:179-195](../../crates/hark-audio/src/spool.rs#L179-L195), [spool.rs:239-269](../../crates/hark-audio/src/spool.rs#L239-L269)). |
| Interrupted encrypted spool | Recovery keeps the contiguous authenticated full chunks, truncates the tail and seals the container. It leaves a cleanly closed file unchanged ([spool.rs:277-297](../../crates/hark-audio/src/spool.rs#L277-L297), [stream.rs:454-528](../../crates/hark-crypto/src/stream.rs#L454-L528)). |
| Plaintext WAV | The legacy writer patches the WAV size fields on close. Recovery first checks the header layout, then drops a trailing half-sample if needed and patches the sizes. Unrecognized layouts are left alone ([spool.rs:179-187](../../crates/hark-audio/src/spool.rs#L179-L187), [spool.rs:298-318](../../crates/hark-audio/src/spool.rs#L298-L318)). |

### Stereo archive and interrupted cleanup

The stereo reader places Me on the left and Them on the right, padding a missing or shorter track with silence. It can stream a WAV of known length without building a merged file. The archive uses LAME stereo at 64 kbps to keep the channels separate. Hark writes and syncs `audio.mp3.tmp`, verifies the decoded length within one second of the longer spool, renames it to `audio.mp3`, then removes the WAVs. A resumed compression job leaves an existing archive alone ([stereo.rs:29-84](../../crates/hark-audio/src/stereo.rs#L29-L84), [mp3.rs:236-277](../../crates/hark-audio/src/mp3.rs#L236-L277), [mp3.rs:450-460](../../crates/hark-audio/src/mp3.rs#L450-L460), [mp3.rs:549-587](../../crates/hark-audio/src/mp3.rs#L549-L587)).

Startup removes an interrupted temporary archive and continues checking any published archive. Each remaining spool must be a regular file, readable end to end, with the expected mono format and whole samples. A nonzero WAV duration must match the payload. Archive cleanup requires a nonempty stereo decode. A mono export cannot stand in for the archive. Verification also rejects a short decode when gapless metadata declares a longer recording. Untagged legacy files use the actual decoded count ([decode.rs:155-170](../../crates/hark-audio/src/mp3/decode.rs#L155-L170), [mp3.rs:304-330](../../crates/hark-audio/src/mp3.rs#L304-L330), [mp3.rs:462-497](../../crates/hark-audio/src/mp3.rs#L462-L497), [decode.rs:195-215](../../crates/hark-audio/src/mp3/decode.rs#L195-L215)).

| Files beside `audio.mp3` | Recovery decision |
|---|---|
| One WAV | Its length is a lower bound. Remove it only if the verified archive is nonempty and at least that long. A longer archive may hold the only copy of the missing channel. If verification fails, retain both files ([mp3.rs:326-332](../../crates/hark-audio/src/mp3.rs#L326-L332), [tests.rs:235-279](../../crates/hark-audio/src/mp3/tests.rs#L235-L279), [tests.rs:298-347](../../crates/hark-audio/src/mp3/tests.rs#L298-L347)). |
| Both WAVs | A nonempty decode within one second of the longer spool permits WAV cleanup. An archive more than one second longer, an I/O failure or an unreadable source stops cleanup. A short, empty or invalid archive can be discarded only if the spools provide audio and the entire archive can be read, including authentication of encrypted chunks ([mp3.rs:334-362](../../crates/hark-audio/src/mp3.rs#L334-L362), [tests.rs:382-406](../../crates/hark-audio/src/mp3/tests.rs#L382-L406)). |
| No WAV | No source cleanup or duration comparison is needed ([mp3.rs:320-330](../../crates/hark-audio/src/mp3.rs#L320-L330)). |

Exports and Gemini use the WAV pair when both files exist. With a lone WAV beside an archive, `meeting_audio_with_key` selects the verified archive or returns no source if verification fails. A lone WAV by itself is usable. Deepgram opens the MP3 directly when present and checks it against any remaining spools. An archive alone streams without this extra comparison ([mp3.rs:73-85](../../crates/hark-audio/src/mp3.rs#L73-L85), [mp3.rs:129-150](../../crates/hark-audio/src/mp3.rs#L129-L150), [mp3.rs:423-448](../../crates/hark-audio/src/mp3.rs#L423-L448), [tests.rs:282-347](../../crates/hark-audio/src/mp3/tests.rs#L282-L347)).

Before encrypting legacy audio in a mixed directory, migration opens each encrypted sibling with the supplied key. A failed check stops the rewrite. See [Meeting recovery](MEETINGS.md#recovery-after-interruption) for the effect on retries and eviction ([mp3.rs:364-401](../../crates/hark-audio/src/mp3.rs#L364-L401), [tests.rs:350-379](../../crates/hark-audio/src/mp3/tests.rs#L350-L379)).

### Exports and echo reduction

Share exports mix to a plaintext mono WAV or 40 kbps MP3. That bitrate accommodates the LAME timing tag at 16 kHz. Excerpts select decoded samples, then report the frame count actually written. Both mono WAV exports write through a 64 KiB `BufWriter` and call `finalize()` to flush and surface write errors instead of issuing one write per sample. Full and excerpt exports create their own temporary files, sync before renaming and clean up only their own partials ([mp3.rs:43-52](../../crates/hark-audio/src/mp3.rs#L43-L52), [mp3.rs:152-212](../../crates/hark-audio/src/mp3.rs#L152-L212), [excerpt.rs:1-42](../../crates/hark-audio/src/mp3/excerpt.rs#L1-L42), [pending.rs:8-42](../../crates/hark-audio/src/mp3/pending.rs#L8-L42), [wav_export_io.rs](../../crates/hark-audio/tests/wav_export_io.rs)).

[Reduce speaker echo](MEETINGS.md#reduce-speaker-echo) runs on the meeting worker before microphone spooling and chunking. AEC3 receives 160-sample render and microphone frames in that order. Missing or nonfinite output leaves the caller's buffer unchanged. The recorder compensates for the 128-sample filter delay and keeps original microphone samples for the tail or a processing failure ([meeting_aec.rs:68-133](../../crates/hark-audio/src/meeting_aec.rs#L68-L133), [echo.rs:133-191](../../crates/hark-pipeline/src/meeting/echo.rs#L133-L191), [recorder.rs:269-295](../../crates/hark-pipeline/src/meeting/recorder.rs#L269-L295)).
<!-- END:AUTOGEN hark_06_audio_capture_meeting -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_notes -->
## Operational Notes

- Defaults are 300 ms pre-roll, 150 ms tail, 120-second maximum hold, 250 ms minimum speech, and a 0.01 absolute RMS threshold ([window.rs:16-25](../../crates/hark-audio/src/window.rs#L16-L25)).
- The loudness gate looks at the loudest 100 ms window, not whole-clip mean RMS. A second relative path accepts speech at least 4x above the clip's noise floor, with a dead-microphone floor, so quiet but distinct speech is not silently dropped ([window.rs:89-204](../../crates/hark-audio/src/window.rs#L89-L204)).
- A short or quiet clip skips the batch request. A live session may already have streamed audio during the hold ([lib.rs:109-127](../../crates/hark-audio/src/lib.rs#L109-L127), [lib.rs:159-174](../../crates/hark-audio/src/lib.rs#L159-L174), [stream.rs:1-12](../../crates/hark-pipeline/src/stream.rs#L1-L12)).
- Logs may include device labels, rates, channel counts, sample counts, loudness measurements, and discontinuity counts. `AudioClip` has a custom `Debug` implementation that never prints samples ([lib.rs:80-90](../../crates/hark-audio/src/lib.rs#L80-L90)).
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
