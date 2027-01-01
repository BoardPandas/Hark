//! Spellbook suggestion commands, run on the storage worker like every other
//! write.

use hark_store::{NewSuggestion, Store, StoreError, SuggestionStatus, UnreadDictations};
use std::sync::mpsc::Sender;

/// How much one check reads: enough to cover a busy day, small enough for one
/// quick request.
pub const MAX_DICTATIONS: u32 = 200;
const MAX_CHARS: usize = 24_000;

pub type Unread = Result<Option<UnreadDictations>, StoreError>;

pub enum SuggestionCmd {
    /// Hand the dictations no check has read yet to the check that asked.
    Read {
        reply: Sender<Unread>,
    },
    /// Store what a check found and mark its dictations read.
    Save {
        found: Vec<NewSuggestion>,
        through_ms: i64,
    },
    Answer {
        id: i64,
        status: SuggestionStatus,
    },
}

/// `Ok(true)` when the database changed.
pub(super) fn apply(
    store: &mut Store,
    cmd: SuggestionCmd,
    now_ms: i64,
) -> Result<bool, StoreError> {
    match cmd {
        SuggestionCmd::Read { reply } => {
            // The check reports a failure; it is not a failed write.
            let _ = reply.send(store.read_dictations(MAX_DICTATIONS, MAX_CHARS));
            Ok(false)
        }
        SuggestionCmd::Save { found, through_ms } => {
            store.save_suggestions(&found, through_ms, now_ms)?;
            Ok(true)
        }
        SuggestionCmd::Answer { id, status } => store.answer_suggestion(id, status),
    }
}
