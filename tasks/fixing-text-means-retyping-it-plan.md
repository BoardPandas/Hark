# Edit selected text by voice

See the [scope and acceptance criteria](../intent/fixing-text-means-retyping-it/spec.md).

1. `hark-inject::selection`: save the clipboard, clear it, press the copy chord, wait for text, restore.
2. `hark-hotkey`: a separate chord that reports press and full release, and the rules for which keys it may hold.
3. `hark-config`: `[hotkey] edit_key`, checked against the other three shortcuts.
4. `hark-voice::edit`: the request, with instruction and text as separate JSON fields.
5. `hark-pipeline::worker::edit`: the sequence. Assembling and transcribing a hold moved to `worker::hear`, shared with dictation.
6. `hark-app`: the setting, the pill, the status line and the key-change restart.

## Lessons Learned / Gotchas

- Never press Ctrl+C for the user. With nothing selected it stops the running program in a terminal. Ctrl+Insert copies in the same apps and is harmless there.
- Nothing announces "there was nothing to copy". Waiting one second is the only way to tell, so it has to come before the paid transcription, not after.
- Emptying the clipboard on Linux does not keep it empty: clipboard managers put the last entry back, and it would read as the selection. A placeholder avoids that.
- The shortcut's own keys reach the focused app while the text is selected. A letter in the chord replaces the selection before Hark reads it.
- Wait for every key to come up, not the first. A modifier still held turns Ctrl+Insert into something else.
- A failed transcription must not offer the History retry: by then the selection may be gone.
- A new field on `Shortcuts` breaks a test in `hook_linux.rs` that Windows never compiles. Run the Linux tests.
- Not checked on real hardware: the copy chord in real apps, the timing of both clipboard steps, and how good the edits are with a live provider.
