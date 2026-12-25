//! Receive-side behavior shared by the wire probes.

use futures_util::{FutureExt, Stream, StreamExt};
use tokio_tungstenite::tungstenite::{Error, Message};

/// Mirror the adapters' driver turn and bounded, timer-free drain. Even a
/// zero-duration Tokio timeout can cost a Windows timer tick per audio frame.
/// Stop and return true when the observer reports a terminal event.
pub async fn drain(
    socket: &mut (impl Stream<Item = Result<Message, Error>> + Unpin),
    mut observe: impl FnMut(Message) -> Result<bool, String>,
) -> Result<bool, String> {
    tokio::task::yield_now().await;
    for _ in 0..64 {
        let Some(frame) = socket.next().now_or_never() else {
            break;
        };
        if observe(received(frame)?)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A received close makes further writes illegal. Report the code and its
/// protocol meaning only. The peer's reason and socket errors can echo data.
pub fn received(frame: Option<Result<Message, Error>>) -> Result<Message, String> {
    match frame {
        Some(Ok(Message::Close(Some(frame)))) => {
            Err(format!("CLOSE {} ({:?})", frame.code, frame.code))
        }
        Some(Ok(Message::Close(None))) => Err("CLOSE without a status code".into()),
        Some(Ok(frame)) => Ok(frame),
        Some(Err(e)) => Err(format!("read failed: {}", failure(&e))),
        None => Err("stream ended".into()),
    }
}

pub fn failure(error: &Error) -> String {
    match error {
        Error::ConnectionClosed | Error::AlreadyClosed => "connection closed",
        Error::Io(e) => return format!("I/O {:?}", e.kind()),
        Error::Tls(_) => "TLS failure",
        Error::Capacity(_) | Error::WriteBufferFull(_) => "capacity exceeded",
        Error::Protocol(_) | Error::AttackAttempt => "protocol error",
        Error::Utf8(_) => "invalid UTF-8",
        Error::Url(_) => "invalid URL",
        Error::Http(response) => return format!("HTTP {}", response.status().as_u16()),
        Error::HttpFormat(_) => "invalid HTTP format",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;

    #[test]
    fn drain_needs_no_clock_and_stops_at_its_frame_budget() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut pending = stream::pending();
        runtime
            .block_on(drain(&mut pending, |_| unreachable!()))
            .unwrap();
        let mut busy = stream::iter((0..70).map(|_| Ok(Message::text("{}"))));
        let mut count = 0;
        runtime
            .block_on(drain(&mut busy, |_| {
                count += 1;
                Ok(false)
            }))
            .unwrap();
        assert_eq!(count, 64);
    }

    #[test]
    fn terminal_reads_are_distinct_from_pending_and_hide_payloads() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        for (frame, expected) in [
            (None, "stream ended"),
            (
                Some(Err(Error::Utf8("private".into()))),
                "read failed: invalid UTF-8",
            ),
            (
                Some(Ok(Message::Close(None))),
                "CLOSE without a status code",
            ),
        ] {
            let mut frames = stream::iter(frame);
            assert_eq!(
                runtime
                    .block_on(drain(&mut frames, |_| unreachable!()))
                    .unwrap_err(),
                expected
            );
        }
    }
}
