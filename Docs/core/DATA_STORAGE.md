<!-- PAGE_ID: hark_05_data_storage -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-store/src/lib.rs:1-609](../../crates/hark-store/src/lib.rs#L1-L609)
- [crates/hark-store/migrations/001_init.sql:1-31](../../crates/hark-store/migrations/001_init.sql#L1-L31)
- [crates/hark-store/migrations/002_stats_total_ms.sql:1-8](../../crates/hark-store/migrations/002_stats_total_ms.sql#L1-L8)
- [crates/hark-store/migrations/003_entries_invocation.sql:1-6](../../crates/hark-store/migrations/003_entries_invocation.sql#L1-L6)
- [crates/hark-store/migrations/004_meetings.sql](../../crates/hark-store/migrations/004_meetings.sql)
- [crates/hark-store/migrations/007_meeting_speakers.sql](../../crates/hark-store/migrations/007_meeting_speakers.sql)
- [crates/hark-store/migrations/008_entries_delivered.sql:1-9](../../crates/hark-store/migrations/008_entries_delivered.sql#L1-L9)
- [crates/hark-store/migrations/009_encrypted_storage.sql](../../crates/hark-store/migrations/009_encrypted_storage.sql)
- [crates/hark-store/src/crypto.rs](../../crates/hark-store/src/crypto.rs)
- [crates/hark-store/tests/encryption.rs](../../crates/hark-store/tests/encryption.rs)
- [crates/hark-store/tests/meeting_speakers.rs](../../crates/hark-store/tests/meeting_speakers.rs)
- [Numeric Insights migration](../../crates/hark-store/migrations/005_insight_events.sql), [persistence](../../crates/hark-store/src/insights/persistence.rs), [queries](../../crates/hark-store/src/insights/query.rs), and [word analysis](../../crates/hark-store/src/insights/patterns.rs)
- [Insights regression tests](../../crates/hark-store/tests/insights.rs)
- [crates/hark-store/src/meetings.rs](../../crates/hark-store/src/meetings.rs)
- [crates/hark-store/tests/store.rs:1-546](../../crates/hark-store/tests/store.rs#L1-L546)
- [crates/hark-app/src/storage/mod.rs:1-369](../../crates/hark-app/src/storage/mod.rs#L1-L369)
- [crates/hark-app/src/storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs)
- [crates/hark-app/src/pipeline.rs:546-605](../../crates/hark-app/src/pipeline.rs#L546-L605)
- [crates/hark-app/src/app.rs](../../crates/hark-app/src/app.rs)
- [crates/hark-config/src/lib.rs](../../crates/hark-config/src/lib.rs)
- [crates/hark-config/src/load_save.rs](../../crates/hark-config/src/load_save.rs)
- [crates/hark-config/src/history.rs](../../crates/hark-config/src/history.rs)
- [crates/hark-pipeline/src/events.rs:6-47](../../crates/hark-pipeline/src/events.rs#L6-L47)

</details>

# Data Storage

Config schema 6 adds optional microphone echo reduction, defaulting off, while
preserving explicit meeting preferences and the schema-5 Gemini model setting.
Config schema 7 retires the Groq preset, rewriting saved Groq tables as
`openai-compatible` ([Configuration](CONFIGURATION.md#groq-retirement-schema-7)).
The TOML is at schema 7. The separate SQLite schema is versioned on its own
(migrations 001-010, including 005 for bounded numeric Insights and a
tracking-coverage timestamp, 007 for meeting speaker names, per-line
speaker overrides and the stale-notes stamp, 008 for the `delivered`
flag on history rows, 009 for 256-bit AES-256-GCM at-rest encryption of
sensitive user text columns, and 010 for suggested Spellbook terms); schema 7 does not touch it.
Migration attempts a versioned TOML backup before saving; failure keeps
the in-memory settings usable, and a failed backup leaves the original file alone
([config persistence](../../crates/hark-config/src/load_save.rs#L52-L124),
[migration fixtures](../../crates/hark-config/src/meeting.rs)).

> **Related Pages**: [Architecture](ARCHITECTURE.md), [Configuration and Secrets](CONFIGURATION.md), [Desktop UI](../features/DESKTOP_UI.md)

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_overview -->
## Overview

At startup Hark opens `<data-dir>/hark.db` twice, once for the storage worker and once for the UI reader. The search worker opens a third connection on demand. All three use `Store::open_encrypted` with the same key ring. The separate `Store::open` API refuses encrypted databases ([storage/mod.rs:214-235](../../crates/hark-app/src/storage/mod.rs#L214-L235), [lib.rs:179-196](../../crates/hark-store/src/lib.rs#L179-L196), [crypto.rs:135-142](../../crates/hark-store/src/crypto.rs#L135-L142)).

Hark encrypts dictation text and invocation triggers, meeting titles, notes, transcript segments and speaker names. Each AES-256-GCM envelope authenticates the field it belongs to. Meeting fields also bind the meeting ID, and speaker names bind the speaker key. Numeric statistics, timestamps and provider labels remain available for SQLite queries. The transcript-bearing `NewDictation` and `Entry` types omit `Debug` to keep their contents out of debug output ([crypto.rs:17-45](../../crates/hark-store/src/crypto.rs#L17-L45), [aead.rs:127-182](../../crates/hark-crypto/src/aead.rs#L127-L182), [lib.rs:94-140](../../crates/hark-store/src/lib.rs#L94-L140)).

Meeting audio lives beside the database under `<data-dir>/meetings/<id>/`. The recorder writes encrypted microphone and playback WAV files. With compression enabled the finisher archives them as a stereo MP3. The storage worker handles database changes, audio eviction and deletion ([recorder.rs:169-207](../../crates/hark-pipeline/src/meeting/recorder.rs#L169-L207), [mp3.rs:225-277](../../crates/hark-audio/src/mp3.rs#L225-L277), [storage/meetings.rs:261-304](../../crates/hark-app/src/storage/meetings.rs#L261-L304)).

| Platform | Data directory |
|---|---|
| Windows | `%APPDATA%\hark` |
| macOS | `~/Library/Application Support/hark` |
| Linux | `$XDG_DATA_HOME/hark` when that variable is absolute; otherwise `~/.local/share/hark` |

If the data directory, storage keys or encrypted database are unavailable at startup, **History** shows the error. Hark cannot save history, update statistics, recover meeting audio or start a recording in that session. Push-to-talk can still transcribe and insert text with a working speech provider or local model. If the key is missing or does not match, paste the [recovery key](#recovery-key) to reopen storage. For any other cause, restore access and restart Hark ([lib.rs:353-374](../../crates/hark-config/src/lib.rs#L353-L374), [access.rs:30-56](../../crates/hark-app/src/storage/access.rs#L30-L56), [app.rs:88-109](../../crates/hark-app/src/app.rs#L88-L109), [History](../../crates/hark-app/src/ui/history/mod.rs#L102-L121), [meeting.rs:113-129](../../crates/hark-app/src/meeting.rs#L113-L129)).

### Recovery key

The master key that encrypts the database and recordings lives only in the OS keychain. **Settings → Privacy → Save recovery key…** writes a copy to a text file you choose. Hark refuses its own data folder, where the copy would be lost along with the data. On macOS and Linux only your account can read the file. Anyone holding both the file and your Hark data can read your history.

An already encrypted database never gets a new key. If the stored key is missing or does not open it, Hark leaves both untouched and **History** says it is locked. Settings → Privacy then shows **Unlock your history**. It accepts the key alone or the whole saved file. Hark first proves the key against the database, then stores it in the keychain and reopens storage without a restart. A wrong key changes nothing ([access.rs](../../crates/hark-app/src/storage/access.rs), [unlock.rs](../../crates/hark-store/src/unlock.rs), [recovery_key.rs](../../crates/hark-app/src/ui/settings/recovery_key.rs)).

To move to another computer, close Hark on both, copy `hark.db` and `meetings/` to the same data directory there, open Hark and enter the key.
<!-- END:AUTOGEN hark_05_data_storage_overview -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_schema -->
## Schema

SQLite's `PRAGMA user_version` counts the ten embedded migrations. Hark runs each outstanding migration in its own transaction and refuses newer schemas with `StoreError::UnsupportedSchemaVersion`. The separate `store_meta` table tracks encryption and cleanup since schema 9 ([lib.rs:42-55](../../crates/hark-store/src/lib.rs#L42-L55), [lib.rs:231-240](../../crates/hark-store/src/lib.rs#L231-L240), [lib.rs:253-274](../../crates/hark-store/src/lib.rs#L253-L274)).

| Migration | Change | Compatibility behavior |
|---|---|---|
| `001_init.sql` | Creates `entries`, its timestamp index, and singleton `stats` | The app seeds stats row `id = 1` without replacing existing counters ([001_init.sql:1-31](../../crates/hark-store/migrations/001_init.sql#L1-L31), [lib.rs:241-246](../../crates/hark-store/src/lib.rs#L241-L246)) |
| `002_stats_total_ms.sql` | Adds `stats.total_ms NOT NULL DEFAULT 0` | Existing counters survive; pre-migration dictations contribute zero to the new sum ([002_stats_total_ms.sql:1-8](../../crates/hark-store/migrations/002_stats_total_ms.sql#L1-L8), [store.rs:507-546](../../crates/hark-store/tests/store.rs#L507-L546)) |
| `003_entries_invocation.sql` | Adds nullable `entries.invocation` | Existing rows read as non-invocations; new rows round-trip the trigger ([003_entries_invocation.sql:1-6](../../crates/hark-store/migrations/003_entries_invocation.sql#L1-L6), [store.rs:430-505](../../crates/hark-store/tests/store.rs#L430-L505)) |
| `004_meetings.sql` | Adds `meetings`, `meeting_segments`, `meeting_speakers`, and an external-content FTS5 index over segment text | A fresh table set; nothing pre-existing to migrate. `meeting_segments`/`meeting_speakers` cascade-delete with their meeting, which only takes effect because `Store::init` now turns `PRAGMA foreign_keys` on for every connection ([004_meetings.sql](../../crates/hark-store/migrations/004_meetings.sql), [lib.rs:223-225](../../crates/hark-store/src/lib.rs#L223-L225)) |
| `005_insight_events.sql` | Adds indexed `insight_events` and singleton `insight_tracking` | Backfills retained, post-reset history within 366 days; keeps historical duration, corrections, and app identity NULL. Does not increment existing lifetime counters ([migration](../../crates/hark-store/migrations/005_insight_events.sql), [backfill](../../crates/hark-store/src/insights/persistence.rs)) |
| `006_meeting_transcript_status.sql` | Adds nullable `meetings.transcript_status`: `pending` or `pending:<unix ms>` while a final-pass retry is scheduled, `failed:<reason>` once Hark stops trying, NULL when nothing is outstanding | No default and no backfill: every earlier meeting reads NULL. The stored text is a label, never transcript content; `hark-pipeline` owns the vocabulary and the store only reads and writes it ([migration](../../crates/hark-store/migrations/006_meeting_transcript_status.sql), [meetings.rs:347-357](../../crates/hark-store/src/meetings.rs#L347-L357)) |
| `007_meeting_speakers.sql` | Adds `meeting_speaker_names` (`meeting_id`, `speaker_key`, `display_name`, `source` = `user` or `guess`, `evidence_ms`; keyed by meeting and speaker key, never by name), nullable `meeting_segments.speaker_override` (the key a line was moved to; NULL = as transcribed) and nullable `meetings.notes_stale_ms` | Copies every 004 rename in SQL inside the migration transaction, as `them:<n>` with source `user`, so dormant meetings migrate too. The legacy `meeting_speakers` table remains until encryption clears its rows. Speaker keys are opaque text here: `hark_meeting::speakers` owns the vocabulary ([007_meeting_speakers.sql](../../crates/hark-store/migrations/007_meeting_speakers.sql), [meeting_speakers.rs](../../crates/hark-store/tests/meeting_speakers.rs)) |
| `008_entries_delivered.sql` | Adds `entries.delivered INTEGER NOT NULL DEFAULT 1`: 1 when the text was pasted, 0 when it was transcribed but never reached the cursor (the paste failed, or the clip was retried later from History) | Every existing row reads as delivered, which is true: before this migration a row was only ever written after a successful paste. The column is not a stats input ([008_entries_delivered.sql:1-9](../../crates/hark-store/migrations/008_entries_delivered.sql#L1-L9), [store.rs:129-167](../../crates/hark-store/tests/store.rs#L129-L167)) |
| `009_encrypted_storage.sql` | Creates `store_meta` with a text primary key and text value. Hark stores `encryption_version`, `key_id`, `key_verify` and `storage_scrub` here. | On the first keyed open Hark encrypts legacy user text, drops the plaintext FTS5 index and its triggers, and clears the old speaker table. Later opens verify the key and repair stray plaintext ([009_encrypted_storage.sql:1-10](../../crates/hark-store/migrations/009_encrypted_storage.sql#L1-L10), [crypto.rs:25-30](../../crates/hark-store/src/crypto.rs#L25-L30), [crypto.rs:144-198](../../crates/hark-store/src/crypto.rs#L144-L198)). |
| `010_spellbook_suggestions.sql` | Creates `spellbook_suggestions` (`heard`, `term`, `seen_count`, `last_ts_ms`, `status` = `pending`, `accepted` or `dismissed`) and the one-row `suggestion_progress` (newest dictation already read, time of the last check) | Both start empty. `heard` and `term` are transcript content and are encrypted like `entries`. A build older than 0.78.0 refuses the database afterwards ([migration](../../crates/hark-store/migrations/010_spellbook_suggestions.sql)) |

**One-time database scrub.** Earlier encrypted databases lack a `storage_scrub` entry. Their next keyed open must scrub the file once, even when every row is already encrypted. Migration, plaintext repair and key rotation each save a fresh pending token in the transaction that changes the rows ([crypto.rs:274-303](../../crates/hark-store/src/crypto.rs#L274-L303), [crypto.rs:602-604](../../crates/hark-store/src/crypto.rs#L602-L604), [crypto.rs:728-759](../../crates/hark-store/src/crypto.rs#L728-L759)).

After commit, Hark runs `VACUUM` to reclaim freed pages, then `PRAGMA wal_checkpoint(TRUNCATE)` to truncate the write-ahead log. If a reader blocks the checkpoint, the open fails with `StoreError::ScrubBusy`. Close other readers and restart Hark. The next keyed open retries both steps, just as it does after an interruption. Only a successful checkpoint lets Hark mark the observed token `done`. A newer repair keeps its own token, and ordinary opens skip a completed scrub ([crypto.rs:761-779](../../crates/hark-store/src/crypto.rs#L761-L779), [lib.rs:87-92](../../crates/hark-store/src/lib.rs#L87-L92), [regression tests](../../crates/hark-store/src/crypto.rs#L791-L848)).

Five partial indexes sit outside this sequence: `idx_entries_plaintext`, `idx_meetings_plaintext`, `idx_meeting_segments_plaintext`, `idx_meeting_speaker_names_plaintext` and `idx_spellbook_suggestions_plaintext`. Each lists the rows of its table where a content column lacks the `hark:enc:v1:` prefix, so the stray-plaintext check on every open reads five normally empty indexes instead of the whole database. They store rowids only, never content. `ensure_encrypted` creates any that are missing or differ from the expected definition, and scans the tables when it cannot. They do not raise `user_version`, so builds from 0.74.3 on still open the database after a rollback, and SQLite keeps the indexes current while an older build writes. A future migration that drops or rebuilds an indexed column must drop its index first; the next open recreates it ([crypto.rs](../../crates/hark-store/src/crypto.rs)).

`Store::meetings` searches encrypted data in memory. A meeting matches if the title contains the query or if every query word appears somewhere in its transcript, even across segments. Both comparisons ignore case. Transcript search also folds common Latin accents in both the query and the decrypted text. `resume` matches `résumé`, but `resum` does not ([meetings.rs:165-190](../../crates/hark-store/src/meetings.rs#L165-L190), [meetings.rs:524-561](../../crates/hark-store/src/meetings.rs#L524-L561), [encryption.rs:59-75](../../crates/hark-store/tests/encryption.rs#L59-L75)). History searches raw and final text by case-insensitive substring ([lib.rs:404-435](../../crates/hark-store/src/lib.rs#L404-L435)).

Meeting summaries read a notes-presence flag. SQL `NULL` means absent, and every stored value counts as present, including empty text. SQLite can compute the flag without reading the notes payload from overflow pages. Meeting detail reads the full notes separately, so corrupt notes can appear present in a summary and still produce an error when detail loads ([meetings.rs:128-149](../../crates/hark-store/src/meetings.rs#L128-L149), [meetings.rs:596-622](../../crates/hark-store/src/meetings.rs#L596-L622)).

```mermaid
erDiagram
    STORE_META {
        text key PK
        text value
    }
    ENTRIES {
        integer id PK
        integer ts_ms
        text raw_text
        text final_text
        text voice
        text stt_provider
        text stt_model
        text cleanup_model
        text invocation
        integer stt_ms
        integer cleanup_ms
        integer total_ms
        integer delivered
    }
    STATS {
        integer id PK
        integer dictations
        integer words
        integer audio_ms
        integer stt_ms
        integer cleanup_ms
        integer total_ms
        integer since_ts_ms
    }
```

`entries`, `stats`, and `insight_events` intentionally have independent lifecycles. Clearing history deletes only entries; resetting stats zeroes the fixed stats row, deletes numeric events, and restarts the tracking timestamp ([lib.rs:546-555](../../crates/hark-store/src/lib.rs#L546-L555), [lib.rs:578-592](../../crates/hark-store/src/lib.rs#L578-L592)). `audio_ms` feeds lifetime stats and new numeric events, but is not stored on each transcript history entry ([lib.rs:94-140](../../crates/hark-store/src/lib.rs#L94-L140)).

Sources: [crates/hark-store/src/lib.rs:40-52](../../crates/hark-store/src/lib.rs#L40-L52), [crates/hark-store/src/lib.rs:203-266](../../crates/hark-store/src/lib.rs#L203-L266), [crates/hark-store/migrations/008_entries_delivered.sql:1-9](../../crates/hark-store/migrations/008_entries_delivered.sql#L1-L9), [crates/hark-store/migrations/001_init.sql:1-31](../../crates/hark-store/migrations/001_init.sql#L1-L31), [crates/hark-store/migrations/002_stats_total_ms.sql:1-8](../../crates/hark-store/migrations/002_stats_total_ms.sql#L1-L8), [crates/hark-store/migrations/003_entries_invocation.sql:1-6](../../crates/hark-store/migrations/003_entries_invocation.sql#L1-L6), [crates/hark-store/migrations/004_meetings.sql](../../crates/hark-store/migrations/004_meetings.sql), [crates/hark-store/migrations/006_meeting_transcript_status.sql](../../crates/hark-store/migrations/006_meeting_transcript_status.sql), [crates/hark-store/src/meetings.rs](../../crates/hark-store/src/meetings.rs)

`replace_meeting_segments` and `reprocess_meeting_segments` share one transaction for replacing a transcript. After encrypting the new text and deleting the old rows, the store prepares one `INSERT` if there are replacement segments and reuses it for each row in input order. It drops the statement before updating the refined flag and committing. Explicit reprocessing also clears speaker names and the notes-stale stamp and can write encrypted notes with the old names baked in. The title is untouched. A failed insert rolls the whole transaction back, notes included. [Meeting storage](../../crates/hark-store/src/meetings.rs#L221-L308)

The speaker API keeps the user's choices safe: `set_speaker_name` writes a user row (an empty name deletes it); `apply_speaker_names` upserts guesses and the "Your name" row with `WHERE meeting_speaker_names.source = 'guess'`, so a user's name is never overwritten; `assign_segment_speaker` updates the override only `WHERE id = ? AND meeting_id = ?` and, in the same transaction, stamps `notes_stale_ms` when notes exist, returning `None` for another meeting's line; `set_refreshed_notes` writes rewritten notes and clears the stamp only when it is not newer than the request ([meetings.rs:378-490](../../crates/hark-store/src/meetings.rs#L378-L490)). The app's storage worker acknowledges this commit before the meeting UI reports rerun success. `set_meeting_transcript_status` writes the final-pass status through the same worker (`MeetingCmd::TranscriptStatus`); it mirrors the retry marker the pipeline keeps in the meeting folder, so the database is what the UI reads after a restart and never what drives a retry ([store implementation](../../crates/hark-store/src/meetings.rs), [rollback and preservation tests](../../crates/hark-store/tests/meetings.rs), [storage acknowledgement](../../crates/hark-app/src/storage/meetings.rs)).
<!-- END:AUTOGEN hark_05_data_storage_schema -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_history -->
## History API

SQLite is compiled into the binary rather than taken from the system: `rusqlite` 0.44.0 with the `bundled` feature (through `libsqlite3-sys` 0.41.0), which ships SQLite 3.55.0 ([hark-store/Cargo.toml](../../crates/hark-store/Cargo.toml)). Every `Store` owns one synchronous `rusqlite::Connection`. File-backed connections request WAL mode, use `synchronous = NORMAL`, and wait up to five seconds when the database is busy, which supports the app's one-writer arrangement with a UI reader and a search reader ([lib.rs:57](../../crates/hark-store/src/lib.rs#L57), [lib.rs:211-225](../../crates/hark-store/src/lib.rs#L211-L225)).

| Method | Behavior |
|---|---|
| `record(d, capture)` | In one transaction, inserts the content row when `capture` is on, then records a numeric event and updates lifetime stats. When `d.delivered` is false it stops after the row: no counter ticks and no numeric event is written ([lib.rs:277-336](../../crates/hark-store/src/lib.rs#L277-L336)) |
| `entries(search, limit, offset)` | Returns newest first by `(ts_ms DESC, id DESC)`; searches both raw and final text; each `Entry` carries its `delivered` flag ([lib.rs:363-447](../../crates/hark-store/src/lib.rs#L363-L447)) |
| `entry_count(search)` | Counts rows using the same blank/search semantics as `entries` ([lib.rs:486-536](../../crates/hark-store/src/lib.rs#L486-L536)) |
| `search_entries(query, limit, cancelled)`, `search_meetings(query, cancelled)` | The same answers as `entries` plus both counts, and as `meetings`, for a search that may be abandoned: `cancelled` is checked on every row and ends the scan with `StoreError::Cancelled`. A page that comes back short already holds every match, so the matching count costs no second scan ([search.rs](../../crates/hark-store/src/search.rs)) |
| `entry_exists(id, ts_ms)`, `meeting_exists(id)` | Fast checks so a page can drop rows deleted while a newer search is still running ([search.rs](../../crates/hark-store/src/search.rs)) |
| `delete_entry(id)` | Deletes one row and returns `false` when it was already absent. The [UI writer](../../crates/hark-app/src/storage/mod.rs) first checks both the entry ID and timestamp to guard against ID reuse ([lib.rs:538-544](../../crates/hark-store/src/lib.rs#L538-L544)) |
| `clear_entries()` | Deletes all history rows and every suggested term, answered or not, without changing numeric Insights or lifetime stats ([lib.rs:546-555](../../crates/hark-store/src/lib.rs#L546-L555)) |
| `unread_dictations()`, `read_dictations(max_entries, max_chars)` | Counts, or returns newest first, the dictations no suggestion check has read. Uses the raw transcript and skips invocation rows. Older unread rows beyond the limits are never read ([suggestions.rs](../../crates/hark-store/src/suggestions.rs)) |
| `save_suggestions(found, through_ms, now_ms)` | In one transaction, stores what a check found and marks its dictations read. A pair already on file, in any case, only has its count raised, so an answer stands ([suggestions.rs](../../crates/hark-store/src/suggestions.rs)) |
| `pending_suggestions()`, `answer_suggestion(id, status)` | Lists unanswered pairs, most often heard first, and records an answer ([suggestions.rs](../../crates/hark-store/src/suggestions.rs)) |

**Deleting one row.** SQLite can reuse a deleted row ID. History sends the selected entry's ID and timestamp together. The single writer checks both values immediately before deletion and ignores a stale request if they no longer match ([entry key](../../crates/hark-app/src/storage/mod.rs#L41-L57), [delete command](../../crates/hark-app/src/storage/mod.rs#L365-L369), [regression test](../../crates/hark-app/src/storage/mod.rs#L618-L640)).

**Undelivered rows.** `NewDictation::delivered` is false when the words were transcribed but never reached the cursor: the paste failed, or the user retried a failed clip from History, where nothing is pasted (see [Architecture](ARCHITECTURE.md#failure-modes)). Such a row exists so the words are not lost, but it is not a completed dictation. "Words dictated" and "time saved" credit text that reached the user's app, and the row's `total_ms` is a release-to-inject time that never completed. So `record` commits after the insert and returns before the stats update and the numeric event. With capture off and `delivered` false, nothing is written at all. The user may still copy the text out of History; Hark cannot observe that, so it is not counted either ([lib.rs:121-128](../../crates/hark-store/src/lib.rs#L121-L128), [lib.rs:277-336](../../crates/hark-store/src/lib.rs#L277-L336), [store.rs:80-127](../../crates/hark-store/tests/store.rs#L80-L127)).

With a blank search, SQLite selects just the requested page and Hark decrypts those entries in place. With a query, Hark decrypts rows newest first, skips the requested number of matches and stops once the page is full. `%`, `_` and `\` are literal characters. Counting matches scans both text fields across the whole history ([lib.rs:404-447](../../crates/hark-store/src/lib.rs#L404-L447), [lib.rs:496-522](../../crates/hark-store/src/lib.rs#L496-L522), [encryption tests](../../crates/hark-store/tests/encryption.rs)).

Sources: [crates/hark-store/src/lib.rs:211-225](../../crates/hark-store/src/lib.rs#L211-L225), [crates/hark-store/src/lib.rs:277-447](../../crates/hark-store/src/lib.rs#L277-L447), [crates/hark-store/src/lib.rs:486-555](../../crates/hark-store/src/lib.rs#L486-L555), [crates/hark-store/tests/store.rs:80-268](../../crates/hark-store/tests/store.rs#L80-L268)
<!-- END:AUTOGEN hark_05_data_storage_history -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_stats -->
## Lifetime Stats and Detailed Insights

`Stats` holds lifetime counts and summed durations: dictations, words, captured audio, STT, cleanup, release-to-inject time, and the timestamp from which counters apply. Recording a completed dictation updates those counters, its numeric event, and the optional transcript row in one transaction. History capture controls only the transcript row. A dictation that was transcribed but never pasted (`delivered = 0`) is left out of all of it: it adds to no lifetime counter, writes no numeric event, and is skipped by the opted-in word analysis, which reads only `delivered = 1` rows. When capture is enabled and storage is available, it still appears in History and counts toward `entry_count` ([lib.rs:277-336](../../crates/hark-store/src/lib.rs#L277-L336), [patterns.rs:24-35](../../crates/hark-store/src/insights/patterns.rs#L24-L35), `undelivered_rows_are_not_counted_or_analysed_as_completed_dictations` in [tests/insights.rs](../../crates/hark-store/tests/insights.rs)).

Word counting uses whitespace tokenization ([lib.rs:608-627](../../crates/hark-store/src/lib.rs#L608-L627)). Ordinary dictations credit inserted `final_text`; invocation dictations credit `raw_text` so a short trigger does not inflate dictated-word totals. Numeric events also store the full inserted word count when an invocation fired. The UI calls this **Words in invocation output**: anywhere-scope invocations include surrounding speech, so it is not a count of only the configured expansion.

Each numeric event records timestamp, words, measured clip duration, completion latency, provider/voice labels, invocation flag/output word count, actual Spellbook replacements, and a foreground app label if `[insights] track_apps` is on. Neither transcript text, invocation phrases, expansion text, window/document titles, nor audio is copied into that table. Correction totals include both local Spellbook passes; they do not estimate cloud cleanup edits or transcription accuracy.

Migration 005 backfills only surviving history within retention and at or after the last stats reset. Recoverable counts and latency remain usable; unknown duration, correction counts, and app labels stay NULL. `insight_tracking.since_ts_ms` starts when complete numeric recording begins, separately from the oldest backfilled row. The query reports coverage for selected and preceding periods rather than treating sparse legacy history as a complete record.

### Aggregation and interpretation

`Store::insights` builds day buckets in the requested local timezone, including empty dates. Range starts are found by subtracting calendar days from today's local date and resolving each date's midnight through jiff's `ZonedDateTime`, so a range that crosses a DST change still starts at local midnight ([query.rs:74-92](../../crates/hark-store/src/insights/query.rs#L74-L92)). Selected periods are inclusive calendar days ending today; UI choices are 7, 30, and 90 days. Activity covers 366 local dates. Current streak ends today, or yesterday if today is empty; longest streak is the longest observed run within retained numeric history. It is not an all-time streak claim.

Pace divides words from measured rows by those rows' clip durations. With no measured clip duration there is no pace, and Insights shows a dash. Estimated time saved subtracts measured clip duration from a 40 WPM typing baseline and floors at zero; missing durations are excluded from both numerator and denominator. Clip time includes capture padding. Median/p95 use recorded completion latencies; these are not failure-rate statistics. Provider, voice, optional app, and busiest-hour aggregates use the same selected period; absent app labels are counted separately.

If a live hold exceeds `max_hold_s`, Hark drops the stream and uses the most recent clip on release ([stream.rs:64-84](../../crates/hark-pipeline/src/stream.rs#L64-L84), [window.rs:32-56](../../crates/hark-audio/src/window.rs#L32-L56)). For a delivered dictation, Insights records the duration of the same clip used for transcription ([hear.rs:65-120](../../crates/hark-pipeline/src/worker/hear.rs#L65-L120), [persistence.rs:7-29](../../crates/hark-store/src/insights/persistence.rs#L7-L29)).

Opted-in word analysis uses the final text for ordinary dictations and the spoken text for invocations. It counts `save`, `'save'` and `‘Save’` together and treats `don't` and `don’t` as the same single word. It excludes common words from individual counts and includes two- and three-word phrases containing at least one other word. The worker reports coverage and truncation at 5,000 recent entries or 200,000 tokens. Derived words and phrases stay in memory ([patterns.rs:9-16](../../crates/hark-store/src/insights/patterns.rs#L9-L16), [patterns.rs:42-89](../../crates/hark-store/src/insights/patterns.rs#L42-L89), [regression test](../../crates/hark-store/src/insights/patterns.rs#L110-L148)).

### Reset and deletion

`reset_stats(now_ms)` zeroes lifetime counters, removes all numeric events/app labels, and restarts numeric tracking. It preserves transcripts, Spellbook, and invocations. Consequently opted-in word analysis can still calculate results from retained transcripts after a numeric reset. Deleting or clearing history removes the text available to that analysis but preserves numeric details until they expire or are reset.

Sources: [store lifecycle](../../crates/hark-store/src/lib.rs), [Insights types](../../crates/hark-store/src/insights/types.rs), [queries](../../crates/hark-store/src/insights/query.rs), [word analysis](../../crates/hark-store/src/insights/patterns.rs), [migration/backfill](../../crates/hark-store/src/insights/persistence.rs), [regression tests](../../crates/hark-store/tests/insights.rs).
<!-- END:AUTOGEN hark_05_data_storage_stats -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_retention -->
## Retention and Pruning

`Retention` combines `max_entries` and `max_age_days`; configuration validation requires both to be at least one, while the store simply executes the supplied policy. Defaults are 1,000 entries and 90 days ([lib.rs:164-172](../../crates/hark-store/src/lib.rs#L164-L172), [hark-config lib.rs:286-295](../../crates/hark-config/src/lib.rs#L286-L295), [hark-config history.rs:29-39](../../crates/hark-config/src/history.rs#L29-L39)).

`Store::prune` applies both rules in one transaction:

1. Delete rows with `ts_ms < now_ms - max_age_days * 86_400_000`. The boundary is strict, so an entry exactly at the cutoff remains.
2. Order the survivors newest-first by timestamp and id, then delete everything after `max_entries`.

It also deletes suggested terms left unanswered past the age limit. Answered ones stay, because they stop the same pair from being suggested again.

The return value includes deleted history rows, expired suggestions and expired numeric Insight events. Pruning never changes lifetime stats, even when both rules remove history in the same call ([lib.rs:338-361](../../crates/hark-store/src/lib.rs#L338-L361), [store.rs:318-401](../../crates/hark-store/tests/store.rs#L318-L401)). Undelivered rows are ordinary history rows to retention: they count toward `max_entries` and age out like any other.

The storage worker prunes after each delivered or undelivered record. Starting the dictation worker also queues a prune so saved limits take effect even before the next dictation ([storage/mod.rs:342-364](../../crates/hark-app/src/storage/mod.rs#L342-L364), [pipeline.rs:325-338](../../crates/hark-app/src/pipeline.rs#L325-L338)).

Numeric Insights have a separate fixed 366-day retention. Events older than `now_ms - 366 × 86,400,000` are physically pruned when opening the database or applying retention after a recording/pipeline start. Insights queries exclude expired rows even before that pruning; lifetime counters are unaffected. Transcript retention and capture settings do not remove these numeric rows. Calendar grouping follows local dates even though expiry is a fixed elapsed-time cutoff ([persistence](../../crates/hark-store/src/insights/persistence.rs), [query](../../crates/hark-store/src/insights/query.rs)).

Meeting audio has a separate limit of 5,120 MiB by default. The storage worker measures known recording folders for the Settings preview and scans again before eviction. If measurement fails, Settings offers **Retry scan** and the worker skips eviction ([meeting.rs:134-148](../../crates/hark-config/src/meeting.rs#L134-L148), [recordings.rs:40-62](../../crates/hark-app/src/ui/settings/meetings/recordings.rs#L40-L62), [storage/meetings.rs:411-451](../../crates/hark-app/src/storage/meetings.rs#L411-L451)).

Hark removes the oldest eligible audio first and keeps transcripts and notes. It skips active recordings and folders marked `.finishing`, `.transcript-pending` or `.transcript-unsaved`. Before removal the worker claims the recording, checks the markers again and holds the claim through the database update. This also protects a rerun that started after the scan. Meetings shows one notice per overage if protected audio exceeds a positive cap ([eviction plan](../../crates/hark-meeting/src/storage.rs#L38-L67), [markers](../../crates/hark-app/src/storage/meetings.rs#L403-L407), [claim](../../crates/hark-pipeline/src/meeting/protection.rs#L26-L53), [removal](../../crates/hark-app/src/storage/meetings.rs#L453-L497), [notice](../../crates/hark-app/src/meeting.rs#L360-L365)).

**Delete all meeting audio** applies the same protections with a zero cap. Settings waits for the worker to report whether any protected recordings remain or a deletion failed. It requests a fresh measurement even after a partial failure ([storage/meetings.rs:276-298](../../crates/hark-app/src/storage/meetings.rs#L276-L298), [recordings.rs:128-163](../../crates/hark-app/src/ui/settings/meetings/recordings.rs#L128-L163), [recordings.rs:188-210](../../crates/hark-app/src/ui/settings/meetings/recordings.rs#L188-L210)).
<!-- END:AUTOGEN hark_05_data_storage_retention -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_integration -->
## App Integration

Hark derives separate database and audio keys from the master key in the OS keychain or the `HARK_STORAGE_KEY` override. The `hark-storage` thread owns the writer and answers requests for recent entries and Insights. The UI uses a second connection for history and meeting views ([keychain/lib.rs:312-325](../../crates/hark-keychain/src/lib.rs#L312-L325), [crypto/lib.rs:217-240](../../crates/hark-crypto/src/lib.rs#L217-L240), [storage/mod.rs:214-267](../../crates/hark-app/src/storage/mod.rs#L214-L267), [storage/mod.rs:374-385](../../crates/hark-app/src/storage/mod.rs#L374-L385)).

The `hark-search` thread opens its own encrypted connection on the first search. It decrypts rows as it scans and keeps no decrypted index. Changing the query cancels the old scan at the next row. Writes during a scan lead to one follow-up search, so a stream of new meeting lines cannot keep restarting the search before it returns results ([search.rs:189-233](../../crates/hark-app/src/storage/search.rs#L189-L233), [live_search.rs:38-76](../../crates/hark-app/src/ui/live_search.rs#L38-L76), [lib.rs:414-423](../../crates/hark-store/src/lib.rs#L414-L423)).

The dictation event pump keeps sending eligible records to storage even if the UI receiver closes first. If storage is unavailable, the History banner still offers **Copy text** or **Try again** from memory ([pipeline.rs:722-776](../../crates/hark-app/src/pipeline.rs#L722-L776), [History](../../crates/hark-app/src/ui/history/mod.rs#L102-L121), [recovery.rs:151-193](../../crates/hark-app/src/ui/history/recovery.rs#L151-L193)).

| Pipeline event | With storage available |
|---|---|
| `Injected` | `Record` uses the run’s capture and retention settings. It updates counters and numeric Insights even when history capture is off. |
| `NotPasted` or `Recovered` | With capture on, `RecordUndelivered` saves a row marked `delivered = false`. These rows contribute no statistics. |
| `PastedLast` or `Cancelled` | No database command. Reusing a dictation adds no duplicate row or count. |

The worker timestamps the record, commits it and then applies retention. When history capture is enabled, Hark seeds paste-last with the newest saved entry’s final text at startup ([storage/mod.rs:342-364](../../crates/hark-app/src/storage/mod.rs#L342-L364), [app.rs:88-94](../../crates/hark-app/src/app.rs#L88-L94)).

Successful writes advance a shared generation and wake the root viewport. A separate dictation generation keeps meeting-only writes from invalidating Home and Insights. If a record committed before pruning failed, the next successful write also refreshes those caches. Insights discards outdated replies when the date, range or word-analysis setting changes ([storage/mod.rs:270-326](../../crates/hark-app/src/storage/mod.rs#L270-L326), [insights_cache.rs:35-78](../../crates/hark-app/src/ui/insights_cache.rs#L35-L78)).

On ordinary exit the writer drains queued commands after the last sender closes. Hark waits up to 500 ms for the writer and separately up to 500 ms for the cancelled search worker. For an update, the installer instead waits for explicit confirmation from the writer after the app closes. If the channel closes without confirmation or 15 seconds elapse, Hark cancels the update and tries to reopen ([storage/mod.rs:33-39](../../crates/hark-app/src/storage/mod.rs#L33-L39), [storage/mod.rs:190-212](../../crates/hark-app/src/storage/mod.rs#L190-L212), [search.rs:162-179](../../crates/hark-app/src/storage/search.rs#L162-L179), [update.rs:88-105](../../crates/hark-app/src/update.rs#L88-L105), [main.rs:110-130](../../crates/hark-app/src/main.rs#L110-L130)).

### Meeting audio recovery

With storage and its audio key available, the first valid settings queue `MeetingCmd::Recover` once, even when Meetings is off. The UI polls the reply without blocking. Coordinator startup waits for the worker to finish checking interrupted recordings, so it cannot archive the WAVs while the worker measures them ([meeting.rs:113-129](../../crates/hark-app/src/meeting.rs#L113-L129), [meeting.rs:149-189](../../crates/hark-app/src/meeting.rs#L149-L189), [meeting.rs:341-359](../../crates/hark-app/src/meeting.rs#L341-L359)).

The worker repairs unfinished spools with the audio key. It derives the end time from the longest recovered PCM track and counts physical bytes, including encryption overhead, separately for storage usage. An unreadable or unrecognized spool leaves the row open for a later recovery attempt. If only the size scan fails, the worker records zero bytes ([storage/meetings.rs:502-562](../../crates/hark-app/src/storage/meetings.rs#L502-L562), [recovery tests](../../crates/hark-app/src/storage/meetings.rs#L721-L766)).

When Meetings is enabled, the coordinator also repairs audio and resumes interrupted processing. The finisher verifies `audio.mp3.tmp` and renames it to `audio.mp3` before deleting `me.wav` and `them.wav`. A resumed finisher leaves a published archive alone. If a single WAV remains beside the archive, exports and final passes use the archive only after verifying it. If verification fails, Hark declines to select either file ([recovery.rs:11-89](../../crates/hark-pipeline/src/meeting/coordinator/recovery.rs#L11-L89), [mp3.rs:129-150](../../crates/hark-audio/src/mp3.rs#L129-L150), [mp3.rs:225-277](../../crates/hark-audio/src/mp3.rs#L225-L277)).

| Files beside a published archive | Startup recovery |
|---|---|
| One WAV | Its length is a lower bound because the missing channel may have lasted longer. Remove the WAV only if the archive decodes to a nonzero frame count at least as long. If verification fails, keep both files. |
| Both WAVs | Check the sources end to end. A verified stereo archive within one second of the longer track can replace both. Recovery may discard a short or corrupt archive only if the WAVs contain audio and Hark can read the archive in full. An unexpectedly long archive or a read error leaves the files in place. |
| No WAVs | Leave the published archive in place. |

Recovery removes an interrupted temporary MP3 and continues checking any published copy. Verification requires nonempty stereo audio and, for MP3s with gapless timing tags, at least the declared frame count ([mp3.rs:304-362](../../crates/hark-audio/src/mp3.rs#L304-L362), [source checks](../../crates/hark-audio/src/mp3.rs#L419-L460), [WAV checks](../../crates/hark-audio/src/mp3.rs#L474-L497), [decode.rs:195-215](../../crates/hark-audio/src/mp3/decode.rs#L195-L215), [recovery tests](../../crates/hark-audio/src/mp3/tests.rs#L234-L463)).

The coordinator reserves recording folders before it starts any finisher. A recovery failure leaves the folder protected and the markers intact. When both `.finishing` and a valid `.transcript-pending` schedule exist, Hark resumes the scheduled retry only, avoiding a second initial pass. A lone `.transcript-unsaved` marker protects the audio across restarts without scheduling another upload ([recovery.rs:23-91](../../crates/hark-pipeline/src/meeting/coordinator/recovery.rs#L23-L91), [audio migration](../../crates/hark-audio/src/mp3.rs#L361-L397)).

### Meeting edits and deletion

The meeting pump routes both final passes and reruns through `MeetingCmd::ReplaceTranscript`. The processing worker waits for the writer to confirm the commit before using the new lines for speaker names or notes. If a rerun cannot confirm the save, it protects the audio and attempts to create `.transcript-unsaved` when no earlier marker exists ([pump](../../crates/hark-app/src/meeting.rs#L466-L536), [reply](../../crates/hark-pipeline/src/meeting/mod.rs#L201-L222), [finisher](../../crates/hark-pipeline/src/meeting/finish.rs#L195-L230), [rerun](../../crates/hark-pipeline/src/meeting/rerun.rs#L60-L114)).

For a **Gemini final pass**, the writer checks the saved SQLite lines even after a restart leaves the in-memory transcript empty. Each five-minute window containing a saved line needs nonblank output on the same channel. If a line crosses a boundary, the span from the first to the last returned segment in each window must overlap the line. A missing window or channel leaves the entire saved transcript intact ([coverage rule](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L12-L61), [writer check](../../crates/hark-app/src/storage/meetings.rs#L308-L348), [restart regression](../../crates/hark-app/src/meeting/replacement_tests.rs#L141-L166)).

`MeetingCmd::AssignSpeaker` returns `Ok(true)` when moving a line makes notes stale and prompts a rewrite. The UI treats a lost reply as a failure ([assign.rs:30-56](../../crates/hark-app/src/ui/meetings/assign.rs#L30-L56)). If the line disappeared or the write failed, the worker wakes the UI to show the error without invalidating either cache ([meetings.rs:235-254](../../crates/hark-app/src/storage/meetings.rs#L235-L254), [mod.rs:270-326](../../crates/hark-app/src/storage/mod.rs#L270-L326), [mod.rs:469-514](../../crates/hark-app/src/storage/mod.rs#L469-L514)). `SpeakerNames` applies suggested names and `RefreshedNotes` preserves checked action items. For a rerun the writer resolves old speaker names in the notes before resetting the roster ([notes and names](../../crates/hark-app/src/storage/meetings.rs#L183-L234), [rerun transaction](../../crates/hark-app/src/storage/meetings.rs#L359-L376)).

Meeting deletion has an explicit reply channel. The worker deletes the recording directory before the database row, treating only an already-absent recording directory as benign. Filesystem failure preserves the meeting row and its relation to any remaining audio, permitting a retry instead of leaving unknown orphaned audio. Filesystem removal and the database write are not one transaction: partial audio removal cannot be undone, and a later database failure is reported separately so a retry can finish the row deletion. The worker wakes the root viewport even when deletion fails without changing the generation; the detail view waits for acknowledgement before claiming success ([deletion implementation and fixtures](../../crates/hark-app/src/storage/meetings.rs), [worker wakeup](../../crates/hark-app/src/storage/mod.rs), [UI reply handling](../../crates/hark-app/src/ui/meetings/detail.rs)).

Sources: [Storage commands](../../crates/hark-app/src/storage/mod.rs#L59-L102), [meeting changes](../../crates/hark-app/src/storage/meetings.rs#L170-L304), [deletion tests](../../crates/hark-app/src/storage/meetings.rs#L767-L821), [event routing](../../crates/hark-app/src/pipeline.rs#L722-L776), [pipeline events](../../crates/hark-pipeline/src/events.rs#L100-L155)
<!-- END:AUTOGEN hark_05_data_storage_integration -->

---

Gemini playback-speaker IDs reserve the high bit and encode the five-minute window
alongside its local speaker number. They are stored as `them:<id>` speaker keys
and remain separate identities in storage, rename controls, and exports; only
giving two of them the same name shows them as one person
([parse](../../crates/hark-stt/src/meeting_gemini.rs),
[label](../../crates/hark-meeting/src/speakers.rs#L98-L110)).

Mac native capture and UI use the same local history and meeting storage workers as Windows. Permission changes restart capture without replacing the data directory. Updates stage their DMG outside the signed app and replace only the app bundle; settings, keychain credentials, meeting audio and history remain in their existing OS locations ([app lifecycle](../../crates/hark-app/src/app.rs), [Mac updater](../../crates/hark-update/src/macos.rs)).

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `stray_plaintext_rows_written_by_older_build_are_encrypted_on_reopen_without_residue` ([hark-store/tests/encryption.rs](../../crates/hark-store/tests/encryption.rs)): rows from an older build do not stay readable on disk.
- `newer_schema_user_version_fails_closed` ([hark-store/tests/encryption.rs](../../crates/hark-store/tests/encryption.rs)): an older Hark refuses a newer database.
- `failed_audio_delete_preserves_the_record_for_retry` ([hark-app/src/storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs)): a failed deletion can be tried again.
