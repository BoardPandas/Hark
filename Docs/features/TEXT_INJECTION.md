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
    Write -->|"Write failed"| Type
    Write -->|"Success"| Read{"Text verified?"}
    Read -->|"No"| Guard["Check before restoring"]
    Guard --> Type
    Read -->|"Yes"| Paste["Send paste chord"]
    Paste --> Wait["Wait for target"]
    Wait --> Restore["Check before restoring"]
```

After a paste attempt, Hark waits even if the shortcut failed. The target may already have received the V keystroke, so a paste error never triggers a second insertion by typing ([clipboard.rs:40-48](../../crates/hark-inject/src/clipboard.rs#L40-L48), [clipboard.rs:247-265](../../crates/hark-inject/src/clipboard.rs#L247-L265)).
<!-- END:AUTOGEN hark_10_text_injection_overview -->

---

<!-- BEGIN:AUTOGEN hark_10_text_injection_clipboard -->
## Clipboard Strategy

Hark snapshots the clipboard, writes the transcript and reads it back before sending the paste chord. After a successful write, a guard checks whether it can restore the snapshot or clear a previously empty clipboard, including on early returns and unwinding ([clipboard.rs:220-265](../../crates/hark-inject/src/clipboard.rs#L220-L265), [clipboard.rs:155-192](../../crates/hark-inject/src/clipboard.rs#L155-L192)).

### Linux image and ownership checks

**A copied image stays with its original owner.** Hark inspects the advertised formats without downloading the image. Any `image/*`, `PIXMAP` or `BITMAP` target triggers typing, even if the same selection offers text, HTML or a file list. An offer with no supported representation also triggers typing ([offer.rs:23-42](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L23-L42), [offer.rs:215-240](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L215-L240)).

1. **Check the session.** When `WAYLAND_DISPLAY` is set, each inspection requires the same single Wayland seat at version 2 or newer. This matters because the backend reads one seat but can write or clear every seat. Only a missing data-control protocol permits X11 fallback ([offer.rs:53-78](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L53-L78), [offer.rs:94-116](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L94-L116)).
2. **Inspect the selection.** Hark queries Wayland MIME types or reads the X11 selection owner and requests `TARGETS`. X11 allows 100 ms for notification and rejects lists exceeding 256 atoms. Only an explicit empty Wayland clipboard or absent X11 owner counts as empty. Inspection errors abort the clipboard path ([offer.rs:94-124](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L94-L124), [offer.rs:143-180](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L143-L180)).
3. **Check again before writing.** Hark saves a nonempty file list, HTML with optional alternative text, or plain text. If none can be read, the offer is uncapturable. A change to the format set or X11 owner while reading cancels the write ([clipboard_arboard.rs:58-109](../../crates/hark-inject/src/clipboard_arboard.rs#L58-L109)).
4. **Verify before pasting and restoring.** Both reads require the dictated text and a plain-text offer. Only `TARGETS` and `SAVE_TARGETS` may accompany the plain-text formats. Hark compares the restore offer with the one seen at verification, including the X11 owner. Different or unreadable content skips both restoration and clearing. Linux restores request exclusion from clipboard history ([offer.rs:44-50](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L44-L50), [clipboard_arboard.rs:111-149](../../crates/hark-inject/src/clipboard_arboard.rs#L111-L149), [clipboard.rs:166-191](../../crates/hark-inject/src/clipboard.rs#L166-L191)).

Wayland supplies no owner ID. A later copy with identical text and formats can look unchanged there. The checks and the write are separate operations, so another copy can race the write ([offer.rs:16-21](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L16-L21), [clipboard_arboard.rs:100-125](../../crates/hark-inject/src/clipboard_arboard.rs#L100-L125)).

### Windows and macOS

Both native backends have a 64 MiB snapshot budget. They can skip individual representations that cannot be read or do not fit ([clipboard.rs:18-22](../../crates/hark-inject/src/clipboard.rs#L18-L22)).

- **Windows** prioritizes text, images, file lists, HTML and RTF among safe `HGLOBAL` formats and restores captured formats in their original order. GDI handles and OLE internals are skipped. Dictated text remains eligible for Win+V history. Restores request exclusion from history and cloud sync ([clipboard_win.rs:32-84](../../crates/hark-inject/src/clipboard_win.rs#L32-L84), [clipboard_win.rs:289-361](../../crates/hark-inject/src/clipboard_win.rs#L289-L361), [clipboard_win.rs:396-422](../../crates/hark-inject/src/clipboard_win.rs#L396-L422)).
- **macOS** copies eligible representations of each pasteboard item, skips transient markers and file promises, and tags the first restored item with `org.nspasteboard.TransientType` ([clipboard_mac.rs:9-21](../../crates/hark-inject/src/clipboard_mac.rs#L9-L21), [clipboard_mac.rs:58-102](../../crates/hark-inject/src/clipboard_mac.rs#L58-L102), [clipboard_mac.rs:138-177](../../crates/hark-inject/src/clipboard_mac.rs#L138-L177)).

An unchanged Windows sequence number or macOS change count permits restoration. When the token changes or is unavailable, the guard requires a matching text read. Windows format synthesis can advance the sequence while the dictated text is still present ([clipboard.rs:166-187](../../crates/hark-inject/src/clipboard.rs#L166-L187), [clipboard_win.rs:355-394](../../crates/hark-inject/src/clipboard_win.rs#L355-L394), [clipboard_mac.rs:104-136](../../crates/hark-inject/src/clipboard_mac.rs#L104-L136)).

Sources: [clipboard.rs:155-192](../../crates/hark-inject/src/clipboard.rs#L155-L192), [offer.rs:16-180](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L16-L180), [clipboard_arboard.rs:54-149](../../crates/hark-inject/src/clipboard_arboard.rs#L54-L149), [clipboard_win.rs:289-424](../../crates/hark-inject/src/clipboard_win.rs#L289-L424), [clipboard_mac.rs:58-177](../../crates/hark-inject/src/clipboard_mac.rs#L58-L177)
<!-- END:AUTOGEN hark_10_text_injection_clipboard -->

---

<!-- BEGIN:AUTOGEN hark_10_text_injection_keys -->
## Keystroke Fallback

Hark chooses key synthesis independently of the clipboard protocol. Both paste implementations attempt to release the modifier even if sending V fails ([keys.rs:46-83](../../crates/hark-inject/src/keys.rs#L46-L83), [uinput_linux.rs:127-139](../../crates/hark-inject/src/uinput_linux.rs#L127-L139)).

| Session | Paste and typing |
|---|---|
| Windows and macOS | Enigo sends Ctrl+V on Windows and Command+V on macOS. Both use Enigo for direct typing. macOS checks permission to post events before injection and again when initializing Enigo ([keys.rs:26-44](../../crates/hark-inject/src/keys.rs#L26-L44), [keys.rs:64-98](../../crates/hark-inject/src/keys.rs#L64-L98)). |
| Linux X11 | Enigo uses XTEST with the active layout. A failed paste chord gets one attempt through the virtual keyboard. Direct typing uses Enigo ([keys.rs:4-14](../../crates/hark-inject/src/keys.rs#L4-L14), [keys.rs:46-62](../../crates/hark-inject/src/keys.rs#L46-L62), [keys.rs:85-98](../../crates/hark-inject/src/keys.rs#L85-L98)). |
| Linux Wayland | A nonempty `WAYLAND_DISPLAY` selects `uinput` for both operations, even with XWayland running. The compositor interprets physical key positions, so a layout that moves V can change the paste chord ([uinput_linux.rs:16-23](../../crates/hark-inject/src/uinput_linux.rs#L16-L23), [uinput_linux.rs:51-59](../../crates/hark-inject/src/uinput_linux.rs#L51-L59)). |

**On Wayland, Hark checks the entire text before typing.** Both direct typing and clipboard fallback accept printable US-ASCII, tabs and line feeds. An unsupported character anywhere in the text fails the check before Hark opens the virtual keyboard or sends any keys. The error omits the character. A device failure during typing can still leave partial text ([lib.rs:77-86](../../crates/hark-inject/src/lib.rs#L77-L86), [keys.rs:87-93](../../crates/hark-inject/src/keys.rs#L87-L93), [uinput_linux.rs:141-172](../../crates/hark-inject/src/uinput_linux.rs#L141-L172)).

For example, if an image on the clipboard forces typing and the dictation contains an em dash, Hark leaves the image in place and types nothing. The dictation worker sends `NotPasted` so you can recover the full text with **History → Copy text** ([offer.rs:23-42](../../crates/hark-inject/src/clipboard_arboard/offer.rs#L23-L42), [worker.rs:638-647](../../crates/hark-pipeline/src/worker.rs#L638-L647), [recovery.rs:58-63](../../crates/hark-app/src/ui/history/recovery.rs#L58-L63), [recovery.rs:161-167](../../crates/hark-app/src/ui/history/recovery.rs#L161-L167)).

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

Sources: [lib.rs:40-88](../../crates/hark-inject/src/lib.rs#L40-L88), [clipboard.rs:80-106](../../crates/hark-inject/src/clipboard.rs#L80-L106), [clipboard.rs:229-265](../../crates/hark-inject/src/clipboard.rs#L229-L265)
<!-- END:AUTOGEN hark_10_text_injection_api -->

---

<!-- BEGIN:AUTOGEN hark_10_text_injection_edge -->
## Edge Cases

The fallback decision depends on whether Hark has already attempted a paste ([clipboard.rs:24-48](../../crates/hark-inject/src/clipboard.rs#L24-L48), [lib.rs:77-87](../../crates/hark-inject/src/lib.rs#L77-L87)).

| Case | Handling |
|---|---|
| `Busy`, `Backend` or `Uncapturable` during snapshot | Leave the selection alone and try typing ([clipboard.rs:227-235](../../crates/hark-inject/src/clipboard.rs#L227-L235)). |
| `VerifyMismatch` or read error after writing | Skip paste, run the restoration guard, then try typing ([clipboard.rs:237-252](../../crates/hark-inject/src/clipboard.rs#L237-L252)). |
| New copy during paste | Skip restoration or clearing if the guard detects a change. A tokenless clipboard needs a matching read even when the original was empty ([clipboard.rs:166-187](../../crates/hark-inject/src/clipboard.rs#L166-L187)). |
| `Paste` error | Wait, check for restoration, and return the paste error ([clipboard.rs:257-265](../../crates/hark-inject/src/clipboard.rs#L257-L265)). |
| Restore or clear fails | Log a warning and keep the original outcome ([clipboard.rs:184-191](../../crates/hark-inject/src/clipboard.rs#L184-L191)). |
<!-- END:AUTOGEN hark_10_text_injection_edge -->

---

## macOS permissions

Before constructing the key-synthesis backend, Hark checks permission to post events. Missing Accessibility access produces a setup error instead of silently accepting text that cannot reach the target. macOS pastes with Command+V; its native hotkey listener ignores synthesized events. Grant access in Settings → General → Permissions, then retry ([keys](../../crates/hark-inject/src/keys.rs), [permission UI](../../crates/hark-app/src/macos.rs)).

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `unreadable_stash_falls_back_without_replacing_clipboard` ([hark-inject/src/clipboard.rs](../../crates/hark-inject/src/clipboard.rs)): a clipboard Hark cannot save is not overwritten.
- `restore_failure_after_success_does_not_trigger_another_insertion` ([hark-inject/src/clipboard.rs](../../crates/hark-inject/src/clipboard.rs)): text is never pasted twice.
