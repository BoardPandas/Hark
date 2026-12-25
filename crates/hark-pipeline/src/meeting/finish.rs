//! After the call: let the live transcriber finish, archive the recording,
//! then the Deepgram final pass (speaker labels) and the notes. One thread per
//! meeting, so a new meeting can record while an older one finishes.
//!
//! The archive comes first because the final pass uploads it: a 40-minute
//! call is 19 MB of MP3 against 155 MB of WAV, which matters on a cellular
//! uplink. With compression off, the pass uploads the WAVs as before.
//!
//! Every step degrades instead of failing the meeting (plan D2, §4.2): no
//! Deepgram key or a failed pass keeps the live Me/Them transcript; no text
//! provider or a failed summary keeps the transcript without notes; a failed
//! archive keeps the WAVs. Each of those says why in a notice, and the final
//! pass's outcome is also kept as the meeting's transcript status. A pass
//! that could not reach Deepgram is handed to the retry scheduler
//! (`pending.rs`) rather than given up.

use super::pending::{self, Pending};
use super::protection::Protection;
use super::recorder::Recorded;
use super::status::{Failure, TranscriptStatus};
use super::{LiveSegment, MeetingEvent, SaveOutcome};
use hark_config::{FinalPass, Settings};
use hark_meeting::{advance, export, Channel, Event, SessionState, SpeakerKey, Transcript};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// Environment override for the meetings Deepgram key, mirroring the
/// dictation key's `HARK_STT_KEY`.
pub(super) const DEEPGRAM_ENV_OVERRIDE: &str = "HARK_DEEPGRAM_KEY";
/// The keychain account the Deepgram key lives under (plan D2), shared with a
/// Deepgram dictation setup on purpose: one key, one place.
pub const DEEPGRAM_ACCOUNT: &str = "deepgram";
/// Written into a meeting's folder when it starts, removed only once its
/// after-call work is done. A folder that still has it at startup belongs to
/// a meeting whose finishing was cut short (Hark quit or crashed mid-call or
/// mid-finish), and is finished again then: nothing about a meeting may
/// depend on the app staying open for the 15 minutes a final pass can take.
///
/// The finisher writes the recording's length into it (`audio_ms=<n>`):
/// once the archive has replaced the WAVs, the spools can no longer say how
/// long the meeting was.
pub(super) const FINISHING_MARKER: &str = ".finishing";

pub(super) struct FinishJob {
    pub id: String,
    pub dir: PathBuf,
    /// None when closing failed. Repair on this worker before compression.
    pub recorded: Option<Recorded>,
    pub live: Option<JoinHandle<()>>,
    pub transcript: Arc<Mutex<Transcript>>,
    pub settings: Box<Settings>,
    pub events: Sender<MeetingEvent>,
    /// Ids the storage cap must not touch; this job removes its own when done.
    pub protected: Protection,
    /// Where the meeting is in its lifecycle (Finalizing on arrival).
    pub session: SessionState,
    /// Where a pass that could not reach Deepgram goes to be retried.
    pub retries: pending::Queue,
    /// Meeting audio encryption key (None in unkeyed unit tests).
    pub audio_key: Option<hark_crypto::AudioKey>,
}

pub(super) fn spawn(job: FinishJob) {
    spawn_with(job, |job| {
        std::thread::Builder::new()
            .name("hark-meeting-finish".to_string())
            .spawn(move || finish(job))
    });
}

fn spawn_with(job: FinishJob, start: impl FnOnce(FinishJob) -> std::io::Result<JoinHandle<()>>) {
    let (id, dir) = (job.id.clone(), job.dir.clone());
    let (events, protected) = (job.events.clone(), job.protected.clone());
    if let Err(e) = start(job) {
        log::error!("cannot start the meeting finisher: {e}");
        defer(&id, &dir, &events, &protected);
    }
}

/// The worker could not safely finish now. End the UI's busy state but
/// leave the marker and the audio protected for another start.
fn defer(id: &str, dir: &Path, events: &Sender<MeetingEvent>, protected: &Protection) {
    protected.wait(id);
    // If the original marker write failed, give it another chance without
    // ever overwriting a duration an earlier worker managed to save.
    let marker = std::fs::File::create_new(dir.join(FINISHING_MARKER));
    let text = match marker {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
            log::warn!("meeting {id}: cannot mark recording for recovery ({e})");
            "Hark could not finish processing or schedule recovery. Check disk space and access to your recording."
        }
        _ => "Hark could not finish processing this recording. Restart Hark to try recovery again.",
    };
    let _ = events.send(MeetingEvent::Notice {
        id: Some(id.into()),
        text: text.into(),
    });
    report_finished(id, dir, events);
    protected.release(id);
    protected.enforce_cap(events);
}

/// What the final pass left the meeting with.
enum Pass {
    Refined(Vec<LiveSegment>),
    /// No refined transcript (none configured, or it failed for good): the
    /// live one stays.
    Kept,
    /// Deepgram could not be reached: the live transcript stays for now.
    Retry,
}

fn finish(job: FinishJob) {
    let FinishJob {
        id,
        dir,
        recorded,
        live,
        transcript,
        settings,
        events,
        protected,
        mut session,
        retries,
        audio_key,
    } = job;
    let mut step = |event: Event| {
        let (next, _) = advance(session, event);
        log::info!("meeting {id}: {session:?} -> {next:?}");
        session = next;
    };
    let notice = |text: String| {
        let _ = events.send(MeetingEvent::Notice {
            id: Some(id.clone()),
            text,
        });
    };
    let status = |status: Option<TranscriptStatus>| {
        let _ = events.send(MeetingEvent::TranscriptStatus {
            id: id.clone(),
            status,
        });
    };

    // The last chunks were queued at stop; their lines belong in the notes.
    if let Some(live) = live {
        let _ = live.join();
    }
    let recorded = match recorded {
        Some(r) => r,
        None => match Recorded::recover(&dir, audio_key.as_ref()) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("meeting {id}: spool recovery failed ({e})");
                return defer(&id, &dir, &events, &protected);
            }
        },
    };
    let mut audio_ms = recorded.duration_ms();
    if audio_ms == 0 && dir.join(hark_audio::ARCHIVE_FILE).exists() {
        // A crash after archive replacement can leave an empty marker.
        let Ok(ms) = super::rerun::recording_ms(
            &dir,
            hark_stt::meeting::MeetingEncoding::Mp3,
            audio_key.as_ref(),
        ) else {
            return defer(&id, &dir, &events, &protected);
        };
        audio_ms = ms;
    }
    mark_audio_ms(&dir, audio_ms);

    if settings.meeting.compress_audio && settings.meeting.audio_cap_mb > 0 {
        match hark_audio::compress_meeting_dir_with_key(&dir, audio_key.as_ref()) {
            Ok(outcome) => log::info!("meeting {id}: archive {}", compress_label(&outcome)),
            // The WAVs are untouched on failure; they are still the audio,
            // and the final pass uploads them instead.
            Err(e) => log::warn!("meeting {id}: compression failed ({e}); keeping the WAV files"),
        }
    }

    let mut lines = live_lines(&transcript);
    let mut retry = false;
    if audio_ms > 0 {
        match final_pass(
            &dir,
            &id,
            audio_ms,
            &settings,
            audio_key.as_ref(),
            &notice,
            &status,
        ) {
            Pass::Refined(refined)
                if settings.meeting.final_pass == FinalPass::Gemini
                    && !super::gemini_final::covers_live(&transcript, &refined) =>
            {
                notice(
                    "Gemini missed part of the live transcript. Hark kept the original transcript."
                        .into(),
                );
                super::speakers::name_speakers(&settings, &id, &[], &events);
            }
            Pass::Refined(refined) => {
                let refined_lines = NotesInput::of(&refined);
                let speakers = super::speakers::lines_of(&refined);
                match save_refined(
                    &events,
                    &id,
                    refined,
                    settings.meeting.final_pass == FinalPass::Gemini,
                ) {
                    Ok(SaveOutcome::Replaced) => {
                        lines = refined_lines;
                        status(None);
                        super::speakers::name_speakers(&settings, &id, &speakers, &events);
                    }
                    Ok(SaveOutcome::Kept) => {
                        notice("Gemini missed part of the saved transcript. Hark kept the original transcript.".into());
                    }
                    Err(reason) => {
                        notice(reason);
                        return defer(&id, &dir, &events, &protected);
                    }
                }
            }
            // The live transcript stays: Me can still take "Your name".
            Pass::Kept => super::speakers::name_speakers(&settings, &id, &[], &events),
            Pass::Retry => retry = true,
        }
    } else if settings.meeting.final_pass != FinalPass::None {
        status(Some(TranscriptStatus::Failed(Failure::NoAudio)));
        notice(Failure::NoAudio.message().into());
    }
    // Refined or not, the transcript is now settled (plan D2).
    step(Event::Finalized);

    let notes = settings.meeting.summary
        && !lines.lines.is_empty()
        && send_notes(&settings, &id, &lines, &events);
    // Notes saved, or none to make: either way the meeting is complete.
    step(Event::Summarized);

    if retry {
        let schedule = Pending::first(
            pending::unix_now_ms(),
            audio_ms,
            settings.meeting.summary && !notes,
        );
        match retries.schedule(&id, &dir, schedule, &protected) {
            Ok(queued) => {
                status(Some(schedule.status()));
                let when = if !queued {
                    "when you restart Hark"
                } else if !settings.meeting.enabled {
                    "when you turn Meetings back on"
                } else {
                    "in a minute"
                };
                notice(format!(
                    "Deepgram could not be reached. Hark kept the recording and will try again {when}."
                ));
            }
            Err(e) => {
                log::warn!("meeting {id}: retry not scheduled ({e})");
                status(Some(TranscriptStatus::Failed(Failure::Schedule)));
                return defer(&id, &dir, &events, &protected);
            }
        }
    }

    report_finished(&id, &dir, &events);
    clear_marker(&id, &dir);
    protected.release(&id);
    protected.enforce_cap(&events);
}

pub(super) fn save_refined(
    events: &Sender<MeetingEvent>,
    id: &str,
    segments: Vec<LiveSegment>,
    check_coverage: bool,
) -> Result<SaveOutcome, String> {
    super::save_transcript(events, |saved| MeetingEvent::Refined {
        id: id.into(),
        segments,
        check_coverage,
        saved,
    })
}

pub(super) fn report_finished(id: &str, dir: &Path, events: &Sender<MeetingEvent>) {
    let audio_bytes = hark_meeting::storage_fs::dir_bytes(dir).unwrap_or_else(|e| {
        log::warn!("meeting {id}: audio size unavailable at finish ({e}), using 0");
        0
    });
    let _ = events.send(MeetingEvent::Finished {
        id: id.to_owned(),
        audio_bytes,
    });
}

pub(super) fn clear_marker(id: &str, dir: &Path) {
    // Only after the results are on their way: a quit before this point
    // leaves the marker, and the next start finishes the meeting again.
    match std::fs::remove_file(dir.join(FINISHING_MARKER)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("meeting {id}: finishing marker not removed ({e})"),
    }
}

/// Record the length in the finishing marker, only while there is one.
fn mark_audio_ms(dir: &Path, audio_ms: u64) {
    let marker = dir.join(FINISHING_MARKER);
    if marker.exists() {
        if let Err(e) = std::fs::write(&marker, format!("audio_ms={audio_ms}\n")) {
            log::warn!("meeting length not recorded in {} ({e})", marker.display());
        }
    }
}

/// The length a finisher recorded in the finishing marker, as samples (0
/// when it recorded none).
pub(super) fn marked_samples(dir: &Path) -> u64 {
    std::fs::read_to_string(dir.join(FINISHING_MARKER))
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|l| l.strip_prefix("audio_ms="))
                .and_then(|ms| ms.trim().parse::<u64>().ok())
        })
        .and_then(|ms| ms.checked_mul(u64::from(hark_meeting::SAMPLE_RATE)))
        .map_or(0, |samples| samples / 1000)
}

fn compress_label(outcome: &hark_audio::CompressOutcome) -> String {
    match outcome {
        hark_audio::CompressOutcome::Compressed {
            archive_bytes,
            wav_bytes_freed,
        } => format!("{archive_bytes} bytes, {wav_bytes_freed} WAV bytes freed"),
        hark_audio::CompressOutcome::NothingToDo => "not needed".to_string(),
    }
}

/// The live transcript as prompt lines.
fn live_lines(transcript: &Mutex<Transcript>) -> NotesInput {
    let mut input = NotesInput::default();
    let Ok(t) = transcript.lock() else {
        return input;
    };
    for s in t.segments() {
        let channel = u8::from(s.channel == Channel::Them);
        input.push(
            s.start_ms(),
            SpeakerKey::transcribed(channel, None),
            &s.text,
        );
    }
    input
}

/// The transcript as the summary prompt sees it: `[mm:ss] {Label}: text`,
/// each speaker by their default label in braces, never a name the user
/// set; plus the `(label, key)` table the notes' braced references parse
/// back through, so the stored notes name keys and follow later renames.
#[derive(Default)]
pub(super) struct NotesInput {
    pub lines: Vec<String>,
    pub labels: Vec<(String, String)>,
}

impl NotesInput {
    /// Transcribed speakers, for a final pass's fresh segments.
    pub fn of(segments: &[LiveSegment]) -> Self {
        let mut input = NotesInput::default();
        for s in segments {
            let key = SpeakerKey::transcribed(s.channel, s.speaker);
            input.push(s.start_ms, key, &s.text);
        }
        input
    }

    pub fn push(&mut self, start_ms: u64, key: SpeakerKey, text: &str) {
        let label = hark_meeting::default_label(key);
        self.lines.push(format!(
            "[{}] {{{label}}}: {}",
            export::format_timestamp(start_ms),
            text.trim()
        ));
        if !self.labels.iter().any(|(l, _)| *l == label) {
            self.labels.push((label, key.to_string()));
        }
    }
}

/// The final pass, with its outcome as a notice and a transcript status.
fn final_pass(
    dir: &Path,
    id: &str,
    audio_ms: u64,
    settings: &Settings,
    audio_key: Option<&hark_crypto::AudioKey>,
    notice: &dyn Fn(String),
    status: &dyn Fn(Option<TranscriptStatus>),
) -> Pass {
    let silent = || {
        notice(Failure::Silent.message().to_string());
        status(Some(TranscriptStatus::Failed(Failure::Silent)));
        Pass::Kept
    };
    match settings.meeting.final_pass {
        FinalPass::None => return Pass::Kept,
        FinalPass::Gemini => {
            if super::silence::recording_is_silent_with_key(dir, audio_key) {
                return silent();
            }
            return match super::gemini_final::run(dir, settings, audio_key, notice) {
                Ok(segments) => Pass::Refined(segments),
                Err(error) => {
                    notice(format!("Gemini final pass unavailable: {error}"));
                    Pass::Kept
                }
            };
        }
        FinalPass::Deepgram => {}
    }
    let Some(root) = dir.parent() else {
        return Pass::Kept;
    };
    match super::rerun::deepgram_pass(root, id, audio_ms, settings, audio_key) {
        Ok(segments) => Pass::Refined(segments),
        Err(failure) if failure.retryable() => Pass::Retry,
        Err(Failure::Silent) => silent(),
        Err(Failure::NoKey) => {
            notice(
                "Add a Deepgram key in Settings > Meetings to label each speaker. \
                 This meeting keeps its Me/Them transcript."
                    .to_string(),
            );
            status(Some(TranscriptStatus::Failed(Failure::NoKey)));
            Pass::Kept
        }
        // Nothing heard: keep whatever the live pass found.
        Err(Failure::Empty) => {
            status(Some(TranscriptStatus::Failed(Failure::Empty)));
            Pass::Kept
        }
        Err(failure) => {
            notice(format!(
                "Speaker labels are unavailable for this meeting: {} \
                 It keeps its Me/Them transcript.",
                failure.message()
            ));
            status(Some(TranscriptStatus::Failed(failure)));
            Pass::Kept
        }
    }
}

/// Make notes from `lines` and send them; a failure becomes a notice. True
/// when notes were sent.
pub(super) fn send_notes(
    settings: &Settings,
    id: &str,
    input: &NotesInput,
    events: &Sender<MeetingEvent>,
) -> bool {
    match summarize(settings, input) {
        Ok(notes) => {
            let _ = events.send(MeetingEvent::Notes {
                id: id.to_string(),
                title: notes.title.clone(),
                notes_json: notes.to_json(),
            });
            true
        }
        Err(detail) => {
            let _ = events.send(MeetingEvent::Notice {
                id: Some(id.to_string()),
                text: format!("No notes for this meeting: {detail}"),
            });
            false
        }
    }
}

/// Notes from the user's text provider: the same one voice cleanup resolves
/// to, asked for as if a non-Verbatim voice were selected (a Verbatim
/// dictation setup still has a provider that can write notes).
fn summarize(settings: &Settings, input: &NotesInput) -> Result<hark_voice::MeetingNotes, String> {
    let config = super::speakers::notes_provider(settings)?;
    let client = hark_stt::shared_client().map_err(|e| e.to_string())?;
    hark_voice::summarize(
        &client,
        &config,
        &input.lines.join("\n"),
        settings.meeting.summary_template.as_deref(),
        &input.labels,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interrupted(dir: &Path) -> (FinishJob, std::sync::mpsc::Receiver<MeetingEvent>) {
        let mut settings = Settings::default();
        settings.meeting.compress_audio = false;
        settings.meeting.final_pass = FinalPass::Deepgram;
        settings.meeting.summary = false;
        settings.meeting.guess_speaker_names = false;
        let (events, rx) = std::sync::mpsc::channel();
        let protected = Protection::default();
        assert!(protected.begin("m"));
        std::fs::write(dir.join(FINISHING_MARKER), []).unwrap();
        (
            FinishJob {
                id: "m".into(),
                dir: dir.into(),
                recorded: None,
                live: None,
                transcript: Arc::new(Mutex::new(Transcript::new())),
                settings: Box::new(settings),
                events,
                protected,
                session: SessionState::Finalizing,
                retries: pending::Retries::disabled().queue(),
                audio_key: None,
            },
            rx,
        )
    }

    #[test]
    fn gemini_requests_saved_line_coverage_and_a_dropped_reply_is_not_success() {
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || save_refined(&tx, "m", vec![], true));
        let MeetingEvent::Refined {
            saved,
            check_coverage,
            ..
        } = rx.recv().unwrap()
        else {
            panic!("expected a storage request");
        };
        assert!(check_coverage);
        drop(saved);
        assert!(worker.join().unwrap().is_err());
    }

    #[test]
    fn failed_close_repairs_the_saved_prefix_and_runs_the_final_pass() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        let wav = dir.join(hark_audio::spool::THEM_FILE);
        let mut spool = hark_audio::spool::SpoolWriter::create(&wav).unwrap();
        spool.append(&[0; 16_001]).unwrap();
        spool.close().unwrap();
        // Simulate a short final write with a stale WAV header.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&wav)
            .unwrap()
            .set_len(32_045)
            .unwrap();
        let (job, rx) = interrupted(&dir);
        let protected = job.protected.clone();
        finish(job);
        assert_eq!(std::fs::metadata(wav).unwrap().len(), 32_044);
        assert!(
            rx.try_iter().any(|e| matches!(
                e,
                MeetingEvent::TranscriptStatus {
                    status: Some(TranscriptStatus::Failed(Failure::Silent)),
                    ..
                }
            )),
            "the final-pass silence check saw the recovered audio"
        );
        assert!(!dir.join(FINISHING_MARKER).exists());
        assert!(protected.ids().is_empty());
    }

    #[test]
    fn an_unreadable_close_keeps_the_marker_and_does_not_compress_or_evict() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join(hark_audio::spool::ME_FILE);
        std::fs::write(&wav, b"unfinished").unwrap();
        let (mut job, rx) = interrupted(dir.path());
        job.settings.meeting.compress_audio = true;
        finish(job);
        assert_eq!(std::fs::read(&wav).unwrap(), b"unfinished");
        assert!(dir.path().join(FINISHING_MARKER).is_file());
        assert!(!dir.path().join(hark_audio::ARCHIVE_FILE).exists());
        assert!(matches!(&rx.try_iter().collect::<Vec<_>>()[..], [
            MeetingEvent::Notice { .. }, MeetingEvent::Finished { .. },
            MeetingEvent::EnforceAudioCap { protected }
        ] if protected == &["m"]));
    }

    #[test]
    fn rejected_thread_start_completes_the_ui_and_keeps_restart_recovery() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(hark_audio::spool::ME_FILE), [0; 128]).unwrap();
        let (job, rx) = interrupted(dir.path());
        std::fs::remove_file(dir.path().join(FINISHING_MARKER)).unwrap();
        let protected = job.protected.clone();
        spawn_with(job, |_| Err(std::io::Error::other("thread unavailable")));
        assert!(matches!(&rx.try_iter().collect::<Vec<_>>()[..], [
            MeetingEvent::Notice { text, .. },
            MeetingEvent::Finished { id, audio_bytes: 128 },
            MeetingEvent::EnforceAudioCap { protected }
        ] if id == "m" && text.contains("Restart") && protected == &["m"]));
        assert!(dir.path().join(FINISHING_MARKER).is_file());
        assert!(
            protected.begin("m"),
            "the rejected worker does not own the busy slot"
        );
    }

    fn seg(channel: u8, speaker: Option<u32>, start_ms: u64, text: &str) -> LiveSegment {
        LiveSegment {
            channel,
            speaker,
            start_ms,
            end_ms: start_ms + 500,
            text: text.to_string(),
        }
    }

    #[test]
    fn missing_notes_provider_explains_the_fix_without_claiming_a_dictation_voice() {
        let settings = Settings::from_toml(
            "[provider]\nkind = \"deepgram\"\n[voice]\ndefault = \"verbatim\"\n[meeting]\nsummary = true",
        )
        .unwrap();
        let input = NotesInput::of(&[seg(0, None, 0, "hello")]);
        let (events, rx) = std::sync::mpsc::channel();
        assert!(!send_notes(&settings, "m", &input, &events));
        let MeetingEvent::Notice { text, .. } = rx.try_recv().unwrap() else {
            panic!("expected a missing-provider notice");
        };
        assert!(text.contains("No notes for this meeting"));
        assert!(text.contains("cleanup provider"));
        assert!(!text.to_lowercase().contains("verbatim"));
    }

    #[test]
    fn prompt_lines_brace_default_labels_and_keep_the_time_shape() {
        let window = 0x8000_0000 | (1 << 10) | 2;
        let input = NotesInput::of(&[
            seg(0, Some(4), 0, " hi "),
            seg(1, Some(1), 65_000, "hello"),
            seg(1, Some(window), 3_725_000, "later"),
            seg(1, Some(1), 3_726_000, "again"),
        ]);
        assert_eq!(
            input.lines,
            [
                "[00:00] {Me}: hi",
                "[01:05] {Speaker 2}: hello",
                "[1:02:05] {Window 2 · Speaker 3}: later",
                "[1:02:06] {Speaker 2}: again",
            ]
        );
        let labels: Vec<(&str, &str)> = input
            .labels
            .iter()
            .map(|(l, k)| (l.as_str(), k.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                ("Me", "me"),
                ("Speaker 2", "them:1"),
                ("Window 2 · Speaker 3", "them:2147484674"),
            ]
        );
    }

    #[test]
    fn the_finishing_marker_remembers_the_length_once_the_wavs_are_gone() {
        let dir = tempfile::tempdir().unwrap();
        // No marker: nothing recorded, and none is created.
        mark_audio_ms(dir.path(), 5_000);
        assert!(!dir.path().join(FINISHING_MARKER).exists());
        assert_eq!(marked_samples(dir.path()), 0);
        // The coordinator's empty marker reads as nothing recorded too.
        std::fs::write(dir.path().join(FINISHING_MARKER), b"").unwrap();
        assert_eq!(marked_samples(dir.path()), 0);
        mark_audio_ms(dir.path(), 2_434_000);
        assert_eq!(marked_samples(dir.path()), 2_434_000 * 16);
    }
}
