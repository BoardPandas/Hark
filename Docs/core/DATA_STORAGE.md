<!-- PAGE_ID: hark_05_data_storage -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-store/src/lib.rs:1-444](../../crates/hark-store/src/lib.rs#L1-L444)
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
- [crates/hark-store/tests/store.rs:1-557](../../crates/hark-store/tests/store.rs#L1-L557)
- [crates/hark-app/src/storage/mod.rs:1-365](../../crates/hark-app/src/storage/mod.rs#L1-L365)
- [crates/hark-app/src/storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs)
- [crates/hark-app/src/pipeline.rs:541-600](../../crates/hark-app/src/pipeline.rs#L541-L600)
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

Hark stores dictation history, bounded numeric Insights, and lifetime counters in one local SQLite file, `<data-dir>/hark.db`. Production callers open it via `Store::open_encrypted(path, keys)` using `StorageKeys` resolved from the OS keychain (`storage-master-key`) or `HARK_STORAGE_KEY`; `Store::open` remains a convenience wrapper that generates an ephemeral key for tests. Opening creates the parent directory, enables `PRAGMA secure_delete = ON` and `PRAGMA foreign_keys = ON`, applies embedded migrations, encrypts any legacy plaintext rows in place followed by `VACUUM`, and seeds the singleton stats row. The transcript-bearing `NewDictation` and `Entry` types intentionally do not implement `Debug`, which keeps a reflexive debug log from exposing dictation text ([lib.rs](../../crates/hark-store/src/lib.rs), [crypto.rs](../../crates/hark-store/src/crypto.rs)).

User text columns are encrypted at rest with **256-bit AES-256-GCM** (post-quantum symmetric margin per CNSA 2.0) using HKDF-SHA512 subkeys derived from the OS keychain master key: `entries.{raw_text, final_text, invocation}`, `meetings.{title, notes_json}`, `meeting_segments.text`, and `meeting_speaker_names.display_name`. Each encrypted cell gets a fresh 16-byte random salt, a derived single-use 256-bit AES-256-GCM key, and authenticated AAD binding (`<table>.<column>`), stored in a versioned `hark:enc:v1:` envelope. Tampering, column swapping, or opening with the wrong key fails closed with `StoreError::Crypto`; legacy keys in `HARK_STORAGE_LEGACY_KEYS` enable dual-read key rotation. Numeric stats, timestamps, provider labels, and Insights counts remain unencrypted SQLite columns so retention, ordering, and Insights aggregations stay fast without exposing user prose. History capture and numeric stats remain separate controls: disabling capture prevents transcript rows from being stored, while numeric Insights and lifetime counters still advance. The one kind of row that never counts is an **undelivered** dictation, one whose words were transcribed but never pasted: it is kept in History so the text is not lost, and it adds nothing to the counters or to Insights ([lib.rs](../../crates/hark-store/src/lib.rs), [crypto.rs](../../crates/hark-store/src/crypto.rs), [encryption tests](../../crates/hark-store/tests/encryption.rs)).

The same database also holds meeting transcripts and notes (migration 004; see [Schema](#schema)). Meeting audio itself is not a database column: it lives on disk under `<data_dir>/meetings/<id>/` encrypted with chunked AES-256-GCM (`HARKENC1`), and `hark-app/src/storage/meetings.rs` is the one writer for both the meeting's rows and its audio folder, so a size check against the filesystem and the database's idea of which meetings exist never disagree ([storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs), [Audio Capture](../features/AUDIO_CAPTURE.md#meeting-capture)).

| Platform | Data directory |
|---|---|
| Windows | `%APPDATA%\hark` |
| macOS | `~/Library/Application Support/hark` |
| Linux | `$XDG_DATA_HOME/hark` when that variable is absolute; otherwise `~/.local/share/hark` |

The platform resolution lives in `default_data_dir`; if no OS data directory can be resolved, startup disables history and stats for that session without disabling dictation ([hark-config lib.rs:336-363](../../crates/hark-config/src/lib.rs#L336-L363), [app.rs](../../crates/hark-app/src/app.rs)).

Sources: [crates/hark-store/src/lib.rs:1-17](../../crates/hark-store/src/lib.rs#L1-L17), [crates/hark-store/src/lib.rs:148-265](../../crates/hark-store/src/lib.rs#L148-L265), [crates/hark-config/src/lib.rs:336-363](../../crates/hark-config/src/lib.rs#L336-L363), [crates/hark-app/src/app.rs](../../crates/hark-app/src/app.rs)
<!-- END:AUTOGEN hark_05_data_storage_overview -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_schema -->
## Schema

The schema is an append-only sequence of nine embedded migrations. `PRAGMA user_version` records how many have been applied; opening an older database runs only the remaining migrations, each in its own transaction, while opening a database whose `user_version` exceeds `MIGRATIONS.len()` fails closed with `StoreError::UnsupportedSchemaVersion` so an older binary can never silently corrupt or write plaintext into a newer schema ([lib.rs](../../crates/hark-store/src/lib.rs)).

| Migration | Change | Compatibility behavior |
|---|---|---|
| `001_init.sql` | Creates `entries`, its timestamp index, and singleton `stats` | The app seeds stats row `id = 1` without replacing existing counters ([001_init.sql:1-31](../../crates/hark-store/migrations/001_init.sql#L1-L31), [lib.rs:184-189](../../crates/hark-store/src/lib.rs#L184-L189)) |
| `002_stats_total_ms.sql` | Adds `stats.total_ms NOT NULL DEFAULT 0` | Existing counters survive; pre-migration dictations contribute zero to the new sum ([002_stats_total_ms.sql:1-8](../../crates/hark-store/migrations/002_stats_total_ms.sql#L1-L8), [store.rs:518-557](../../crates/hark-store/tests/store.rs#L518-L557)) |
| `003_entries_invocation.sql` | Adds nullable `entries.invocation` | Existing rows read as non-invocations; new rows round-trip the trigger ([003_entries_invocation.sql:1-6](../../crates/hark-store/migrations/003_entries_invocation.sql#L1-L6), [store.rs:429-516](../../crates/hark-store/tests/store.rs#L429-L516)) |
| `004_meetings.sql` | Adds `meetings`, `meeting_segments`, `meeting_speakers`, and an external-content FTS5 index over segment text | A fresh table set; nothing pre-existing to migrate. `meeting_segments`/`meeting_speakers` cascade-delete with their meeting, which only takes effect because `Store::init` now turns `PRAGMA foreign_keys` on for every connection ([004_meetings.sql](../../crates/hark-store/migrations/004_meetings.sql), [lib.rs:178-180](../../crates/hark-store/src/lib.rs#L178-L180)) |
| `005_insight_events.sql` | Adds indexed `insight_events` and singleton `insight_tracking` | Backfills retained, post-reset history within 366 days; keeps historical duration, corrections, and app identity NULL. Does not increment existing lifetime counters ([migration](../../crates/hark-store/migrations/005_insight_events.sql), [backfill](../../crates/hark-store/src/insights/persistence.rs)) |
| `006_meeting_transcript_status.sql` | Adds nullable `meetings.transcript_status`: `pending` or `pending:<unix ms>` while a final-pass retry is scheduled, `failed:<reason>` once Hark stops trying, NULL when nothing is outstanding | No default and no backfill: every earlier meeting reads NULL. The stored text is a label, never transcript content; `hark-pipeline` owns the vocabulary and the store only reads and writes it ([migration](../../crates/hark-store/migrations/006_meeting_transcript_status.sql), [meetings.rs:332-342](../../crates/hark-store/src/meetings.rs#L332-L342)) |
| `007_meeting_speakers.sql` | Adds `meeting_speaker_names` (`meeting_id`, `speaker_key`, `display_name`, `source` = `user` or `guess`, `evidence_ms`; keyed by meeting and speaker key, never by name), nullable `meeting_segments.speaker_override` (the key a line was moved to; NULL = as transcribed) and nullable `meetings.notes_stale_ms` | Copies every 004 rename in SQL inside the migration transaction, as `them:<n>` with source `user`, so dormant meetings migrate too. `meeting_speakers` is kept, frozen and unread, so a build rolled back to 006 still opens the database and shows the renames as they were; a later migration drops it. Speaker keys are opaque text here: `hark_meeting::speakers` owns the vocabulary ([007_meeting_speakers.sql](../../crates/hark-store/migrations/007_meeting_speakers.sql), [meeting_speakers.rs](../../crates/hark-store/tests/meeting_speakers.rs)) |
| `008_entries_delivered.sql` | Adds `entries.delivered INTEGER NOT NULL DEFAULT 1`: 1 when the text was pasted, 0 when it was transcribed but never reached the cursor (the paste failed, or the clip was retried later from History) | Every existing row reads as delivered, which is true: before this migration a row was only ever written after a successful paste. The column is not a stats input ([008_entries_delivered.sql:1-9](../../crates/hark-store/migrations/008_entries_delivered.sql#L1-L9), [store.rs:129-167](../../crates/hark-store/tests/store.rs#L129-L167)) |
| `009_encrypted_storage.sql` | Creates `store_meta` (`encryption_version`, `key_id`, `key_verify`) while `ensure_encrypted` drops the plaintext `meeting_segments_fts` virtual table and its three sync triggers and clears frozen `meeting_speakers` | Eliminates unencrypted FTS5 shadow tables and legacy speaker copies on disk. Immediately after schema migrations, `ensure_encrypted` verifies `key_verify`, migrates legacy plaintext databases (or self-heals any stray unprefixed plaintext cells written when a pre-0.73 build opened a `user_version = 9` database) across `entries`, `meetings`, `meeting_segments`, and `meeting_speaker_names` in one transaction without ever overwriting prefixed ciphertexts, then checkpoints WAL and runs `VACUUM` so freed plaintext pages are overwritten ([009_encrypted_storage.sql](../../crates/hark-store/migrations/009_encrypted_storage.sql), [crypto.rs](../../crates/hark-store/src/crypto.rs), [encryption tests](../../crates/hark-store/tests/encryption.rs)) |

Because encrypted ciphertexts are opaque to SQLite indexes, meeting search (`search_meetings`) and history search (`entries` / `entry_count`) decrypt rows in Rust and perform case-insensitive substring matching in memory rather than querying FTS5 or SQL `LIKE` over plaintext columns ([meetings.rs](../../crates/hark-store/src/meetings.rs), [lib.rs](../../crates/hark-store/src/lib.rs)).

Meeting summaries read a notes-presence flag. SQL `NULL` means absent, and every stored value counts as present, including empty text. SQLite can compute the flag without reading the notes payload from overflow pages. Meeting detail reads the full notes separately, so corrupt notes can appear present in a summary and still produce an error when detail loads. ([Summary projection](../../crates/hark-store/src/meetings.rs#L130-L151), [detail read](../../crates/hark-store/src/meetings.rs#L578-L604))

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

`entries`, `stats`, and `insight_events` intentionally have independent lifecycles. Clearing history deletes only entries; resetting stats zeroes the fixed stats row, deletes numeric events, and restarts the tracking timestamp ([lib.rs:362-365](../../crates/hark-store/src/lib.rs#L362-L365), [lib.rs:386-402](../../crates/hark-store/src/lib.rs#L386-L402)). `audio_ms` feeds lifetime stats and new numeric events, but is not stored on each transcript history entry ([lib.rs:72-118](../../crates/hark-store/src/lib.rs#L72-L118)).

Sources: [crates/hark-store/src/lib.rs:24-46](../../crates/hark-store/src/lib.rs#L24-L46), [crates/hark-store/src/lib.rs:148-210](../../crates/hark-store/src/lib.rs#L148-L210), [crates/hark-store/migrations/008_entries_delivered.sql:1-9](../../crates/hark-store/migrations/008_entries_delivered.sql#L1-L9), [crates/hark-store/migrations/001_init.sql:1-31](../../crates/hark-store/migrations/001_init.sql#L1-L31), [crates/hark-store/migrations/002_stats_total_ms.sql:1-8](../../crates/hark-store/migrations/002_stats_total_ms.sql#L1-L8), [crates/hark-store/migrations/003_entries_invocation.sql:1-6](../../crates/hark-store/migrations/003_entries_invocation.sql#L1-L6), [crates/hark-store/migrations/004_meetings.sql](../../crates/hark-store/migrations/004_meetings.sql), [crates/hark-store/migrations/006_meeting_transcript_status.sql](../../crates/hark-store/migrations/006_meeting_transcript_status.sql), [crates/hark-store/src/meetings.rs](../../crates/hark-store/src/meetings.rs)

`replace_meeting_segments` and `reprocess_meeting_segments` share one transaction for replacing a transcript. After encrypting the new text and deleting the old rows, the store prepares one `INSERT` if there are replacement segments and reuses it for each row in input order. It drops the statement before updating the refined flag and committing. Explicit reprocessing also clears speaker names and the notes-stale stamp and can write encrypted notes with the old names baked in. The title is untouched. A failed insert rolls the whole transaction back, notes included. [Meeting storage](../../crates/hark-store/src/meetings.rs#L205-L293)

The speaker API keeps the user's choices safe: `set_speaker_name` writes a user row (an empty name deletes it); `apply_speaker_names` upserts guesses and the "Your name" row with `WHERE meeting_speaker_names.source = 'guess'`, so a user's name is never overwritten; `assign_segment_speaker` updates the override only `WHERE id = ? AND meeting_id = ?` and, in the same transaction, stamps `notes_stale_ms` when notes exist, returning `None` for another meeting's line; `set_refreshed_notes` writes rewritten notes and clears the stamp only when it is not newer than the request ([meetings.rs:366-475](../../crates/hark-store/src/meetings.rs#L366-L475)). The app's storage worker acknowledges this commit before the meeting UI reports rerun success. `set_meeting_transcript_status` writes the final-pass status through the same worker (`MeetingCmd::TranscriptStatus`); it mirrors the retry marker the pipeline keeps in the meeting folder, so the database is what the UI reads after a restart and never what drives a retry ([store implementation](../../crates/hark-store/src/meetings.rs), [rollback and preservation tests](../../crates/hark-store/tests/meetings.rs), [storage acknowledgement](../../crates/hark-app/src/storage/meetings.rs)).
<!-- END:AUTOGEN hark_05_data_storage_schema -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_history -->
## History API

SQLite is compiled into the binary rather than taken from the system: `rusqlite` 0.44.0 with the `bundled` feature (through `libsqlite3-sys` 0.41.0), which ships SQLite 3.55.0 ([hark-store/Cargo.toml](../../crates/hark-store/Cargo.toml)). Every `Store` owns one synchronous `rusqlite::Connection`. File-backed connections request WAL mode, use `synchronous = NORMAL`, and wait up to five seconds when the database is busy, which supports the app's one-writer/one-reader arrangement ([lib.rs:48](../../crates/hark-store/src/lib.rs#L48), [lib.rs:171-180](../../crates/hark-store/src/lib.rs#L171-L180)).

| Method | Behavior |
|---|---|
| `record(d, capture)` | In one transaction, inserts the content row when `capture` is on, then records a numeric event and updates lifetime stats. When `d.delivered` is false it stops after the row: no counter ticks and no numeric event is written ([lib.rs:212-265](../../crates/hark-store/src/lib.rs#L212-L265)) |
| `entries(search, limit, offset)` | Returns newest first by `(ts_ms DESC, id DESC)`; searches both raw and final text; each `Entry` carries its `delivered` flag ([lib.rs:285-335](../../crates/hark-store/src/lib.rs#L285-L335)) |
| `entry_count(search)` | Counts rows using the same blank/search semantics as `entries` ([lib.rs:337-352](../../crates/hark-store/src/lib.rs#L337-L352)) |
| `delete_entry(id)` | Deletes one row and returns `false` when it was already absent ([lib.rs:354-360](../../crates/hark-store/src/lib.rs#L354-L360)) |
| `clear_entries()` | Deletes all history rows without changing numeric Insights or lifetime stats ([lib.rs:362-365](../../crates/hark-store/src/lib.rs#L362-L365)) |

**Undelivered rows.** `NewDictation::delivered` is false when the words were transcribed but never reached the cursor: the paste failed, or the user retried a failed clip from History, where nothing is pasted (see [Architecture](ARCHITECTURE.md#failure-modes)). Such a row exists so the words are not lost, but it is not a completed dictation. "Words dictated" and "time saved" credit text that reached the user's app, and the row's `total_ms` is a release-to-inject time that never completed. So `record` commits after the insert and returns before the stats update and the numeric event. With capture off and `delivered` false, nothing is written at all. The user may still copy the text out of History; Hark cannot observe that, so it is not counted either ([lib.rs:94-98](../../crates/hark-store/src/lib.rs#L94-L98), [lib.rs:216-248](../../crates/hark-store/src/lib.rs#L216-L248), [store.rs:80-127](../../crates/hark-store/tests/store.rs#L80-L127)).

Search is a case-insensitive substring match performed in memory after decrypting each row's `raw_text` and `final_text` fields, so literal `%`, `_`, and `\` characters match naturally and no plaintext ever sits in an SQL index ([lib.rs](../../crates/hark-store/src/lib.rs)). Tests cover stable newest-first pagination, literal wildcard characters, zero plaintext residue across `.db`/`-wal`/`-shm`, tamper rejection, and key rotation ([store.rs](../../crates/hark-store/tests/store.rs), [encryption.rs](../../crates/hark-store/tests/encryption.rs)).

Sources: [crates/hark-store/src/lib.rs:171-180](../../crates/hark-store/src/lib.rs#L171-L180), [crates/hark-store/src/lib.rs:212-365](../../crates/hark-store/src/lib.rs#L212-L365), [crates/hark-store/src/lib.rs:426-437](../../crates/hark-store/src/lib.rs#L426-L437), [crates/hark-store/tests/store.rs:80-268](../../crates/hark-store/tests/store.rs#L80-L268)
<!-- END:AUTOGEN hark_05_data_storage_history -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_stats -->
## Lifetime Stats and Detailed Insights

`Stats` holds lifetime counts and summed durations: dictations, words, captured audio, STT, cleanup, release-to-inject time, and the timestamp from which counters apply. Recording a completed dictation updates those counters, its numeric event, and the optional transcript row in one transaction. History capture controls only the transcript row. A dictation that was transcribed but never pasted (`delivered = 0`) is left out of all of it: it adds to no lifetime counter, writes no numeric event, and is skipped by the opted-in word analysis, which reads only `delivered = 1` rows. It still appears in History and still counts toward `entry_count` ([patterns.rs:22-33](../../crates/hark-store/src/insights/patterns.rs#L22-L33), `undelivered_rows_are_not_counted_or_analysed_as_completed_dictations` in [tests/insights.rs](../../crates/hark-store/tests/insights.rs)).

Word counting uses whitespace tokenization. Ordinary dictations credit inserted `final_text`; invocation dictations credit `raw_text` so a short trigger does not inflate dictated-word totals. Numeric events also store the full inserted word count when an invocation fired. The UI calls this **Words in invocation output**: anywhere-scope invocations include surrounding speech, so it is not a count of only the configured expansion.

Each numeric event records timestamp, words, measured clip duration, completion latency, provider/voice labels, invocation flag/output word count, actual Spellbook replacements, and an optional foreground app label. Neither transcript text, invocation phrases, expansion text, window/document titles, nor audio is copied into that table. Correction totals include both local Spellbook passes; they do not estimate cloud cleanup edits or transcription accuracy.

Migration 005 backfills only surviving history within retention and at or after the last stats reset. Recoverable counts and latency remain usable; unknown duration, correction counts, and app labels stay NULL. `insight_tracking.since_ts_ms` starts when complete numeric recording begins, separately from the oldest backfilled row. The query reports coverage for selected and preceding periods rather than treating sparse legacy history as a complete record.

### Aggregation and interpretation

`Store::insights` builds day buckets in the requested local timezone, including empty dates. Range starts are found by subtracting calendar days from today's local date and resolving each date's midnight through jiff's `ZonedDateTime`, so a range that crosses a DST change still starts at local midnight ([query.rs:74-92](../../crates/hark-store/src/insights/query.rs#L74-L92)). Selected periods are inclusive calendar days ending today; UI choices are 7, 30, and 90 days. Activity covers 366 local dates. Current streak ends today, or yesterday if today is empty; longest streak is the longest observed run within retained numeric history. It is not an all-time streak claim.

Pace divides words from measured rows by those rows' clip durations. With no measured clip duration there is no pace, and Insights shows a dash. Estimated time saved subtracts measured clip duration from a 40 WPM typing baseline and floors at zero; missing durations are excluded from both numerator and denominator. Clip time includes capture padding. Median/p95 use recorded completion latencies; these are not failure-rate statistics. Provider, voice, optional app, and busiest-hour aggregates use the same selected period; absent app labels are counted separately.

Opted-in word analysis reads retained history on the worker, using final text for ordinary dictations and spoken raw text for invocations. It excludes common words, counts two-/three-word phrases, and bounds work to 5,000 recent entries and 200,000 tokens. Results report how much retained history was analyzed and whether truncated. Derived words/phrases are not persisted or uploaded.

### Reset and deletion

`reset_stats(now_ms)` zeroes lifetime counters, removes all numeric events/app labels, and restarts numeric tracking. It preserves transcripts, Spellbook, and invocations. Consequently opted-in word analysis can still calculate results from retained transcripts after a numeric reset. Deleting or clearing history removes the text available to that analysis but preserves numeric details until they expire or are reset.

Sources: [store lifecycle](../../crates/hark-store/src/lib.rs), [Insights types](../../crates/hark-store/src/insights/types.rs), [queries](../../crates/hark-store/src/insights/query.rs), [word analysis](../../crates/hark-store/src/insights/patterns.rs), [migration/backfill](../../crates/hark-store/src/insights/persistence.rs), [regression tests](../../crates/hark-store/tests/insights.rs).
<!-- END:AUTOGEN hark_05_data_storage_stats -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_retention -->
## Retention and Pruning

`Retention` combines `max_entries` and `max_age_days`; configuration validation requires both to be at least one, while the store simply executes the supplied policy. Defaults are 1,000 entries and 90 days ([lib.rs:134-142](../../crates/hark-store/src/lib.rs#L134-L142), [hark-config lib.rs:267-276](../../crates/hark-config/src/lib.rs#L267-L276), [hark-config history.rs:18-28](../../crates/hark-config/src/history.rs#L18-L28)).

`Store::prune` applies both rules in one transaction:

1. Delete rows with `ts_ms < now_ms - max_age_days * 86_400_000`. The boundary is strict, so an entry exactly at the cutoff remains.
2. Order the survivors newest-first by timestamp and id, then delete everything after `max_entries`.

The return value includes deleted history rows and expired numeric Insight events. Pruning never changes lifetime stats, even when both rules remove history in the same call ([lib.rs:267-283](../../crates/hark-store/src/lib.rs#L267-L283), [store.rs:318-401](../../crates/hark-store/tests/store.rs#L318-L401)). Undelivered rows are ordinary history rows to retention: they count toward `max_entries` and age out like any other.

The app prunes after every recorded dictation, delivered or not, and also sends a standalone prune when a pipeline starts, so lowering retention takes effect after save/startup rather than waiting for another dictation ([storage/mod.rs:35-56](../../crates/hark-app/src/storage/mod.rs#L35-L56), [storage/mod.rs:296-318](../../crates/hark-app/src/storage/mod.rs#L296-L318), [pipeline.rs:177-182](../../crates/hark-app/src/pipeline.rs#L177-L182)).

Numeric Insights have a separate fixed 366-day retention. Events older than `now_ms - 366 × 86,400,000` are physically pruned when opening the database or applying retention after a recording/pipeline start. Insights queries exclude expired rows even before that pruning; lifetime counters are unaffected. Transcript retention and capture settings do not remove these numeric rows. Calendar grouping follows local dates even though expiry is a fixed elapsed-time cutoff ([persistence](../../crates/hark-store/src/insights/persistence.rs), [query](../../crates/hark-store/src/insights/query.rs)).

Meeting audio has its own, separate cap: a circular limit in megabytes (`[meeting] audio_cap_mb`, default 5 GB), enforced against actual bytes on disk rather than a database column, and it only ever deletes audio, never a transcript, note, or segment row. See [Meetings](../features/MEETINGS.md#storage-and-the-audio-cap) for the eviction rules ([hark-meeting/src/storage.rs:1-9](../../crates/hark-meeting/src/storage.rs#L1-L9)).

Sources: [crates/hark-store/src/lib.rs:134-142](../../crates/hark-store/src/lib.rs#L134-L142), [crates/hark-store/src/lib.rs:267-283](../../crates/hark-store/src/lib.rs#L267-L283), [crates/hark-store/tests/store.rs:318-401](../../crates/hark-store/tests/store.rs#L318-L401), [crates/hark-app/src/storage/mod.rs:296-318](../../crates/hark-app/src/storage/mod.rs#L296-L318), [crates/hark-meeting/src/storage.rs:1-9](../../crates/hark-meeting/src/storage.rs#L1-L9)
<!-- END:AUTOGEN hark_05_data_storage_retention -->

---

<!-- BEGIN:AUTOGEN hark_05_data_storage_integration -->
## App Integration

`hark-app` opens storage by resolving `StorageKeys` through `hark_keychain::resolve_or_create_storage_keys()` and passing them to `storage::spawn`; if the keychain is unavailable and `HARK_STORAGE_KEY` is unset, storage fails closed and stays disabled for the session rather than writing unencrypted history ([app.rs](../../crates/hark-app/src/app.rs), [storage/mod.rs](../../crates/hark-app/src/storage/mod.rs)). `StorageHandle` retains a reader opened with the same key ring for history/meeting views and exposes `audio_key()` so the meeting controller and Share exports encrypt and decrypt meeting recordings with the derived `AudioKey`, while the `hark-storage` worker owns the sole writer and all Insights aggregation/text analysis. `StorageCmd::GetInsights` and `GetRecentEntries` return results through reply channels, and completion explicitly wakes the root viewport. The wake lets a hidden idle window process the reply without polling. Successful changes advance a shared generation used by History, Meetings, and the meeting recording usage display in Settings. A separate dictation generation advances for changes to dictation history or stats and keys the Home and Insights caches. ([Storage worker](../../crates/hark-app/src/storage/mod.rs#L230-L279))

`Record` carries the capture and retention policy from the pipeline run that produced it. The worker stamps the record at persistence time, writes it, then prunes. The numeric correction and optional app fields are carried directly with `DictationRecord`. A `Record` originates only from the post-injection `PipelineEvent::Injected`, so a storage failure cannot undo or block text that has already reached the focused application ([storage/mod.rs:35-96](../../crates/hark-app/src/storage/mod.rs#L35-L96), [storage/mod.rs:296-360](../../crates/hark-app/src/storage/mod.rs#L296-L360), [events.rs:95-96](../../crates/hark-pipeline/src/events.rs#L95-L96)).

Two other events carry a record whose text never reached the cursor: `NotPasted` (the paste failed) and `Recovered` (a retry of a held clip, which is never pasted). The event pump's `storage_command` turns those into `StorageCmd::RecordUndelivered`, which the worker writes with `delivered = false` and then prunes. It is sent only when history capture is on, so it has no `capture` flag: with capture off nothing is stored, and the History banner's Copy button works from memory instead. An `Injected` record is sent whatever the capture setting, because its counters still tick (`PastedLast` and `Cancelled` emit no storage command so re-pasting the last dictation never duplicates history or stats) ([pipeline.rs:546-563](../../crates/hark-app/src/pipeline.rs#L546-L563), [storage/mod.rs:45-53](../../crates/hark-app/src/storage/mod.rs#L45-L53), [storage/mod.rs:310-316](../../crates/hark-app/src/storage/mod.rs#L310-L316), [events.rs:97-126](../../crates/hark-pipeline/src/events.rs#L97-L126)). Startup also reads the single newest History entry when `history.capture` is enabled to seed the pipeline's in-memory last dictation for the paste-last shortcut, and clearing History clears that cached text ([app.rs](../../crates/hark-app/src/app.rs), [pipeline.rs](../../crates/hark-app/src/pipeline.rs)). The worker's tests pin both halves: an undelivered record is a flagged row and no statistic, and an ordinary record is marked delivered ([storage/mod.rs:462-497](../../crates/hark-app/src/storage/mod.rs#L462-L497)).

Meeting-only writes preserve cached Home and Insights data. If a dictation record committed before its prune failed, the next successful write also refreshes the dictation caches. Insights also re-queries on changes to its selected range, local date, or text-analysis choice, and discards obsolete replies. Foreground-app collection is a separate opt-in one-shot worker query at engagement; injection never waits for it. Late, unavailable, unsupported, or disabled app identity remains unknown. No extra permissions, window titles, or provider calls are introduced for Insights ([Storage worker](../../crates/hark-app/src/storage/mod.rs#L251-L276), [Insights cache](../../crates/hark-app/src/ui/insights_cache.rs), [app probe](../../crates/hark-pipeline/src/foreground.rs)).

Shutdown is bounded. Dropping `StorageHandle` removes its sender and normally joins the worker after every queued write drains. If an abandoned pipeline request keeps another sender alive, the handle waits only 500 ms, logs a warning, and leaves that worker rather than holding application exit open indefinitely ([storage/mod.rs:26-33](../../crates/hark-app/src/storage/mod.rs#L26-L33), [storage/mod.rs:151-174](../../crates/hark-app/src/storage/mod.rs#L151-L174)). Tests cover both the normal final-write flush and the bounded abandoned-sender case ([storage/mod.rs:409-439](../../crates/hark-app/src/storage/mod.rs#L409-L439)).

`StorageCmd::Meeting` carries the same guarantee for meeting rows and audio: `storage::meetings::apply` is the one function that touches both the `meetings`/`meeting_segments` tables and the `<data_dir>/meetings/<id>/` folder, called from the same worker thread before it advances the shared generation, so the Meetings page never has to reconcile two write paths ([storage/mod.rs:9-10](../../crates/hark-app/src/storage/mod.rs#L9-L10), [storage/mod.rs:72-73](../../crates/hark-app/src/storage/mod.rs#L72-L73), [storage/mod.rs:335](../../crates/hark-app/src/storage/mod.rs#L335), [storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs)).

`MeetingCmd::AssignSpeaker` (moving one transcript line) also replies: `Ok(true)` when the move left the notes stale, which is the page's cue to request a rewrite, or a sentence for the user; a lost reply counts as a failure. `SpeakerNames` applies the pipeline's guesses, `RefreshedNotes` carries the stored ticks onto rewritten notes before writing them, and `Reprocessed` builds the meeting's `Roster` to bake the old names into its notes. Every reader builds labels through `roster_of` ([storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs)).

Meeting deletion has an explicit reply channel. The worker deletes the recording directory before the database row, treating only an already-absent recording directory as benign. Filesystem failure preserves the meeting row and its relation to any remaining audio, permitting a retry instead of leaving unknown orphaned audio. Filesystem removal and the database write are not one transaction: partial audio removal cannot be undone, and a later database failure is reported separately so a retry can finish the row deletion. The worker wakes the root viewport even when deletion fails without changing the generation; the detail view waits for acknowledgement before claiming success ([deletion implementation and fixtures](../../crates/hark-app/src/storage/meetings.rs), [worker wakeup](../../crates/hark-app/src/storage/mod.rs), [UI reply handling](../../crates/hark-app/src/ui/meetings/detail.rs)).

Sources: [crates/hark-app/src/storage/mod.rs:1-365](../../crates/hark-app/src/storage/mod.rs#L1-L365), [crates/hark-app/src/storage/mod.rs:409-497](../../crates/hark-app/src/storage/mod.rs#L409-L497), [crates/hark-app/src/storage/meetings.rs](../../crates/hark-app/src/storage/meetings.rs), [crates/hark-app/src/pipeline.rs:541-600](../../crates/hark-app/src/pipeline.rs#L541-L600), [crates/hark-pipeline/src/events.rs:82-132](../../crates/hark-pipeline/src/events.rs#L82-L132)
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
