//! A streamed session driven the way the pipeline worker drives it: in
//! bursts of `block_on`, with the runtime idle in between.

use super::*;
use crate::LiveSession;
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

fn transcription(text: &str) -> Message {
    Message::Text(
        json!({"serverContent": {"inputTranscription": {"text": text}}})
            .to_string()
            .into(),
    )
}

/// A streaming session against a local peer with its own thread and
/// runtime, so the session's own `block_on` drives the client exactly as
/// the pipeline worker does: in bursts, with the runtime idle in between.
/// The peer sends `on_connect` and records the sample count in each audio
/// frame. Drop the session before joining the peer.
fn streamed_session(
    on_connect: Vec<Message>,
) -> (GeminiLiveSession, std::thread::JoinHandle<Vec<usize>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (opened, sent) = std::sync::mpsc::channel();
    let peer = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_nonblocking(true).unwrap();
        current_thread_runtime().unwrap().block_on(async move {
            let stream = tokio::net::TcpStream::from_std(stream).unwrap();
            let mut socket = WebSocketStream::from_raw_socket(stream, Role::Server, None).await;
            // One flush, so the frames leave in one write. Sent one by one,
            // Nagle holds the last of them until the client acknowledges the
            // rest, which macOS can put off for 100 ms, past the wait below.
            for frame in on_connect {
                socket.feed(frame).await.unwrap();
            }
            socket.flush().await.unwrap();
            opened.send(()).unwrap();
            let mut sizes = Vec::new();
            while let Some(Ok(Message::Text(body))) = socket.next().await {
                let frame: Value = serde_json::from_str(&body).unwrap();
                if let Some(data) = frame["realtimeInput"]["audio"]["data"].as_str() {
                    let pcm = base64::engine::general_purpose::STANDARD
                        .decode(data)
                        .unwrap();
                    sizes.push(pcm.len() / 2);
                }
            }
            sizes
        })
    });
    let runtime = Arc::new(current_thread_runtime().unwrap());
    let socket = runtime.block_on(async {
        let stream = tokio::net::TcpStream::connect(address).await.unwrap();
        WebSocketStream::from_raw_socket(MaybeTlsStream::Plain(stream), Role::Client, None).await
    });
    sent.recv_timeout(Duration::from_secs(5))
        .expect("the peer sends its opening frames");
    // Sent is not yet received; loopback still takes a moment.
    std::thread::sleep(Duration::from_millis(50));
    let session = GeminiLiveSession {
        runtime,
        socket: Some(socket),
        mode: TranscribeMode::Verbatim,
        pushed: 0,
        turn: session::Turn::default(),
    };
    (session, peer)
}

#[test]
fn a_push_sends_100_ms_frames_and_the_remaining_samples() {
    let (mut session, peer) = streamed_session(vec![]);
    session.push(&vec![0.01; 3_300]).unwrap();
    drop(session);
    assert_eq!(peer.join().unwrap(), [1_600, 1_600, 100]);
}

#[test]
fn a_drain_sees_frames_that_landed_outside_the_runtime() {
    // The worker enters the adapter's runtime only inside push, so
    // frames reach the kernel while nothing polls the driver. Without the
    // driver turn before `now_or_never`, tokio's readiness is still empty
    // and the drain reads nothing.
    let (mut session, peer) =
        streamed_session(vec![transcription("First."), transcription("Second.")]);
    session.push(&vec![0.01; CHUNK_SAMPLES]).unwrap();
    assert_eq!(session.turn.segments, ["First.", "Second."]);
    drop(session);
    peer.join().unwrap();
}

#[test]
fn request_ms_is_the_wait_after_release_not_the_hold() {
    // Timed from the session opening, every live dictation reported its
    // whole hold as the finalise wait and as the STT time in history.
    let (mut session, peer) = streamed_session(vec![
        transcription("Said."),
        Message::Text(r#"{"serverContent":{"turnComplete":true}}"#.into()),
    ]);
    session.push(&vec![0.01; CHUNK_SAMPLES]).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let released = Instant::now();
    let transcript = session.finish().unwrap();
    let waited = released.elapsed().as_millis();
    assert_eq!(transcript.text, "Said.");
    assert!(
        transcript.request_ms <= waited,
        "request_ms {} includes the hold; the wait was {waited}",
        transcript.request_ms
    );
    drop(session);
    peer.join().unwrap();
}

#[test]
fn an_empty_drain_never_waits_on_a_timer() {
    let (runtime, mut socket, _peer) = crate::live_transport::idle_socket_without_timer();
    let mut turn = session::Turn::default();
    runtime
        .block_on(session::drain_into(&mut socket, &mut turn, true))
        .unwrap();
    assert!(turn.segments.is_empty());
}

#[test]
fn a_completion_cannot_cover_a_later_chunk_or_push() {
    for marker in ["generationComplete", "turnComplete"] {
        for separate_push in [false, true] {
            let (mut session, peer) = streamed_session(vec![Message::Text(
                json!({"serverContent": {marker: true, "inputTranscription": {"text": "prefix"}}})
                    .to_string()
                    .into(),
            )]);
            let audio = vec![0.01; CHUNK_SAMPLES * 2];
            let error = if separate_push {
                session.push(&audio[..CHUNK_SAMPLES]).unwrap();
                session.push(&[]).unwrap();
                session.push(&audio[CHUNK_SAMPLES..]).unwrap_err()
            } else {
                session.push(&audio).unwrap_err()
            };
            assert!(matches!(error, SttError::Provider { .. }));
            assert!(!error.to_string().contains("prefix"));
            assert!(session.finish().is_err());
            drop(session);
            assert_eq!(peer.join().unwrap(), [CHUNK_SAMPLES]);
        }
    }
}

#[test]
fn a_completion_queued_behind_the_drain_limit_cannot_cover_more_audio() {
    for (metadata_count, separate_push) in [(64, false), (128, true)] {
        let mut frames = vec![Message::Text(r#"{"usageMetadata":{}}"#.into()); metadata_count];
        frames.push(transcription("private prefix"));
        frames.push(Message::Text(
            r#"{"serverContent":{"turnComplete":true}}"#.into(),
        ));
        let (mut session, peer) = streamed_session(frames);
        let audio = vec![0.01; 2 * CHUNK_SAMPLES];
        let result = if separate_push {
            session.push(&audio[..CHUNK_SAMPLES]).unwrap();
            session.push(&audio[CHUNK_SAMPLES..])
        } else {
            session.push(&audio)
        };
        let finished = session.finish();
        drop(session);
        assert_eq!(peer.join().unwrap(), [CHUNK_SAMPLES]);
        let error = result.unwrap_err();
        assert!(matches!(error, SttError::Provider { .. }));
        assert!(!format!("{error:?} {error}").contains("private prefix"));
        assert!(finished.is_err());
    }
}

#[test]
fn a_full_drain_with_no_backlog_still_allows_the_next_chunk() {
    let (mut session, peer) =
        streamed_session(vec![Message::Text(r#"{"usageMetadata":{}}"#.into()); 64]);
    session.push(&vec![0.01; 2 * CHUNK_SAMPLES]).unwrap();
    drop(session);
    assert_eq!(peer.join().unwrap(), [CHUNK_SAMPLES; 2]);
}

#[test]
fn a_completion_beyond_the_drain_limit_can_finish_the_last_chunk() {
    let mut frames = vec![Message::Text(r#"{"usageMetadata":{}}"#.into()); 64];
    frames.push(transcription("Whole turn."));
    frames.push(Message::Text(
        r#"{"serverContent":{"generationComplete":true}}"#.into(),
    ));
    let (mut session, peer) = streamed_session(frames);
    session.push(&vec![0.01; CHUNK_SAMPLES]).unwrap();
    assert_eq!(session.finish().unwrap().text, "Whole turn.");
    drop(session);
    assert_eq!(peer.join().unwrap(), [CHUNK_SAMPLES]);
}

#[test]
fn interims_during_upload_prevent_a_stalled_meeting_from_becoming_silence() {
    let (mut session, peer) = streamed_session(vec![Message::Binary(
        br#"{"serverContent":{"interimInputTranscription":{"text":"partial"}}}"#
            .to_vec()
            .into(),
    )]);
    session.push(&vec![0.01; CHUNK_SAMPLES]).unwrap();
    let result = session.runtime.block_on(session::finish(
        session.socket.as_mut().unwrap(),
        session.mode,
        std::mem::take(&mut session.turn),
        Finalize {
            per_frame_ms: 20,
            total_ms: 100,
            quiet_is_empty: true,
        },
    ));
    assert!(matches!(
        result,
        Err(SttError::Stalled { waited_ms: 20, .. })
    ));
    drop(session);
    assert_eq!(peer.join().unwrap(), [CHUNK_SAMPLES]);
}

#[test]
fn the_upload_drain_propagates_server_and_frame_errors_without_remote_content() {
    for frame in [
        Message::Text(r#"{"error":{"message":"private","code":401}}"#.into()),
        Message::Text("private invalid JSON".into()),
        Message::Binary(vec![0xff].into()),
        Message::Close(None),
    ] {
        let (mut session, peer) = streamed_session(vec![transcription("private"), frame]);
        let error = session.push(&vec![0.01; CHUNK_SAMPLES]).unwrap_err();
        assert!(!format!("{error} {error:?}").contains("private"));
        assert!(session.finish().is_err());
        drop(session);
        peer.join().unwrap();
    }
}

#[test]
fn a_stall_reports_the_bound_that_cut_the_wait_short() {
    for (per_frame_ms, total_ms, expected) in [(100, 20, 20), (20, 100, 20)] {
        let budget = Finalize {
            per_frame_ms,
            total_ms,
            quiet_is_empty: false,
        };
        let (mut session, peer) = streamed_session(vec![]);
        let error = session
            .runtime
            .block_on(session::finish(
                session.socket.as_mut().unwrap(),
                session.mode,
                session::Turn::default(),
                budget,
            ))
            .unwrap_err();
        drop(session);
        peer.join().unwrap();
        assert!(matches!(error, SttError::Stalled { waited_ms, .. } if waited_ms == expected));
    }
}
