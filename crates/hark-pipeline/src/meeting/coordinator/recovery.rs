//! Startup recovery: repair what a crash left open in the meetings folder,
//! and finish again any meeting whose finishing was cut short.

use super::Coordinator;
use crate::meeting::finish::{self, FinishJob, FINISHING_MARKER};
use crate::meeting::pending;
use hark_meeting::{SessionState, Transcript};
use std::sync::{Arc, Mutex};

impl Coordinator {
    /// Startup: repair spools a crash left open, finish or undo an
    /// interrupted compression, then let the storage cap run.
    pub(super) fn recover(&self) {
        let key = self.audio_key.as_ref();
        let mut failed = std::collections::HashSet::new();
        match hark_audio::spool::recover_all_with_key(&self.meetings_dir, key) {
            Ok(results) => {
                for (path, outcome) in results {
                    match outcome {
                        Ok(hark_audio::spool::Recovery::Repaired { samples }) => {
                            log::info!(
                                "meeting spool repaired: {} ({samples} samples)",
                                path.display()
                            )
                        }
                        Ok(_) => {}
                        Err(e) => {
                            log::warn!("meeting spool {} not checked: {e}", path.display());
                            failed.insert(path.parent().unwrap().to_path_buf());
                        }
                    }
                }
            }
            Err(e) => log::warn!("meeting spool recovery skipped: {e}"),
        }
        if let Ok(entries) = std::fs::read_dir(&self.meetings_dir) {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let dir = entry.path();
                let name = entry.file_name();
                let id = name.to_string_lossy();
                if failed.contains(&dir) {
                    self.protect_unrecovered(&id);
                    continue;
                }
                match hark_audio::recover_meeting_dir_with_key(&dir, key) {
                    Ok(hark_audio::RecoverAction::None) => {}
                    Ok(action) => log::info!(
                        "meeting archive recovery in {}: {}",
                        dir.display(),
                        recover_label(&action)
                    ),
                    Err(e) => {
                        log::warn!("meeting archive recovery failed in {}: {e}", dir.display());
                        self.protect_unrecovered(&id);
                        continue;
                    }
                }
                if let Some(audio_key) = key {
                    match hark_audio::migrate_meeting_dir(&dir, audio_key) {
                        Ok(0) => {}
                        Ok(n) => {
                            log::info!("meeting {id}: encrypted {n} legacy audio file(s) at rest")
                        }
                        Err(e) => {
                            log::warn!("meeting {id}: legacy audio encryption failed ({e})");
                            self.protect_unrecovered(&id);
                            continue;
                        }
                    }
                }
                self.refinish(&dir, &id);
                if dir.join(pending::MARKER).exists() {
                    self.retries.resume(&id);
                }
            }
        }
        finish::enforce_audio_cap(&self.protected, &self.events, None);
    }

    // Only another recovery pass can decide which copy is complete. Leave
    // both markers in place and keep automatic eviction away from this ID.
    fn protect_unrecovered(&self, id: &str) {
        if let Ok(mut ids) = self.protected.lock() {
            ids.push(id.to_owned());
        }
    }

    /// Finish again a meeting whose finishing was cut short (its folder still
    /// has the marker). The live transcript is not available here, so notes
    /// are written only when the final pass produces a transcript; the
    /// recording, the archive and the storage cap are handled either way.
    fn refinish(&self, dir: &std::path::Path, id: &str) {
        if !dir.join(FINISHING_MARKER).exists() {
            return;
        }
        log::info!("meeting {id}: finishing was interrupted; finishing it now");
        if let Ok(mut p) = self.protected.lock() {
            p.push(id.to_owned());
        }
        finish::spawn(FinishJob {
            recorded: super::super::recorder::Recorded {
                // The archive may already have replaced the spools: the
                // finisher recorded the length in the marker for that case.
                me_samples: super::super::recorder::spool_samples(
                    &dir.join(hark_audio::spool::ME_FILE),
                    self.audio_key.as_ref(),
                )
                .max(finish::marked_samples(dir)),
                them_samples: super::super::recorder::spool_samples(
                    &dir.join(hark_audio::spool::THEM_FILE),
                    self.audio_key.as_ref(),
                ),
                id: id.to_owned(),
                dir: dir.to_path_buf(),
            },
            live: None,
            transcript: Arc::new(Mutex::new(Transcript::new())),
            settings: Box::new(self.settings.clone()),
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
