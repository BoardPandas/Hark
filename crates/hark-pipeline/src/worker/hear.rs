//! From a finished hold to its words: assemble the clip, gate it, and take the
//! transcript from the live stream or the batch engines.

use super::engines::transcribe_clip;
use super::Worker;
use crate::events::FailStage;
use crate::local::Source;
use crate::stream::{BatchReason, LiveTurn};
use hark_audio::AudioClip;
use hark_stt::{SttError, Transcript};
use std::time::Instant;

/// The press and release, as absolute sample indices.
#[derive(Clone, Copy)]
pub(super) struct Hold {
    pub(super) down_abs: u64,
    pub(super) up_abs: u64,
}

/// A hold's words and the engine that heard them.
pub(super) struct Heard {
    pub(super) transcript: Transcript,
    pub(super) source: Source,
    pub(super) delivered_by_stream: bool,
}

/// The hold's audio, or the stage and detail to report when there is nothing
/// in it to transcribe.
pub(super) fn assemble(worker: &Worker, hold: Hold) -> Result<AudioClip, (FailStage, String)> {
    match hark_audio::assemble_window(
        &worker.consumer,
        worker.sample_rate,
        hold.down_abs,
        hold.up_abs,
        &worker.window,
    ) {
        Ok(hark_audio::Assembled::Clip(clip)) => Ok(clip),
        Ok(hark_audio::Assembled::Gated(verdict)) => {
            // Report WHICH gate fired: a tap is the user's own doing and needs
            // no response, while "we heard nothing" may mean their microphone
            // is misconfigured and is worth offering help for.
            let (stage, detail) = match verdict {
                hark_audio::GateVerdict::TooShort => (FailStage::GatedTooShort, "hold too short"),
                // Speech never reaches here; treat it as too-quiet defensively
                // rather than inventing a third outcome.
                _ => (FailStage::GatedTooQuiet, "no speech detected"),
            };
            log::info!("dictation gated ({detail}); no request sent");
            Err((stage, detail.to_string()))
        }
        Err(e) => {
            log::error!("window assembly failed: {e}");
            Err((FailStage::Audio, e.to_string()))
        }
    }
}

/// `Ok(None)` when the run was retired partway, so the caller drops the work.
pub(super) fn hear(
    worker: &mut Worker,
    hold: Hold,
    clip: &AudioClip,
    live: LiveTurn,
) -> Result<Option<Heard>, SttError> {
    // Finish the live session first, when there is one: most of this window is
    // already uploaded, so all that remains is the tail plus the provider's
    // finalise. Only if that fails does the clip need a WAV at all.
    if worker.control.is_cancelled() {
        return Ok(None);
    }
    let streamed = live.into_pump(hold.up_abs).and_then(|p| {
        let (start_abs, end_abs) = hark_audio::window::window_bounds(
            hold.down_abs,
            hold.up_abs,
            worker.sample_rate,
            &worker.window,
        );
        let window_len = end_abs.saturating_sub(start_abs);
        let before_finish = p.sent();
        match p.finish(end_abs, clip.applied_gain) {
            Ok(transcript) => {
                log::info!(
                    "live stream: {:.0}% of the window was already uploaded at release; finalise took {} ms",
                    crate::stream::streamed_fraction(before_finish, window_len) * 100.0,
                    transcript.request_ms
                );
                Ok(transcript)
            }
            Err(e) => {
                log::warn!("live stream failed at finalise: {e}");
                Err(BatchReason::Failed)
            }
        }
    });

    if worker.control.is_cancelled() {
        return Ok(None);
    }

    let encode_started = Instant::now();
    let wav = match (&streamed, &worker.provider) {
        (Err(_), Some(_)) => hark_stt::wav::encode_wav_16k_mono(&clip.samples_16k),
        _ => Vec::new(),
    };
    log::debug!(
        "clip: {} samples at 16 kHz ({} bytes WAV, encoded in {} ms)",
        clip.samples_16k.len(),
        wav.len(),
        encode_started.elapsed().as_millis()
    );

    let delivered_by_stream = streamed.is_ok();
    let (source, transcript) = match streamed {
        Ok(transcript) => (Source::Cloud, transcript),
        Err(reason) => {
            // Expiration keeps the normal cloud-first order, but its replay
            // still spends the only retry, just as a failed stream's does.
            let live_failed = reason == BatchReason::Failed;
            let may_retry = reason == BatchReason::NoStream;
            match transcribe_clip(worker, &clip.samples_16k, &wav, live_failed, may_retry) {
                Ok(outcome) => (outcome.source, outcome.transcript),
                Err(_) if worker.control.is_cancelled() => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    };
    if worker.control.is_cancelled() {
        return Ok(None);
    }
    Ok(Some(Heard {
        transcript,
        source,
        delivered_by_stream,
    }))
}
