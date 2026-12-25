//! Meeting mode as the UI sees it: start/stop, the detection prompt, the live
//! transcript of the meeting in progress, and notices. The work itself runs on
//! the hark-pipeline meeting threads; this module never blocks the UI thread.
//!
//! Same shape as `pipeline.rs`: a pump thread receives worker events, tees the
//! database writes to the storage worker (the one writer), forwards the rest
//! to the UI, and wakes the loop with `wake_ui` — so a hidden window still
//! records every line and shows the prompt.

use crate::storage::meetings::MeetingCmd;
use crate::storage::StorageCmd;
use hark_config::Settings;
use hark_pipeline::meeting::{
    self, LiveSegment, MeetingEvent, MeetingHandle, NotesRequest, TranscriptStatus,
};
use hark_store::{MeetingSegment, NameSource, NewMeeting, SpeakerName};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

pub use hark_pipeline::meeting::Answer;

/// Notices kept for the Meetings page; older ones drop off.
const MAX_NOTICES: usize = 5;

// Debug is safe: ids, times and status labels, never meeting content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeetingStatus {
    /// Meetings are off here (unsupported platform, disabled, or failed to start).
    Unavailable(String),
    Idle,
    Recording {
        id: String,
        /// Unix ms.
        started_ms: i64,
        system_audio: bool,
    },
}

/// A notes rewrite after moved lines, as the Meetings page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesStatus {
    Updating,
    /// Why the old notes stayed: a slug (`no-provider`, `notes-off`, ...).
    Failed(&'static str),
}

/// An open detection prompt.
pub struct Prompt {
    pub name: String,
    pub shown: Instant,
}

pub struct MeetingController {
    handle: Option<MeetingHandle>,
    events: Option<Receiver<MeetingEvent>>,
    // The coordinator can write audio as soon as it starts recovery.
    storage: Option<(Sender<StorageCmd>, hark_crypto::AudioKey)>,
    recovery_requested: bool,
    /// Read by the pump for every cap check, so a lowered cap applies at once.
    cap_bytes: Arc<AtomicU64>,
    status: MeetingStatus,
    live_id: Option<String>,
    live: Vec<LiveSegment>,
    /// Stopped meetings still being refined, summarized or archived.
    finishing: Vec<String>,
    prompt: Option<Prompt>,
    notices: Vec<String>,
    /// The detected app hung up: (unix ms the notes stop at, app name).
    auto_stop: Option<(i64, String)>,
    /// Status of the last explicit final-pass request (labels only).
    rerun_status: Option<(String, String)>,
    /// Notes rewrites by meeting id.
    notes_status: std::collections::HashMap<String, NotesStatus>,
}

impl MeetingController {
    pub fn new(
        storage: Option<Sender<StorageCmd>>,
        audio_key: Option<hark_crypto::AudioKey>,
    ) -> Self {
        MeetingController {
            handle: None,
            events: None,
            storage: storage.zip(audio_key),
            recovery_requested: false,
            cap_bytes: Arc::new(AtomicU64::new(0)),
            status: MeetingStatus::Unavailable("Not started".to_string()),
            live_id: None,
            live: Vec::new(),
            finishing: Vec::new(),
            prompt: None,
            notices: Vec::new(),
            auto_stop: None,
            rerun_status: None,
            notes_status: std::collections::HashMap::new(),
        }
    }

    fn launch(&mut self, settings: &Settings, ctx: &egui::Context) {
        // The first valid settings may arrive after the user repairs a bad
        // config. Close out old rows once, then check the worker on re-enable.
        if let Some((tx, _)) = &self.storage {
            let command = if !self.recovery_requested {
                self.recovery_requested = true;
                Some(MeetingCmd::Recover)
            } else {
                settings.meeting.enabled.then_some(MeetingCmd::CheckWorker)
            };
            if command.is_some_and(|cmd| tx.send(StorageCmd::Meeting(cmd)).is_err()) {
                self.storage = None;
            }
        }
        if !settings.meeting.enabled {
            self.status =
                MeetingStatus::Unavailable("Meeting notes are turned off in Settings.".to_string());
            return;
        }
        let Some((storage, audio_key)) = &self.storage else {
            self.status = MeetingStatus::Unavailable(
                "Meeting recording requires encrypted storage. Check the storage error in History and restart Hark.".to_string(),
            );
            return;
        };
        let (tx, rx) = mpsc::channel();
        match meeting::run(settings, tx, Some(audio_key.clone())) {
            Ok(handle) => {
                self.handle = Some(handle);
                self.events = Some(spawn_pump(
                    rx,
                    ctx.clone(),
                    storage.clone(),
                    self.cap_bytes.clone(),
                ));
                self.status = MeetingStatus::Idle;
            }
            Err(detail) => self.status = MeetingStatus::Unavailable(detail),
        }
    }

    /// Saved settings: applied live, never by restarting the coordinator
    /// mid-meeting (that would cut the recording).
    pub fn apply_settings(&mut self, settings: &Settings, ctx: &egui::Context) {
        self.cap_bytes
            .store(settings.meeting.audio_cap_bytes(), Ordering::Relaxed);
        match &self.handle {
            Some(_) if !settings.meeting.enabled && !self.is_recording() => {
                self.handle = None;
                self.events = None;
                self.prompt = None;
                self.launch(settings, ctx);
            }
            // Turned off mid-meeting: this meeting finishes first.
            Some(handle) => handle.update_settings(settings),
            None => self.launch(settings, ctx),
        }
    }

    pub fn status(&self) -> &MeetingStatus {
        &self.status
    }

    pub fn is_available(&self) -> bool {
        self.handle.is_some()
    }

    pub fn is_recording(&self) -> bool {
        matches!(self.status, MeetingStatus::Recording { .. })
    }

    pub fn start_manual(&self) {
        if let Some(h) = &self.handle {
            h.start_manual();
        }
    }

    pub fn stop(&self) {
        if let Some(h) = &self.handle {
            h.stop();
        }
    }

    pub fn toggle(&self) {
        if let Some(handle) = &self.handle {
            handle.toggle();
        }
    }

    /// The user answered the detection prompt.
    pub fn answer(&mut self, answer: Answer) {
        self.prompt = None;
        if let Some(h) = &self.handle {
            h.answer(answer);
        }
    }

    pub fn prompt(&self) -> Option<&Prompt> {
        self.prompt.as_ref()
    }

    /// Live lines of the meeting in progress, or of the one that just ended.
    pub fn live(&self) -> (Option<&str>, &[LiveSegment]) {
        (self.live_id.as_deref(), &self.live)
    }

    pub fn finishing(&self) -> &[String] {
        &self.finishing
    }

    /// Audio that Settings must keep during a cap change or bulk deletion.
    pub fn protected_ids(&self) -> Vec<String> {
        let mut ids = self.finishing.clone();
        if let MeetingStatus::Recording { id, .. } = &self.status {
            ids.push(id.clone());
        }
        ids
    }

    pub fn rerun_status(&self, id: &str) -> Option<&str> {
        self.rerun_status
            .as_ref()
            .filter(|(i, _)| i == id)
            .map(|(_, text)| text.as_str())
    }

    pub fn rerun(&mut self, id: &str, audio_ms: u64) {
        if self.finishing.iter().any(|i| i == id) {
            return;
        }
        if let Some(handle) = &self.handle {
            // The coordinator discards any rewrite from before the re-run.
            self.notes_status.remove(id);
            self.finishing.push(id.into());
            self.rerun_status = Some((
                id.into(),
                "Sending the recording to Deepgram… Any current transcript stays until this succeeds."
                    .into(),
            ));
            handle.rerun(id, audio_ms);
        }
    }

    /// Rewrite the notes from the speakers the lines show now (after moving
    /// lines, or the Update notes button).
    pub fn refresh_notes(&mut self, request: NotesRequest) {
        let id = request.id.clone();
        let status = match &self.handle {
            Some(handle) => {
                handle.refresh_notes(request);
                NotesStatus::Updating
            }
            None => NotesStatus::Failed("unavailable"),
        };
        self.notes_status.insert(id, status);
    }

    pub fn notes_status(&self, id: &str) -> Option<NotesStatus> {
        self.notes_status.get(id).copied()
    }

    /// When a detected meeting will stop on its own because its app released
    /// the mic, and which app: (unix ms, name).
    pub fn auto_stop(&self) -> Option<(i64, &str)> {
        self.auto_stop.as_ref().map(|(at, app)| (*at, app.as_str()))
    }

    pub fn notices(&self) -> &[String] {
        &self.notices
    }

    pub fn dismiss_notices(&mut self) {
        self.notices.clear();
    }

    /// Drain pending events; called from `App::logic` every frame. Never blocks.
    pub fn drain_events(&mut self) {
        let Some(rx) = &self.events else { return };
        let events: Vec<MeetingEvent> = rx.try_iter().collect();
        for event in events {
            self.on_event(event);
        }
    }

    fn on_event(&mut self, event: MeetingEvent) {
        match event {
            MeetingEvent::Prompt { name, .. } => {
                self.prompt = Some(Prompt {
                    name,
                    shown: Instant::now(),
                })
            }
            MeetingEvent::PromptRetracted => self.prompt = None,
            MeetingEvent::Started(s) => {
                self.prompt = None;
                self.auto_stop = None;
                self.live_id = Some(s.id.clone());
                self.live.clear();
                self.status = MeetingStatus::Recording {
                    id: s.id,
                    started_ms: s.started_ms,
                    system_audio: s.system_audio,
                };
            }
            MeetingEvent::Segment { id, segment } => {
                if self.live_id.as_deref() == Some(id.as_str()) {
                    insert_live(&mut self.live, segment);
                }
            }
            MeetingEvent::AutoStopPending { at_ms, app, .. } => {
                self.auto_stop = Some((at_ms, app));
            }
            MeetingEvent::AutoStopCancelled { .. } => self.auto_stop = None,
            MeetingEvent::Stopped { id, .. } => {
                self.auto_stop = None;
                if matches!(&self.status, MeetingStatus::Recording { id: r, .. } if *r == id) {
                    self.status = MeetingStatus::Idle;
                }
                if !self.finishing.contains(&id) {
                    self.finishing.push(id);
                }
            }
            MeetingEvent::Finished { id, .. } => self.finishing.retain(|x| x != &id),
            MeetingEvent::ReprocessFinished { id, error } => {
                self.finishing.retain(|x| x != &id);
                self.rerun_status = Some((id, error.unwrap_or_else(|| "Final pass complete. Speaker names were guessed again; the notes keep the names they had until they are rewritten.".into())));
            }
            MeetingEvent::NotesRefreshStarted { id } => {
                self.notes_status.insert(id, NotesStatus::Updating);
            }
            MeetingEvent::NotesRefreshed { id, .. } => {
                self.notes_status.remove(&id);
            }
            MeetingEvent::NotesRefreshFailed { id, reason } => {
                self.notes_status.insert(id, NotesStatus::Failed(reason));
            }
            MeetingEvent::Notice { text, .. } => self.push_notice(text),
            MeetingEvent::Failed { detail, .. } => {
                self.push_notice(format!("The meeting could not be recorded: {detail}"))
            }
            // Database-only events: the pump already sent them to storage.
            MeetingEvent::Refined { .. }
            | MeetingEvent::Reprocessed { .. }
            | MeetingEvent::SpeakerNames { .. }
            | MeetingEvent::Notes { .. }
            | MeetingEvent::TranscriptStatus { .. }
            | MeetingEvent::EnforceAudioCap { .. } => {}
        }
    }

    fn push_notice(&mut self, text: String) {
        if self.notices.last() == Some(&text) {
            return;
        }
        self.notices.push(text);
        if self.notices.len() > MAX_NOTICES {
            self.notices.remove(0);
        }
    }
}

/// Keep the live pane in timeline order as out-of-order chunks land.
fn insert_live(lines: &mut Vec<LiveSegment>, s: LiveSegment) {
    let at = lines.partition_point(|l| (l.start_ms, l.channel) <= (s.start_ms, s.channel));
    lines.insert(at, s);
}

/// Forward worker events to the UI and tee the database writes to storage.
/// Ends when the coordinator and every finisher have dropped their senders.
fn spawn_pump(
    rx: Receiver<MeetingEvent>,
    ctx: egui::Context,
    storage: Sender<StorageCmd>,
    cap_bytes: Arc<AtomicU64>,
) -> Receiver<MeetingEvent> {
    let (tx, ui_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("hark-meeting-pump".to_string())
        .spawn(move || {
            let mut replacements = std::collections::HashMap::new();
            for mut event in rx {
                if let MeetingEvent::Reprocessed { id, segments } = &event {
                    let result = save_replacement(&storage, id, segments);
                    replacements.insert(id.clone(), result);
                }
                if let MeetingEvent::ReprocessFinished { id, error } = &mut event {
                    if error.is_none() {
                        if let Some(Err(failure)) = replacements.remove(id) {
                            *error = Some(failure);
                        }
                    }
                }
                if let Some(cmd) = storage_cmd(&event, &cap_bytes) {
                    let _ = storage.send(StorageCmd::Meeting(cmd));
                }
                // The UI may be gone at shutdown; storage writes above still land.
                let _ = tx.send(event);
                crate::app::wake_ui(&ctx);
            }
        })
        .expect("spawning the meeting pump cannot fail");
    ui_rx
}

/// A provider response is not a successful replacement until SQLite commits.
/// Wait on the pump worker, never the UI/capture/hook thread.
fn save_replacement(
    storage: &Sender<StorageCmd>,
    id: &str,
    segments: &[LiveSegment],
) -> Result<(), String> {
    let (reply, done) = mpsc::channel();
    storage
        .send(StorageCmd::Meeting(MeetingCmd::Reprocessed {
            id: id.into(),
            segments: segments.iter().map(stored).collect(),
            reply,
        }))
        .map_err(|_| {
            "The storage worker is unavailable; the transcript was not replaced.".to_string()
        })?;
    done.recv_timeout(std::time::Duration::from_secs(15))
        .map_err(|_| "The final pass returned, but saving has not been confirmed. Check the meeting and storage status.".to_string())?
}

/// The database write an event implies, if any.
fn storage_cmd(event: &MeetingEvent, cap_bytes: &AtomicU64) -> Option<MeetingCmd> {
    Some(match event {
        MeetingEvent::Started(s) => MeetingCmd::Started(NewMeeting {
            id: s.id.clone(),
            started_ms: s.started_ms,
            trigger: s.trigger.label().to_string(),
            app_hint: s.app.clone(),
            stt_provider: s.stt_provider.clone(),
        }),
        MeetingEvent::Segment { id, segment } => MeetingCmd::Segment {
            id: id.clone(),
            segment: stored(segment),
        },
        MeetingEvent::Stopped { id, ended_ms } => MeetingCmd::Stopped {
            id: id.clone(),
            ended_ms: *ended_ms,
        },
        MeetingEvent::Refined { id, segments } => MeetingCmd::Refined {
            id: id.clone(),
            segments: segments.iter().map(stored).collect(),
        },
        MeetingEvent::SpeakerNames { id, names } => MeetingCmd::SpeakerNames {
            id: id.clone(),
            names: names
                .iter()
                .map(|n| SpeakerName {
                    key: n.key.clone(),
                    display_name: n.name.clone(),
                    source: if n.guess {
                        NameSource::Guess
                    } else {
                        NameSource::User
                    },
                    evidence_ms: n.evidence_ms,
                })
                .collect(),
        },
        MeetingEvent::Notes {
            id,
            notes_json,
            title,
        } => MeetingCmd::Notes {
            id: id.clone(),
            notes_json: notes_json.clone(),
            title: title.clone(),
        },
        MeetingEvent::NotesRefreshed {
            id,
            notes_json,
            requested_ms,
        } => MeetingCmd::RefreshedNotes {
            id: id.clone(),
            notes_json: notes_json.clone(),
            requested_ms: *requested_ms,
        },
        MeetingEvent::Finished { id, audio_bytes } => MeetingCmd::Finished {
            id: id.clone(),
            audio_bytes: *audio_bytes,
        },
        MeetingEvent::TranscriptStatus { id, status } => MeetingCmd::TranscriptStatus {
            id: id.clone(),
            status: status.map(TranscriptStatus::to_db),
        },
        MeetingEvent::EnforceAudioCap { protected } => MeetingCmd::EnforceCap {
            cap_bytes: cap_bytes.load(Ordering::Relaxed),
            protected: protected.clone(),
        },
        MeetingEvent::Prompt { .. }
        | MeetingEvent::Reprocessed { .. }
        | MeetingEvent::ReprocessFinished { .. }
        | MeetingEvent::PromptRetracted
        | MeetingEvent::AutoStopPending { .. }
        | MeetingEvent::AutoStopCancelled { .. }
        | MeetingEvent::NotesRefreshStarted { .. }
        | MeetingEvent::NotesRefreshFailed { .. }
        | MeetingEvent::Notice { .. }
        | MeetingEvent::Failed { .. } => return None,
    })
}

fn stored(s: &LiveSegment) -> MeetingSegment {
    MeetingSegment {
        start_ms: s.start_ms as i64,
        end_ms: s.end_ms as i64,
        channel: s.channel,
        speaker: s.speaker,
        text: s.text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_storage_blocks_startup_and_reenable() {
        let mut settings = Settings::default();
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        drop(rx);
        let key = hark_crypto::AudioKey::new(1, [7; 32]);
        for mut controller in [
            MeetingController::new(None, None),
            MeetingController::new(None, Some(key.clone())),
            MeetingController::new(Some(tx.clone()), None),
            MeetingController::new(Some(tx), Some(key)),
        ] {
            settings.meeting.enabled = true;
            controller.apply_settings(&settings, &ctx);
            assert!(!controller.is_available());
            assert!(
                matches!(controller.status(), MeetingStatus::Unavailable(reason) if reason.contains("encrypted storage"))
            );
            settings.meeting.enabled = false;
            controller.apply_settings(&settings, &ctx);
            settings.meeting.enabled = true;
            controller.apply_settings(&settings, &ctx);
            assert!(!controller.is_available());
            assert!(controller.events.is_none());
        }
    }

    #[test]
    fn recovery_requires_the_audio_key_even_when_meetings_are_off() {
        let mut settings = Settings::default();
        settings.meeting.enabled = false;
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        MeetingController::new(Some(tx.clone()), None).apply_settings(&settings, &ctx);
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));

        let mut ready =
            MeetingController::new(Some(tx), Some(hark_crypto::AudioKey::new(1, [7; 32])));
        ready.apply_settings(&settings, &ctx);
        assert!(matches!(
            rx.try_recv(),
            Ok(StorageCmd::Meeting(MeetingCmd::Recover))
        ));
        ready.apply_settings(&settings, &ctx);
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(!ready.is_available());

        drop(rx);
        settings.meeting.enabled = true;
        ready.apply_settings(&settings, &ctx);
        assert!(!ready.is_available());
        assert!(
            matches!(ready.status(), MeetingStatus::Unavailable(reason) if reason.contains("encrypted storage"))
        );
    }

    #[test]
    fn reprocessing_waits_for_storage_and_surfaces_a_failed_commit() {
        let (tx, rx) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            let StorageCmd::Meeting(MeetingCmd::Reprocessed { reply, .. }) = rx.recv().unwrap()
            else {
                panic!("expected replacement");
            };
            reply.send(Err("fixture write failure".into())).unwrap();
        });
        assert_eq!(
            save_replacement(&tx, "m", &[seg(0, 0, "fixture")]),
            Err("fixture write failure".into())
        );
        writer.join().unwrap();
        assert!(save_replacement(&tx, "m", &[]).is_err());
    }

    fn seg(channel: u8, start_ms: u64, text: &str) -> LiveSegment {
        LiveSegment {
            channel,
            speaker: None,
            start_ms,
            end_ms: start_ms + 30_000,
            text: text.to_string(),
        }
    }

    #[test]
    fn live_lines_stay_in_timeline_order() {
        let mut lines = Vec::new();
        insert_live(&mut lines, seg(1, 30_000, "b"));
        insert_live(&mut lines, seg(0, 0, "a"));
        insert_live(&mut lines, seg(0, 30_000, "c"));
        let order: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(order, ["a", "c", "b"], "Me before Them on a tie");
    }

    #[test]
    fn content_events_become_database_writes_and_ui_events_do_not() {
        let cap = AtomicU64::new(42);
        assert!(matches!(
            storage_cmd(
                &MeetingEvent::EnforceAudioCap {
                    protected: vec!["a".into()]
                },
                &cap
            ),
            Some(MeetingCmd::EnforceCap { cap_bytes: 42, .. })
        ));
        assert!(storage_cmd(&MeetingEvent::PromptRetracted, &cap).is_none());
        assert!(matches!(
            storage_cmd(
                &MeetingEvent::Segment {
                    id: "m".into(),
                    segment: seg(1, 5, "x")
                },
                &cap
            ),
            Some(MeetingCmd::Segment { .. })
        ));
    }

    #[test]
    fn settings_protects_a_new_recording_while_the_previous_one_finishes() {
        let mut meetings = MeetingController::new(None, None);
        meetings.on_event(MeetingEvent::Stopped {
            id: "previous".into(),
            ended_ms: 10,
        });
        meetings.status = MeetingStatus::Recording {
            id: "current".into(),
            started_ms: 11,
            system_audio: true,
        };
        assert_eq!(meetings.protected_ids(), ["previous", "current"]);
        meetings.on_event(MeetingEvent::Finished {
            id: "previous".into(),
            audio_bytes: 42,
        });
        assert_eq!(meetings.protected_ids(), ["current"]);
    }

    #[test]
    fn a_pending_auto_stop_shows_until_cancelled_or_stopped() {
        let mut c = MeetingController::new(None, None);
        c.on_event(MeetingEvent::AutoStopPending {
            id: "m".into(),
            at_ms: 1_000,
            app: "Teams".into(),
        });
        assert_eq!(c.auto_stop(), Some((1_000, "Teams")));
        c.on_event(MeetingEvent::AutoStopCancelled { id: "m".into() });
        assert_eq!(c.auto_stop(), None);
        c.on_event(MeetingEvent::AutoStopPending {
            id: "m".into(),
            at_ms: 2_000,
            app: "Teams".into(),
        });
        c.on_event(MeetingEvent::Stopped {
            id: "m".into(),
            ended_ms: 2_000,
        });
        assert_eq!(c.auto_stop(), None);
    }

    #[test]
    fn notes_rewrites_report_running_failed_and_done() {
        let mut c = MeetingController::new(None, None);
        // Meetings are not running here: the request cannot go anywhere.
        c.refresh_notes(NotesRequest {
            id: "m".into(),
            lines: Vec::new(),
            requested_ms: 1,
        });
        assert_eq!(
            c.notes_status("m"),
            Some(NotesStatus::Failed("unavailable"))
        );
        c.on_event(MeetingEvent::NotesRefreshStarted { id: "m".into() });
        assert_eq!(c.notes_status("m"), Some(NotesStatus::Updating));
        c.on_event(MeetingEvent::NotesRefreshFailed {
            id: "m".into(),
            reason: "timeout",
        });
        assert_eq!(c.notes_status("m"), Some(NotesStatus::Failed("timeout")));
        let refreshed = MeetingEvent::NotesRefreshed {
            id: "m".into(),
            notes_json: "{}".into(),
            requested_ms: 7,
        };
        let cap = AtomicU64::new(0);
        assert!(matches!(
            storage_cmd(&refreshed, &cap),
            Some(MeetingCmd::RefreshedNotes {
                requested_ms: 7,
                ..
            })
        ));
        c.on_event(refreshed);
        assert_eq!(c.notes_status("m"), None);
        assert_eq!(c.notes_status("other"), None);
    }

    #[test]
    fn a_stopped_meeting_is_finishing_until_finished() {
        let mut c = MeetingController::new(None, None);
        c.status = MeetingStatus::Recording {
            id: "m".into(),
            started_ms: 0,
            system_audio: true,
        };
        c.on_event(MeetingEvent::Stopped {
            id: "m".into(),
            ended_ms: 1,
        });
        assert_eq!(c.status, MeetingStatus::Idle);
        assert_eq!(c.finishing(), ["m"]);
        c.on_event(MeetingEvent::Finished {
            id: "m".into(),
            audio_bytes: 0,
        });
        assert!(c.finishing().is_empty());
    }
}
