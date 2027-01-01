//! Hark dictation pipeline: the worker-thread state machine that glues
//! audio capture, push-to-talk edges, cloud STT, and injection.
//!
//! `run(settings, api_key, events)` spawns the three worker threads (audio
//! capture, keyboard hook, pipeline worker) and returns a handle; the
//! calling thread stays free. The `events` sender carries advisory
//! [`PipelineEvent`]s toward the UI: sends are non-blocking and a
//! disconnected receiver is ignored, so callers that do not care (hark-cli)
//! may drop the receiver immediately.

mod events;
mod foreground;
mod hands_free;
mod input;
mod lifecycle;
mod local;
pub mod meeting;
mod plan;
mod retry;
mod route;
mod state;
mod stream;
mod worker;

pub use events::{DictationRecord, FailStage, PipelineEvent};
pub use foreground::{can_see_apps, next_app};
pub use hark_audio::LevelMeter;
#[cfg(target_os = "linux")]
pub use hark_inject::release_x11_clipboard;
pub use input::DictationInput;
pub use plan::{cleanup_config, text_provider};
pub use retry::should_retry;
pub use route::{batch_stt_route, meeting_chunk_config, provider_config, stt_route};
pub use state::{advance, Action, Event, PipelineState};

use hands_free::HandsFree;
use hark_config::Settings;
use hark_stt::SttError;
use plan::{
    batch_adapter, build_cleanup, build_editor, build_expander, build_local, inject_settings,
    live_adapter, speech_prewarm_url, window_params,
};
use route::fallback_config;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

/// How long shutdown waits for the worker to finish the dictation it is in.
///
/// Long enough for one that is about to land: release to injected text
/// measured under a second, and injection itself restores the clipboard it
/// borrowed, which is worth letting complete. Not long enough to sit out a
/// stuck provider. Joining without a bound held the UI thread — on quit, and on
/// every settings save — for as long as a stalled request took: 15 s in one
/// user's log, with a relaunch in the meantime finding the old instance still
/// holding the single-instance lock.
const WORKER_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error(transparent)]
    Hotkey(#[from] hark_hotkey::HotkeyError),
    #[error(transparent)]
    Capture(#[from] hark_audio::CaptureError),
    #[error(transparent)]
    Stt(#[from] SttError),
    #[error("invalid configuration: {0}")]
    Config(String),
}

/// The running pipeline. Dropping it shuts everything down in order: the
/// hotkey listener stops (closing the event channel), the worker drains and
/// exits, and the capture stream stops with its handle.
pub struct PipelineHandle {
    // Declaration order is load-bearing for Drop: listener first (closes the
    // channel), then the worker join, then capture.
    listener: Option<hark_hotkey::ListenerHandle>,
    worker: Option<std::thread::JoinHandle<()>>,
    /// Disconnects when the worker returns (or unwinds); never carries a value.
    worker_done: mpsc::Receiver<()>,
    /// Live mic-level meter, cloned from the capture handle. Advisory UI data
    /// (the recording overlay's audio-reactive pulse); reading it never
    /// touches the audio path.
    level: Arc<LevelMeter>,
    /// True exactly while a dictation is capturing audio.
    recording: Arc<AtomicBool>,
    control: Arc<lifecycle::RunControl>,
    last_text: lifecycle::LastText,
    /// Recovery requests onto the worker's input channel. Taken and dropped
    /// first in `Drop`: while this sender lives the worker's `recv` cannot
    /// disconnect, and the join below would wait out its whole grace.
    commands: Option<mpsc::Sender<input::WorkerInput>>,
    _capture: hark_audio::CaptureHandle,
}

impl PipelineHandle {
    /// Ask the worker to transcribe again the one clip it kept after a failed
    /// transcription. Fire and forget: the answer arrives as
    /// [`PipelineEvent::Recovered`] (text, never pasted), or as
    /// `Failed` + [`PipelineEvent::ClipHeld`] when it fails or the worker is
    /// busy, or as `ClipHeld { held: false }` when there is nothing to retry.
    pub fn retry_held_clip(&self) {
        self.send_command(input::WorkerInput::RetryHeld);
    }

    /// Drop the held clip. No reply: the UI has already let go of it.
    pub fn dismiss_held_clip(&self) {
        self.send_command(input::WorkerInput::DismissHeld);
    }

    /// Forget the cached last dictation text (for example after clearing
    /// History).
    pub fn clear_last_text(&self) {
        // A restart can cancel the worker before it reads the command.
        self.last_text.set(None);
        self.send_command(input::WorkerInput::ClearLastText);
    }

    /// Stop with the same bounded wait as Drop, then return the paste-last
    /// slot without depending on the UI event pump having caught up.
    pub fn stop_and_last_text(self) -> Option<String> {
        let last_text = self.last_text.clone();
        drop(self);
        last_text.get()
    }

    /// Includes an admitted hold or clipboard transaction whose UI events
    /// have yet to arrive. Used to defer an update restart.
    pub fn has_active_cycle(&self) -> bool {
        self.control.has_active_cycle()
    }

    /// Whether the worker is preserving a failed dictation for recovery.
    pub fn has_held_clip(&self) -> bool {
        self.control.has_held_clip()
    }

    /// Reserve an idle run for immediate replacement. A successful call
    /// cancels the run and closes admission. Drop the handle after success.
    /// An admitted cycle or a clip still available for retry prevents this.
    #[must_use]
    pub fn try_retire_if_idle(&self) -> bool {
        self.control.try_retire_if_idle()
    }

    fn send_command(&self, command: input::WorkerInput) {
        if let Some(commands) = &self.commands {
            // Only fails once the worker is gone, when there is nothing to ask.
            let _ = commands.send(command);
        }
    }

    /// Hand the settings recorder the listener's raw key stream. The hook stays
    /// exactly where it is — the pipeline is not stopped and no second hook is
    /// installed — so recording rides the code path dictation already proves
    /// works, backed up by a scanner that reads real key state. `None` if there
    /// is no listener to tap.
    pub fn arm_capture(&self) -> Option<std::sync::Arc<hark_hotkey::CaptureTap>> {
        self.listener.as_ref()?.arm_capture()
    }

    /// Give the stream back to the chord tracker.
    pub fn disarm_capture(&self) {
        if let Some(listener) = self.listener.as_ref() {
            listener.disarm_capture();
        }
    }

    /// Drain the edges either source has produced since the last call.
    pub fn drain_capture(&self, f: impl FnMut(hark_hotkey::CaptureEvent)) {
        if let Some(listener) = self.listener.as_ref() {
            listener.drain_capture(f);
        }
    }

    /// The live input-level meter for UI feedback. Cheap to clone.
    pub fn level_meter(&self) -> Arc<LevelMeter> {
        self.level.clone()
    }

    /// Whether a dictation is capturing right now — the same fact
    /// [`PipelineEvent::Recording`] carries, published as state instead of as
    /// an event.
    ///
    /// The event lane is the truth for anything that has to *react* (status,
    /// tray, history). This exists for the one consumer that must be able to
    /// read the answer without a UI pass having happened: the recording
    /// overlay, which is a second OS window painting on its own schedule and
    /// which must be able to take itself off screen the moment a dictation
    /// ends, even when the main window has not yet run the pass that would
    /// retire it. Cheap to clone, relaxed on both ends: like the level meter,
    /// this is advisory UI state, never ordered against the audio.
    pub fn recording_flag(&self) -> Arc<AtomicBool> {
        self.recording.clone()
    }
}

impl Drop for PipelineHandle {
    fn drop(&mut self) {
        self.control.cancel();
        drop(self.commands.take());
        // Stop the hook thread; its exit drops the sender, which ends the
        // worker's receive loop.
        drop(self.listener.take());
        if let Some(w) = self.worker.take() {
            if !join_within(w, &self.worker_done, WORKER_SHUTDOWN_GRACE) {
                // A late provider result cannot start further work or inject.
                // An already admitted paste may finish restoring its clipboard.
                log::warn!(
                    "pipeline worker still inside a dictation after {} ms; not waiting for it",
                    WORKER_SHUTDOWN_GRACE.as_millis()
                );
            }
        }
        // _capture drops last, stopping the audio stream.
    }
}

/// Join `worker` if it finishes within `grace`, else leave it running.
/// `done` must be the receiver whose sender the thread drops on exit. Returns
/// whether the thread was joined.
fn join_within(
    worker: std::thread::JoinHandle<()>,
    done: &mpsc::Receiver<()>,
    grace: Duration,
) -> bool {
    match done.recv_timeout(grace) {
        Err(mpsc::RecvTimeoutError::Timeout) => false,
        // Disconnected: the thread has returned, so this join is immediate.
        _ => {
            let _ = worker.join();
            true
        }
    }
}

/// Build and start the whole pipeline: shared HTTP client, provider adapter,
/// continuous audio capture, the keyboard hook, and the worker thread.
/// Blocks only until the pieces are up (the pre-warm requests run on threads
/// of their own, so neither startup nor the first key press waits for them).
pub fn run(
    settings: &Settings,
    api_key: String,
    events: mpsc::Sender<PipelineEvent>,
) -> Result<PipelineHandle, PipelineError> {
    run_inner(settings, api_key, events, None, None)
}

/// Start dictation with an externally owned shortcut source. The desktop app
/// uses this to share one hook with meetings and paste-last, even when
/// dictation is unavailable. `initial_last_text` seeds the paste-last slot so
/// it survives restarts and settings saves.
/// The caller must close the input sender before dropping the returned handle.
pub fn run_with_input(
    settings: &Settings,
    api_key: String,
    events: mpsc::Sender<PipelineEvent>,
    input: mpsc::Receiver<DictationInput>,
    initial_last_text: Option<String>,
) -> Result<PipelineHandle, PipelineError> {
    run_inner(settings, api_key, events, Some(input), initial_last_text)
}

fn run_inner(
    settings: &Settings,
    api_key: String,
    events: mpsc::Sender<PipelineEvent>,
    input: Option<mpsc::Receiver<DictationInput>>,
    initial_last_text: Option<String>,
) -> Result<PipelineHandle, PipelineError> {
    let chord = hark_hotkey::PttChord::parse(&settings.hotkey.ptt_key)
        .map_err(hark_hotkey::HotkeyError::from)?;
    let client = hark_stt::shared_client()?;
    // Before provider_config consumes the key: the inherit path reuses it.
    let cleanup = build_cleanup(settings, client.clone(), &api_key);
    let editor = build_editor(settings, client.clone());
    let provider_cfg = provider_config(settings, api_key)?;
    // The streaming adapter keeps `provider_cfg`; the batch one, which
    // carries every dictation the stream does not, takes the batch route.
    let fallback_cfg = fallback_config(&settings.provider, &provider_cfg);
    if fallback_cfg.kind != provider_cfg.kind {
        log::info!(
            "{} streams to {}; a dictation the stream cannot carry goes to batch {}",
            provider_cfg.label,
            provider_cfg.model,
            fallback_cfg.model
        );
    }
    let prewarm_url = speech_prewarm_url(&fallback_cfg, cleanup.any());

    let local = build_local(settings);
    let mode = settings.local_stt.mode;

    let local_ready = local.as_ref().is_some_and(|p| p.is_ready());
    let provider = batch_adapter(
        &settings.local_stt,
        local_ready,
        &fallback_cfg,
        client.clone(),
    )?;

    let window = window_params(&settings.audio);
    let (capture, consumer) = hark_audio::start(
        hark_audio::window::ring_seconds(&window),
        settings.audio.input_device.clone(),
    )?;
    let sample_rate = capture.sample_rate();
    let level = capture.level_meter();
    let discontinuities = capture.discontinuities();
    log::info!(
        "capture live at {sample_rate} Hz; ptt chord: {chord}; provider: {}",
        provider_cfg.label
    );

    let (listener, ptt_rx) = match input {
        Some(input) => (None, input),
        None => {
            let paste_last = settings
                .effective_paste_last_chord()
                .map_err(|e| PipelineError::Config(e.to_string()))?;
            let edit = settings
                .effective_edit_chord()
                .map_err(|e| PipelineError::Config(e.to_string()))?;
            let (shortcut_tx, shortcut_rx) = mpsc::channel();
            let listener = hark_hotkey::spawn_shared_listener(
                hark_hotkey::Shortcuts {
                    dictation: chord,
                    swallow_locks: settings.hotkey.swallow_lock_keys,
                    meeting: None,
                    paste_last,
                    edit,
                    escape: settings.hotkey.hands_free,
                },
                shortcut_tx,
            )?;
            let (dict_tx, dict_rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("hark-standalone-shortcuts".into())
                .spawn(move || {
                    for ev in shortcut_rx {
                        let mapped = match ev {
                            hark_hotkey::ShortcutEvent::Dictation(e) => DictationInput::Ptt(e),
                            hark_hotkey::ShortcutEvent::PasteLast => DictationInput::PasteLast,
                            hark_hotkey::ShortcutEvent::Edit(e) => DictationInput::Edit(e),
                            hark_hotkey::ShortcutEvent::Escape => DictationInput::Escape,
                            hark_hotkey::ShortcutEvent::MeetingToggle => continue,
                        };
                        if dict_tx.send(mapped).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|e| PipelineError::Config(format!("cannot route shortcuts: {e}")))?;
            (Some(listener), dict_rx)
        }
    };

    let recording = Arc::new(AtomicBool::new(false));
    let control = Arc::new(lifecycle::RunControl::default());
    let last_text = lifecycle::LastText::default();
    last_text.set(initial_last_text.filter(|t| !t.is_empty()));
    let hands_free = HandsFree::new(settings.hotkey.hands_free, window.max_hold_s);
    let (ptt_rx, commands) =
        input::route(ptt_rx, consumer.reader(), hands_free, control.clone())
            .map_err(|e| PipelineError::Config(format!("cannot start dictation input: {e}")))?;
    let w = worker::Worker {
        consumer,
        sample_rate,
        window,
        inject: inject_settings(&settings.inject),
        provider,
        // Only ever consulted while a key is held; a provider without a
        // streaming path simply leaves this None and nothing changes.
        live: live_adapter(mode, &provider_cfg, hark_stt::build_live),
        cloud_label: provider_cfg.label.clone(),
        local,
        corrector: hark_spellbook::Corrector::new(&settings.spellbook.corrector_entries()),
        expander: build_expander(&settings.invocations),
        cleanup,
        editor,
        prewarm_url,
        client,
        stream_model: provider_cfg.model.clone(),
        batch_model: fallback_cfg.model.clone(),
        strip_single_word_period: settings.output.strip_single_word_period,
        track_apps: settings.insights.track_apps,
        events,
        recording: recording.clone(),
        control: control.clone(),
        discontinuities,
        held: None,
        last_text: last_text.clone(),
    };
    let (done_tx, worker_done) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("hark-pipeline-worker".to_string())
        .spawn(move || {
            // Dropped on return and on unwind alike, which is the signal.
            let _done: mpsc::Sender<()> = done_tx;
            worker::run(w, ptt_rx)
        })
        .expect("spawning the worker thread cannot fail");

    Ok(PipelineHandle {
        listener,
        worker: Some(worker),
        worker_done,
        level,
        recording,
        control,
        last_text,
        commands: Some(commands),
        _capture: capture,
    })
}

#[cfg(test)]
mod tests;
