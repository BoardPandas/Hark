//! A queued meeting edit is still unsaved. The single writer answers each
//! edit with the status of *all* outstanding edits, so the UI only needs
//! the newest receipt even after navigating to a different meeting.

use super::{meetings::MeetingCmd, DrainResult, StorageCmd, WriteError};
use std::cell::Cell;
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

type Failure = Option<&'static str>;

#[derive(Default)]
pub(super) struct Receipts {
    latest: Cell<Option<Receiver<Failure>>>,
    failure: Failure,
}

impl Receipts {
    pub fn track(&self, cmd: StorageCmd) -> StorageCmd {
        match cmd {
            StorageCmd::Meeting(cmd) if field(&cmd).is_some() => {
                let (reply, rx) = mpsc::channel();
                self.latest.set(Some(rx));
                StorageCmd::Edit { cmd, reply }
            }
            other => other,
        }
    }

    pub fn poll(&mut self) -> Option<&'static str> {
        if let Some(rx) = self.latest.get_mut() {
            self.failure = match rx.try_recv() {
                Ok(failure) => failure,
                Err(TryRecvError::Empty) => return Some("Waiting for meeting edits to save."),
                Err(TryRecvError::Disconnected) => Some(
                    "Could not confirm that meeting edits were saved. Check Meetings before restarting.",
                ),
            };
            self.latest.set(None);
        }
        self.failure
    }
}

#[derive(Eq, PartialEq, Hash)]
enum Field {
    Title,
    Speaker(String),
    Notes,
    Deleted,
}

fn field(cmd: &MeetingCmd) -> Option<(&str, Field)> {
    match cmd {
        MeetingCmd::Rename { id, .. } => Some((id, Field::Title)),
        MeetingCmd::SetSpeakerName { id, key, .. } => Some((id, Field::Speaker(key.clone()))),
        MeetingCmd::UpdateNotes { id, .. } => Some((id, Field::Notes)),
        MeetingCmd::Delete { id, .. } => Some((id, Field::Deleted)),
        _ => None,
    }
}

pub(super) struct Edit {
    key: (String, Field),
    reply: Option<Sender<Failure>>,
}

impl Edit {
    pub fn from_command(cmd: &StorageCmd) -> Option<Self> {
        let (cmd, reply) = match cmd {
            StorageCmd::Edit { cmd, reply } => (cmd, Some(reply.clone())),
            StorageCmd::Meeting(cmd) => (cmd, None),
            _ => return None,
        };
        let (id, field) = field(cmd)?;
        Some(Self {
            key: (id.to_owned(), field),
            reply,
        })
    }
}

#[derive(Default)]
pub(super) struct Writes {
    // Keep identifiers only. An unrelated successful write cannot confirm
    // a failed rename. A corrected edit or deletion can resolve it.
    failed: HashSet<(String, Field)>,
    drain_failed: bool,
}

impl Writes {
    pub fn observe(
        &mut self,
        edit: Option<Edit>,
        result: &Result<bool, WriteError>,
        draining: bool,
    ) {
        let Some(Edit { key, reply }) = edit else {
            self.drain_failed |= draining && result.is_err();
            return;
        };
        if key.1 == Field::Deleted {
            if matches!(result, Ok(true)) {
                self.failed.retain(|(id, _)| *id != key.0);
            }
        } else if result.is_ok() {
            // Rename returns Ok(false) if the row has already been deleted.
            self.failed.remove(&key);
        } else {
            self.failed.insert(key);
        }
        if let Some(reply) = reply {
            let _ = reply.send(self.failed.iter().next().map(|(_, field)| match field {
                Field::Title => {
                    "A meeting title was not saved. Edit it again in Meetings before restarting."
                }
                Field::Speaker(_) => {
                    "A speaker name was not saved. Edit it again in Meetings before restarting."
                }
                Field::Notes => {
                    "An action item was not saved. Update it again in Meetings before restarting."
                }
                Field::Deleted => unreachable!(),
            }));
        }
    }

    pub fn drain_result(self) -> DrainResult {
        if self.drain_failed || !self.failed.is_empty() {
            Err("Hark could not save all pending changes. Update cancelled.")
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::insights_tests::{encrypted_worker, start_meeting, wait_for_worker};

    fn rename() -> StorageCmd {
        StorageCmd::Meeting(MeetingCmd::Rename {
            id: "test-meeting".into(),
            title: "Edited title".into(),
        })
    }

    #[test]
    fn an_unconfirmed_rename_never_passes_the_final_drain_check() {
        let (dir, mut storage) = encrypted_worker(egui::Context::default());
        storage.send(start_meeting());
        wait_for_worker(&storage.sender());
        let fixture = rusqlite::Connection::open(dir.path().join("hark.db")).unwrap();
        fixture
            .execute_batch(
                "CREATE TRIGGER fail_rename BEFORE UPDATE OF title ON meetings
            BEGIN SELECT RAISE(ABORT, 'test rename failure'); END;",
            )
            .unwrap();
        storage.send(rename());
        let done = storage.take_drain_confirmation().unwrap();
        drop(storage);
        assert!(done.recv().unwrap().is_err());
    }

    #[test]
    fn pending_and_failed_renames_block_restart_until_that_edit_commits() {
        let (dir, mut storage) = encrypted_worker(egui::Context::default());
        storage.send(start_meeting());
        let (writer, queued) = storage.intercept_commands();
        wait_for_worker(&writer);
        let fixture = rusqlite::Connection::open(dir.path().join("hark.db")).unwrap();
        fixture
            .execute_batch(
                "CREATE TRIGGER fail_rename BEFORE UPDATE OF title ON meetings
            BEGIN SELECT RAISE(ABORT, 'test rename failure'); END;",
            )
            .unwrap();
        let flush = || {
            writer.send(queued.try_recv().unwrap()).unwrap();
            wait_for_worker(&writer);
        };
        storage.send(rename());
        assert!(storage.restart_blocker().unwrap().contains("Waiting"));
        flush();
        assert!(storage.restart_blocker().unwrap().contains("title"));
        storage.send(StorageCmd::Meeting(MeetingCmd::SetSpeakerName {
            id: "test-meeting".into(),
            key: "me".into(),
            name: "Speaker".into(),
        }));
        flush();
        assert!(storage.restart_blocker().unwrap().contains("title"));
        fixture.execute_batch("DROP TRIGGER fail_rename").unwrap();
        storage.send(rename());
        flush();
        assert!(storage.restart_blocker().is_none());
        let saved = storage.reader().meeting("test-meeting").unwrap().unwrap();
        assert_eq!(saved.summary.title.as_deref(), Some("Edited title"));
        let done = storage.take_drain_confirmation().unwrap();
        drop(storage);
        drop(writer);
        assert_eq!(done.recv().unwrap(), Ok(()));
    }
}
