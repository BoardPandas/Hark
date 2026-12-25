<!-- PAGE_ID: hark_05_data_storage -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-store/src/lib.rs:1-585](../../crates/hark-store/src/lib.rs#L1-L585)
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
- [crates/hark-app/src/storage/mod.rs:1-365](../../crates/hark-app/src/storage/mod.rs#L1-L365)
- [crates/hark-app/src/storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs)
- [crates/hark-app/src/pipeline.rs:522-581](../../crates/hark-app/src/pipeline.rs#L522-L581)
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
(migrations 001-009, including 005 for bounded numeric Insights and a
tracking-coverage timestamp, 007 for meeting speaker names, per-line
speaker overrides and the stale-notes stamp, 008 for the `delivered`
flag on history rows, and 009 for 256-bit AES-256-GCM at-rest encryption of
sensitive user text columns); schema 7 does not touch it.
Migration attempts a versioned TOML backup before saving; failure keeps
the in-memory settings usable, and a failed backup leaves the original file alone
([config persistence](../../crates/hark-config/src/load_save.rs#L52-L124),
[migration fixtures](../../crates/hark-config/src/meeting.rs)).

> **Related Pages**: [Architecture](ARCHITECTURE.md), [Configuration and Secrets](CONFIGURATION.md), [Desktop UI](../features/DESKTOP_UI.md)

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_overview -->
## Overview

The desktop app opens two encrypted connections to `<data-dir>/hark.db` with `Store::open_encrypted`. Both receive the same database key ring. `Store::open` is a separate plaintext API that refuses encrypted databases. The app never falls back to it ([storage/mod.rs:177-195](../../crates/hark-app/src/storage/mod.rs#L177-L195), [lib.rs:160-177](../../crates/hark-store/src/lib.rs#L160-L177), [crypto.rs:110-158](../../crates/hark-store/src/crypto.rs#L110-L158)).

Hark encrypts dictation text and invocation triggers, meeting titles, notes, transcript segments and speaker names. Each AES-256-GCM envelope authenticates the field it belongs to. Meeting fields also bind the meeting ID, and speaker names bind the speaker key. Numeric statistics, timestamps and provider labels remain available for SQLite queries. The transcript-bearing `NewDictation` and `Entry` types omit `Debug` to keep their contents out of debug output ([crypto.rs:17-43](../../crates/hark-store/src/crypto.rs#L17-L43), [aead.rs:127-182](../../crates/hark-crypto/src/aead.rs#L127-L182), [lib.rs:83-129](../../crates/hark-store/src/lib.rs#L83-L129)).

Meeting audio lives beside the database under `<data-dir>/meetings/<id>/`. The recorder writes encrypted microphone and playback WAV files. With compression enabled the finisher archives them as a stereo MP3. The storage worker handles database changes, audio eviction and deletion ([recorder.rs:169-207](../../crates/hark-pipeline/src/meeting/recorder.rs#L169-L207), [mp3.rs:225-277](../../crates/hark-audio/src/mp3.rs#L225-L277), [storage/meetings.rs:252-276](../../crates/hark-app/src/storage/meetings.rs#L252-L276)).

| Platform | Data directory |
|---|---|
| Windows | `%APPDATA%\hark` |
| macOS | `~/Library/Application Support/hark` |
| Linux | `$XDG_DATA_HOME/hark` when that variable is absolute; otherwise `~/.local/share/hark` |

If the data directory, storage keys or encrypted database are unavailable at startup, **History** shows the error. Hark cannot save history, update statistics, recover meeting audio or start a recording in that session. Push-to-talk can still transcribe and insert text with a working speech provider or local model. Restore access and restart Hark to reopen storage ([lib.rs:321-342](../../crates/hark-config/src/lib.rs#L321-L342), [app.rs:479-509](../../crates/hark-app/src/app.rs#L479-L509), [app.rs:78-108](../../crates/hark-app/src/app.rs#L78-L108), [History](../../crates/hark-app/src/ui/history/mod.rs#L97-L106), [meeting.rs:101-127](../../crates/hark-app/src/meeting.rs#L101-L127)).
<!-- END:AUTOGEN hark_05_data_storage_overview -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_schema -->
## Schema

The schema is an append-only sequence of nine embedded migrations. `PRAGMA user_version` records how many have been applied; opening an older database runs only the remaining migrations, each in its own transaction, while opening a database whose `user_version` exceeds `MIGRATIONS.len()` fails closed with `StoreError::UnsupportedSchemaVersion` so an older binary can never silently corrupt or write plaintext into a newer schema ([lib.rs](../../crates/hark-store/src/lib.rs)).

| Migration | Change | Compatibility behavior |
|---|---|---|
| `001_init.sql` | Creates `entries`, its timestamp index, and singleton `stats` | The app seeds stats row `id = 1` without replacing existing counters ([001_init.sql:1-31](../../crates/hark-store/migrations/001_init.sql#L1-L31), [lib.rs:222-227](../../crates/hark-store/src/lib.rs#L222-L227)) |
| `002_stats_total_ms.sql` | Adds `stats.total_ms NOT NULL DEFAULT 0` | Existing counters survive; pre-migration dictations contribute zero to the new sum ([002_stats_total_ms.sql:1-8](../../crates/hark-store/migrations/002_stats_total_ms.sql#L1-L8), [store.rs:507-546](../../crates/hark-store/tests/store.rs#L507-L546)) |
| `003_entries_invocation.sql` | Adds nullable `entries.invocation` | Existing rows read as non-invocations; new rows round-trip the trigger ([003_entries_invocation.sql:1-6](../../crates/hark-store/migrations/003_entries_invocation.sql#L1-L6), [store.rs:430-505](../../crates/hark-store/tests/store.rs#L430-L505)) |
| `004_meetings.sql` | Adds `meetings`, `meeting_segments`, `meeting_speakers`, and an external-content FTS5 index over segment text | A fresh table set; nothing pre-existing to migrate. `meeting_segments`/`meeting_speakers` cascade-delete with their meeting, which only takes effect because `Store::init` now turns `PRAGMA foreign_keys` on for every connection ([004_meetings.sql](../../crates/hark-store/migrations/004_meetings.sql), [lib.rs:204-206](../../crates/hark-store/src/lib.rs#L204-L206)) |
| `005_insight_events.sql` | Adds indexed `insight_events` and singleton `insight_tracking` | Backfills retained, post-reset history within 366 days; keeps historical duration, corrections, and app identity NULL. Does not increment existing lifetime counters ([migration](../../crates/hark-store/migrations/005_insight_events.sql), [backfill](../../crates/hark-store/src/insights/persistence.rs)) |
| `006_meeting_transcript_status.sql` | Adds nullable `meetings.transcript_status`: `pending` or `pending:<unix ms>` while a final-pass retry is scheduled, `failed:<reason>` once Hark stops trying, NULL when nothing is outstanding | No default and no backfill: every earlier meeting reads NULL. The stored text is a label, never transcript content; `hark-pipeline` owns the vocabulary and the store only reads and writes it ([migration](../../crates/hark-store/migrations/006_meeting_transcript_status.sql), [meetings.rs:347-357](../../crates/hark-store/src/meetings.rs#L347-L357)) |
| `007_meeting_speakers.sql` | Adds `meeting_speaker_names` (`meeting_id`, `speaker_key`, `display_name`, `source` = `user` or `guess`, `evidence_ms`; keyed by meeting and speaker key, never by name), nullable `meeting_segments.speaker_override` (the key a line was moved to; NULL = as transcribed) and nullable `meetings.notes_stale_ms` | Copies every 004 rename in SQL inside the migration transaction, as `them:<n>` with source `user`, so dormant meetings migrate too. The legacy `meeting_speakers` table remains until encryption clears its rows. Speaker keys are opaque text here: `hark_meeting::speakers` owns the vocabulary ([007_meeting_speakers.sql](../../crates/hark-store/migrations/007_meeting_speakers.sql), [meeting_speakers.rs](../../crates/hark-store/tests/meeting_speakers.rs)) |
| `008_entries_delivered.sql` | Adds `entries.delivered INTEGER NOT NULL DEFAULT 1`: 1 when the text was pasted, 0 when it was transcribed but never reached the cursor (the paste failed, or the clip was retried later from History) | Every existing row reads as delivered, which is true: before this migration a row was only ever written after a successful paste. The column is not a stats input ([008_entries_delivered.sql:1-9](../../crates/hark-store/migrations/008_entries_delivered.sql#L1-L9), [store.rs:129-167](../../crates/hark-store/tests/store.rs#L129-L167)) |
| `009_encrypted_storage.sql` | Creates `store_meta` (`encryption_version`, `key_id`, `key_verify`) while `ensure_encrypted` drops the plaintext `meeting_segments_fts` virtual table and its three sync triggers and clears frozen `meeting_speakers` | Eliminates unencrypted FTS5 shadow tables and legacy speaker copies on disk. Immediately after schema migrations, `ensure_encrypted` verifies `key_verify`, migrates legacy plaintext databases (or self-heals any stray unprefixed plaintext cells written when a pre-0.73 build opened a `user_version = 9` database) across `entries`, `meetings`, `meeting_segments`, and `meeting_speaker_names` in one transaction without ever overwriting prefixed ciphertexts, then checkpoints WAL and runs `VACUUM` so freed plaintext pages are overwritten ([009_encrypted_storage.sql](../../crates/hark-store/migrations/009_encrypted_storage.sql), [crypto.rs](../../crates/hark-store/src/crypto.rs), [encryption tests](../../crates/hark-store/tests/encryption.rs)) |

Four partial indexes sit outside this sequence: `idx_entries_plaintext`, `idx_meetings_plaintext`, `idx_meeting_segments_plaintext`, and `idx_meeting_speaker_names_plaintext`. Each lists the rows of its table where a content column lacks the `hark:enc:v1:` prefix, so the stray-plaintext check on every open reads four normally empty indexes instead of the whole database. They store rowids only, never content. `ensure_encrypted` creates any that are missing or differ from the expected definition, and scans the tables when it cannot. They do not raise `user_version`, so builds from 0.74.3 on still open the database after a rollback, and SQLite keeps the indexes current while an older build writes. A future migration that drops or rebuilds an indexed column must drop its index first; the next open recreates it ([crypto.rs](../../crates/hark-store/src/crypto.rs)).

`Store::meetings` searches encrypted data in memory. A meeting matches if the title contains the query or if every query word appears somewhere in its transcript, even across segments. Both comparisons ignore case. Transcript search also folds common Latin accents in both the query and the decrypted text. `resume` matches `résumé`, but `resum` does not ([meetings.rs:165-190](../../crates/hark-store/src/meetings.rs#L165-L190), [meetings.rs:524-561](../../crates/hark-store/src/meetings.rs#L524-L561), [encryption.rs:59-75](../../crates/hark-store/tests/encryption.rs#L59-L75)). History searches raw and final text by case-insensitive substring ([lib.rs:366-395](../../crates/hark-store/src/lib.rs#L366-L395)).

Meeting summaries read a notes-presence flag. SQL `NULL` means absent, and every stored value counts as present, including empty text. SQLite can compute the flag without reading the notes payload from overflow pages. Meeting detail reads the full notes separately, so corrupt notes can appear present in a summary and still produce an error when detail loads ([meetings.rs:128-149](../../crates/hark-store/src/meetings.rs#L128-L149), [meetings.rs:596-622](../../crates/hark-store/src/meetings.rs#L596-L622)).

```mermaid
erDiagram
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

`entries`, `stats`, and `insight_events` intentionally have independent lifecycles. Clearing history deletes only entries; resetting stats zeroes the fixed stats row, deletes numeric events, and restarts the tracking timestamp ([lib.rs:493-496](../../crates/hark-store/src/lib.rs#L493-L496), [lib.rs:517-533](../../crates/hark-store/src/lib.rs#L517-L533)). `audio_ms` feeds lifetime stats and new numeric events, but is not stored on each transcript history entry ([lib.rs:83-129](../../crates/hark-store/src/lib.rs#L83-L129)).

Sources: [crates/hark-store/src/lib.rs:36-48](../../crates/hark-store/src/lib.rs#L36-L48), [crates/hark-store/src/lib.rs:192-255](../../crates/hark-store/src/lib.rs#L192-L255), [crates/hark-store/migrations/008_entries_delivered.sql:1-9](../../crates/hark-store/migrations/008_entries_delivered.sql#L1-L9), [crates/hark-store/migrations/001_init.sql:1-31](../../crates/hark-store/migrations/001_init.sql#L1-L31), [crates/hark-store/migrations/002_stats_total_ms.sql:1-8](../../crates/hark-store/migrations/002_stats_total_ms.sql#L1-L8), [crates/hark-store/migrations/003_entries_invocation.sql:1-6](../../crates/hark-store/migrations/003_entries_invocation.sql#L1-L6), [crates/hark-store/migrations/004_meetings.sql](../../crates/hark-store/migrations/004_meetings.sql), [crates/hark-store/migrations/006_meeting_transcript_status.sql](../../crates/hark-store/migrations/006_meeting_transcript_status.sql), [crates/hark-store/src/meetings.rs](../../crates/hark-store/src/meetings.rs)

`replace_meeting_segments` and `reprocess_meeting_segments` share one transaction for replacing a transcript. After encrypting the new text and deleting the old rows, the store prepares one `INSERT` if there are replacement segments and reuses it for each row in input order. It drops the statement before updating the refined flag and committing. Explicit reprocessing also clears speaker names and the notes-stale stamp and can write encrypted notes with the old names baked in. The title is untouched. A failed insert rolls the whole transaction back, notes included. [Meeting storage](../../crates/hark-store/src/meetings.rs#L221-L308)

The speaker API keeps the user's choices safe: `set_speaker_name` writes a user row (an empty name deletes it); `apply_speaker_names` upserts guesses and the "Your name" row with `WHERE meeting_speaker_names.source = 'guess'`, so a user's name is never overwritten; `assign_segment_speaker` updates the override only `WHERE id = ? AND meeting_id = ?` and, in the same transaction, stamps `notes_stale_ms` when notes exist, returning `None` for another meeting's line; `set_refreshed_notes` writes rewritten notes and clears the stamp only when it is not newer than the request ([meetings.rs:378-490](../../crates/hark-store/src/meetings.rs#L378-L490)). The app's storage worker acknowledges this commit before the meeting UI reports rerun success. `set_meeting_transcript_status` writes the final-pass status through the same worker (`MeetingCmd::TranscriptStatus`); it mirrors the retry marker the pipeline keeps in the meeting folder, so the database is what the UI reads after a restart and never what drives a retry ([store implementation](../../crates/hark-store/src/meetings.rs), [rollback and preservation tests](../../crates/hark-store/tests/meetings.rs), [storage acknowledgement](../../crates/hark-app/src/storage/meetings.rs)).
<!-- END:AUTOGEN hark_05_data_storage_schema -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_history -->
## History API

SQLite is compiled into the binary rather than taken from the system: `rusqlite` 0.44.0 with the `bundled` feature (through `libsqlite3-sys` 0.41.0), which ships SQLite 3.55.0 ([hark-store/Cargo.toml](../../crates/hark-store/Cargo.toml)). Every `Store` owns one synchronous `rusqlite::Connection`. File-backed connections request WAL mode, use `synchronous = NORMAL`, and wait up to five seconds when the database is busy, which supports the app's one-writer arrangement with a UI reader and a search reader ([lib.rs:50](../../crates/hark-store/src/lib.rs#L50), [lib.rs:192-206](../../crates/hark-store/src/lib.rs#L192-L206)).

| Method | Behavior |
|---|---|
| `record(d, capture)` | In one transaction, inserts the content row when `capture` is on, then records a numeric event and updates lifetime stats. When `d.delivered` is false it stops after the row: no counter ticks and no numeric event is written ([lib.rs:257-317](../../crates/hark-store/src/lib.rs#L257-L317)) |
| `entries(search, limit, offset)` | Returns newest first by `(ts_ms DESC, id DESC)`; searches both raw and final text; each `Entry` carries its `delivered` flag ([lib.rs:337-405](../../crates/hark-store/src/lib.rs#L337-L405)) |
| `entry_count(search)` | Counts rows using the same blank/search semantics as `entries` ([lib.rs:444-483](../../crates/hark-store/src/lib.rs#L444-L483)) |
| `search_entries(query, limit, cancelled)`, `search_meetings(query, cancelled)` | The same answers as `entries` plus both counts, and as `meetings`, for a search that may be abandoned: `cancelled` is checked on every row and ends the scan with `StoreError::Cancelled`. A page that comes back short already holds every match, so the matching count costs no second scan ([search.rs](../../crates/hark-store/src/search.rs)) |
| `entry_exists(id, ts_ms)`, `meeting_exists(id)` | Fast checks so a page can drop rows deleted while a newer search is still running ([search.rs](../../crates/hark-store/src/search.rs)) |
| `delete_entry(id)` | Deletes one row and returns `false` when it was already absent ([lib.rs:485-491](../../crates/hark-store/src/lib.rs#L485-L491)) |
| `clear_entries()` | Deletes all history rows without changing numeric Insights or lifetime stats ([lib.rs:493-496](../../crates/hark-store/src/lib.rs#L493-L496)) |

**Undelivered rows.** `NewDictation::delivered` is false when the words were transcribed but never reached the cursor: the paste failed, or the user retried a failed clip from History, where nothing is pasted (see [Architecture](ARCHITECTURE.md#failure-modes)). Such a row exists so the words are not lost, but it is not a completed dictation. "Words dictated" and "time saved" credit text that reached the user's app, and the row's `total_ms` is a release-to-inject time that never completed. So `record` commits after the insert and returns before the stats update and the numeric event. With capture off and `delivered` false, nothing is written at all. The user may still copy the text out of History; Hark cannot observe that, so it is not counted either ([lib.rs:105-110](../../crates/hark-store/src/lib.rs#L105-L110), [lib.rs:267-315](../../crates/hark-store/src/lib.rs#L267-L315), [store.rs:80-127](../../crates/hark-store/tests/store.rs#L80-L127)).

With a blank search, SQLite selects just the requested page and Hark decrypts those entries in place. With a query, Hark decrypts rows newest first, skips the requested number of matches and stops once the page is full. `%`, `_` and `\` are literal characters. Counting matches scans both text fields across the whole history ([lib.rs:366-405](../../crates/hark-store/src/lib.rs#L366-L405), [lib.rs:444-469](../../crates/hark-store/src/lib.rs#L444-L469), [encryption tests](../../crates/hark-store/tests/encryption.rs)).

Sources: [crates/hark-store/src/lib.rs:192-206](../../crates/hark-store/src/lib.rs#L192-L206), [crates/hark-store/src/lib.rs:257-405](../../crates/hark-store/src/lib.rs#L257-L405), [crates/hark-store/src/lib.rs:431-483](../../crates/hark-store/src/lib.rs#L431-L483), [crates/hark-store/tests/store.rs:80-268](../../crates/hark-store/tests/store.rs#L80-L268)
<!-- END:AUTOGEN hark_05_data_storage_history -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_stats -->
## Lifetime Stats and Detailed Insights

`Stats` holds lifetime counts and summed durations: dictations, words, captured audio, STT, cleanup, release-to-inject time, and the timestamp from which counters apply. Recording a completed dictation updates those counters, its numeric event, and the optional transcript row in one transaction. History capture controls only the transcript row. A dictation that was transcribed but never pasted (`delivered = 0`) is left out of all of it: it adds to no lifetime counter, writes no numeric event, and is skipped by the opted-in word analysis, which reads only `delivered = 1` rows. When capture is enabled and storage is available, it still appears in History and counts toward `entry_count` ([lib.rs:267-317](../../crates/hark-store/src/lib.rs#L267-L317), [patterns.rs:24-35](../../crates/hark-store/src/insights/patterns.rs#L24-L35), `undelivered_rows_are_not_counted_or_analysed_as_completed_dictations` in [tests/insights.rs](../../crates/hark-store/tests/insights.rs)).

Word counting uses whitespace tokenization ([lib.rs:549-568](../../crates/hark-store/src/lib.rs#L549-L568)). Ordinary dictations credit inserted `final_text`; invocation dictations credit `raw_text` so a short trigger does not inflate dictated-word totals. Numeric events also store the full inserted word count when an invocation fired. The UI calls this **Words in invocation output**: anywhere-scope invocations include surrounding speech, so it is not a count of only the configured expansion.

Each numeric event records timestamp, words, measured clip duration, completion latency, provider/voice labels, invocation flag/output word count, actual Spellbook replacements, and an optional foreground app label. Neither transcript text, invocation phrases, expansion text, window/document titles, nor audio is copied into that table. Correction totals include both local Spellbook passes; they do not estimate cloud cleanup edits or transcription accuracy.

Migration 005 backfills only surviving history within retention and at or after the last stats reset. Recoverable counts and latency remain usable; unknown duration, correction counts, and app labels stay NULL. `insight_tracking.since_ts_ms` starts when complete numeric recording begins, separately from the oldest backfilled row. The query reports coverage for selected and preceding periods rather than treating sparse legacy history as a complete record.

### Aggregation and interpretation

`Store::insights` builds day buckets in the requested local timezone, including empty dates. Range starts are found by subtracting calendar days from today's local date and resolving each date's midnight through jiff's `ZonedDateTime`, so a range that crosses a DST change still starts at local midnight ([query.rs:74-92](../../crates/hark-store/src/insights/query.rs#L74-L92)). Selected periods are inclusive calendar days ending today; UI choices are 7, 30, and 90 days. Activity covers 366 local dates. Current streak ends today, or yesterday if today is empty; longest streak is the longest observed run within retained numeric history. It is not an all-time streak claim.

Pace divides words from measured rows by those rows' clip durations. With no measured clip duration there is no pace, and Insights shows a dash. Estimated time saved subtracts measured clip duration from a 40 WPM typing baseline and floors at zero; missing durations are excluded from both numerator and denominator. Clip time includes capture padding. Median/p95 use recorded completion latencies; these are not failure-rate statistics. Provider, voice, optional app, and busiest-hour aggregates use the same selected period; absent app labels are counted separately.

If a live hold exceeds `max_hold_s`, Hark drops the stream and uses the most recent clip on release ([stream.rs:64-84](../../crates/hark-pipeline/src/stream.rs#L64-L84), [window.rs:32-56](../../crates/hark-audio/src/window.rs#L32-L56)). For a delivered dictation, Insights records the duration of the same clip used for transcription ([worker.rs:498-561](../../crates/hark-pipeline/src/worker.rs#L498-L561), [persistence.rs:7-29](../../crates/hark-store/src/insights/persistence.rs#L7-L29)).

Opted-in word analysis reads retained history on the worker, using final text for ordinary dictations and spoken raw text for invocations. It excludes common words, counts two-/three-word phrases, and bounds work to 5,000 recent entries and 200,000 tokens. Results report how much retained history was analyzed and whether truncated. Derived words/phrases are not persisted or uploaded.

### Reset and deletion

`reset_stats(now_ms)` zeroes lifetime counters, removes all numeric events/app labels, and restarts numeric tracking. It preserves transcripts, Spellbook, and invocations. Consequently opted-in word analysis can still calculate results from retained transcripts after a numeric reset. Deleting or clearing history removes the text available to that analysis but preserves numeric details until they expire or are reset.

Sources: [store lifecycle](../../crates/hark-store/src/lib.rs), [Insights types](../../crates/hark-store/src/insights/types.rs), [queries](../../crates/hark-store/src/insights/query.rs), [word analysis](../../crates/hark-store/src/insights/patterns.rs), [migration/backfill](../../crates/hark-store/src/insights/persistence.rs), [regression tests](../../crates/hark-store/tests/insights.rs).
<!-- END:AUTOGEN hark_05_data_storage_stats -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_retention -->
## Retention and Pruning

`Retention` combines `max_entries` and `max_age_days`; configuration validation requires both to be at least one, while the store simply executes the supplied policy. Defaults are 1,000 entries and 90 days ([lib.rs:145-153](../../crates/hark-store/src/lib.rs#L145-L153), [hark-config lib.rs:255-264](../../crates/hark-config/src/lib.rs#L255-L264), [hark-config history.rs:18-27](../../crates/hark-config/src/history.rs#L18-L27)).

`Store::prune` applies both rules in one transaction:

1. Delete rows with `ts_ms < now_ms - max_age_days * 86_400_000`. The boundary is strict, so an entry exactly at the cutoff remains.
2. Order the survivors newest-first by timestamp and id, then delete everything after `max_entries`.

The return value includes deleted history rows and expired numeric Insight events. Pruning never changes lifetime stats, even when both rules remove history in the same call ([lib.rs:319-335](../../crates/hark-store/src/lib.rs#L319-L335), [store.rs:318-401](../../crates/hark-store/tests/store.rs#L318-L401)). Undelivered rows are ordinary history rows to retention: they count toward `max_entries` and age out like any other.

The app prunes after every recorded dictation, delivered or not, and also sends a standalone prune when a pipeline starts, so lowering retention takes effect after save/startup rather than waiting for another dictation ([storage/mod.rs:35-56](../../crates/hark-app/src/storage/mod.rs#L35-L56), [storage/mod.rs:293-318](../../crates/hark-app/src/storage/mod.rs#L293-L318), [pipeline.rs:224-229](../../crates/hark-app/src/pipeline.rs#L224-L229)).

Numeric Insights have a separate fixed 366-day retention. Events older than `now_ms - 366 × 86,400,000` are physically pruned when opening the database or applying retention after a recording/pipeline start. Insights queries exclude expired rows even before that pruning; lifetime counters are unaffected. Transcript retention and capture settings do not remove these numeric rows. Calendar grouping follows local dates even though expiry is a fixed elapsed-time cutoff ([persistence](../../crates/hark-store/src/insights/persistence.rs), [query](../../crates/hark-store/src/insights/query.rs)).

Meeting audio has a separate cap of 5,120 MiB by default. Settings previews and the storage worker both use `stored_audio` to combine measured folder sizes with end times from SQLite. The worker scans again before applying the limit. A failed scan skips that eviction pass ([meeting.rs:134-148](../../crates/hark-config/src/meeting.rs#L134-L148), [Settings preview](../../crates/hark-app/src/ui/settings/meetings.rs#L344-L354), [measurement](../../crates/hark-app/src/ui/settings/meetings.rs#L401-L408), [storage/meetings.rs:302-350](../../crates/hark-app/src/storage/meetings.rs#L302-L350)).

Hark evicts the oldest completed recordings first. Cap changes and **Delete all meeting audio** protect the current recording and meetings still finishing. Bulk deletion uses a zero cap. Only real directories belonging to known meetings qualify, and the worker marks audio evicted only after removal succeeds. Transcripts and notes stay in the database ([protected IDs](../../crates/hark-app/src/meeting.rs#L211-L218), [eviction plan](../../crates/hark-meeting/src/storage.rs#L38-L67), [directory checks](../../crates/hark-meeting/src/storage_fs.rs#L31-L102), [worker](../../crates/hark-app/src/storage/meetings.rs#L348-L371)).

Sources: [crates/hark-store/src/lib.rs:145-153](../../crates/hark-store/src/lib.rs#L145-L153), [crates/hark-store/src/lib.rs:319-335](../../crates/hark-store/src/lib.rs#L319-L335), [crates/hark-store/tests/store.rs:318-401](../../crates/hark-store/tests/store.rs#L318-L401), [crates/hark-app/src/storage/mod.rs:293-318](../../crates/hark-app/src/storage/mod.rs#L293-L318), [crates/hark-meeting/src/storage.rs:1-9](../../crates/hark-meeting/src/storage.rs#L1-L9)
<!-- END:AUTOGEN hark_05_data_storage_retention -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_integration -->
## App Integration

<<<<<<< HEAD
The app resolves a master key through the OS keychain or `HARK_STORAGE_KEY` and derives separate database and audio keys. The `hark-storage` thread owns the writer. The UI keeps a second connection for reading history and meetings, and requests recent entries and Insights from the worker over reply channels ([keychain/lib.rs:228-250](../../crates/hark-keychain/src/lib.rs#L228-L250), [crypto/lib.rs:217-240](../../crates/hark-crypto/src/lib.rs#L217-L240), [storage/mod.rs:177-225](../../crates/hark-app/src/storage/mod.rs#L177-L225), [storage/mod.rs:322-333](../../crates/hark-app/src/storage/mod.rs#L322-L333)).
=======
`hark-app` opens storage by resolving `StorageKeys` through `hark_keychain::resolve_or_create_storage_keys()` and passing them to `storage::spawn`; if the keychain is unavailable and `HARK_STORAGE_KEY` is unset, storage fails closed and stays disabled for the session rather than writing unencrypted history ([app.rs](../../crates/hark-app/src/app.rs), [storage/mod.rs](../../crates/hark-app/src/storage/mod.rs)). `StorageHandle` retains a reader opened with the same key ring for history/meeting views and exposes `audio_key()` so the meeting controller and Share exports encrypt and decrypt meeting recordings with the derived `AudioKey`, while the `hark-storage` worker owns the sole writer and all Insights aggregation/text analysis. `StorageCmd::GetInsights` and `GetRecentEntries` return results through reply channels, and completion explicitly wakes the root viewport. Searches run on a third thread, `hark-search`, because each one decrypts the whole table: it opens its own connection at the first search, answers only the newest request, and stops a scan at its next row once a newer request arrives or the page drops its ticket. It keeps no decrypted text between searches. A write during a search does not restart it; one more search follows it, and rows deleted meanwhile leave the list at once ([storage/search.rs](../../crates/hark-app/src/storage/search.rs), [ui/live_search.rs](../../crates/hark-app/src/ui/live_search.rs)). All mutations travel through `StorageCmd`; successful changes increment an atomic generation counter so cached panels can refresh ([storage/mod.rs](../../crates/hark-app/src/storage/mod.rs)).
>>>>>>> b932647 (perf(search): run History and Meetings searches off the UI thread (0.74.14) [skip ci])

The dictation event pump only sends storage commands when the worker is available. It keeps forwarding events to the UI either way. History shows the in-memory recovery banner before checking database availability, so a user can still copy text after a failed paste or retry a held clip ([pipeline.rs:574-609](../../crates/hark-app/src/pipeline.rs#L574-L609), [History](../../crates/hark-app/src/ui/history/mod.rs#L89-L106), [recovery.rs:56-89](../../crates/hark-app/src/ui/history/recovery.rs#L56-L89)).

| Pipeline event | With storage available |
|---|---|
| `Injected` | `Record` uses the run’s capture and retention settings. It updates counters and numeric Insights even when history capture is off. |
| `NotPasted` or `Recovered` | With capture on, `RecordUndelivered` saves a row marked `delivered = false`. These rows contribute no statistics. |
| `PastedLast` or `Cancelled` | No database command. Reusing a dictation adds no duplicate row or count. |

The worker timestamps each record, commits it, then applies retention. With history capture enabled, startup seeds the paste-last shortcut with the newest saved entry’s final text ([pipeline.rs:550-572](../../crates/hark-app/src/pipeline.rs#L550-L572), [storage/mod.rs:293-315](../../crates/hark-app/src/storage/mod.rs#L293-L315), [worker tests](../../crates/hark-app/src/storage/mod.rs#L489-L546), [app.rs:78-93](../../crates/hark-app/src/app.rs#L78-L93)).

<<<<<<< HEAD
Successful writes advance a shared generation and wake the root viewport. Home and Insights use a separate dictation generation, so meeting-only writes normally preserve their caches. If a dictation record committed before its prune failed, the next successful write also refreshes the dictation caches. Insights also re-queries on changes to its selected range, local date, or text-analysis choice, and discards obsolete replies. Foreground-app collection is a separate opt-in one-shot worker query at engagement; injection never waits for it. Late, unavailable, unsupported, or disabled app identity remains unknown. No extra permissions, window titles, or provider calls are introduced for Insights ([Storage worker](../../crates/hark-app/src/storage/mod.rs#L234-L277), [Insights cache](../../crates/hark-app/src/ui/insights_cache.rs), [app probe](../../crates/hark-pipeline/src/foreground.rs)).
=======
Shutdown is bounded. Dropping `StorageHandle` removes its sender and normally joins the worker after every queued write drains. If an abandoned pipeline request keeps another sender alive, the handle waits only 500 ms, logs a warning, and leaves that worker rather than holding application exit open indefinitely. The search thread is cancelled and joined under the same limit ([storage/mod.rs:26-33](../../crates/hark-app/src/storage/mod.rs#L26-L33), [storage/mod.rs:134-158](../../crates/hark-app/src/storage/mod.rs#L134-L158)). Tests cover both the normal final-write flush and the bounded abandoned-sender case ([storage/mod.rs:340-368](../../crates/hark-app/src/storage/mod.rs#L340-L368)).
>>>>>>> b932647 (perf(search): run History and Meetings searches off the UI thread (0.74.14) [skip ci])

Shutdown is bounded. Dropping `StorageHandle` removes its sender and normally joins the worker after every queued write drains. If an abandoned pipeline request keeps another sender alive, the handle waits only 500 ms, logs a warning, and leaves that worker rather than holding application exit open indefinitely ([storage/mod.rs:26-33](../../crates/hark-app/src/storage/mod.rs#L26-L33), [storage/mod.rs:151-174](../../crates/hark-app/src/storage/mod.rs#L151-L174)). Tests cover both the normal final-write flush and the bounded abandoned-sender case ([storage/mod.rs:463-487](../../crates/hark-app/src/storage/mod.rs#L463-L487)).

### Meeting audio recovery

At startup, `MeetingController` pairs the storage sender with the derived audio key. Once both are available, the first valid settings trigger `MeetingCmd::Recover` even if Meetings is off. This can happen after the user repairs a bad configuration. The command closes unfinished database rows, estimating end times from the WAV file sizes. If the disk usage scan fails, the worker logs the error and records zero bytes. Later launches send `CheckWorker` without repeating recovery. If either send fails, the controller clears the pair and blocks recording until restart ([meeting.rs:78-158](../../crates/hark-app/src/meeting.rs#L78-L158), [storage/meetings.rs:373-401](../../crates/hark-app/src/storage/meetings.rs#L373-L401), [worker commands](../../crates/hark-app/src/storage/meetings.rs#L274-L275), [startup tests](../../crates/hark-app/src/meeting.rs#L521-L576)).

When Meetings is enabled, the coordinator also repairs audio and resumes interrupted processing. The finisher verifies `audio.mp3.tmp` and renames it to `audio.mp3` before deleting `me.wav` and `them.wav`. A resumed finisher leaves a published archive alone. If a single WAV remains beside the archive, exports and final passes use the archive only after verifying it. If verification fails, Hark declines to select either file ([recovery.rs:11-89](../../crates/hark-pipeline/src/meeting/coordinator/recovery.rs#L11-L89), [mp3.rs:129-150](../../crates/hark-audio/src/mp3.rs#L129-L150), [mp3.rs:225-277](../../crates/hark-audio/src/mp3.rs#L225-L277)).

| Files beside a published archive | Startup recovery |
|---|---|
| One WAV | Its length is a lower bound because the missing channel may have lasted longer. Remove the WAV only if the archive decodes to a nonzero frame count at least as long. If verification fails, keep both files. |
| Both WAVs | Check the sources end to end. A verified stereo archive within one second of the longer track can replace both. Recovery may discard a short or corrupt archive only if the WAVs contain audio and Hark can read the archive in full. An unexpectedly long archive or a read error leaves the files in place. |
| No WAVs | Leave the published archive in place. |

Recovery removes an interrupted temporary MP3 and continues checking any published copy. Verification requires nonempty stereo audio and, for MP3s with gapless timing tags, at least the declared frame count ([mp3.rs:304-362](../../crates/hark-audio/src/mp3.rs#L304-L362), [source checks](../../crates/hark-audio/src/mp3.rs#L419-L460), [WAV checks](../../crates/hark-audio/src/mp3.rs#L474-L497), [decode.rs:195-215](../../crates/hark-audio/src/mp3/decode.rs#L195-L215), [recovery tests](../../crates/hark-audio/src/mp3/tests.rs#L234-L463)).

In a folder with both encrypted and plaintext audio, Hark checks the key against existing encrypted files before migrating plaintext. If a WAV check, archive recovery or migration fails, the coordinator leaves the processing markers in place, skips both finishing and transcription retries, and protects the recording from automatic eviction. Other meetings can still recover ([recovery.rs:13-89](../../crates/hark-pipeline/src/meeting/coordinator/recovery.rs#L13-L89), [audio migration](../../crates/hark-audio/src/mp3.rs#L364-L401)).

### Meeting edits and deletion

`MeetingCmd::AssignSpeaker` returns `Ok(true)` when moving a line makes notes stale and prompts a rewrite. The UI treats a lost reply as a failure ([assign.rs:30-56](../../crates/hark-app/src/ui/meetings/assign.rs#L30-L56)). If the line disappeared or the write failed, the worker wakes the UI to show the error without invalidating either cache ([meetings.rs:232-250](../../crates/hark-app/src/storage/meetings.rs#L232-L250), [mod.rs:235-277](../../crates/hark-app/src/storage/mod.rs#L235-L277), [mod.rs:416-461](../../crates/hark-app/src/storage/mod.rs#L416-L461)). `SpeakerNames` applies the pipeline's guesses, `RefreshedNotes` carries the stored ticks onto rewritten notes before writing them, and `Reprocessed` builds the meeting's `Roster` to bake the old names into its notes. Every reader builds labels through `roster_of` ([storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs)).

Meeting deletion has an explicit reply channel. The worker deletes the recording directory before the database row, treating only an already-absent recording directory as benign. Filesystem failure preserves the meeting row and its relation to any remaining audio, permitting a retry instead of leaving unknown orphaned audio. Filesystem removal and the database write are not one transaction: partial audio removal cannot be undone, and a later database failure is reported separately so a retry can finish the row deletion. The worker wakes the root viewport even when deletion fails without changing the generation; the detail view waits for acknowledgement before claiming success ([deletion implementation and fixtures](../../crates/hark-app/src/storage/meetings.rs), [worker wakeup](../../crates/hark-app/src/storage/mod.rs), [UI reply handling](../../crates/hark-app/src/ui/meetings/detail.rs)).

Sources: [Storage commands](../../crates/hark-app/src/storage/mod.rs#L35-L96), [meeting changes](../../crates/hark-app/src/storage/meetings.rs#L210-L300), [deletion tests](../../crates/hark-app/src/storage/meetings.rs#L419-L472), [event routing](../../crates/hark-app/src/pipeline.rs#L550-L609), [pipeline events](../../crates/hark-pipeline/src/events.rs#L82-L129)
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
