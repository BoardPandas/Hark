//! Startup recovery: repair what a crash left open in the meetings folder,
//! and finish again any meeting whose finishing was cut short.

use super::Coordinator;
use crate::meeting::finish::{self, FinishJob, FINISHING_MARKER};
use crate::meeting::recorder::Recorded;
use crate::meeting::{pending, MeetingEvent, TranscriptStatus};
use hark_meeting::{SessionState, Transcript};
use std::sync::{Arc, Mutex};

impl Coordinator {
    /// Startup: repair spools a crash left open, finish or undo an
    /// interrupted compression, then let the storage cap run.
    pub(super) fn recover(&mut self) {
        let entries = match std::fs::read_dir(&self.meetings_dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                log::warn!("meeting recovery skipped ({e})");
                return;
            }
        };
        // Reserve every folder before starting a single finisher. A quick
        // one can otherwise request a cap check before we see a later retry.
        let mut meetings = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                log::warn!("meeting recovery could not enumerate a folder");
                continue;
            };
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                let id = entry.file_name().to_string_lossy().into_owned();
                if self.protected.begin(&id) {
                    meetings.push((id, entry.path()));
                }
            }
        }
        for (id, dir) in meetings {
            if let Err(e) = self.recover_one(&dir, &id) {
                // Only another recovery pass can decide which copy is
                // complete. Leave both markers and the protection in place.
                log::warn!("meeting {id}: recovery incomplete ({e})");
            }
        }
        self.protected.enforce_cap(&self.events);
    }

    fn recover_one(&mut self, dir: &std::path::Path, id: &str) -> std::io::Result<()> {
        let key = self.audio_key.as_ref();
        let mut recorded = Recorded::recover(dir, key)?;
        let action =
            hark_audio::recover_meeting_dir_with_key(dir, key).map_err(std::io::Error::other)?;
        if action != hark_audio::RecoverAction::None {
            log::info!("meeting {id}: archive recovery: {}", recover_label(&action));
        }
        if let Some(audio_key) = key {
            let n =
                hark_audio::migrate_meeting_dir(dir, audio_key).map_err(std::io::Error::other)?;
            if n > 0 {
                log::info!("meeting {id}: encrypted {n} legacy audio file(s) at rest");
            }
        }
        let finishing = dir.join(FINISHING_MARKER).try_exists()?;
        if let Some(schedule) = pending::read(dir)? {
            // A crash between writing the schedule and removing .finishing
            // has already completed the first pass. Resume only the retry.
            self.protected.wait(id);
            let _ = self.events.send(MeetingEvent::TranscriptStatus {
                id: id.into(),
                status: Some(TranscriptStatus::Pending {
                    retry_at_ms: Some(schedule.startup_time(pending::unix_now_ms())),
                }),
            });
            if finishing {
                finish::report_finished(id, dir, &self.events);
                finish::clear_marker(id, dir);
            }
            self.protected.release(id);
            self.retries.resume(id);
            return Ok(());
        }
        if !finishing {
            if dir
                .join(crate::meeting::rerun::UNSAVED_MARKER)
                .try_exists()?
            {
                self.protected.wait(id);
            }
            self.protected.release(id);
            return Ok(());
        }
        log::info!("meeting {id}: finishing was interrupted; finishing it now");
        // The archive may already have replaced the spools.
        recorded.me_samples = recorded.me_samples.max(finish::marked_samples(dir));
        self.refinish(id, recorded);
        Ok(())
    }

    pub(super) fn refinish(&mut self, id: &str, recorded: Recorded) {
        let settings = self.current.get();
        if !settings.meeting.enabled {
            self.deferred.push((id.into(), recorded));
            return;
        }
        finish::spawn(FinishJob {
            id: id.into(),
            dir: self.meetings_dir.join(id),
            recorded: Some(recorded),
            live: None,
            transcript: Arc::new(Mutex::new(Transcript::new())),
            settings: Box::new((*settings).clone()),
            events: self.events.clone(),
            protected: self.protected.clone(),
            session: SessionState::Finalizing,
            retries: self.retries.queue(),
            audio_key: self.audio_key.clone(),
        });
    }
}

fn recover_label(action: &hark_audio::RecoverAction) -> &'static str {
    match action {
        hark_audio::RecoverAction::None => "nothing to do",
        hark_audio::RecoverAction::RemovedPartial => "removed a partial archive",
        hark_audio::RecoverAction::FinishedCompression => "finished an interrupted compression",
        hark_audio::RecoverAction::DiscardedBadArchive => "discarded a bad archive, kept the WAVs",
    }
}
