//! Hark local storage: dictation history + lifetime stats in SQLite.
//!
//! Design (Phase 4 spec, `tasks/2026-07-16-phase4-ui-storage.md` §3.3):
//! - WAL journal, two-connection pattern: the storage worker owns a writer
//!   `Store`, the UI thread owns a reader `Store` for paged queries. This
//!   crate is thread-agnostic; each `Store` stays on one thread.
//! - Migrations are numbered, immutable, and embedded; `PRAGMA user_version`
//!   tracks the applied count. Never renumber an applied migration.
//! - The database is the sanctioned transcript store. The text-bearing types
//!   (`NewDictation`, `Entry`) deliberately do not derive `Debug`, so a
//!   stray `{:?}` in a log line cannot leak transcript content.
//! - "Clear history" and "Reset stats" are independent: clearing entries
//!   never touches the stats row, and vice versa.
//! - Capture-off semantics: `record(d, false)` writes no entry row (no
//!   transcript content persisted) but the numeric counters still tick.
//! - Meeting storage (migration 004, `meetings.rs`) follows the same
//!   no-`Debug`-on-content-bearing-types rule; see that module's header.

use rusqlite::{params, Connection};
use std::path::Path;
use std::time::Duration;
use thiserror::Error;

mod crypto;
mod meetings;
mod search;
mod suggestions;
mod unlock;
pub use meetings::{
    MeetingDetail, MeetingSegment, MeetingSummary, NameSource, NewMeeting, SpeakerName,
    StoredSegment,
};
pub use search::EntrySearch;
pub use suggestions::{NewSuggestion, Suggestion, SuggestionStatus, UnreadDictations};
pub use unlock::{is_encrypted, key_fit, KeyFit};
mod insights;
pub use insights::{
    DailyActivity, InsightCoverage, InsightSummary, Insights, InsightsRequest, PhraseCount,
    UsageBreakdown, VoicePatterns, INSIGHTS_RETENTION_DAYS,
};

/// Embedded migrations, applied in order; index + 1 == resulting
/// `user_version`. Append only; never edit or renumber an applied file.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_init.sql"),
    include_str!("../migrations/002_stats_total_ms.sql"),
    include_str!("../migrations/003_entries_invocation.sql"),
    include_str!("../migrations/004_meetings.sql"),
    include_str!("../migrations/005_insight_events.sql"),
    include_str!("../migrations/006_meeting_transcript_status.sql"),
    include_str!("../migrations/007_meeting_speakers.sql"),
    include_str!("../migrations/008_entries_delivered.sql"),
    include_str!("../migrations/009_encrypted_storage.sql"),
    include_str!("../migrations/010_spellbook_suggestions.sql"),
];

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("cannot create data directory {path}: {source}")]
    CreateDir {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot open database at {path}: {source}")]
    Open {
        path: String,
        #[source]
        source: rusqlite::Error,
    },
    #[error("cannot check for a database at {path}: {source}")]
    Inspect {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("invalid insights request: {0}")]
    InsightsRequest(&'static str),
    #[error("insights calendar error: {0}")]
    Calendar(#[from] jiff::Error),
    #[error("storage encryption error: {0}")]
    Crypto(#[from] hark_crypto::CryptoError),
    #[error("database is encrypted at rest and cannot be opened without its storage key")]
    EncryptedWithoutKey,
    #[error(
        "database cleanup is waiting for another reader. Close other copies of Hark and retry"
    )]
    ScrubBusy,
    #[error("search cancelled")]
    Cancelled,
    #[error(
        "database schema version {found} is newer than this build supports (max {supported}); \
         upgrade Hark before opening this database"
    )]
    UnsupportedSchemaVersion { found: usize, supported: usize },
}

/// One completed dictation, ready to persist. Timing fields are wall-clock
/// milliseconds; `audio_ms` feeds numeric insight events, not transcript
/// entries. No `Debug` derive: carries transcript content.
pub struct NewDictation {
    pub ts_ms: i64,
    pub raw_text: String,
    pub final_text: String,
    pub voice: String,
    pub stt_provider: String,
    pub stt_model: String,
    /// `None` when cleanup did not run (Verbatim voice, gate skip, fail-open).
    pub cleanup_model: Option<String>,
    /// The invocation trigger that fired, when `final_text` is canned text
    /// the user authored rather than words they spoke. `None` normally.
    pub invocation: Option<String>,
    pub audio_ms: i64,
    pub stt_ms: i64,
    pub cleanup_ms: Option<i64>,
    pub total_ms: i64,
    pub spellbook_replacements: Option<i64>,
    /// Opt-in application identity only; never a window or document title.
    pub foreground_app: Option<String>,
    /// False when the words were transcribed but never reached the cursor (the
    /// paste failed, or the user retried the clip from History). Such a row is
    /// kept so the words are not lost, but it is not a completed dictation:
    /// see [`Store::record`].
    pub delivered: bool,
}

/// One stored history row. No `Debug` derive: carries transcript content.
pub struct Entry {
    pub id: i64,
    pub ts_ms: i64,
    pub raw_text: String,
    pub final_text: String,
    pub voice: String,
    pub stt_provider: String,
    pub stt_model: String,
    pub cleanup_model: Option<String>,
    /// The invocation trigger that produced this row, if any.
    pub invocation: Option<String>,
    pub stt_ms: i64,
    pub cleanup_ms: Option<i64>,
    pub total_ms: i64,
    /// False for a dictation that was transcribed but never pasted.
    pub delivered: bool,
}

/// Lifetime counters (numbers only, safe to log or Debug-format).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub dictations: i64,
    pub words: i64,
    pub audio_ms: i64,
    pub stt_ms: i64,
    pub cleanup_ms: i64,
    /// Sum of release-to-inject wall times (migration 002); entries recorded
    /// before 002 contribute 0, so a derived average converges upward.
    pub total_ms: i64,
    pub since_ts_ms: i64,
}

/// Retention policy for [`Store::prune`]. Validation (both >= 1) lives in
/// hark-config; the store executes whatever it is given.
#[derive(Debug, Clone, Copy)]
pub struct Retention {
    /// Keep at most this many newest entries.
    pub max_entries: u32,
    /// Delete entries strictly older than this many days.
    pub max_age_days: u32,
}

pub struct Store {
    conn: Connection,
    pub(crate) cipher: crypto::StoreCipher,
}

impl Store {
    /// Open (creating if needed) the database at `path` without encryption at
    /// rest. Refuses to open a database that has already been encrypted.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        let conn = open_file_connection(path)?;
        Store::init(conn, None, true)
    }

    /// Open (creating if needed) the database at `path` with 256-bit
    /// AES-256-GCM encryption at rest. Existing legacy plaintext databases are
    /// migrated atomically and `VACUUM`ed so zero plaintext pages remain.
    pub fn open_encrypted(
        path: &Path,
        key_ring: &hark_crypto::aead::KeyRing,
    ) -> Result<Store, StoreError> {
        let conn = open_file_connection(path)?;
        Store::init(conn, Some(key_ring.clone()), true)
    }

    /// In-memory database for tests; same schema and pragmas (an in-memory
    /// DB reports journal_mode "memory" instead of "wal", which is fine).
    pub fn open_in_memory() -> Result<Store, StoreError> {
        Store::init(Connection::open_in_memory()?, None, false)
    }

    /// Encrypted in-memory database for tests.
    pub fn open_in_memory_encrypted(
        key_ring: &hark_crypto::aead::KeyRing,
    ) -> Result<Store, StoreError> {
        Store::init(Connection::open_in_memory()?, Some(key_ring.clone()), false)
    }

    fn init(
        conn: Connection,
        key_ring: Option<hark_crypto::aead::KeyRing>,
        file_backed: bool,
    ) -> Result<Store, StoreError> {
        // WAL lets the reader connection see consistent snapshots while the
        // writer inserts. journal_mode returns the resulting mode as a row;
        // accept whatever comes back (file DBs report "wal").
        conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // Meeting cascades (migration 004) rely on ON DELETE CASCADE, which
        // SQLite only enforces when this is set per-connection.
        conn.pragma_update(None, "foreign_keys", "ON")?;

        let mut store = Store {
            conn,
            cipher: crypto::StoreCipher::plain(),
        };
        store.migrate()?;
        match key_ring {
            Some(ring) => {
                crypto::ensure_encrypted(&mut store.conn, &ring, file_backed)?;
                store.cipher = crypto::StoreCipher::encrypted(ring);
            }
            None => {
                crypto::ensure_unencrypted_open_allowed(&store.conn)?;
            }
        }
        // Seed the singleton stats row on first open. INSERT OR IGNORE keys
        // on the fixed id, so an existing row (and its counters) is kept.
        store.conn.execute(
            "INSERT OR IGNORE INTO stats (id, since_ts_ms) VALUES (1, ?1)",
            params![unix_now_ms()],
        )?;
        // Enforce numeric retention even when no provider is configured and
        // the dictation pipeline never starts to send its usual Prune command.
        insights::prune(&store.conn, unix_now_ms())?;
        Ok(store)
    }

    fn migrate(&mut self) -> Result<(), StoreError> {
        let applied_raw: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
        let applied = usize::try_from(applied_raw).unwrap_or(usize::MAX);
        if applied > MIGRATIONS.len() {
            return Err(StoreError::UnsupportedSchemaVersion {
                found: applied,
                supported: MIGRATIONS.len(),
            });
        }
        for (idx, sql) in MIGRATIONS.iter().enumerate().skip(applied) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            if idx + 1 == 5 {
                insights::backfill(&tx, unix_now_ms())?;
            }
            tx.pragma_update(None, "user_version", (idx + 1) as i64)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Persist one dictation: entry row (only when `capture`) plus stats
    /// update, in one transaction. With capture off, no transcript content
    /// is written but the numeric counters still tick.
    ///
    /// An undelivered dictation (`d.delivered == false`) is a History row and
    /// nothing else: it ticks no lifetime counter and records no insight
    /// event. "Words dictated" and "time saved" are credit for text that
    /// reached the user's app, and `total_ms` is a release-to-inject time
    /// that never completed. The user may still copy the words out of History;
    /// that is not something Hark can observe, so it is not counted either.
    pub fn record(&mut self, d: &NewDictation, capture: bool) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        if capture {
            let raw_text = self.cipher.encrypt(&d.raw_text, crypto::AAD_ENTRIES_RAW)?;
            let final_text = self
                .cipher
                .encrypt(&d.final_text, crypto::AAD_ENTRIES_FINAL)?;
            let invocation = self
                .cipher
                .encrypt_opt(d.invocation.as_deref(), crypto::AAD_ENTRIES_INVOCATION)?;
            tx.execute(
                "INSERT INTO entries (ts_ms, raw_text, final_text, voice, stt_provider, \
                 stt_model, cleanup_model, invocation, stt_ms, cleanup_ms, total_ms, delivered) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    d.ts_ms,
                    raw_text,
                    final_text,
                    d.voice,
                    d.stt_provider,
                    d.stt_model,
                    d.cleanup_model,
                    invocation,
                    d.stt_ms,
                    d.cleanup_ms,
                    d.total_ms,
                    d.delivered,
                ],
            )?;
        }
        if !d.delivered {
            tx.commit()?;
            return Ok(());
        }
        tx.execute(
            "UPDATE stats SET dictations = dictations + 1, words = words + ?1, \
             audio_ms = audio_ms + ?2, stt_ms = stt_ms + ?3, cleanup_ms = cleanup_ms + ?4, \
             total_ms = total_ms + ?5 \
             WHERE id = 1",
            params![
                spoken_word_count(d),
                d.audio_ms,
                d.stt_ms,
                d.cleanup_ms.unwrap_or(0),
                d.total_ms,
            ],
        )?;
        insights::record(&tx, d)?;
        tx.commit()?;
        Ok(())
    }

    /// Apply retention: delete entries strictly older than `max_age_days`
    /// and entries beyond the newest `max_entries`. Also expires unanswered
    /// Spellbook suggestions of that age and numeric insights older than 366
    /// days; returns the total number of rows deleted.
    pub fn prune(&mut self, retention: Retention, now_ms: i64) -> Result<usize, StoreError> {
        let cutoff = now_ms - i64::from(retention.max_age_days) * 86_400_000;
        let tx = self.conn.transaction()?;
        let by_age = tx.execute("DELETE FROM entries WHERE ts_ms < ?1", params![cutoff])?;
        // LIMIT -1 OFFSET n selects everything after the newest n.
        let by_count = tx.execute(
            "DELETE FROM entries WHERE id IN (\
             SELECT id FROM entries ORDER BY ts_ms DESC, id DESC LIMIT -1 OFFSET ?1)",
            params![retention.max_entries],
        )?;
        // An answered suggestion stays: it is what stops the same pair from
        // being proposed again.
        let suggestions = tx.execute(
            "DELETE FROM spellbook_suggestions WHERE status = 'pending' AND last_ts_ms < ?1",
            params![cutoff],
        )?;
        let numeric = insights::prune(&tx, now_ms)?;
        tx.commit()?;
        Ok(by_age + by_count + suggestions + numeric)
    }

    /// One page of history, newest first. `search` filters (case-insensitive
    /// substring over raw + final text); LIKE wildcards in the query are
    /// treated literally.
    pub fn entries(
        &self,
        search: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Entry>, StoreError> {
        self.entries_until(search, limit, offset, &|| false)
    }

    /// [`Store::entries`], failing with [`StoreError::Cancelled`] at the next
    /// row once `cancelled` turns true (a search decrypts row by row).
    fn entries_until(
        &self,
        search: Option<&str>,
        limit: u32,
        offset: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<Entry>, StoreError> {
        const COLS: &str = "id, ts_ms, raw_text, final_text, voice, stt_provider, \
                            stt_model, cleanup_model, invocation, stt_ms, cleanup_ms, total_ms, \
                            delivered";
        let map = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Entry> {
            Ok(Entry {
                id: r.get(0)?,
                ts_ms: r.get(1)?,
                raw_text: r.get(2)?,
                final_text: r.get(3)?,
                voice: r.get(4)?,
                stt_provider: r.get(5)?,
                stt_model: r.get(6)?,
                cleanup_model: r.get(7)?,
                invocation: r.get(8)?,
                stt_ms: r.get(9)?,
                cleanup_ms: r.get(10)?,
                total_ms: r.get(11)?,
                delivered: r.get(12)?,
            })
        };
        let query = search.map(str::trim).filter(|s| !s.is_empty());
        if self.cipher.is_encrypted() {
            if let Some(q) = query {
                let needle = q.to_lowercase();
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT {COLS} FROM entries ORDER BY ts_ms DESC, id DESC"
                ))?;
                let mut rows = stmt.query([])?;
                let mut matched = Vec::new();
                let mut skipped = 0u32;
                while let Some(row) = rows.next()? {
                    if cancelled() {
                        return Err(StoreError::Cancelled);
                    }
                    let mut entry = map(row)?;
                    self.decrypt_entry(&mut entry)?;
                    if entry.raw_text.to_lowercase().contains(&needle)
                        || entry.final_text.to_lowercase().contains(&needle)
                    {
                        if skipped < offset {
                            skipped += 1;
                            continue;
                        }
                        if matched.len() < limit as usize {
                            matched.push(entry);
                            if matched.len() == limit as usize {
                                break;
                            }
                        }
                    }
                }
                return Ok(matched);
            }
            let mut stmt = self.conn.prepare(&format!(
                "SELECT {COLS} FROM entries ORDER BY ts_ms DESC, id DESC LIMIT ?1 OFFSET ?2"
            ))?;
            let mut entries = stmt
                .query_map(params![limit, offset], map)?
                .collect::<Result<Vec<_>, _>>()?;
            for entry in &mut entries {
                self.decrypt_entry(entry)?;
            }
            return Ok(entries);
        }

        let rows = match query {
            Some(q) => {
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT {COLS} FROM entries \
                     WHERE raw_text LIKE '%' || ?1 || '%' ESCAPE '\\' \
                        OR final_text LIKE '%' || ?1 || '%' ESCAPE '\\' \
                     ORDER BY ts_ms DESC, id DESC LIMIT ?2 OFFSET ?3"
                ))?;
                let found = stmt.query_map(params![escape_like(q), limit, offset], map)?;
                found.collect::<Result<Vec<_>, _>>()?
            }
            None => {
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT {COLS} FROM entries ORDER BY ts_ms DESC, id DESC \
                     LIMIT ?1 OFFSET ?2"
                ))?;
                let found = stmt.query_map(params![limit, offset], map)?;
                found.collect::<Result<Vec<_>, _>>()?
            }
        };
        Ok(rows)
    }

    fn decrypt_entry(&self, entry: &mut Entry) -> Result<(), StoreError> {
        entry.raw_text = self
            .cipher
            .decrypt(&entry.raw_text, crypto::AAD_ENTRIES_RAW)?;
        entry.final_text = self
            .cipher
            .decrypt(&entry.final_text, crypto::AAD_ENTRIES_FINAL)?;
        entry.invocation = self
            .cipher
            .decrypt_opt(entry.invocation.take(), crypto::AAD_ENTRIES_INVOCATION)?;
        Ok(())
    }

    /// Total entries matching `search` (same semantics as [`Store::entries`]).
    pub fn entry_count(&self, search: Option<&str>) -> Result<u64, StoreError> {
        self.entry_count_until(search, &|| false)
    }

    /// [`Store::entry_count`], cancellable like [`Store::entries_until`].
    fn entry_count_until(
        &self,
        search: Option<&str>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<u64, StoreError> {
        let query = search.map(str::trim).filter(|s| !s.is_empty());
        if self.cipher.is_encrypted() {
            if let Some(q) = query {
                let needle = q.to_lowercase();
                let mut stmt = self
                    .conn
                    .prepare("SELECT raw_text, final_text FROM entries")?;
                let mut rows = stmt.query([])?;
                let mut count = 0u64;
                while let Some(row) = rows.next()? {
                    if cancelled() {
                        return Err(StoreError::Cancelled);
                    }
                    let raw = self
                        .cipher
                        .decrypt(&row.get::<_, String>(0)?, crypto::AAD_ENTRIES_RAW)?;
                    let fin = self
                        .cipher
                        .decrypt(&row.get::<_, String>(1)?, crypto::AAD_ENTRIES_FINAL)?;
                    if raw.to_lowercase().contains(&needle) || fin.to_lowercase().contains(&needle)
                    {
                        count += 1;
                    }
                }
                return Ok(count);
            }
        }
        let n: i64 = match query {
            Some(q) => self.conn.query_row(
                "SELECT COUNT(*) FROM entries \
                 WHERE raw_text LIKE '%' || ?1 || '%' ESCAPE '\\' \
                    OR final_text LIKE '%' || ?1 || '%' ESCAPE '\\'",
                params![escape_like(q)],
                |r| r.get(0),
            )?,
            None => self
                .conn
                .query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))?,
        };
        Ok(n as u64)
    }

    /// Delete one entry; `false` when the id did not exist.
    pub fn delete_entry(&mut self, id: i64) -> Result<bool, StoreError> {
        let n = self
            .conn
            .execute("DELETE FROM entries WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    /// "Clear history": deletes all entries and the Spellbook suggestions drawn
    /// from them, answered ones included (they quote the same transcripts).
    /// Never touches stats.
    pub fn clear_entries(&mut self) -> Result<usize, StoreError> {
        let tx = self.conn.transaction()?;
        let entries = tx.execute("DELETE FROM entries", [])?;
        let suggestions = tx.execute("DELETE FROM spellbook_suggestions", [])?;
        tx.commit()?;
        Ok(entries + suggestions)
    }

    pub fn stats(&self) -> Result<Stats, StoreError> {
        Ok(self.conn.query_row(
            "SELECT dictations, words, audio_ms, stt_ms, cleanup_ms, total_ms, since_ts_ms \
             FROM stats WHERE id = 1",
            [],
            |r| {
                Ok(Stats {
                    dictations: r.get(0)?,
                    words: r.get(1)?,
                    audio_ms: r.get(2)?,
                    stt_ms: r.get(3)?,
                    cleanup_ms: r.get(4)?,
                    total_ms: r.get(5)?,
                    since_ts_ms: r.get(6)?,
                })
            },
        )?)
    }

    /// "Reset stats": zeroes the counters and restarts the since-date,
    /// never touches entries.
    pub fn reset_stats(&mut self, now_ms: i64) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE stats SET dictations = 0, words = 0, audio_ms = 0, \
             stt_ms = 0, cleanup_ms = 0, total_ms = 0, since_ts_ms = ?1 WHERE id = 1",
            params![now_ms],
        )?;
        tx.execute("DELETE FROM insight_events", [])?;
        tx.execute(
            "UPDATE insight_tracking SET since_ts_ms = ?1 WHERE id = 1",
            [now_ms],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn open_file_connection(path: &Path) -> Result<Connection, StoreError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| StoreError::CreateDir {
            path: dir.display().to_string(),
            source: e,
        })?;
    }
    Connection::open(path).map_err(|e| StoreError::Open {
        path: path.display().to_string(),
        source: e,
    })
}

/// Stats word counting: whitespace-separated tokens. Deliberately simple;
/// it feeds a lifetime counter, not billing.
fn word_count(text: &str) -> i64 {
    text.split_whitespace().count() as i64
}

/// The words to credit this dictation with: normally the injected text, but
/// the *spoken* text when an invocation fired.
///
/// The stats page values every word at 1500 ms ("time saved vs typing at
/// 40 WPM"). Counting the injected text would let a two-word trigger
/// producing a 300-word expansion fabricate about seven and a half minutes
/// of time saved, which would make the whole figure untrustworthy. The user
/// did say two words; the other 298 were already written.
fn spoken_word_count(d: &NewDictation) -> i64 {
    match d.invocation {
        Some(_) => word_count(&d.raw_text),
        None => word_count(&d.final_text),
    }
}

/// Escape LIKE wildcards so user search text matches literally
/// (pattern uses `ESCAPE '\'`). Shared with `meetings.rs`'s title search.
pub(crate) fn escape_like(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    for c in query.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn unix_now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond().max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_count_splits_on_any_whitespace() {
        assert_eq!(word_count(""), 0);
        assert_eq!(word_count("   "), 0);
        assert_eq!(word_count("one"), 1);
        assert_eq!(word_count("two  words\tand\nmore"), 4);
    }

    #[test]
    fn escape_like_neutralizes_wildcards() {
        assert_eq!(escape_like("plain"), "plain");
        assert_eq!(escape_like("100%"), "100\\%");
        assert_eq!(escape_like("a_b"), "a\\_b");
        assert_eq!(escape_like("back\\slash"), "back\\\\slash");
    }
}
