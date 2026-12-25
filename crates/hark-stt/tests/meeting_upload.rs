//! Loopback HTTP tests for meeting uploads and the batch Gemini adapter.
use hark_stt::meeting::{deepgram_final_pass_encoded, FailureKind, FinalSegment, MeetingEncoding};
use hark_stt::{ProviderConfig, ProviderKind, SttError};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

const PAYLOAD: &[u8] = b"synthetic stereo MP3 bytes";

fn upload_peer(response: String) -> (String, std::thread::JoinHandle<(String, Vec<u8>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let (mut socket, _) = loop {
            match listener.accept() {
                Ok(pair) => break pair,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("expected one local upload: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        let mut request = String::new();
        let mut len = None;
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            let line = line.to_lowercase();
            if let Some(n) = line.strip_prefix("content-length:") {
                len = Some(n.trim().parse::<usize>().unwrap());
            }
            request.push_str(&line);
        }
        let mut body = vec![0; len.unwrap()];
        reader.read_exact(&mut body).unwrap();
        socket.write_all(response.as_bytes()).unwrap();
        (request, body)
    });
    (base, server)
}

fn upload_mp3(response: String) -> Result<Vec<FinalSegment>, SttError> {
    let (base, server) = upload_peer(response);
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap();
    let result = deepgram_final_pass_encoded(
        &client,
        &base,
        "test-key",
        Box::new(std::io::Cursor::new(PAYLOAD)),
        PAYLOAD.len() as u64,
        &[],
        1000,
        MeetingEncoding::Mp3,
    );
    let (headers, body) = server.join().unwrap();
    assert!(headers.contains("multichannel=true"));
    assert!(headers.contains("content-type: audio/mpeg"));
    assert!(headers.contains(&format!("content-length: {}", PAYLOAD.len())));
    assert_eq!(body, PAYLOAD);
    result
}

#[test]
fn mp3_upload_uses_multichannel_mime_and_unchanged_body() {
    let json = r#"{"results":{"utterances":[{"channel":1,"speaker":0,"start":0,"end":1,"transcript":"fixture"}]}}"#;
    let segments = upload_mp3(format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
        json.len()
    ))
    .unwrap();
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].channel, 1);
}

#[test]
fn a_truncated_error_body_never_retries_a_rejected_recording() {
    for status in [401, 403, 429, 503, 200] {
        let error = upload_mp3(format!(
            "HTTP/1.1 {status} Result\r\nContent-Length: 100\r\nRetry-After: 7\r\nConnection: close\r\n\r\nprivate"
        )).unwrap_err();
        assert!(!format!("{error:?} {error}").contains("private"));
        assert_eq!(FailureKind::of(&error).retryable(), status == 200);
        match status {
            401 | 403 => {
                assert!(matches!(error, SttError::Auth { status: actual, .. } if actual == status))
            }
            429 => assert!(matches!(
                error,
                SttError::RateLimited {
                    retry_after_s: Some(7),
                    ..
                }
            )),
            503 => assert!(matches!(error, SttError::Provider { .. })),
            _ => {}
        }
    }
}

#[test]
fn gemini_refuses_to_redirect_the_key_or_audio_even_with_a_redirecting_client() {
    for status in [302, 307, 308] {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let (base_url, server) = upload_peer(format!(
            "HTTP/1.1 {status} Redirect\r\nLocation: http://{}/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            target.local_addr().unwrap()
        ));
        let config = ProviderConfig {
            base_url,
            api_key: "fixture-key".into(),
            kind: ProviderKind::Gemini,
            model: "test".into(),
            label: "gemini".into(),
            bias_terms: vec![],
            cleanup_instruction: None,
            live_mode: hark_stt::gemini_live::TranscribeMode::Verbatim,
        };
        let adapter =
            hark_stt::build_with_total_timeout(&config, hark_stt::shared_client().unwrap(), 2000)
                .unwrap();
        let error = adapter.transcribe(b"synthetic").err().unwrap();
        let (headers, body) = server.join().unwrap();
        assert!(headers.contains("x-goog-api-key: fixture-key"));
        assert!(!body.is_empty());
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(
            matches!(error, SttError::Provider { detail, .. } if detail == format!("HTTP {status}"))
        );
    }
}
