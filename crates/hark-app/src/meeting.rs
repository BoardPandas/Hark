//! Meeting mode as the UI sees it: start/stop, the detection prompt, the live
//! transcript of the meeting in progress, and notices. The work itself runs on
//! the hark-pipeline meeting threads; this module never blocks the UI thread.
//!
//! Same shape as `pipeline.rs`: a pump thread receives worker events, tees the
//! database writes to the storage worker (the one writer), forwards the rest
//! to the UI, and wakes the loop with `wake_ui` — so a hidden window still
//! records every line and shows the prompt.

use crate::storage::meetings::{MeetingCmd, Replacement};
use crate::storage::StorageCmd;
use hark_config::Settings;
use hark_pipeline::meeting::{
    self, LiveSegment, MeetingEvent, MeetingHandle, NotesRequest, SaveOutcome, TranscriptStatus,
};
use hark_store::{MeetingSegment, NameSource, NewMeeting, SpeakerName};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

pub use hark_pipeline::meeting::Answer;

/// Notices kept for the Meetings page; older ones drop off.
const MAX_NOTICES: usize = 5;
const DISABLED: &str = "Meeting notes are turned off in Settings.";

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

/// A manual attempt has its own outcome even while a retry is scheduled.
#[derive(Debug, PartialEq, Eq)]
pub enum RerunStatus {
    Sending,
    Complete,
    Failed(String),
}

/// An open detection prompt.
pub struct Prompt {
    pub name: String,
    pub shown: Instant,
}

pub struct MeetingController {
    handle: Option<MeetingHandle>,
    enabled: bool,
    events: Option<Receiver<MeetingEvent>>,
    // The coordinator can write audio as soon as it starts recovery.
    storage: Option<(Sender<StorageCmd>, hark_crypto::AudioKey)>,
    recovery_requested: bool,
    recovering: Option<Receiver<()>>,
    /// Read by the pump for every cap check, so a lowered cap applies at once.
    cap_bytes: Arc<AtomicU64>,
    cap_reply: Sender<bool>,
    cap_results: Receiver<bool>,
    over_cap: bool,
    status: MeetingStatus,
    live_id: Option<String>,
    live: Vec<LiveSegment>,
    /// Stopped meetings still being refined, summarized or archived.
    finishing: Vec<String>,
    prompt: Option<Prompt>,
    notices: Vec<String>,
    /// The detected app hung up: (unix ms the notes stop at, app name).
    auto_stop: Option<(i64, String)>,
    /// Last explicit final-pass request per meeting (labels only).
    rerun_status: std::collections::HashMap<String, RerunStatus>,
    /// Notes rewrites by meeting id.
    notes_status: std::collections::HashMap<String, NotesStatus>,
}

impl MeetingController {
    pub fn new(
        storage: Option<Sender<StorageCmd>>,
        audio_key: Option<hark_crypto::AudioKey>,
    ) -> Self {
        let (cap_reply, cap_results) = mpsc::channel();
        MeetingController {
            handle: None,
            enabled: false,
            events: None,
            storage: storage.zip(audio_key),
            recovery_requested: false,
            recovering: None,
            cap_bytes: Arc::new(AtomicU64::new(0)),
            cap_reply,
            cap_results,
            over_cap: false,
            status: MeetingStatus::Unavailable("Not started".to_string()),
            live_id: None,
            live: Vec::new(),
            finishing: Vec::new(),
            prompt: None,
            notices: Vec::new(),
            auto_stop: None,
            rerun_status: std::collections::HashMap::new(),
            notes_status: std::collections::HashMap::new(),
        }
    }

    fn launch(&mut self, settings: &Settings, ctx: &egui::Context) {
        if !settings.meeting.enabled {
            self.status = MeetingStatus::Unavailable(DISABLED.into());
            return;
        }
        // The storage worker repairs unfinished spools to measure their actual
        // length. Let it finish before coordinator recovery can archive them.
        if self.recovering.is_some() {
            self.status = MeetingStatus::Unavailable("Checking interrupted recordings…".into());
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
                    self.cap_reply.clone(),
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
        if let Some((tx, key)) = &self.storage {
            let command = if !self.recovery_requested {
                self.recovery_requested = true;
                let (reply, ready) = mpsc::channel();
                self.recovering = Some(ready);
                Some(MeetingCmd::Recover {
                    key: key.clone(),
                    reply,
                })
            } else {
                (settings.meeting.enabled && !self.enabled).then_some(MeetingCmd::CheckWorker)
            };
            if command.is_some_and(|cmd| tx.send(StorageCmd::Meeting(cmd)).is_err()) {
                self.storage = None;
                self.recovering = None;
            }
        }
        self.enabled = settings.meeting.enabled && self.storage.is_some();
        // Keep a single coordinator and pump for the lifetime of the app.
        // Dropping the handle here would join on the UI thread, lose terminal
        // events and let another recovery race an unfinished upload.
        if let Some(handle) = &self.handle {
            if !self.enabled {
                self.prompt = None;
            }
            if self.storage.is_none() {
                let mut disabled = settings.clone();
                disabled.meeting.enabled = false;
                handle.update_settings(&disabled);
            } else {
                handle.update_settings(settings);
            }
            if !self.is_recording() {
                self.set_idle();
            }
        } else {
            self.launch(settings, ctx);
        }
    }

    fn set_idle(&mut self) {
        self.status = if self.enabled {
            MeetingStatus::Idle
        } else if self.storage.is_none() {
            MeetingStatus::Unavailable("Meeting storage is unavailable. Restart Hark.".into())
        } else {
            MeetingStatus::Unavailable(DISABLED.into())
        };
    }

    pub fn status(&self) -> &MeetingStatus {
        &self.status
    }

    pub fn is_available(&self) -> bool {
        self.enabled && self.handle.is_some()
    }

    pub fn is_recording(&self) -> bool {
        matches!(self.status, MeetingStatus::Recording { .. })
    }

    pub fn start_manual(&self) {
        if let Some(h) = self.handle.as_ref().filter(|_| self.enabled) {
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
            if self.enabled {
                handle.toggle();
            } else if self.is_recording() {
                handle.stop();
            }
        }
    }

    /// The user answered the detection prompt.
    pub fn answer(&mut self, answer: Answer) {
        if self.prompt.take().is_none() {
            return;
        }
        if let Some(h) = self.handle.as_ref().filter(|_| self.enabled) {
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
        if let Some(handle) = &self.handle {
            for id in handle.protected_meeting_ids() {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    }

    pub fn enforce_cap(&self) {
        if let Some((tx, _)) = &self.storage {
            let _ = tx.send(StorageCmd::Meeting(MeetingCmd::EnforceCap {
                cap_bytes: self.cap_bytes.load(Ordering::Relaxed),
                protected: self.protected_ids(),
                reply: self.cap_reply.clone(),
            }));
        }
    }

    pub fn rerun_status(&self, id: &str) -> Option<&RerunStatus> {
        self.rerun_status.get(id)
    }

    pub fn rerun(&mut self, id: &str, audio_ms: u64, allow_replace: bool) {
        if self.finishing.iter().any(|i| i == id) {
            return;
        }
        if let Some(handle) = self.handle.as_ref().filter(|_| self.enabled) {
            // The coordinator discards any rewrite from before the re-run.
            self.notes_status.remove(id);
            self.finishing.push(id.into());
            self.rerun_status.insert(id.into(), RerunStatus::Sending);
            handle.rerun(id, audio_ms, allow_replace);
        }
    }

    /// Rewrite the notes from the speakers the lines show now (after moving
    /// lines, or the Update notes button).
    pub fn refresh_notes(&mut self, request: NotesRequest) {
        let id = request.id.clone();
        let status = match self.handle.as_ref().filter(|_| self.enabled) {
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
    pub fn drain_events(&mut self, settings: &Settings, ctx: &egui::Context) {
        if let Some(ready) = &self.recovering {
            match ready.try_recv() {
                Ok(()) => {
                    self.recovering = None;
                    self.launch(settings, ctx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.recovering = None;
                    self.storage = None;
                    self.enabled = false;
                    self.status = MeetingStatus::Unavailable(
                        "Meeting storage stopped during recovery. Restart Hark.".into(),
                    );
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        while let Ok(over_cap) = self.cap_results.try_recv() {
            if over_cap && !self.over_cap {
                self.push_notice("Recordings exceed your storage limit. Hark keeps audio still in use or needed to retry a transcript.".into());
            }
            self.over_cap = over_cap;
        }
        let Some(rx) = &self.events else { return };
        let events: Vec<MeetingEvent> = rx.try_iter().collect();
        for event in events {
            self.on_event(event);
        }
    }

    fn on_event(&mut self, event: MeetingEvent) {
        match event {
            MeetingEvent::Prompt { name, .. } => {
                self.prompt = self.enabled.then(|| Prompt {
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
                    self.set_idle();
                }
                if !self.finishing.contains(&id) {
                    self.finishing.push(id);
                }
            }
            MeetingEvent::Finished { id, .. } => self.finishing.retain(|x| x != &id),
            MeetingEvent::ReprocessFinished { id, error } => {
                self.finishing.retain(|x| x != &id);
                self.rerun_status
                    .insert(id, error.map_or(RerunStatus::Complete, RerunStatus::Failed));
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
            MeetingEvent::Notice { id, text } => self.push_notice(match id {
                Some(id) => format!("Meeting {id} · {text}"),
                None => text,
            }),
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
    cap_reply: Sender<bool>,
) -> Receiver<MeetingEvent> {
    let (tx, ui_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("hark-meeting-pump".to_string())
        .spawn(move || {
            for event in rx {
                match event {
                    // Only the writer can confirm the commit. Pass ownership
                    // of the transcript and the worker's reply channel to it.
                    MeetingEvent::Refined {
                        id,
                        segments,
                        check_coverage,
                        saved,
                    } => {
                        save_replacement(
                            &storage,
                            id,
                            segments,
                            Replacement::FinalPass { check_coverage },
                            saved,
                        );
                    }
                    MeetingEvent::Reprocessed {
                        id,
                        segments,
                        allow_replace,
                        saved,
                    } => {
                        save_replacement(
                            &storage,
                            id,
                            segments,
                            Replacement::Rerun { allow_replace },
                            saved,
                        );
                    }
                    event => {
                        if let Some(cmd) = storage_cmd(&event, &cap_bytes, &cap_reply) {
                            let _ = storage.send(StorageCmd::Meeting(cmd));
                        }
                        // The UI may be gone at shutdown; storage writes above still land.
                        let _ = tx.send(event);
                        crate::app::wake_ui(&ctx);
                    }
                }
            }
        })
        .expect("spawning the meeting pump cannot fail");
    ui_rx
}

fn save_replacement(
    storage: &Sender<StorageCmd>,
    id: String,
    segments: Vec<LiveSegment>,
    source: Replacement,
    saved: Sender<Result<SaveOutcome, String>>,
) {
    let cmd = MeetingCmd::ReplaceTranscript {
        id,
        segments,
        source,
        reply: saved.clone(),
    };
    if storage.send(StorageCmd::Meeting(cmd)).is_err() {
        let _ = saved.send(Err(
            "The storage worker is unavailable. The transcript was not replaced.".into(),
        ));
    }
}

/// The database write an event implies, if any.
fn storage_cmd(
    event: &MeetingEvent,
    cap_bytes: &AtomicU64,
    cap_reply: &Sender<bool>,
) -> Option<MeetingCmd> {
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
            reply: cap_reply.clone(),
        },
        MeetingEvent::Prompt { .. }
        | MeetingEvent::Refined { .. }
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
mod replacement_tests;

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
            Ok(StorageCmd::Meeting(MeetingCmd::Recover { .. }))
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
    fn toggling_during_storage_recovery_does_not_start_another_recovery() {
        let mut settings = Settings::default();
        let ctx = egui::Context::default();
        let (tx, commands) = mpsc::channel();
        let mut c = MeetingController::new(Some(tx), Some(hark_crypto::AudioKey::new(1, [7; 32])));
        c.apply_settings(&settings, &ctx);
        let StorageCmd::Meeting(MeetingCmd::Recover { reply, .. }) = commands.try_recv().unwrap()
        else {
            panic!("expected a single recovery request");
        };
        for enabled in [false, true, false] {
            settings.meeting.enabled = enabled;
            c.apply_settings(&settings, &ctx);
            c.drain_events(&settings, &ctx);
            assert!(!c.is_available());
            assert!(c.recovering.is_some());
        }
        assert!(matches!(
            commands.try_recv(),
            Ok(StorageCmd::Meeting(MeetingCmd::CheckWorker))
        ));
        assert!(commands.try_recv().is_err());
        reply.send(()).unwrap();
        c.drain_events(&settings, &ctx);
        assert!(c.recovering.is_none());
        assert_eq!(c.status(), &MeetingStatus::Unavailable(DISABLED.into()));
    }

    #[test]
    fn disabled_meetings_drain_a_late_stop_and_terminal_events_without_reopening_start() {
        let mut settings = Settings::default();
        settings.meeting.enabled = false;
        let ctx = egui::Context::default();
        let (storage, _commands) = mpsc::channel();
        let mut c =
            MeetingController::new(Some(storage), Some(hark_crypto::AudioKey::new(1, [7; 32])));
        let (events, rx) = mpsc::channel();
        c.events = Some(rx);
        c.apply_settings(&settings, &ctx);
        c.status = MeetingStatus::Recording {
            id: "m".into(),
            started_ms: 1,
            system_audio: true,
        };
        events
            .send(MeetingEvent::Prompt {
                app: "app".into(),
                name: "app".into(),
            })
            .unwrap();
        events
            .send(MeetingEvent::Stopped {
                id: "m".into(),
                ended_ms: 2,
            })
            .unwrap();
        events
            .send(MeetingEvent::NotesRefreshStarted { id: "n".into() })
            .unwrap();
        c.drain_events(&settings, &ctx);
        assert_eq!(c.status(), &MeetingStatus::Unavailable(DISABLED.into()));
        assert!(c.prompt().is_none());
        assert_eq!(c.finishing(), ["m"]);
        assert_eq!(c.notes_status("n"), Some(NotesStatus::Updating));
        events
            .send(MeetingEvent::Finished {
                id: "m".into(),
                audio_bytes: 7,
            })
            .unwrap();
        events
            .send(MeetingEvent::NotesRefreshFailed {
                id: "n".into(),
                reason: "timeout",
            })
            .unwrap();
        c.drain_events(&settings, &ctx);
        assert!(c.finishing().is_empty());
        assert_eq!(c.notes_status("n"), Some(NotesStatus::Failed("timeout")));
    }

    #[test]
    fn cap_notice_is_once_per_overage_even_after_dismissal() {
        let mut c = MeetingController::new(None, None);
        let ctx = egui::Context::default();
        let settings = Settings::default();
        c.cap_reply.send(true).unwrap();
        c.drain_events(&settings, &ctx);
        assert_eq!(c.notices().len(), 1);
        c.dismiss_notices();
        c.cap_reply.send(true).unwrap();
        c.drain_events(&settings, &ctx);
        assert!(c.notices().is_empty());
        c.cap_reply.send(false).unwrap();
        c.cap_reply.send(true).unwrap();
        c.drain_events(&settings, &ctx);
        assert_eq!(c.notices().len(), 1);
    }

    #[test]
    fn recovered_notices_and_manual_results_keep_their_meeting_identity() {
        let mut c = MeetingController::new(None, None);
        for id in ["first", "first", "second"] {
            c.on_event(MeetingEvent::Notice {
                id: Some(id.into()),
                text: "Processing complete.".into(),
            });
        }
        assert_eq!(c.notices().len(), 2);
        assert!(c.notices()[0].contains("first"));
        assert!(c.notices()[1].contains("second"));
        c.on_event(MeetingEvent::ReprocessFinished {
            id: "first".into(),
            error: Some("Could not save.".into()),
        });
        c.on_event(MeetingEvent::ReprocessFinished {
            id: "second".into(),
            error: None,
        });
        assert_eq!(
            c.rerun_status("first"),
            Some(&RerunStatus::Failed("Could not save.".into()))
        );
        assert_eq!(c.rerun_status("second"), Some(&RerunStatus::Complete));
    }

    #[test]
    fn reprocessing_waits_for_storage_and_surfaces_a_failed_commit() {
        let (tx, rx) = mpsc::channel();
        let (saved, result) = mpsc::channel();
        save_replacement(
            &tx,
            "m".into(),
            vec![seg(0, 0, "fixture")],
            Replacement::Rerun {
                allow_replace: true,
            },
            saved,
        );
        let StorageCmd::Meeting(MeetingCmd::ReplaceTranscript { reply, .. }) =
            rx.try_recv().unwrap()
        else {
            panic!("expected replacement");
        };
        assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));
        reply.send(Err("fixture write failure".into())).unwrap();
        assert_eq!(
            result.try_recv().unwrap(),
            Err("fixture write failure".into())
        );
        drop(rx);
        let (saved, result) = mpsc::channel();
        save_replacement(
            &tx,
            "m".into(),
            Vec::new(),
            Replacement::Rerun {
                allow_replace: false,
            },
            saved,
        );
        assert!(result.try_recv().unwrap().is_err());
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
        let (reply, _) = mpsc::channel();
        assert!(matches!(
            storage_cmd(
                &MeetingEvent::EnforceAudioCap {
                    protected: vec!["a".into()]
                },
                &cap,
                &reply
            ),
            Some(MeetingCmd::EnforceCap { cap_bytes: 42, .. })
        ));
        assert!(storage_cmd(&MeetingEvent::PromptRetracted, &cap, &reply).is_none());
        assert!(matches!(
            storage_cmd(
                &MeetingEvent::Segment {
                    id: "m".into(),
                    segment: seg(1, 5, "x")
                },
                &cap,
                &reply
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
            storage_cmd(&refreshed, &cap, &c.cap_reply),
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
        c.enabled = true;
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
