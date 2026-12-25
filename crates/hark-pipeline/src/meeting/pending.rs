//! A final pass that could not reach Deepgram is kept and retried later.
//!
//! The schedule lives in a marker file in the meeting's folder, the same
//! survive-a-restart idea as the finishing marker: nothing about a meeting
//! may depend on the app staying open. The database's
//! `transcript_status` mirrors it for the UI; the marker is what drives the
//! retries, so the coordinator never needs the database.
//!
//! One scheduler thread per coordinator sleeps until the next retry is due.
//! A retry takes the meeting's `protected` slot like any other final pass,
//! so it never runs alongside the finisher or a re-run the user started.

use super::coordinator::CurrentSettings;
use super::protection::Protection;
use super::status::{Failure, TranscriptStatus};
use super::MeetingEvent;
use hark_config::{FinalPass, Settings};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

/// In a meeting's folder while a retry is scheduled.
pub(super) const MARKER: &str = ".transcript-pending";
/// The waits before each retry: 1, 5, 15 and 60 minutes, then daily. Six
/// retries in all; after the last one fails, Hark stops trying.
const BACKOFF_MS: [i64; 6] = [
    60_000,
    5 * 60_000,
    15 * 60_000,
    60 * 60_000,
    24 * 60 * 60_000,
    24 * 60 * 60_000,
];
/// The scheduler re-reads the wall clock at least this often, so a laptop
/// that slept through a retry time catches up soon after it wakes.
const RECHECK: Duration = Duration::from_secs(60);
/// A retry that finds its meeting busy waits this long.
const BUSY_WAIT_MS: i64 = 60_000;
/// A retry found at startup runs this soon, whatever its schedule said:
/// the relaunch may well be on a working connection.
const STARTUP_DELAY_MS: i64 = 30_000;

/// The schedule persisted in [`MARKER`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pending {
    /// Retries already made (the first final pass is not one).
    pub retries: u32,
    /// Unix ms the next retry is due.
    pub next_ms: i64,
    /// The recording's length, for clamping the provider's timestamps.
    pub audio_ms: u64,
    /// The finisher made no notes (it had no transcript to make them from),
    /// so a successful retry should.
    pub needs_notes: bool,
}

impl Pending {
    /// The schedule after the first final pass failed at `now_ms`.
    pub fn first(now_ms: i64, audio_ms: u64, needs_notes: bool) -> Self {
        Pending {
            retries: 0,
            next_ms: now_ms + BACKOFF_MS[0],
            audio_ms,
            needs_notes,
        }
    }

    /// The schedule after a retry failed at `now_ms`, or `None` when that was
    /// the last one.
    pub fn after_failed_retry(self, now_ms: i64) -> Option<Self> {
        let retries = self.retries + 1;
        BACKOFF_MS.get(retries as usize).map(|wait| Pending {
            retries,
            next_ms: now_ms + wait,
            ..self
        })
    }

    pub fn status(self) -> TranscriptStatus {
        TranscriptStatus::Pending {
            retry_at_ms: Some(self.next_ms),
        }
    }

    pub fn startup_time(self, now_ms: i64) -> i64 {
        self.next_ms.min(now_ms + STARTUP_DELAY_MS)
    }

    fn to_text(self) -> String {
        format!(
            "retries={}\nnext_ms={}\naudio_ms={}\nneeds_notes={}\n",
            self.retries, self.next_ms, self.audio_ms, self.needs_notes as u8
        )
    }

    fn parse(text: &str) -> Option<Self> {
        let field = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
                .map(str::trim)
        };
        let retries = field("retries")?.parse::<u32>().ok()?;
        if retries as usize >= BACKOFF_MS.len() {
            return None;
        }
        Some(Pending {
            retries,
            next_ms: field("next_ms")?.parse().ok()?,
            audio_ms: field("audio_ms")?.parse().ok()?,
            needs_notes: match field("needs_notes")? {
                "1" => true,
                "0" => false,
                _ => return None,
            },
        })
    }
}

/// The meeting's schedule, if it has one. A damaged marker is treated as a
/// first failure due now, never silently dropped.
pub(super) fn read(dir: &Path) -> std::io::Result<Option<Pending>> {
    let bytes = match std::fs::read(dir.join(MARKER)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let parsed = std::str::from_utf8(&bytes).ok().and_then(Pending::parse);
    Ok(Some(parsed.unwrap_or(Pending {
        retries: 0,
        next_ms: 0,
        audio_ms: 0,
        needs_notes: false,
    })))
}

/// Write via a temporary file and a rename, so a crash mid-write cannot
/// leave a half-written schedule.
pub(super) fn write(dir: &Path, pending: Pending) -> std::io::Result<()> {
    let tmp = dir.join(format!("{MARKER}.tmp"));
    std::fs::write(&tmp, pending.to_text())?;
    std::fs::rename(&tmp, dir.join(MARKER))
}

pub(super) fn remove(dir: &Path) {
    match std::fs::remove_file(dir.join(MARKER)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!(
            "pending-transcript marker not removed in {} ({e})",
            dir.display()
        ),
    }
}

enum Msg {
    /// Look at this meeting's marker and (re)schedule it.
    Check {
        id: String,
        startup: bool,
    },
    SettingsChanged,
    Shutdown,
}

/// The coordinator's handle on its scheduler.
pub(super) struct Retries {
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
}

/// What a finisher holds to hand a meeting to the scheduler.
#[derive(Clone)]
pub(super) struct Queue(Sender<Msg>);

impl Queue {
    /// Transfer cap protection before the finisher releases its busy slot.
    /// A stopped scheduler leaves a durable schedule for the next launch.
    pub fn schedule(
        &self,
        id: &str,
        dir: &Path,
        pending: Pending,
        protected: &Protection,
    ) -> std::io::Result<bool> {
        write(dir, pending)?;
        protected.wait(id);
        Ok(self
            .0
            .send(Msg::Check {
                id: id.to_string(),
                startup: false,
            })
            .is_ok())
    }
}

impl Retries {
    /// Start the scheduler. It waits for work and does nothing until a
    /// meeting is scheduled.
    pub fn spawn(
        root: PathBuf,
        settings: CurrentSettings,
        events: Sender<MeetingEvent>,
        protected: Protection,
        audio_key: Option<hark_crypto::AudioKey>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let scheduler = Scheduler {
            root,
            settings,
            events,
            protected,
            audio_key,
            stop: stop.clone(),
            due: BTreeMap::new(),
        };
        if let Err(e) = std::thread::Builder::new()
            .name("hark-meeting-retry".to_string())
            .spawn(move || scheduler.run(rx))
        {
            // The markers stay on disk; the next start tries again.
            log::error!("cannot start the meeting retry scheduler: {e}");
        }
        Retries { tx, stop }
    }

    /// A handle with no thread behind it, for tests that never retry.
    #[cfg(test)]
    pub fn disabled() -> Self {
        let (tx, _) = mpsc::channel();
        Retries {
            tx,
            stop: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn queue(&self) -> Queue {
        Queue(self.tx.clone())
    }

    /// A meeting found with a marker at startup.
    pub fn resume(&self, id: &str) {
        let _ = self.tx.send(Msg::Check {
            id: id.to_string(),
            startup: true,
        });
    }

    pub fn settings_changed(&self) {
        let _ = self.tx.send(Msg::SettingsChanged);
    }

    /// Stop scheduling. A retry already uploading finishes on its own (the
    /// finisher does the same); the markers keep everything else.
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.tx.send(Msg::Shutdown);
    }
}

struct Scheduler {
    root: PathBuf,
    settings: CurrentSettings,
    events: Sender<MeetingEvent>,
    protected: Protection,
    audio_key: Option<hark_crypto::AudioKey>,
    stop: Arc<AtomicBool>,
    /// Meeting id -> unix ms its next retry is due.
    due: BTreeMap<String, i64>,
}

impl Scheduler {
    fn next_due(&self) -> Option<(&String, &i64)> {
        if !self.settings.get().meeting.enabled {
            return None;
        }
        self.due.iter().min_by_key(|(_, at)| **at)
    }

    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            // Process at most one due item before checking the inbox again.
            // Settings saved during a long upload govern the very next one.
            let next = self.next_due();
            let msg = match next {
                Some((_, at)) => {
                    let wait = at
                        .saturating_sub(unix_now_ms())
                        .clamp(0, RECHECK.as_millis() as i64);
                    rx.recv_timeout(Duration::from_millis(wait as u64))
                }
                // Keep schedules and protection while Meetings is disabled,
                // without spinning on a past deadline.
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match msg {
                Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Msg::SettingsChanged) => continue,
                Ok(Msg::Check { id, startup }) => self.check(&id, startup),
                Err(RecvTimeoutError::Timeout) => {
                    if self.stop.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some((id, at)) = next {
                        if *at <= unix_now_ms() {
                            self.attempt(&id.clone());
                        }
                    }
                }
            }
        }
    }

    fn check(&mut self, id: &str, startup: bool) {
        let now = unix_now_ms();
        let at = match read(&self.root.join(id)) {
            Ok(Some(p)) if startup => p.startup_time(now),
            Ok(Some(p)) => p.next_ms,
            // A manual re-run may have completed since the message was sent.
            Ok(None) if !self.protected.is_waiting(id) => {
                self.due.remove(id);
                return;
            }
            // Resolve unexpected disappearance while holding the slot.
            Ok(None) => now,
            Err(e) => {
                log::warn!("meeting {id}: retry marker temporarily unreadable ({e})");
                now + BUSY_WAIT_MS
            }
        };
        self.due.insert(id.to_string(), at);
    }

    fn attempt(&mut self, id: &str) {
        // Includes changes made while recovery or another retry was busy,
        // even before the coordinator has forwarded its wake-up message.
        let settings = self.settings.get();
        if !settings.meeting.enabled {
            return;
        }
        if !self.protected.begin(id) {
            self.due
                .insert(id.to_string(), unix_now_ms() + BUSY_WAIT_MS);
            return;
        }
        let dir = self.root.join(id);
        self.due.remove(id);
        // Read only after claiming the slot. A successful re-run may have
        // canceled the upload since we last looked at the marker.
        match read(&dir) {
            Ok(None) => {
                if self.protected.unschedule(id) {
                    self.status(id, Some(TranscriptStatus::Failed(Failure::Schedule)));
                    self.notice(id, Failure::Schedule.message().into());
                }
            }
            Err(e) => {
                log::warn!("meeting {id}: retry marker temporarily unreadable ({e})");
                self.postpone(id, unix_now_ms() + BUSY_WAIT_MS);
            }
            Ok(Some(_)) if settings.meeting.final_pass != FinalPass::Deepgram => {
                log::info!("meeting {id}: final pass turned off; retries dropped");
                remove(&dir);
                self.status(id, None);
            }
            Ok(Some(pending)) => self.retry(id, &dir, pending, &settings),
        }
        // A failed rewrite or removal can leave a durable marker for the
        // next launch. Keep its recording even at a zero-byte cap.
        if !self.due.contains_key(id) && matches!(dir.join(MARKER).try_exists(), Ok(false)) {
            self.protected.unschedule(id);
        }
        self.protected.release(id);
        self.protected.enforce_cap(&self.events);
    }

    fn postpone(&mut self, id: &str, at: i64) {
        self.due.insert(id.into(), at);
        self.status(
            id,
            Some(TranscriptStatus::Pending {
                retry_at_ms: Some(at),
            }),
        );
    }

    fn retry(&mut self, id: &str, dir: &Path, pending: Pending, settings: &Settings) {
        log::info!(
            "meeting {id}: final pass retry {} of {}",
            pending.retries + 1,
            BACKOFF_MS.len()
        );
        let result = super::rerun::deepgram_pass(
            &self.root,
            id,
            pending.audio_ms,
            settings,
            self.audio_key.as_ref(),
        );
        self.retry_result(id, dir, pending, settings, result);
    }

    fn retry_result(
        &mut self,
        id: &str,
        dir: &Path,
        pending: Pending,
        settings: &Settings,
        result: Result<Vec<super::LiveSegment>, Failure>,
    ) {
        match result {
            Ok(segments) => {
                let lines = super::finish::NotesInput::of(&segments);
                let speakers = super::speakers::lines_of(&segments);
                if let Err(reason) = super::finish::save_refined(&self.events, id, segments, false)
                {
                    // A provider response is not a committed transcript. The
                    // original schedule and cap protection survive restart.
                    self.status(id, Some(TranscriptStatus::Failed(Failure::Save)));
                    self.notice(
                        id,
                        format!("{reason} Restart Hark to retry the saved recording."),
                    );
                    return;
                }
                super::speakers::name_speakers(settings, id, &speakers, &self.events);
                if pending.needs_notes && settings.meeting.summary {
                    super::finish::send_notes(settings, id, &lines, &self.events);
                }
                remove(dir);
                self.status(id, None);
                self.notice(id, "The transcript for this meeting is ready.".to_string());
            }
            Err(failure) => self.retry_failed(id, dir, pending, failure),
        }
    }

    fn retry_failed(&mut self, id: &str, dir: &Path, pending: Pending, failure: Failure) {
        if failure.keeps_schedule() {
            if let Some(next) = pending.after_failed_retry(unix_now_ms()) {
                match write(dir, next) {
                    Ok(()) => {
                        self.postpone(id, next.next_ms);
                        if failure == Failure::Keychain {
                            self.notice(id, format!("{} Hark will try again.", failure.message()));
                        }
                        return;
                    }
                    Err(e) => {
                        log::warn!("meeting {id}: retry not rescheduled ({e})");
                        // The previous marker is still valid. Stop this run
                        // instead of spending the same retry in a loop.
                        self.status(id, Some(TranscriptStatus::Failed(Failure::Schedule)));
                        self.notice(id, "Hark could not save the new retry time. Restart Hark to resume the previous schedule.".into());
                        return;
                    }
                }
            }
            log::info!("meeting {id}: final pass retries exhausted");
        }
        remove(dir);
        self.status(id, Some(TranscriptStatus::Failed(failure)));
        self.notice(
            id,
            if failure.keeps_schedule() {
                format!("{} Automatic retries have ended.", failure.message())
            } else {
                failure.message().to_string()
            },
        );
    }

    fn status(&self, id: &str, status: Option<TranscriptStatus>) {
        let _ = self.events.send(MeetingEvent::TranscriptStatus {
            id: id.to_string(),
            status,
        });
    }

    fn notice(&self, id: &str, text: String) {
        let _ = self.events.send(MeetingEvent::Notice {
            id: Some(id.to_string()),
            text,
        });
    }
}

pub(super) fn unix_now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    #[test]
    fn the_backoff_is_1_5_15_60_minutes_then_daily_and_stops_after_six() {
        let mut p = Pending::first(0, 1_000, false);
        let mut waits = vec![p.next_ms];
        let mut now = p.next_ms;
        while let Some(next) = p.after_failed_retry(now) {
            waits.push(next.next_ms - now);
            now = next.next_ms;
            p = next;
        }
        assert_eq!(
            waits,
            [
                MIN,
                5 * MIN,
                15 * MIN,
                60 * MIN,
                24 * 60 * MIN,
                24 * 60 * MIN
            ]
        );
        assert_eq!(p.retries, 5, "the sixth retry is the last");
        assert_eq!(p.after_failed_retry(now), None);
    }

    #[test]
    fn the_schedule_round_trips_through_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()).unwrap(), None);
        let p = Pending {
            retries: 3,
            next_ms: 1_760_000_000_000,
            audio_ms: 2_434_000,
            needs_notes: true,
        };
        write(dir.path(), p).unwrap();
        assert_eq!(read(dir.path()).unwrap(), Some(p));
        assert!(!dir.path().join(format!("{MARKER}.tmp")).exists());
        remove(dir.path());
        assert_eq!(read(dir.path()).unwrap(), None);
        remove(dir.path());
    }

    #[test]
    fn a_damaged_marker_is_retried_now_rather_than_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(MARKER), "retries=x").unwrap();
        let p = read(dir.path()).unwrap().expect("still pending");
        assert_eq!((p.retries, p.next_ms), (0, 0));
    }

    #[test]
    fn a_retry_keeps_the_recording_facts() {
        let p = Pending::first(10, 5_000, true)
            .after_failed_retry(MIN)
            .unwrap();
        assert_eq!((p.audio_ms, p.needs_notes, p.retries), (5_000, true, 1));
        assert_eq!(
            p.status(),
            TranscriptStatus::Pending {
                retry_at_ms: Some(MIN + 5 * MIN)
            }
        );
    }

    fn scheduler(root: &Path) -> (Scheduler, Receiver<MeetingEvent>) {
        let (events, rx) = mpsc::channel();
        let scheduler = Scheduler {
            root: root.to_path_buf(),
            settings: CurrentSettings::default(),
            events,
            protected: Protection::default(),
            audio_key: None,
            stop: Arc::new(AtomicBool::new(false)),
            due: BTreeMap::new(),
        };
        (scheduler, rx)
    }

    #[test]
    fn finisher_hands_off_protection_even_if_the_scheduler_has_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let protected = Protection::default();
        assert!(protected.begin("m"));
        let first = Pending::first(0, 30_000, false);
        let queue = Retries::disabled().queue();
        assert!(!queue.schedule("m", dir.path(), first, &protected).unwrap());
        protected.release("m");
        let (tx, rx) = mpsc::channel();
        protected.enforce_cap(&tx);
        assert!(
            matches!(rx.try_recv(), Ok(MeetingEvent::EnforceAudioCap { protected }) if protected == ["m"])
        );
        assert_eq!(read(dir.path()).unwrap(), Some(first));
        assert!(protected.begin("m"));
    }

    #[test]
    fn damaged_schedule_reaches_the_audio_check_instead_of_reporting_missing_audio() {
        for bytes in [
            &b""[..],
            &b"retries=x"[..],
            &b"\xff"[..],
            &b"retries=4294967295\nnext_ms=-1\naudio_ms=0\nneeds_notes=0"[..],
        ] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join("m");
            let mut spool =
                hark_audio::spool::SpoolWriter::create(&dir.join(hark_audio::spool::THEM_FILE))
                    .unwrap();
            spool.append(&[0; 16_000]).unwrap();
            spool.close().unwrap();
            std::fs::write(dir.join(MARKER), bytes).unwrap();
            let (mut s, rx) = scheduler(root.path());
            let mut settings = Settings::default();
            settings.meeting.final_pass = FinalPass::Deepgram;
            s.settings.publish(Arc::new(settings));
            s.protected.wait("m");
            s.check("m", true);
            assert_eq!(s.due["m"], 0);
            s.attempt("m");
            assert!(matches!(
                rx.try_recv(),
                Ok(MeetingEvent::TranscriptStatus {
                    status: Some(TranscriptStatus::Failed(Failure::Silent)),
                    ..
                })
            ));
            assert!(s.protected.ids().is_empty());
            assert!(s.due.is_empty());
            assert_eq!(read(&dir).unwrap(), None);
        }
    }

    #[test]
    fn keychain_failure_advances_the_existing_schedule_without_losing_protection() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        let (mut s, rx) = scheduler(root.path());
        s.protected.wait("m");
        let mut p = Pending::first(0, 15_000, true);
        write(&dir, p).unwrap();
        s.retry_failed("m", &dir, p, Failure::Keychain);
        let saved = read(&dir).unwrap().unwrap();
        assert_eq!(saved.retries, 1);
        assert!(saved.needs_notes);
        assert_eq!(s.due["m"], saved.next_ms);
        assert_eq!(s.protected.ids(), ["m"]);
        assert!(matches!(rx.try_recv(), Ok(MeetingEvent::TranscriptStatus {
            status: Some(status), ..
        }) if status == saved.status()));
        assert!(
            matches!(rx.try_recv(), Ok(MeetingEvent::Notice { text, .. }) if text.contains("keychain"))
        );

        p.retries = 5;
        s.due.remove("m");
        s.retry_failed("m", &dir, p, Failure::Keychain);
        assert_eq!(read(&dir).unwrap(), None);
        assert!(s.due.is_empty());
        assert!(matches!(
            rx.try_recv(),
            Ok(MeetingEvent::TranscriptStatus {
                status: Some(TranscriptStatus::Failed(Failure::Keychain)),
                ..
            })
        ));
    }

    #[test]
    fn rejected_retry_commit_preserves_the_recording_schedule_and_skips_dependent_work() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        let p = Pending::first(0, 10_000, true);
        write(&dir, p).unwrap();
        let (mut scheduler, rx) = scheduler(root.path());
        scheduler.protected.wait("m");
        let worker = std::thread::spawn(move || {
            let mut settings = Settings::default();
            settings.meeting.your_name = "Fixture".into();
            settings.meeting.guess_speaker_names = false;
            settings.meeting.summary = false;
            let dir = scheduler.root.join("m");
            scheduler.retry_result("m", &dir, p, &settings, Ok(vec![]));
            scheduler
        });
        let MeetingEvent::Refined {
            saved,
            check_coverage,
            ..
        } = rx.recv().unwrap()
        else {
            panic!("expected storage request");
        };
        assert!(!check_coverage);
        assert_eq!(read(&dir).unwrap(), Some(p));
        saved.send(Err("write failed".into())).unwrap();
        let scheduler = worker.join().unwrap();
        assert_eq!(read(&dir).unwrap(), Some(p));
        assert_eq!(scheduler.protected.ids(), ["m"]);
        assert!(matches!(
            &rx.try_iter().collect::<Vec<_>>()[..],
            [
                MeetingEvent::TranscriptStatus {
                    status: Some(TranscriptStatus::Failed(Failure::Save)),
                    ..
                },
                MeetingEvent::Notice { .. },
            ]
        ));
    }

    #[test]
    fn a_failed_reschedule_preserves_the_previous_marker_for_restart() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        let (mut s, rx) = scheduler(root.path());
        let p = Pending::first(0, 15_000, true);
        write(&dir, p).unwrap();
        s.protected.wait("m");
        std::fs::create_dir(dir.join(format!("{MARKER}.tmp"))).unwrap();
        s.retry_failed("m", &dir, p, Failure::Keychain);
        assert!(s.due.is_empty());
        assert_eq!(read(&dir).unwrap(), Some(p));
        assert_eq!(s.protected.ids(), ["m"]);
        assert!(matches!(
            rx.try_recv(),
            Ok(MeetingEvent::TranscriptStatus {
                status: Some(TranscriptStatus::Failed(Failure::Schedule)),
                ..
            })
        ));
    }

    #[test]
    fn a_disappeared_marker_clears_pending_unless_a_rerun_already_settled_it() {
        let root = tempfile::tempdir().unwrap();
        let (mut s, rx) = scheduler(root.path());
        s.protected.wait("m");
        s.attempt("m");
        assert!(matches!(
            rx.try_recv(),
            Ok(MeetingEvent::TranscriptStatus {
                status: Some(TranscriptStatus::Failed(Failure::Schedule)),
                ..
            })
        ));
        assert!(s.protected.ids().is_empty());
        let (mut s, rx) = scheduler(root.path());
        s.attempt("m");
        assert!(!rx
            .try_iter()
            .any(|e| matches!(e, MeetingEvent::TranscriptStatus { .. })));
    }

    #[test]
    fn disabled_scheduler_keeps_due_work_until_reenabled() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        write(&dir, Pending::first(0, 1_000, false)).unwrap();
        let (mut s, events) = scheduler(root.path());
        let mut enabled = Settings::default();
        enabled.meeting.enabled = false;
        s.settings.publish(Arc::new(enabled.clone()));
        enabled.meeting.enabled = true;
        enabled.meeting.final_pass = FinalPass::None;
        s.protected.wait("m");
        s.check("m", true);
        assert!(s.next_due().is_none());
        s.attempt("m");
        assert!(s.due.contains_key("m"));
        assert!(read(&dir).unwrap().is_some());
        assert_eq!(s.protected.ids(), ["m"]);
        let (tx, rx) = mpsc::channel();
        let current = s.settings.clone();
        let worker = std::thread::spawn(move || s.run(rx));
        current.publish(Arc::new(enabled));
        tx.send(Msg::SettingsChanged).unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(10)),
            Ok(MeetingEvent::TranscriptStatus { status: None, .. })
        ));
        tx.send(Msg::Shutdown).unwrap();
        worker.join().unwrap();
        assert_eq!(read(&dir).unwrap(), None);
    }

    #[test]
    fn startup_brings_a_distant_retry_forward_and_a_missing_marker_unschedules() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        let far = unix_now_ms() + 24 * 60 * MIN;
        write(
            &dir,
            Pending {
                retries: 4,
                next_ms: far,
                audio_ms: 1,
                needs_notes: false,
            },
        )
        .unwrap();
        let (mut s, _rx) = scheduler(root.path());
        s.check("m", false);
        assert_eq!(s.due.get("m"), Some(&far));
        s.check("m", true);
        assert!(s.due["m"] <= unix_now_ms() + STARTUP_DELAY_MS);
        remove(&dir);
        s.check("m", false);
        assert!(s.due.is_empty());
    }

    #[test]
    fn a_busy_meeting_is_postponed_without_spending_a_retry() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        let p = Pending::first(0, 1_000, false);
        write(&dir, p).unwrap();
        let (mut s, rx) = scheduler(root.path());
        assert!(s.protected.begin("m"));
        s.due.insert("m".to_string(), 0);
        s.attempt("m");
        assert!(s.due["m"] > unix_now_ms(), "tried again later");
        assert_eq!(read(&dir).unwrap(), Some(p), "no retry was spent");
        assert!(rx.try_recv().is_err(), "nothing reported");
    }

    #[test]
    fn a_turned_off_final_pass_drops_the_schedule() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        write(&dir, Pending::first(0, 1_000, false)).unwrap();
        let (mut s, rx) = scheduler(root.path());
        let mut settings = Settings::default();
        settings.meeting.final_pass = FinalPass::None;
        s.settings.publish(Arc::new(settings));
        s.due.insert("m".to_string(), 0);
        s.attempt("m");
        assert_eq!(read(&dir).unwrap(), None);
        assert!(s.due.is_empty());
        assert!(matches!(
            rx.try_recv(),
            Ok(MeetingEvent::TranscriptStatus { status: None, .. })
        ));
        assert!(s.protected.ids().is_empty(), "slot released");
    }
}
