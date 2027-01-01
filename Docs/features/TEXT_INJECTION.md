<!-- PAGE_ID: hark_10_text_injection -->
<details>
<summary>Relevant source files</summary>

- [crates/hark-inject/src/lib.rs:22-88](../../crates/hark-inject/src/lib.rs#L22-L88)
- [crates/hark-inject/src/clipboard.rs:18-265](../../crates/hark-inject/src/clipboard.rs#L18-L265)
- [crates/hark-inject/src/clipboard_arboard.rs:54-149](../../crates/hark-inject/src/clipboard_arboard.rs#L54-L149)
- [crates/hark-inject/src/clipboard_arboard/offer.rs:1-180](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L1-L180)
- [crates/hark-inject/src/clipboard_win.rs:289-424](../../crates/hark-inject/src/clipboard_win.rs#L289-L424)
- [crates/hark-inject/src/clipboard_mac.rs:58-177](../../crates/hark-inject/src/clipboard_mac.rs#L58-L177)
- [crates/hark-inject/src/keys.rs:26-98](../../crates/hark-inject/src/keys.rs#L26-L98)
- [crates/hark-inject/src/uinput_linux.rs:30-245](../../crates/hark-inject/src/uinput_linux.rs#L30-L245)

</details>

# Text Injection

> **Related Pages**: [Architecture](../core/ARCHITECTURE.md), [Configuration and Secrets](../core/CONFIGURATION.md), [Transcription](TRANSCRIPTION.md)

---

<!-- BEGIN:AUTOGEN hark_10_text_injection_overview -->
## Overview

Hark inserts text at the cursor in the foreground app. The default `Clipboard` strategy tries a verified paste. If Hark cannot safely save the clipboard or verify its temporary text, it tries typing instead. Select `Type` to bypass the clipboard entirely. An empty transcript does nothing ([lib.rs:28-38](../../crates/hark-inject/src/lib.rs#L28-L38), [lib.rs:69-88](../../crates/hark-inject/src/lib.rs#L69-L88)).

```mermaid
graph TD
    Strategy{"Injection strategy"} -->|"Type"| Type["Type text"]
    Strategy -->|"Clipboard"| Safe{"Safe snapshot?"}
    Safe -->|"No"| Type
    Safe -->|"Yes"| Write["Set temporary text"]
    Write -->|"Write failed"| Rollback["Attempt rollback if cleared"]
    Rollback --> Type
    Write -->|"Success"| Read{"Text verified?"}
    Read -->|"No"| Guard["Check before restoring"]
    Guard --> Type
    Read -->|"Yes"| Paste["Send paste chord"]
    Paste --> Wait["Wait for target"]
    Wait --> Restore["Check before restoring"]
```

If a Windows or macOS write fails after clearing the clipboard, Hark tries to put the saved contents back before typing ([clipboard.rs:158-177](../../crates/hark-inject/src/clipboard.rs#L158-L177)). After a paste attempt, Hark waits even if the shortcut failed. The target may already have received the V keystroke, so a paste error never triggers a second insertion by typing ([clipboard.rs:43-51](../../crates/hark-inject/src/clipboard.rs#L43-L51), [clipboard.rs:280-291](../../crates/hark-inject/src/clipboard.rs#L280-L291)).
<!-- END:AUTOGEN hark_10_text_injection_overview -->

---

<!-- BEGIN:AUTOGEN hark_10_text_injection_clipboard -->
## Clipboard Strategy

Hark snapshots the clipboard, writes the transcript and verifies the text before sending the paste chord. A guard restores the snapshot or clears an originally empty clipboard, including after a verification error or during unwinding ([clipboard.rs:179-216](../../crates/hark-inject/src/clipboard.rs#L179-L216), [clipboard.rs:244-291](../../crates/hark-inject/src/clipboard.rs#L244-L291)).

### Linux image and ownership checks

**A copied image stays with its original owner.** Hark inspects advertised formats without downloading the image. Any `image/*`, `PIXMAP` or `BITMAP` target triggers typing, even alongside text. An offer with no supported format also triggers typing ([offer.rs:28-52](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L28-L52), [clipboard_arboard.rs:66-80](../../crates/hark-inject/src/clipboard_arboard.rs#L66-L80)).

| Clipboard | What Hark saves | How Hark restores it |
|---|---|---|
| X11 | Hark allows 100 ms for the owner's notification and rejects truncated lists of more than 256 targets. It rechecks the owner after reading `TARGETS`, then saves a nonempty file list, HTML with optional alternative text, or plain text ([offer.rs:154-219](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L154-L219), [clipboard_arboard.rs:82-109](../../crates/hark-inject/src/clipboard_arboard.rs#L82-L109)). | Hark requests exclusion from history and keeps an arboard handle alive after injection so the restored selection stays available while Hark runs ([clipboard_arboard.rs:159-184](../../crates/hark-inject/src/clipboard_arboard.rs#L159-L184)). |
| Wayland data control | Hark saves the original bytes of **every supported** plain-text, HTML and URI-list format. The snapshot pipe reads share a 500 ms deadline and a 64 MiB budget. A stalled, failed or oversized transfer cancels the snapshot. Verification and restore checks each use a fresh deadline for the pipe read ([wayland.rs:14-38](../../crates/hark-inject/src/clipboard_arboard/wayland.rs#L14-L38), [wayland.rs:65-97](../../crates/hark-inject/src/clipboard_arboard/wayland.rs#L65-L97), [wayland.rs:117-124](../../crates/hark-inject/src/clipboard_arboard/wayland.rs#L117-L124), [clipboard.rs:18-25](../../crates/hark-inject/src/clipboard.rs#L18-L25)). | Hark republishes the saved formats together, marks the copy sensitive and disables extra text aliases ([wayland.rs:126-141](../../crates/hark-inject/src/clipboard_arboard/wayland.rs#L126-L141)). |

With `WAYLAND_DISPLAY` set, each inspection requires the same single seat at version 2 or newer. Only a missing data-control protocol permits X11 fallback. Hark rejects a backend change mid-paste. An explicit empty Wayland clipboard or absent X11 owner counts as empty ([offer.rs:68-108](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L68-L108), [offer.rs:125-160](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L125-L160)). Hark's own X11 checks use `x11rb` 0.14, which reaches the display through its socket file and no longer tries Linux abstract sockets; arboard and Enigo still bring 0.13 ([Cargo.toml:56-61](../../crates/hark-inject/Cargo.toml#L56-L61)).

Before writing, Hark rechecks the formats and any X11 owner. Before pasting and restoring it requires matching text and a plain-text offer. Wayland has no owner ID, so Hark adds a temporary MIME tag and requires it on read-back. An ordinary copy of the same words lacks that tag. A copy preserving the tag and all formats can still look identical, and a copy can race a write ([clipboard_arboard.rs:112-153](../../crates/hark-inject/src/clipboard_arboard.rs#L112-L153), [offer.rs:16-26](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L16-L26), [offer.rs:54-65](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L54-L65), [wayland.rs:99-124](../../crates/hark-inject/src/clipboard_arboard/wayland.rs#L99-L124)).

### Windows and macOS

Both native backends can skip unreadable representations or ones that exceed the 64 MiB snapshot budget ([clipboard.rs:18-25](../../crates/hark-inject/src/clipboard.rs#L18-L25), [clipboard_win.rs:377-400](../../crates/hark-inject/src/clipboard_win.rs#L377-L400), [clipboard_mac.rs:128-165](../../crates/hark-inject/src/clipboard_mac.rs#L128-L165)).

- **Windows** leaves the entire selection alone if it advertises `ExcludeClipboardContentFromMonitorProcessing` or `Clipboard Viewer Ignore`. Otherwise Hark prioritizes text, images, files, HTML and RTF, skips unsafe handles and OLE internals, and restores captured formats in source order. Dictation stays eligible for Win+V. Restores request exclusion from history and cloud sync ([clipboard_win.rs:34-99](../../crates/hark-inject/src/clipboard_win.rs#L34-L99), [clipboard_win.rs:345-424](../../crates/hark-inject/src/clipboard_win.rs#L345-L424)).
- **macOS** requires a usable representation of every item. A file promise alone, even alongside another readable item, forces typing. Hark prepares all items and tags the first one transient before clearing the pasteboard ([clipboard_mac.rs:10-39](../../crates/hark-inject/src/clipboard_mac.rs#L10-L39), [clipboard_mac.rs:69-98](../../crates/hark-inject/src/clipboard_mac.rs#L69-L98), [clipboard_mac.rs:234-259](../../crates/hark-inject/src/clipboard_mac.rs#L234-L259)).

If the temporary write fails after clearing, Windows attempts rollback under the same lock. macOS first checks the count returned by the clear to avoid overwriting a newer copy. After a successful write, the restore guard accepts an unchanged sequence or change count. Otherwise it requires a matching text read, since Windows format synthesis can advance the sequence ([clipboard_win.rs:403-424](../../crates/hark-inject/src/clipboard_win.rs#L403-L424), [clipboard_mac.rs:100-121](../../crates/hark-inject/src/clipboard_mac.rs#L100-L121), [clipboard_mac.rs:167-192](../../crates/hark-inject/src/clipboard_mac.rs#L167-L192), [clipboard.rs:190-215](../../crates/hark-inject/src/clipboard.rs#L190-L215)).
<!-- END:AUTOGEN hark_10_text_injection_clipboard -->

---

<!-- BEGIN:AUTOGEN hark_10_text_injection_keys -->
## Keystroke Fallback

Hark chooses key synthesis independently of the clipboard protocol. Both Enigo dependency declarations pin version `=0.6.1` because the Windows hook relies on synthesized events carrying the injected flag ([Cargo.toml:10-14](../../crates/hark-inject/Cargo.toml#L10-L14), [Cargo.toml:45-50](../../crates/hark-inject/Cargo.toml#L45-L50), [hook_win.rs:299-320](../../crates/hark-hotkey/src/hook_win.rs#L299-L320)). Both paste implementations attempt to release the modifier even if sending V fails ([keys.rs:46-83](../../crates/hark-inject/src/keys.rs#L46-L83), [uinput_linux.rs:127-139](../../crates/hark-inject/src/uinput_linux.rs#L127-L139)).

| Session | Paste and typing |
|---|---|
| Windows and macOS | Enigo sends Ctrl+V on Windows and Command+V on macOS. Both use Enigo for direct typing. macOS checks permission to post events before injection and again when initializing Enigo ([keys.rs:26-44](../../crates/hark-inject/src/keys.rs#L26-L44), [keys.rs:64-98](../../crates/hark-inject/src/keys.rs#L64-L98)). |
| Linux X11 | Enigo uses XTEST with the active layout. A failed paste chord gets one attempt through the virtual keyboard. Direct typing uses Enigo ([keys.rs:4-14](../../crates/hark-inject/src/keys.rs#L4-L14), [keys.rs:46-62](../../crates/hark-inject/src/keys.rs#L46-L62), [keys.rs:85-98](../../crates/hark-inject/src/keys.rs#L85-L98)). |
| Linux Wayland | A nonempty `WAYLAND_DISPLAY` selects `uinput` for both operations, even with XWayland running. The compositor interprets physical key positions, so a layout that moves V can change the paste chord ([uinput_linux.rs:16-23](../../crates/hark-inject/src/uinput_linux.rs#L16-L23), [uinput_linux.rs:51-59](../../crates/hark-inject/src/uinput_linux.rs#L51-L59)). |

**On Wayland, Hark checks the entire text before typing.** Both direct typing and clipboard fallback accept printable US-ASCII, tabs and line feeds. An unsupported character anywhere in the text fails the check before Hark opens the virtual keyboard or sends any keys. The error omits the character. A device failure during typing can still leave partial text ([lib.rs:77-86](../../crates/hark-inject/src/lib.rs#L77-L86), [keys.rs:87-93](../../crates/hark-inject/src/keys.rs#L87-L93), [uinput_linux.rs:141-172](../../crates/hark-inject/src/uinput_linux.rs#L141-L172)).

For example, if an image on the clipboard forces typing and the dictation contains an em dash, Hark leaves the image in place and types nothing. The dictation worker sends `NotPasted` so you can recover the full text with **History → Copy text** ([offer.rs:41-52](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L41-L52), [worker.rs:671-679](../../crates/hark-pipeline/src/worker.rs#L671-L679), [recovery.rs:60-65](../../crates/hark-app/src/ui/history/recovery.rs#L60-L65), [recovery.rs:172-179](../../crates/hark-app/src/ui/history/recovery.rs#L172-L179)).

The shared keyboard becomes available after a 250 ms startup delay. A mutex keeps injections from interleaving. The hotkey listener skips devices whose names start with `Hark`, including `Hark Virtual Keyboard`, so these events cannot trigger another dictation ([uinput_linux.rs:30-49](../../crates/hark-inject/src/uinput_linux.rs#L30-L49), [uinput_linux.rs:97-116](../../crates/hark-inject/src/uinput_linux.rs#L97-L116), [hook_linux.rs:67-70](../../crates/hark-hotkey/src/hook_linux.rs#L67-L70), [hook_linux.rs:250-261](../../crates/hark-hotkey/src/hook_linux.rs#L250-L261)).
<!-- END:AUTOGEN hark_10_text_injection_keys -->

---

<!-- BEGIN:AUTOGEN hark_10_text_injection_api -->
## Public API

`inject(text, settings)` dispatches directly on `settings.strategy`. The pipeline maps configuration to the crate's own `Strategy` enum ([lib.rs:28-38](../../crates/hark-inject/src/lib.rs#L28-L38), [lib.rs:69-88](../../crates/hark-inject/src/lib.rs#L69-L88)).

| `InjectSettings` field | Default | Effect |
|---|---|---|
| `strategy` | `Strategy::Clipboard` | Paste with typing fallback, or select `Strategy::Type` to type only |
| `set_paste_delay_ms` | 50 | Wait after successful verification |
| `paste_restore_delay_ms` | 50 | Wait after every paste attempt |
| `clipboard_retries` | 8 | Allow up to nine attempts per operation, 15 ms apart, only for `Occupied` |

The public result distinguishes `InjectError::Typing(String)` from `InjectError::Clipboard(ClipboardError)`. The crate re-exports `ClipboardError` and, on Linux, `VIRTUAL_KEYBOARD_NAME` ([lib.rs:22-24](../../crates/hark-inject/src/lib.rs#L22-L24), [lib.rs:61-88](../../crates/hark-inject/src/lib.rs#L61-L88)).

Sources: [lib.rs:40-88](../../crates/hark-inject/src/lib.rs#L40-L88), [clipboard.rs:83-109](../../crates/hark-inject/src/clipboard.rs#L83-L109), [clipboard.rs:251-291](../../crates/hark-inject/src/clipboard.rs#L251-L291)
<!-- END:AUTOGEN hark_10_text_injection_api -->

---

<!-- BEGIN:AUTOGEN hark_10_text_injection_edge -->
## Edge Cases

The fallback decision depends on whether Hark has already attempted a paste ([clipboard.rs:27-51](../../crates/hark-inject/src/clipboard.rs#L27-L51), [lib.rs:77-87](../../crates/hark-inject/src/lib.rs#L77-L87)).

| Case | Handling |
|---|---|
| `Busy`, `Backend` or `Uncapturable` during snapshot | Leave the selection alone and try typing ([clipboard.rs:251-259](../../crates/hark-inject/src/clipboard.rs#L251-L259)). |
| Temporary write fails after a native clear | Attempt rollback if a snapshot exists. A rollback failure logs a warning and preserves the original error for typing fallback ([clipboard.rs:158-177](../../crates/hark-inject/src/clipboard.rs#L158-L177), [clipboard.rs:428-482](../../crates/hark-inject/src/clipboard.rs#L428-L482)). |
| `VerifyMismatch` or read error after writing | Skip paste, run the restoration guard, then try typing ([clipboard.rs:265-278](../../crates/hark-inject/src/clipboard.rs#L265-L278)). |
| New copy during paste | Skip restoration or clearing if the guard detects a change. A tokenless clipboard needs a matching read even when the original was empty ([clipboard.rs:190-211](../../crates/hark-inject/src/clipboard.rs#L190-L211)). |
| `Paste` error | Wait, check for restoration, and return the paste error ([clipboard.rs:283-291](../../crates/hark-inject/src/clipboard.rs#L283-L291)). |
| Restore or clear fails | Log a warning and keep the original outcome ([clipboard.rs:208-215](../../crates/hark-inject/src/clipboard.rs#L208-L215)). |
<!-- END:AUTOGEN hark_10_text_injection_edge -->

---

## macOS permissions

Before constructing the key-synthesis backend, Hark checks permission to post events. Missing Accessibility access produces a setup error instead of silently accepting text that cannot reach the target. macOS pastes with Command+V; its native hotkey listener ignores synthesized events. Grant access in Settings → General → Permissions, then retry ([keys](../../crates/hark-inject/src/keys.rs), [permission UI](../../crates/hark-app/src/macos.rs)).

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `unreadable_stash_falls_back_without_replacing_clipboard` ([hark-inject/src/clipboard.rs](../../crates/hark-inject/src/clipboard.rs)): a clipboard Hark cannot save is not overwritten.
- `restore_failure_after_success_does_not_trigger_another_insertion` ([hark-inject/src/clipboard.rs](../../crates/hark-inject/src/clipboard.rs)): text is never pasted twice.
