//! Only the socket reader can block in reqwest. The download worker owns all
//! files and progress callbacks, so dropping its receiver on Cancel makes it
//! safe to resume or delete immediately. A read already in flight can outlive
//! the worker until the next byte or the client's stall timeout.

use super::{check_cancel, LocalSttError, ModelFile};
use reqwest::{blocking::RequestBuilder, StatusCode};
use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

const CANCEL_POLL: Duration = Duration::from_millis(50);
const CHUNK: usize = 256 * 1024;

type Incoming<T> = Receiver<Result<T, LocalSttError>>;
type Response = (StatusCode, Incoming<Vec<u8>>);

pub(super) fn start(
    request: RequestBuilder,
    file: &'static ModelFile,
    cancel: &AtomicBool,
) -> Result<Response, LocalSttError> {
    let (headers_tx, headers) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("hark-model-http".into())
        .spawn(move || {
            let mut response = match request.send() {
                Ok(response) if response.status().is_success() => response,
                Ok(response) => {
                    let status = response.status().as_u16();
                    let _ = headers_tx.send(Err(http_error(file, format!("HTTP {status}"))));
                    return;
                }
                Err(e) => {
                    let _ = headers_tx.send(Err(transfer_error(
                        file,
                        e.is_timeout(),
                        &e.without_url(),
                    )));
                    return;
                }
            };
            // At most one queued chunk, even on a slow disk.
            let (tx, body) = mpsc::sync_channel(1);
            if headers_tx.send(Ok((response.status(), body))).is_err() {
                return;
            }
            let mut buf = vec![0u8; CHUNK];
            loop {
                match response.read(&mut buf) {
                    Ok(n) => {
                        // Only an explicit empty chunk means EOF. A vanished
                        // reader must never look like a successful transfer.
                        if tx.send(Ok(buf[..n].to_vec())).is_err() || n == 0 {
                            return;
                        }
                    }
                    Err(e) => {
                        // reqwest wraps a read timeout inside io::Error.
                        let timed_out = e
                            .get_ref()
                            .and_then(|inner| inner.downcast_ref::<reqwest::Error>())
                            .is_some_and(reqwest::Error::is_timeout);
                        let _ = tx.send(Err(transfer_error(file, timed_out, &e)));
                        return;
                    }
                }
            }
        })
        .map_err(|e| http_error(file, e))?;
    receive(&headers, file, cancel)
}

pub(super) fn receive<T>(
    rx: &Incoming<T>,
    file: &ModelFile,
    cancel: &AtomicBool,
) -> Result<T, LocalSttError> {
    loop {
        check_cancel(cancel)?;
        let message = rx.recv_timeout(CANCEL_POLL);
        check_cancel(cancel)?;
        match message {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(http_error(file, "download reader stopped unexpectedly"));
            }
        }
    }
}

fn transfer_error(file: &ModelFile, timed_out: bool, e: &dyn std::error::Error) -> LocalSttError {
    if timed_out {
        LocalSttError::Stalled
    } else {
        http_error(file, e)
    }
}

fn http_error(file: &ModelFile, error: impl ToString) -> LocalSttError {
    LocalSttError::Http {
        file: file.name.into(),
        detail: error.to_string(),
    }
}
