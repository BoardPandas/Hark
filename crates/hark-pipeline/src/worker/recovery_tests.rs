use super::*;
use crate::lifecycle::RunControl;
use hark_stt::{SttError, Transcript};
use std::cell::Cell;
use std::sync::mpsc;

struct RetiringProvider {
    control: Arc<RunControl>,
    calls: Arc<AtomicU64>,
    timeout: bool,
}

impl SttProvider for RetiringProvider {
    fn transcribe(&self, _: &[u8]) -> Result<Transcript, SttError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.control.cancel();
        if self.timeout {
            Err(SttError::Timeout {
                provider: "test".into(),
                configured_ms: 1,
            })
        } else {
            Ok(Transcript {
                text: "a completed test dictation".into(),
                cleaned: None,
                request_ms: 1,
            })
        }
    }
    fn label(&self) -> &str {
        "test"
    }
}

pub(super) fn worker(provider: Box<dyn SttProvider>, control: Arc<RunControl>) -> Worker {
    let (producer, consumer) = hark_audio::ring::ring(48_000);
    producer.push(&vec![0.25; 48_000]);
    let (events, _) = mpsc::channel();
    Worker {
        consumer,
        sample_rate: 16_000,
        window: WindowParams {
            preroll_ms: 0,
            tail_ms: 0,
            ..Default::default()
        },
        inject: InjectSettings::default(),
        provider: Some(provider),
        live: None,
        cloud_label: "test".into(),
        local: None,
        corrector: Corrector::new(&[]),
        expander: Expander::new(&[]),
        cleanup: Cleanup::default(),
        editor: Err("off in this test".into()),
        prewarm_url: None,
        client: hark_stt::shared_client().unwrap(),
        stream_model: "test".into(),
        batch_model: "test".into(),
        strip_single_word_period: false,
        track_apps: false,
        events,
        recording: Arc::new(AtomicBool::new(false)),
        control,
        discontinuities: Arc::new(AtomicU64::new(0)),
        held: None,
        last_text: Default::default(),
    }
}

#[test]
fn retiring_during_stt_prevents_late_injection() {
    let control = Arc::new(RunControl::default());
    let provider = RetiringProvider {
        control: control.clone(),
        calls: Arc::new(AtomicU64::new(0)),
        timeout: false,
    };
    let mut worker = worker(Box::new(provider), control);
    let injected = Cell::new(false);
    let state = dictate(
        &mut worker,
        16_000,
        32_000,
        PipelineState::Transcribing,
        LiveTurn::default(),
        AppLookup::default(),
        |_, _| {
            injected.set(true);
            Ok(())
        },
    );
    assert_eq!(state, PipelineState::Idle);
    assert!(
        !injected.get(),
        "a retired provider result must never reach the focused application"
    );
}

#[test]
fn retiring_during_timeout_prevents_retry_and_clip_retention() {
    let control = Arc::new(RunControl::default());
    let calls = Arc::new(AtomicU64::new(0));
    let provider = RetiringProvider {
        control: control.clone(),
        calls: calls.clone(),
        timeout: true,
    };
    let mut worker = worker(Box::new(provider), control);
    let empty = tempfile::tempdir().unwrap();
    worker.local = Some(LocalPlan::preloading_backup(empty.path().into()));
    let (events, received) = mpsc::channel();
    worker.events = events;
    dictate(
        &mut worker,
        16_000,
        32_000,
        PipelineState::Transcribing,
        LiveTurn::default(),
        AppLookup::default(),
        |_, _| panic!("no transcript"),
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        1,
        "retired work cannot start a retry"
    );
    assert!(worker.held.is_none(), "a retired pipeline keeps no audio");
    assert!(
        received.try_recv().is_err(),
        "retirement is not a failed dictation or a reason to load Backup"
    );
}

#[test]
fn unusable_primary_reports_an_on_device_error_and_keeps_the_clip() {
    let settings = hark_config::Settings::from_toml(
        "[local_stt]\nmode = 'primary'\nmodel = 'unknown-model'\n",
    )
    .unwrap();
    let mut worker = worker(
        Box::new(SuccessfulProvider),
        Arc::new(RunControl::default()),
    );
    worker.local = crate::plan::build_local(&settings);
    assert!(worker.local.is_none());
    worker.provider = crate::plan::batch_adapter(
        &settings.local_stt,
        false,
        &crate::provider_config(&settings, String::new()).unwrap(),
        worker.client.clone(),
    )
    .unwrap();
    assert!(worker.provider.is_none());
    let (events, received) = mpsc::channel();
    worker.events = events;
    dictate(
        &mut worker,
        16_000,
        32_000,
        PipelineState::Transcribing,
        LiveTurn::default(),
        AppLookup::default(),
        |_, _| panic!("cannot inject without a transcript"),
    );
    let PipelineEvent::Failed {
        stage: FailStage::Transcribe,
        detail,
    } = received.try_recv().unwrap()
    else {
        panic!("expected a transcription failure");
    };
    assert!(
        detail.contains("on-device") && !detail.contains("cloud"),
        "{detail}"
    );
    assert!(worker.held.is_some());
}

struct TimeoutProvider(Arc<AtomicU64>);
impl SttProvider for TimeoutProvider {
    fn transcribe(&self, _: &[u8]) -> Result<Transcript, SttError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Err(SttError::Timeout {
            provider: "test".into(),
            configured_ms: 1,
        })
    }
    fn label(&self) -> &str {
        "test"
    }
}

struct BrokenLive {
    refuse_start: bool,
}
impl LiveStt for BrokenLive {
    fn start_session(&self) -> Result<Box<dyn hark_stt::LiveSession>, SttError> {
        if self.refuse_start {
            return Err(SttError::Http {
                provider: "test".into(),
                detail: "connection refused".into(),
            });
        }
        Ok(Box::new(BrokenSession))
    }
}
struct BrokenSession;
impl hark_stt::LiveSession for BrokenSession {
    fn push(&mut self, _: &[f32]) -> Result<(), SttError> {
        Err(SttError::Http {
            provider: "test".into(),
            detail: "connection closed".into(),
        })
    }
    fn finish(&mut self) -> Result<Transcript, SttError> {
        panic!("failed session cannot finish")
    }
}

#[test]
fn failed_live_open_or_mid_hold_send_allows_only_one_batch_replay() {
    for refuse_start in [false, true] {
        let calls = Arc::new(AtomicU64::new(0));
        let mut worker = worker(
            Box::new(TimeoutProvider(calls.clone())),
            Arc::new(RunControl::default()),
        );
        let adapter = BrokenLive { refuse_start };
        let mut turn = LiveTurn::start(
            Some(&adapter),
            &worker.consumer,
            16_000,
            16_000,
            &worker.window,
        );
        if !refuse_start {
            assert!(turn.push_available().is_err());
        }
        assert!(!turn.is_streaming());
        dictate(
            &mut worker,
            16_000,
            32_000,
            PipelineState::Transcribing,
            turn,
            AppLookup::default(),
            |_, _| panic!("no transcript"),
        );
        assert_eq!(
            calls.load(Ordering::Relaxed),
            1,
            "live attempt already spent the first cloud request (refuse_start={refuse_start})"
        );
    }
}

/// A live adapter whose sessions accept audio and then either deliver a
/// transcript or fail at finalise, as an empty or broken stream does.
struct ScriptedLive {
    delivers: bool,
}
impl LiveStt for ScriptedLive {
    fn start_session(&self) -> Result<Box<dyn hark_stt::LiveSession>, SttError> {
        Ok(Box::new(ScriptedSession {
            delivers: self.delivers,
        }))
    }
}
struct ScriptedSession {
    delivers: bool,
}
impl hark_stt::LiveSession for ScriptedSession {
    fn push(&mut self, _: &[f32]) -> Result<(), SttError> {
        Ok(())
    }
    fn finish(&mut self) -> Result<Transcript, SttError> {
        if !self.delivers {
            return Err(SttError::Provider {
                provider: "test".into(),
                detail: "the stream returned an empty transcript".into(),
            });
        }
        Ok(Transcript {
            text: "streamed words".into(),
            cleaned: None,
            request_ms: 1,
        })
    }
}

#[test]
fn the_record_names_the_model_of_the_path_that_produced_the_text() {
    // OpenAI Live streams to gpt-live-transcribe and falls back to batch
    // gpt-transcribe. History crediting the realtime model with a batch
    // rescue would point a user at the wrong model for what they read.
    // A release can also cross the one-second limit between pump ticks.
    // At the limit the live session can still include the configured tail.
    for (delivers, up_abs, model, text) in [
        (true, 32_000, "live-model", "streamed words"),
        (false, 32_000, "batch-model", "a completed test dictation"),
        (true, 32_001, "batch-model", "a completed test dictation"),
    ] {
        let mut worker = worker(
            Box::new(SuccessfulProvider),
            Arc::new(RunControl::default()),
        );
        worker.stream_model = "live-model".into();
        worker.batch_model = "batch-model".into();
        worker.window = WindowParams {
            max_hold_s: 1,
            ..Default::default()
        };
        let (events, received) = mpsc::channel();
        worker.events = events;
        let adapter = ScriptedLive { delivers };
        let turn = LiveTurn::start(
            Some(&adapter),
            &worker.consumer,
            16_000,
            16_000,
            &worker.window,
        );
        dictate(
            &mut worker,
            16_000,
            up_abs,
            PipelineState::Transcribing,
            turn,
            AppLookup::default(),
            |_, _| Ok(()),
        );
        let record = received
            .try_iter()
            .find_map(|event| match event {
                PipelineEvent::Injected(record) => Some(record),
                _ => None,
            })
            .unwrap_or_else(|| panic!("the dictation is injected (delivers={delivers})"));
        assert_eq!(record.stt_model, model, "delivers={delivers}");
        assert_eq!(record.raw_text, text, "delivers={delivers}");
        assert_eq!(record.stt_provider, "test");
        assert_eq!(record.audio_ms, 1_450, "pre-roll + capped hold + tail");
    }
}

#[test]
fn overlong_live_hold_keeps_healthy_batch_ahead_of_ready_backup() {
    let empty = tempfile::tempdir().unwrap();
    for timer_tick in [false, true] {
        let mut worker = worker(
            Box::new(SuccessfulProvider),
            Arc::new(RunControl::default()),
        );
        worker.window.max_hold_s = 1;
        worker.batch_model = "batch".into();
        let backup = LocalPlan::preloading_backup(empty.path().into());
        assert!(backup.is_ready());
        worker.local = Some(backup);
        let (events, received) = mpsc::channel();
        worker.events = events;
        let mut turn = LiveTurn::start(
            Some(&ScriptedLive { delivers: true }),
            &worker.consumer,
            16_000,
            16_000,
            &worker.window,
        );
        // The timer can notice expiry first, or the release can beat it.
        if timer_tick {
            turn.push_available().unwrap();
        }
        dictate(
            &mut worker,
            16_000,
            48_000,
            PipelineState::Transcribing,
            turn,
            AppLookup::default(),
            |_, _| Ok(()),
        );
        let PipelineEvent::Injected(record) = received.try_recv().unwrap() else {
            panic!("expected batch injection without loading Backup (timer_tick={timer_tick})")
        };
        assert_eq!(record.stt_model, "batch");
        assert_eq!(record.raw_text, "a completed test dictation");
        assert_eq!(record.audio_ms, 1_000);
    }
}

#[test]
fn overlong_live_hold_replays_the_most_recent_second_only_once() {
    let calls = Arc::new(AtomicU64::new(0));
    let mut worker = worker(
        Box::new(TimeoutProvider(calls.clone())),
        Arc::new(RunControl::default()),
    );
    worker.window.max_hold_s = 1;
    let (producer, consumer) = hark_audio::ring::ring(48_000);
    worker.consumer = consumer;
    let mut turn = LiveTurn::start(
        Some(&ScriptedLive { delivers: true }),
        &worker.consumer,
        0,
        16_000,
        &worker.window,
    );
    producer.push(&vec![0.25; 16_000]);
    turn.push_available().unwrap();
    producer.push(&vec![0.5; 16_000]);
    turn.push_available().unwrap();
    dictate(
        &mut worker,
        0,
        32_000,
        PipelineState::Transcribing,
        turn,
        AppLookup::default(),
        |_, _| panic!("the overlong stream must not be injected"),
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let held = worker.held.unwrap();
    assert_eq!(held.audio_ms, 1_000);
    assert_eq!(held.samples.len(), 16_000);
    assert!(held.samples.iter().all(|&sample| sample == 0.5));
}

struct RetiringCleaner(Arc<RunControl>);
impl CleanupProvider for RetiringCleaner {
    fn clean(&self, _: &str) -> Result<hark_voice::Cleaned, hark_voice::CleanupError> {
        self.0.cancel();
        Ok(hark_voice::Cleaned {
            text: "a completed test dictation".into(),
            request_ms: 1,
        })
    }
    fn label(&self) -> &str {
        "test"
    }
}

struct SuccessfulProvider;

#[test]
fn stopping_during_an_admitted_paste_preserves_the_replacement_seed() {
    for delivered in [true, false] {
        let control = Arc::new(RunControl::default());
        let mut worker = worker(Box::new(SuccessfulProvider), control.clone());
        let slot = worker.last_text.clone();
        slot.set(Some("previous".into()));
        let (tx, rx) = mpsc::channel();
        worker.events = tx;
        dictate(
            &mut worker,
            16_000,
            32_000,
            PipelineState::Transcribing,
            LiveTurn::default(),
            AppLookup::default(),
            |text, _| {
                control.cancel();
                assert_eq!(slot.get().as_deref(), Some(text));
                assert!(rx.try_recv().is_err(), "no UI delivery yet");
                if delivered {
                    Ok(())
                } else {
                    Err(hark_inject::InjectError::Typing("denied".into()))
                }
            },
        );
        drop(worker);
        assert_eq!(slot.get().as_deref(), Some("a completed test dictation"));
        assert!(match rx.recv().unwrap() {
            PipelineEvent::Injected(_) => delivered,
            PipelineEvent::NotPasted { .. } => !delivered,
            _ => false,
        });
    }
}

impl SttProvider for SuccessfulProvider {
    fn transcribe(&self, _: &[u8]) -> Result<Transcript, SttError> {
        Ok(Transcript {
            text: "a completed test dictation".into(),
            cleaned: None,
            request_ms: 1,
        })
    }
    fn label(&self) -> &str {
        "test"
    }
}

#[test]
fn retiring_during_cleanup_prevents_late_injection() {
    let control = Arc::new(RunControl::default());
    let mut worker = worker(Box::new(SuccessfulProvider), control.clone());
    worker.cleanup.default = Some(CleanupPlan {
        cleaner: Box::new(RetiringCleaner(control)),
        voice: Voice::Clean,
        model: "test".into(),
        skip_below_words: 0,
        max_expansion_ratio: 2.0,
        prewarm_url: None,
    });
    dictate(
        &mut worker,
        16_000,
        32_000,
        PipelineState::Transcribing,
        LiveTurn::default(),
        AppLookup::default(),
        |_, _| panic!("cancelled cleanup must not inject"),
    );
}

/// Answers with its own name, so a test can read which voice ran.
struct NamedCleaner(&'static str);

impl CleanupProvider for NamedCleaner {
    fn clean(&self, _: &str) -> Result<hark_voice::Cleaned, hark_voice::CleanupError> {
        Ok(hark_voice::Cleaned {
            text: self.0.into(),
            request_ms: 1,
        })
    }
    fn label(&self) -> &str {
        "test"
    }
}

#[test]
fn each_app_gets_its_own_voice_and_its_name_is_kept_only_with_consent() {
    let plan = |voice, name| {
        Some(CleanupPlan {
            cleaner: Box::new(NamedCleaner(name)),
            voice,
            model: "test".into(),
            skip_below_words: 0,
            max_expansion_ratio: 0.0,
            prewarm_url: None,
        })
    };
    let rule = |app: &str, voice| hark_config::AppVoice {
        app: app.into(),
        voice,
    };
    for (app, track_apps, text, voice) in [
        (Some("SLACK"), true, "a casual test dictation", "casual"),
        (Some("slack"), false, "a casual test dictation", "casual"),
        (Some("notepad"), true, "a clean test dictation", "clean"),
        (None, true, "a clean test dictation", "clean"),
        (Some("code"), true, "a completed test dictation", "verbatim"),
    ] {
        let mut worker = worker(
            Box::new(SuccessfulProvider),
            Arc::new(RunControl::default()),
        );
        worker.track_apps = track_apps;
        worker.cleanup = Cleanup {
            default: plan(Voice::Clean, "a clean test dictation"),
            apps: vec![
                AppVoice {
                    rule: rule("Slack", hark_config::VoiceName::Casual),
                    plan: plan(Voice::Casual, "a casual test dictation"),
                },
                AppVoice {
                    rule: rule("code", hark_config::VoiceName::Verbatim),
                    plan: None,
                },
            ],
        };
        let (events, received) = mpsc::channel();
        worker.events = events;
        dictate(
            &mut worker,
            16_000,
            32_000,
            PipelineState::Transcribing,
            LiveTurn::default(),
            app.map(AppLookup::found).unwrap_or_default(),
            |injected, _| {
                assert_eq!(injected, text, "{app:?}");
                Ok(())
            },
        );
        let Ok(PipelineEvent::Injected(record)) = received.recv() else {
            panic!("{app:?} was not delivered");
        };
        assert_eq!(record.voice, voice, "{app:?}");
        let kept = app.filter(|_| track_apps);
        assert_eq!(record.foreground_app.as_deref(), kept);
    }
}

/// Good test: when this failed "at random" in CI it was right. The worker told
/// the UI a hold was cancelled before it had reopened for the next one (fixed in
/// 0.74.2). If it fails again, look for a race before calling it flaky.
#[test]
fn worker_reopens_admission_after_a_gated_hold() {
    let control = Arc::new(RunControl::default());
    let mut worker = worker(
        Box::new(TimeoutProvider(Arc::new(AtomicU64::new(0)))),
        control.clone(),
    );
    worker.provider = None; // No prewarm or external calls in this test.
    let (events, received) = mpsc::channel();
    let receive = || {
        received
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
    };
    worker.events = events;
    let (tx, raw) = mpsc::channel();
    let (routed, commands) = crate::input::route(
        raw,
        worker.consumer.reader(),
        crate::hands_free::HandsFree::new(false, 120),
        control,
    )
    .unwrap();
    let thread = std::thread::spawn(move || run(worker, routed));
    tx.send(crate::DictationInput::Ptt(PttEvent::Down)).unwrap();
    assert!(matches!(receive(), PipelineEvent::Recording));
    tx.send(crate::DictationInput::Ptt(PttEvent::Up)).unwrap();
    assert!(matches!(receive(), PipelineEvent::Processing));
    assert!(matches!(
        receive(),
        PipelineEvent::Failed {
            stage: FailStage::GatedTooShort,
            ..
        }
    ));
    tx.send(crate::DictationInput::Ptt(PttEvent::Intercepted(
        hark_hotkey::PttKeyCode::LCtrl,
    )))
    .unwrap();
    assert!(matches!(
        receive(),
        PipelineEvent::ShortcutIntercepted { .. }
    ));
    tx.send(crate::DictationInput::Ptt(PttEvent::Down)).unwrap();
    assert!(matches!(receive(), PipelineEvent::Recording));
    // Cancel ends the hold silently without transcribing, returning to Idle.
    tx.send(crate::DictationInput::Ptt(PttEvent::Cancel))
        .unwrap();
    assert!(matches!(receive(), PipelineEvent::Cancelled));
    // Subsequent Down admits cleanly after Cancel finished the cycle.
    tx.send(crate::DictationInput::Ptt(PttEvent::Down)).unwrap();
    assert!(matches!(receive(), PipelineEvent::Recording));
    drop(tx);
    drop(commands);
    thread.join().unwrap();
}

#[test]
fn a_hands_free_recording_is_announced_discarded_with_escape_and_ended_with_a_tap() {
    use crate::DictationInput::{Escape, Ptt};

    let control = Arc::new(RunControl::default());
    let mut worker = worker(
        Box::new(TimeoutProvider(Arc::new(AtomicU64::new(0)))),
        control.clone(),
    );
    worker.provider = None; // No prewarm or external calls in this test.
    let (events, received) = mpsc::channel();
    let receive = || {
        received
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
    };
    worker.events = events;
    let recording = worker.recording.clone();
    let (tx, raw) = mpsc::channel();
    let (routed, commands) = crate::input::route(
        raw,
        worker.consumer.reader(),
        crate::hands_free::HandsFree::new(true, 120),
        control,
    )
    .unwrap();
    let thread = std::thread::spawn(move || run(worker, routed));
    let double_tap = || {
        for event in [PttEvent::Down, PttEvent::Up, PttEvent::Down, PttEvent::Up] {
            tx.send(Ptt(event)).unwrap();
        }
        assert!(matches!(receive(), PipelineEvent::Recording));
        assert!(matches!(receive(), PipelineEvent::HandsFree));
        assert!(recording.load(Ordering::Relaxed), "the keys are up");
    };
    double_tap();
    tx.send(Escape).unwrap();
    assert!(matches!(receive(), PipelineEvent::Cancelled));
    assert!(!recording.load(Ordering::Relaxed));

    double_tap();
    tx.send(Ptt(PttEvent::Down)).unwrap();
    tx.send(Ptt(PttEvent::Up)).unwrap();
    assert!(matches!(receive(), PipelineEvent::Processing));
    drop(tx);
    drop(commands);
    thread.join().unwrap();
}

#[test]
fn paste_last_reinjects_saved_text_and_handles_empty_or_error() {
    let control = Arc::new(RunControl::default());
    let mut worker = worker(
        Box::new(RetiringProvider {
            control: control.clone(),
            calls: Arc::new(AtomicU64::new(0)),
            timeout: false,
        }),
        control,
    );
    let (events, received) = mpsc::channel();
    worker.events = events;

    // No prior dictation: silent no-op.
    paste_last_requested(&mut worker, PipelineState::Idle, |_, _| {
        panic!("must not inject when no last dictation exists")
    });
    assert!(received.try_recv().is_err());

    // Stored text is injected and emits PastedLast.
    worker.last_text.set(Some("remember this".into()));
    let mut pasted = String::new();
    paste_last_requested(&mut worker, PipelineState::Idle, |text, _| {
        pasted = text.to_string();
        Ok(())
    });
    assert_eq!(pasted, "remember this");
    assert!(matches!(received.try_recv(), Ok(PipelineEvent::PastedLast)));

    // Injection error reports FailStage::Inject.
    paste_last_requested(&mut worker, PipelineState::Idle, |_, _| {
        Err(hark_inject::InjectError::Typing("denied".into()))
    });
    assert!(matches!(
        received.try_recv(),
        Ok(PipelineEvent::Failed {
            stage: FailStage::Inject,
            ..
        })
    ));
}
