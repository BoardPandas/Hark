-- 009: metadata table tracking application-layer AES-256-GCM encryption at rest
-- (encryption format version, key id, and key-verification sentinel).
-- When opened with Store::open_encrypted, legacy plaintext rows are encrypted
-- atomically, plaintext FTS5 shadow tables and frozen legacy meeting_speakers
-- are removed, and SQLite VACUUM purges freed pages from disk.

CREATE TABLE store_meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
