//! What `download` does when a connected server goes quiet. Loopback only.

use super::*;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

const NAME: &str = "encoder.int8.onnx";
/// Bytes the server sends before it stalls.
const HALF: usize = 2048;
/// How long a silent server keeps its connection open. Bounds the test when
/// the stall limit is broken: `download` then sees a closed connection, which
/// is not the error these tests expect.
const HOLD: Duration = Duration::from_secs(10);

fn content() -> Vec<u8> {
    (0..HALF * 2).map(|i| (i % 251) as u8).collect()
}

/// A one-file model served from `port`. Leaked because specs are `'static`.
fn spec(port: u16) -> &'static ModelSpec {
    let file = ModelFile {
        name: NAME,
        bytes: (HALF * 2) as u64,
        // SHA-512 of content(), independent of the downloader's implementation.
        sha512: "3b5e033c335c4a168b9b370c752db690ede9cc918abb9a2d18736536c83908ddd4be0bef9018c9fc2b4700befa1d91bf12cee544e0c06cdcea822bf2ebdf36a2",
    };
    Box::leak(Box::new(ModelSpec {
        id: "test",
        display_name: "test",
        licence: "test",
        base_url: format!("http://127.0.0.1:{port}").leak(),
        files: Box::leak(Box::new([file])),
    }))
}

/// Serve one connection per download attempt. `serve` gets the attempt number
/// and the socket, with the request already read; each request's text comes
/// back on the channel.
fn server(
    mut serve: impl FnMut(usize, &mut TcpStream) + Send + 'static,
) -> (&'static ModelSpec, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for (attempt, socket) in listener.incoming().enumerate() {
            let mut socket = socket.unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") && socket.read(&mut byte).unwrap() == 1 {
                request.push(byte[0]);
            }
            let _ = tx.send(String::from_utf8(request).unwrap().to_lowercase());
            serve(attempt, &mut socket);
        }
    });
    (spec(port), rx)
}

fn send(socket: &mut TcpStream, status: &str, length: usize, body: &[u8]) {
    let mut reply =
        format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")
            .into_bytes();
    reply.extend_from_slice(body);
    socket.write_all(&reply).unwrap();
}

/// Say nothing until the client hangs up, or for `HOLD` if it never does.
fn stall(socket: &mut TcpStream) {
    socket.set_read_timeout(Some(HOLD)).unwrap();
    let _ = socket.read(&mut [0u8; 1]);
}

fn send_half_then_stall(socket: &mut TcpStream) {
    send(socket, "200 OK", HALF * 2, &content()[..HALF]);
    stall(socket);
}

fn run(
    spec: &'static ModelSpec,
    dir: &Path,
    stall_limit: Duration,
    cancel: &AtomicBool,
) -> Result<(), LocalSttError> {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(stall_limit)
        .build()
        .unwrap();
    download(spec, dir, &client, cancel, &mut |_| {})
}

fn part(dir: &Path) -> PathBuf {
    part_path(&dir.join(NAME))
}

#[test]
fn a_silent_body_is_reported_as_a_stall_and_keeps_the_partial_file() {
    let d = tempfile::tempdir().unwrap();
    let (spec, _requests) = server(|_, socket| send_half_then_stall(socket));
    let err = run(
        spec,
        d.path(),
        Duration::from_millis(500),
        &AtomicBool::new(false),
    )
    .expect_err("a server that stops mid-file must not hold the download");
    assert!(matches!(err, LocalSttError::Stalled), "{err:?}");
    assert_eq!(std::fs::read(part(d.path())).unwrap(), content()[..HALF]);
}

#[test]
fn missing_headers_are_reported_as_a_stall() {
    let d = tempfile::tempdir().unwrap();
    let (spec, _requests) = server(|_, socket| stall(socket));
    let err = run(
        spec,
        d.path(),
        Duration::from_millis(500),
        &AtomicBool::new(false),
    )
    .expect_err("a server that never answers must not hold the download");
    assert!(matches!(err, LocalSttError::Stalled), "{err:?}");
}

#[test]
fn cancel_during_a_silent_body_reports_cancelled() {
    let d = tempfile::tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let (flag, part) = (cancel.clone(), part(d.path()));
    let (spec, _requests) = server(move |_, socket| {
        send(socket, "200 OK", HALF * 2, &content()[..HALF]);
        // Cancel only once the sent bytes are on disk, plus a moment for the
        // downloader to enter the read that will never be answered.
        while std::fs::metadata(&part).map_or(0, |m| m.len()) < HALF as u64 {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        flag.store(true, Ordering::Relaxed);
        stall(socket);
    });
    // A longer limit than the other tests: the cancel has to land inside it
    // even on a slow machine.
    let err = run(spec, d.path(), Duration::from_secs(2), &cancel)
        .expect_err("a cancelled download must not succeed");
    assert!(matches!(err, LocalSttError::Cancelled), "{err:?}");
}

#[test]
fn cancel_while_waiting_for_headers_reports_cancelled() {
    let d = tempfile::tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let (spec, _requests) = server(move |_, socket| {
        flag.store(true, Ordering::Relaxed);
        stall(socket);
    });
    let err = run(spec, d.path(), Duration::from_secs(2), &cancel)
        .expect_err("a cancelled download must not succeed");
    assert!(matches!(err, LocalSttError::Cancelled), "{err:?}");
}

#[test]
fn a_slow_but_steady_download_may_outlast_the_stall_limit() {
    // The limit is on silence, not on the whole transfer: a slow link needs
    // far longer than 30 s for 670 MB.
    let stall_limit = Duration::from_millis(1500);
    let pause = Duration::from_millis(250);
    let pieces = 8;
    assert!(pause * pieces > stall_limit);

    let d = tempfile::tempdir().unwrap();
    let (spec, _requests) = server(move |_, socket| {
        let body = content();
        send(socket, "200 OK", body.len(), &[]);
        for piece in body.chunks(body.len() / pieces as usize) {
            std::thread::sleep(pause);
            socket.write_all(piece).unwrap();
        }
    });
    run(spec, d.path(), stall_limit, &AtomicBool::new(false)).unwrap();
    assert_eq!(std::fs::read(d.path().join(NAME)).unwrap(), content());
}

#[test]
fn a_stalled_download_resumes_and_passes_its_integrity_check() {
    let d = tempfile::tempdir().unwrap();
    let (spec, requests) = server(|attempt, socket| match attempt {
        0 => send_half_then_stall(socket),
        _ => send(socket, "206 Partial Content", HALF, &content()[HALF..]),
    });
    let cancel = AtomicBool::new(false);
    let limit = Duration::from_millis(500);
    let err = run(spec, d.path(), limit, &cancel).expect_err("the first attempt stalls");
    assert!(matches!(err, LocalSttError::Stalled), "{err:?}");

    run(spec, d.path(), limit, &cancel).unwrap();
    assert_eq!(std::fs::read(d.path().join(NAME)).unwrap(), content());
    assert!(!part(d.path()).exists());
    let ranges: Vec<bool> = requests
        .try_iter()
        .map(|r| r.contains(&format!("range: bytes={HALF}-")))
        .collect();
    assert_eq!(ranges, [false, true], "only the second attempt resumes");
}
