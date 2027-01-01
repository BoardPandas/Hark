# Specification: recovery key

Status: Approved scope
Authority: [intent](intent.md)

1. Settings → Privacy offers **Save recovery key…** while storage is open. It writes the key and short instructions to a file the user picks. It refuses Hark's own data folder. The file is private to the account where the OS supports file modes.
2. When storage cannot open, the same place offers a masked field and **Unlock**. It accepts the bare key or the saved file's text.
3. A pasted key replaces the stored one only after it has opened the existing database. A wrong key changes nothing and says so.
4. Unlocking reopens history and meetings without a restart. A dictation in progress is not left half-written.
5. An encrypted database is never given a new key. A missing key is reported as missing and stays missing until the user acts.
6. The key never reaches a log line, an error message, `config.toml` or egui's undo history.

Out of scope: syncing, backing up the data itself, and changing the key.
