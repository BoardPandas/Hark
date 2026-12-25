//! One meeting's capture: the microphone and the system-audio loopback, each
//! drained every ~100 ms into its WAV spool and its live chunker.
//!
//! Both tracks sit on one timeline: 16 kHz samples since the meeting started.
//! A track that opens late is padded with leading silence, and samples the
//! ring lost to a stalled drain are replaced by silence of the same length,
//! so a line's offset is its real time in the call and the two spools stay
//! aligned for the stereo final pass. The mic is resampled from its device
//! rate here; macOS loopback is also resampled from its negotiated tap rate.
//!
//! Each track also runs a silence watchdog (`watchdog.rs`) on what it places;
//! the coordinator turns a long silence into a notice.

use super::echo::EchoReducer;
use super::watchdog::{SilenceWatch, ME_LIMIT, THEM_LIMIT};
use hark_audio::resample::StreamResampler;
use hark_audio::ring::{Consumer, RangeError};
use hark_audio::spool::{SpoolWriter, ME_FILE, THEM_FILE};
use hark_audio::{CaptureHandle, LoopbackHandle};
use hark_meeting::{Channel, Chunk, ChunkParams, Chunker};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::time::Instant;

/// Ring length per track. The drain runs every 100 ms, so this only has to
/// cover a stalled coordinator; 10 s is generous and costs ~2 MB at 48 kHz.
const RING_SECONDS: u32 = 10;
const RATE: u64 = hark_meeting::SAMPLE_RATE as u64;

/// A chunk on its way to the live transcriber.
pub(super) type LiveJob = (Channel, Chunk);

enum Source {
    Mic(CaptureHandle),
    Loopback(LoopbackHandle),
    #[cfg(test)]
    Test {
        failed: bool,
    },
    #[cfg(test)]
    FailingDuringDrain(std::cell::Cell<u32>),
    #[cfg(test)]
    FlushOnStop {
        failed: bool,
        flush: Option<Box<dyn FnOnce()>>,
        captured_frames: Option<u64>,
    },
}

impl Source {
    fn captured_frames(&self) -> Option<u64> {
        match self {
            Source::Loopback(handle) => handle.captured_frames(),
            #[cfg(test)]
            Source::FlushOnStop {
                captured_frames, ..
            } => *captured_frames,
            _ => None,
        }
    }

    fn stop_loopback(&mut self) {
        match self {
            Source::Loopback(handle) => handle.stop(),
            #[cfg(test)]
            Source::FlushOnStop { flush, .. } => {
                if let Some(flush) = flush.take() {
                    flush();
                }
            }
            _ => {}
        }
    }

    fn errored(&self) -> bool {
        match self {
            Source::Mic(h) => h.stream_errored(),
            Source::Loopback(h) => h.stream_errored(),
            #[cfg(test)]
            Source::Test { failed } => *failed,
            #[cfg(test)]
            Source::FailingDuringDrain(checks) => {
                let previous = checks.get();
                checks.set(previous + 1);
                previous > 0
            }
            #[cfg(test)]
            Source::FlushOnStop { failed, .. } => *failed,
        }
    }

    fn discontinuities(&self) -> u64 {
        match self {
            Source::Mic(h) => h.discontinuities().load(Ordering::Relaxed),
            Source::Loopback(h) => h.discontinuities().load(Ordering::Relaxed),
            #[cfg(test)]
            Source::Test { .. } => 0,
            #[cfg(test)]
            Source::FailingDuringDrain(_) => 0,
            #[cfg(test)]
            Source::FlushOnStop { .. } => 0,
        }
    }
}

struct Track {
    channel: Channel,
    consumer: Consumer,
    /// Next absolute ring index to read.
    read: u64,
    rate: u32,
    resampler: Option<StreamResampler>,
    spool: SpoolWriter,
    chunker: Option<Chunker>,
    /// Leading silence placed yet (first delivery).
    aligned: bool,
    /// Samples lost to ring overruns, for the log.
    lost: u64,
    discontinuous: bool,
    capture_discontinuities: u64,
    silence: SilenceWatch,
    /// The watchdog fired and the coordinator has not been told yet.
    silent_due: bool,
    /// Declared last: fields drop in order, so the spool and chunker are done
    /// with before the capture thread is joined.
    source: Source,
}

/// What stopping produced, for the finisher.
pub(super) struct Recorded {
    /// 16 kHz samples per channel (0 when the channel was never captured).
    pub me_samples: u64,
    pub them_samples: u64,
}

impl Recorded {
    /// A failed drain or close may leave an open encrypted spool or a
    /// partial WAV header. Only trust lengths returned by spool recovery.
    pub fn recover(dir: &Path, key: Option<&hark_crypto::AudioKey>) -> io::Result<Self> {
        let samples = |name: &str| {
            use hark_audio::spool::Recovery;
            let path = dir.join(name);
            match std::fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
                Err(e) => return Err(e),
                Ok(meta) if !meta.file_type().is_file() => {
                    return Err(io::Error::other("not a regular spool file"));
                }
                Ok(_) => {}
            }
            match hark_audio::spool::recover_with_key(&path, key)? {
                Recovery::Intact { samples } => Ok(samples),
                Recovery::Repaired { samples } => {
                    log::info!("meeting spool repaired: {name} ({samples} samples)");
                    Ok(samples)
                }
                Recovery::Unrecognized => Err(io::Error::other("unrecognized recording spool")),
            }
        };
        Ok(Self {
            me_samples: samples(ME_FILE)?,
            them_samples: samples(THEM_FILE)?,
        })
    }

    pub fn duration_ms(&self) -> u64 {
        (self.me_samples.max(self.them_samples) * 1000).div_ceil(RATE)
    }
}

pub(super) struct Recorder {
    pub id: String,
    pub dir: PathBuf,
    audio_key: Option<hark_crypto::AudioKey>,
    started: Instant,
    me: Option<Track>,
    them: Option<Track>,
    live: Option<Sender<LiveJob>>,
    echo: Option<EchoReducer>,
}

/// Why a track closed mid-meeting.
pub(super) struct TrackLost {
    pub channel: Channel,
    pub detail: String,
}

impl Recorder {
    /// Open the tracks. The meeting records with whatever opened: mic only if
    /// the loopback failed (the reason is returned for a notice), loopback
    /// only if the mic failed. Neither is an error.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        id: String,
        dir: PathBuf,
        open_mic: impl FnOnce(u32) -> Result<(CaptureHandle, Consumer), String>,
        open_loopback: impl FnOnce(u32) -> Result<(LoopbackHandle, Consumer), String>,
        echo_cancellation: bool,
        live: Option<Sender<LiveJob>>,
        chunk: ChunkParams,
        audio_key: Option<hark_crypto::AudioKey>,
    ) -> Result<(Recorder, Vec<String>), String> {
        // Both spool writers create their parent. Until a device opens there
        // must be no folder for storage recovery to mistake for a recording.
        let started = Instant::now();
        let chunker = || live.is_some().then(|| Chunker::new(chunk));
        let mut notices = Vec::new();

        let me = match open_mic(RING_SECONDS) {
            Ok((handle, consumer)) => {
                let rate = handle.sample_rate();
                let spool = SpoolWriter::create_with_key(&dir.join(ME_FILE), audio_key.as_ref())
                    .map_err(|e| format!("cannot create the microphone recording: {e}"))?;
                Some(Track::new(
                    Channel::Me,
                    Source::Mic(handle),
                    consumer,
                    rate,
                    spool,
                    chunker(),
                )?)
            }
            Err(e) => {
                notices.push(format!("Your microphone could not be recorded: {e}"));
                None
            }
        };
        let them = match open_loopback(RING_SECONDS) {
            Ok((handle, consumer)) => {
                let rate = handle.sample_rate();
                let spool = SpoolWriter::create_with_key(&dir.join(THEM_FILE), audio_key.as_ref())
                    .map_err(|e| format!("cannot create the system-audio recording: {e}"))?;
                Some(Track::new(
                    Channel::Them,
                    Source::Loopback(handle),
                    consumer,
                    rate,
                    spool,
                    chunker(),
                )?)
            }
            Err(e) if me.is_none() => {
                notices.push(format!("Other people's audio could not be recorded: {e}"));
                return Err(notices.join(" "));
            }
            Err(e) => {
                notices.push(format!(
                    "Other people's audio cannot be captured ({e}); recording your microphone only."
                ));
                None
            }
        };
        let echo = if echo_cancellation && me.is_some() && them.is_some() {
            match EchoReducer::new() {
                Ok(echo) => Some(echo),
                Err(_) => {
                    notices.push("Speaker echo reduction could not start; recording the original microphone audio.".into());
                    None
                }
            }
        } else {
            None
        };
        Ok((
            Recorder {
                id,
                dir,
                audio_key,
                started,
                me,
                them,
                live,
                echo,
            },
            notices,
        ))
    }

    pub fn has_system_audio(&self) -> bool {
        self.them.is_some()
    }

    /// Drain both tracks. A track whose stream died is closed (its audio so
    /// far is kept) and reported; the meeting carries on with the other.
    pub fn pump(&mut self) -> io::Result<Vec<TrackLost>> {
        self.drain(false)
    }

    fn drain(&mut self, finishing: bool) -> io::Result<Vec<TrackLost>> {
        // A failed source can still publish its buffered tail. Snapshot
        // once before reading and join loopback before its last ring read.
        // A later failure is handled on the next pump, even during AEC.
        let closing = [&self.me, &self.them].map(|track| {
            track
                .as_ref()
                .is_some_and(|t| finishing || t.source.errored())
        });
        if closing[1] {
            if let Some(track) = &mut self.them {
                track.source.stop_loopback();
            }
        }
        let elapsed = self.started.elapsed().as_millis() as u64;
        let mut batches = [Vec::new(), Vec::new()];
        let mut discontinuity = false;
        let mut ending = finishing || self.me.is_none() || self.them.is_none();
        for (i, slot) in [&mut self.me, &mut self.them].into_iter().enumerate() {
            let Some(track) = slot else { continue };
            batches[i] = track.read(elapsed)?;
            discontinuity |= track.take_discontinuity();
            if closing[i] {
                batches[i].extend(track.drain_tail()?);
                ending = true;
            }
        }
        if let Some(echo) = &mut self.echo {
            batches[0] = echo.push(&batches[0], &batches[1], discontinuity, ending);
        }
        for (i, slot) in [&mut self.me, &mut self.them].into_iter().enumerate() {
            if let Some(track) = slot {
                track.place(&batches[i], self.live.as_ref())?;
            }
        }
        let mut lost = Vec::new();
        for (i, slot) in [&mut self.me, &mut self.them].into_iter().enumerate() {
            if closing[i] {
                let track = slot.take().expect("checked above");
                let channel = track.channel;
                track.close(self.live.as_ref())?;
                if !finishing {
                    lost.push(TrackLost {
                        channel,
                        detail: match channel {
                            Channel::Me => {
                                "The microphone stopped; recording continues without it."
                            }
                            Channel::Them => {
                                "System audio stopped; recording continues with your microphone."
                            }
                        }
                        .to_string(),
                    });
                }
            }
        }
        Ok(lost)
    }

    /// Tracks whose silence reached another whole watchdog limit since the
    /// last call: 45 s for Me, 120 s for Them.
    pub fn take_silences(&mut self) -> Vec<Channel> {
        [&mut self.me, &mut self.them]
            .into_iter()
            .flatten()
            .filter_map(|track| std::mem::take(&mut track.silent_due).then_some(track.channel))
            .collect()
    }

    /// No track is left recording.
    pub fn is_empty(&self) -> bool {
        self.me.is_none() && self.them.is_none()
    }

    /// Final drain, flush the chunkers' tails to the transcriber, close the
    /// spools, and stop capture. Dropping the live sender afterwards lets the
    /// transcriber finish its queue and exit.
    pub fn stop(mut self) -> io::Result<Recorded> {
        self.drain(true)?;
        // Tracks that closed early still have their spool on disk.
        let samples = |name: &str| {
            hark_audio::spool::sample_count_with_key(&self.dir.join(name), self.audio_key.as_ref())
        };
        Ok(Recorded {
            me_samples: samples(ME_FILE)?,
            them_samples: samples(THEM_FILE)?,
        })
    }
}

// An overwrite can race a retry too. Stay within this drain's snapshot
// and let the caller pad the missing prefix, even if the entire window
// has gone by the time we get to it.
fn read_window(
    start: u64,
    end: u64,
    mut read: impl FnMut(u64, u64) -> Result<Vec<f32>, RangeError>,
) -> io::Result<(u64, Vec<f32>)> {
    let mut available = start;
    for _ in 0..3 {
        match read(available, end) {
            Ok(samples) => return Ok((available - start, samples)),
            Err(RangeError::Overwritten { oldest, .. }) if oldest < end => available = oldest,
            Err(RangeError::Overwritten { .. }) => break,
            Err(e) => return Err(io::Error::other(e)),
        }
    }
    Ok((end - start, Vec::new()))
}

impl Track {
    fn new(
        channel: Channel,
        source: Source,
        consumer: Consumer,
        rate: u32,
        spool: SpoolWriter,
        chunker: Option<Chunker>,
    ) -> Result<Track, String> {
        let resampler = if rate == hark_meeting::SAMPLE_RATE {
            None
        } else {
            Some(
                StreamResampler::new(rate)
                    .map_err(|e| format!("cannot resample the {rate} Hz microphone: {e}"))?,
            )
        };
        Ok(Track {
            channel,
            consumer,
            read: 0,
            rate,
            resampler,
            spool,
            chunker,
            aligned: false,
            lost: 0,
            discontinuous: false,
            capture_discontinuities: 0,
            silence: SilenceWatch::new(match channel {
                Channel::Me => ME_LIMIT,
                Channel::Them => THEM_LIMIT,
            }),
            silent_due: false,
            source,
        })
    }

    fn read(&mut self, elapsed_ms: u64) -> io::Result<Vec<f32>> {
        let total = self.consumer.total_written();
        if total <= self.read {
            return Ok(Vec::new());
        }
        let (gap, device) = read_window(self.read, total, |start, end| {
            self.consumer.read_range(start, end)
        })?;
        self.read = total;

        let mut out = Vec::new();
        if gap > 0 {
            self.lost += gap;
            self.discontinuous = true;
            log::warn!(
                "meeting {:?} track: {gap} samples lost to a ring overrun; padded with silence",
                self.channel
            );
            out.resize((gap * RATE / self.rate as u64) as usize, 0.0);
        }
        match &mut self.resampler {
            Some(r) => out.extend(
                r.push(&device)
                    .map_err(|e| io::Error::other(e.to_string()))?,
            ),
            None => out.extend_from_slice(&device),
        }
        if !self.aligned {
            // Align from captured input, not currently available output: both
            // the Linux mixer and the streaming FFT can retain a tail. That is
            // latency, not silence before the stream opened.
            let due = elapsed_ms * RATE / 1000;
            let captured = self.source.captured_frames().unwrap_or(total).max(total) * RATE
                / u64::from(self.rate);
            let lead = due.saturating_sub(captured) as usize;
            if lead > 0 {
                let mut padded = vec![0.0; lead];
                padded.extend_from_slice(&out);
                out = padded;
            }
            self.aligned = true;
        }
        Ok(out)
    }

    fn take_discontinuity(&mut self) -> bool {
        let count = self.source.discontinuities();
        let changed = count != self.capture_discontinuities;
        self.capture_discontinuities = count;
        std::mem::take(&mut self.discontinuous) || changed
    }

    fn drain_tail(&mut self) -> io::Result<Vec<f32>> {
        match &mut self.resampler {
            Some(r) => r.drain().map_err(|e| io::Error::other(e.to_string())),
            None => Ok(Vec::new()),
        }
    }

    fn place(&mut self, samples: &[f32], live: Option<&Sender<LiveJob>>) -> io::Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        if self.silence.observe(samples) {
            self.silent_due = true;
        }
        self.spool.append_f32(samples)?;
        if let Some(chunker) = &mut self.chunker {
            for chunk in chunker.push(samples) {
                send(live, self.channel, chunk);
            }
        }
        Ok(())
    }

    /// Flush the chunker, close the spool, stop capture. The resampler tail
    /// must already have passed through the shared drain and optional AEC.
    /// Returns the samples on the timeline.
    fn close(mut self, live: Option<&Sender<LiveJob>>) -> io::Result<u64> {
        if let Some(chunk) = self.chunker.as_mut().and_then(Chunker::finish) {
            send(live, self.channel, chunk);
        }
        if let Some(chunker) = &self.chunker {
            log::info!(
                "meeting {:?} track: {} empty chunks skipped",
                self.channel,
                chunker.skipped()
            );
        }
        if self.lost > 0 {
            log::warn!(
                "meeting {:?} track: {} samples lost in total",
                self.channel,
                self.lost
            );
        }
        self.spool.close()
    }
}

fn send(live: Option<&Sender<LiveJob>>, channel: Channel, chunk: Chunk) {
    if let Some(tx) = live {
        // The transcriber only goes away at shutdown; a lost chunk then is
        // a lost live line, never lost audio (the spool has it).
        let _ = tx.send((channel, chunk));
    }
}

#[cfg(test)]
#[path = "recorder_tests.rs"]
mod tests;
