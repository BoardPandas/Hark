//! Application-layer AES-256-GCM encryption for `hark.db` content columns.
//!
//! Associated data identifies the column. Meeting fields also include the
//! meeting ID, and speaker names include the speaker key. Dictation fields
//! use the same column label across entries.
//!
//! Opening a legacy plaintext database with [`ensure_encrypted`] atomically
//! drops plaintext FTS5 shadow tables, clears frozen legacy `meeting_speakers`,
//! encrypts every existing row, writes a `key_verify` sentinel into
//! `store_meta`, and runs `VACUUM` + `wal_checkpoint(TRUNCATE)` so zero
//! plaintext residue remains in freelist pages or the WAL.

use crate::StoreError;
use hark_crypto::aead::{KeyRing, ENVELOPE_PREFIX};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::time::Duration;

pub(crate) const AAD_META_VERIFY: &[u8] = b"hark-store:v1:meta.key_verify";
pub(crate) const AAD_ENTRIES_RAW: &[u8] = b"hark-store:v1:entries.raw_text";
pub(crate) const AAD_ENTRIES_FINAL: &[u8] = b"hark-store:v1:entries.final_text";
pub(crate) const AAD_ENTRIES_INVOCATION: &[u8] = b"hark-store:v1:entries.invocation";
pub(crate) const AAD_SUGGESTIONS_HEARD: &[u8] = b"hark-store:v1:spellbook_suggestions.heard";
pub(crate) const AAD_SUGGESTIONS_TERM: &[u8] = b"hark-store:v1:spellbook_suggestions.term";

const META_ENCRYPTION_VERSION: &str = "encryption_version";
const META_KEY_ID: &str = "key_id";
const META_KEY_VERIFY: &str = "key_verify";
const META_SCRUB: &str = "storage_scrub";
const ENCRYPTION_VERSION_V1: &str = "1";
const KEY_CHECK_SENTINEL: &str = "hark-store-key-check-v1";

pub(crate) fn aad_meeting_title(meeting_id: &str) -> Vec<u8> {
    format!("hark-store:v1:meetings.title:{meeting_id}").into_bytes()
}

pub(crate) fn aad_meeting_notes(meeting_id: &str) -> Vec<u8> {
    format!("hark-store:v1:meetings.notes_json:{meeting_id}").into_bytes()
}

pub(crate) fn aad_segment_text(meeting_id: &str) -> Vec<u8> {
    format!("hark-store:v1:meeting_segments.text:{meeting_id}").into_bytes()
}

pub(crate) fn aad_speaker_name(meeting_id: &str, speaker_key: &str) -> Vec<u8> {
    format!("hark-store:v1:meeting_speaker_names.display_name:{meeting_id}:{speaker_key}")
        .into_bytes()
}

/// Production connections hold a key ring. In-memory tests can omit it.
pub(crate) struct StoreCipher {
    ring: Option<KeyRing>,
}

impl StoreCipher {
    pub(crate) fn plain() -> Self {
        Self { ring: None }
    }

    pub(crate) fn encrypted(ring: KeyRing) -> Self {
        Self { ring: Some(ring) }
    }

    pub(crate) fn is_encrypted(&self) -> bool {
        self.ring.is_some()
    }

    pub(crate) fn encrypt(&self, plaintext: &str, aad: &[u8]) -> Result<String, StoreError> {
        match &self.ring {
            Some(ring) => Ok(ring.encrypt_str(plaintext, aad)?),
            None => Ok(plaintext.to_string()),
        }
    }

    pub(crate) fn encrypt_opt(
        &self,
        plaintext: Option<&str>,
        aad: &[u8],
    ) -> Result<Option<String>, StoreError> {
        match plaintext {
            Some(text) => Ok(Some(self.encrypt(text, aad)?)),
            None => Ok(None),
        }
    }

    pub(crate) fn decrypt(&self, stored: &str, aad: &[u8]) -> Result<String, StoreError> {
        match &self.ring {
            Some(ring) => Ok(ring.decrypt_str(stored, aad)?.0),
            None => Ok(stored.to_string()),
        }
    }

    pub(crate) fn decrypt_opt(
        &self,
        stored: Option<String>,
        aad: &[u8],
    ) -> Result<Option<String>, StoreError> {
        match stored {
            Some(text) => Ok(Some(self.decrypt(&text, aad)?)),
            None => Ok(None),
        }
    }
}

fn read_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM store_meta WHERE key = ?1",
        params![key],
        |r| r.get(0),
    )
    .optional()
}

/// The key-check value of an encrypted database, or `None` for one that was
/// never encrypted (including schemas older than `store_meta`).
pub(crate) fn sentinel(conn: &Connection) -> Result<Option<String>, StoreError> {
    let has_meta: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'store_meta')",
        [],
        |r| r.get(0),
    )?;
    if !has_meta || read_meta(conn, META_ENCRYPTION_VERSION)?.is_none() {
        return Ok(None);
    }
    read_meta(conn, META_KEY_VERIFY)?
        .map(Some)
        .ok_or(StoreError::Crypto(hark_crypto::CryptoError::InvalidFormat(
            "missing store key verification sentinel",
        )))
}

pub(crate) fn opens(ring: &KeyRing, sentinel: &str) -> Result<bool, StoreError> {
    Ok(ring.decrypt_str(sentinel, AAD_META_VERIFY)?.0 == KEY_CHECK_SENTINEL)
}

/// Reject an unkeyed `Store::open` on a database that has already been
/// encrypted at rest.
pub(crate) fn ensure_unencrypted_open_allowed(conn: &Connection) -> Result<(), StoreError> {
    if read_meta(conn, META_ENCRYPTION_VERSION)?.is_some() {
        return Err(StoreError::EncryptedWithoutKey);
    }
    Ok(())
}

/// Verify key validity on an already-encrypted database (re-encrypting rows
/// under the primary key if opened via a legacy rotation key), or migrate a
/// legacy plaintext database to encrypted storage in one atomic transaction
/// followed by `VACUUM` and `PRAGMA wal_checkpoint(TRUNCATE)`.
pub(crate) fn ensure_encrypted(
    conn: &mut Connection,
    ring: &KeyRing,
    file_backed: bool,
) -> Result<(), StoreError> {
    match read_meta(conn, META_ENCRYPTION_VERSION)?.as_deref() {
        Some(ENCRYPTION_VERSION_V1) => {
            let sentinel = read_meta(conn, META_KEY_VERIFY)?.ok_or_else(|| {
                StoreError::Crypto(hark_crypto::CryptoError::InvalidFormat(
                    "missing store key verification sentinel",
                ))
            })?;
            let (plain, used_legacy) = ring.decrypt_str(&sentinel, AAD_META_VERIFY)?;
            if plain != KEY_CHECK_SENTINEL {
                return Err(StoreError::Crypto(hark_crypto::CryptoError::Decrypt));
            }
            try_ensure_plaintext_indexes(conn)?;
            encrypt_unencrypted_rows(conn, ring)?;
            if used_legacy {
                rotate_all_rows(conn, ring)?;
            }
        }
        Some(_) => {
            return Err(StoreError::Crypto(hark_crypto::CryptoError::InvalidFormat(
                "unsupported database encryption version",
            )))
        }
        None => {
            migrate_plaintext_to_encrypted(conn, ring)?;
            try_ensure_plaintext_indexes(conn)?;
        }
    }
    if file_backed {
        finish_scrub(conn)?;
    }
    Ok(())
}

fn migrate_plaintext_to_encrypted(conn: &mut Connection, ring: &KeyRing) -> Result<(), StoreError> {
    let tx = conn.transaction()?;

    // Remove plaintext FTS5 virtual table and its sync triggers, and clear the
    // frozen 004 meeting_speakers table so zero plaintext transcript/name data
    // survives in shadow or legacy tables.
    tx.execute_batch(
        "DROP TRIGGER IF EXISTS meeting_segments_ai;
         DROP TRIGGER IF EXISTS meeting_segments_ad;
         DROP TRIGGER IF EXISTS meeting_segments_au;
         DROP TABLE IF EXISTS meeting_segments_fts;
         DELETE FROM meeting_speakers;",
    )?;

    // Encrypt existing dictation entries.
    {
        let mut stmt = tx.prepare("SELECT id, raw_text, final_text, invocation FROM entries")?;
        let rows: Vec<(i64, String, String, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare(
            "UPDATE entries SET raw_text = ?2, final_text = ?3, invocation = ?4 WHERE id = ?1",
        )?;
        for (id, raw, fin, inv) in rows {
            let enc_raw = ring.encrypt_str(&raw, AAD_ENTRIES_RAW)?;
            let enc_fin = ring.encrypt_str(&fin, AAD_ENTRIES_FINAL)?;
            let enc_inv = inv
                .as_deref()
                .map(|s| ring.encrypt_str(s, AAD_ENTRIES_INVOCATION))
                .transpose()?;
            upd.execute(params![id, enc_raw, enc_fin, enc_inv])?;
        }
    }

    // Encrypt existing meetings titles and notes.
    {
        let mut stmt = tx.prepare("SELECT id, title, notes_json FROM meetings")?;
        let rows: Vec<(String, Option<String>, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd =
            tx.prepare("UPDATE meetings SET title = ?2, notes_json = ?3 WHERE id = ?1")?;
        for (id, title, notes) in rows {
            let enc_title = title
                .as_deref()
                .map(|s| ring.encrypt_str(s, &aad_meeting_title(&id)))
                .transpose()?;
            let enc_notes = notes
                .as_deref()
                .map(|s| ring.encrypt_str(s, &aad_meeting_notes(&id)))
                .transpose()?;
            upd.execute(params![id, enc_title, enc_notes])?;
        }
    }

    // Encrypt existing meeting segments.
    {
        let mut stmt = tx.prepare("SELECT id, meeting_id, text FROM meeting_segments")?;
        let rows: Vec<(i64, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare("UPDATE meeting_segments SET text = ?2 WHERE id = ?1")?;
        for (id, meeting_id, text) in rows {
            let enc = ring.encrypt_str(&text, &aad_segment_text(&meeting_id))?;
            upd.execute(params![id, enc])?;
        }
    }

    // Encrypt existing speaker display names.
    {
        let mut stmt =
            tx.prepare("SELECT meeting_id, speaker_key, display_name FROM meeting_speaker_names")?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare(
            "UPDATE meeting_speaker_names SET display_name = ?3 \
             WHERE meeting_id = ?1 AND speaker_key = ?2",
        )?;
        for (meeting_id, speaker_key, display_name) in rows {
            let enc =
                ring.encrypt_str(&display_name, &aad_speaker_name(&meeting_id, &speaker_key))?;
            upd.execute(params![meeting_id, speaker_key, enc])?;
        }
    }

    rewrite_suggestions(&tx, |cell, aad| Ok(Some(ring.encrypt_str(cell, aad)?)))?;

    write_meta(&tx, ring)?;
    tx.commit()?;
    Ok(())
}

/// Replace every suggestion cell for which `seal` returns a new value.
fn rewrite_suggestions(
    tx: &rusqlite::Transaction<'_>,
    seal: impl Fn(&str, &[u8]) -> Result<Option<String>, StoreError>,
) -> Result<(), StoreError> {
    let mut stmt = tx.prepare("SELECT id, heard, term FROM spellbook_suggestions")?;
    let rows: Vec<(i64, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut upd = tx.prepare(
        "UPDATE spellbook_suggestions \
         SET heard = COALESCE(?2, heard), term = COALESCE(?3, term) WHERE id = ?1",
    )?;
    for (id, heard, term) in rows {
        let heard = seal(&heard, AAD_SUGGESTIONS_HEARD)?;
        let term = seal(&term, AAD_SUGGESTIONS_TERM)?;
        if heard.is_some() || term.is_some() {
            upd.execute(params![id, heard, term])?;
        }
    }
    Ok(())
}

/// The encrypted columns of one table, and the partial index that lists the
/// rows where any of them lacks the envelope prefix.
struct PlaintextCheck {
    table: &'static str,
    index: &'static str,
    columns: &'static [&'static str],
}

/// Every content column that must hold an envelope. A new encrypted column
/// belongs here and in [`encrypt_unencrypted_rows`].
const PLAINTEXT_CHECKS: [PlaintextCheck; 5] = [
    PlaintextCheck {
        table: "entries",
        index: "idx_entries_plaintext",
        columns: &["raw_text", "final_text", "invocation"],
    },
    PlaintextCheck {
        table: "meetings",
        index: "idx_meetings_plaintext",
        columns: &["title", "notes_json"],
    },
    PlaintextCheck {
        table: "meeting_segments",
        index: "idx_meeting_segments_plaintext",
        columns: &["text"],
    },
    PlaintextCheck {
        table: "meeting_speaker_names",
        index: "idx_meeting_speaker_names_plaintext",
        columns: &["display_name"],
    },
    PlaintextCheck {
        table: "spellbook_suggestions",
        index: "idx_spellbook_suggestions_plaintext",
        columns: &["heard", "term"],
    },
];

impl PlaintextCheck {
    /// True for a row holding plaintext. The prefix is a literal because
    /// SQLite rejects bound parameters in an index and cannot match a bound
    /// one to it. A NULL cell compares as NULL, so it never matches.
    fn predicate(&self) -> String {
        let prefix_len = ENVELOPE_PREFIX.chars().count();
        self.columns
            .iter()
            .map(|column| format!("substr({column}, 1, {prefix_len}) != '{ENVELOPE_PREFIX}'"))
            .collect::<Vec<_>>()
            .join(" OR ")
    }

    /// The key is the constant 1, so the index holds rowids and no row data.
    fn create_index_sql(&self) -> String {
        format!(
            "CREATE INDEX {} ON {}(1) WHERE {}",
            self.index,
            self.table,
            self.predicate()
        )
    }

    /// Whether the index exists with exactly this build's definition. A
    /// same-named index with another predicate could miss plaintext.
    fn index_is_current(&self, conn: &Connection) -> Result<bool, StoreError> {
        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
                params![self.index],
                |r| r.get(0),
            )
            .optional()?;
        Ok(sql.is_some_and(|sql| sql == self.create_index_sql()))
    }

    /// `INDEXED BY` makes SQLite fail rather than quietly scan the table.
    fn exists_sql(&self, indexed: bool) -> String {
        let hint = if indexed {
            format!(" INDEXED BY {}", self.index)
        } else {
            String::new()
        };
        format!(
            "SELECT EXISTS(SELECT 1 FROM {}{hint} WHERE {})",
            self.table,
            self.predicate()
        )
    }
}

/// Create the plaintext indexes if any is missing or differs, all in one
/// transaction. SQLite then maintains them on every write by any build, so a
/// row written by an older Hark is listed the moment it is committed.
///
/// Not a numbered migration on purpose: builds from 0.74.3 on refuse a
/// `user_version` above their own, so bumping it for an optimisation would
/// lock out anyone who rolls back. Older builds ignore the extra indexes.
fn ensure_plaintext_indexes(conn: &mut Connection) -> Result<(), StoreError> {
    if plaintext_indexes_are_current(conn)? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for check in &PLAINTEXT_CHECKS {
        if !check.index_is_current(&tx)? {
            tx.execute_batch(&format!(
                "DROP INDEX IF EXISTS {}; {};",
                check.index,
                check.create_index_sql()
            ))?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn plaintext_indexes_are_current(conn: &Connection) -> Result<bool, StoreError> {
    for check in &PLAINTEXT_CHECKS {
        if !check.index_is_current(conn)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`ensure_plaintext_indexes`], tolerating failure (a locked database, a full
/// disk): [`has_unencrypted_rows`] then scans the tables instead, which is
/// slower but finds the same rows, and the next open tries again. Does not
/// wait for a lock, because this runs before the window appears.
fn try_ensure_plaintext_indexes(conn: &mut Connection) -> Result<(), StoreError> {
    conn.busy_timeout(Duration::ZERO)?;
    let built = ensure_plaintext_indexes(conn);
    conn.busy_timeout(crate::BUSY_TIMEOUT)?;
    if let Err(e) = built {
        log::warn!("storage: plaintext check indexes not built, scanning instead: {e}");
    }
    Ok(())
}

/// Read-only check for any plaintext cells (missing the `hark:enc:v1:`
/// envelope prefix) or legacy plaintext shadow tables left behind when a
/// pre-encryption build (`<= 0.72`) opened an already-migrated database.
fn has_unencrypted_rows(conn: &Connection) -> Result<bool, StoreError> {
    for check in &PLAINTEXT_CHECKS {
        let sql = check.exists_sql(check.index_is_current(conn)?);
        let found: i64 = conn.query_row(&sql, [], |r| r.get(0))?;
        if found != 0 {
            return Ok(true);
        }
    }
    let legacy_checks = [
        "SELECT EXISTS(SELECT 1 FROM meeting_speakers)",
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'meeting_segments_fts')",
    ];
    for sql in legacy_checks {
        let found: i64 = conn.query_row(sql, [], |r| r.get(0))?;
        if found != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Encrypt any stray unprefixed plaintext cells in an already-encrypted
/// database (for example, rows written by a pre-0.73 Hark build that opened a
/// `user_version = 9` database before upgrading). Already-prefixed envelopes are
/// left intact for the normal authenticated read path.
///
/// Returns `Ok(true)` if any rows or legacy tables were cleaned up.
fn encrypt_unencrypted_rows(conn: &mut Connection, ring: &KeyRing) -> Result<bool, StoreError> {
    if !has_unencrypted_rows(conn)? {
        return Ok(false);
    }

    let prefix = ENVELOPE_PREFIX;
    let prefix_len = prefix.chars().count() as i64;
    let tx = conn.transaction()?;

    tx.execute_batch(
        "DROP TRIGGER IF EXISTS meeting_segments_ai;
         DROP TRIGGER IF EXISTS meeting_segments_ad;
         DROP TRIGGER IF EXISTS meeting_segments_au;
         DROP TABLE IF EXISTS meeting_segments_fts;
         DELETE FROM meeting_speakers;",
    )?;

    {
        let mut stmt = tx.prepare(
            "SELECT id, raw_text, final_text, invocation FROM entries \
             WHERE substr(raw_text, 1, ?1) != ?2 \
                OR substr(final_text, 1, ?1) != ?2 \
                OR (invocation IS NOT NULL AND substr(invocation, 1, ?1) != ?2)",
        )?;
        let rows: Vec<(i64, String, String, Option<String>)> = stmt
            .query_map(params![prefix_len, prefix], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare(
            "UPDATE entries SET raw_text = ?2, final_text = ?3, invocation = ?4 WHERE id = ?1",
        )?;
        for (id, raw, fin, inv) in rows {
            let enc_raw = if KeyRing::is_encrypted(&raw) {
                raw
            } else {
                ring.encrypt_str(&raw, AAD_ENTRIES_RAW)?
            };
            let enc_fin = if KeyRing::is_encrypted(&fin) {
                fin
            } else {
                ring.encrypt_str(&fin, AAD_ENTRIES_FINAL)?
            };
            let enc_inv = match inv {
                Some(s) if KeyRing::is_encrypted(&s) => Some(s),
                Some(s) => Some(ring.encrypt_str(&s, AAD_ENTRIES_INVOCATION)?),
                None => None,
            };
            upd.execute(params![id, enc_raw, enc_fin, enc_inv])?;
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT id, title, notes_json FROM meetings \
             WHERE (title IS NOT NULL AND substr(title, 1, ?1) != ?2) \
                OR (notes_json IS NOT NULL AND substr(notes_json, 1, ?1) != ?2)",
        )?;
        let rows: Vec<(String, Option<String>, Option<String>)> = stmt
            .query_map(params![prefix_len, prefix], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd =
            tx.prepare("UPDATE meetings SET title = ?2, notes_json = ?3 WHERE id = ?1")?;
        for (id, title, notes) in rows {
            let enc_title = match title {
                Some(s) if KeyRing::is_encrypted(&s) => Some(s),
                Some(s) => Some(ring.encrypt_str(&s, &aad_meeting_title(&id))?),
                None => None,
            };
            let enc_notes = match notes {
                Some(s) if KeyRing::is_encrypted(&s) => Some(s),
                Some(s) => Some(ring.encrypt_str(&s, &aad_meeting_notes(&id))?),
                None => None,
            };
            upd.execute(params![id, enc_title, enc_notes])?;
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT id, meeting_id, text FROM meeting_segments \
             WHERE substr(text, 1, ?1) != ?2",
        )?;
        let rows: Vec<(i64, String, String)> = stmt
            .query_map(params![prefix_len, prefix], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare("UPDATE meeting_segments SET text = ?2 WHERE id = ?1")?;
        for (id, meeting_id, text) in rows {
            let enc = ring.encrypt_str(&text, &aad_segment_text(&meeting_id))?;
            upd.execute(params![id, enc])?;
        }
    }

    {
        let mut stmt = tx.prepare(
            "SELECT meeting_id, speaker_key, display_name FROM meeting_speaker_names \
             WHERE substr(display_name, 1, ?1) != ?2",
        )?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map(params![prefix_len, prefix], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare(
            "UPDATE meeting_speaker_names SET display_name = ?3 \
             WHERE meeting_id = ?1 AND speaker_key = ?2",
        )?;
        for (meeting_id, speaker_key, display_name) in rows {
            let enc =
                ring.encrypt_str(&display_name, &aad_speaker_name(&meeting_id, &speaker_key))?;
            upd.execute(params![meeting_id, speaker_key, enc])?;
        }
    }

    rewrite_suggestions(&tx, |cell, aad| {
        Ok(match KeyRing::is_encrypted(cell) {
            true => None,
            false => Some(ring.encrypt_str(cell, aad)?),
        })
    })?;

    require_scrub(&tx)?;
    tx.commit()?;
    Ok(true)
}

/// Re-encrypt all rows and metadata under the current primary key during a
/// dual-read key rotation.
fn rotate_all_rows(conn: &mut Connection, ring: &KeyRing) -> Result<(), StoreError> {
    let tx = conn.transaction()?;

    {
        let mut stmt = tx.prepare("SELECT id, raw_text, final_text, invocation FROM entries")?;
        let rows: Vec<(i64, String, String, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare(
            "UPDATE entries SET raw_text = ?2, final_text = ?3, invocation = ?4 WHERE id = ?1",
        )?;
        for (id, raw, fin, inv) in rows {
            let (raw_pt, raw_old) = ring.decrypt_str(&raw, AAD_ENTRIES_RAW)?;
            let (fin_pt, fin_old) = ring.decrypt_str(&fin, AAD_ENTRIES_FINAL)?;
            let (inv_pt, inv_old) = match inv {
                Some(s) => {
                    let (p, o) = ring.decrypt_str(&s, AAD_ENTRIES_INVOCATION)?;
                    (Some(p), o)
                }
                None => (None, false),
            };
            if raw_old || fin_old || inv_old {
                let enc_raw = ring.encrypt_str(&raw_pt, AAD_ENTRIES_RAW)?;
                let enc_fin = ring.encrypt_str(&fin_pt, AAD_ENTRIES_FINAL)?;
                let enc_inv = inv_pt
                    .as_deref()
                    .map(|s| ring.encrypt_str(s, AAD_ENTRIES_INVOCATION))
                    .transpose()?;
                upd.execute(params![id, enc_raw, enc_fin, enc_inv])?;
            }
        }
    }

    {
        let mut stmt = tx.prepare("SELECT id, title, notes_json FROM meetings")?;
        let rows: Vec<(String, Option<String>, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd =
            tx.prepare("UPDATE meetings SET title = ?2, notes_json = ?3 WHERE id = ?1")?;
        for (id, title, notes) in rows {
            let title_aad = aad_meeting_title(&id);
            let notes_aad = aad_meeting_notes(&id);
            let (t_pt, t_old) = match title {
                Some(s) => {
                    let (p, o) = ring.decrypt_str(&s, &title_aad)?;
                    (Some(p), o)
                }
                None => (None, false),
            };
            let (n_pt, n_old) = match notes {
                Some(s) => {
                    let (p, o) = ring.decrypt_str(&s, &notes_aad)?;
                    (Some(p), o)
                }
                None => (None, false),
            };
            if t_old || n_old {
                let enc_title = t_pt
                    .as_deref()
                    .map(|s| ring.encrypt_str(s, &title_aad))
                    .transpose()?;
                let enc_notes = n_pt
                    .as_deref()
                    .map(|s| ring.encrypt_str(s, &notes_aad))
                    .transpose()?;
                upd.execute(params![id, enc_title, enc_notes])?;
            }
        }
    }

    {
        let mut stmt = tx.prepare("SELECT id, meeting_id, text FROM meeting_segments")?;
        let rows: Vec<(i64, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare("UPDATE meeting_segments SET text = ?2 WHERE id = ?1")?;
        for (id, meeting_id, text) in rows {
            let aad = aad_segment_text(&meeting_id);
            let (pt, old) = ring.decrypt_str(&text, &aad)?;
            if old {
                let enc = ring.encrypt_str(&pt, &aad)?;
                upd.execute(params![id, enc])?;
            }
        }
    }

    {
        let mut stmt =
            tx.prepare("SELECT meeting_id, speaker_key, display_name FROM meeting_speaker_names")?;
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut upd = tx.prepare(
            "UPDATE meeting_speaker_names SET display_name = ?3 \
             WHERE meeting_id = ?1 AND speaker_key = ?2",
        )?;
        for (meeting_id, speaker_key, display_name) in rows {
            let aad = aad_speaker_name(&meeting_id, &speaker_key);
            let (pt, old) = ring.decrypt_str(&display_name, &aad)?;
            if old {
                let enc = ring.encrypt_str(&pt, &aad)?;
                upd.execute(params![meeting_id, speaker_key, enc])?;
            }
        }
    }

    rewrite_suggestions(&tx, |cell, aad| {
        let (plain, old) = ring.decrypt_str(cell, aad)?;
        Ok(match old {
            true => Some(ring.encrypt_str(&plain, aad)?),
            false => None,
        })
    })?;

    write_meta(&tx, ring)?;
    tx.commit()?;
    Ok(())
}

fn write_meta(tx: &rusqlite::Transaction<'_>, ring: &KeyRing) -> Result<(), StoreError> {
    require_scrub(tx)?;
    let sentinel = ring.encrypt_str(KEY_CHECK_SENTINEL, AAD_META_VERIFY)?;
    let key_id = ring.primary_key_id().to_string();
    for (k, v) in [
        (META_ENCRYPTION_VERSION, ENCRYPTION_VERSION_V1),
        (META_KEY_ID, key_id.as_str()),
        (META_KEY_VERIFY, sentinel.as_str()),
    ] {
        tx.execute(
            "INSERT INTO store_meta (key, value) VALUES (?1, ?2) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![k, v],
        )?;
    }
    Ok(())
}

// VACUUM runs outside the transaction. Commit the obligation alongside the
// changed rows. A second connection must not acknowledge a newer repair.
fn require_scrub(tx: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO store_meta (key, value) VALUES (?1, hex(randomblob(16)))",
        [META_SCRUB],
    )?;
    Ok(())
}

fn finish_scrub(conn: &Connection) -> Result<(), StoreError> {
    // Older builds left no evidence that the post-migration steps finished.
    // Run them once on those databases, too.
    let pending = read_meta(conn, META_SCRUB)?;
    if pending.as_deref() == Some("done") {
        return Ok(());
    }
    conn.execute_batch("VACUUM")?;
    let busy: bool = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    if busy {
        return Err(StoreError::ScrubBusy);
    }
    conn.execute(
        "INSERT INTO store_meta (key, value) VALUES (?1, 'done')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE store_meta.value = ?2",
        params![META_SCRUB, pending],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use hark_crypto::MasterKey;

    fn ring() -> KeyRing {
        KeyRing::from_master_keys(&MasterKey::generate().unwrap(), &[]).unwrap()
    }

    #[test]
    fn a_reader_blocking_the_checkpoint_leaves_cleanup_for_the_next_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locked.db");
        let key = ring();
        let mut store = Store::open(&path).unwrap();
        store.conn.busy_timeout(Duration::ZERO).unwrap();
        let reader = Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT * FROM entries;")
            .unwrap();

        assert!(matches!(
            ensure_encrypted(&mut store.conn, &key, true),
            Err(StoreError::ScrubBusy)
        ));
        assert!(read_meta(&store.conn, META_KEY_VERIFY).unwrap().is_some());
        reader.execute_batch("ROLLBACK").unwrap();
        let schema = || {
            reader
                .pragma_query_value(None, "schema_version", |row| row.get::<_, i64>(0))
                .unwrap()
        };
        let before = schema();
        drop(store);
        drop(Store::open_encrypted(&path, &key).unwrap());
        let after = schema();
        assert!(after > before, "the interrupted VACUUM must be retried");
        drop(Store::open_encrypted(&path, &key).unwrap());
        assert_eq!(schema(), after, "ordinary opens must skip VACUUM");
    }

    #[test]
    fn a_crash_after_healing_plaintext_cannot_skip_the_scrub() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("healed.db");
        let key = ring();
        let mut store = Store::open_encrypted(&path, &key).unwrap();
        store.conn.execute_batch(
            "INSERT INTO entries (ts_ms, raw_text, final_text, voice, stt_provider, stt_model, stt_ms, total_ms)
             VALUES (1, 'repair this', 'repair this', 'direct', 'test', 'test', 1, 1);"
        ).unwrap();
        assert!(encrypt_unencrypted_rows(&mut store.conn, &key).unwrap());
        // Simulate a stop between the commit and the out-of-transaction VACUUM.
        store.conn.execute_batch("CREATE TABLE scratch(data); INSERT INTO scratch VALUES(zeroblob(65536)); DROP TABLE scratch;").unwrap();
        let free_pages = |conn: &Connection| {
            conn.pragma_query_value(None, "freelist_count", |row| row.get::<_, i64>(0))
                .unwrap()
        };
        assert!(free_pages(&store.conn) > 0);
        drop(store);
        let reopened = Store::open_encrypted(&path, &key).unwrap();
        assert_eq!(free_pages(&reopened.conn), 0);
        assert_eq!(
            reopened.entries(None, 1, 0).unwrap()[0].raw_text,
            "repair this"
        );
    }

    fn query_plan(conn: &Connection, sql: &str) -> String {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let steps = stmt
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        steps.join("; ")
    }

    /// One plaintext write per covered column, onto an encrypted row.
    const PLANTS: [&str; 9] = [
        "UPDATE entries SET raw_text = 'PLANTED'",
        "UPDATE entries SET final_text = 'PLANTED'",
        "UPDATE entries SET invocation = 'PLANTED'",
        "UPDATE meetings SET title = 'PLANTED'",
        "UPDATE meetings SET notes_json = 'PLANTED'",
        "UPDATE meeting_segments SET text = 'PLANTED'",
        "UPDATE meeting_speaker_names SET display_name = 'PLANTED'",
        "UPDATE spellbook_suggestions SET heard = 'PLANTED'",
        "UPDATE spellbook_suggestions SET term = 'PLANTED'",
    ];

    fn seeded(ring: &KeyRing) -> Store {
        let store = Store::open_in_memory_encrypted(ring).unwrap();
        let enc = |aad: &[u8]| ring.encrypt_str("secret", aad).unwrap();
        store
            .conn
            .execute(
                "INSERT INTO entries (ts_ms, raw_text, final_text, voice, stt_provider, \
                 stt_model, stt_ms, total_ms) VALUES (1, ?1, ?2, 'v', 'p', 'm', 1, 1)",
                params![enc(AAD_ENTRIES_RAW), enc(AAD_ENTRIES_FINAL)],
            )
            .unwrap();
        store
            .conn
            .execute_batch(
                "INSERT INTO meetings (id, started_ms, trigger, stt_provider) \
                 VALUES ('m1', 1, 'manual', 'p');",
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO meeting_segments (meeting_id, start_ms, end_ms, channel, text) \
                 VALUES ('m1', 0, 1, 0, ?1)",
                params![enc(&aad_segment_text("m1"))],
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO meeting_speaker_names (meeting_id, speaker_key, display_name) \
                 VALUES ('m1', 'me', ?1)",
                params![enc(&aad_speaker_name("m1", "me"))],
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO spellbook_suggestions (heard, term, seen_count, last_ts_ms) \
                 VALUES (?1, ?2, 1, 1)",
                params![enc(AAD_SUGGESTIONS_HEARD), enc(AAD_SUGGESTIONS_TERM)],
            )
            .unwrap();
        store
    }

    #[test]
    fn plaintext_check_reads_only_the_partial_indexes() {
        let store = Store::open_in_memory_encrypted(&ring()).unwrap();
        for check in &PLAINTEXT_CHECKS {
            assert!(check.index_is_current(&store.conn).unwrap());
            let plan = query_plan(&store.conn, &check.exists_sql(true));
            assert!(
                plan.contains(&format!("USING INDEX {}", check.index))
                    || plan.contains(&format!("USING COVERING INDEX {}", check.index)),
                "{}: {plan}",
                check.table
            );
        }
    }

    #[test]
    fn plaintext_in_any_covered_column_is_found_and_encrypted() {
        let ring = ring();
        for indexed in [true, false] {
            for plant in PLANTS {
                let mut store = seeded(&ring);
                if !indexed {
                    for check in &PLAINTEXT_CHECKS {
                        store
                            .conn
                            .execute_batch(&format!("DROP INDEX {}", check.index))
                            .unwrap();
                    }
                }
                assert!(!has_unencrypted_rows(&store.conn).unwrap(), "{plant}");
                assert_eq!(store.conn.execute(plant, []).unwrap(), 1);
                assert!(has_unencrypted_rows(&store.conn).unwrap(), "{plant}");
                assert!(encrypt_unencrypted_rows(&mut store.conn, &ring).unwrap());
                assert!(!has_unencrypted_rows(&store.conn).unwrap(), "{plant}");
            }
        }
    }

    #[test]
    fn a_same_named_index_with_another_definition_is_not_trusted() {
        let ring = ring();
        let mut store = seeded(&ring);
        store
            .conn
            .execute_batch(
                "DROP INDEX idx_entries_plaintext; \
                 CREATE INDEX idx_entries_plaintext ON entries(1) WHERE id < 0; \
                 UPDATE entries SET raw_text = 'PLANTED';",
            )
            .unwrap();
        assert!(has_unencrypted_rows(&store.conn).unwrap());
        ensure_plaintext_indexes(&mut store.conn).unwrap();
        assert!(plaintext_indexes_are_current(&store.conn).unwrap());
        assert!(has_unencrypted_rows(&store.conn).unwrap());
    }
}
