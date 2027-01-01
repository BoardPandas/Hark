//! The held clip: one dictation's audio kept in memory after its
//! transcription failed for good, and the retry the UI can ask for.

use super::engines::transcribe_clip;
use super::record::{build_record, RecordParts};
use super::shape::shape_transcript;
use super::Worker;
use crate::events::{FailStage, PipelineEvent};
use crate::state::PipelineState;
use std::time::Instant;

/// A dictation's audio, held after transcription failed. Dropped when a later
/// dictation or a retry succeeds, when the user dismisses it, and when the
/// pipeline stops (the worker owns it, so its thread ending frees it). Gated,
/// empty, abandoned and audio-assembly failures never produce one: there is
/// nothing worth transcribing again.
pub(crate) struct HeldClip {
    /// The clip as it went to the engines: 16 kHz mono, already normalised.
    pub(super) samples: Vec<f32>,
    pub(super) audio_ms: u64,
    /// The app it was aimed at, when Hark looked: a retry uses its voice.
    pub(super) app: Option<String>,
}

impl Worker {
    /// Publish before the cycle is released, even if the UI has yet to
    /// receive the failed transcription or its ClipHeld notification.
    pub(super) fn set_held(&mut self, clip: Option<HeldClip>) {
        self.control.set_clip_held(clip.is_some());
        self.held = clip;
    }
}

/// The UI asked to retry the held clip. Honoured only when the worker is idle
/// and no hold is queued: a retry blocks the worker for as long as a
/// transcription takes, and it must never race a dictation for the cycle.
/// Always answers with an event, so the UI's busy state cannot stick.
pub(super) fn retry_requested(worker: &mut Worker, state: PipelineState) {
    let events = worker.events.clone();
    // Keep the held bit set while borrowing the audio for a retry.
    let Some(clip) = worker.held.take() else {
        worker.set_held(None);
        let _ = events.send(PipelineEvent::ClipHeld { held: false });
        return;
    };
    if !matches!(state, PipelineState::Idle) || !worker.control.start_cycle() {
        worker.set_held(Some(clip));
        log::info!("retry of the held clip declined: a dictation is in progress");
        let _ = events.send(PipelineEvent::ClipHeld { held: true });
        return;
    }
    // The chord is refused until this finishes; without this the pill and
    // footer would say "ready" while a press does nothing.
    let _ = events.send(PipelineEvent::Processing);
    let attempt =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| retry_clip(worker, &clip)));
    let recovered = match attempt {
        Ok(recovered) => recovered,
        Err(_) => {
            log::error!("retry of the held clip panicked; the clip is kept");
            let _ = events.send(PipelineEvent::Failed {
                stage: FailStage::Internal,
                detail: "the retry failed unexpectedly".to_string(),
            });
            false
        }
    };
    if !recovered && !worker.control.is_cancelled() {
        worker.set_held(Some(clip));
        let _ = events.send(PipelineEvent::ClipHeld { held: true });
    } else {
        worker.set_held(None);
    }
    worker.control.finish_cycle();
}

/// Run the held clip through transcribe -> spellbook -> invocation -> cleanup
/// and deliver the text as a record that was NOT pasted. The user asked from
/// Hark's own window, so the cursor is no longer where the dictation was
/// aimed; pasting now would put the words in the wrong place. Returns whether
/// text was produced (the clip is then spent).
fn retry_clip(worker: &mut Worker, clip: &HeldClip) -> bool {
    let started = Instant::now();
    let events = worker.events.clone();
    let fail = |stage: FailStage, detail: String| {
        let _ = events.send(PipelineEvent::Failed { stage, detail });
    };
    if worker.control.is_cancelled() {
        return false;
    }
    let wav = if worker.provider.is_some() {
        hark_stt::wav::encode_wav_16k_mono(&clip.samples)
    } else {
        Vec::new()
    };
    // One cloud attempt, then the on-device fallback: the worker refuses
    // push-to-talk for as long as this runs, and the clip already failed a
    // full attempt-plus-retry once.
    let outcome = match transcribe_clip(worker, &clip.samples, &wav, false, false) {
        Ok(outcome) => outcome,
        Err(_) if worker.control.is_cancelled() => return false,
        Err(e) => {
            log::error!("retry transcription failed: {e}");
            fail(FailStage::transcription(&e), e.to_string());
            return false;
        }
    };
    if worker.control.is_cancelled() {
        return false;
    }
    if outcome.transcript.text.trim().is_empty() {
        log::info!("retry returned an empty transcript");
        fail(
            FailStage::EmptyTranscript,
            "the provider returned an empty transcript".to_string(),
        );
        return false;
    }
    let plan = worker.cleanup.for_app(clip.app.as_deref());
    let Some(shaped) = shape_transcript(worker, plan, &outcome.transcript) else {
        return false;
    };
    let record = build_record(
        worker,
        RecordParts {
            transcript: outcome.transcript,
            cleaned: shaped.cleaned,
            fired: shaped.fired,
            pass_one_replacements: shaped.pass_one_replacements,
            provider_cleaned: shaped.provider_cleaned,
            source: outcome.source,
            delivered_by_stream: false,
            audio_ms: clip.audio_ms,
            total_ms: started.elapsed().as_millis() as u64,
            app: clip.app.clone(),
        },
    );
    if !record.final_text.is_empty() {
        worker.last_text.set(Some(record.final_text.clone()));
    }
    log::info!(
        "held clip recovered: {} chars; not pasted",
        record.final_text.chars().count()
    );
    let _ = events.send(PipelineEvent::Recovered(Box::new(record)));
    true
}
