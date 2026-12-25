//! Diagnose the Gemini Live wire protocol against the real API. Show frame
//! types, known keys, timings and close codes without exposing server text.
//!
//! ```sh
//! GEMINI_API_KEY=... cargo run -p hark-stt --features live \
//!     --example gemini_live_probe
//! ```
//!
//! Knobs: `GEMINI_LIVE_MODEL` (default gemini-transcribe-live-1),
//! `GEMINI_LIVE_MODE` (verbatim | smart, default verbatim),
//! `PROBE_NO_WAIT=1` to skip waiting for `setupComplete` — which reproduces
//! the bug this probe was written to confirm. `PROBE_WAV=<path>` sends your
//! own 16 kHz mono clip instead of the fixture, and `PROBE_REALTIME=1` paces
//! it at 100 ms per frame the way the streaming path does. `PROBE_GAIN`
//! scales only the wire test. Both adapter checks use the original clip.
//!
//! The API key rides in the socket URL, so nothing here prints a URL.

#[path = "support/live.rs"]
mod live;

use futures_util::{SinkExt, StreamExt};
use hark_stt::gemini_live::{
    absorb, activity_end_message, activity_start_message, audio_message, audio_stream_end_message,
    live_url, samples_to_pcm16_le, setup_message, ServerEvent, TranscribeMode, CHUNK_SAMPLES,
    CONNECT_TIMEOUT_MS, SEND_TIMEOUT_MS,
};
use hark_stt::wav;
use hark_stt::{ProviderConfig, ProviderKind};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::{tungstenite::Message, WebSocketStream};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn probe_config(model: &str, mode: TranscribeMode, key: &str) -> ProviderConfig {
    ProviderConfig {
        kind: ProviderKind::GeminiLive,
        label: "gemini".into(),
        base_url: String::new(),
        model: model.to_string(),
        api_key: key.to_string(),
        bias_terms: vec!["Hark".into(), "Levenshtein".into()],
        cleanup_instruction: None,
        live_mode: mode,
    }
}

/// The clip fed through the streaming session at real time, the way the
/// pipeline feeds it during a hold. The replay above and this take different
/// finalise budgets, so a probe of one says nothing about the other.
fn through_a_live_session(config: &ProviderConfig, samples: &[f32]) {
    println!("\n=== through a live session, at real time ===");
    let Some(live) = hark_stt::build_live(config) else {
        println!("no live session in this build");
        return;
    };
    let mut session = match live.start_session() {
        Ok(s) => s,
        Err(e) => return println!("session did not open: {e}"),
    };
    for chunk in samples.chunks(CHUNK_SAMPLES) {
        if let Err(e) = session.push(chunk) {
            return println!("push failed: {e}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let released = Instant::now();
    match session.finish() {
        Ok(t) => println!(
            "transcript ({} ms after release): {} chars",
            released.elapsed().as_millis(),
            t.text.chars().count()
        ),
        Err(e) => println!(
            "FAILED {} ms after release: {e}",
            released.elapsed().as_millis()
        ),
    }
}

fn main() {
    // WebSocket dependency logs can include the URL and raw frame content.
    env_logger::Builder::new()
        .filter_module("hark_stt", log::LevelFilter::Debug)
        .init();
    let Some(key) = env("GEMINI_API_KEY") else {
        eprintln!("set GEMINI_API_KEY to run this probe");
        std::process::exit(2);
    };
    let model = env("GEMINI_LIVE_MODEL").unwrap_or_else(|| "gemini-transcribe-live-1".into());
    let mode = match env("GEMINI_LIVE_MODE").as_deref() {
        Some("smart") => TranscribeMode::Smart,
        _ => TranscribeMode::Verbatim,
    };
    let fixture = env("PROBE_WAV")
        .unwrap_or_else(|| format!("{}/fixtures/spike_clip.wav", env!("CARGO_MANIFEST_DIR")));
    let wav_bytes = std::fs::read(&fixture).unwrap_or_else(|e| panic!("{fixture}: {e}"));
    let realtime = env("PROBE_REALTIME").is_some();
    let info = wav::parse_wav_16k_mono(&wav_bytes).expect("fixture must be 16 kHz mono PCM16");
    // Scale the fixture to imitate a quiet microphone: the streaming path
    // sends audio at capture level, and a too-quiet signal may never trip the
    // server's activity detection.
    let gain: f32 = env("PROBE_GAIN")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0);
    let scaled: Vec<f32> = info.samples.iter().map(|s| s * gain).collect();
    let pcm = samples_to_pcm16_le(&scaled);

    println!("model: {model}  mode: {}", mode.wire());
    println!(
        "fixture: {:.1} s, {} PCM bytes, {} frames of 100 ms",
        info.duration_secs(),
        pcm.len(),
        pcm.len().div_ceil(CHUNK_SAMPLES * 2)
    );
    let config = probe_config(&model, mode, &key);
    let started = Instant::now();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(probe(&config, &pcm, realtime, &started));
    if let Err(reason) = result {
        println!("{} !! {reason}", at(&started));
    }
    // Each adapter runs its own runtime. Exercise both even if the wire
    // probe failed (for example, when deliberately skipping the setup ack).
    through_the_adapter(&config, &wav_bytes);
    through_a_live_session(&config, &info.samples);
}

fn at(started: &Instant) -> String {
    format!("{:>6} ms", started.elapsed().as_millis())
}

/// The adapter classifies both kinds of JSON frames and logs known protocol
/// keys at debug level. Never format a Final event, which holds user text.
fn observe(frame: Message, started: &Instant) -> Result<ServerEvent, String> {
    let (kind, body) = match &frame {
        Message::Text(text) => ("text", text.as_str()),
        Message::Binary(bytes) => (
            "binary",
            std::str::from_utf8(bytes).map_err(|_| "invalid UTF-8")?,
        ),
        _ => {
            println!("{} <- control frame", at(started));
            return Ok(ServerEvent::Other);
        }
    };
    let event = absorb(body, &mut Vec::new()).map_err(|e| e.to_string())?;
    let label = match event {
        ServerEvent::SetupComplete => "setupComplete",
        ServerEvent::TurnComplete => "turn complete",
        ServerEvent::Interim => "interim",
        ServerEvent::Final(_) => "final segment",
        ServerEvent::Other => "other",
    };
    println!("{} <- [{kind}, {} bytes] {label}", at(started), body.len());
    Ok(event)
}

async fn send<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    message: Value,
    what: &str,
) -> Result<(), String> {
    tokio::time::timeout(
        Duration::from_millis(SEND_TIMEOUT_MS),
        socket.send(Message::text(message.to_string())),
    )
    .await
    .map_err(|_| format!("{what} send timed out"))?
    .map_err(|e| format!("{what} send failed: {}", live::failure(&e)))
}

async fn probe(
    config: &ProviderConfig,
    pcm: &[u8],
    realtime: bool,
    started: &Instant,
) -> Result<(), String> {
    let wait_for_ack = env("PROBE_NO_WAIT").is_none();
    println!("waiting for setupComplete before sending audio: {wait_for_ack}");
    let tls = hark_crypto::tls::ws_client_config().map_err(|_| "TLS configuration failed")?;
    let connect = tokio_tungstenite::connect_async_tls_with_config(
        live_url(&config.api_key),
        None,
        false,
        Some(tokio_tungstenite::Connector::Rustls(tls)),
    );
    let (mut socket, _) = tokio::time::timeout(Duration::from_millis(CONNECT_TIMEOUT_MS), connect)
        .await
        .map_err(|_| "connection timed out")?
        .map_err(|e| format!("connect failed: {}", live::failure(&e)))?;
    println!("{} connected", at(started));
    let setup = setup_message(&config.model, &config.bias_terms, config.live_mode);
    send(&mut socket, setup, "setup").await?;
    println!("{} -> setup", at(started));
    if wait_for_ack {
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(5), socket.next())
                .await
                .map_err(|_| "no setupComplete within 5 s")?;
            if observe(live::received(frame)?, started)? == ServerEvent::SetupComplete {
                break;
            }
        }
    }
    send(&mut socket, activity_start_message(), "activityStart").await?;
    println!("{} -> activityStart", at(started));
    if send_audio(&mut socket, pcm, realtime, started).await? {
        return Ok(());
    }
    send(&mut socket, activity_end_message(), "activityEnd").await?;
    send(&mut socket, audio_stream_end_message(), "audioStreamEnd").await?;
    println!("{} -> activityEnd + audioStreamEnd", at(started));

    loop {
        let frame = tokio::time::timeout(Duration::from_secs(10), socket.next())
            .await
            .map_err(|_| "nothing further within 10 s")?;
        if observe(live::received(frame)?, started)? == ServerEvent::TurnComplete {
            println!("{} == turn complete", at(started));
            break;
        }
    }
    socket
        .close(None)
        .await
        .map_err(|e| format!("close failed: {}", live::failure(&e)))
}

async fn send_audio<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    pcm: &[u8],
    realtime: bool,
    started: &Instant,
) -> Result<bool, String> {
    let chunks = pcm.chunks(CHUNK_SAMPLES * 2);
    let count = chunks.len();
    let mut sent = 0;
    for chunk in chunks {
        send(socket, audio_message(chunk), "audio").await?;
        sent += 1;
        if realtime {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let complete = live::drain(socket, |frame| {
            Ok(observe(frame, started)? == ServerEvent::TurnComplete)
        })
        .await
        .map_err(|e| format!("after audio frame {sent}: {e}"))?;
        if complete {
            if sent < count {
                return Err(format!("turn ended after {sent} of {count} audio frames"));
            }
            return Ok(true);
        }
    }
    println!("{} -> sent {sent} audio frames", at(started));
    Ok(false)
}

/// The same clip through the real adapter, which is what actually has to work.
/// A probe that only proves the wire format leaves the product untested.
///
/// Called from `main`, NOT from inside `probe()`: `transcribe` owns its own
/// runtime and drives it with `block_on`, which cannot nest inside another
/// runtime's context.
fn through_the_adapter(config: &ProviderConfig, wav_bytes: &[u8]) {
    println!("\n=== through the real adapter ===");
    let client = hark_stt::shared_client().expect("client");
    let adapter = hark_stt::build(config, client).expect("adapter builds");
    let started = Instant::now();
    match adapter.transcribe(wav_bytes) {
        Ok(t) => {
            println!(
                "transcript ({} ms): {} chars",
                started.elapsed().as_millis(),
                t.text.chars().count()
            );
            match t.cleaned {
                Some(c) => println!("cleaned: {} chars", c.chars().count()),
                None => println!("cleaned: none (verbatim mode)"),
            }
        }
        Err(e) => println!("FAILED after {} ms: {e}", started.elapsed().as_millis()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::protocol::{frame::coding::CloseCode, CloseFrame, Role};

    #[test]
    fn close_after_first_audio_frame_stops_upload_and_hides_peer_text() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let (client, peer) = tokio::io::duplex(32_768);
                let mut socket = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
                let mut peer = WebSocketStream::from_raw_socket(peer, Role::Server, None).await;
                peer.send(Message::binary(
                    br#"{"serverContent":{"interimInputTranscription":{}}}"#.as_slice(),
                ))
                .await
                .unwrap();
                peer.send(Message::Close(Some(CloseFrame {
                    code: CloseCode::Policy,
                    reason: "private peer text".into(),
                })))
                .await
                .unwrap();
                let pcm = vec![0; CHUNK_SAMPLES * 4];
                let err = send_audio(&mut socket, &pcm, false, &Instant::now())
                    .await
                    .unwrap_err();
                assert!(err.contains("after audio frame 1"));
                assert!(err.contains("1008 (Policy)"));
                assert!(!err.contains("private"));
            });
    }

    #[test]
    fn a_failed_send_identifies_the_operation_without_panicking() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let (client, peer) = tokio::io::duplex(1024);
                let mut socket = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
                drop(peer);
                let err = send(&mut socket, activity_end_message(), "activityEnd")
                    .await
                    .unwrap_err();
                assert!(err.starts_with("activityEnd send failed:"));
            });
    }
}
