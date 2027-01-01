-- 010: Spellbook terms proposed from dictation history, and how far that
-- history has been read.
--
-- `heard` and `term` are transcript content, encrypted like `entries`, so no
-- index can find a duplicate pair: `Store::save_suggestions` compares them
-- after decrypting. Rows are kept once answered. A dismissed pair must stay
-- known or the next check would propose it again.

CREATE TABLE spellbook_suggestions (
  id          INTEGER PRIMARY KEY,
  heard       TEXT NOT NULL,          -- what the provider wrote
  term        TEXT NOT NULL,          -- the spelling proposed for it
  seen_count  INTEGER NOT NULL,       -- dictated occurrences, across checks
  last_ts_ms  INTEGER NOT NULL,       -- when it was last proposed
  status      TEXT NOT NULL DEFAULT 'pending'
              CHECK (status IN ('pending', 'accepted', 'dismissed'))
);

-- One row, keyed on the fixed id 1 and absent until the first check.
CREATE TABLE suggestion_progress (
  id            INTEGER PRIMARY KEY CHECK (id = 1),
  through_ts_ms INTEGER NOT NULL,     -- newest dictation already read
  checked_ts_ms INTEGER NOT NULL      -- when that check finished
);
