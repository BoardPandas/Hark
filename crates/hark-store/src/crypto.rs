//! Application-layer AES-256-GCM encryption for `hark.db` content columns.
//!
//! Every transcript, title, note, invocation trigger, and speaker display name
//! is encrypted with a per-value HKDF-SHA512 derived 256-bit AES-256-GCM key
//! bound via AAD to its exact table, column, and owning record.
//!
//! Opening a legacy plaintext database with [`ensure_encrypted`] atomically
//! drops plaintext FTS5 shadow tables, clears frozen legacy `meeting_speakers`,
//! encrypts every existing row, writes a `key_verify` sentinel into
//! `store_meta`, and runs `VACUUM` + `wal_checkpoint(TRUNCATE)` so zero
//! plaintext residue remains in freelist pages or the WAL.

use crate::StoreError;
use hark_crypto::aead::{KeyRing, ENVELOPE_PREFIX};
use rusqlite::{params, Connection, OptionalExtension};

pub(crate) const AAD_META_VERIFY: &[u8] = b"hark-store:v1:meta.key_verify";
pub(crate) const AAD_ENTRIES_RAW: &[u8] = b"hark-store:v1:entries.raw_text";
pub(crate) const AAD_ENTRIES_FINAL: &[u8] = b"hark-store:v1:entries.final_text";
pub(crate) const AAD_ENTRIES_INVOCATION: &[u8] = b"hark-store:v1:entries.invocation";

const META_ENCRYPTION_VERSION: &str = "encryption_version";
const META_KEY_ID: &str = "key_id";
const META_KEY_VERIFY: &str = "key_verify";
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

/// Optional field cipher held by `Store`. Production connections always hold
/// `Some(KeyRing)`; legacy unit tests using `Store::open` / `open_in_memory`
/// may hold `None`.
#[derive(Clone, Default)]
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

/// Reject an unkeyed `Store::open` on a database that has already been
/// encrypted at rest.
pub(crate) fn ensure_unencrypted_open_allowed(conn: &Connection) -> Result<(), StoreError> {
    let ver: Option<String> = conn
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![META_ENCRYPTION_VERSION],
            |r| r.get(0),
        )
        .optional()?;
    if ver.is_some() {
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
    let ver: Option<String> = conn
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![META_ENCRYPTION_VERSION],
            |r| r.get(0),
        )
        .optional()?;

    match ver.as_deref() {
        Some(ENCRYPTION_VERSION_V1) => {
            let sentinel: Option<String> = conn
                .query_row(
                    "SELECT value FROM store_meta WHERE key = ?1",
                    params![META_KEY_VERIFY],
                    |r| r.get(0),
                )
                .optional()?;
            let sentinel = sentinel.ok_or_else(|| {
                StoreError::Crypto(hark_crypto::CryptoError::InvalidFormat(
                    "missing store key verification sentinel",
                ))
            })?;
            let (plain, used_legacy) = ring.decrypt_str(&sentinel, AAD_META_VERIFY)?;
            if plain != KEY_CHECK_SENTINEL {
                return Err(StoreError::Crypto(hark_crypto::CryptoError::Decrypt));
            }
            let healed = encrypt_unencrypted_rows(conn, ring)?;
            if used_legacy {
                rotate_all_rows(conn, ring)?;
            }
            if (healed || used_legacy) && file_backed {
                purge_freelist(conn)?;
            }
            Ok(())
        }
        Some(_) => Err(StoreError::Crypto(hark_crypto::CryptoError::InvalidFormat(
            "unsupported database encryption version",
        ))),
        None => {
            migrate_plaintext_to_encrypted(conn, ring)?;
            if file_backed {
                purge_freelist(conn)?;
            }
            Ok(())
        }
    }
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

    write_meta(&tx, ring)?;
    tx.commit()?;
    Ok(())
}

/// Fast read-only check for any plaintext cells (missing the `hark:enc:v1:`
/// envelope prefix) or legacy plaintext shadow tables left behind when a
/// pre-encryption build (`<= 0.72`) opened an already-migrated database.
fn has_unencrypted_rows(conn: &Connection) -> Result<bool, StoreError> {
    let prefix = ENVELOPE_PREFIX;
    let prefix_len = prefix.chars().count() as i64;
    let prefixed_checks = [
        "SELECT EXISTS(SELECT 1 FROM entries \
         WHERE substr(raw_text, 1, ?1) != ?2 \
            OR substr(final_text, 1, ?1) != ?2 \
            OR (invocation IS NOT NULL AND substr(invocation, 1, ?1) != ?2))",
        "SELECT EXISTS(SELECT 1 FROM meetings \
         WHERE (title IS NOT NULL AND substr(title, 1, ?1) != ?2) \
            OR (notes_json IS NOT NULL AND substr(notes_json, 1, ?1) != ?2))",
        "SELECT EXISTS(SELECT 1 FROM meeting_segments \
         WHERE substr(text, 1, ?1) != ?2)",
        "SELECT EXISTS(SELECT 1 FROM meeting_speaker_names \
         WHERE substr(display_name, 1, ?1) != ?2)",
    ];
    for sql in prefixed_checks {
        let found: i64 = conn.query_row(sql, params![prefix_len, prefix], |r| r.get(0))?;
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
/// never touched, so tampered or swapped ciphertexts still fail closed.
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

    write_meta(&tx, ring)?;
    tx.commit()?;
    Ok(())
}

fn write_meta(tx: &rusqlite::Transaction<'_>, ring: &KeyRing) -> Result<(), StoreError> {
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

fn purge_freelist(conn: &Connection) -> Result<(), StoreError> {
    conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
    Ok(())
}
