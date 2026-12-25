//! The cap must keep a scheduled recording even between attempts. Unlike
//! an active job, a waiting schedule still allows a manual re-run.

use super::MeetingEvent;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc::Sender, Arc, Mutex, Weak};

#[derive(Default)]
struct Recordings {
    busy: BTreeSet<String>,
    waiting: BTreeSet<String>,
}

impl Recordings {
    fn ids(&self) -> Vec<String> {
        self.busy.union(&self.waiting).cloned().collect()
    }
}

#[derive(Default, Clone)]
pub(super) struct Protection(Arc<Mutex<Recordings>>);

/// An exclusive claim from the storage worker. No mutex is held during I/O.
#[must_use]
pub struct AudioEviction {
    protected: Protection,
    id: String,
}

impl Drop for AudioEviction {
    fn drop(&mut self) {
        self.protected.release(&self.id);
    }
}

/// Hold through the last marker check and deletion. This also covers cap
/// requests queued before the user started a manual re-run.
pub fn try_claim_audio_eviction(dir: &Path, id: &str) -> Option<AudioEviction> {
    let protected = Protection::for_root(dir);
    let mut recordings = protected.0.lock().ok()?;
    if recordings.waiting.contains(id) || !recordings.busy.insert(id.into()) {
        return None;
    }
    drop(recordings);
    Some(AudioEviction {
        protected,
        id: id.into(),
    })
}

impl Protection {
    /// Storage starts independently of Meetings. Rendezvous by data directory
    /// without keeping a coordinator or any of its workers alive.
    pub fn for_root(dir: &Path) -> Self {
        static ROOTS: Mutex<BTreeMap<PathBuf, Weak<Mutex<Recordings>>>> =
            Mutex::new(BTreeMap::new());
        let mut roots = ROOTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(recordings) = roots.get(dir).and_then(Weak::upgrade) {
            return Self(recordings);
        }
        roots.retain(|_, entry| entry.strong_count() > 0);
        let new = Self::default();
        roots.insert(dir.into(), Arc::downgrade(&new.0));
        new
    }

    pub fn ids(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).ids()
    }

    /// Claim the exclusive capture or processing slot. A second uploader
    /// must wait even if it already saw a marker on disk.
    pub fn begin(&self, id: &str) -> bool {
        self.0.lock().is_ok_and(|mut r| r.busy.insert(id.into()))
    }

    pub fn wait(&self, id: &str) {
        if let Ok(mut r) = self.0.lock() {
            r.waiting.insert(id.into());
        }
    }

    pub fn is_waiting(&self, id: &str) -> bool {
        self.0.lock().is_ok_and(|r| r.waiting.contains(id))
    }

    pub fn unschedule(&self, id: &str) -> bool {
        self.0.lock().is_ok_and(|mut r| r.waiting.remove(id))
    }

    pub fn release(&self, id: &str) {
        if let Ok(mut r) = self.0.lock() {
            r.busy.remove(id);
        }
    }

    pub fn enforce_cap(&self, events: &Sender<MeetingEvent>) {
        let Ok(r) = self.0.lock() else {
            log::warn!("meetings: cannot read protected recordings, skipping audio cap");
            return;
        };
        let _ = events.send(MeetingEvent::EnforceAudioCap { protected: r.ids() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_claims_exclude_one_another_before_a_coordinator_exists() {
        let dir = tempfile::tempdir().unwrap();
        let claim = try_claim_audio_eviction(dir.path(), "m").unwrap();
        assert!(try_claim_audio_eviction(dir.path(), "m").is_none());
        assert!(try_claim_audio_eviction(dir.path(), "other").is_some());
        drop(claim);
        assert!(try_claim_audio_eviction(dir.path(), "m").is_some());
    }

    #[test]
    fn stale_eviction_and_a_manual_rerun_cannot_both_claim_audio() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let protection = Protection::for_root(root);
        assert!(protection.ids().is_empty());
        assert!(protection.begin("m"));
        assert!(try_claim_audio_eviction(root, "m").is_none());
        protection.release("m");
        let claim = try_claim_audio_eviction(root, "m").unwrap();
        assert!(!protection.begin("m"));
        drop(claim);
        protection.wait("m");
        assert!(try_claim_audio_eviction(root, "m").is_none());
        assert!(protection.begin("m"));
    }

    #[test]
    fn a_poisoned_protection_list_prevents_eviction() {
        let protected = Protection::default();
        assert!(protected.begin("uploading"));
        let _ = std::panic::catch_unwind(|| {
            let _guard = protected.0.lock().unwrap();
            panic!("simulate a failed worker holding the protection list");
        });
        assert!(protected.0.is_poisoned());
        let (events, rx) = std::sync::mpsc::channel();
        protected.enforce_cap(&events);
        protected.release("completed");
        protected.enforce_cap(&events);
        assert!(rx.try_recv().is_err());
        assert_eq!(protected.ids(), ["uploading"]);
    }
}
