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
- [crates/hark-hotkey/src/hook_mac.rs:122-167](../../crates/hark-hotkey/src/hook_mac.rs#L122-L167)
- [crates/hark-hotkey/src/shortcuts.rs:92-277](../../crates/hark-hotkey/src/shortcuts.rs#L92-L277)
- [crates/hark-hotkey/src/known.rs:77-161](../../crates/hark-hotkey/src/known.rs#L77-L161)
- [crates/hark-hotkey/src/keycode.rs](../../crates/hark-hotkey/src/keycode.rs)

</details>

# Audio Capture and Push-to-Talk

> **Related Pages**: [Architecture](../core/ARCHITECTURE.md), [Configuration and Secrets](../core/CONFIGURATION.md), [Transcription](TRANSCRIPTION.md), [Meetings](MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_overview -->
## Overview

`hark-audio` captures device-rate mono samples into a lock-free ring. `hark-hotkey` reports press and release edges. After release, the worker checks the hold duration and loudness, resamples accepted audio to 16 kHz and normalizes the result ([ring.rs:26-44](../../crates/hark-audio/src/ring.rs#L26-L44), [edges.rs:250-304](../../crates/hark-hotkey/src/edges.rs#L250-L304), [lib.rs:109-187](../../crates/hark-audio/src/lib.rs#L109-L187)).

Gemini Live and OpenAI Live can read the same ring during the hold. The live reader leaves the samples available for release-time checks and batch fallback ([ring.rs:116-134](../../crates/hark-audio/src/ring.rs#L116-L134), [stream.rs:1-20](../../crates/hark-pipeline/src/stream.rs#L1-L20)).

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

The callback reserves each batch before reusing any slots, stores the sample bits in preallocated atomic cells, then publishes the completed batch. These operations require no allocation, lock or system call ([ring.rs:26-44](../../crates/hark-audio/src/ring.rs#L26-L44), [ring.rs:59-73](../../crates/hark-audio/src/ring.rs#L59-L73)).

For multichannel input Hark keeps channel 0. Averaging speech with a quiet reference channel on a laptop microphone array can cost about 6 dB and trip the silence gate ([ring.rs:86-105](../../crates/hark-audio/src/ring.rs#L86-L105), [capture_win.rs:378-399](../../crates/hark-audio/src/capture_win.rs#L378-L399)).

Each reader checks the requested end against `written` before copying and the start against `oldest_available()` afterward. That boundary excludes slots the producer has reserved for reuse. If a new batch overlaps the requested range, the reader can return `Overwritten` before the batch is published ([ring.rs:136-184](../../crates/hark-audio/src/ring.rs#L136-L184), [wrap regression](../../crates/hark-audio/src/ring.rs#L254-L285)).

The ring holds the maximum dictation, pre-roll, tail and at least one second of slack. Pre-roll stops at sample zero. On overrun, dictation clamps the start to the oldest available sample and retries once if the copy races another wrap. Meeting capture makes up to three attempts within the same window and pads any lost audio with silence to preserve timing ([window.rs:32-74](../../crates/hark-audio/src/window.rs#L32-L74), [lib.rs:145-157](../../crates/hark-audio/src/lib.rs#L145-L157), [recorder.rs:382-400](../../crates/hark-pipeline/src/meeting/recorder.rs#L382-L400), [recorder.rs:440-459](../../crates/hark-pipeline/src/meeting/recorder.rs#L440-L459)).

If a hold exceeds `max_hold_s`, Hark drops the live session and transcribes the most recent allowed window with pre-roll and tail. It checks the limit during the hold and again at release, before adding the tail. An expired live turn keeps the usual cloud-first order. Replaying the clip after expiration or failure uses the one retry ([window.rs:38-56](../../crates/hark-audio/src/window.rs#L38-L56), [stream.rs:79-103](../../crates/hark-pipeline/src/stream.rs#L79-L103), [hear.rs:78-80](../../crates/hark-pipeline/src/worker/hear.rs#L78-L80), [hear.rs:112-120](../../crates/hark-pipeline/src/worker/hear.rs#L112-L120)).

Windows and macOS loopback use `Producer::push_silence` to fill gaps in batches of up to 512 zero samples without allocating in the callback ([ring.rs:75-84](../../crates/hark-audio/src/ring.rs#L75-L84), [win.rs:393-419](../../crates/hark-audio/src/loopback/win.rs#L393-L419), [core_audio_mac.rs:63-94](../../crates/hark-audio/src/core_audio_mac.rs#L63-L94)).
<!-- END:AUTOGEN hark_06_audio_capture_ring -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_device -->
## Device Capture and Resampling

On Windows the microphone picker marks the **Windows communications default** by matching the device name for the `eCommunications` role. The system default used by cpal can differ, and individual calling apps can select their own microphone ([capture_win.rs:122-132](../../crates/hark-audio/src/capture_win.rs#L122-L132), [capture_win.rs:161-170](../../crates/hark-audio/src/capture_win.rs#L161-L170), [form.rs:207-217](../../crates/hark-app/src/ui/settings/form.rs#L207-L217)).

Capture selects the requested or default input and requires an `f32` configuration at the device's default rate. The callback writes channel 0 to the ring and updates an advisory level meter. The error callback counts an `Xrun` as a recovered discontinuity. All other stream errors set the fatal capture flag ([capture_win.rs:314-362](../../crates/hark-audio/src/capture_win.rs#L314-L362), [capture_win.rs:385-413](../../crates/hark-audio/src/capture_win.rs#L385-L413)).

`assemble_window` rejects a short hold before waiting for the tail. If samples stop arriving, it returns `StreamStalled` after the configured tail plus one second. The loudness gate runs on device-rate samples. Normalization runs on the resampled batch clip ([lib.rs:124-143](../../crates/hark-audio/src/lib.rs#L124-L143), [lib.rs:159-187](../../crates/hark-audio/src/lib.rs#L159-L187)).

| Path | Rate and timing |
|---|---|
| Finished clip | `resample_to_16k` calls the whole-clip converter. It uses the same FFT constructor as streaming and passes matching rates through unchanged ([resample.rs:48-95](../../crates/hark-audio/src/resample.rs#L48-L95), [resample.rs:129-155](../../crates/hark-audio/src/resample.rs#L129-L155)). |
| Live dictation | `StreamResampler::with_target` converts directly from the device rate to the provider's rate, 16 kHz for Gemini Live or 24 kHz for OpenAI Live ([stream.rs:8-12](../../crates/hark-pipeline/src/stream.rs#L8-L12), [stream.rs:137-148](../../crates/hark-pipeline/src/stream.rs#L137-L148)). |
| Stream ending | `drain` flushes the filter delay even after a complete input block, trims padding to the remaining output count and returns no samples on subsequent calls. Fixtures compare chunked and whole-clip output at both target rates ([resample.rs:202-238](../../crates/hark-audio/src/resample.rs#L202-L238), [resample.rs:317-352](../../crates/hark-audio/src/resample.rs#L317-L352)). |
<!-- END:AUTOGEN hark_06_audio_capture_device -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_hotkey -->
## Push-to-Talk Key Hooks

The desktop app uses one native listener for dictation, the optional meeting toggle, paste-last, the optional edit shortcut and, with hands-free dictation on, Esc. During shortcut recording, physical key edges go to Settings and bypass normal actions ([lib.rs:340-349](../../crates/hark-hotkey/src/lib.rs#L340-L349), [hook_win.rs:319-371](../../crates/hark-hotkey/src/hook_win.rs#L319-L371), [hook_linux.rs:595-620](../../crates/hark-hotkey/src/hook_linux.rs#L595-L620), [hook_mac.rs:70-95](../../crates/hark-hotkey/src/hook_mac.rs#L70-L95)).

Shared and standalone recorders both count hook and scanner events. Windows backs up the hook with a physical-state scan that reports releases before presses in each sample. Linux and macOS rely on native events. A scanner stops when its recording ends, the listener exits or the receiver disconnects ([lib.rs:117-159](../../crates/hark-hotkey/src/lib.rs#L117-L159), [lib.rs:240-265](../../crates/hark-hotkey/src/lib.rs#L240-L265), [lib.rs:374-387](../../crates/hark-hotkey/src/lib.rs#L374-L387), [hook_win.rs:406-423](../../crates/hark-hotkey/src/hook_win.rs#L406-L423), [capture.rs:59-97](../../crates/hark-hotkey/src/capture.rs#L59-L97)).

If a save or tray change replaces the listener mid-recording, Settings asks you to record again. It leaves the replacement listener's events alone ([lib.rs:280-294](../../crates/hark-hotkey/src/lib.rs#L280-L294), [capture.rs:81-89](../../crates/hark-app/src/ui/settings/capture.rs#L81-L89), [capture.rs:217-227](../../crates/hark-app/src/ui/settings/capture.rs#L217-L227)).

### Portable keys and native maps

The parser trims each token and looks up the canonical spelling in `ALL_KEYS` case-insensitively before trying aliases such as `LCommand` → `LWin`, `ROption` → `RAlt` and `Return` → `Enter`. Escape cancels recording. A parsed chord has one to four distinct keys. The recorder keeps the first largest set held **at the same time** and waits for every key to come up, including a fifth key. Holding Ctrl while tapping F1 and then F2 records Ctrl+F1 ([keycode.rs:725-757](../../crates/hark-hotkey/src/keycode.rs#L725-L757), [chord.rs:27-50](../../crates/hark-hotkey/src/edges/chord.rs#L27-L50), [capture.rs:240-278](../../crates/hark-hotkey/src/capture.rs#L240-L278), [capture.rs:315-355](../../crates/hark-hotkey/src/capture.rs#L315-L355)).

Windows and Linux build 256-entry reverse lookup tables at compile time from the same mappings used to check physical key state. The native event path looks up the incoming code by index ([hook_win.rs:66-86](../../crates/hark-hotkey/src/hook_win.rs#L66-L86), [hook_linux.rs:72-95](../../crates/hark-hotkey/src/hook_linux.rs#L72-L95)).

| Platform | Mapping and filtering |
|---|---|
| Windows | The low-level hook maps Win32 virtual keys and checks `LLKHF_INJECTED`. Round-trip tests cover every listed key ([hook_win.rs:301-356](../../crates/hark-hotkey/src/hook_win.rs#L301-L356), [hook_win.rs:583-590](../../crates/hark-hotkey/src/hook_win.rs#L583-L590)). |
| Linux | Main and keypad Enter share the `Enter` binding for both events and physical hold checks. Only `Oem8` lacks an evdev mapping. The listener skips `Hark*` devices to exclude its own virtual keyboard ([hook_linux.rs:643-659](../../crates/hark-hotkey/src/hook_linux.rs#L643-L659), [hook_linux.rs:1038-1069](../../crates/hark-hotkey/src/hook_linux.rs#L1038-L1069), [hook_linux.rs:250-261](../../crates/hark-hotkey/src/hook_linux.rs#L250-L261)). |
| macOS | The Quartz event tap handles key and modifier transitions, filters software events by source PID and uses the same native map as Settings to reject unsupported held keys such as Caps Lock ([hook_mac.rs:122-165](../../crates/hark-hotkey/src/hook_mac.rs#L122-L165), [chord.rs:128-146](../../crates/hark-hotkey/src/edges/chord.rs#L128-L146), [capture.rs:167-180](../../crates/hark-hotkey/src/capture.rs#L167-L180)). |

Settings merges left and right modifiers for shortcut warnings, checks exact matches before digit wildcards, then checks lock keys. Linux uses desktop-specific warnings and selected common app shortcuts. The default Paste Last chord gets no Windows Quick Settings warning on Linux ([known.rs:94-132](../../crates/hark-hotkey/src/known.rs#L94-L132), [known.rs:675-695](../../crates/hark-hotkey/src/known.rs#L675-L695), [hotkey.rs:287-297](../../crates/hark-app/src/ui/settings/hotkey.rs#L287-L297)).

### Routing and suppression

- Dictation follows press and release edges. Meetings toggle once on physical engagement. Paste Last waits for all its keys to come up. During dictation, only a chord containing **every** dictation key plus at least one more can take over. For example, `LCtrl+LWin+V` cancels a held `LCtrl+LWin` or prevents a simultaneous start. A new dictation or a fresh press of a released paste key cancels the older pending paste ([shortcuts.rs:120-130](../../crates/hark-hotkey/src/shortcuts.rs#L120-L130), [shortcuts.rs:176-275](../../crates/hark-hotkey/src/shortcuts.rs#L176-L275), [shortcuts.rs:687-734](../../crates/hark-hotkey/src/shortcuts.rs#L687-L734)).
- The edit shortcut records from the moment its last key goes down until **every** key of it is up, because Hark then presses the copy chord and a modifier still held would change it. Its keys reach the focused app like any others, so it may hold only modifiers and F-keys: a letter would replace the selected text and an arrow would drop it. An edit and a dictation never overlap. Whichever starts first finishes ([shortcuts.rs](../../crates/hark-hotkey/src/shortcuts.rs), [`edit_rejection`](../../crates/hark-hotkey/src/edges/chord.rs), [what an edit does](VOICE_CLEANUP.md#editing-selected-text)).
- On Linux and macOS, automatic Paste Last assignment skips combinations such as `F13+V` that could also type or paste in the focused app. Settings warns about explicit choices with that risk. Bare system paste remains reserved ([chord.rs:92-126](../../crates/hark-hotkey/src/edges/chord.rs#L92-L126), [chord.rs:158-189](../../crates/hark-hotkey/src/edges/chord.rs#L158-L189), [hotkey.rs:37-40](../../crates/hark-config/src/hotkey.rs#L37-L40), [hotkey.rs:283-287](../../crates/hark-app/src/ui/settings/hotkey.rs#L283-L287)).
- Linux uses queued transitions to reconstruct complete taps before consulting current key state. Both listener entry points disable lock suppression, so release recovery checks lock keys even with `swallow_lock_keys` enabled ([shortcuts.rs:278-304](../../crates/hark-hotkey/src/shortcuts.rs#L278-L304), [hook_linux.rs:353-389](../../crates/hark-hotkey/src/hook_linux.rs#L353-L389)).
- With Windows lock suppression enabled, pressing Caps Lock or Scroll Lock **last** can prevent a toggle during dictation. The chord needs at least two keys, exactly one suppressible lock and no Alt or Win. Num Lock still toggles. Suppressing the Paste Last trigger with Alt or Win requires another key to mask that modifier. Paste Last recognizes a lock key suppressed at dictation start. If Hark suppresses the paste trigger, repeats stay suppressed even when a modifier comes up first, until the trigger is released or the hold expires. A fresh Ctrl+V passes through ([edges.rs:47-125](../../crates/hark-hotkey/src/edges.rs#L47-L125), [shortcuts.rs:176-204](../../crates/hark-hotkey/src/shortcuts.rs#L176-L204), [shortcuts.rs:222-238](../../crates/hark-hotkey/src/shortcuts.rs#L222-L238), [shortcuts.rs:381-388](../../crates/hark-hotkey/src/shortcuts.rs#L381-L388), [shortcuts.rs:802-829](../../crates/hark-hotkey/src/shortcuts.rs#L802-L829)).
<!-- END:AUTOGEN hark_06_audio_capture_hotkey -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_edges -->
## Chord Edge Detection

`ChordTracker::on_event_verified` checks the other members against physical state before engagement. It emits `Down` once when all members are held and `Up` on the first release. Injected events, repeats and stray releases cannot start another hold ([edges.rs:250-304](../../crates/hark-hotkey/src/edges.rs#L250-L304)).

- `UpMissed` marks a release found by polling when no release callback arrived. The pipeline abandons an overlong hold with unknown release time. For a key the OS has never confirmed, recent key-down evidence takes precedence over a contradictory poll for 1.5 seconds ([edges.rs:25-31](../../crates/hark-hotkey/src/edges.rs#L25-L31), [edges.rs:129-135](../../crates/hark-hotkey/src/edges.rs#L129-L135), [edges.rs:329-370](../../crates/hark-hotkey/src/edges.rs#L329-L370)).
- `Intercepted(key)` warns once per member per tracker when auto-repeat shows that an unconfirmed key is held while the OS reports it up. Hark excludes suppressed members and duplicate modifier presses. A second Win press, for example, can follow a lost release on the lock screen ([edges.rs:415-444](../../crates/hark-hotkey/src/edges.rs#L415-L444)).

### Linux release recovery and hotplug

While a shortcut is held or a paste is pending, evdev uses a 250 ms poll timeout. The watchdog can report a missed dictation release or clear meeting and paste state without firing either action. Polling returns to the two-second idle timeout once all holds clear. A failed send to a disconnected receiver stops the listener ([hook_linux.rs:53-62](../../crates/hark-hotkey/src/hook_linux.rs#L53-L62), [hook_linux.rs:498-506](../../crates/hark-hotkey/src/hook_linux.rs#L498-L506), [hook_linux.rs:547-559](../../crates/hark-hotkey/src/hook_linux.rs#L547-L559), [hook_linux.rs:621-641](../../crates/hark-hotkey/src/hook_linux.rs#L621-L641), [shortcuts.rs:306-355](../../crates/hark-hotkey/src/shortcuts.rs#L306-L355)).

The listener removes disconnected or invalid descriptors and drops keyboards with permanent read errors before polling again. Every two seconds outside a hold, it lists the input nodes without reopening healthy devices. The [node cache](../../crates/hark-hotkey/src/evdev_nodes.rs) tracks replacements and retries failed opens. A rescan can open a replacement at the same `/dev/input/eventN` path while keeping healthy keyboards and their queued events ([hook_linux.rs:562-589](../../crates/hark-hotkey/src/hook_linux.rs#L562-L589), [hook_linux.rs:661-680](../../crates/hark-hotkey/src/hook_linux.rs#L661-L680)).
### Hands-free dictation

With `[hotkey] hands_free = true`, two quick taps of the dictation chord keep a recording going with the keys up. Settings calls it **Double-tap to talk hands-free**. Holding the chord works as before.

| Gesture | Result |
|---|---|
| Two taps, each under 300 ms and no more than 400 ms apart | The recording that began on the first press turns hands-free |
| One more tap | Stops and inserts the text when the keys come up |
| Esc, with no modifier held | Discards the recording. Nothing more is transcribed or pasted |
| A tap, then a hold | Ordinary push-to-talk |
| No stop | Hark stops and inserts a quarter second before `max_hold_s`, so the opening words stay inside the audio window |

- The input observer runs a pure state machine ahead of admission. It holds back the release of a tap for up to 400 ms, then delivers it at its original sample position. Only a press too short to be speech can wait. The worker sees one ordinary recording plus a notice that the keys are up ([hands_free.rs](../../crates/hark-pipeline/src/hands_free.rs), [input.rs](../../crates/hark-pipeline/src/input.rs)).
- The paste-last shortcut is ignored during a hands-free recording instead of cancelling it.
- Esc is never swallowed, so the focused app receives it too. The listener reports it only while the setting is on, and not at all while Settings is recording a shortcut. Esc cannot be part of a chord ([shortcuts.rs](../../crates/hark-hotkey/src/shortcuts.rs)).
- A live provider receives audio as it is spoken, so discarding a streamed recording stops the upload but cannot take back what was already sent.
<!-- END:AUTOGEN hark_06_audio_capture_edges -->

---

<!-- BEGIN:AUTOGEN hark_06_audio_capture_meeting -->
## Meeting Capture

The meeting recorder opens its own microphone (**Me**) and playback (**Them**) streams. Each available channel feeds a separate 16 kHz mono spool. The recorder can continue with either channel alone. See [Meetings](MEETINGS.md#overview) for the desktop storage requirement and call controls ([recorder.rs:190-254](../../crates/hark-pipeline/src/meeting/recorder.rs#L190-L254)).

### Playback capture

- **Windows** requests 16 kHz mono i16 from WASAPI for a process tree, everything outside a tree, or one output endpoint. If the call app is already playing, the coordinator can select its output even for an adopted manual call. Other apps playing there are audible too. Endpoint loopback uses QPC timestamps to fill gaps, leaving a 300 ms idle margin for buffered packets. Process loopback delivers continuous packets ([devices.rs:12-53](../../crates/hark-pipeline/src/meeting/coordinator/devices.rs#L12-L53), [win.rs:194-242](../../crates/hark-audio/src/loopback/win.rs#L194-L242), [gaps.rs:1-22](../../crates/hark-audio/src/loopback/gaps.rs#L1-L22)).
- **Linux** discovers PipeWire nodes and metadata in two passes with a one-second deadline each. When monitoring an output, each timer tick applies the latest default selection to a single monitor, drops removed sinks and falls back to the lowest available sink ID when metadata is absent ([linux.rs:294-323](../../crates/hark-audio/src/loopback/linux.rs#L294-L323), [linux_route.rs:66-72](../../crates/hark-audio/src/loopback/linux_route.rs#L66-L72), [linux_route.rs:85-127](../../crates/hark-audio/src/loopback/linux_route.rs#L85-L127)).
- **macOS 14.2+** supplies Core Audio process-tap samples at the native rate. The callback fills forward gaps up to two seconds with silence. A backward clock jump or larger gap sets the stream error flag ([core_audio_mac.rs:63-96](../../crates/hark-audio/src/core_audio_mac.rs#L63-L96), [core_audio_mac.rs:105-118](../../crates/hark-audio/src/core_audio_mac.rs#L105-L118), [recorder.rs:230-242](../../crates/hark-pipeline/src/meeting/recorder.rs#L230-L242)).

The Windows activation callback owns its event through `OwnedHandle`, keeping the handle valid even if activation completes after the wait times out. The `VT_BLOB` points to stack memory, so the enclosing `PROPVARIANT` uses `ManuallyDrop`. The COM implementation requires matching `windows` and `windows-core` versions ([win.rs:108-139](../../crates/hark-audio/src/loopback/win.rs#L108-L139), [win.rs:263-307](../../crates/hark-audio/src/loopback/win.rs#L263-L307), [Cargo.toml:60-78](../../crates/hark-audio/Cargo.toml#L60-L78)).

On macOS, process-tree lookup uses Core Audio alone. Meeting detection requests on-screen titles separately only when a recognized browser is using the microphone. The probe keeps matching browser identifiers. Without Screen Recording permission, titles may be unavailable ([core_audio_mac.rs:203-239](../../crates/hark-audio/src/core_audio_mac.rs#L203-L239), [core_audio_mac.rs:241-257](../../crates/hark-audio/src/core_audio_mac.rs#L241-L257), [core_audio_mac.m:234-275](../../crates/hark-audio/src/core_audio_mac.m#L234-L275), [mac.rs:22-70](../../crates/hark-meeting/src/probe/mac.rs#L22-L70)).

### PipeWire playback gaps and failures

- **During initial discovery**, a missing app stream can cause a fallback to the default output, which includes other apps. **Once the app stream has started**, Hark waits through gaps for the same process tree, checking the root PID and start time against `/proc` to reject PID reuse. It never widens capture to the sink during that gap ([linux_route.rs:17-38](../../crates/hark-audio/src/loopback/linux_route.rs#L17-L38), [linux_route.rs:74-83](../../crates/hark-audio/src/loopback/linux_route.rs#L74-L83), [linux_route.rs:101-141](../../crates/hark-audio/src/loopback/linux_route.rs#L101-L141)).
- The mixer sums overlapping streams on one timeline. With all taps paused or absent, silence advances the clock while leaving 4,000 frames (250 ms) for late packets. A paused replacement app stream can stay linked, but startup requires actual streaming ([linux_mix.rs:11-14](../../crates/hark-audio/src/loopback/linux_mix.rs#L11-L14), [linux_mix.rs:89-145](../../crates/hark-audio/src/loopback/linux_mix.rs#L89-L145), [linux.rs:539-559](../../crates/hark-audio/src/loopback/linux.rs#L539-L559)).
- The timer retires disconnected taps and retries wanted sources. Outside an app playback gap, five seconds without a linked tap ends recovery. Listeners unregister before their native streams or proxies are destroyed ([linux.rs:76-84](../../crates/hark-audio/src/loopback/linux.rs#L76-L84), [linux.rs:113-115](../../crates/hark-audio/src/loopback/linux.rs#L113-L115), [linux.rs:425-463](../../crates/hark-audio/src/loopback/linux.rs#L425-L463), [linux.rs:522-559](../../crates/hark-audio/src/loopback/linux.rs#L522-L559)).
- A core disconnect ends capture. During recording Hark flushes buffered audio before reporting track loss. The recorder joins loopback before its final read, drains closing resamplers and runs echo processing before writing and closing spools ([linux.rs:339-361](../../crates/hark-audio/src/loopback/linux.rs#L339-L361), [linux.rs:514-520](../../crates/hark-audio/src/loopback/linux.rs#L514-L520), [recorder.rs:285-331](../../crates/hark-pipeline/src/meeting/recorder.rs#L285-L331)).

### Encrypted spools and legacy WAV headers

`me.wav` and `them.wav` each contain a 44-byte WAV header followed by 16-bit mono PCM inside the desktop app's encrypted stream. The outer `HARKENC1` header is **48 bytes**. Its AES-256-GCM chunks hold 16 KiB of plaintext for spools and 64 KiB for archives, with a per-file key derived using HKDF-SHA512 ([spool.rs:18-48](../../crates/hark-audio/src/spool.rs#L18-L48), [stream.rs:1-19](../../crates/hark-crypto/src/stream.rs#L1-L19)).

| File | Close and recovery |
|---|---|
| Newly encrypted spool | The inner WAV header keeps its initial zero **data length**. Closing seals the encrypted stream and records its plaintext length. Readers subtract the 44-byte WAV header and divide by two for the sample count. An encrypted file requires its key ([spool.rs:117-128](../../crates/hark-audio/src/spool.rs#L117-L128), [spool.rs:186-205](../../crates/hark-audio/src/spool.rs#L186-L205), [spool.rs:249-278](../../crates/hark-audio/src/spool.rs#L249-L278)). |
| Interrupted encrypted spool | Recovery retains the authenticated prefix, including a complete final chunk if the length update was interrupted. An open stream with a torn tail can be sealed at its last good boundary. A failed read or a short recording whose only chunk cannot be authenticated leaves the file untouched for retry ([spool.rs:287-306](../../crates/hark-audio/src/spool.rs#L287-L306), [stream.rs:494-579](../../crates/hark-crypto/src/stream.rs#L494-L579), [io_failures.rs:97-161](../../crates/hark-crypto/src/stream/io_failures.rs#L97-L161)). |
| Plaintext WAV | The legacy writer patches the WAV size fields on close. Recovery first checks the header layout, then drops a trailing half-sample if needed and patches the sizes. Unrecognized layouts are left alone ([spool.rs:186-201](../../crates/hark-audio/src/spool.rs#L186-L201), [spool.rs:307-328](../../crates/hark-audio/src/spool.rs#L307-L328)). |

After an encrypted write failure, the writer rejects further appends, flushes and finalization. Dropping it cannot retry a failed close over the header. Spool operations, archive creation and legacy migration preserve OS I/O errors so callers can distinguish a disk failure from invalid audio. Tests block temporary file creation and check that the source survives byte for byte ([stream.rs:209-276](../../crates/hark-crypto/src/stream.rs#L209-L276), [stream.rs:301-307](../../crates/hark-crypto/src/stream.rs#L301-L307), [spool.rs:37-47](../../crates/hark-audio/src/spool.rs#L37-L47), [mp3.rs:382-394](../../crates/hark-audio/src/mp3.rs#L382-L394), [mp3.rs:582-591](../../crates/hark-audio/src/mp3.rs#L582-L591), [tests.rs:56-94](../../crates/hark-audio/src/mp3/tests.rs#L56-L94)).

### Stereo archive and interrupted cleanup

The stereo reader places Me on the left and Them on the right, padding a missing or shorter track with silence. It can stream a WAV of known length without building a merged file. The archive uses LAME stereo at 64 kbps to keep the channels separate. Hark writes and syncs `audio.mp3.tmp`, verifies the decoded length within one second of the longer spool, renames it to `audio.mp3`, then removes the WAVs. A resumed compression job leaves an existing archive alone ([stereo.rs:29-84](../../crates/hark-audio/src/stereo.rs#L29-L84), [mp3.rs:236-277](../../crates/hark-audio/src/mp3.rs#L236-L277), [mp3.rs:450-460](../../crates/hark-audio/src/mp3.rs#L450-L460), [mp3.rs:549-587](../../crates/hark-audio/src/mp3.rs#L549-L587)).

Startup removes an interrupted temporary archive and continues checking any published archive. Each remaining spool must be a regular file, readable end to end, with the expected mono format and whole samples. A nonzero WAV duration must match the payload. Archive cleanup requires a nonempty stereo decode. A mono export cannot stand in for the archive. Verification also rejects a short decode when gapless metadata declares a longer recording. Untagged legacy files use the actual decoded count ([decode.rs:155-170](../../crates/hark-audio/src/mp3/decode.rs#L155-L170), [mp3.rs:304-330](../../crates/hark-audio/src/mp3.rs#L304-L330), [mp3.rs:462-497](../../crates/hark-audio/src/mp3.rs#L462-L497), [decode.rs:195-215](../../crates/hark-audio/src/mp3/decode.rs#L195-L215)).

| Files beside `audio.mp3` | Recovery decision |
|---|---|
| One WAV | Its length is a lower bound. Remove it only if the verified archive is nonempty and at least that long. A longer archive may hold the only copy of the missing channel. If verification fails, retain both files ([mp3.rs:326-332](../../crates/hark-audio/src/mp3.rs#L326-L332), [tests.rs:275-319](../../crates/hark-audio/src/mp3/tests.rs#L275-L319), [tests.rs:338-387](../../crates/hark-audio/src/mp3/tests.rs#L338-L387)). |
| Both WAVs | A nonempty decode within one second of the longer spool permits WAV cleanup. An archive more than one second longer, an I/O failure or an unreadable source stops cleanup. A short, empty or invalid archive can be discarded only if the spools provide audio and the entire archive can be read, including authentication of encrypted chunks ([mp3.rs:334-362](../../crates/hark-audio/src/mp3.rs#L334-L362), [tests.rs:422-446](../../crates/hark-audio/src/mp3/tests.rs#L422-L446)). |
| No WAV | No source cleanup or duration comparison is needed ([mp3.rs:320-330](../../crates/hark-audio/src/mp3.rs#L320-L330)). |

Exports and Gemini use the WAV pair when both files exist. With a lone WAV beside an archive, `meeting_audio_with_key` selects the verified archive or returns no source if verification fails. A lone WAV by itself is usable. Deepgram opens the MP3 directly when present and checks it against any remaining spools. An archive alone streams without this extra comparison ([mp3.rs:73-85](../../crates/hark-audio/src/mp3.rs#L73-L85), [mp3.rs:129-150](../../crates/hark-audio/src/mp3.rs#L129-L150), [mp3.rs:423-448](../../crates/hark-audio/src/mp3.rs#L423-L448), [tests.rs:322-387](../../crates/hark-audio/src/mp3/tests.rs#L322-L387)).

Before encrypting legacy audio in a mixed directory, migration opens each encrypted sibling with the supplied key. A failed check stops the rewrite. See [Meeting recovery](MEETINGS.md#recovery-after-interruption) for the effect on retries and eviction ([mp3.rs:364-401](../../crates/hark-audio/src/mp3.rs#L364-L401), [tests.rs:390-419](../../crates/hark-audio/src/mp3/tests.rs#L390-L419)).

### Exports and echo reduction

Share exports mix to a plaintext mono WAV or 40 kbps MP3. That bitrate accommodates the LAME timing tag at 16 kHz. Excerpts select decoded samples, then report the frame count actually written. Both mono WAV exports write through a 64 KiB `BufWriter` and call `finalize()` to flush and surface write errors instead of issuing one write per sample. Full and excerpt exports create their own temporary files, sync before renaming and clean up only their own partials ([mp3.rs:43-52](../../crates/hark-audio/src/mp3.rs#L43-L52), [mp3.rs:152-212](../../crates/hark-audio/src/mp3.rs#L152-L212), [excerpt.rs:1-42](../../crates/hark-audio/src/mp3/excerpt.rs#L1-L42), [pending.rs:8-42](../../crates/hark-audio/src/mp3/pending.rs#L8-L42), [wav_export_io.rs](../../crates/hark-audio/tests/wav_export_io.rs)).

[Reduce speaker echo](MEETINGS.md#reduce-speaker-echo) runs on the meeting worker before microphone spooling and chunking. AEC3 receives 160-sample render and microphone frames in that order. Missing or nonfinite output leaves the caller's buffer unchanged. The recorder compensates for the 128-sample filter delay and keeps original microphone samples for the tail or a processing failure ([meeting_aec.rs:68-133](../../crates/hark-audio/src/meeting_aec.rs#L68-L133), [echo.rs:133-191](../../crates/hark-pipeline/src/meeting/echo.rs#L133-L191), [recorder.rs:308-324](../../crates/hark-pipeline/src/meeting/recorder.rs#L308-L324)).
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
