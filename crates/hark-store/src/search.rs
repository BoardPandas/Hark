//! Searches a caller can abandon part-way, for the app's search thread.
//!
//! Encryption at rest means a search decrypts every row, which takes seconds
//! on a large database. These run the same queries as [`Store::entries`],
//! [`Store::entry_count`] and [`Store::meetings`] with a `cancelled` check on
//! every row, and return [`StoreError::Cancelled`] when it fires. The `*_exist`
//! lookups let a page drop rows deleted since its results were read, without
//! searching again.

use crate::{Entry, MeetingSummary, Store, StoreError};
use rusqlite::params;

/// One page of a history search and its counts, all from one snapshot.
/// No `Debug`: carries transcript content.
pub struct EntrySearch {
    /// The newest matches, at most the requested limit.
    pub entries: Vec<Entry>,
    /// Rows matching the search.
    pub matching: u64,
    /// All stored rows.
    pub total: u64,
}

impl Store {
    /// The newest `limit` entries matching `query`, with the counts that go
    /// with them.
    pub fn search_entries(
        &self,
        query: &str,
        limit: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<EntrySearch, StoreError> {
        // Up to three statements: one read transaction keeps a write landing
        // between them from making the counts disagree with the rows.
        let snapshot = self.conn.unchecked_transaction()?;
        let entries = self.entries_until(Some(query), limit, 0, cancelled)?;
        // A page that came back short already holds every match, which saves
        // decrypting the whole table a second time. A full page may not.
        let matching = if (entries.len() as u64) < u64::from(limit) {
            entries.len() as u64
        } else {
            self.entry_count_until(Some(query), cancelled)?
        };
        let total = self.entry_count(None)?;
        snapshot.commit()?;
        Ok(EntrySearch {
            entries,
            matching,
            total,
        })
    }

    /// [`Store::meetings`] for a search that may be abandoned.
    pub fn search_meetings(
        &self,
        query: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<MeetingSummary>, StoreError> {
        self.meetings_until(Some(query), cancelled)
    }

    /// Whether this exact dictation is still stored. The timestamp is part of
    /// the question because SQLite may give a deleted row's id to a new one.
    pub fn entry_exists(&self, id: i64, ts_ms: i64) -> Result<bool, StoreError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT 1 FROM entries WHERE id = ?1 AND ts_ms = ?2")?;
        Ok(stmt.exists(params![id, ts_ms])?)
    }

    /// Whether this meeting is still stored.
    pub fn meeting_exists(&self, id: &str) -> Result<bool, StoreError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT 1 FROM meetings WHERE id = ?1")?;
        Ok(stmt.exists(params![id])?)
    }
}
