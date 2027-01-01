# Recovery key

See the [scope and acceptance criteria](../intent/a-computer-reset-loses-all-history/spec.md).

1. `hark-store`: tell whether a database is encrypted, and whether a key fits it, without creating, migrating or writing anything.
2. `hark-keychain`: a lookup that never creates a key, plus read and restore for the master key.
3. `hark-app`: open storage through one module that picks the right lookup, and write or parse the recovery file there.
4. Settings → Privacy: the save and unlock rows. The save dialog runs on its own thread.
5. `HarkApp::unlock_storage`: reattach storage, meetings and the pipeline in place.

## Lessons Learned / Gotchas

- Before this change, a missing key with an encrypted database on disk made Hark generate and store a new one. That key could never work, and it hid the real cause from then on. Create a key only when nothing is encrypted yet.
- Stop the pipeline before attaching restored storage. `stop()` writes back its own last text and would wipe the restored one.
- `TextEdit::password` still keeps plaintext in egui's undo history. Clear the undoer every frame the field is shown.
- Opening a SQLite file to inspect it creates the file if it is missing. Open without the create flag.
- Not checked on real hardware: the save dialog and the unlock flow in the running app on each OS.
