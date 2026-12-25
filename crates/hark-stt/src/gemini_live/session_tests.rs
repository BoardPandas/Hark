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
            for frame in on_connect {
                socket.send(frame).await.unwrap();
            }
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
        segments: Vec::new(),
        turn_complete: false,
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
    assert_eq!(session.segments, ["First.", "Second."]);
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
    let mut segments = Vec::new();
    assert!(!runtime.block_on(session::drain_into(&mut socket, &mut segments)));
    assert!(segments.is_empty());
}
