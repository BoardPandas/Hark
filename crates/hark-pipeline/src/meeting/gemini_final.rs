//! Bounded mono windows for the explicitly selected Gemini Files final pass.
use super::LiveSegment;
use hark_config::Settings;
use hark_stt::meeting::FinalSegment;
use hark_stt::meeting_gemini::{GeminiFiles, WINDOW_MS};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

const WINDOW_FRAMES: usize = 16_000 * 300;

/// The live gate sees uncompressed audio and can admit quieter speech
/// than the final pass. Check for missing windows before asking for a save.
pub(super) fn covers_live(
    transcript: &Mutex<hark_meeting::Transcript>,
    refined: &[LiveSegment],
) -> bool {
    let Ok(live) = transcript.lock() else {
        return false;
    };
    covers_saved_lines(
        live.segments().iter().map(|line| {
            (
                u8::from(line.channel == hark_meeting::Channel::Them),
                line.start_ms(),
                line.end_ms(),
            )
        }),
        refined,
    )
}

/// Check persisted (channel, start_ms, end_ms) lines before Gemini replaces
/// them. After crash recovery the in-memory transcript can be empty.
pub fn covers_saved_lines(
    mut lines: impl Iterator<Item = (u8, u64, u64)>,
    refined: &[LiveSegment],
) -> bool {
    let mut windows = HashMap::new();
    for s in refined.iter().filter(|s| !s.text.trim().is_empty()) {
        let span = windows
            .entry((s.channel, s.start_ms / WINDOW_MS))
            .or_insert((s.start_ms, s.end_ms));
        span.0 = span.0.min(s.start_ms);
        span.1 = span.1.max(s.end_ms);
    }
    lines.all(|(channel, start_ms, end_ms)| {
        let first = start_ms / WINDOW_MS;
        let last = end_ms.saturating_sub(1) / WINDOW_MS;
        // A live chunk may straddle two separate uploads. Either half can
        // contain speech, so keep the original if either half is missing.
        start_ms < end_ms
            && (first..=last).all(|window| {
                windows
                    .get(&(channel, window))
                    .is_some_and(|&(start, end)| {
                        first == last || (start < end_ms && end > start_ms)
                    })
            })
    })
}

pub(super) fn run(
    dir: &Path,
    settings: &Settings,
    audio_key: Option<&hark_crypto::AudioKey>,
    notice: &dyn Fn(String),
) -> Result<Vec<LiveSegment>, String> {
    let key = hark_keychain::resolve_key_for("HARK_GEMINI_KEY", "gemini").map_err(|_| {
        "Add a Gemini key in Settings > Meetings to use the Gemini final pass.".to_string()
    })?;
    let api = GeminiFiles::new(key, settings.meeting.gemini_model.clone())?;
    let source = hark_audio::mp3::meeting_audio_with_key(dir, audio_key)
        .ok_or("The meeting recording is unavailable.")?;
    let chunks = hark_audio::mp3::stereo_chunks_with_key(&source, audio_key)
        .map_err(|_| "Cannot read meeting audio.".to_string())?;
    let corrector = hark_spellbook::Corrector::new(&settings.spellbook.corrector_entries());
    let keyterms = settings.spellbook.terms();
    let mut segments = transcribe_windows(
        chunks,
        &corrector,
        |wav, channel, offset_ms, duration_ms| {
            api.transcribe_with_notice(wav, channel, offset_ms, duration_ms, &keyterms, notice)
        },
    )?;
    if segments.is_empty() {
        return Err("Gemini returned no transcript; the previous transcript was kept.".into());
    }
    segments.sort_by_key(|s| (s.start_ms, s.channel));
    Ok(segments)
}

/// Send every window through `transcribe` (WAV, channel, offset ms, duration
/// ms), the one paid call. A parameter so tests can count calls without a
/// provider.
fn transcribe_windows<I, F>(
    chunks: I,
    corrector: &hark_spellbook::Corrector,
    mut transcribe: F,
) -> Result<Vec<LiveSegment>, String>
where
    I: IntoIterator<Item = Result<(Vec<i16>, Vec<i16>), hark_audio::EncodeError>>,
    F: FnMut(Vec<u8>, u8, u64, u64) -> Result<Vec<FinalSegment>, String>,
{
    let mut segments = Vec::new();
    visit_windows(chunks, |channel, offset_ms, samples| {
        if super::silence::window_is_silent(samples) {
            log::debug!(
                "Gemini final pass: skipped a silent window (channel {channel}, {offset_ms} ms)"
            );
            return Ok(());
        }
        let duration_ms = (samples.len() as u64 * 1000).div_ceil(16_000);
        let floats: Vec<f32> = samples.iter().map(|s| *s as f32 / 32768.0).collect();
        let wav = hark_stt::wav::encode_wav_16k_mono(&floats);
        let window = transcribe(wav, channel, offset_ms, duration_ms)?;
        check_coverage(samples, offset_ms, &window)?;
        segments.extend(window.into_iter().map(|s| LiveSegment {
            channel: s.channel,
            speaker: s.speaker,
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            text: corrector.correct(&s.text).0,
        }));
        Ok(())
    })?;
    Ok(segments)
}

/// Separately visit each channel of each five-minute window, including the
/// final partial window. Never buffer more than two windows of PCM.
fn visit_windows<I, F>(chunks: I, mut visit: F) -> Result<(), String>
where
    I: IntoIterator<Item = Result<(Vec<i16>, Vec<i16>), hark_audio::EncodeError>>,
    F: FnMut(u8, u64, &[i16]) -> Result<(), String>,
{
    let mut buffers = [
        Vec::with_capacity(WINDOW_FRAMES),
        Vec::with_capacity(WINDOW_FRAMES),
    ];
    let mut offset = 0;
    for chunk in chunks {
        let (left, right) = chunk.map_err(|_| "Cannot decode meeting audio.".to_string())?;
        debug_assert_eq!(left.len(), right.len());
        let mut consumed = 0;
        while consumed < left.len() {
            let count = (WINDOW_FRAMES - buffers[0].len()).min(left.len() - consumed);
            buffers[0].extend_from_slice(&left[consumed..consumed + count]);
            buffers[1].extend_from_slice(&right[consumed..consumed + count]);
            consumed += count;
            if buffers[0].len() == WINDOW_FRAMES {
                visit(0, offset, &buffers[0])?;
                visit(1, offset, &buffers[1])?;
                buffers.iter_mut().for_each(Vec::clear);
                offset += WINDOW_MS;
            }
        }
    }
    if !buffers[0].is_empty() {
        visit(0, offset, &buffers[0])?;
        visit(1, offset, &buffers[1])?;
    }
    Ok(())
}

/// Catch conspicuously missing energetic portions without trusting the model's
/// own `complete` claim. Energy is not proof of speech: rejection preserves the
/// previous transcript and asks for another provider instead of inventing text.
fn check_coverage(samples: &[i16], offset: u64, segments: &[FinalSegment]) -> Result<(), String> {
    let active: Vec<usize> = samples
        .chunks(1600)
        .enumerate()
        .filter_map(|(i, frame)| {
            let power =
                frame.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / frame.len() as f64;
            (power.sqrt() > 184.0).then_some(i) // about -45 dBFS in 100 ms bins
        })
        .collect();
    if active.len() < 10 {
        return Ok(());
    }
    let first = offset + active[0] as u64 * 100;
    let last = offset + (*active.last().unwrap() as u64 + 1) * 100;
    let covered_start = segments.iter().map(|s| s.start_ms).min();
    let covered_end = segments.iter().map(|s| s.end_ms).max();
    if covered_start.is_none_or(|s| s > first.saturating_add(30_000))
        || covered_end.is_none_or(|e| e.saturating_add(30_000) < last)
    {
        return Err(
            "Gemini may have omitted part of a window. The previous transcript was kept.".into(),
        );
    }
    let mut uncovered_run = 0;
    let mut previous = None;
    let mut uncovered_total = 0;
    for bin in active {
        let time = offset + bin as u64 * 100;
        let covered = segments.iter().any(|s| {
            time.saturating_add(3_000) >= s.start_ms && time <= s.end_ms.saturating_add(3_000)
        });
        if covered {
            uncovered_run = 0;
        } else {
            if previous != Some(bin.saturating_sub(1)) {
                uncovered_run = 0;
            }
            uncovered_run += 1;
            uncovered_total += 1;
            if uncovered_run >= 100 || uncovered_total >= 300 {
                return Err("Gemini may have omitted speech within a window. The previous transcript was kept.".into());
            }
        }
        previous = Some(bin);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_keep_channels_separate_and_include_the_partial_tail() {
        let chunks = vec![Ok((
            vec![1; WINDOW_FRAMES + 8000],
            vec![2; WINDOW_FRAMES + 8000],
        ))];
        let mut seen = Vec::new();
        visit_windows(chunks, |channel, offset, samples| {
            assert!(samples.iter().all(|s| *s == i16::from(channel) + 1));
            seen.push((channel, offset, samples.len()));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                (0, 0, WINDOW_FRAMES),
                (1, 0, WINDOW_FRAMES),
                (0, WINDOW_MS, 8000),
                (1, WINDOW_MS, 8000)
            ]
        );
    }
    #[test]
    fn a_failed_window_aborts_the_whole_pass() {
        let chunks = vec![Ok((vec![1; WINDOW_FRAMES * 2], vec![2; WINDOW_FRAMES * 2]))];
        let mut calls = 0;
        assert!(visit_windows(chunks, |_, _, _| {
            calls += 1;
            Err("fixture failure".into())
        })
        .is_err());
        assert_eq!(calls, 1);
    }
    #[test]
    fn empty_or_early_ending_response_does_not_replace_energetic_audio() {
        let audio = vec![1000; 16_000 * 120];
        assert!(check_coverage(&audio, 0, &[]).is_err());
        let early = vec![FinalSegment {
            channel: 0,
            speaker: None,
            start_ms: 0,
            end_ms: 1000,
            text: "fixture".into(),
        }];
        assert!(check_coverage(&audio, 0, &early).is_err());
        assert!(check_coverage(&vec![0; 16000], 0, &[]).is_ok());
        let bookends = vec![
            FinalSegment {
                channel: 0,
                speaker: None,
                start_ms: 0,
                end_ms: 5000,
                text: "first".into(),
            },
            FinalSegment {
                channel: 0,
                speaker: None,
                start_ms: 115_000,
                end_ms: 120_000,
                text: "last".into(),
            },
        ];
        assert!(check_coverage(&audio, 0, &bookends).is_err());
    }

    type Chunk = Result<(Vec<i16>, Vec<i16>), hark_audio::EncodeError>;

    /// One provider call: channel, offset ms, duration ms, WAV bytes.
    type Call = (u8, u64, u64, usize);

    /// A square wave at `amplitude` LSB, so its RMS is `amplitude`.
    fn tone(amplitude: i16, len: usize) -> Vec<i16> {
        (0..len)
            .map(|i| if i % 2 == 0 { amplitude } else { -amplitude })
            .collect()
    }

    /// Run the pass against a counting stand-in for Gemini. It returns nothing
    /// for a track that never passes 1 LSB and otherwise two speakers covering
    /// the window, labelled by the real `parse_window`.
    fn counted_pass(chunks: Vec<Chunk>) -> (Vec<Call>, Vec<LiveSegment>) {
        let mut calls = Vec::new();
        let corrector = hark_spellbook::Corrector::new(&[]);
        let segments = transcribe_windows(chunks, &corrector, |wav, channel, offset, duration| {
            calls.push((channel, offset, duration, wav.len()));
            let heard = wav[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .any(|b| i16::from_le_bytes(*b).unsigned_abs() > 1);
            let (half, end) = (duration as f64 / 2000.0, duration as f64 / 1000.0);
            let reply = if heard {
                format!(
                    r#"{{"complete":true,"segments":[
                        {{"start":0,"end":{half},"speaker":0,"text":"first"}},
                        {{"start":{half},"end":{end},"speaker":1,"text":"second"}}]}}"#
                )
            } else {
                r#"{"complete":true,"segments":[]}"#.to_string()
            };
            hark_stt::meeting_gemini::parse_window(&reply, channel, offset, duration)
        })
        .unwrap();
        (calls, segments)
    }

    const TEN_SECONDS: usize = 160_000;

    #[test]
    fn windows_with_no_sound_make_no_provider_call() {
        // A muted mic is all zero; an idle process loopback carries 1 LSB.
        let (calls, segments) =
            counted_pass(vec![Ok((vec![0; TEN_SECONDS], tone(1, TEN_SECONDS)))]);
        assert_eq!(calls, []);
        assert!(segments.is_empty());
    }

    #[test]
    fn a_quiet_live_line_survives_a_skipped_window_on_its_channel() {
        use hark_meeting::{Channel, ChunkParams, Chunker, Segment, Transcript};

        let me = tone(1, TEN_SECONDS);
        let mut chunker = Chunker::new(ChunkParams {
            silence_rms: 0.00002,
            ..Default::default()
        });
        chunker.push(
            &me.iter()
                .map(|s| f32::from(*s) / 32768.0)
                .collect::<Vec<_>>(),
        );
        let quiet = chunker.finish().expect("the custom live gate admitted it");
        let mut live = Transcript::new();
        live.insert(Segment {
            channel: Channel::Me,
            start: quiet.start,
            end: quiet.end(),
            text: "quiet line".into(),
        });
        let (calls, refined) = counted_pass(vec![Ok((me, tone(1_000, TEN_SECONDS)))]);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, 1);
        assert!(!refined.is_empty());
        assert!(!covers_live(&Mutex::new(live), &refined));
        assert!(covers_live(&Mutex::new(Transcript::new()), &refined));
    }

    #[test]
    fn split_live_lines_require_both_windows_even_after_restart() {
        let (_, mut refined) =
            counted_pass(vec![Ok((tone(1000, TEN_SECONDS), vec![0; TEN_SECONDS]))]);
        refined[0].start_ms = WINDOW_MS - 500;
        refined[0].end_ms = WINDOW_MS;
        refined[1].start_ms = WINDOW_MS;
        refined[1].end_ms = WINDOW_MS + 500;
        let split = [(0, WINDOW_MS - 1000, WINDOW_MS + 1000)];
        assert!(!covers_saved_lines(split.into_iter(), &refined[..1]));
        assert!(!covers_saved_lines(split.into_iter(), &refined[1..]));
        assert!(covers_saved_lines(split.into_iter(), &refined));
        assert!(covers_saved_lines(
            [(0, WINDOW_MS - 1000, WINDOW_MS)].into_iter(),
            &refined[..1]
        ));
        refined[1].start_ms += 5_000;
        refined[1].end_ms += 5_000;
        assert!(!covers_saved_lines(split.into_iter(), &refined));
    }

    #[test]
    fn quiet_speech_in_a_quiet_room_is_still_sent() {
        // -60 dBFS speech (33 LSB) over a -75 dBFS room (6 LSB). The live gate
        // drops this chunk, so the final pass is the only place it can appear.
        let mut me = tone(6, TEN_SECONDS);
        me[64_000..80_000].copy_from_slice(&tone(33, 16_000));
        let (calls, segments) = counted_pass(vec![Ok((me, vec![0; TEN_SECONDS]))]);
        assert_eq!(calls, [(0, 0, 10_000, 44 + TEN_SECONDS * 2)]);
        assert_eq!(segments.len(), 2);
    }

    #[test]
    fn one_short_burst_in_a_full_window_is_still_sent() {
        // 100 ms at -60 dBFS in five minutes of nothing, straddling two of the
        // 100 ms windows the level is measured over.
        let mut them = vec![0; WINDOW_FRAMES];
        them[2_400_800..2_402_400].copy_from_slice(&tone(33, 1_600));
        let (calls, _) = counted_pass(vec![Ok((vec![0; WINDOW_FRAMES], them))]);
        assert_eq!(calls, [(1, 0, WINDOW_MS, 44 + WINDOW_FRAMES * 2)]);
    }

    #[test]
    fn a_tail_under_100_ms_is_judged_on_its_own() {
        // 50 ms after a full silent window: sent when it has sound, else not.
        let tail = |amplitude| {
            let mut them = vec![0; WINDOW_FRAMES];
            them.extend(tone(amplitude, 800));
            counted_pass(vec![Ok((vec![0; WINDOW_FRAMES + 800], them))]).0
        };
        assert_eq!(tail(33), [(1, WINDOW_MS, 50, 44 + 1_600)]);
        assert_eq!(tail(1), []);
    }

    #[test]
    fn a_silent_channel_leaves_the_other_channels_times_and_speakers_alone() {
        // Them: speech, a silent window, then a ten-second tail. The tail must
        // stay "Window 3", not move up into the skipped window's number.
        let len = WINDOW_FRAMES * 2 + TEN_SECONDS;
        let mut them = tone(1_000, len);
        them[WINDOW_FRAMES..WINDOW_FRAMES * 2].fill(0);
        let (_, segments) = counted_pass(vec![Ok((vec![0; len], them))]);
        let got: Vec<_> = segments
            .iter()
            .map(|s| (s.channel, s.speaker, s.start_ms, s.end_ms, s.text.as_str()))
            .collect();
        let speaker = |window: u32, n: u32| {
            Some(hark_stt::meeting_gemini::WINDOW_SPEAKER_BIT | (window << 10) | n)
        };
        assert_eq!(
            got,
            [
                (1, speaker(0, 0), 0, 150_000, "first"),
                (1, speaker(0, 1), 150_000, 300_000, "second"),
                (1, speaker(2, 0), 600_000, 605_000, "first"),
                (1, speaker(2, 1), 605_000, 610_000, "second"),
            ]
        );
    }
}
