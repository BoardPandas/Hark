//! The socket side of a Gemini Live session: connect and setup, sending audio
//! while keeping what the server says back, and finalising the turn.

use super::*;
use crate::live_transport::{frame_json, turn_driver};
use futures_util::{FutureExt, SinkExt, StreamExt};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

#[cfg(test)]
mod privacy_tests;

pub use crate::live_transport::Socket;

// WebSocket errors can contain frame contents, URLs, or header values.
// Preserve the failure category and status, never their Display/Debug.
fn socket_error(operation: &str, error: &tokio_tungstenite::tungstenite::Error) -> SttError {
    use tokio_tungstenite::tungstenite::Error;
    let category = match error {
        Error::ConnectionClosed | Error::AlreadyClosed => "connection closed",
        // Meetings retain transport failures. Only the connect phase uses
        // the pipeline's "connect failed" prefix for an immediate retry.
        Error::Io(error) => {
            return SttError::Http {
                provider: "gemini-live".into(),
                detail: format!("{operation}: I/O {:?}", error.kind()),
            };
        }
        Error::Tls(_) => "TLS failure",
        Error::Capacity(_) | Error::WriteBufferFull(_) => "capacity exceeded",
        Error::Protocol(_) | Error::AttackAttempt => "protocol error",
        Error::Utf8(_) => "invalid UTF-8",
        Error::Url(_) => "invalid URL",
        Error::Http(response) => {
            return crate::error_for_status(
                "gemini-live",
                response.status().as_u16(),
                crate::openai_compatible::retry_after_secs(response.headers()),
                "",
            );
        }
        Error::HttpFormat(_) => "invalid HTTP format",
    };
    fail(format!("{operation}: {category}"))
}

fn setup_closed(frame: Option<tokio_tungstenite::tungstenite::protocol::CloseFrame>) -> SttError {
    fail(match frame {
        Some(frame) => format!(
            "setup rejected (WebSocket close code {})",
            u16::from(frame.code)
        ),
        None => "the session closed during setup".to_string(),
    })
}

/// Send one JSON message, bounded by [`SEND_TIMEOUT_MS`].
pub async fn send_json(socket: &mut Socket, value: Value, what: &str) -> Result<(), SttError> {
    tokio::time::timeout(
        Duration::from_millis(SEND_TIMEOUT_MS),
        socket.send(Message::Text(value.to_string().into())),
    )
    .await
    .map_err(|_| SttError::Timeout {
        provider: "gemini-live".to_string(),
        configured_ms: SEND_TIMEOUT_MS,
    })?
    .map_err(|e| socket_error(&format!("{what} send failed"), &e))
}

/// Open the socket and send the opening `setup`. Everything after this is
/// incremental, so the caller can start pushing audio immediately.
pub async fn connect(url: String, setup: Value) -> Result<Socket, SttError> {
    let connect = crate::live_transport::connect_ws(&url);
    let (mut socket, _) = tokio::time::timeout(Duration::from_millis(CONNECT_TIMEOUT_MS), connect)
        .await
        .map_err(|_| SttError::Timeout {
            provider: "gemini-live".to_string(),
            configured_ms: CONNECT_TIMEOUT_MS,
        })?
        .map_err(|e| socket_error("connect failed", &e))?;
    send_json(&mut socket, setup, "setup").await?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(CONNECT_TIMEOUT_MS);
    wait_for_setup(&mut socket, deadline).await?;
    // Automatic detection is off, so the turn must be opened by hand.
    send_json(&mut socket, activity_start_message(), "activityStart").await?;
    Ok(socket)
}

async fn wait_for_setup(
    socket: &mut Socket,
    deadline: tokio::time::Instant,
) -> Result<(), SttError> {
    // The Live API requires the client to wait for setupComplete before
    // sending anything else. Audio pushed ahead of the ack is discarded,
    // and the session then finalises an empty turn -- which surfaces as a
    // finalise timeout with no hint of the real cause.
    let timeout = || SttError::Timeout {
        provider: "gemini-live".to_string(),
        configured_ms: CONNECT_TIMEOUT_MS,
    };
    loop {
        // timeout_at polls its inner future first. A stream of already-ready
        // pings or metadata must not keep the worker here beyond the deadline.
        if tokio::time::Instant::now() >= deadline {
            return Err(timeout());
        }
        let frame = tokio::time::timeout_at(deadline, socket.next())
            .await
            .map_err(|_| timeout())?;
        let Some(frame) = frame else {
            return Err(fail(
                "the session closed before acknowledging setup".to_string(),
            ));
        };
        let frame = frame.map_err(|e| socket_error("socket read failed", &e))?;
        if let Some(body) = frame_json(&frame) {
            match parse_server_message(&body)? {
                ServerEvent::SetupComplete => return Ok(()),
                // A transcript before the ack would be extraordinary, but
                // treating it as noise would lose it.
                ServerEvent::Final(text) => {
                    return Err(fail(format!(
                        "server sent a transcript of {} chars before acknowledging setup",
                        text.chars().count()
                    )))
                }
                _ => continue,
            }
        }
        match frame {
            Message::Close(frame) => {
                // The close frame is where an invalid setup actually
                // reports itself; without this the failure is a timeout
                // with no reason attached.
                return Err(setup_closed(frame));
            }
            Message::Binary(_) => return Err(fail("invalid UTF-8 during setup".into())),
            _ => continue,
        }
    }
}

/// Both the upload drain and finalization observe the same turn. An interim
/// during upload is evidence of speech even if the server then goes silent.
#[derive(Default)]
pub(super) struct Turn {
    pub(super) segments: Vec<String>,
    interims: u32,
    complete: bool,
}

impl Turn {
    fn read(&mut self, frame: Message) -> Result<(), SttError> {
        if let Some(body) = frame_json(&frame) {
            match absorb(&body, &mut self.segments)? {
                ServerEvent::TurnComplete => self.complete = true,
                ServerEvent::Interim => self.interims += 1,
                ServerEvent::Final(_) | ServerEvent::SetupComplete | ServerEvent::Other => {}
            }
        } else {
            match frame {
                // Even a normal close does not prove we have the whole turn.
                // The server's free-form reason can contain private content.
                Message::Close(frame) => {
                    return Err(fail(match frame {
                        Some(frame) => format!(
                            "the session closed before turn completion (WebSocket close code {})",
                            u16::from(frame.code)
                        ),
                        None => "the session closed before turn completion".into(),
                    }))
                }
                Message::Binary(_) => return Err(fail("invalid UTF-8 in server frame".into())),
                _ => {}
            }
        }
        Ok(())
    }

    fn quiet(&self, budget: Finalize) -> bool {
        budget.quiet_is_empty && self.interims == 0 && self.segments.is_empty()
    }

    fn collected(&self, mode: TranscribeMode, budget: Finalize) -> Result<String, SttError> {
        let text = join_segments(&self.segments);
        if text.is_empty() && !self.quiet(budget) {
            return Err(fail(format!(
                "session ended with no finalised transcript ({} mode)",
                mode.wire()
            )));
        }
        Ok(text)
    }
}

/// Push one batch of PCM as 100 ms frames, draining as we send so the
/// connection keeps making progress even on a fast replay.
pub(super) async fn send_audio(
    socket: &mut Socket,
    pcm: &[u8],
    turn: &mut Turn,
) -> Result<(), SttError> {
    let mut chunks = pcm.chunks(CHUNK_SAMPLES * 2).peekable();
    while let Some(chunk) = chunks.next() {
        // A completion can cover only the audio already sent. If there is
        // more, fail this attempt so the pipeline can replay the whole clip.
        if turn.complete {
            return Err(fail("the turn ended before all audio was sent".into()));
        }
        send_json(socket, audio_message(chunk), "audio").await?;
        drain_into(socket, turn, chunks.peek().is_some()).await?;
    }
    Ok(())
}

fn ready_frame(socket: &mut Socket) -> Result<Option<Message>, SttError> {
    match socket.next().now_or_never() {
        None => Ok(None),
        Some(None) => Err(fail("the session ended before turn completion".into())),
        Some(Some(frame)) => frame
            .map(Some)
            .map_err(|e| socket_error("socket read failed", &e)),
    }
}

/// Collect mid-hold finals without waiting. Bound the drain at 64 frames
/// so a chatty server cannot turn it into a stall. A consumed error or close
/// will not be delivered a second time to the finalizer.
///
/// See [`turn_driver`] for why even a zero-duration timeout stalls a drain.
pub(super) async fn drain_into(
    socket: &mut Socket,
    turn: &mut Turn,
    more_audio: bool,
) -> Result<(), SttError> {
    if turn.complete {
        return Ok(());
    }
    turn_driver().await;
    for _ in 0..64 {
        let Some(frame) = ready_frame(socket)? else {
            return Ok(());
        };
        turn.read(frame)?;
        if turn.complete {
            return Ok(());
        }
    }
    // Hitting the limit does not prove the queue is empty. Before sending
    // more audio, probe once without waiting. Any backlog could hide an
    // earlier completion, so abandon this attempt. After the last chunk
    // leave all remaining frames for the finalizer.
    if more_audio {
        turn_driver().await;
        if ready_frame(socket)?.is_some() {
            return Err(fail(
                "too many pending frames to verify the turn is still open".into(),
            ));
        }
    }
    Ok(())
}

/// End the turn and read until the transcript is final. The budget bounds
/// both the wait between frames and the total wait after sending the input.
pub(super) async fn finish(
    socket: &mut Socket,
    mode: TranscribeMode,
    mut turn: Turn,
    budget: Finalize,
) -> Result<String, SttError> {
    if turn.complete {
        return turn.collected(mode, budget);
    }
    // With automatic activity detection disabled, audioStreamEnd on its own
    // leaves the turn open. The real API needs activityEnd first.
    send_json(socket, activity_end_message(), "activityEnd").await?;
    send_json(socket, audio_stream_end_message(), "audioStreamEnd").await?;

    let mut frames = 0u32;
    let started = Instant::now();
    let total = Duration::from_millis(budget.total_ms);
    let per_frame = Duration::from_millis(budget.per_frame_ms);
    while !turn.complete {
        let left = total.saturating_sub(started.elapsed());
        let (remaining, waited_ms) = if left < per_frame {
            (left, budget.total_ms)
        } else {
            (per_frame, budget.per_frame_ms)
        };
        // A ready frame can beat a zero-duration timeout, so stop explicitly
        // at the total ceiling even if frames are arriving continuously.
        let received = if remaining.is_zero() {
            None
        } else {
            tokio::time::timeout(remaining, socket.next()).await.ok()
        };
        let Some(frame) = received else {
            if turn.quiet(budget) {
                log::debug!("gemini live: no speech in the clip ({frames} frames seen)");
                break;
            }
            log::warn!(
                "gemini live finalise stalled after {waited_ms} ms ({} mode): \
                 {frames} frames seen during finalise, {} interim, {} final across the turn",
                mode.wire(),
                turn.interims,
                turn.segments.len()
            );
            return Err(SttError::Stalled {
                provider: "gemini-live".to_string(),
                waited_ms,
            });
        };
        let Some(frame) = frame else {
            return Err(fail("the session ended before turn completion".into()));
        };
        frames += 1;
        turn.read(frame.map_err(|e| socket_error("socket read failed", &e))?)?;
    }
    // A close handshake to a peer that has stopped reading must not outlive
    // the dictation it belongs to.
    let _ = tokio::time::timeout(Duration::from_millis(SEND_TIMEOUT_MS), socket.close(None)).await;
    turn.collected(mode, budget)
}

/// One complete session from a finished clip: the non-streaming path, used
/// when the pipeline could not stream during the hold.
pub async fn run(
    url: String,
    setup: Value,
    pcm: Vec<u8>,
    mode: TranscribeMode,
    budget: Finalize,
) -> Result<String, SttError> {
    let mut socket = connect(url, setup).await?;
    let mut turn = Turn::default();
    send_audio(&mut socket, &pcm, &mut turn).await?;
    finish(&mut socket, mode, turn, budget).await
}
