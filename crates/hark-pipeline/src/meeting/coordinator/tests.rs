use super::devices::{choose_mic, me_silence_text};
use super::*;

#[test]
fn dropping_the_handle_stops_even_while_a_watcher_owns_a_sender() {
    let (tx, rx) = mpsc::channel();
    let watcher_tx = tx.clone();
    let (done_tx, done) = mpsc::channel();
    let stopped = Arc::new(AtomicBool::new(false));
    let worker_stopped = stopped.clone();
    let thread = std::thread::spawn(move || {
        let _done = done_tx;
        let _watcher_tx = watcher_tx;
        if matches!(
            rx.recv_timeout(Duration::from_secs(10)),
            Ok(Command::Shutdown)
        ) {
            worker_stopped.store(true, Ordering::Release);
        }
    });
    drop(MeetingHandle {
        tx: Some(tx),
        current: CurrentSettings::default(),
        protected: Protection::default(),
        thread: Some(thread),
        done,
    });
    assert!(stopped.load(Ordering::Acquire));
}

#[test]
fn detection_deadlines_wake_before_the_slow_backstop() {
    assert_eq!(
        detection_wait(DETECT_BACKSTOP, Some(5_000), false),
        Duration::from_secs(5)
    );
    assert_eq!(
        detection_wait(DETECT_BACKSTOP, Some(0), false),
        Duration::ZERO
    );
    assert_eq!(
        detection_wait(DETECT_BACKSTOP, None, false),
        DETECT_BACKSTOP
    );
}

#[test]
fn capture_drain_and_auto_stop_deadline_both_bound_the_wait() {
    assert_eq!(
        detection_wait(DETECT_BACKSTOP, Some(15_000), true),
        DRAIN_EVERY
    );
    assert_eq!(
        detection_wait(DETECT_BACKSTOP, Some(15), true),
        Duration::from_millis(15)
    );
    assert_eq!(
        detection_wait(Duration::from_millis(2), Some(15), true),
        Duration::from_millis(2)
    );
}

#[test]
fn detection_mode_follows_enabled_and_auto_detect() {
    let mut s = Settings::default();
    s.meeting.auto_detect = AutoDetect::Auto;
    assert_eq!(detect_config(&s, "x").mode, DetectMode::Auto);
    s.meeting.enabled = false;
    assert_eq!(detect_config(&s, "x").mode, DetectMode::Off);
    s.meeting.enabled = true;
    s.meeting.auto_detect = AutoDetect::Off;
    assert_eq!(detect_config(&s, "x").mode, DetectMode::Off);
}

#[test]
fn the_built_in_app_list_applies_until_the_user_edits_it() {
    let mut s = Settings::default();
    assert_eq!(
        detect_config(&s, "x").apps.len(),
        detect::DEFAULT_APPS.len()
    );
    s.meeting.detect_apps = Some(vec!["zoom.exe".to_string()]);
    assert_eq!(detect_config(&s, "x").apps, ["zoom.exe"]);
}

/// A coordinator over `dir` with every network step switched off.
fn offline(dir: &std::path::Path) -> (Coordinator, Receiver<MeetingEvent>) {
    let mut settings = Settings::default();
    settings.meeting.final_pass = hark_config::FinalPass::None;
    settings.meeting.summary = false;
    settings.meeting.compress_audio = false;
    let (tx, rx) = mpsc::channel();
    let coordinator = Coordinator {
        detector: Detector::new(detect_config(&settings, "x")),
        current: CurrentSettings::new(&settings),
        deferred: Vec::new(),
        settings,
        self_exe: "x".to_string(),
        events: tx,
        meetings_dir: dir.to_path_buf(),
        audio_key: None,
        active: None,
        prompted: None,
        protected: Protection::default(),
        retries: Retries::disabled(),
        refreshes: Refreshes::default(),
        probe_failing: false,
    };
    (coordinator, rx)
}

#[test]
fn immediate_disable_pauses_recovery_before_the_coordinator_receives_the_command() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("m");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(FINISHING_MARKER), []).unwrap();
    let (mut coordinator, rx) = offline(root.path());
    let (tx, commands) = mpsc::channel();
    let (_, done) = mpsc::channel();
    let handle = MeetingHandle {
        current: coordinator.current.clone(),
        tx: Some(tx),
        thread: None,
        protected: coordinator.protected.clone(),
        done,
    };
    let mut settings = coordinator.settings.clone();
    settings.meeting.enabled = false;
    handle.update_settings(&settings);
    assert!(coordinator.settings.meeting.enabled);
    coordinator.recover();
    assert_eq!(coordinator.deferred.len(), 1);
    assert!(dir.join(FINISHING_MARKER).exists());
    assert_eq!(handle.protected_meeting_ids(), ["m"]);
    coordinator.command(commands.try_recv().unwrap());
    assert!(!rx
        .try_iter()
        .any(|e| matches!(e, MeetingEvent::Finished { .. })));

    settings.meeting.enabled = true;
    handle.update_settings(&settings);
    coordinator.command(commands.try_recv().unwrap());
    assert!(coordinator.deferred.is_empty());
    drop(coordinator);
    let finished = rx
        .into_iter()
        .filter(|e| matches!(e, MeetingEvent::Finished { .. }))
        .count();
    assert_eq!(finished, 1);
    assert!(!dir.join(FINISHING_MARKER).exists());
    assert!(handle.protected_meeting_ids().is_empty());
}

#[test]
fn pending_recovery_survives_a_zero_cap_and_still_allows_one_manual_rerun() {
    use crate::meeting::pending;
    use hark_meeting::storage::{plan_eviction, StoredAudio};
    let root = tempfile::tempdir().unwrap();
    let id = "20260927-101500";
    let dir = root.path().join(id);
    let mut spool =
        hark_audio::spool::SpoolWriter::create(&dir.join(hark_audio::spool::ME_FILE)).unwrap();
    spool.append(&[0; 16_000]).unwrap();
    spool.close().unwrap();
    pending::write(&dir, pending::Pending::first(0, 1_000, false)).unwrap();
    // A crash after scheduling but before removing .finishing must not
    // launch a new finisher alongside the scheduler.
    std::fs::write(dir.join(FINISHING_MARKER), b"audio_ms=1000").unwrap();
    let (mut coordinator, rx) = offline(root.path());
    coordinator.settings.meeting.audio_cap_mb = 0;
    coordinator.recover();
    let (_, done) = mpsc::channel();
    let handle = MeetingHandle {
        current: coordinator.current.clone(),
        tx: None,
        thread: None,
        protected: coordinator.protected.clone(),
        done,
    };
    assert!(dir.join(pending::MARKER).is_file());
    assert!(!dir.join(FINISHING_MARKER).exists());
    let recordings = [StoredAudio {
        id: id.into(),
        bytes: 32_044,
        ended_ms: Some(1_000),
    }];
    let events: Vec<_> = rx.try_iter().collect();
    assert!(matches!(
        &events[..],
        [
            MeetingEvent::TranscriptStatus {
                status: Some(crate::meeting::TranscriptStatus::Pending { .. }),
                ..
            },
            MeetingEvent::Finished { .. },
            MeetingEvent::EnforceAudioCap { .. },
        ]
    ));
    let MeetingEvent::EnforceAudioCap { protected } = events.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(protected, &[id]);
    assert!(plan_eviction(&recordings, 0, &[&protected[0]])
        .evict
        .is_empty());
    assert_eq!(handle.protected_meeting_ids(), [id]);
    assert!(
        coordinator.protected.begin(id),
        "waiting permits manual re-run"
    );
    assert!(!coordinator.protected.begin(id), "an upload is exclusive");
    assert!(coordinator.protected.begin("recording"));
    assert_eq!(handle.protected_meeting_ids(), [id, "recording"]);
    coordinator.protected.unschedule(id);
    coordinator.protected.release(id);
    assert_eq!(handle.protected_meeting_ids(), ["recording"]);
}

#[test]
fn live_setup_failure_is_held_until_capture_succeeds() {
    let root = tempfile::tempdir().unwrap();
    let (mut coordinator, rx) = offline(root.path());
    coordinator.settings.meeting.live_transcript = true;
    let mut notices = Vec::new();
    let (engine, _) = coordinator.live_engine(&mut notices, |label| {
        Err(hark_keychain::KeyError::Missing {
            account: label.into(),
            env_var: "TEST".into(),
        })
    });
    assert!(engine.is_none());
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("audio is still recorded"));
    assert!(rx.try_recv().is_err(), "capture has not started");
}

#[test]
fn disabling_detection_retracts_the_prompt_and_ignores_late_acceptance() {
    let root = tempfile::tempdir().unwrap();
    let (mut coordinator, rx) = offline(root.path());
    let mut settings = coordinator.settings.clone();
    settings.meeting.enabled = true;
    settings.meeting.auto_detect = AutoDetect::Ask;
    coordinator.command(Command::Settings(Arc::new(settings.clone())));
    let snapshot = detect::Snapshot {
        users: vec![detect::MicUse {
            app: detect::MicApp::Packaged("MSTeams_8wekyb3d8bbwe".into()),
            in_use: true,
            capture_endpoints: Vec::new(),
        }],
        meeting_windows: Vec::new(),
    };
    coordinator.detector.observe(&snapshot, 0);
    let Verdict::Prompt(app) = coordinator.detector.observe(&snapshot, 6_000) else {
        panic!("expected a Teams prompt");
    };
    coordinator.prompted = Some(app);
    settings.meeting.auto_detect = AutoDetect::Off;
    coordinator.command(Command::Settings(Arc::new(settings)));
    assert!(matches!(rx.try_recv(), Ok(MeetingEvent::PromptRetracted)));
    assert!(coordinator.prompted.is_none());
    coordinator.command(Command::Answer(Answer::Start));
    assert!(coordinator.active.is_none());
    assert!(rx.try_recv().is_err());
}

#[test]
fn failed_archive_recovery_preserves_both_markers_and_prevents_eviction() {
    let dir = tempfile::tempdir().unwrap();
    let id = "20260927-101500";
    let meeting = dir.path().join(id);
    let wav = meeting.join(hark_audio::spool::THEM_FILE);
    let mut spool = hark_audio::spool::SpoolWriter::create(&wav).unwrap();
    spool.append(&[42; 4096]).unwrap();
    spool.close().unwrap();
    let archive = meeting.join(hark_audio::mp3::ARCHIVE_FILE);
    std::fs::write(&archive, b"truncated archive").unwrap();
    let finishing = meeting.join(FINISHING_MARKER);
    let pending = meeting.join(crate::meeting::pending::MARKER);
    std::fs::write(&finishing, b"256").unwrap();
    std::fs::write(&pending, b"pending").unwrap();
    let (mut coordinator, rx) = offline(dir.path());
    coordinator.recover();
    drop(coordinator);
    let events = rx.into_iter().collect::<Vec<_>>();
    assert!(
        matches!(&events[..], [MeetingEvent::EnforceAudioCap { protected }] if protected == &[id])
    );
    assert!(wav.is_file() && archive.is_file());
    assert_eq!(std::fs::read(finishing).unwrap(), b"256");
    assert_eq!(std::fs::read(pending).unwrap(), b"pending");
}

#[test]
fn an_interrupted_finish_is_completed_at_startup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let meeting = dir.path().join("20260927-101500");
    let mut spool =
        hark_audio::spool::SpoolWriter::create(&meeting.join(hark_audio::spool::ME_FILE))
            .expect("spool");
    spool.append(&vec![0i16; 16_000]).expect("append");
    spool.close().expect("close");
    std::fs::write(meeting.join(FINISHING_MARKER), b"").expect("marker");
    // A finished meeting next to it: no marker, so it must be left alone.
    std::fs::create_dir(dir.path().join("20260926-090000")).expect("mkdir");

    let (mut coordinator, rx) = offline(dir.path());
    coordinator.recover();
    // Only the finishers still own event senders. Wait for them all, so a
    // second, unmarked meeting cannot finish unnoticed.
    drop(coordinator);
    let mut finished = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(MeetingEvent::Finished { id, audio_bytes }) => finished.push((id, audio_bytes)),
            Ok(_) => {}
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => panic!("meeting recovery did not finish"),
        }
    }
    assert_eq!(finished.len(), 1, "exactly the marked meeting is finished");
    assert_eq!(finished[0].0, "20260927-101500");
    assert!(finished[0].1 >= 32_000, "the spool is still its audio");
    assert!(!meeting.join(FINISHING_MARKER).exists());
}

#[test]
fn the_mic_is_the_setting_then_the_call_apps_then_the_communications_default() {
    let unused = || -> Option<String> { panic!("looked up after a choice was made") };
    let shure = || Some("Microphone (Shure MV7+)".to_string());
    let chat = || Some("Microphone (Chat-Audeze Maxwell2 ANC)".to_string());
    assert_eq!(
        choose_mic(Some("Mic X".into()), unused, unused)
            .0
            .as_deref(),
        Some("Mic X")
    );
    // 2026-10-14: Teams on the Shure, the communications default muted.
    assert_eq!(choose_mic(None, shure, unused).0, shure());
    assert_eq!(choose_mic(None, || None, chat).0, chat());
    assert_eq!(choose_mic(None, || None, || None).0, None);
}

#[test]
fn playback_warning_uses_render_evidence_only_where_available() {
    use super::devices::playback_notice;
    let warning = playback_notice(None, false, || panic!("unsupported probe")).unwrap();
    assert!(warning.contains("no system audio for 2 minutes"));
    assert!(!warning.contains("is playing"));
    assert!(playback_notice(Some("Teams"), true, || None).is_none());
    assert!(
        playback_notice(Some("Teams"), true, || Some("Headset".into()))
            .unwrap()
            .contains("Teams is playing to Headset")
    );
}

#[test]
fn a_silent_mic_notice_names_the_mic_the_call_app_uses() {
    assert_eq!(
        me_silence_text(
            Some("Microphone (Chat-Audeze Maxwell2 ANC)"),
            Some("Microsoft Teams"),
            Some("Microphone (Shure MV7+)")
        ),
        "Hark hears nothing from Microphone (Chat-Audeze Maxwell2 ANC). Microsoft Teams is \
         using Microphone (Shure MV7+); switch in Settings > Meetings."
    );
    let same = me_silence_text(Some("Mic"), Some("Zoom"), Some("Mic"));
    assert!(same.contains("not muted"), "{same}");
    let unknown = me_silence_text(None, None, None);
    assert!(unknown.starts_with("Hark hears nothing from your default microphone."));
}

#[test]
fn meeting_ids_are_unique_within_the_folder() {
    // A fixed start time: two clock reads straddled a second on a CI
    // runner, so the second id got a new timestamp instead of a suffix.
    let dir = tempfile::tempdir().expect("tempdir");
    let base = "20260929-140127";
    assert_eq!(unique_in(dir.path(), base), base);
    std::fs::create_dir(dir.path().join(base)).expect("mkdir");
    assert_eq!(unique_in(dir.path(), base), "20260929-140127-2");
    std::fs::create_dir(dir.path().join("20260929-140127-2")).expect("mkdir");
    assert_eq!(unique_in(dir.path(), base), "20260929-140127-3");
}
