//! Spellbook terms proposed from dictation history (migration 010).
//!
//! `heard` and `term` are words out of the user's transcripts: encrypted at
//! rest like `entries`, no `Debug` on the types that carry them, and gone with
//! "Clear history".

use crate::{crypto, Store, StoreError};
use rusqlite::{params, OptionalExtension};

/// Dictations to look through, newest first, and the time of the newest. No
/// `Debug`: transcript content.
pub struct UnreadDictations {
    pub texts: Vec<String>,
    pub through_ms: i64,
}

/// One proposed correction, before it is stored. No `Debug`.
pub struct NewSuggestion {
    pub heard: String,
    pub term: String,
    /// How often `heard` occurs in the dictations just read.
    pub seen: u32,
}

/// A stored proposal still waiting for an answer. No `Debug`.
#[derive(Clone)]
pub struct Suggestion {
    pub id: i64,
    pub heard: String,
    pub term: String,
    pub seen: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionStatus {
    /// Waiting, including one the user accepted and then undid.
    Pending,
    Accepted,
    Dismissed,
}

impl SuggestionStatus {
    fn as_sql(self) -> &'static str {
        match self {
            SuggestionStatus::Pending => "pending",
            SuggestionStatus::Accepted => "accepted",
            SuggestionStatus::Dismissed => "dismissed",
        }
    }
}

/// The dictations a check reads: spoken words only. An invocation's row holds
/// text the user wrote, so nothing in it was misheard.
const UNREAD: &str = "FROM entries WHERE invocation IS NULL AND ts_ms > \
     COALESCE((SELECT through_ts_ms FROM suggestion_progress WHERE id = 1), -1)";

impl Store {
    /// How many dictations no check has read yet.
    pub fn unread_dictations(&self) -> Result<u64, StoreError> {
        let n: i64 = self
            .conn
            .query_row(&format!("SELECT COUNT(*) {UNREAD}"), [], |r| r.get(0))?;
        Ok(n as u64)
    }

    /// The newest unread dictations as the provider wrote them, at most
    /// `max_entries` of them and about `max_chars` of text. Older unread ones
    /// beyond that are left out for good, because the next check starts after
    /// `through_ms`. `None` when there is nothing to read.
    pub fn read_dictations(
        &self,
        max_entries: u32,
        max_chars: usize,
    ) -> Result<Option<UnreadDictations>, StoreError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT ts_ms, raw_text {UNREAD} ORDER BY ts_ms DESC, id DESC LIMIT ?1"
        ))?;
        let mut rows = stmt.query([max_entries])?;
        let mut unread: Option<UnreadDictations> = None;
        let mut chars = 0;
        while let Some(row) = rows.next()? {
            let text = self
                .cipher
                .decrypt(&row.get::<_, String>(1)?, crypto::AAD_ENTRIES_RAW)?;
            chars += text.chars().count();
            let unread = match &mut unread {
                Some(_) if chars > max_chars => break,
                Some(unread) => unread,
                // Always the newest one, however long, so a check makes progress.
                None => unread.insert(UnreadDictations {
                    texts: Vec::new(),
                    through_ms: row.get(0)?,
                }),
            };
            unread.texts.push(text);
        }
        Ok(unread)
    }

    /// When the last check finished, or `None` before the first.
    pub fn suggestions_checked_at(&self) -> Result<Option<i64>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT checked_ts_ms FROM suggestion_progress WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Store what one check found and mark its dictations read, together. A
    /// pair already on file, in any case, only has its count raised: whatever
    /// the user answered stands.
    pub fn save_suggestions(
        &mut self,
        found: &[NewSuggestion],
        through_ms: i64,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        let key = |heard: &str, term: &str| (heard.to_lowercase(), term.to_lowercase());
        let mut known: Vec<(i64, (String, String))> = Vec::new();
        {
            let mut stmt = tx.prepare("SELECT id, heard, term FROM spellbook_suggestions")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let heard = self
                    .cipher
                    .decrypt(&row.get::<_, String>(1)?, crypto::AAD_SUGGESTIONS_HEARD)?;
                let term = self
                    .cipher
                    .decrypt(&row.get::<_, String>(2)?, crypto::AAD_SUGGESTIONS_TERM)?;
                known.push((row.get(0)?, key(&heard, &term)));
            }
        }
        for new in found {
            let pair = key(&new.heard, &new.term);
            if let Some((id, _)) = known.iter().find(|(_, known)| *known == pair) {
                tx.execute(
                    "UPDATE spellbook_suggestions \
                     SET seen_count = seen_count + ?2, last_ts_ms = ?3 WHERE id = ?1",
                    params![id, new.seen, now_ms],
                )?;
                continue;
            }
            tx.execute(
                "INSERT INTO spellbook_suggestions (heard, term, seen_count, last_ts_ms) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    self.cipher
                        .encrypt(&new.heard, crypto::AAD_SUGGESTIONS_HEARD)?,
                    self.cipher
                        .encrypt(&new.term, crypto::AAD_SUGGESTIONS_TERM)?,
                    new.seen,
                    now_ms
                ],
            )?;
            known.push((tx.last_insert_rowid(), pair));
        }
        tx.execute(
            "INSERT INTO suggestion_progress (id, through_ts_ms, checked_ts_ms) \
             VALUES (1, ?1, ?2) ON CONFLICT (id) DO UPDATE SET \
             through_ts_ms = MAX(through_ts_ms, excluded.through_ts_ms), \
             checked_ts_ms = excluded.checked_ts_ms",
            params![through_ms, now_ms],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Suggestions waiting for an answer, most often heard first.
    pub fn pending_suggestions(&self) -> Result<Vec<Suggestion>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, heard, term, seen_count FROM spellbook_suggestions \
             WHERE status = 'pending' ORDER BY seen_count DESC, last_ts_ms DESC, id",
        )?;
        let mut pending = stmt
            .query_map([], |r| {
                Ok(Suggestion {
                    id: r.get(0)?,
                    heard: r.get(1)?,
                    term: r.get(2)?,
                    seen: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for suggestion in &mut pending {
            suggestion.heard = self
                .cipher
                .decrypt(&suggestion.heard, crypto::AAD_SUGGESTIONS_HEARD)?;
            suggestion.term = self
                .cipher
                .decrypt(&suggestion.term, crypto::AAD_SUGGESTIONS_TERM)?;
        }
        Ok(pending)
    }

    /// Record the user's answer; `false` when the suggestion is gone.
    pub fn answer_suggestion(
        &mut self,
        id: i64,
        status: SuggestionStatus,
    ) -> Result<bool, StoreError> {
        let n = self.conn.execute(
            "UPDATE spellbook_suggestions SET status = ?2 WHERE id = ?1",
            params![id, status.as_sql()],
        )?;
        Ok(n > 0)
    }
}
