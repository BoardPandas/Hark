//! The meeting coordinator thread: detection (PipeWire-driven on Linux,
//! polled on Windows and macOS) with timed deadlines, the active recording's
//! capture drain, and commands from the UI.
//! Nothing here waits on the network; the live transcriber and the finisher
//! own that.

use super::finish::{self, FinishJob, FINISHING_MARKER};
use super::live::{self, Engine};
use super::notes_refresh::{NotesRequest, Refreshes};
use super::pending::Retries;
use super::protection::Protection;
use super::recorder::{Recorded, Recorder};
use super::{app_display_name, meetings_supported, Answer, MeetingEvent, StartedMeeting, Trigger};
use hark_config::{AutoDetect, Settings};
use hark_meeting::detect::{self, DetectConfig, DetectMode, Detector, Verdict};
use hark_meeting::{advance, Action, ChunkParams, Event, SessionState, Transcript};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod devices;
mod recovery;

const DRAIN_EVERY: Duration = Duration::from_millis(100);
const DETECT_FALLBACK: Duration = Duration::from_millis(detect::POLL_MS);
/// Change notifications do not cover browser window-title changes.
const DETECT_BACKSTOP: Duration = Duration::from_secs(10);
const WATCH_RETRY: Duration = Duration::from_secs(30);
/// Plan §4.9 rule 3: while recording, re-check the cap every 60 s.
const CAP_EVERY: Duration = Duration::from_secs(60);
/// How long quitting waits for the coordinator to close the spools.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

enum Command {
    StartManual,
    Stop,
    Toggle,
    Rerun {
        id: String,
        audio_ms: u64,
        allow_replace: bool,
    },
    RefreshNotes(Box<NotesRequest>),
    Answer(Answer),
    Settings(Arc<Settings>),
    DetectionChanged,
    Shutdown,
}

/// Recovery can spend minutes repairing files before the command loop
/// starts. Publish the latest configuration directly for upload admission.
#[derive(Clone, Default)]
pub(super) struct CurrentSettings(Arc<Mutex<Arc<Settings>>>);

impl CurrentSettings {
    fn new(settings: &Settings) -> Self {
        Self(Arc::new(Mutex::new(Arc::new(settings.clone()))))
    }

    pub fn get(&self) -> Arc<Settings> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn publish(&self, settings: Arc<Settings>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = settings;
    }
}

/// The UI's handle. Dropping it stops a recording in progress (the audio and
/// the live transcript so far are kept; the after-call work is skipped) and
/// joins the coordinator, bounded.
pub struct MeetingHandle {
    tx: Option<Sender<Command>>,
    current: CurrentSettings,
    protected: Protection,
    thread: Option<JoinHandle<()>>,
    /// Disconnects when the coordinator returns; never carries a value.
    done: Receiver<()>,
}

impl MeetingHandle {
    /// Snapshot for cap previews and bulk deletion, including recovery,
    /// scheduled retries and reprocessing that have no UI start event.
    pub fn protected_meeting_ids(&self) -> Vec<String> {
        self.protected.ids()
    }

    pub fn start_manual(&self) {
        self.send(Command::StartManual);
    }

    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    pub fn toggle(&self) {
        self.send(Command::Toggle);
    }

    /// Explicitly re-run the final pass using the retained meeting audio.
    /// Only set `allow_replace` if the user confirmed a replacement warning.
    pub fn rerun(&self, id: &str, audio_ms: u64, allow_replace: bool) {
        self.send(Command::Rerun {
            id: id.into(),
            audio_ms,
            allow_replace,
        });
    }

    /// Rewrite a meeting's notes from the speakers its lines show now. At
    /// most one runs per meeting; a newer request replaces a waiting one.
    pub fn refresh_notes(&self, request: NotesRequest) {
        self.send(Command::RefreshNotes(Box::new(request)));
    }

    pub fn answer(&self, answer: Answer) {
        self.send(Command::Answer(answer));
    }

    /// Apply saved settings without interrupting a meeting in progress: they
    /// govern detection now and the next meeting's capture.
    pub fn update_settings(&self, settings: &Settings) {
        let settings = Arc::new(settings.clone());
        self.current.publish(settings.clone());
        self.send(Command::Settings(settings));
    }

    fn send(&self, cmd: Command) {
        if let Some(tx) = &self.tx {
            // Only fails once the coordinator has exited (shutdown).
            let _ = tx.send(cmd);
        }
    }
}

impl Drop for MeetingHandle {
    fn drop(&mut self) {
        // A change watcher owns another sender. Explicit shutdown must
        // precede waiting: channel disconnection alone can no longer stop us.
        self.send(Command::Shutdown);
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            match self.done.recv_timeout(SHUTDOWN_GRACE) {
                Err(RecvTimeoutError::Timeout) => {
                    log::warn!("meetings: coordinator still busy at quit; not waiting for it")
                }
                _ => {
                    let _ = thread.join();
                }
            }
        }
    }
}

/// Start the coordinator. `Err` on platforms without meeting capture, or
/// with no data directory to record into. When `audio_key` is `Some`, meeting
/// spools and archives are encrypted on disk with `HARKENC1` (AES-256-GCM) and
/// legacy plaintext recordings are migrated at startup.
pub fn run(
    settings: &Settings,
    events: Sender<MeetingEvent>,
    audio_key: Option<hark_crypto::AudioKey>,
) -> Result<MeetingHandle, String> {
    if !meetings_supported() {
        return Err("Meeting notes are not available on this platform yet.".to_string());
    }
    let meetings_dir = hark_config::default_data_dir()
        .ok_or_else(|| "No OS data directory found; meetings cannot be recorded.".to_string())?
        .join("meetings");
    let self_exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let (tx, rx) = mpsc::channel();
    let (done_tx, done) = mpsc::channel::<()>();
    let protected = Protection::for_root(&meetings_dir);
    let current = CurrentSettings::new(settings);
    let settings = settings.clone();
    let thread = std::thread::Builder::new()
        .name("hark-meeting-coordinator".to_string())
        .spawn({
            let watch_tx = tx.clone();
            let protected = protected.clone();
            let current = current.clone();
            move || {
                let _done = done_tx;
                // The recorder's AEC graph is thread-local (!Send). Construct
                // its owner here, so it never crosses a thread boundary.
                let retries = Retries::spawn(
                    meetings_dir.clone(),
                    current.clone(),
                    events.clone(),
                    protected.clone(),
                    audio_key.clone(),
                );
                let coordinator = Coordinator {
                    detector: Detector::new(detect_config(&settings, &self_exe)),
                    current,
                    deferred: Vec::new(),
                    settings,
                    self_exe,
                    events,
                    meetings_dir,
                    audio_key,
                    active: None,
                    prompted: None,
                    protected,
                    retries,
                    refreshes: Refreshes::default(),
                    probe_failing: false,
                };
                coordinator.run(rx, watch_tx);
            }
        })
        .map_err(|e| format!("cannot start meeting mode: {e}"))?;
    Ok(MeetingHandle {
        tx: Some(tx),
        current,
        protected,
        thread: Some(thread),
        done,
    })
}

struct Active {
    recorder: Recorder,
    session: SessionState,
    live: Option<live::Live>,
    detected: bool,
    /// The call app's id (detected, or adopted by a manual start), for the
    /// silence notices.
    app: Option<String>,
    /// The detected app's display name, for the pending-stop notice.
    app_name: Option<String>,
    /// The microphone asked for; `None` is the system default.
    mic: Option<String>,
    /// A silence notice was shown, per track (Me, Them): one each.
    silence_noticed: [bool; 2],
    /// An auto-stop has been announced to the UI (and not cancelled).
    stop_announced: bool,
}

struct Coordinator {
    settings: Settings,
    current: CurrentSettings,
    deferred: Vec<(String, Recorded)>,
    self_exe: String,
    events: Sender<MeetingEvent>,
    meetings_dir: PathBuf,
    audio_key: Option<hark_crypto::AudioKey>,
    detector: Detector,
    active: Option<Active>,
    /// The app the open prompt is about.
    prompted: Option<String>,
    protected: Protection,
    /// Final passes waiting for a connection.
    retries: Retries,
    /// Notes rewrites, coalesced per meeting.
    refreshes: Refreshes,
    /// The last probe failed (logged once). Retried at each backstop poll,
    /// never at a deadline, so a persistent fault cannot spin this thread.
    probe_failing: bool,
}

impl Coordinator {
    fn run(mut self, rx: Receiver<Command>, watch_tx: Sender<Command>) {
        self.recover();
        let notification_pending = Arc::new(AtomicBool::new(false));
        let mut watcher = None;
        let mut watch_failed = false;
        let mut next_watch = Instant::now();
        let mut next_backstop = Instant::now();
        let mut next_cap = Instant::now() + CAP_EVERY;
        loop {
            let now = Instant::now();
            let watch_alive = watcher
                .as_ref()
                .is_some_and(hark_meeting::probe::ChangeWatcher::is_alive);
            if !watch_alive && now >= next_watch {
                watcher.take();
                let tx = watch_tx.clone();
                let pending = notification_pending.clone();
                match hark_meeting::probe::ChangeWatcher::start(move || {
                    // Several graph events can describe one mic transition.
                    // At most one undrained wakeup is enough for a fresh snapshot.
                    if !pending.swap(true, Ordering::AcqRel) {
                        let _ = tx.send(Command::DetectionChanged);
                    }
                }) {
                    Ok(started) => {
                        watcher = Some(started);
                        watch_failed = false;
                        log::info!("meeting detection: change notifications active");
                    }
                    Err(error) => {
                        if !watch_failed {
                            if error.kind() == std::io::ErrorKind::Unsupported {
                                // Windows and macOS: polling is the design, not a fault.
                                log::info!(
                                    "meeting detection: polling every {} ms",
                                    detect::POLL_MS
                                );
                            } else {
                                log::warn!(
                                    "meeting change notifications unavailable ({error}); using polling"
                                );
                            }
                        }
                        watch_failed = true;
                    }
                }
                next_watch = now + WATCH_RETRY;
            }
            let mut wait = detection_wait(
                next_backstop.saturating_duration_since(now),
                self.observation_deadline(monotonic_ms()),
                self.active.is_some(),
            );
            if watcher.as_ref().is_none_or(|w| !w.is_alive()) {
                wait = wait.min(next_watch.saturating_duration_since(now));
            }
            let mut refresh = false;
            match rx.recv_timeout(wait) {
                Ok(Command::Shutdown) => break,
                Ok(Command::DetectionChanged) => {
                    notification_pending.store(false, Ordering::Release);
                    refresh = true;
                }
                Ok(cmd) => self.command(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.pump();
            let now = Instant::now();
            if refresh
                || now >= next_backstop
                || self.observation_deadline(monotonic_ms()) == Some(0)
            {
                self.detect();
            }
            if now >= next_backstop {
                let interval = if watcher.as_ref().is_some_and(|w| w.is_alive()) {
                    DETECT_BACKSTOP
                } else {
                    DETECT_FALLBACK
                };
                next_backstop = now + interval;
            }
            if self.active.is_some() && now >= next_cap {
                self.protected.enforce_cap(&self.events);
                next_cap = now + CAP_EVERY;
            }
        }
        // Retire the sender-holding watcher before closing capture and letting
        // this coordinator's completion channel disconnect. Only Linux has
        // one; elsewhere the stub owns nothing.
        #[cfg(target_os = "linux")]
        drop(watcher);
        // Quitting: keep what was recorded; the after-call work would outlive
        // the process, so it is skipped (the meeting keeps its live lines).
        if let Some(active) = self.active.take() {
            self.close(active, false);
        }
        self.retries.shutdown();
    }

    fn command(&mut self, cmd: Command) {
        match cmd {
            // The receive loop handles these before dispatching UI commands.
            Command::DetectionChanged | Command::Shutdown => {}
            Command::StartManual => self.start(Trigger::Manual, None),
            Command::Stop => {
                if let Some(active) = self.active.take() {
                    self.detector.stopped();
                    self.close(active, true);
                }
            }
            Command::Rerun {
                id,
                audio_ms,
                allow_replace,
            } => {
                if !self.protected.begin(&id) {
                    // A scheduled retry or a startup refinish holds it: the
                    // page did not know, and is waiting for an answer.
                    let _ = self.events.send(MeetingEvent::ReprocessFinished {
                        id,
                        error: Some(
                            "Hark is already transcribing this recording. The transcript \
                             appears here when it is done."
                                .into(),
                        ),
                    });
                    return;
                }
                // Speaker numbers are about to mean different people: a
                // rewrite from before the re-run must never land after it.
                self.refreshes.cancel(&id);
                super::rerun::spawn(super::rerun::Job {
                    id,
                    audio_ms,
                    allow_replace,
                    root: self.meetings_dir.clone(),
                    audio_key: self.audio_key.clone(),
                    settings: self.settings.clone(),
                    events: self.events.clone(),
                    protected: self.protected.clone(),
                    refreshes: self.refreshes.clone(),
                });
            }
            Command::RefreshNotes(request) => {
                self.refreshes
                    .request(*request, &self.settings, &self.events)
            }
            Command::Toggle => {
                // Decide on this thread's current state, not an asynchronously
                // repainted UI status. Repeated physical presses serialize.
                if self.active.is_some() {
                    self.command(Command::Stop);
                } else if self.settings.meeting.enabled {
                    self.start(Trigger::Manual, None);
                }
            }
            Command::Answer(answer) => {
                if !self.detector.is_prompting() || self.prompted.is_none() {
                    return;
                }
                self.detector.answer(answer);
                let app = self.prompted.take();
                if answer == Answer::Start {
                    self.start(Trigger::Ask, app);
                }
            }
            Command::Settings(settings) => {
                self.detector
                    .set_config(detect_config(&settings, &self.self_exe));
                if !self.detector.is_prompting() && self.prompted.take().is_some() {
                    let _ = self.events.send(MeetingEvent::PromptRetracted);
                }
                self.retries.settings_changed();
                self.settings = (*settings).clone();
                if self.settings.meeting.enabled {
                    for (id, recorded) in std::mem::take(&mut self.deferred) {
                        self.refinish(&id, recorded);
                    }
                }
            }
        }
    }

    /// A detected meeting still needs auto-stop if detection is turned off
    /// while the call is running.
    fn needs_probe(&self) -> bool {
        let watching =
            self.settings.meeting.enabled && self.settings.meeting.auto_detect != AutoDetect::Off;
        watching || self.active.as_ref().is_some_and(|a| a.detected)
    }

    fn observation_deadline(&self, now_ms: u64) -> Option<u64> {
        if self.probe_failing || !self.needs_probe() {
            return None;
        }
        self.detector.next_observation_in_ms(now_ms)
    }

    fn detect(&mut self) {
        if !self.needs_probe() {
            return;
        }
        let snapshot = match hark_meeting::probe::snapshot() {
            Ok(s) => {
                if std::mem::take(&mut self.probe_failing) {
                    log::info!("meeting detection: probe working again");
                }
                s
            }
            // Core Audio refuses while the Windows audio service restarts (a
            // driver update, a Bluetooth headset): retry at the next poll.
            Err(e) => {
                if !self.probe_failing {
                    log::warn!("meeting detection probe failed ({e}); retrying");
                }
                self.probe_failing = true;
                return;
            }
        };
        let now_ms = monotonic_ms();
        match self.detector.observe(&snapshot, now_ms) {
            Verdict::None => {}
            Verdict::Prompt(app) => {
                log::info!("meeting detected: {app} (asking)");
                self.prompted = Some(app.clone());
                let name = app_display_name(&app);
                let _ = self.events.send(MeetingEvent::Prompt { app, name });
            }
            Verdict::Retract => {
                self.prompted = None;
                let _ = self.events.send(MeetingEvent::PromptRetracted);
            }
            Verdict::Start(app) => {
                log::info!("meeting detected: {app} (starting)");
                self.start(Trigger::Auto, Some(app));
            }
            Verdict::Stop => {
                log::info!("meeting app released the mic; stopping");
                if let Some(active) = self.active.take() {
                    self.close(active, true);
                }
            }
        }
        self.announce_pending_stop(now_ms);
    }

    /// Tell the UI once when the detected app lets go of the mic (and when it
    /// takes it back), so hanging up visibly leads to the notes stopping.
    fn announce_pending_stop(&mut self, now_ms: u64) {
        let pending = self.detector.stop_pending_ms(now_ms);
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let Some(app) = &active.app_name else {
            return;
        };
        let id = &active.recorder.id;
        match (pending, active.stop_announced) {
            (Some(ms), false) => {
                active.stop_announced = true;
                let at_ms = jiff::Timestamp::now().as_millisecond() + ms as i64;
                log::info!("meeting {id}: {app} released the mic; stopping in {ms} ms");
                let _ = self.events.send(MeetingEvent::AutoStopPending {
                    id: id.clone(),
                    at_ms,
                    app: app.clone(),
                });
            }
            (None, true) => {
                active.stop_announced = false;
                log::info!("meeting {id}: the app took the mic back; not stopping");
                let _ = self
                    .events
                    .send(MeetingEvent::AutoStopCancelled { id: id.clone() });
            }
            _ => {}
        }
    }

    fn start(&mut self, trigger: Trigger, app: Option<String>) {
        if self.active.is_some()
            || !self.settings.meeting.enabled
            || !self.current.get().meeting.enabled
        {
            return;
        }
        let app = if trigger == Trigger::Manual {
            let (verdict, adopted) = self.detector.started_manually();
            if verdict == Verdict::Retract {
                self.prompted = None;
                let _ = self.events.send(MeetingEvent::PromptRetracted);
            }
            if let Some(adopted) = &adopted {
                log::info!(
                    "manual meeting adopts the {adopted} call: it stops when that call ends"
                );
            }
            adopted
        } else {
            app
        };
        // Both devices are chosen here only: a running meeting never swaps,
        // even if the call app changes device mid-call.
        let loopback = self.loopback_target(trigger, app.as_deref());
        let mic_device = self.mic_device(app.as_deref());
        let (session, action) = advance(SessionState::Idle, Event::Start);
        debug_assert_eq!(action, Action::StartCapture);

        let id = new_meeting_id(&self.meetings_dir);
        let dir = self.meetings_dir.join(&id);
        let started_ms = jiff::Timestamp::now().as_millisecond();
        // Wait for capture to start before promising that audio is kept.
        let mut notices = Vec::new();
        let (engine, provider_label) = self.live_engine(&mut notices, hark_keychain::resolve_key);
        let live = match engine {
            Some(engine) => {
                let corrector =
                    hark_spellbook::Corrector::new(&self.settings.spellbook.corrector_entries());
                match live::spawn(id.clone(), engine, corrector, self.events.clone()) {
                    Ok(live) => Some(live),
                    Err(e) => {
                        notices.push(e);
                        None
                    }
                }
            }
            None => None,
        };
        let jobs = live.as_ref().map(|l| l.jobs.clone());
        match Recorder::start(
            id.clone(),
            dir,
            |seconds| hark_audio::start(seconds, mic_device.clone()).map_err(|e| e.to_string()),
            |seconds| {
                hark_audio::start_process_loopback(loopback, seconds).map_err(|e| e.to_string())
            },
            self.settings.meeting.echo_cancellation,
            jobs,
            ChunkParams {
                silence_rms: self.settings.audio.silence_rms,
                ..ChunkParams::default()
            },
            self.audio_key.clone(),
        ) {
            Ok((recorder, device_notices)) => {
                log::info!(
                    "meeting {id} started ({}; system audio: {})",
                    trigger.label(),
                    recorder.has_system_audio()
                );
                self.protected.begin(&id);
                if let Err(e) = std::fs::write(recorder.dir.join(FINISHING_MARKER), b"") {
                    // Costs only the re-finish after a crash; recording goes on.
                    log::warn!("meeting {id}: finishing marker not written ({e})");
                }
                let _ = self.events.send(MeetingEvent::Started(StartedMeeting {
                    id: id.clone(),
                    started_ms,
                    trigger,
                    app: app.clone(),
                    stt_provider: provider_label,
                    system_audio: recorder.has_system_audio(),
                }));
                for text in notices.into_iter().chain(device_notices) {
                    self.notice(Some(&id), text);
                }
                self.active = Some(Active {
                    recorder,
                    session,
                    live,
                    detected: app.is_some(),
                    app_name: app.as_deref().map(app_display_name),
                    app,
                    mic: mic_device,
                    silence_noticed: [false; 2],
                    stop_announced: false,
                });
            }
            Err(detail) => {
                let (_, action) = advance(session, Event::Fail(hark_meeting::Failure::Capture));
                debug_assert_eq!(action, Action::ReleaseCapture);
                log::error!("meeting could not start: {detail}");
                self.detector.stopped();
                let _ = self.events.send(MeetingEvent::Failed { id: None, detail });
            }
        }
    }

    /// What transcribes the live chunks, and the label stored with the
    /// meeting. `None` engine = no live transcript (setting off, or no key).
    fn live_engine(
        &self,
        notices: &mut Vec<String>,
        resolve: impl FnOnce(&str) -> Result<String, hark_keychain::KeyError>,
    ) -> (Option<Engine>, String) {
        let label = self.settings.provider.kind.label().to_string();
        if !self.settings.meeting.live_transcript {
            return (None, label);
        }
        if !self.settings.local_stt.mode.uses_cloud() {
            return (
                Some(Engine::Local(Box::new(self.settings.clone()))),
                "local".to_string(),
            );
        }
        let built = resolve(&label)
            .map_err(|e| e.to_string())
            .and_then(|key| {
                // The batch route, as dictation's fallback uses: a chunk is a
                // finished clip, never a live session, and OpenAI's Live
                // transcribe toggle does not apply to it.
                crate::meeting_chunk_config(&self.settings, key).map_err(|e| e.to_string())
            })
            .and_then(|cfg| {
                let client = hark_stt::shared_client().map_err(|e| e.to_string())?;
                hark_stt::build_meeting_chunks(&cfg, client).map_err(|e| e.to_string())
            });
        match built {
            Ok(provider) if self.settings.local_stt.mode == hark_config::LocalMode::Fallback => (
                Some(Engine::CloudWithRescue(
                    provider,
                    Box::new(self.settings.clone()),
                )),
                label,
            ),
            Ok(provider) => (Some(Engine::Cloud(provider)), label),
            Err(e) => {
                notices.push(format!(
                    "No live transcript for this meeting ({e}). The audio is still recorded."
                ));
                (None, label)
            }
        }
    }

    fn pump(&mut self) {
        let Some(active) = &mut self.active else {
            return;
        };
        match active.recorder.pump() {
            Ok(lost) => {
                let id = active.recorder.id.clone();
                let empty = active.recorder.is_empty();
                let silent = active.recorder.take_silences();
                for track in lost {
                    log::warn!("meeting {id}: {:?} track lost", track.channel);
                    self.notice(Some(&id), track.detail);
                }
                for channel in silent {
                    self.silence(channel);
                }
                if empty {
                    self.command(Command::Stop);
                }
            }
            Err(e) => {
                let id = active.recorder.id.clone();
                log::error!("meeting {id}: recording failed ({e}); stopping");
                self.notice(
                    Some(&id),
                    format!("Recording stopped: {e}. Everything up to here is kept."),
                );
                self.command(Command::Stop);
            }
        }
    }

    /// Stop capture and hand the meeting to a finisher (or, at quit, just
    /// close it).
    fn close(&mut self, active: Active, finish_it: bool) {
        let Active {
            recorder,
            session,
            live,
            detected,
            ..
        } = active;
        let (session, action) = advance(session, Event::Stop);
        debug_assert_eq!(action, Action::Finalize);
        let id = recorder.id.clone();
        let dir = recorder.dir.clone();
        let ended_ms = jiff::Timestamp::now().as_millisecond();
        // Close the spools first: the recorder drops its sender to the live
        // transcriber, which then drains its queue and exits.
        let recorded = match recorder.stop() {
            Ok(r) => {
                log::info!(
                    "meeting {id} stopped (detected: {detected}; {} + {} samples)",
                    r.me_samples,
                    r.them_samples
                );
                Some(r)
            }
            Err(e) => {
                log::error!("meeting {id}: closing the recording failed ({e})");
                self.notice(Some(&id), "Hark could not finish saving the recording. Its ending may be missing. Hark will try to recover the saved audio.".into());
                None
            }
        };
        let _ = self.events.send(MeetingEvent::Stopped {
            id: id.clone(),
            ended_ms,
        });
        let (jobs, thread, transcript) = match live {
            Some(l) => (Some(l.jobs), Some(l.thread), l.transcript),
            None => (None, None, Arc::new(Mutex::new(Transcript::new()))),
        };
        // The recorder held the other sender clone; this one goes too.
        drop(jobs);
        if !finish_it {
            return;
        }
        finish::spawn(FinishJob {
            id,
            dir,
            recorded,
            live: thread,
            transcript,
            settings: Box::new(self.settings.clone()),
            events: self.events.clone(),
            protected: self.protected.clone(),
            session,
            retries: self.retries.queue(),
            audio_key: self.audio_key.clone(),
        });
    }

    fn notice(&self, id: Option<&str>, text: String) {
        let _ = self.events.send(MeetingEvent::Notice {
            id: id.map(str::to_string),
            text,
        });
    }
}

fn detection_wait(backstop: Duration, deadline_ms: Option<u64>, recording: bool) -> Duration {
    let wait = deadline_ms
        .map(Duration::from_millis)
        .map_or(backstop, |deadline| deadline.min(backstop));
    if recording {
        wait.min(DRAIN_EVERY)
    } else {
        wait
    }
}

fn detect_config(settings: &Settings, self_exe: &str) -> DetectConfig {
    let m = &settings.meeting;
    DetectConfig {
        mode: match (m.enabled, m.auto_detect) {
            (false, _) | (_, AutoDetect::Off) => DetectMode::Off,
            (true, AutoDetect::Ask) => DetectMode::Ask,
            (true, AutoDetect::Auto) => DetectMode::Auto,
        },
        apps: m
            .detect_apps
            .clone()
            .unwrap_or_else(|| detect::DEFAULT_APPS.iter().map(|s| s.to_string()).collect()),
        auto_stop_after_ms: m.auto_stop_after_ms(),
        self_exe: self_exe.to_string(),
    }
}

/// A folder-safe id from the local start time, unique within `dir`.
fn new_meeting_id(dir: &std::path::Path) -> String {
    unique_in(
        dir,
        &jiff::ZonedDateTime::now()
            .strftime("%Y%m%d-%H%M%S")
            .to_string(),
    )
}

/// `base`, or `base-2`, `base-3`, ...: the first name not already in `dir`.
fn unique_in(dir: &std::path::Path, base: &str) -> String {
    let mut id = base.to_string();
    let mut n = 2;
    while dir.join(&id).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Milliseconds on a monotonic clock, for the detector.
fn monotonic_ms() -> u64 {
    use std::sync::OnceLock;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

#[cfg(test)]
mod tests;
