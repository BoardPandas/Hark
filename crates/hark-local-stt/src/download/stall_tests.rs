//! Download, recovery and cancellation with a loopback-only server.

use super::*;
use std::io::Read;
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

fn send_half_and_wait_for_disk(socket: &mut TcpStream, partial: &Path) {
    send(socket, "200 OK", HALF * 2, &content()[..HALF]);
    let start = Instant::now();
    while std::fs::metadata(partial).map_or(0, |m| m.len()) < HALF as u64 && start.elapsed() < HOLD
    {
        std::thread::sleep(Duration::from_millis(5));
    }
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

fn cancel_before_the_server_replies(send_half: bool) {
    let d = tempfile::tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let (flag, partial) = (cancel.clone(), part(d.path()));
    // Keep the peer connected until the caller gets control back. HOLD is
    // only a deadlock guard and expires before the HTTP stall timeout.
    let (release, wait) = mpsc::channel();
    let mut wait = Some(wait);
    let (spec, _requests) = server(move |_, socket| {
        if send_half {
            send_half_and_wait_for_disk(socket, &partial);
        }
        flag.store(true, Ordering::Relaxed);
        let _ = wait.take().unwrap().recv_timeout(HOLD);
    });
    let err =
        run(spec, d.path(), HOLD * 2, &cancel).expect_err("a cancelled download must not succeed");
    release
        .send(())
        .expect("Cancel must finish before the server disconnects");
    assert!(matches!(err, LocalSttError::Cancelled), "{err:?}");
    if send_half {
        assert_eq!(std::fs::read(part(d.path())).unwrap(), content()[..HALF]);
    } else {
        assert!(!part(d.path()).exists());
    }
}

#[test]
fn cancel_during_a_silent_body_reports_cancelled() {
    cancel_before_the_server_replies(true);
}

#[test]
fn cancel_while_waiting_for_headers_reports_cancelled() {
    cancel_before_the_server_replies(false);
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

#[test]
fn repair_replaces_a_same_sized_damaged_file() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(NAME);
    let (spec, requests) = server(|_, socket| send(socket, "200 OK", HALF * 2, &content()));
    std::fs::write(&path, vec![0u8; HALF * 2]).unwrap();
    assert!(spec.status_in(d.path()).is_ready());
    let cancel = AtomicBool::new(false);
    run(spec, d.path(), HOLD, &cancel).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), content());
    run(spec, d.path(), HOLD, &cancel).unwrap();
    assert_eq!(
        requests.try_iter().count(),
        1,
        "the second check needs no network"
    );
}

#[test]
fn a_failed_repair_preserves_the_installed_file() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(NAME);
    let original = vec![1u8; HALF * 2];
    std::fs::write(&path, &original).unwrap();
    let (spec, _) = server(|_, socket| send(socket, "200 OK", HALF * 2, &[0; HALF * 2]));
    let cancel = AtomicBool::new(false);
    let result = run(spec, d.path(), HOLD, &cancel);
    assert!(matches!(result, Err(LocalSttError::Checksum { .. })));
    assert_eq!(std::fs::read(path).unwrap(), original);
    assert!(!part(d.path()).exists());
}

#[test]
fn retrying_repair_resumes_the_decoder_without_fetching_the_encoder_again() {
    const DECODER: &str = "decoder.int8.onnx";
    let d = tempfile::tempdir().unwrap();
    let encoder = d.path().join(NAME);
    let decoder = d.path().join(DECODER);
    let partial = part_path(&decoder);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let (one, requests) = server(move |attempt, socket| match attempt {
        0 => send(socket, "200 OK", HALF * 2, &content()),
        1 => {
            send_half_and_wait_for_disk(socket, &partial);
            flag.store(true, Ordering::Relaxed);
        }
        _ => send(socket, "206 Partial Content", HALF, &content()[HALF..]),
    });
    let spec = Box::leak(Box::new(ModelSpec {
        files: Box::leak(Box::new([
            ModelFile {
                name: NAME,
                ..one.files[0]
            },
            ModelFile {
                name: DECODER,
                ..one.files[0]
            },
        ])),
        ..*one
    }));
    let damaged = vec![0u8; HALF * 2];
    std::fs::write(&encoder, &damaged).unwrap();
    std::fs::write(&decoder, &damaged).unwrap();
    assert!(spec.status_in(d.path()).is_ready());

    let result = run(spec, d.path(), HOLD, &cancel);
    assert!(matches!(result, Err(LocalSttError::Cancelled)));
    assert_eq!(std::fs::read(&encoder).unwrap(), content());
    assert_eq!(std::fs::read(&decoder).unwrap(), damaged);
    assert_eq!(
        std::fs::read(part_path(&decoder)).unwrap(),
        content()[..HALF]
    );
    assert!(requests
        .try_recv()
        .unwrap()
        .starts_with(&format!("get /{NAME} ")));
    assert!(requests
        .try_recv()
        .unwrap()
        .starts_with(&format!("get /{DECODER} ")));

    run(spec, d.path(), HOLD, &AtomicBool::new(false)).unwrap();
    let retry: Vec<_> = requests.try_iter().collect();
    assert_eq!(retry.len(), 1);
    assert!(retry[0].starts_with(&format!("get /{DECODER} ")));
    assert!(retry[0].contains(&format!("range: bytes={HALF}-")));
    assert_eq!(std::fs::read(decoder).unwrap(), content());
}

#[test]
fn a_complete_partial_survives_a_failed_rename_and_retries_offline() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(NAME);
    std::fs::create_dir(&path).unwrap(); // prevent the final rename on any platform
    let (spec, requests) = server(|_, socket| send(socket, "200 OK", HALF * 2, &content()));
    let cancel = AtomicBool::new(false);
    let result = run(spec, d.path(), HOLD, &cancel);
    assert!(matches!(result, Err(LocalSttError::Io { .. })));
    assert_eq!(std::fs::read(part(d.path())).unwrap(), content());

    std::fs::remove_dir(&path).unwrap();
    run(spec, d.path(), HOLD, &cancel).unwrap();
    assert_eq!(
        requests.try_iter().count(),
        1,
        "retry should need no network"
    );
    assert_eq!(std::fs::read(path).unwrap(), content());
    assert!(!part(d.path()).exists());
}

#[test]
fn an_invalid_complete_partial_is_replaced_from_byte_zero() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(part(d.path()), vec![0u8; HALF * 2]).unwrap();
    let (spec, requests) = server(|_, socket| send(socket, "200 OK", HALF * 2, &content()));
    run(spec, d.path(), HOLD, &AtomicBool::new(false)).unwrap();
    assert!(!requests.try_recv().unwrap().contains("range:"));
    assert_eq!(std::fs::read(d.path().join(NAME)).unwrap(), content());
}
