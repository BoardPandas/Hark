//! The connection warm-up: it never holds up a key press, it leaves a
//! connection the next request can use, and a retired run sends nothing.
//! Every server here is a mock on loopback.

use super::recovery_tests::worker;
use super::*;
use crate::lifecycle::RunControl;
use hark_config::{LocalMode, LocalStt, Settings, VoiceName, VoiceProvider};
use hark_stt::{LiveSession, ProviderConfig, ProviderKind, SttError, Transcript};
use hark_voice::{Cleaned, CleanupError};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;

/// How long a test waits for something it has already set in motion. No result
/// depends on the value; it only turns a hang into a failure, so it is long
/// enough for a badly overloaded machine.
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
enum Reply {
    /// Headers at once, the body this much later.
    BodyAfter(Duration),
    /// Read the request and hold the connection open without a word.
    Never,
}

struct MockServer {
    url: String,
    connections: Arc<AtomicU64>,
    /// The lower-cased head of every request, in arrival order.
    requests: Receiver<String>,
}

impl MockServer {
    fn start(reply: Reply) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let connections = Arc::new(AtomicU64::new(0));
        let accepted = connections.clone();
        let (heads, requests) = mpsc::channel();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                accepted.fetch_add(1, Ordering::SeqCst);
                let heads = heads.clone();
                std::thread::spawn(move || {
                    // An error here is the client hanging up.
                    let _ = serve(conn?, reply, &heads);
                    std::io::Result::Ok(())
                });
            }
        });
        MockServer {
            url,
            connections,
            requests,
        }
    }

    fn connections(&self) -> u64 {
        self.connections.load(Ordering::SeqCst)
    }

    fn assert_keyless_gets(&self, expected: usize) {
        let heads: Vec<_> = self.requests.try_iter().collect();
        assert_eq!(heads.len(), expected, "warm-up count at {}", self.url);
        for head in heads {
            assert!(head.starts_with("get / "));
            assert!(!head.contains("authorization"));
        }
    }
}

fn serve(mut conn: TcpStream, reply: Reply, heads: &Sender<String>) -> std::io::Result<()> {
    conn.set_nodelay(true)?;
    let mut reader = BufReader::new(conn.try_clone()?);
    loop {
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            if reader.read_line(&mut head)? == 0 {
                return Ok(());
            }
        }
        let head = head.to_ascii_lowercase();
        let length = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .map_or(0, |v| v.parse().unwrap());
        std::io::copy(&mut (&mut reader).take(length), &mut std::io::sink())?;
        let _ = heads.send(head);
        if let Reply::BodyAfter(delay) = reply {
            let body = br#"{"text":"hello"}"#;
            write!(
                conn,
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
                body.len()
            )?;
            std::thread::sleep(delay);
            conn.write_all(body)?;
        }
    }
}

/// Stands in for every engine these tests must not reach.
struct Unused;

impl SttProvider for Unused {
    fn transcribe(&self, _: &[u8]) -> Result<Transcript, SttError> {
        panic!("nothing was dictated")
    }
    fn label(&self) -> &str {
        "test"
    }
}

impl CleanupProvider for Unused {
    fn clean(&self, _: &str) -> Result<Cleaned, CleanupError> {
        panic!("nothing was dictated")
    }
    fn label(&self) -> &str {
        "test"
    }
}

/// Reports that a live session was asked for, then declines it.
struct ReportingLive(Sender<()>);

impl LiveStt for ReportingLive {
    fn start_session(&self) -> Result<Box<dyn LiveSession>, SttError> {
        let _ = self.0.send(());
        Err(SttError::Http {
            provider: "test".into(),
            detail: "no session in this test".into(),
        })
    }
}

/// A client that would sit on an unanswered request for far longer than any
/// test waits, so "it answered anyway" cannot be the client giving up.
fn patient_client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(PATIENCE * 20)
        .build()
        .unwrap()
}

#[test]
fn a_press_starts_recording_while_the_warm_up_is_still_unanswered() {
    let server = MockServer::start(Reply::Never);
    let (events_tx, events) = mpsc::channel();
    let (live_tx, live_sessions) = mpsc::channel();
    let mut worker = worker(Box::new(Unused), Arc::new(RunControl::default()));
    worker.events = events_tx;
    worker.live = Some(Box::new(ReportingLive(live_tx)));
    worker.client = patient_client();
    worker.prewarm_url = Some(server.url.clone());
    let (input, rx) = mpsc::channel();
    let running = std::thread::spawn(move || run(worker, rx));

    // The provider has the warm-up request and is never going to answer it.
    server.requests.recv_timeout(PATIENCE).unwrap();
    input
        .send(WorkerInput::Edge(crate::input::Edge {
            event: PttEvent::Down,
            at_abs: 16_000,
            purpose: Purpose::Dictate,
        }))
        .unwrap();

    assert!(
        matches!(events.recv_timeout(PATIENCE), Ok(PipelineEvent::Recording)),
        "the press waited for the warm-up"
    );
    live_sessions
        .recv_timeout(PATIENCE)
        .expect("the live session opens without waiting for the warm-up");
    drop(input);
    running.join().unwrap();
}

#[test]
fn a_warm_up_whose_body_arrives_late_still_leaves_its_connection_for_the_next_request() {
    let server = MockServer::start(Reply::BodyAfter(Duration::from_millis(200)));
    let client = hark_stt::shared_client().unwrap();

    prewarm(&client, &server.url);
    client
        .post(&server.url)
        .body("a clip")
        .send()
        .and_then(|r| r.bytes())
        .unwrap();

    let heads: Vec<String> = server.requests.try_iter().collect();
    assert!(heads[0].starts_with("get / "));
    assert!(
        !heads[0].contains("authorization"),
        "the warm-up is keyless"
    );
    assert!(heads[1].starts_with("post / "));
    assert_eq!(
        server.connections(),
        1,
        "the POST opened its own connection"
    );
}

/// The adapter a Backup-mode run with a downloaded model gets.
fn backup_adapter(
    server: &MockServer,
    client: reqwest::blocking::Client,
    leash_ms: u64,
) -> Box<dyn SttProvider> {
    let local_stt = LocalStt {
        mode: LocalMode::Fallback,
        fallback_after_ms: leash_ms,
        ..Default::default()
    };
    let config = ProviderConfig {
        kind: ProviderKind::OpenAiCompatible,
        label: "test".into(),
        base_url: server.url.clone(),
        model: "m".into(),
        api_key: "k".into(),
        bias_terms: Vec::new(),
        cleanup_instruction: None,
        live_mode: hark_stt::gemini_live::TranscribeMode::Verbatim,
    };
    crate::plan::batch_adapter(&local_stt, true, &config, client)
        .unwrap()
        .expect("Backup mode uses the cloud")
}

#[test]
fn in_backup_mode_the_transcription_reuses_the_warmed_connection() {
    let server = MockServer::start(Reply::BodyAfter(Duration::ZERO));
    let client = hark_stt::shared_client().unwrap();
    let leash_ms = PATIENCE.as_millis() as u64;
    let adapter = backup_adapter(&server, client.clone(), leash_ms);

    prewarm(&client, &server.url);
    let wav = hark_stt::wav::encode_wav_16k_mono(&[0.0; 1_600]);
    assert_eq!(adapter.transcribe(&wav).unwrap().text, "hello");

    assert_eq!(server.requests.try_iter().count(), 2);
    assert_eq!(
        server.connections(),
        1,
        "the clip went up a cold connection"
    );
}

#[test]
fn in_backup_mode_the_leash_holds_on_a_client_with_a_longer_timeout() {
    let server = MockServer::start(Reply::Never);
    let adapter = backup_adapter(&server, patient_client(), 500);
    let (done, result) = mpsc::channel();
    std::thread::spawn(move || {
        let wav = hark_stt::wav::encode_wav_16k_mono(&[0.0; 1_600]);
        let _ = done.send(adapter.transcribe(&wav));
    });
    // The client alone would wait ten minutes and the clip-length bound is
    // over six seconds, so only the leash reports 500 ms.
    match result
        .recv_timeout(PATIENCE)
        .expect("the leash never fired")
    {
        Err(SttError::Timeout { configured_ms, .. }) => assert_eq!(configured_ms, 500),
        other => panic!("expected the leash's timeout, got {:?}", other.err()),
    }
}

fn run_without_dictation(worker: Worker) {
    let mut control = worker.control.clone();
    // No sender: the worker warms up, finds its input gone, and returns.
    let (input, rx) = mpsc::channel();
    drop(input);
    run(worker, rx);
    // A warm-up holds the run's control until it is over, so once this is the
    // last handle nothing is left that could still send.
    let deadline = Instant::now() + PATIENCE;
    while Arc::get_mut(&mut control).is_none() {
        assert!(Instant::now() < deadline, "a warm-up never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_cancelled_run_sends_nothing() {
    let server = MockServer::start(Reply::BodyAfter(Duration::ZERO));
    let mut worker = worker(Box::new(Unused), Arc::new(RunControl::default()));
    worker.prewarm_url = Some(server.url.clone());
    worker.cleanup.default = Some(CleanupPlan {
        cleaner: Box::new(Unused),
        voice: Voice::Clean,
        model: "test".into(),
        skip_below_words: 0,
        max_expansion_ratio: 0.0,
        prewarm_url: Some(server.url.clone()),
    });
    worker.control.cancel();
    run_without_dictation(worker);
    server.assert_keyless_gets(0);
}

/// Use the same route and plans as startup, with the worker's in-memory ring.
fn configured_worker(settings: &Settings) -> Worker {
    let client = patient_client();
    let cleanup = crate::plan::build_cleanup(settings, client.clone(), "test-key");
    let live = crate::provider_config(settings, "test-key".into()).unwrap();
    let fallback = crate::fallback_config(&settings.provider, &live);
    let mut worker = worker(Box::new(Unused), Arc::new(RunControl::default()));
    worker.provider =
        crate::plan::batch_adapter(&settings.local_stt, false, &fallback, client.clone()).unwrap();
    worker.prewarm_url = crate::plan::speech_prewarm_url(&fallback, cleanup.any());
    worker.cleanup = cleanup;
    worker.client = client;
    worker
}

fn loopback_settings(server: &MockServer, kind: hark_config::ProviderKind) -> Settings {
    let mut settings = Settings::default();
    settings.provider.kind = kind;
    settings.provider.base_url = Some(server.url.clone());
    settings.voice.default = VoiceName::Verbatim;
    settings
}

#[test]
fn gemini_warms_the_shared_base_only_for_http_cleanup() {
    let server = MockServer::start(Reply::BodyAfter(Duration::ZERO));
    let mut settings = loopback_settings(&server, hark_config::ProviderKind::Gemini);
    // Clean inherits the explicit speech URL and reuses the STT key. Its
    // cleanup plan relies on the shared warm-up instead of sending a second GET.
    settings.voice.default = VoiceName::Clean;
    run_without_dictation(configured_worker(&settings));
    server.assert_keyless_gets(1);

    settings.voice.default = VoiceName::Verbatim;
    run_without_dictation(configured_worker(&settings));
    server.assert_keyless_gets(0);
}

#[test]
fn gemini_only_warms_the_separate_http_cleanup_base_in_cloud_mode() {
    let speech = MockServer::start(Reply::BodyAfter(Duration::ZERO));
    let cleanup = MockServer::start(Reply::BodyAfter(Duration::ZERO));
    let mut settings = loopback_settings(&speech, hark_config::ProviderKind::Gemini);
    settings.voice.default = VoiceName::Clean;
    settings.voice.provider = Some(VoiceProvider {
        kind: hark_config::ProviderKind::Gemini,
        base_url: Some(cleanup.url.clone()),
        model: None,
        temperature: None,
        reasoning_effort: None,
        key_account: None,
    });
    // The explicit provider gets its key through the environment, without
    // touching the OS keychain. Restore the environment before running I/O.
    let key_var = hark_keychain::CLEANUP_ENV_OVERRIDE;
    let previous_key = std::env::var_os(key_var);
    std::env::set_var(key_var, "env-test-key");
    let worker = configured_worker(&settings);
    settings.local_stt.mode = LocalMode::Primary;
    let primary = configured_worker(&settings);
    match previous_key {
        Some(key) => std::env::set_var(key_var, key),
        None => std::env::remove_var(key_var),
    }
    let plan = worker.cleanup.any().expect("explicit cleanup plan");
    assert_eq!(plan.model, "gemini-3.5-flash-lite");
    assert_eq!(plan.cleaner.label(), "gemini");
    run_without_dictation(worker);
    cleanup.assert_keyless_gets(1);
    assert!(
        primary.cleanup.any().is_some(),
        "cleanup is still available on demand"
    );
    run_without_dictation(primary);
    cleanup.assert_keyless_gets(0);
    speech.assert_keyless_gets(0);
}

#[test]
fn rest_speech_warm_up_includes_openai_live_replay_and_respects_primary() {
    let server = MockServer::start(Reply::BodyAfter(Duration::ZERO));
    let mut settings = loopback_settings(&server, hark_config::ProviderKind::Openai);
    settings.provider.live = true;
    run_without_dictation(configured_worker(&settings));
    server.assert_keyless_gets(1);

    settings.local_stt.mode = LocalMode::Primary;
    run_without_dictation(configured_worker(&settings));
    server.assert_keyless_gets(0);
}
