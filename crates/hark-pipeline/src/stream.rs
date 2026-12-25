//! Streaming-while-holding: feed the STT session as the user speaks.
//!
//! The batch path can only start uploading once the key is released, so the
//! whole clip sits between release and text. A live session is opened on
//! key-down instead and fed as the ring fills, leaving only the tail
//! outstanding at release.
//!
//! The stream is resampled straight from the device rate to whatever rate the
//! provider declares ([`LiveStt::input_rate`]): 16 kHz for Gemini Live, 24 kHz
//! for OpenAI's realtime API, which accepts nothing else. Going device -> 24 kHz
//! directly keeps the 8-12 kHz band a detour through the pipeline's 16 kHz
//! would have cut. The assembled clip the batch path uses stays 16 kHz.
//!
//! # This is an accelerator, never the spine
//!
//! Every failure here — no live adapter, a refused connection, a socket that
//! dies mid-hold, a reader that falls behind the ring — drops the pump and
//! lets the ordinary batch path run. That is safe precisely because the pump
//! reads the ring rather than consuming it: the worker still assembles the
//! same window afterwards, still runs the same gates, and still has every
//! sample to POST. A dictation is never lost to the optimisation, which is
//! the same fail-open rule cleanup follows.
//!
//! # What streaming cannot carry
//!
//! [`hark_audio::assemble_window`] normalizes the finished clip against its
//! own peak. That is unstreamable by construction — the peak is not known
//! until the clip exists — so streamed audio goes up at capture level. On a
//! quiet microphone the batch path would have applied a boost the live path
//! cannot, so `finish` logs the gain that was skipped, making a quiet-mic
//! accuracy gap visible rather than mysterious.

use hark_audio::resample::StreamResampler;
use hark_audio::ring::Consumer;
use hark_audio::{window, WindowParams};
use hark_stt::{LiveSession, LiveStt, SttError, Transcript};

/// Both expiration and failure spend the live attempt. Only a failure
/// signals that Backup should go first when the clip is replayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchReason {
    NoStream,
    Expired,
    Failed,
}

pub(crate) struct LiveTurn {
    pump: Result<LivePump, BatchReason>,
}

impl Default for LiveTurn {
    fn default() -> Self {
        Self {
            pump: Err(BatchReason::NoStream),
        }
    }
}

impl LiveTurn {
    pub fn start(
        live: Option<&dyn LiveStt>,
        consumer: &Consumer,
        down: u64,
        rate: u32,
        params: &WindowParams,
    ) -> Self {
        let Some(live) = live else {
            return Self::default();
        };
        Self {
            pump: LivePump::start(live, consumer, down, rate, params).ok_or(BatchReason::Failed),
        }
    }

    pub fn is_streaming(&self) -> bool {
        self.pump.is_ok()
    }

    pub fn push_available(&mut self) -> Result<(), SttError> {
        if let Ok(pump) = self.pump.as_mut() {
            let written = pump.reader.total_written();
            // Past the limit the batch window slides forward. We cannot
            // retract the beginning of a live turn, so drop it and let the
            // worker replay the most recent window at release.
            if written > pump.max_up_abs {
                self.pump = Err(BatchReason::Expired);
            } else if let Err(error) = pump.pump(written) {
                self.pump = Err(BatchReason::Failed);
                return Err(error);
            }
        }
        Ok(())
    }

    /// Release can cross the limit between timer ticks. Check the edge
    /// itself here, before including the separately configured tail.
    pub fn into_pump(self, up_abs: u64) -> Result<LivePump, BatchReason> {
        let pump = self.pump?;
        if up_abs > pump.max_up_abs {
            return Err(BatchReason::Expired);
        }
        Ok(pump)
    }
}

/// One dictation's live session plus its position in the ring.
pub(crate) struct LivePump {
    session: Box<dyn LiveSession>,
    reader: Consumer,
    resampler: StreamResampler,
    /// Last valid key-up index, excluding the tail.
    max_up_abs: u64,
    /// Next device-rate sample index to send. Advances only on a successful
    /// push, so a failed send is never silently skipped over.
    next_abs: u64,
    /// Device-rate samples sent so far, for the log line.
    sent: u64,
}

impl LivePump {
    /// Open a session and position the reader at the window start, resampling
    /// from the device `rate` to the provider's declared input rate.
    ///
    /// Returns `None` on any failure: the caller then simply has no pump, and
    /// the batch path runs exactly as it did before streaming existed.
    pub fn start(
        live: &dyn LiveStt,
        consumer: &Consumer,
        down_abs: u64,
        rate: u32,
        params: &WindowParams,
    ) -> Option<Self> {
        // Same function the worker will use to assemble the clip, called with
        // a zero-length hold so it yields that window's start. Deriving it
        // here instead would let the streamed audio and the assembled clip
        // disagree about where the dictation begins.
        let (start, _) = window::window_bounds(down_abs, down_abs, rate, params);
        // The pre-roll may reach before the ring's oldest sample on a press
        // taken moments after launch.
        let start = start.max(consumer.oldest_available());

        let resampler = match StreamResampler::with_target(rate, live.input_rate()) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("live stream unavailable (resampler): {e}");
                return None;
            }
        };
        let session = match live.start_session() {
            Ok(s) => s,
            Err(e) => {
                log::warn!("live session did not open: {e}");
                return None;
            }
        };
        log::debug!("live session open; streaming from sample {start}");
        Some(Self {
            session,
            reader: consumer.reader(),
            resampler,
            max_up_abs: down_abs.saturating_add(u64::from(params.max_hold_s) * u64::from(rate)),
            next_abs: start,
            sent: 0,
        })
    }

    /// Send whatever the ring holds up to `limit_abs`.
    ///
    /// During a hold use the checked ring position. At release include the tail.
    fn pump(&mut self, limit_abs: u64) -> Result<(), SttError> {
        let available = self.reader.total_written().min(limit_abs);
        if available <= self.next_abs {
            return Ok(());
        }
        let samples = self
            .reader
            .read_range(self.next_abs, available)
            .map_err(|e| SttError::BadAudio(format!("live stream fell behind the ring: {e}")))?;
        let resampled = self
            .resampler
            .push(&samples)
            .map_err(|e| SttError::BadAudio(format!("live stream resampling failed: {e}")))?;
        self.session.push(&resampled)?;
        self.sent += available - self.next_abs;
        self.next_abs = available;
        Ok(())
    }

    /// Send the rest of the window, end the turn, and wait for the transcript.
    ///
    /// `skipped_gain` is what the assembled clip needed; anything above 1.0
    /// went to the provider on the batch path but not on this one.
    pub fn finish(mut self, end_abs: u64, skipped_gain: f32) -> Result<Transcript, SttError> {
        self.pump(end_abs)?;
        let tail = self
            .resampler
            .drain()
            .map_err(|e| SttError::BadAudio(format!("live stream tail failed: {e}")))?;
        self.session.push(&tail)?;
        if skipped_gain > 1.0 {
            log::info!(
                "live stream sent audio at capture level; the batch path would have \
                 normalized by {skipped_gain:.2}x"
            );
        }
        self.session.finish()
    }

    /// Device-rate samples sent so far. For logging and tests.
    pub fn sent(&self) -> u64 {
        self.sent
    }
}

/// How much of the window was already uploaded when the key came up.
///
/// Pure, and the number worth watching: at 100% the release-to-inject wait is
/// just the provider finalising, and at 0% streaming bought nothing and the
/// dictation paid a socket for it.
pub fn streamed_fraction(sent: u64, window_len: u64) -> f32 {
    if window_len == 0 {
        return 0.0;
    }
    (sent as f64 / window_len as f64).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_stt::Transcript;
    use std::sync::{Arc, Mutex};

    /// Records everything pushed so a test can assert on the audio that would
    /// have reached the provider.
    #[derive(Default)]
    struct FakeLive {
        pushed: Arc<Mutex<Vec<f32>>>,
        /// Fail the first `push`, standing in for a socket dying mid-hold.
        fail_push: bool,
        /// The provider's declared input rate; 0 means the trait default.
        input_rate: u32,
    }

    struct FakeSession {
        pushed: Arc<Mutex<Vec<f32>>>,
        fail_push: bool,
    }

    impl hark_stt::LiveSession for FakeSession {
        fn push(&mut self, samples: &[f32]) -> Result<(), SttError> {
            if self.fail_push {
                return Err(SttError::BadAudio("socket died".to_string()));
            }
            self.pushed.lock().unwrap().extend_from_slice(samples);
            Ok(())
        }
        fn finish(&mut self) -> Result<Transcript, SttError> {
            Ok(Transcript {
                text: "streamed".to_string(),
                cleaned: None,
                request_ms: 1,
            })
        }
    }

    impl LiveStt for FakeLive {
        fn start_session(&self) -> Result<Box<dyn hark_stt::LiveSession>, SttError> {
            Ok(Box::new(FakeSession {
                pushed: self.pushed.clone(),
                fail_push: self.fail_push,
            }))
        }

        fn input_rate(&self) -> u32 {
            match self.input_rate {
                0 => hark_stt::wav::SAMPLE_RATE,
                rate => rate,
            }
        }
    }

    /// A ring already holding `n` samples, so pre-roll has something to reach.
    fn ring_with(n: usize) -> (hark_audio::ring::Producer, Consumer) {
        let (producer, consumer) = hark_audio::ring::ring(16_000 * 8);
        producer.push(&vec![0.25f32; n]);
        (producer, consumer)
    }

    #[test]
    fn the_pump_streams_from_the_preroll_not_from_the_keypress() {
        // 300 ms of pre-roll at 16 kHz = 4800 samples before the press.
        let (producer, consumer) = ring_with(16_000);
        let live = FakeLive::default();
        let pushed = live.pushed.clone();
        let mut pump = LivePump::start(&live, &consumer, 16_000, 16_000, &WindowParams::default())
            .expect("session opens");
        producer.push(&vec![0.5f32; 16_000]);
        pump.pump(u64::MAX).expect("pump succeeds");

        // Everything from (press - preroll) to now.
        let expected = 4_800 + 16_000;
        assert_eq!(pushed.lock().unwrap().len(), expected);
        assert_eq!(pump.sent(), expected as u64);
    }

    #[test]
    fn pumping_twice_does_not_resend_the_same_audio() {
        // A duplicated region would be transcribed twice and stutter the text.
        let (producer, consumer) = ring_with(16_000);
        let live = FakeLive::default();
        let pushed = live.pushed.clone();
        let mut pump =
            LivePump::start(&live, &consumer, 16_000, 16_000, &WindowParams::default()).unwrap();
        pump.pump(u64::MAX).unwrap();
        let after_first = pushed.lock().unwrap().len();
        pump.pump(u64::MAX).unwrap();
        assert_eq!(pushed.lock().unwrap().len(), after_first);

        producer.push(&vec![0.5f32; 1_000]);
        pump.pump(u64::MAX).unwrap();
        assert_eq!(pushed.lock().unwrap().len(), after_first + 1_000);
    }

    #[test]
    fn a_live_hold_stops_uploading_past_the_limit_and_keeps_the_attempt() {
        let (producer, consumer) = ring_with(16_000);
        let live = FakeLive::default();
        let params = WindowParams {
            max_hold_s: 1,
            ..Default::default()
        };
        let mut turn = LiveTurn::start(Some(&live), &consumer, 16_000, 16_000, &params);
        producer.push(&vec![0.5; 16_000]);
        turn.push_available().unwrap();
        assert_eq!(live.pushed.lock().unwrap().len(), 4_800 + 16_000);
        assert!(turn.is_streaming(), "exactly the limit is still valid");

        producer.push(&[0.5]);
        turn.push_available().unwrap();
        assert!(matches!(turn.pump, Err(BatchReason::Expired)));
        assert_eq!(live.pushed.lock().unwrap().len(), 4_800 + 16_000);
    }

    #[test]
    fn the_limit_caps_what_is_sent_so_the_tail_is_not_overshot() {
        let (producer, consumer) = ring_with(16_000);
        let live = FakeLive::default();
        let pushed = live.pushed.clone();
        let mut pump =
            LivePump::start(&live, &consumer, 16_000, 16_000, &WindowParams::default()).unwrap();
        producer.push(&vec![0.5f32; 16_000]);
        // Stop at absolute sample 20000, well short of what the ring holds.
        pump.pump(20_000).unwrap();
        assert_eq!(pushed.lock().unwrap().len(), 20_000 - 11_200);
    }

    #[test]
    fn a_failed_push_surfaces_so_the_caller_can_fall_back() {
        let (_p, consumer) = ring_with(16_000);
        let live = FakeLive {
            fail_push: true,
            ..Default::default()
        };
        let mut pump =
            LivePump::start(&live, &consumer, 16_000, 16_000, &WindowParams::default()).unwrap();
        assert!(pump.pump(u64::MAX).is_err());
        assert_eq!(pump.next_abs, 16_000 - 4_800);
        assert_eq!(pump.sent(), 0);
    }

    #[test]
    fn a_48k_device_is_resampled_on_the_way_out() {
        // The provider is promised its declared rate (16 kHz by default); a
        // device-rate stream would be transcribed as chipmunk audio.
        let (producer, consumer) = hark_audio::ring::ring(48_000 * 8);
        producer.push(&vec![0.25f32; 48_000]);
        let live = FakeLive::default();
        let pushed = live.pushed.clone();
        let mut pump =
            LivePump::start(&live, &consumer, 48_000, 48_000, &WindowParams::default()).unwrap();
        producer.push(&vec![0.5f32; 48_000]);
        pump.pump(u64::MAX).unwrap();
        // ~1 s of new audio plus 300 ms pre-roll, at a third of the rate.
        let got = pushed.lock().unwrap().len();
        let expected = (48_000 + 14_400) / 3;
        assert!(
            got.abs_diff(expected) < 2_048,
            "expected about {expected} samples at 16 kHz, got {got}"
        );
    }

    #[test]
    fn the_stream_goes_out_at_the_providers_declared_rate() {
        // OpenAI's realtime API accepts only 24 kHz. A 48 kHz device streams
        // straight to it, never through the pipeline's 16 kHz.
        let (producer, consumer) = hark_audio::ring::ring(48_000 * 8);
        producer.push(&vec![0.25f32; 48_000]);
        let live = FakeLive {
            input_rate: 24_000,
            ..Default::default()
        };
        let pushed = live.pushed.clone();
        let mut pump =
            LivePump::start(&live, &consumer, 48_000, 48_000, &WindowParams::default()).unwrap();
        producer.push(&vec![0.5f32; 48_000]);
        pump.pump(u64::MAX).unwrap();
        let mut got = pushed.lock().unwrap().len();
        // ~1 s of new audio plus 300 ms pre-roll, at half the rate.
        let expected = (48_000 + 14_400) / 2;
        assert!(
            got.abs_diff(expected) < 2_048,
            "expected about {expected} samples at 24 kHz, got {got}"
        );
        // The tail comes out at the same rate, to the exact length.
        let end = pump.next_abs;
        let window = (end - (48_000 - 14_400)) as usize;
        pump.finish(end, 1.0).unwrap();
        got = pushed.lock().unwrap().len();
        assert_eq!(
            got,
            hark_audio::resample::resampled_len_to(window, 48_000, 24_000)
        );
    }

    #[test]
    fn a_device_already_at_the_providers_rate_streams_untouched() {
        let (producer, consumer) = hark_audio::ring::ring(24_000 * 8);
        producer.push(&vec![0.25f32; 24_000]);
        let live = FakeLive {
            input_rate: 24_000,
            ..Default::default()
        };
        let pushed = live.pushed.clone();
        let mut pump =
            LivePump::start(&live, &consumer, 24_000, 24_000, &WindowParams::default()).unwrap();
        producer.push(&vec![0.5f32; 2_400]);
        pump.pump(u64::MAX).unwrap();
        // 300 ms pre-roll plus the new 100 ms, sample for sample.
        assert_eq!(pushed.lock().unwrap().len(), 7_200 + 2_400);
    }

    #[test]
    fn the_streamed_fraction_is_a_share_from_zero_to_one() {
        for (sent, window_len, expected) in [
            (0, 0, 0.0), // an empty window is not a division by zero
            (0, 48_000, 0.0),
            (24_000, 48_000, 0.5),
            (48_000, 48_000, 1.0),
            // The tail can push `sent` past the window the fraction is
            // measured against; a 130% progress bar would be a bug report.
            (60_000, 48_000, 1.0),
        ] {
            assert_eq!(
                streamed_fraction(sent, window_len),
                expected,
                "{sent} of {window_len}"
            );
        }
    }
}
