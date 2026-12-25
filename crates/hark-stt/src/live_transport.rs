//! What the two live adapters share: the socket type, how a server frame's
//! JSON is read, the timer-free driver turn, and how each builds its private
//! runtime.
//!
//! Only what [`crate::gemini_live`] and [`crate::openai_live`] do identically
//! lives here. Protocol logic, budgets and error mapping stay per adapter, and
//! so does the runtime itself: [`current_thread_runtime`] builds a new one for
//! each caller, so the two adapters never share an executor.

use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Response;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

/// The WebSocket a live session runs over.
pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Connect a live WebSocket with [`hark_crypto::tls::ws_client_config`].
/// Plain `ws://` targets (local tests) bypass TLS via tungstenite's mode switch.
pub async fn connect_ws<R>(request: R) -> Result<(Socket, Response), WsError>
where
    R: IntoClientRequest + Unpin,
{
    let tls = hark_crypto::tls::ws_client_config()
        .map_err(|e| WsError::Io(std::io::Error::other(e.to_string())))?;
    tokio_tungstenite::connect_async_tls_with_config(
        request,
        None,
        false,
        Some(Connector::Rustls(tls)),
    )
    .await
}

/// The JSON body of a server frame, whichever frame type carried it.
///
/// The Live API sends its JSON in **binary** frames, not text ones, so
/// matching only `Message::Text` silently ignores the entire conversation
/// — including `setupComplete` and the transcript itself. Text is accepted
/// too because nothing in the protocol promises it will stay binary.
pub fn frame_json(frame: &Message) -> Option<String> {
    match frame {
        Message::Text(body) => Some(body.to_string()),
        Message::Binary(bytes) => String::from_utf8(bytes.to_vec()).ok(),
        _ => None,
    }
}

/// Let the runtime's driver look at the socket once, without a timer.
///
/// Poll reads with `now_or_never` after this turn. Tokio rounds even a
/// zero-duration timeout up to a 1 ms tick, which can take about 15.6 ms
/// on Windows. At one drain per 100 ms of audio, empty reads alone could
/// add 3.9 s to a 25 s replay.
///
/// `yield_now` hands the waker to the current_thread scheduler's defer
/// list, so `block_on` takes its `park_yield` path: one I/O driver turn
/// with a zero timeout, then the deferred waker fires and this future is
/// polled again (tokio 1.53, `runtime/scheduler/current_thread`). That
/// turn is what moves readiness the kernel already has into tokio, so the
/// `now_or_never` reads after it can see frames that landed while the
/// worker was outside the runtime.
pub async fn turn_driver() {
    tokio::task::yield_now().await;
}

/// A new `current_thread` runtime with every driver enabled.
///
/// Each live adapter owns one and enters it only through `block_on` from
/// the pipeline worker thread.
pub fn current_thread_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

/// Keep the returned peer open so a read from the empty socket stays pending.
/// A drain that arms a Tokio timer on this runtime will panic immediately.
#[cfg(test)]
pub fn idle_socket_without_timer() -> (tokio::runtime::Runtime, Socket, std::net::TcpStream) {
    use tokio_tungstenite::tungstenite::protocol::Role;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
        .unwrap();
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (peer, _) = listener.accept().unwrap();
    stream.set_nonblocking(true).unwrap();
    let socket = runtime.block_on(async {
        let stream = tokio::net::TcpStream::from_std(stream).unwrap();
        WebSocketStream::from_raw_socket(MaybeTlsStream::Plain(stream), Role::Client, None).await
    });
    (runtime, socket, peer)
}
