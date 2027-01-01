//! The Deepgram pass every final pass shares (the finisher's first one, the
//! scheduled retries, and the user's explicit re-run), plus that re-run's
//! worker. Never changes audio, and never changes notes a meeting has: the
//! one exception is making them for a meeting still waiting on a retry
//! whose finisher had no transcript to make them from.
use super::finish::{DEEPGRAM_ACCOUNT, DEEPGRAM_ENV_OVERRIDE};
use super::protection::Protection;
use super::status::{Failure, TranscriptStatus};
use super::{pending, silence, LiveSegment, MeetingEvent};
use hark_config::Settings;
use hark_meeting::storage_fs::is_plain_id;
use hark_stt::meeting::{deepgram_final_pass_encoded, FailureKind, MeetingEncoding};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

/// Protect a manual replacement that failed to commit without granting
/// permission to upload it again on the next launch.
pub(super) const UNSAVED_MARKER: &str = ".transcript-unsaved";

pub(super) struct Job {
    pub id: String,
    pub root: PathBuf,
    pub audio_key: Option<hark_crypto::AudioKey>,
    pub audio_ms: u64,
    pub allow_replace: bool,
    pub settings: Settings,
    pub events: Sender<MeetingEvent>,
    pub protected: Protection,
    pub refreshes: super::notes_refresh::Refreshes,
}

pub(super) fn spawn(job: Job) {
    let events = job.events.clone();
    let id = job.id.clone();
    let protected = job.protected.clone();
    if std::thread::Builder::new()
        .name("hark-meeting-rerun".into())
        .spawn(move || {
            let result = deepgram_pass(
                &job.root,
                &job.id,
                job.audio_ms,
                &job.settings,
                job.audio_key.as_ref(),
            );
            let error = apply_result(&job, result);
            complete(&job.events, &job.protected, &job.id, error);
        })
        .is_err()
    {
        complete(
            &events,
            &protected,
            &id,
            Some("Cannot start the final-pass worker.".into()),
        );
    }
}

fn apply_result(job: &Job, result: Result<Vec<LiveSegment>, Failure>) -> Option<String> {
    let dir = job.root.join(&job.id);
    match result {
        Ok(segments) => {
            let lines = super::finish::NotesInput::of(&segments);
            let speakers = super::speakers::lines_of(&segments);
            if let Err(reason) =
                super::save_transcript(&job.events, |saved| MeetingEvent::Reprocessed {
                    id: job.id.clone(),
                    segments,
                    allow_replace: job.allow_replace,
                    saved,
                })
            {
                job.protected.wait(&job.id);
                if matches!(dir.join(pending::MARKER).try_exists(), Ok(false))
                    && matches!(
                        dir.join(super::finish::FINISHING_MARKER).try_exists(),
                        Ok(false)
                    )
                {
                    if let Err(e) = std::fs::File::create_new(dir.join(UNSAVED_MARKER)) {
                        if e.kind() != std::io::ErrorKind::AlreadyExists {
                            log::warn!("meeting {}: cannot mark unsaved transcript ({e})", job.id);
                        }
                    }
                }
                return Some(reason);
            }
            // Commit is what invalidates names and notes, not the provider response.
            let needs_notes = matches!(pending::read(&dir), Ok(Some(p)) if p.needs_notes);
            super::finish::clear_marker(&job.id, &dir);
            if let Err(e) = std::fs::remove_file(dir.join(UNSAVED_MARKER)) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!(
                        "meeting {}: cannot clear unsaved transcript marker ({e})",
                        job.id
                    );
                }
            }
            report_status(job, None);
            super::speakers::name_speakers(&job.settings, &job.id, &speakers, &job.events);
            if needs_notes && job.settings.meeting.summary {
                super::finish::send_notes(&job.settings, &job.id, &lines, &job.events);
            } else if job.settings.meeting.summary {
                // The transaction baked old names into the notes. Refresh them
                // for the new speakers, leaving a meeting without notes alone.
                let request = super::NotesRequest {
                    id: job.id.clone(),
                    lines: speakers
                        .iter()
                        .map(|l| (l.start_ms, l.key, l.text.clone()))
                        .collect(),
                    requested_ms: pending::unix_now_ms(),
                };
                job.refreshes.request(request, &job.settings, &job.events);
            }
            None
        }
        Err(failure) => {
            report_status(job, Some(failure));
            Some(format!(
                "{} Your previous transcript is unchanged.",
                failure.message()
            ))
        }
    }
}

fn report_status(job: &Job, failure: Option<Failure>) {
    let dir = job.root.join(&job.id);
    if let Some(status) = settle(&job.root, &job.id, failure) {
        if [
            pending::MARKER,
            super::finish::FINISHING_MARKER,
            UNSAVED_MARKER,
        ]
        .iter()
        .all(|name| matches!(dir.join(name).try_exists(), Ok(false)))
        {
            job.protected.unschedule(&job.id);
        }
        let _ = job.events.send(MeetingEvent::TranscriptStatus {
            id: job.id.clone(),
            status,
        });
    }
}

/// The status an explicit re-run leaves behind (`None`: leave it alone). A
/// success or a failure no retry can fix ends any schedule; a network
/// failure while retries are scheduled keeps them going.
fn settle(root: &Path, id: &str, failure: Option<Failure>) -> Option<Option<TranscriptStatus>> {
    if !is_plain_id(id) {
        return None;
    }
    let dir = root.join(id);
    match failure {
        None => {
            pending::remove(&dir);
            Some(None)
        }
        Some(failure) => match pending::read(&dir) {
            Ok(Some(scheduled)) if failure.keeps_schedule() => Some(Some(scheduled.status())),
            Err(_) if failure.keeps_schedule() => None,
            _ => {
                pending::remove(&dir);
                Some(Some(TranscriptStatus::Failed(failure)))
            }
        },
    }
}

fn complete(
    events: &Sender<MeetingEvent>,
    protected: &Protection,
    id: &str,
    error: Option<String>,
) {
    let _ = events.send(MeetingEvent::ReprocessFinished {
        id: id.into(),
        error,
    });
    protected.release(id);
    protected.enforce_cap(events);
}

/// One Deepgram final pass over a retained recording: the archive when there
/// is one (8x smaller than the WAVs on a slow uplink), else the WAVs. Checks
/// for silence before anything is uploaded. Blocking; worker threads only.
pub(super) fn deepgram_pass(
    root: &Path,
    id: &str,
    audio_ms: u64,
    settings: &Settings,
    audio_key: Option<&hark_crypto::AudioKey>,
) -> Result<Vec<LiveSegment>, Failure> {
    let audio = open_audio(root, id, audio_key).map_err(|_| Failure::NoAudio)?;
    let audio_ms = if audio_ms == 0 {
        // A torn marker says nothing about the existence or length of the
        // recording. Only measure it after open_audio's path checks.
        recording_ms(&root.join(id), audio.encoding, audio_key)?
    } else {
        audio_ms
    };
    if silence::recording_is_silent_with_key(&root.join(id), audio_key) {
        log::info!("meeting {id}: recording is silent; nothing uploaded");
        return Err(Failure::Silent);
    }
    let key = hark_keychain::resolve_key_for(DEEPGRAM_ENV_OVERRIDE, DEEPGRAM_ACCOUNT)
        .map_err(key_failure)?;
    let client = hark_stt::meeting::final_pass_client().map_err(|_| Failure::Setup)?;
    log::info!(
        "meeting {id}: final pass uploading {} bytes ({:?})",
        audio.len,
        audio.encoding
    );
    let segments = deepgram_final_pass_encoded(
        &client,
        "https://api.deepgram.com",
        &key,
        audio.reader,
        audio.len,
        &settings.spellbook.terms(),
        audio_ms,
        audio.encoding,
    )
    .map_err(|e| {
        // Safe to log: no SttError variant carries a key, a body or audio.
        log::warn!("meeting {id}: final pass failed ({e})");
        Failure::Stt(FailureKind::of(&e))
    })?;
    if segments.is_empty() {
        return Err(Failure::Empty);
    }
    let corrector = hark_spellbook::Corrector::new(&settings.spellbook.corrector_entries());
    Ok(segments
        .into_iter()
        .map(|s| LiveSegment {
            channel: s.channel.min(1),
            speaker: s.speaker,
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            text: corrector.correct(&s.text).0,
        })
        .collect())
}

fn key_failure(error: hark_keychain::KeyError) -> Failure {
    use hark_keychain::KeyError;
    match error {
        // The storage errors never come from a provider key lookup; if one did,
        // the keychain is the thing to look at, not a missing provider key.
        KeyError::Backend { .. } | KeyError::StorageKeyMissing | KeyError::StorageKeyOverridden => {
            Failure::Keychain
        }
        KeyError::Missing { .. } | KeyError::EmptyKey { .. } => Failure::NoKey,
    }
}

/// Only needed when no saved duration survived. Read the archive in
/// bounded chunks, using its gapless decoder just like audio export.
pub(super) fn recording_ms(
    dir: &Path,
    encoding: MeetingEncoding,
    audio_key: Option<&hark_crypto::AudioKey>,
) -> Result<u64, Failure> {
    let frames = match encoding {
        MeetingEncoding::Wav => hark_audio::spool_pair_frames_with_key(
            &dir.join(hark_audio::spool::ME_FILE),
            &dir.join(hark_audio::spool::THEM_FILE),
            audio_key,
        )
        .map_err(|_| Failure::NoAudio)?,
        MeetingEncoding::Mp3 => {
            let archive = hark_audio::MeetingAudio::Archive(dir.join(hark_audio::ARCHIVE_FILE));
            hark_audio::mp3::stereo_chunks_with_key(&archive, audio_key)
                .map_err(|_| Failure::NoAudio)?
                .try_fold(0u64, |frames, chunk| {
                    let (left, right) = chunk.map_err(|_| Failure::NoAudio)?;
                    Ok(frames + left.len().max(right.len()) as u64)
                })?
        }
    };
    if frames == 0 {
        return Err(Failure::NoAudio);
    }
    Ok((frames * 1000).div_ceil(u64::from(hark_meeting::SAMPLE_RATE)))
}

struct AudioBody {
    reader: Box<dyn Read + Send>,
    len: u64,
    encoding: MeetingEncoding,
}

/// Restrict uploads to real files in the selected recording's real directory.
fn open_audio(
    root: &Path,
    id: &str,
    audio_key: Option<&hark_crypto::AudioKey>,
) -> std::io::Result<AudioBody> {
    let invalid = || {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "invalid recording path",
        )
    };
    if !is_plain_id(id) {
        return Err(invalid());
    }
    let root = root.canonicalize()?;
    let dir = root.join(id);
    if !std::fs::symlink_metadata(&dir)?.file_type().is_dir()
        || dir.canonicalize()?.parent() != Some(root.as_path())
    {
        return Err(invalid());
    }
    // Prefer the completed archive. No decoding or re-encoding: channel separation stays intact.
    let archive = dir.join(hark_audio::ARCHIVE_FILE);
    if archive.try_exists()? {
        if !std::fs::symlink_metadata(&archive)?.file_type().is_file() {
            return Err(invalid());
        }
        let (reader, len) = hark_audio::open_archive_reader(&archive, audio_key)?;
        if len == 0 {
            return Err(invalid());
        }
        return Ok(AudioBody {
            reader,
            len,
            encoding: MeetingEncoding::Mp3,
        });
    }
    let me = dir.join(hark_audio::spool::ME_FILE);
    let them = dir.join(hark_audio::spool::THEM_FILE);
    for file in [&me, &them] {
        if file.try_exists()? && !std::fs::symlink_metadata(file)?.file_type().is_file() {
            return Err(invalid());
        }
    }
    if hark_audio::spool_pair_frames_with_key(&me, &them, audio_key)? == 0 {
        return Err(invalid());
    }
    let (reader, len) = hark_audio::stereo_wav_reader_with_key(&me, &them, audio_key)?;
    Ok(AudioBody {
        reader,
        len,
        encoding: MeetingEncoding::Wav,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_committed_manual_replacement_clears_markers_and_names_speakers() {
        for pending_retry in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join("m");
            std::fs::create_dir(&dir).unwrap();
            if pending_retry {
                pending::write(&dir, pending::Pending::first(0, 10_000, false)).unwrap();
            }
            let (events, rx) = std::sync::mpsc::channel();
            let mut settings = Settings::default();
            settings.meeting.summary = false;
            settings.meeting.guess_speaker_names = false;
            settings.meeting.your_name = "Fixture".into();
            let job = Job {
                events,
                settings,
                id: "m".into(),
                root: root.path().into(),
                audio_key: None,
                audio_ms: 10_000,
                allow_replace: !pending_retry,
                protected: Protection::default(),
                refreshes: Default::default(),
            };
            if pending_retry {
                job.protected.wait("m");
            }
            let replace = |job: Job, result| {
                assert!(job.protected.begin("m"));
                let worker = std::thread::spawn(move || {
                    let error = apply_result(&job, Ok(vec![]));
                    complete(&job.events, &job.protected, &job.id, error);
                    job
                });
                let MeetingEvent::Reprocessed {
                    saved,
                    allow_replace,
                    ..
                } = rx.recv().unwrap()
                else {
                    panic!("expected a replacement request");
                };
                assert_eq!(allow_replace, !pending_retry);
                assert_eq!(dir.join(pending::MARKER).exists(), pending_retry);
                saved.send(result).unwrap();
                worker.join().unwrap()
            };
            let job = replace(job, Err("database unavailable".into()));
            assert!(matches!(&rx.try_iter().collect::<Vec<_>>()[..], [
                MeetingEvent::ReprocessFinished { error: Some(reason), .. },
                MeetingEvent::EnforceAudioCap { protected }
            ] if reason == "database unavailable" && protected == &["m"]));
            assert_eq!(dir.join(pending::MARKER).exists(), pending_retry);
            assert_eq!(dir.join(UNSAVED_MARKER).exists(), !pending_retry);
            assert!(!dir.join(super::super::finish::FINISHING_MARKER).exists());
            let job = replace(job, Ok(crate::meeting::SaveOutcome::Replaced));
            assert!(matches!(&rx.try_iter().collect::<Vec<_>>()[..], [
                MeetingEvent::TranscriptStatus { status: None, .. },
                MeetingEvent::SpeakerNames { .. },
                MeetingEvent::ReprocessFinished { error: None, .. },
                MeetingEvent::EnforceAudioCap { protected },
            ] if protected.is_empty()));
            assert!(job.protected.ids().is_empty());
            assert!(!dir.join(pending::MARKER).exists());
            assert!(!dir.join(UNSAVED_MARKER).exists());
        }
    }

    #[test]
    fn archive_is_uploaded_byte_for_byte_and_traversal_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("meeting");
        std::fs::create_dir(&dir).unwrap();
        let bytes = b"test stereo archive bytes";
        std::fs::write(dir.join(hark_audio::ARCHIVE_FILE), bytes).unwrap();
        let mut audio = open_audio(root.path(), "meeting", None).unwrap();
        assert_eq!(audio.encoding, MeetingEncoding::Mp3);
        assert_eq!(audio.len, bytes.len() as u64);
        let mut actual = Vec::new();
        audio.reader.read_to_end(&mut actual).unwrap();
        assert_eq!(actual, bytes);
        for id in ["../meeting", "", ".", "..", "C:meeting", "a\\b"] {
            assert!(open_audio(root.path(), id, None).is_err());
        }
    }
    #[test]
    fn completion_releases_only_its_own_protection_and_reports_failure() {
        let (tx, rx) = std::sync::mpsc::channel();
        let protected = Protection::default();
        assert!(protected.begin("old"));
        assert!(protected.begin("recording"));
        complete(&tx, &protected, "old", Some("failed".into()));
        assert!(matches!(
            rx.recv().unwrap(),
            MeetingEvent::ReprocessFinished { error: Some(_), .. }
        ));
        assert!(
            matches!(rx.recv().unwrap(), MeetingEvent::EnforceAudioCap { protected } if protected == ["recording"])
        );
    }
    #[test]
    fn a_silent_recording_is_never_uploaded() {
        // Silence is decided before the key or the network are touched, so
        // this needs neither.
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("meeting");
        std::fs::create_dir(&dir).unwrap();
        for file in [hark_audio::spool::ME_FILE, hark_audio::spool::THEM_FILE] {
            let mut spool = hark_audio::spool::SpoolWriter::create(&dir.join(file)).unwrap();
            spool.append(&vec![0i16; 32_000]).unwrap();
            spool.close().unwrap();
        }
        let result = deepgram_pass(root.path(), "meeting", 2_000, &Settings::default(), None);
        assert!(matches!(result, Err(Failure::Silent)));
        assert!(matches!(
            deepgram_pass(root.path(), "../meeting", 2_000, &Settings::default(), None),
            Err(Failure::NoAudio)
        ));
    }

    #[test]
    fn keychain_outage_preserves_a_schedule_but_a_missing_key_ends_it() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        let scheduled = pending::Pending::first(0, 1_000, true);
        pending::write(&dir, scheduled).unwrap();
        let error = key_failure(hark_keychain::KeyError::Backend {
            account: DEEPGRAM_ACCOUNT.into(),
            detail: "unavailable".into(),
        });
        assert_eq!(error, Failure::Keychain);
        assert_eq!(
            settle(root.path(), "m", Some(error)),
            Some(Some(scheduled.status()))
        );
        assert_eq!(pending::read(&dir).unwrap(), Some(scheduled));
        let missing = key_failure(hark_keychain::KeyError::Missing {
            account: DEEPGRAM_ACCOUNT.into(),
            env_var: DEEPGRAM_ENV_OVERRIDE.into(),
        });
        assert_eq!(missing, Failure::NoKey);
        assert_eq!(
            settle(root.path(), "m", Some(missing)),
            Some(Some(TranscriptStatus::Failed(Failure::NoKey)))
        );
        assert_eq!(pending::read(&dir).unwrap(), None);
    }

    #[test]
    fn unknown_duration_can_be_measured_from_encrypted_wavs_and_their_archive() {
        let root = tempfile::tempdir().unwrap();
        let key = hark_crypto::AudioKey::new(1, [7; 32]);
        let dir = root.path().join("m");
        for (file, frames) in [
            (hark_audio::spool::ME_FILE, 16_000),
            (hark_audio::spool::THEM_FILE, 32_000),
        ] {
            let mut spool =
                hark_audio::spool::SpoolWriter::create_encrypted(&dir.join(file), &key).unwrap();
            spool.append(&vec![0; frames]).unwrap();
            spool.close().unwrap();
        }
        assert_eq!(
            recording_ms(&dir, MeetingEncoding::Wav, Some(&key)),
            Ok(2_000)
        );
        hark_audio::compress_meeting_dir_with_key(&dir, Some(&key)).unwrap();
        assert!(dir.join(hark_audio::ARCHIVE_FILE).is_file());
        assert_eq!(
            recording_ms(&dir, MeetingEncoding::Mp3, Some(&key)),
            Ok(2_000)
        );
        assert!(matches!(
            deepgram_pass(root.path(), "m", 0, &Settings::default(), Some(&key)),
            Err(Failure::Silent)
        ));
    }

    #[test]
    fn a_rerun_ends_the_schedule_unless_the_network_is_still_down() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("m");
        std::fs::create_dir(&dir).unwrap();
        let scheduled = pending::Pending::first(0, 1_000, false);
        let network = Failure::Stt(FailureKind::Network);

        pending::write(&dir, scheduled).unwrap();
        assert_eq!(
            settle(root.path(), "m", Some(network)),
            Some(Some(scheduled.status())),
            "still offline: the schedule carries on"
        );
        assert!(pending::read(&dir).unwrap().is_some());

        let auth = Failure::Stt(FailureKind::Auth);
        assert_eq!(
            settle(root.path(), "m", Some(auth)),
            Some(Some(TranscriptStatus::Failed(auth)))
        );
        assert!(
            pending::read(&dir).unwrap().is_none(),
            "a 4xx ends the schedule"
        );

        pending::write(&dir, scheduled).unwrap();
        assert_eq!(settle(root.path(), "m", None), Some(None));
        assert!(
            pending::read(&dir).unwrap().is_none(),
            "success ends the schedule"
        );

        assert_eq!(
            settle(root.path(), "m", Some(network)),
            Some(Some(TranscriptStatus::Failed(network))),
            "no schedule: an explicit re-run reports, it does not start one"
        );
        assert_eq!(settle(root.path(), "../m", None), None);
    }

    #[test]
    fn missing_and_empty_recordings_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        assert!(open_audio(root.path(), "missing", None).is_err());
        std::fs::create_dir(root.path().join("empty")).unwrap();
        assert!(open_audio(root.path(), "empty", None).is_err());
        std::fs::write(root.path().join("empty/audio.mp3"), []).unwrap();
        assert!(open_audio(root.path(), "empty", None).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn symlinked_archive_cannot_be_uploaded() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("meeting")).unwrap();
        std::fs::write(root.path().join("private"), b"secret").unwrap();
        std::os::unix::fs::symlink(
            root.path().join("private"),
            root.path().join("meeting/audio.mp3"),
        )
        .unwrap();
        assert!(open_audio(root.path(), "meeting", None).is_err());
    }
}
